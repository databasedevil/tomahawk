//! Sites are the folders inside the web root. `www\shop` becomes `https://shop.test`.

use crate::settings::Settings;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct Site {
    pub name: String,
    pub domain: String,
    pub path: PathBuf,
    /// Folder nginx serves (the site folder or e.g. its `public` sub-folder).
    pub docroot: PathBuf,
    pub docroot_auto: bool,
    pub framework: &'static str,
    /// PHP version this site runs on (None = no PHP installed yet).
    pub php: Option<String>,
    pub php_is_default: bool,
    pub https: bool,
    pub is_git: bool,
    /// Uses PHP: any .php file in the web root or one folder below it.
    pub uses_php: bool,
    /// Has index.php in the web root, so unknown paths go to it (Laravel,
    /// WordPress...). Sites with index.html + api.php don't get this fallback.
    pub front_controller: bool,
    /// PHP output is streamed (no nginx buffering).
    pub streaming: bool,
    /// Folders exempt from the default deny list.
    pub allow_dirs: Vec<String>,
    /// Parked: nothing is served and no code runs.
    pub parked: bool,
    pub url: String,
    /// Shared through Tailscale.
    pub share: Option<crate::tailscale::Share>,
}

/// True if `dir` or any folder directly inside it holds a .php file.
pub fn has_php_files(dir: &Path) -> bool {
    let is_php = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("php"));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut subdirs = Vec::new();
    for e in entries.filter_map(Result::ok) {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_file() && is_php(&p) => return true,
            Ok(t) if t.is_dir() => subdirs.push(p),
            _ => {}
        }
    }
    subdirs.iter().any(|d| {
        std::fs::read_dir(d)
            .map(|it| {
                it.filter_map(Result::ok)
                    .any(|e| e.file_type().is_ok_and(|t| t.is_file()) && is_php(&e.path()))
            })
            .unwrap_or(false)
    })
}

/// Sub-folders commonly used as the public web root, checked in order.
const DOCROOT_CANDIDATES: &[&str] = &["public", "web", "public_html", "htdocs", "dist"];

pub fn detect_framework(dir: &Path) -> &'static str {
    let has = |p: &str| dir.join(p).exists();
    if has("artisan") {
        "Laravel"
    } else if has("bin/console") && has("symfony.lock") {
        "Symfony"
    } else if has("wp-config.php") || has("wp-login.php") || has("public/wp-login.php") {
        "WordPress"
    } else if has("craft") {
        "Craft CMS"
    } else if has("bin/magento") {
        "Magento"
    } else if has("core/lib/Drupal.php") || has("web/core/lib/Drupal.php") {
        "Drupal"
    } else if has("spark") && has("app/Config") {
        "CodeIgniter"
    } else if has("composer.json") {
        "PHP"
    } else if has("package.json") {
        "Node"
    } else if has("index.php") {
        "PHP"
    } else {
        "Static"
    }
}

fn detect_docroot(dir: &Path) -> Option<&'static str> {
    // WordPress keeps index.php at the top even if a "public" folder exists.
    if dir.join("wp-login.php").exists()
        || dir.join("index.php").exists() && !dir.join("artisan").exists()
    {
        return None;
    }
    DOCROOT_CANDIDATES
        .iter()
        .copied()
        .find(|c| dir.join(c).is_dir())
}

pub fn scan(settings: &Settings, default_php: Option<&str>, installed_php: &[String]) -> Vec<Site> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&settings.www_dir) else {
        return out;
    };
    for e in entries.filter_map(Result::ok) {
        let path = e.path();
        if !path.is_dir() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        // Hidden folders, "_"-prefixed folders (such as _shared) and names with no
        // usable hostname characters are not sites.
        if name.starts_with('.')
            || name.starts_with('_')
            || crate::util::sanitize_site_name(&name).is_empty()
        {
            continue;
        }
        out.push(build(settings, &name, &path, default_php, installed_php));
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn build(
    settings: &Settings,
    name: &str,
    path: &Path,
    default_php: Option<&str>,
    installed_php: &[String],
) -> Site {
    let host = crate::util::sanitize_site_name(name);
    let ov = settings.sites.get(name).cloned().unwrap_or_default();
    let (docroot, docroot_auto) = match ov.docroot.as_deref().filter(|d| !d.trim().is_empty()) {
        Some(d) => (path.join(d), false),
        None => match detect_docroot(path) {
            Some(d) => (path.join(d), true),
            None => (path.to_path_buf(), true),
        },
    };
    let framework = detect_framework(path);
    let front_controller = docroot.join("index.php").is_file();
    let uses_php = front_controller || has_php_files(&docroot);
    let framework = if framework == "Static" && uses_php {
        "PHP"
    } else {
        framework
    };
    // A site pinned to a PHP version that was later uninstalled falls back to the default.
    let pinned = ov.php.filter(|v| installed_php.contains(v));
    let php = pinned.clone().or_else(|| default_php.map(str::to_string));
    let https = ov.https.unwrap_or(settings.https_default);
    let domain = format!("{host}.{}", settings.tld);
    let url = if https {
        port_url("https", &domain, settings.https_port, 443)
    } else {
        port_url("http", &domain, settings.http_port, 80)
    };
    Site {
        name: name.to_string(),
        domain,
        is_git: path.join(".git").exists(),
        path: path.to_path_buf(),
        docroot,
        docroot_auto,
        framework,
        php_is_default: pinned.is_none(),
        php,
        https,
        uses_php,
        front_controller,
        streaming: ov.streaming.unwrap_or(false),
        allow_dirs: ov.allow_dirs.clone(),
        parked: ov.parked,
        share: ov.share.clone(),
        url,
    }
}

fn port_url(scheme: &str, host: &str, port: u16, default: u16) -> String {
    if port == default {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laravel_serves_public() {
        let t = tempfile::tempdir().unwrap();
        let mut s = Settings::defaults_for(t.path());
        s.www_dir = t.path().to_path_buf();
        let site = t.path().join("shop");
        std::fs::create_dir_all(site.join("public")).unwrap();
        std::fs::write(site.join("artisan"), "").unwrap();
        std::fs::write(site.join("public/index.php"), "").unwrap();
        let list = scan(&s, Some("8.4.1"), &["8.4.1".into()]);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].framework, "Laravel");
        assert!(list[0].docroot.ends_with("public"));
        assert_eq!(list[0].url, "https://shop.test");
        assert!(list[0].uses_php);
    }

    #[test]
    fn static_site_without_php() {
        let t = tempfile::tempdir().unwrap();
        let mut s = Settings::defaults_for(t.path());
        s.www_dir = t.path().to_path_buf();
        std::fs::create_dir_all(t.path().join("docs")).unwrap();
        std::fs::write(t.path().join("docs/index.html"), "").unwrap();
        let list = scan(&s, None, &[]);
        assert_eq!(list[0].framework, "Static");
        assert!(!list[0].uses_php);
    }
}
