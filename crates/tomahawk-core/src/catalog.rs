//! What can be installed, and where to download it from.
//!
//! Most components are discovered live from their official sources so new
//! versions show up without a Tomahawk update:
//!
//! | Component  | Source |
//! |------------|--------|
//! | PHP        | windows.php.net `releases.json` (NTS x64 builds, with sha256) |
//! | Node.js    | nodejs.org `dist/index.json` |
//! | MariaDB    | downloads.mariadb.org REST API |
//! | Composer   | getcomposer.org `versions` |
//! | Git        | git-for-windows GitHub releases (MinGit) |
//! | Adminer    | vrana/adminer GitHub releases |
//! | phpMyAdmin | phpmyadmin.net `version.json` |
//! | Nginx, PostgreSQL, MySQL | `catalog.json` (embedded, and optionally a remote copy) |
//!
//! A remote catalog (Settings → `catalog_url`) can add or replace entries for any
//! component, so an in-house mirror can serve every download.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComponentKind {
    Nginx,
    Php,
    Postgres,
    Mariadb,
    Mysql,
    Node,
    Composer,
    Git,
    Adminer,
    Phpmyadmin,
}

impl ComponentKind {
    pub const ALL: [ComponentKind; 10] = [
        Self::Nginx,
        Self::Php,
        Self::Postgres,
        Self::Mariadb,
        Self::Mysql,
        Self::Node,
        Self::Composer,
        Self::Git,
        Self::Adminer,
        Self::Phpmyadmin,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Nginx => "nginx",
            Self::Php => "php",
            Self::Postgres => "postgres",
            Self::Mariadb => "mariadb",
            Self::Mysql => "mysql",
            Self::Node => "node",
            Self::Composer => "composer",
            Self::Git => "git",
            Self::Adminer => "adminer",
            Self::Phpmyadmin => "phpmyadmin",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Nginx => "Nginx",
            Self::Php => "PHP",
            Self::Postgres => "PostgreSQL",
            Self::Mariadb => "MariaDB",
            Self::Mysql => "MySQL",
            Self::Node => "Node.js",
            Self::Composer => "Composer",
            Self::Git => "Git",
            Self::Adminer => "Adminer",
            Self::Phpmyadmin => "phpMyAdmin",
        }
    }

    /// Components where several versions are useful side by side.
    pub fn multi_version(self) -> bool {
        matches!(self, Self::Php | Self::Node | Self::Postgres)
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|k| k.id().eq_ignore_ascii_case(s))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub kind: ComponentKind,
    pub version: String,
    pub url: String,
    #[serde(default)]
    pub sha256: Option<String>,
    /// "LTS", "Stable", "Mainline", ...
    #[serde(default)]
    pub channel: Option<String>,
    /// Single file (composer.phar, adminer.php) rather than a zip.
    #[serde(default)]
    pub single_file: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CatalogEntry {
    version: String,
    url: String,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    channel: Option<String>,
}

const EMBEDDED_CATALOG: &str = include_str!("../catalog.json");

pub(crate) fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("Tomahawk/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60 * 30))
        .build()
        .expect("http client")
}

fn get_json(url: &str) -> Result<Value> {
    let resp = http()
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .with_context(|| format!("could not reach {url}"))?
        .error_for_status()?;
    Ok(resp.json()?)
}

fn parse_catalog(text: &str, kind: ComponentKind) -> Result<Vec<Release>> {
    let all: BTreeMap<String, Vec<CatalogEntry>> = serde_json::from_str(text)?;
    Ok(all
        .get(kind.id())
        .map(|entries| {
            entries
                .iter()
                .map(|e| Release {
                    kind,
                    version: e.version.clone(),
                    url: e.url.clone(),
                    sha256: e.sha256.clone(),
                    channel: e.channel.clone(),
                    single_file: single_file_name(kind),
                })
                .collect()
        })
        .unwrap_or_default())
}

fn single_file_name(kind: ComponentKind) -> Option<String> {
    match kind {
        ComponentKind::Composer => Some("composer.phar".into()),
        ComponentKind::Adminer => Some("adminer.php".into()),
        _ => None,
    }
}

/// List installable releases for a component, newest first.
pub fn available(kind: ComponentKind, remote_catalog: Option<&str>) -> Result<Vec<Release>> {
    // A remote (in-house) catalog wins when it lists this component.
    if let Some(url) = remote_catalog.filter(|u| !u.trim().is_empty()) {
        let text = http().get(url).send()?.error_for_status()?.text()?;
        let list = parse_catalog(&text, kind)?;
        if !list.is_empty() {
            return Ok(sorted(list));
        }
    }
    let list = match kind {
        ComponentKind::Php => php_releases()?,
        ComponentKind::Node => node_releases()?,
        ComponentKind::Mariadb => mariadb_releases()?,
        ComponentKind::Composer => composer_releases()?,
        ComponentKind::Git => mingit_releases()?,
        ComponentKind::Adminer => adminer_releases()?,
        ComponentKind::Phpmyadmin => phpmyadmin_releases()?,
        ComponentKind::Nginx | ComponentKind::Postgres | ComponentKind::Mysql => {
            parse_catalog(EMBEDDED_CATALOG, kind)?
        }
    };
    Ok(sorted(list))
}

