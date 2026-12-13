//! Translates Apache `.htaccess` files into nginx configuration, so projects
//! written for XAMPP keep working (and stay protected) under Tomahawk.
//!
//! Translated:
//! - **Deny rules:** `Require all denied` / `Deny from all` in `X/.htaccess` → `location ^~ /X/`;
//!   denying `<Files>` / `<FilesMatch>` blocks, `RewriteRule … - [F]`, `RedirectMatch 403|404`.
//! - **Headers:** `Header [always] set|setifempty|add|append Name "value"` at the top of the
//!   site's root `.htaccess` → `add_header` for every response (`setifempty` only when the
//!   app didn't send that header); inside `<Files>`/`<FilesMatch>` → a location for those files.
//! - **PHP settings:** `php_value` / `php_flag` (and `php_admin_*`) → `PHP_VALUE`, plus a
//!   matching upload size limit and timeout.
//! - **`AddType`** → nginx MIME types. **`DirectoryIndex`** → `index`.
//! - **Simple `RewriteRule`s** (no `RewriteCond`) → `rewrite`.
//!
//! Anything else is ignored. Deny translation errs on the side of denying more.

use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DenyRule {
    /// Deny everything under this URL prefix, e.g. "/data/".
    Prefix { path: String, source: String },
    /// Deny URIs matching this (PCRE) regex, case-insensitively.
    Regex { pattern: String, source: String },
}

impl DenyRule {
    pub fn source(&self) -> &str {
        match self {
            Self::Prefix { source, .. } | Self::Regex { source, .. } => source,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub name: String,
    pub value: String,
    /// `setifempty`: only when the response doesn't already have this header.
    pub if_empty: bool,
    /// `set` replaces a header the app sent; `add`/`append` keep both.
    pub replace: bool,
}

/// Headers for files matching a URI regex (from <Files>/<FilesMatch>).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHeaders {
    pub pattern: String,
    pub headers: Vec<Header>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewrite {
    pub regex: String,
    pub replacement: String,
    /// last, redirect (302) or permanent (301)
    pub flag: &'static str,
    pub source: String,
}

/// Everything translated from one site's `.htaccess` files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SiteRules {
    pub deny: Vec<DenyRule>,
    pub headers: Vec<Header>,
    pub file_headers: Vec<FileHeaders>,
    pub php_values: Vec<(String, String)>,
    pub php_admin_values: Vec<(String, String)>,
    /// (mime type, extensions without dot)
    pub mime_types: Vec<(String, Vec<String>)>,
    pub directory_index: Option<Vec<String>>,
    pub rewrites: Vec<Rewrite>,
    /// Lines that were recognised but left out, with the reason.
    pub skipped: Vec<String>,
}

impl SiteRules {
    fn merge(&mut self, o: SiteRules) {
        self.deny.extend(o.deny);
        self.headers.extend(o.headers);
        self.file_headers.extend(o.file_headers);
        self.php_values.extend(o.php_values);
        self.php_admin_values.extend(o.php_admin_values);
        self.mime_types.extend(o.mime_types);
        if o.directory_index.is_some() {
            self.directory_index = o.directory_index;
        }
        self.rewrites.extend(o.rewrites);
        self.skipped.extend(o.skipped);
    }

