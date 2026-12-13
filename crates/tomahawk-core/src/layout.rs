//! Where everything lives on disk. Default root is `C:\Tomahawk`.
//!
//! ```text
//! C:\Tomahawk
//! ├─ bin\<component>\<version>\   downloaded components (nginx, php, postgres, ...)
//! ├─ bin\shims\                   php.cmd, composer.cmd, node.cmd ... (optional PATH entry)
//! ├─ data\<engine>\<major>\       database data directories
//! ├─ etc\                         generated configs (nginx, php.ini, my.ini) and tls
//! ├─ logs\                        service logs
//! ├─ tmp\                         downloads and scratch
//! ├─ var\nginx\                   nginx prefix (temp + pid)
//! ├─ www\<site>\                  your sites -> <site>.test
//! └─ tomahawk.json                settings
//! ```

use crate::catalog::ComponentKind;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Layout {
    pub root: PathBuf,
}

impl Layout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn default_root() -> PathBuf {
        if let Ok(p) = std::env::var("TOMAHAWK_ROOT") {
            return PathBuf::from(p);
        }
        if cfg!(windows) {
            PathBuf::from(r"C:\Tomahawk")
        } else {
            dirs_home().join("tomahawk")
        }
    }

    pub fn settings_file(&self) -> PathBuf {
        self.root.join("tomahawk.json")
    }
    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }
    pub fn component_dir(&self, kind: ComponentKind) -> PathBuf {
        self.bin().join(kind.id())
    }
    pub fn component_version_dir(&self, kind: ComponentKind, version: &str) -> PathBuf {
        self.component_dir(kind).join(version)
    }
    pub fn shims(&self) -> PathBuf {
        self.bin().join("shims")
    }
    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }
    pub fn etc(&self) -> PathBuf {
        self.root.join("etc")
    }
    pub fn nginx_etc(&self) -> PathBuf {
        self.etc().join("nginx")
    }
    pub fn nginx_sites(&self) -> PathBuf {
        self.nginx_etc().join("sites")
    }
    pub fn nginx_prefix(&self) -> PathBuf {
        self.root.join("var").join("nginx")
    }
    pub fn php_etc(&self, version: &str) -> PathBuf {
        self.etc().join("php").join(version)
    }
    pub fn tls(&self) -> PathBuf {
        self.etc().join("tls")
    }
    pub fn ca_bundle(&self) -> PathBuf {
        self.tls().join("cacert.pem")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }
    pub fn landing(&self) -> PathBuf {
        self.etc().join("landing")
    }

    /// Create the skeleton directories.
    pub fn ensure(&self, www: &Path) -> std::io::Result<()> {
        for d in [
            self.bin(),
            self.shims(),
            self.data(),
            self.nginx_sites(),
            self.nginx_prefix().join("logs"),
            self.nginx_prefix().join("temp"),
            self.tls().join("sites"),
            self.logs(),
            self.logs().join("sites"),
            self.tmp(),
            self.landing(),
            www.to_path_buf(),
        ] {
            std::fs::create_dir_all(d)?;
        }
        Ok(())
    }
}

fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}