fn sorted(mut list: Vec<Release>) -> Vec<Release> {
    list.sort_by(|a, b| crate::util::cmp_versions(&b.version, &a.version));
    list.dedup_by(|a, b| a.version == b.version);
    list
}

// ---------------------------------------------------------------- PHP

fn php_releases() -> Result<Vec<Release>> {
    let base = "https://windows.php.net/downloads/releases/";
    let json = get_json(&format!("{base}releases.json"))?;
    parse_php_releases(&json, base)
}

pub(crate) fn parse_php_releases(json: &Value, base: &str) -> Result<Vec<Release>> {
    let mut out = Vec::new();
    let obj = json.as_object().context("unexpected releases.json")?;
    for (_minor, info) in obj {
        let Some(version) = info.get("version").and_then(Value::as_str) else {
            continue;
        };
        let Some(map) = info.as_object() else {
            continue;
        };
        // Pick the non-thread-safe x64 build (used with FastCGI), newest compiler first.
        let mut builds: Vec<(&String, &Value)> = map
            .iter()
            .filter(|(k, _)| k.starts_with("nts-") && k.ends_with("-x64"))
            .collect();
        builds.sort_by(|a, b| b.0.cmp(a.0));
        if let Some((_, build)) = builds.first() {
            if let Some(path) = build.pointer("/zip/path").and_then(Value::as_str) {
                out.push(Release {
                    kind: ComponentKind::Php,
                    version: version.to_string(),
                    url: format!("{base}{path}"),
                    sha256: build
                        .pointer("/zip/sha256")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    channel: None,
                    single_file: None,
                });
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- Node.js

fn node_releases() -> Result<Vec<Release>> {
    let json = get_json("https://nodejs.org/dist/index.json")?;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for r in json.as_array().context("unexpected node index")? {
        let Some(v) = r.get("version").and_then(Value::as_str) else {
            continue;
        };
        let has_zip = r
            .get("files")
            .and_then(Value::as_array)
            .is_some_and(|f| f.iter().any(|x| x.as_str() == Some("win-x64-zip")));
        if !has_zip {
            continue;
        }
        let major = crate::util::major_of(v.trim_start_matches('v'));
        let lts = r.get("lts").and_then(Value::as_str);
        // Latest of each LTS line plus the newest "current" line.
        if seen.contains(&major) || (lts.is_none() && !out.is_empty()) {
            continue;
        }
        seen.insert(major);
        out.push(Release {
            kind: ComponentKind::Node,
            version: v.trim_start_matches('v').to_string(),
            url: format!("https://nodejs.org/dist/{v}/node-{v}-win-x64.zip"),
            sha256: None,
            channel: Some(
                lts.map(|n| format!("LTS · {n}"))
                    .unwrap_or_else(|| "Current".into()),
            ),
            single_file: None,
        });
        if out.len() >= 4 {
            break;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- MariaDB

fn mariadb_releases() -> Result<Vec<Release>> {
    let api = "https://downloads.mariadb.org/rest-api/mariadb/";
    let majors = get_json(api)?;
    let mut out = Vec::new();
    let list = majors
        .get("major_releases")
        .and_then(Value::as_array)
        .context("unexpected MariaDB API response")?;
    for m in list
        .iter()
        .filter(|m| m.get("release_status").and_then(Value::as_str) == Some("Stable"))
        .take(4)
    {
        let Some(id) = m.get("release_id").and_then(Value::as_str) else {
            continue;
        };
        let support = m.get("release_support_type").and_then(Value::as_str);
        let Ok(latest) = get_json(&format!("{api}{id}/latest/")) else {
            continue;
        };
        if let Some((version, url, sha)) = find_mariadb_zip(&latest) {
            out.push(Release {
                kind: ComponentKind::Mariadb,
                version,
                url,
                sha256: sha,
                channel: support.map(|s| {
                    if s.contains("Long") {
                        "LTS".into()
                    } else {
                        s.into()
                    }
                }),
                single_file: None,
            });
        }
    }
    Ok(out)
}

/// Walk the JSON for a `*-winx64.zip` file entry.
fn find_mariadb_zip(v: &Value) -> Option<(String, String, Option<String>)> {
    match v {
        Value::Object(map) => {
            if let (Some(name), Some(url)) = (
                map.get("file_name").and_then(Value::as_str),
                map.get("file_download_url").and_then(Value::as_str),
            ) {
                if name.ends_with("-winx64.zip") && !name.contains("debug") {
                    let version = name
                        .trim_start_matches("mariadb-")
                        .trim_end_matches("-winx64.zip")
                        .to_string();
                    let sha = map
                        .get("checksum")
                        .and_then(|c| c.get("sha256sum"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    return Some((version, url.to_string(), sha));
                }
            }
            map.values().find_map(find_mariadb_zip)
        }
        Value::Array(a) => a.iter().find_map(find_mariadb_zip),
        _ => None,
    }
}

// ---------------------------------------------------------------- Composer

fn composer_releases() -> Result<Vec<Release>> {
    let json = get_json("https://getcomposer.org/versions")?;
    let mut out = Vec::new();
    for (channel, label) in [("stable", "Stable"), ("2.2", "LTS (PHP 5.3+)")] {
        if let Some(first) = json
            .get(channel)
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        {
            if let (Some(path), Some(version)) = (
                first.get("path").and_then(Value::as_str),
                first.get("version").and_then(Value::as_str),
            ) {
                out.push(Release {
                    kind: ComponentKind::Composer,
                    version: version.to_string(),
                    url: format!("https://getcomposer.org{path}"),
                    sha256: None,
                    channel: Some(label.into()),
                    single_file: single_file_name(ComponentKind::Composer),
                });
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- GitHub-hosted

fn github_latest(repo: &str) -> Result<Value> {
    get_json(&format!(
        "https://api.github.com/repos/{repo}/releases/latest"
    ))
}

fn mingit_releases() -> Result<Vec<Release>> {
    let rel = github_latest("git-for-windows/git")?;
    let assets = rel
        .get("assets")
        .and_then(Value::as_array)
        .context("no assets")?;
    let asset = assets
        .iter()
        .find(|a| {
            let n = a.get("name").and_then(Value::as_str).unwrap_or("");
            n.starts_with("MinGit-") && n.ends_with("-64-bit.zip") && !n.contains("busybox")
        })
        .context("MinGit 64-bit zip not found in latest release")?;
    let name = asset["name"].as_str().unwrap_or_default();
    let version = name
        .trim_start_matches("MinGit-")
        .trim_end_matches("-64-bit.zip")
        .to_string();
    Ok(vec![Release {
        kind: ComponentKind::Git,
        version,
        url: asset["browser_download_url"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        sha256: None,
        channel: Some("Latest".into()),
        single_file: None,
    }])
}

fn adminer_releases() -> Result<Vec<Release>> {
    let rel = github_latest("vrana/adminer")?;
    let tag = rel
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let version = tag.trim_start_matches('v').to_string();
    let assets = rel
        .get("assets")
        .and_then(Value::as_array)
        .context("no assets")?;
    // The full multi-database, multi-language build is "adminer-X.Y.Z.php".
    let wanted = format!("adminer-{version}.php");
    let asset = assets
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(wanted.as_str()))
        .context("Adminer asset not found")?;
    Ok(vec![Release {
        kind: ComponentKind::Adminer,
        version,
        url: asset["browser_download_url"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        sha256: None,
        channel: Some("Latest".into()),
        single_file: single_file_name(ComponentKind::Adminer),
    }])
}

fn phpmyadmin_releases() -> Result<Vec<Release>> {
    let json = get_json("https://www.phpmyadmin.net/home_page/version.json")?;
    let version = json
        .get("version")
        .and_then(Value::as_str)
        .context("no version")?
        .to_string();
    Ok(vec![Release {
        kind: ComponentKind::Phpmyadmin,
        url: format!("https://files.phpmyadmin.net/phpMyAdmin/{version}/phpMyAdmin-{version}-all-languages.zip"),
        version,
        sha256: None,
        channel: Some("Latest".into()),
        single_file: None,
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_parses() {
        for kind in [
            ComponentKind::Nginx,
            ComponentKind::Postgres,
            ComponentKind::Mysql,
        ] {
            let list = parse_catalog(EMBEDDED_CATALOG, kind).unwrap();
            assert!(!list.is_empty(), "{kind:?} missing from catalog.json");
        }
    }

    #[test]
    fn php_release_json_picks_nts_x64() {
        let json: Value = serde_json::json!({
            "8.4": {
                "version": "8.4.15",
                "ts-vs17-x64": { "zip": { "path": "php-8.4.15-Win32-vs17-x64.zip" } },
                "nts-vs17-x86": { "zip": { "path": "php-8.4.15-nts-Win32-vs17-x86.zip" } },
                "nts-vs17-x64": { "zip": { "path": "php-8.4.15-nts-Win32-vs17-x64.zip", "sha256": "abc" } }
            }
        });
        let r = parse_php_releases(&json, "https://x/").unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].url, "https://x/php-8.4.15-nts-Win32-vs17-x64.zip");
        assert_eq!(r[0].sha256.as_deref(), Some("abc"));
    }

    #[test]
    fn mariadb_zip_found_in_nested_json() {
        let json = serde_json::json!({"releases": {"11.8.5": {"files": [
            {"file_name": "mariadb-11.8.5-winx64.msi", "file_download_url": "u1"},
            {"file_name": "mariadb-11.8.5-winx64.zip", "file_download_url": "u2", "checksum": {"sha256sum": "s"}}
        ]}}});
        let (v, u, s) = find_mariadb_zip(&json).unwrap();
        assert_eq!(
            (v.as_str(), u.as_str(), s.as_deref()),
            ("11.8.5", "u2", Some("s"))
        );
    }
}
