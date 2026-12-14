//! Downloads for TomaCraft: one HTTP client with a User-Agent that names Tomahawk and
//! where to reach its makers (PaperMC and Modrinth ask for that), checksums, and progress.

use anyhow::{bail, Context, Result};
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

pub const USER_AGENT: &str = concat!(
    "DigitalSerpent-Tomahawk/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/databasedevil/tomahawk-releases)"
);

/// minecraft.net turns away clients that don't look like a browser.
const BROWSER_AGENT: &str = concat!(
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Tomahawk/",
    env!("CARGO_PKG_VERSION")
);

pub fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(60 * 30))
        .build()
        .expect("http client")
}

pub fn get_json(url: &str) -> Result<Value> {
    let resp = client()
        .get(url)
        .timeout(Duration::from_secs(40))
        .send()
        .with_context(|| format!("could not reach {}", host_of(url)))?;
    if !resp.status().is_success() {
        bail!("{} answered {}", host_of(url), resp.status());
    }
    resp.json()
        .with_context(|| format!("unexpected reply from {}", host_of(url)))
}

pub fn get_text(url: &str) -> Result<String> {
    let resp = client()
        .get(url)
        .timeout(Duration::from_secs(40))
        .send()
        .with_context(|| format!("could not reach {}", host_of(url)))?;
    if !resp.status().is_success() {
        bail!("{} answered {}", host_of(url), resp.status());
    }
    Ok(resp.text()?)
}

pub fn host_of(url: &str) -> &str {
    url.split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hash {
    Sha1(String),
    Sha256(String),
    Sha512(String),
}

/// Download `url` to `dest` (through a `.part` file), checking `hash` when given.
/// `progress(done, total)` is called a few times a second.
pub fn download(
    url: &str,
    dest: &Path,
    hash: Option<&Hash>,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<()> {
    let browserish = host_of(url).ends_with("minecraft.net");
    let mut req = client().get(url);
    if browserish {
        req = req.header(reqwest::header::USER_AGENT, BROWSER_AGENT);
    }
    let mut resp = req
        .send()
        .with_context(|| format!("could not reach {}", host_of(url)))?;
    if !resp.status().is_success() {
        bail!("{} answered {} for {url}", host_of(url), resp.status());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = dest.with_extension("part");
    let total = resp.content_length();
    let mut out = File::create(&part).with_context(|| format!("writing {}", part.display()))?;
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
        if last.elapsed().as_millis() > 250 {
            progress(done, total);
            last = std::time::Instant::now();
        }
    }
    out.flush()?;
    drop(out);
    progress(done, total);
    if let Some(h) = hash {
        if let Err(e) = verify(&part, h) {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    }
    let _ = std::fs::remove_file(dest);
    std::fs::rename(&part, dest)?;
    Ok(())
}

pub fn verify(path: &Path, hash: &Hash) -> Result<()> {
    let (expected, actual) = match hash {
        Hash::Sha1(e) => (e, hex_digest::<Sha1>(path)?),
        Hash::Sha256(e) => (e, hex_digest::<Sha256>(path)?),
        Hash::Sha512(e) => (e, hex_digest::<Sha512>(path)?),
    };
    if !actual.eq_ignore_ascii_case(expected.trim()) {
        bail!(
            "{} failed its checksum (download corrupted or tampered with)",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
    }
    Ok(())
}

pub fn hex_digest<D: Digest>(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut h = D::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
