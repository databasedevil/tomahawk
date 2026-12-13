//! Translates the access-denying parts of Apache `.htaccess` files into nginx
//! locations, so folders and files a project protected under Apache stay
//! protected under Tomahawk.
//!
//! Translated:
//! - `Require all denied` / `Deny from all` at the top level of `X/.htaccess`
//!   → `location ^~ /X/ { deny all; return 404; }`
//! - `<Files>`, `<FilesMatch>` and `<Files ~>` blocks that deny
//!   → a case-insensitive regex location (applies to that folder and below)
//! - `RewriteRule <pattern> - [F]` (without RewriteCond) and
//!   `RedirectMatch 403|404 <pattern>` → regex locations
//!
//! Anything else (allow rules, `<Limit>` blocks, conditional rewrites) is ignored.
//! Translation errs on the side of denying more, never less.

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

/// Folders never searched for `.htaccess` files.
const SKIP_DIRS: &[&str] = &["node_modules", ".git", ".svn", "vendor", "bower_components"];

/// Find and translate every `.htaccess` below `docroot`.
pub fn scan(docroot: &Path) -> Vec<DenyRule> {
    let mut rules = Vec::new();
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
        let text = String::from_utf8_lossy(&bytes);
        let rel_dir = e
            .path()
            .parent()
            .and_then(|p| p.strip_prefix(docroot).ok())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        rules.extend(translate(&text, &rel_dir));
    }
    rules.sort_by(|a, b| rule_key(a).cmp(&rule_key(b)));
    rules.dedup_by(|a, b| rule_key(a) == rule_key(b));
    rules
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

/// Translate one `.htaccess` living in folder `rel_dir` ("" = site root).
pub fn translate(text: &str, rel_dir: &str) -> Vec<DenyRule> {
    let rel_dir = rel_dir.trim_matches('/');
    let where_ = if rel_dir.is_empty() {
        "/.htaccess".to_string()
    } else {
        format!("/{rel_dir}/.htaccess")
    };
    let mut out = Vec::new();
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
        let is_deny = lower.starts_with("require all denied")
            || (lower.starts_with("deny from") && lower.split_whitespace().nth(2) == Some("all"));

        if is_deny && !in_limit {
            match files {
                Some(re) => out.push(DenyRule::Regex {
                    pattern: file_regex(rel_dir, &re),
                    source: format!("{where_}: <Files…> {re}"),
                }),
                None if rel_dir.is_empty() => {
                    // A whole-site deny would take the site offline; leave it out.
                }
                None => out.push(DenyRule::Prefix {
                    path: format!("/{rel_dir}/"),
                    source: format!("{where_}: {line}"),
                }),
            }
            continue;
        }

        if lower.starts_with("rewritecond") {
            pending_cond = true;
            continue;
        }
        if lower.starts_with("rewriterule") {
            let had_cond = std::mem::take(&mut pending_cond);
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 4 && parts[2] == "-" && !had_cond {
                let flags = parts[3]
                    .trim_matches(|c| c == '[' || c == ']')
                    .to_ascii_lowercase();
                let forbids = flags.split(',').any(|f| {
                    matches!(
                        f.trim(),
                        "f" | "forbidden" | "g" | "gone" | "r=403" | "r=404"
                    )
                });
                let pat = unquote(parts[1]);
                if forbids && !pat.starts_with('!') {
                    out.push(DenyRule::Regex {
                        pattern: path_regex(rel_dir, pat),
                        source: format!("{where_}: {line}"),
                    });
                }
            }
            continue;
        }
        if lower.starts_with("redirectmatch") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 3 && matches!(parts[1], "403" | "404" | "410" | "forbidden" | "gone")
            {
                out.push(DenyRule::Regex {
                    pattern: unquote(parts[2]).to_string(),
                    source: format!("{where_}: {line}"),
                });
            }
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
