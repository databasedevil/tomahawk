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
    /// Uses PHP (has an index.php in its docroot or is a known PHP framework).
    pub uses_php: bool,
    pub url: String,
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
        // Hidden folders and names with no usable hostname characters are skipped.
        if name.starts_with('.') || crate::util::sanitize_site_name(&name).is_empty() {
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
    let uses_php =
        framework != "Static" && framework != "Node" || docroot.join("index.php").exists();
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
