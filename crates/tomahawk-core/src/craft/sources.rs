//! Where each kind of server comes from. Everything is looked up live, so new Minecraft
//! releases show up without a Tomahawk update.
//!
//! | Server    | Source |
//! |-----------|--------|
//! | Vanilla   | piston-meta.mojang.com version manifest (sha1 checked) |
//! | Paper     | fill.papermc.io v3 (stable builds, sha256 checked) |
//! | Purpur    | api.purpurmc.org v2 |
//! | Fabric    | meta.fabricmc.net server launcher |
//! | Forge     | files.minecraftforge.net promotions + maven installer |
//! | NeoForge  | maven.neoforged.net versions + installer |
//! | Bedrock   | minecraft-services download links (Bedrock Dedicated Server zip) |

use super::net::{self, Hash};
use super::Loader;
use crate::util::cmp_versions;
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MOJANG_MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const PAPER: &str = "https://fill.papermc.io/v3/projects/paper";
const PURPUR: &str = "https://api.purpurmc.org/v2/purpur";
const FABRIC: &str = "https://meta.fabricmc.net/v2/versions";
const FORGE_PROMOS: &str =
    "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
const FORGE_MAVEN: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
const NEOFORGE_VERSIONS: &str =
    "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge";
const NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases/net/neoforged/neoforge";
const BEDROCK_LINKS: &str =
    "https://net-secondary.web.minecraft-services.net/api/v1.0/download/links";

