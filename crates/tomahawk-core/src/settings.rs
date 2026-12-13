//! User settings, stored as `tomahawk.json` in the Tomahawk root.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbEngine {
    Postgres,
    Mariadb,
    Mysql,
}

impl DbEngine {
    pub const ALL: [DbEngine; 3] = [Self::Postgres, Self::Mariadb, Self::Mysql];
    pub fn id(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Mariadb => "mariadb",
            Self::Mysql => "mysql",
        }
    }
    pub fn kind(self) -> crate::catalog::ComponentKind {
        use crate::catalog::ComponentKind as K;
        match self {
            Self::Postgres => K::Postgres,
            Self::Mariadb => K::Mariadb,
            Self::Mysql => K::Mysql,
        }
    }
    pub fn label(self) -> &'static str {
        self.kind().label()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct DbConfig {
    /// Run this engine when "Start all" is pressed.
    pub enabled: bool,
    /// Installed version to run (None = newest installed).
    pub version: Option<String>,
    pub port: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SiteOverride {
    /// PHP version for this site (None = default PHP).
    pub php: Option<String>,
    /// Serve over HTTPS (None = global default).
    pub https: Option<bool>,
    /// Sub-folder to serve, e.g. "public" (None = auto-detect).
    pub docroot: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folder whose sub-folders become sites.
    pub www_dir: PathBuf,
    /// Top-level domain for sites: `<folder>.<tld>`.
    pub tld: String,
    pub http_port: u16,
    pub https_port: u16,
    /// Serve sites over HTTPS by default (HTTP redirects to HTTPS).
    pub https_default: bool,

    pub nginx_version: Option<String>,
    pub php_default: Option<String>,
    /// php-cgi processes per PHP version (php-cgi handles one request at a time on Windows).
    pub php_workers: u8,
    pub php_base_port: u16,
    pub node_version: Option<String>,

    pub primary_db: DbEngine,
    pub databases: BTreeMap<String, DbConfig>,

    /// Serve Adminer at adminer.<tld> (off by default).
    pub adminer: bool,
    /// Serve phpMyAdmin at phpmyadmin.<tld> (off by default; MariaDB/MySQL only).
    pub phpmyadmin: bool,

    /// Start services when Tomahawk opens.
    pub auto_start: bool,
    /// Optional URL of an in-house catalog.json that adds or replaces download sources.
    pub catalog_url: Option<String>,
    /// Use a Git found on PATH instead of the bundled MinGit when both exist.
    pub prefer_system_git: bool,
    /// The local certificate authority has been added to the Windows trust store.
    pub ca_trusted: bool,
    /// bin\shims has been added to the user PATH.
    pub path_integration: bool,

    pub sites: BTreeMap<String, SiteOverride>,
}

impl Settings {
    pub fn defaults_for(root: &Path) -> Self {
        let mut databases = BTreeMap::new();
        databases.insert(
            "postgres".into(),
            DbConfig {
                enabled: true,
                version: None,
                port: 5432,
            },
        );
        databases.insert(
            "mariadb".into(),
            DbConfig {
                enabled: false,
                version: None,
                port: 3306,
            },
        );
        databases.insert(
            "mysql".into(),
            DbConfig {
                enabled: false,
                version: None,
                port: 3307,
            },
        );
        Self {
            www_dir: root.join("www"),
            tld: "test".into(),
            http_port: 80,
            https_port: 443,
            https_default: true,
            nginx_version: None,
            php_default: None,
            php_workers: 4,
            php_base_port: 9100,
            node_version: None,
            primary_db: DbEngine::Postgres,
            databases,
            adminer: false,
            phpmyadmin: false,
            auto_start: false,
            catalog_url: None,
            prefer_system_git: true,
            ca_trusted: false,
            path_integration: false,
            sites: BTreeMap::new(),
        }
    }

    pub fn db(&self, engine: DbEngine) -> DbConfig {
        self.databases
            .get(engine.id())
            .cloned()
            .unwrap_or(DbConfig {
                enabled: false,
                version: None,
                port: match engine {
                    DbEngine::Postgres => 5432,
                    DbEngine::Mariadb => 3306,
                    DbEngine::Mysql => 3307,
                },
            })
    }

    pub fn load_or_default(path: &Path, root: &Path) -> Result<Self> {
        if path.exists() {
            let text = std::fs::read_to_string(path)?;
            let mut s: Settings = serde_json::from_str(&text)?;
            if s.www_dir.as_os_str().is_empty() {
                s.www_dir = root.join("www");
            }
            Ok(s)
        } else {
            Ok(Self::defaults_for(root))
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self::defaults_for(&crate::layout::Layout::default_root())
    }
}

