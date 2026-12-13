//! Downloading, verifying and unpacking components into `bin\<kind>\<version>`.

use crate::catalog::{ComponentKind, Release};
use crate::layout::Layout;
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MARKER: &str = ".tomahawk-installed";

/// Installed versions per component, newest first.
pub fn installed(layout: &Layout) -> BTreeMap<ComponentKind, Vec<String>> {
    let mut map = BTreeMap::new();
    for kind in ComponentKind::ALL {
        let mut versions: Vec<String> = std::fs::read_dir(layout.component_dir(kind))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.path().join(MARKER).exists())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        versions.sort_by(|a, b| crate::util::cmp_versions(b, a));
        map.insert(kind, versions);
    }
    map
}

pub fn is_installed(layout: &Layout, kind: ComponentKind, version: &str) -> bool {
    layout
        .component_version_dir(kind, version)
        .join(MARKER)
        .exists()
}

/// Download (or copy, for a local path) a release and unpack it.
/// `progress(done_bytes, total_bytes)` is called during the download.
pub fn install(
    layout: &Layout,
    release: &Release,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<PathBuf> {
    let dest = layout.component_version_dir(release.kind, &release.version);
    if dest.join(MARKER).exists() {
        return Ok(dest);
    }
    std::fs::create_dir_all(layout.tmp())?;
    let file_name = release
        .single_file
        .clone()
        .unwrap_or_else(|| format!("{}-{}.zip", release.kind.id(), release.version));
    let download = layout.tmp().join(format!(
        "{}-{}.download",
        release.kind.id(),
        release.version
    ));

    fetch(&release.url, &download, progress)
        .with_context(|| format!("downloading {} {}", release.kind.label(), release.version))?;

    if let Some(expected) = &release.sha256 {
        let actual = sha256_file(&download)?;
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            let _ = std::fs::remove_file(&download);
            bail!(
                "checksum mismatch for {} {} (download corrupted or tampered)",
                release.kind.label(),
                release.version
            );
        }
    }

    let staging = dest.with_extension("partial");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;

    if release.single_file.is_some() {
        std::fs::copy(&download, staging.join(&file_name))?;
    } else {
        extract_zip(&download, &staging).with_context(|| format!("unpacking {}", release.url))?;
    }
    let _ = std::fs::remove_file(&download);

    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&staging, &dest)?;
    std::fs::write(
        dest.join(MARKER),
        serde_json::to_string_pretty(
            &serde_json::json!({ "version": release.version, "url": release.url }),
        )?,
    )?;
    Ok(dest)
}

pub fn uninstall(layout: &Layout, kind: ComponentKind, version: &str) -> Result<()> {
    let dir = layout.component_version_dir(kind, version);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    Ok(())
}

fn fetch(url: &str, dest: &Path, progress: &dyn Fn(u64, Option<u64>)) -> Result<()> {
    // Local files (an in-house share, or a zip the user picked) are copied.
    let local = Path::new(url);
    if local.is_file() {
        let total = local.metadata()?.len();
        std::fs::copy(local, dest)?;
        progress(total, Some(total));
        return Ok(());
    }
    let mut resp = crate::catalog::http().get(url).send()?.error_for_status()?;
    let total = resp.content_length();
    let mut out = File::create(dest)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    let mut last = std::time::Instant::now();
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done += n as u64;
        if last.elapsed().as_millis() > 200 {
            progress(done, total);
            last = std::time::Instant::now();
        }
    }
    out.flush()?;
    progress(done, total);
    Ok(())
}

pub fn sha256_bytes(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Extract a zip, dropping a single shared top-level folder if there is one
/// (e.g. `nginx-1.30.9/`, `pgsql/`, `node-v24.1.0-win-x64/`).
pub fn extract_zip(zip_path: &Path, dest: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(zip_path)?)?;

    let mut tops = std::collections::BTreeSet::new();
    let mut all_nested = true;
    for i in 0..archive.len() {
        let f = archive.by_index(i)?;
        let Some(p) = f.enclosed_name() else { continue };
        let mut comps = p.components();
        if let Some(first) = comps.next() {
            tops.insert(first.as_os_str().to_owned());
            if comps.next().is_none() && !f.is_dir() {
                all_nested = false; // a file sits at the root
            }
        }
    }
    let strip = all_nested && tops.len() == 1;

    for i in 0..archive.len() {
        let mut f = archive.by_index(i)?;
        let Some(p) = f.enclosed_name() else { continue };
        let rel: PathBuf = if strip {
            p.components().skip(1).collect()
        } else {
            p
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = dest.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut w = File::create(&out)?;
            std::io::copy(&mut f, &mut w)?;
        }
    }
    Ok(())
}

/// Mozilla CA bundle (for PHP's curl/openssl) plus Tomahawk's own CA, so PHP
/// can call other local https sites without errors.
pub fn ensure_ca_bundle(layout: &Layout) -> Result<()> {
    let mozilla = layout.tls().join("mozilla-cacert.pem");
    if !mozilla.exists() {
        std::fs::create_dir_all(layout.tls())?;
        let text = crate::catalog::http()
            .get("https://curl.se/ca/cacert.pem")
            .send()?
            .error_for_status()?
            .text()?;
        std::fs::write(&mozilla, text)?;
    }
    let mut bundle = std::fs::read_to_string(&mozilla)?;
    let ca = layout.tls().join("ca.crt");
    if let Ok(ca_pem) = std::fs::read_to_string(ca) {
        bundle.push_str("\n# Tomahawk local CA\n");
        bundle.push_str(&ca_pem);
    }
    std::fs::write(layout.ca_bundle(), bundle)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_zip(path: &Path, files: &[&str]) {
        let mut z = zip::ZipWriter::new(File::create(path).unwrap());
        for f in files {
            z.start_file(*f, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"x").unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn strips_single_top_folder() {
        let t = tempfile::tempdir().unwrap();
        let zp = t.path().join("a.zip");
        make_zip(
            &zp,
            &["nginx-1.30.9/nginx.exe", "nginx-1.30.9/conf/mime.types"],
        );
        let out = t.path().join("out");
        extract_zip(&zp, &out).unwrap();
        assert!(out.join("nginx.exe").exists());
        assert!(out.join("conf/mime.types").exists());
    }

    #[test]
    fn keeps_flat_zip_layout() {
        let t = tempfile::tempdir().unwrap();
        let zp = t.path().join("b.zip");
        make_zip(&zp, &["php.exe", "ext/php_curl.dll"]);
        let out = t.path().join("out");
        extract_zip(&zp, &out).unwrap();
        assert!(out.join("php.exe").exists());
        assert!(out.join("ext/php_curl.dll").exists());
    }
}