/// What to download to install a server.
#[derive(Debug, Clone)]
pub struct Artifact {
    pub url: String,
    pub hash: Option<Hash>,
    pub kind: ArtifactKind,
    pub mc_version: String,
    pub loader_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ArtifactKind {
    /// A server jar to save under this name.
    Jar(&'static str),
    /// A Forge/NeoForge installer to run with `--installServer`.
    Installer,
    /// The Bedrock Dedicated Server zip.
    BedrockZip,
}

static CACHE: Mutex<Option<HashMap<String, (Instant, Value)>>> = Mutex::new(None);

/// JSON fetch with a 10-minute memory cache (version lists are asked for often while browsing).
fn cached_json(url: &str) -> Result<Value> {
    if let Some((at, v)) = CACHE
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get(url)
    {
        if at.elapsed() < Duration::from_secs(600) {
            return Ok(v.clone());
        }
    }
    let v = net::get_json(url)?;
    CACHE
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(url.to_string(), (Instant::now(), v.clone()));
    Ok(v)
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn is_release_id(v: &str) -> bool {
    !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn sort_desc(mut v: Vec<String>) -> Vec<String> {
    v.sort_by(|a, b| cmp_versions(b, a));
    v.dedup();
    v
}

/// Minecraft versions a loader can install, newest first (full releases only).
pub fn versions(loader: Loader) -> Result<Vec<String>> {
    Ok(match loader {
        Loader::Vanilla | Loader::Custom => cached_json(MOJANG_MANIFEST)?["versions"]
            .as_array()
            .ok_or_else(|| anyhow!("unexpected Mojang version list"))?
            .iter()
            .filter(|v| v["type"] == "release")
            .filter_map(|v| v["id"].as_str().map(String::from))
            .collect(),
        Loader::Paper => {
            let p = cached_json(PAPER)?;
            let groups = p["versions"]
                .as_object()
                .ok_or_else(|| anyhow!("unexpected PaperMC version list"))?;
            sort_desc(
                groups
                    .values()
                    .flat_map(strs)
                    .filter(|v| is_release_id(v))
                    .collect(),
            )
        }
        Loader::Purpur => sort_desc(
            strs(&cached_json(PURPUR)?["versions"])
                .into_iter()
                .filter(|v| is_release_id(v))
                .collect(),
        ),
        Loader::Fabric => cached_json(&format!("{FABRIC}/game"))?
            .as_array()
            .ok_or_else(|| anyhow!("unexpected Fabric version list"))?
            .iter()
            .filter(|v| v["stable"] == true)
            .filter_map(|v| v["version"].as_str().map(String::from))
            .collect(),
        Loader::Forge => {
            let promos = cached_json(FORGE_PROMOS)?;
            sort_desc(
                promos["promos"]
                    .as_object()
                    .ok_or_else(|| anyhow!("unexpected Forge version list"))?
                    .keys()
                    .filter_map(|k| k.rsplit_once('-').map(|(mc, _)| mc.to_string()))
                    .filter(|v| is_release_id(v))
                    .collect(),
            )
        }
        Loader::Neoforge => sort_desc(
            strs(&cached_json(NEOFORGE_VERSIONS)?["versions"])
                .iter()
                .filter_map(|v| neoforge_mc(v))
                .collect(),
        ),
        Loader::Bedrock => vec![bedrock_latest()?.0],
    })
}

/// Minecraft version a NeoForge version is for: 21.1.77 → 1.21.1, 21.0.167 → 1.21,
/// 26.4.0.31-beta → 26.4, 26.1.2.5 → 26.1.2.
pub fn neoforge_mc(v: &str) -> Option<String> {
    let base = v.split('-').next()?;
    let p: Vec<&str> = base.split('.').collect();
    if p.len() < 3 || !p.iter().all(|x| x.parse::<u32>().is_ok()) {
        return None;
    }
    let major: u32 = p[0].parse().ok()?;
    if major >= 26 {
        if p.len() < 4 {
            return None;
        }
        Some(if p[2] == "0" {
            format!("{}.{}", p[0], p[1])
        } else {
            format!("{}.{}.{}", p[0], p[1], p[2])
        })
    } else if p[1] == "0" {
        Some(format!("1.{}", p[0]))
    } else {
        Some(format!("1.{}.{}", p[0], p[1]))
    }
}

/// Newest Bedrock Dedicated Server: (version, download url).
fn bedrock_latest() -> Result<(String, String)> {
    let links = cached_json(BEDROCK_LINKS)?;
    let want = if cfg!(windows) {
        "serverBedrockWindows"
    } else {
        "serverBedrockLinux"
    };
    let url = links["result"]["links"]
        .as_array()
        .and_then(|a| a.iter().find(|l| l["downloadType"] == want))
        .and_then(|l| l["downloadUrl"].as_str())
        .ok_or_else(|| anyhow!("Mojang's Bedrock server download link wasn't found"))?
        .to_string();
    let version = bedrock_version_of(&url).unwrap_or_else(|| "latest".into());
    Ok((version, url))
}

pub fn bedrock_version_of(url: &str) -> Option<String> {
    let name = url.rsplit('/').next()?;
    let v = name.strip_prefix("bedrock-server-")?.strip_suffix(".zip")?;
    Some(v.to_string())
}

/// Everything needed to install `loader` for Minecraft `mc` (newest stable loader build
/// unless `loader_version` names one, as a modpack does).
pub fn artifact(loader: Loader, mc: &str, loader_version: Option<&str>) -> Result<Artifact> {
    let mc = mc.trim();
    match loader {
        Loader::Vanilla => {
            let v = mojang_version(mc)?;
            let server = &v["downloads"]["server"];
            let url = server["url"]
                .as_str()
                .ok_or_else(|| anyhow!("Minecraft {mc} has no official server download"))?;
            Ok(Artifact {
                url: url.into(),
                hash: server["sha1"].as_str().map(|s| Hash::Sha1(s.into())),
                kind: ArtifactKind::Jar("server.jar"),
                mc_version: mc.into(),
                loader_version: None,
            })
        }
        Loader::Paper => {
            let builds = cached_json(&format!("{PAPER}/versions/{mc}/builds"))?;
            let mut list: Vec<&Value> = builds
                .as_array()
                .ok_or_else(|| anyhow!("Paper has no builds for {mc}"))?
                .iter()
                .collect();
            list.sort_by_key(|b| std::cmp::Reverse(b["id"].as_u64().unwrap_or(0)));
            let pick = match loader_version {
                Some(want) => list
                    .iter()
                    .find(|b| b["id"].as_u64().map(|n| n.to_string()).as_deref() == Some(want))
                    .copied(),
                None => list
                    .iter()
                    .find(|b| b["channel"] == "STABLE")
                    .or(list.first())
                    .copied(),
            }
            .ok_or_else(|| anyhow!("Paper has no builds for {mc}"))?;
            let dl = &pick["downloads"]["server:default"];
            Ok(Artifact {
                url: dl["url"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Paper build has no download"))?
                    .into(),
                hash: dl["checksums"]["sha256"]
                    .as_str()
                    .map(|s| Hash::Sha256(s.into())),
                kind: ArtifactKind::Jar("paper.jar"),
                mc_version: mc.into(),
                loader_version: Some(pick["id"].to_string()),
            })
        }
        Loader::Purpur => {
            let build = match loader_version {
                Some(b) => b.to_string(),
                None => cached_json(&format!("{PURPUR}/{mc}"))?["builds"]["latest"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Purpur has no builds for {mc}"))?
                    .to_string(),
            };
            Ok(Artifact {
                url: format!("{PURPUR}/{mc}/{build}/download"),
                hash: None,
                kind: ArtifactKind::Jar("purpur.jar"),
                mc_version: mc.into(),
                loader_version: Some(build),
            })
        }
        Loader::Fabric => {
            let first_stable = |kind: &str| -> Result<String> {
                cached_json(&format!("{FABRIC}/{kind}"))?
                    .as_array()
                    .and_then(|a| a.iter().find(|v| v["stable"] == true).or(a.first()))
                    .and_then(|v| v["version"].as_str().map(String::from))
                    .ok_or_else(|| anyhow!("Fabric's {kind} list is empty"))
            };
            let loader_v = match loader_version {
                Some(v) => v.to_string(),
                None => first_stable("loader")?,
            };
            let installer = first_stable("installer")?;
            Ok(Artifact {
                url: format!("{FABRIC}/loader/{mc}/{loader_v}/{installer}/server/jar"),
                hash: None,
                kind: ArtifactKind::Jar("fabric-server-launch.jar"),
                mc_version: mc.into(),
                loader_version: Some(loader_v),
            })
        }
        Loader::Forge => {
            let v = match loader_version {
                Some(v) => v.to_string(),
                None => {
                    let promos = cached_json(FORGE_PROMOS)?;
                    let p = &promos["promos"];
                    p[format!("{mc}-recommended")]
                        .as_str()
                        .or(p[format!("{mc}-latest")].as_str())
                        .ok_or_else(|| anyhow!("Forge has no build for Minecraft {mc}"))?
                        .to_string()
                }
            };
            Ok(Artifact {
                url: format!("{FORGE_MAVEN}/{mc}-{v}/forge-{mc}-{v}-installer.jar"),
                hash: None,
                kind: ArtifactKind::Installer,
                mc_version: mc.into(),
                loader_version: Some(v),
            })
        }
        Loader::Neoforge => {
            let v = match loader_version {
                Some(v) => v.to_string(),
                None => {
                    let all = strs(&cached_json(NEOFORGE_VERSIONS)?["versions"]);
                    let mut mine: Vec<String> = all
                        .into_iter()
                        .filter(|v| neoforge_mc(v).as_deref() == Some(mc))
                        .collect();
                    mine.sort_by(|a, b| cmp_versions(b, a));
                    mine.iter()
                        .find(|v| !v.contains('-'))
                        .or(mine.first())
                        .cloned()
                        .ok_or_else(|| anyhow!("NeoForge has no build for Minecraft {mc}"))?
                }
            };
            Ok(Artifact {
                url: format!("{NEOFORGE_MAVEN}/{v}/neoforge-{v}-installer.jar"),
                hash: None,
                kind: ArtifactKind::Installer,
                mc_version: mc.into(),
                loader_version: Some(v),
            })
        }
        Loader::Bedrock => {
            let (version, url) = bedrock_latest()?;
            Ok(Artifact {
                url,
                hash: None,
                kind: ArtifactKind::BedrockZip,
                mc_version: version,
                loader_version: None,
            })
        }
        Loader::Custom => bail!("a custom server has no download; pick its jar instead"),
    }
}

fn mojang_version(mc: &str) -> Result<Value> {
    let manifest = cached_json(MOJANG_MANIFEST)?;
    let url = manifest["versions"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["id"] == mc))
        .and_then(|v| v["url"].as_str())
        .ok_or_else(|| anyhow!("Minecraft {mc} isn't in Mojang's version list"))?
        .to_string();
    cached_json(&url)
}

/// Java needed to run Minecraft `mc`: Mojang's own answer when it can be reached,
/// otherwise the well-known cut-offs.
pub fn java_major(mc: &str) -> u32 {
    if let Ok(v) = mojang_version(mc) {
        if let Some(n) = v["javaVersion"]["majorVersion"].as_u64() {
            return supported_java(n as u32);
        }
    }
    java_major_offline(mc)
}

/// Temurin builds that exist: 16 was short-lived, so 17 runs those versions.
fn supported_java(n: u32) -> u32 {
    match n {
        0..=8 => 8,
        9..=11 => 11,
        12..=17 => 17,
        18..=21 => 21,
        22..=25 => 25,
        n => n,
    }
}

pub fn java_major_offline(mc: &str) -> u32 {
    let p: Vec<u32> = mc
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|x| x.parse().ok())
        .collect();
    match p.as_slice() {
        [1, minor, ..] if *minor <= 16 => 8,
        [1, 17..=19, ..] => 17,
        [1, 20, patch, ..] if *patch <= 4 => 17,
        [1, 20] => 17,
        [1, _, ..] => 21,
        [y, ..] if *y >= 26 => 25,
        _ => 21,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neoforge_versions_map_to_minecraft() {
        assert_eq!(neoforge_mc("21.1.77").as_deref(), Some("1.21.1"));
        assert_eq!(neoforge_mc("21.0.167").as_deref(), Some("1.21"));
        assert_eq!(neoforge_mc("20.4.237").as_deref(), Some("1.20.4"));
        assert_eq!(neoforge_mc("21.11.3-beta").as_deref(), Some("1.21.11"));
        assert_eq!(neoforge_mc("26.4.0.31-beta").as_deref(), Some("26.4"));
        assert_eq!(neoforge_mc("26.1.2.5").as_deref(), Some("26.1.2"));
        assert_eq!(neoforge_mc("junk"), None);
    }

    #[test]
    fn java_cutoffs() {
        assert_eq!(java_major_offline("1.12.2"), 8);
        assert_eq!(java_major_offline("1.16.5"), 8);
        assert_eq!(java_major_offline("1.17.1"), 17);
        assert_eq!(java_major_offline("1.20.4"), 17);
        assert_eq!(java_major_offline("1.20.6"), 21);
        assert_eq!(java_major_offline("1.21.11"), 21);
        assert_eq!(java_major_offline("26.4"), 25);
        assert_eq!(supported_java(16), 17);
    }

    #[test]
    fn bedrock_version_from_link() {
        assert_eq!(
            bedrock_version_of(
                "https://www.minecraft.net/bedrockdedicatedserver/bin-win/bedrock-server-1.26.70.3.zip"
            )
            .as_deref(),
            Some("1.26.70.3")
        );
    }
}