    /// A PHP setting from php_value/php_flag, if set.
    pub fn php_value(&self, name: &str) -> Option<&str> {
        self.php_values
            .iter()
            .chain(self.php_admin_values.iter())
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Folders never searched for `.htaccess` files.
const SKIP_DIRS: &[&str] = &["node_modules", ".git", ".svn", "vendor", "bower_components"];

/// Find and translate every `.htaccess` below `docroot`.
pub fn scan_all(docroot: &Path) -> SiteRules {
    let mut files: Vec<(String, String)> = Vec::new();
    let walker = walkdir::WalkDir::new(docroot)
        .max_depth(8)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            !(e.file_type().is_dir()
                && e.depth() > 0
                && SKIP_DIRS
                    .iter()
                    .any(|s| e.file_name().to_string_lossy().eq_ignore_ascii_case(s)))
        });
    for e in walker.filter_map(Result::ok) {
        if !e.file_type().is_file()
            || !e
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(".htaccess")
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(e.path()) else {
            continue;
        };
        let rel_dir = e
            .path()
            .parent()
            .and_then(|p| p.strip_prefix(docroot).ok())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        files.push((rel_dir, String::from_utf8_lossy(&bytes).to_string()));
    }
    // Root first, then deeper folders, so more specific rules are listed later.
    files.sort_by(|a, b| {
        a.0.matches('/')
            .count()
            .cmp(&b.0.matches('/').count())
            .then(a.0.cmp(&b.0))
    });
    let mut all = SiteRules::default();
    for (rel, text) in files {
        all.merge(translate_all(&text, &rel));
    }
    all.deny.sort_by_key(rule_key);
    all.deny.dedup_by(|a, b| rule_key(a) == rule_key(b));
    all
}

/// Only the deny rules (kept for callers that need just those).
pub fn scan(docroot: &Path) -> Vec<DenyRule> {
    scan_all(docroot).deny
}

fn rule_key(r: &DenyRule) -> String {
    match r {
        DenyRule::Prefix { path, .. } => format!("0{path}"),
        DenyRule::Regex { pattern, .. } => format!("1{pattern}"),
    }
}

#[derive(PartialEq)]
enum Block {
    Files(String), // regex for the file name, relative to the folder
    Limit,
    Other,
}

/// Split a directive line into words, keeping "quoted strings" together (quotes removed).
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut has = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => {
                quoted = !quoted;
                has = true;
            }
            c if c.is_whitespace() && !quoted => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Deny rules from one `.htaccess` (see [`translate_all`]).
pub fn translate(text: &str, rel_dir: &str) -> Vec<DenyRule> {
    translate_all(text, rel_dir).deny
}

/// Translate one `.htaccess` living in folder `rel_dir` ("" = site root).
pub fn translate_all(text: &str, rel_dir: &str) -> SiteRules {
    let rel_dir = rel_dir.trim_matches('/');
    let where_ = if rel_dir.is_empty() {
        "/.htaccess".to_string()
    } else {
        format!("/{rel_dir}/.htaccess")
    };
    let mut out = SiteRules::default();
    let mut stack: Vec<Block> = Vec::new();
    let mut pending_cond = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let lower = line.to_ascii_lowercase();

        // Section open / close.
        if lower.starts_with("</") {
            stack.pop();
            continue;
        }
        if lower.starts_with('<') {
            let inner = line.trim_start_matches('<').trim_end_matches('>').trim();
            let (tag, arg) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
            let arg = arg.trim();
            let block = match tag.to_ascii_lowercase().as_str() {
                "filesmatch" => Block::Files(unquote(arg).to_string()),
                "files" => match arg.strip_prefix('~') {
                    Some(re) => Block::Files(unquote(re.trim()).to_string()),
                    None => Block::Files(glob_to_regex(unquote(arg))),
                },
                "limit" | "limitexcept" => Block::Limit,
                _ => Block::Other, // IfModule, IfDefine… are transparent
            };
            stack.push(block);
            continue;
        }

        let in_limit = stack.iter().any(|b| *b == Block::Limit);
        let files = stack.iter().rev().find_map(|b| match b {
            Block::Files(re) => Some(re.clone()),
            _ => None,
        });
        let w = words(line);
        let directive = w
            .first()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let is_deny = lower.starts_with("require all denied")
            || (lower.starts_with("deny from") && lower.split_whitespace().nth(2) == Some("all"));

        if is_deny && !in_limit {
            match files {
                Some(re) => out.deny.push(DenyRule::Regex {
                    pattern: file_regex(rel_dir, &re),
                    source: format!("{where_}: <Files…> {re}"),
                }),
                None if rel_dir.is_empty() => {
                    // A whole-site deny would take the site offline; leave it out.
                }
                None => out.deny.push(DenyRule::Prefix {
                    path: format!("/{rel_dir}/"),
                    source: format!("{where_}: {line}"),
                }),
            }
            continue;
        }

        match directive.as_str() {
            "header" => {
                let mut args: Vec<String> = w[1..].to_vec();
                if args.first().is_some_and(|a| {
                    a.eq_ignore_ascii_case("always") || a.eq_ignore_ascii_case("onsuccess")
                }) {
                    args.remove(0);
                }
                let action = args
                    .first()
                    .map(|a| a.to_ascii_lowercase())
                    .unwrap_or_default();
                let supported = matches!(action.as_str(), "set" | "setifempty" | "add" | "append");
                if !supported || args.len() < 3 {
                    out.skipped.push(format!(
                        "{where_}: {line} (only set/setifempty/add/append are translated)"
                    ));
                    continue;
                }
                if args.len() > 3 {
                    out.skipped.push(format!(
                        "{where_}: {line} (conditional headers are not translated)"
                    ));
                    continue;
                }
                let header = Header {
                    name: args[1].clone(),
                    value: args[2].clone(),
                    if_empty: action == "setifempty",
                    replace: action == "set",
                };
                match files {
                    Some(re) => {
                        let pattern = file_regex(rel_dir, &re);
                        match out.file_headers.iter_mut().find(|f| f.pattern == pattern) {
                            Some(f) => f.headers.push(header),
                            None => out.file_headers.push(FileHeaders {
                                pattern,
                                headers: vec![header],
                                source: format!("{where_}: <Files…> {re}"),
                            }),
                        }
                    }
                    None if rel_dir.is_empty() => out.headers.push(header),
                    None => out.skipped.push(format!("{where_}: {line} (folder-wide headers below the site root are not translated)")),
                }
            }
            "php_value" | "php_flag" | "php_admin_value" | "php_admin_flag" if w.len() >= 3 => {
                let mut value = w[2..].join(" ");
                if directive.ends_with("_flag") {
                    value = if matches!(
                        value.to_ascii_lowercase().as_str(),
                        "on" | "1" | "true" | "yes"
                    ) {
                        "On".into()
                    } else {
                        "Off".into()
                    };
                }
                if value.contains('\n') || w[1].contains('=') {
                    out.skipped
                        .push(format!("{where_}: {line} (unusual value)"));
                } else if directive.starts_with("php_admin") {
                    out.php_admin_values.push((w[1].clone(), value));
                } else {
                    out.php_values.push((w[1].clone(), value));
                }
            }
            "addtype" if w.len() >= 3 => {
                let exts: Vec<String> = w[2..]
                    .iter()
                    .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
                    .filter(|e| {
                        !e.is_empty()
                            && e.chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    })
                    .collect();
                if w[1].contains('/') && !exts.is_empty() {
                    out.mime_types.push((w[1].to_ascii_lowercase(), exts));
                }
            }
            "directoryindex" if w.len() >= 2 && rel_dir.is_empty() => {
                let files: Vec<String> = w[1..]
                    .iter()
                    .filter(|f| !f.eq_ignore_ascii_case("disabled") && !f.contains('/'))
                    .cloned()
                    .collect();
                if !files.is_empty() {
                    out.directory_index = Some(files);
                }
            }
            "rewritecond" => pending_cond = true,
            "rewriterule" => {
                let had_cond = std::mem::take(&mut pending_cond);
                if w.len() < 3 {
                    continue;
                }
                let pat = w[1].as_str();
                let sub = w[2].as_str();
                let flags = w
                    .get(3)
                    .map(|f| {
                        f.trim_matches(|c| c == '[' || c == ']')
                            .to_ascii_lowercase()
                    })
                    .unwrap_or_default();
                let flags: Vec<&str> = flags
                    .split(',')
                    .map(str::trim)
                    .filter(|f| !f.is_empty())
                    .collect();
                if pat.starts_with('!') {
                    continue;
                }
                if sub == "-" {
                    let forbids = flags.iter().any(|f| {
                        matches!(*f, "f" | "forbidden" | "g" | "gone" | "r=403" | "r=404")
                    });
                    if forbids && !had_cond {
                        out.deny.push(DenyRule::Regex {
                            pattern: path_regex(rel_dir, pat),
                            source: format!("{where_}: {line}"),
                        });
                    }
                    continue;
                }
                if had_cond {
                    out.skipped.push(format!(
                        "{where_}: {line} (rules with RewriteCond are not translated)"
                    ));
                    continue;
                }
                if sub.contains("%{")
                    || sub.contains('%')
                        && sub.chars().any(|c| c.is_ascii_digit())
                        && sub.contains("%1")
                {
                    out.skipped.push(format!(
                        "{where_}: {line} (server variables in the target are not translated)"
                    ));
                    continue;
                }
                let mut replacement = if sub.starts_with('/') || sub.contains("://") {
                    sub.to_string()
                } else if rel_dir.is_empty() {
                    format!("/{sub}")
                } else {
                    format!("/{rel_dir}/{sub}")
                };
                let qsa = flags.iter().any(|f| *f == "qsa" || *f == "qsappend");
                if replacement.contains('?') && !qsa && !replacement.ends_with('?') {
                    // Apache drops the original query here; nginx appends it unless the target ends in "?".
                    replacement.push('?');
                }
                let flag = match flags.iter().find_map(|f| {
                    f.strip_prefix("r=").or(if *f == "r" || *f == "redirect" {
                        Some("302")
                    } else {
                        None
                    })
                }) {
                    Some("301") => "permanent",
                    Some(_) => "redirect",
                    None => "last",
                };
                let mut regex = path_regex(rel_dir, pat);
                if flags.iter().any(|f| *f == "nc" || *f == "nocase") {
                    regex = format!("(?i){regex}");
                }
                out.rewrites.push(Rewrite {
                    regex,
                    replacement,
                    flag,
                    source: format!("{where_}: {line}"),
                });
            }
            "redirectmatch"
                if w.len() >= 3
                    && matches!(w[1].as_str(), "403" | "404" | "410" | "forbidden" | "gone") =>
            {
                out.deny.push(DenyRule::Regex {
                    pattern: w[2].clone(),
                    source: format!("{where_}: {line}"),
                });
            }
            _ => {}
        }
    }
    out
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    s.strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(s)
}

