//! Java runtimes for Minecraft servers: Eclipse Temurin JREs from Adoptium, one folder per
//! major version under `bin\java\<major>`, fetched the first time a server needs one.

use super::net::{self, Hash};
use crate::layout::Layout;
use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MARKER: &str = ".tomahawk-java.json";
static INSTALLING: Mutex<()> = Mutex::new(());

pub fn root(layout: &Layout) -> PathBuf {
    layout.bin().join("java")
}

fn exe_in(dir: &Path) -> PathBuf {
    dir.join("bin")
        .join(if cfg!(windows) { "java.exe" } else { "java" })
}

/// Installed runtimes: (major, exact version).
pub fn installed(layout: &Layout) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = std::fs::read_dir(root(layout))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let major: u32 = e.file_name().to_string_lossy().parse().ok()?;
            let text = std::fs::read_to_string(e.path().join(MARKER)).ok()?;
            let v: serde_json::Value = serde_json::from_str(&text).ok()?;
            Some((major, v["version"].as_str().unwrap_or("").to_string()))
        })
        .collect();
    out.sort();
    out
}

/// A Java that is already here, without downloading anything.
pub fn find(layout: &Layout, major: u32) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TOMAHAWK_JAVA") {
        return Some(PathBuf::from(p));
    }
    let dir = root(layout).join(major.to_string());
    if dir.join(MARKER).exists() && exe_in(&dir).exists() {
        return Some(exe_in(&dir));
    }
    if !cfg!(windows) {
        // Development on Linux/macOS: use the system Java.
        return which("java");
    }
    None
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// The java executable for `major`, downloading Temurin first if needed.
pub fn ensure(layout: &Layout, major: u32, status: &dyn Fn(String)) -> Result<PathBuf> {
    if let Some(p) = find(layout, major) {
        return Ok(p);
    }
    let _one_at_a_time = INSTALLING.lock().unwrap();
    if let Some(p) = find(layout, major) {
        return Ok(p);
    }
    status(format!("Finding Java {major}…"));
    let api = format!(
        "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture=x64&image_type=jre&os=windows&vendor=eclipse"
    );
    let assets = net::get_json(&api)?;
    let first = assets
        .as_array()
        .and_then(|a| a.first())
        .ok_or_else(|| anyhow!("Adoptium has no Java {major} for Windows"))?;
    let pkg = &first["binary"]["package"];
    let link = pkg["link"]
        .as_str()
        .ok_or_else(|| anyhow!("Adoptium gave no download for Java {major}"))?;
    let version = first["release_name"].as_str().unwrap_or("").to_string();
    let hash = pkg["checksum"].as_str().map(|s| Hash::Sha256(s.into()));

    std::fs::create_dir_all(layout.tmp())?;
    let zip = layout.tmp().join(format!("java-{major}.zip"));
    net::download(link, &zip, hash.as_ref(), &|done, total| {
        status(match total {
            Some(t) if t > 0 => format!("Downloading Java {major}… {}%", done * 100 / t),
            _ => format!("Downloading Java {major}… {} MB", done / 1_048_576),
        })
    })
    .with_context(|| format!("downloading Java {major}"))?;
    status(format!("Unpacking Java {major}…"));
    let dest = root(layout).join(major.to_string());
    let staging = dest.with_extension("partial");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    crate::install::extract_zip(&zip, &staging)?;
    let _ = std::fs::remove_file(&zip);
    std::fs::write(
        staging.join(MARKER),
        serde_json::json!({ "version": version, "url": link }).to_string(),
    )?;
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&staging, &dest)?;
    Ok(exe_in(&dest))
}

pub fn remove(layout: &Layout, major: u32) -> Result<()> {
    let dir = root(layout).join(major.to_string());
    if dir.exists() {
        std::fs::remove_dir_all(&dir)
            .with_context(|| format!("removing Java {major} (is a server using it?)"))?;
    }
    Ok(())
}