fn regex_escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~ ".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// `*.sql` → `[^/]*\.sql`, anchored to the whole file name.
fn glob_to_regex(glob: &str) -> String {
    let mut o = String::from("^");
    for c in glob.chars() {
        match c {
            '*' => o.push_str("[^/]*"),
            '?' => o.push_str("[^/]"),
            c => o.push_str(&regex_escape(&c.to_string())),
        }
    }
    o.push('$');
    o
}

/// A file-name regex from <Files>/<FilesMatch> in `rel_dir`, as a URI regex.
/// Applies in that folder and all folders below it, like Apache.
fn file_regex(rel_dir: &str, re: &str) -> String {
    let base = if rel_dir.is_empty() {
        "/".to_string()
    } else {
        format!("^/{}/", regex_escape(rel_dir))
    };
    match re.strip_prefix('^') {
        // Anchored to the start of the file name: start right after a slash.
        Some(rest) => {
            if rel_dir.is_empty() {
                format!("/(?:{rest})")
            } else {
                format!("{base}(?:.*/)?(?:{rest})")
            }
        }
        None => {
            if rel_dir.is_empty() {
                format!("(?:{re})")
            } else {
                format!("{base}.*(?:{re})")
            }
        }
    }
}

/// A RewriteRule pattern (relative to its folder, no leading slash) as a URI regex.
fn path_regex(rel_dir: &str, pat: &str) -> String {
    let base = if rel_dir.is_empty() {
        "^/".to_string()
    } else {
        format!("^/{}/", regex_escape(rel_dir))
    };
    match pat.strip_prefix('^') {
        Some(rest) => format!("{base}(?:{rest})"),
        None => format!("{base}.*(?:{pat})"),
    }
}

/// Quote a regex or path for use in an nginx config.
pub fn nginx_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// True if a URI regex could match a PHP script (so serving matches as static
/// files might expose source code). Unparseable patterns count as "could".
pub fn may_match_php(pattern: &str) -> bool {
    match regex::Regex::new(&format!("(?i){pattern}")) {
        Ok(re) => ["/index.php", "/a/b.php", "/x.php/extra", "/api.php"]
            .iter()
            .any(|p| re.is_match(p)),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_deny_both_syntaxes() {
        assert_eq!(
            translate("Require all denied\n", "data"),
            vec![DenyRule::Prefix {
                path: "/data/".into(),
                source: "/data/.htaccess: Require all denied".into()
            }]
        );
        let r = translate("Order deny,allow\nDeny from all\n", "lib/private");
        assert!(matches!(&r[0], DenyRule::Prefix { path, .. } if path == "/lib/private/"));
    }

    #[test]
    fn files_match_becomes_regex() {
        let r = translate(
            "<FilesMatch \"\\.(sqlite|json)$\">\n  Require all denied\n</FilesMatch>\n",
            "",
        );
        assert!(
            matches!(&r[0], DenyRule::Regex { pattern, .. } if pattern == "(?:\\.(sqlite|json)$)")
        );
        let r = translate("<Files \"config.php\">\nDeny from all\n</Files>", "app");
        assert!(
            matches!(&r[0], DenyRule::Regex { pattern, .. } if pattern == "^/app/(?:.*/)?(?:config\\.php$)")
        );
    }

    #[test]
    fn ignores_allow_limit_and_root_wide_deny() {
        assert!(translate("Require all granted\n", "x").is_empty());
        assert!(translate("<Limit POST>\nDeny from all\n</Limit>\n", "x").is_empty());
        assert!(translate(
            "<IfModule mod_authz_core.c>\nRequire all denied\n</IfModule>\n",
            ""
        )
        .is_empty());
    }

    #[test]
    fn if_module_wrapped_folder_deny_counts() {
        let r = translate("<IfModule mod_authz_core.c>\n Require all denied\n</IfModule>\n<IfModule !mod_authz_core.c>\n Deny from all\n</IfModule>", "data");
        assert_eq!(r.len(), 2);
        assert!(r
            .iter()
            .all(|x| matches!(x, DenyRule::Prefix { path, .. } if path == "/data/")));
    }

    #[test]
    fn rewrite_forbidden_without_cond() {
        let r = translate("RewriteEngine On\nRewriteRule ^backups/ - [F,L]\nRewriteCond %{X} y\nRewriteRule ^other - [F]\n", "");
        assert_eq!(r.len(), 1);
        assert!(matches!(&r[0], DenyRule::Regex { pattern, .. } if pattern == "^/(?:backups/)"));
    }

    #[test]
    fn character_den_htaccess() {
        let text = r#"
DirectoryIndex index.html
<FilesMatch "^(common\.php|README\.txt|\.htaccess)$">
    Require all denied
</FilesMatch>
<IfModule php_module>
    php_value upload_max_filesize 64M
    php_value post_max_size 512M
    php_value max_execution_time 600
</IfModule>
AddType application/manifest+json .webmanifest
<IfModule mod_headers.c>
    <Files "sw.js">
        Header set Cache-Control "no-cache"
    </Files>
</IfModule>
<IfModule mod_headers.c>
  Header setifempty Content-Security-Policy "default-src 'self'; report-uri /_shared/csp-report.php"
  Header set Referrer-Policy "origin"
</IfModule>
"#;
        let r = translate_all(text, "");
        assert_eq!(r.directory_index, Some(vec!["index.html".to_string()]));
        assert_eq!(r.php_value("post_max_size"), Some("512M"));
        assert_eq!(
            r.mime_types,
            vec![(
                "application/manifest+json".to_string(),
                vec!["webmanifest".to_string()]
            )]
        );
        assert_eq!(r.file_headers.len(), 1);
        assert_eq!(r.file_headers[0].pattern, "/(?:sw\\.js$)");
        assert_eq!(r.headers.len(), 2);
        assert!(r.headers[0].if_empty && r.headers[0].value.starts_with("default-src 'self'"));
        assert!(r.headers[1].replace && r.headers[1].name == "Referrer-Policy");
        assert_eq!(r.deny.len(), 1);
    }

    #[test]
    fn rewrite_rules_translate() {
        let r = translate_all("RewriteEngine On\nRewriteRule ^v1/(.*)$ v1.php?p=$1 [QSA,L]\nRewriteRule ^old$ /new [R=301,L]\nRewriteRule ^x$ y.php?a=1 [L]\n", "");
        assert_eq!(r.rewrites.len(), 3);
        assert_eq!(
            (
                r.rewrites[0].regex.as_str(),
                r.rewrites[0].replacement.as_str(),
                r.rewrites[0].flag
            ),
            ("^/(?:v1/(.*)$)", "/v1.php?p=$1", "last")
        );
        assert_eq!(r.rewrites[1].flag, "permanent");
        assert_eq!(r.rewrites[2].replacement, "/y.php?a=1?");
        let sub = translate_all("RewriteRule ^(.*)$ index.php [L]", "app");
        assert_eq!(sub.rewrites[0].replacement, "/app/index.php");
    }

    #[test]
    fn php_overlap_check() {
        assert!(!may_match_php("(?:\\.(html|js|css|webmanifest)$)"));
        assert!(may_match_php("(?:\\.(js|php)$)"));
        assert!(may_match_php("(?<=x)y"), "unparseable counts as unsafe");
    }

    #[test]
    fn scan_walks_folders() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("data/sub")).unwrap();
        std::fs::create_dir_all(t.path().join("node_modules/x")).unwrap();
        std::fs::write(t.path().join("data/.htaccess"), "Require all denied").unwrap();
        std::fs::write(
            t.path().join("node_modules/x/.htaccess"),
            "Require all denied",
        )
        .unwrap();
        let r = scan(t.path());
        assert_eq!(r.len(), 1);
    }
}
