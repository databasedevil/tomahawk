//! Plugins and mods from Modrinth (https://modrinth.com), matched to the server's loader and
//! Minecraft version. Required dependencies are installed too. What Tomahawk installed is
//! remembered in `.tomacraft-addons.json` in the server folder, so the list shows names.

use super::net::{self, Hash};
use super::{Addons, Craft};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const API: &str = "https://api.modrinth.com/v2";
const INDEX: &str = ".tomacraft-addons.json";
/// Where Modrinth files may come from.
pub const ALLOWED_HOSTS: &[&str] = &[
    "cdn.modrinth.com",
    "github.com",
    "raw.githubusercontent.com",
    "gitlab.com",
];

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct IndexEntry {
    project_id: String,
    version_id: String,
    title: String,
    version: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Installed {
    pub file: String,
    pub title: String,
    pub version: String,
    pub project_id: Option<String>,
    pub enabled: bool,
    pub size: u64,
}

fn url(path: &str, params: &[(&str, String)]) -> Result<String> {
    Ok(reqwest::Url::parse_with_params(&format!("{API}{path}"), params)?.to_string())
}

fn load_index(dir: &Path) -> BTreeMap<String, IndexEntry> {
    std::fs::read_to_string(dir.join(INDEX))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_index(dir: &Path, idx: &BTreeMap<String, IndexEntry>) -> Result<()> {
    std::fs::write(dir.join(INDEX), serde_json::to_string_pretty(idx)?)?;
    Ok(())
}

fn hits_from(v: &Value, installed: &BTreeSet<String>) -> Page {
    let hits = v["hits"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|h| h["server_side"] != "unsupported")
                .map(|h| {
                    let pid = h["project_id"].as_str().unwrap_or("").to_string();
                    Hit {
                        installed: installed.contains(&pid),
                        project_id: pid,
                        slug: h["slug"].as_str().unwrap_or("").into(),
                        title: h["title"].as_str().unwrap_or("").into(),
                        description: h["description"].as_str().unwrap_or("").into(),
                        author: h["author"].as_str().unwrap_or("").into(),
                        icon_url: h["icon_url"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(String::from),
                        downloads: h["downloads"].as_u64().unwrap_or(0),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Page {
        hits,
        total: v["total_hits"].as_u64().unwrap_or(0),
    }
}

/// Plugins/mods for this server.
pub fn search(craft: &Craft, id: &str, query: &str, offset: u32) -> Result<Page> {
    let s = craft.server(id)?;
    let kind = s
        .loader
        .addons()
        .ok_or_else(|| anyhow!("{} servers don't take plugins or mods", s.loader.label()))?;
    let loaders: Vec<String> = s
        .loader
        .modrinth_loaders()
        .iter()
        .map(|l| format!("categories:{l}"))
        .collect();
    let mut facets = vec![
        vec![format!(
            "project_type:{}",
            if kind == Addons::Plugins {
                "plugin"
            } else {
                "mod"
            }
        )],
        loaders,
    ];
    if !s.mc_version.is_empty() {
        facets.push(vec![format!("versions:{}", s.mc_version)]);
    }
    let v = net::get_json(&url(
        "/search",
        &[
            ("query", query.trim().to_string()),
            ("facets", serde_json::to_string(&facets)?),
            (
                "index",
                if query.trim().is_empty() {
                    "downloads"
                } else {
                    "relevance"
                }
                .into(),
            ),
            ("limit", "20".into()),
            ("offset", offset.to_string()),
        ],
    )?)?;
    let installed: BTreeSet<String> = load_index(&s.path)
        .values()
        .map(|e| e.project_id.clone())
        .collect();
    Ok(hits_from(&v, &installed))
}

/// Modpacks that TomaCraft can run as a server (Fabric, Forge, NeoForge).
pub fn search_modpacks(query: &str, offset: u32) -> Result<Page> {
    let facets = json!([
        ["project_type:modpack"],
        [
            "categories:fabric",
            "categories:forge",
            "categories:neoforge"
        ]
    ]);
    let v = net::get_json(&url(
        "/search",
        &[
            ("query", query.trim().to_string()),
            ("facets", facets.to_string()),
            (
                "index",
                if query.trim().is_empty() {
                    "downloads"
                } else {
                    "relevance"
                }
                .into(),
            ),
            ("limit", "20".into()),
            ("offset", offset.to_string()),
        ],
    )?)?;
    Ok(hits_from(&v, &BTreeSet::new()))
}

/// Newest version of a project for these loaders / Minecraft version (releases preferred).
fn best_version(project: &str, loaders: &[&str], mc: Option<&str>) -> Result<Value> {
    let mut params = vec![];
    if !loaders.is_empty() {
        params.push(("loaders", serde_json::to_string(loaders)?));
    }
    if let Some(mc) = mc.filter(|m| !m.is_empty()) {
        params.push(("game_versions", serde_json::to_string(&[mc])?));
    }
    let v = net::get_json(&url(&format!("/project/{project}/version"), &params)?)?;
    let list = v.as_array().cloned().unwrap_or_default();
    list.iter()
        .find(|v| v["version_type"] == "release")
        .or(list.first())
        .cloned()
        .ok_or_else(|| match mc {
            Some(mc) => anyhow!(
                "no version of this works with {} on Minecraft {mc}",
                loaders.first().unwrap_or(&"this loader")
            ),
            None => anyhow!("this project has no downloadable versions"),
        })
}

pub struct FileRef {
    pub url: String,
    pub name: String,
    pub hash: Option<Hash>,
}

pub fn primary_file(version: &Value) -> Result<FileRef> {
    let files = version["files"]
        .as_array()
        .ok_or_else(|| anyhow!("version has no files"))?;
    let f = files
        .iter()
        .find(|f| f["primary"] == true)
        .or(files.first())
        .ok_or_else(|| anyhow!("version has no files"))?;
    let url = f["url"]
        .as_str()
        .ok_or_else(|| anyhow!("file has no URL"))?;
    check_host(url)?;
    let name = f["filename"].as_str().unwrap_or("download.jar");
    if name.contains(['/', '\\']) || name.contains("..") {
        bail!("unsafe file name {name}");
    }
    Ok(FileRef {
        url: url.into(),
        name: name.into(),
        hash: f["hashes"]["sha512"]
            .as_str()
            .map(|h| Hash::Sha512(h.into())),
    })
}

pub fn check_host(url: &str) -> Result<()> {
    if !url.starts_with("https://") || !ALLOWED_HOSTS.contains(&net::host_of(url)) {
        bail!("refusing a download from {}", net::host_of(url));
    }
    Ok(())
}

fn addon_dir(server_dir: &Path, kind: Addons) -> PathBuf {
    server_dir.join(kind.folder())
}

/// Install a project (and what it requires) into the server, in the background.
pub fn install(craft: &Arc<Craft>, id: &str, project_id: &str) -> Result<()> {
    let s = craft.server(id)?;
    let kind = s
        .loader
        .addons()
        .ok_or_else(|| anyhow!("{} servers don't take plugins or mods", s.loader.label()))?;
    if project_id.is_empty()
        || !project_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("bad project id");
    }
    let project = project_id.to_string();
    craft.run_job(id, "Install", move |ctx| {
        let mut done: BTreeSet<String> = load_index(&s.path)
            .values()
            .map(|e| e.project_id.clone())
            .collect();
        let mut queue = vec![project];
        let mut added = vec![];
        while let Some(p) = queue.pop() {
            if done.contains(&p) && !added.is_empty() {
                continue;
            }
            let title = net::get_json(&format!("{API}/project/{p}"))
                .ok()
                .and_then(|v| v["title"].as_str().map(String::from))
                .unwrap_or_else(|| p.clone());
            ctx.status(format!("Finding {title}…"));
            let v = best_version(&p, s.loader.modrinth_loaders(), Some(&s.mc_version))?;
            let file = primary_file(&v)?;
            let dir = addon_dir(&s.path, kind);
            std::fs::create_dir_all(&dir)?;
            let what = format!("Downloading {title}");
            net::download(
                &file.url,
                &dir.join(&file.name),
                file.hash.as_ref(),
                &ctx.progress(&what),
            )?;
            let mut idx = load_index(&s.path);
            // Replace an older file of the same project.
            let old: Vec<String> = idx
                .iter()
                .filter(|(f, e)| e.project_id == p && **f != file.name)
                .map(|(f, _)| f.clone())
                .collect();
            for f in old {
                let _ = std::fs::remove_file(dir.join(&f));
                let _ = std::fs::remove_file(dir.join(format!("{f}.disabled")));
                idx.remove(&f);
            }
            idx.insert(
                file.name.clone(),
                IndexEntry {
                    project_id: p.clone(),
                    version_id: v["id"].as_str().unwrap_or("").into(),
                    title: title.clone(),
                    version: v["version_number"].as_str().unwrap_or("").into(),
                },
            );
            save_index(&s.path, &idx)?;
            ctx.log(format!("Installed {title} ({}).", file.name));
            done.insert(p.clone());
            added.push(title);
            for dep in v["dependencies"].as_array().cloned().unwrap_or_default() {
                if dep["dependency_type"] != "required" {
                    continue;
                }
                if let Some(dp) = dep["project_id"].as_str() {
                    if !done.contains(dp) {
                        queue.push(dp.to_string());
                    }
                }
            }
        }
        if ctx.craft().is_running(&ctx.id) {
            ctx.log("Restart the server to load what was added.");
        }
        Ok(())
    })
}

pub fn installed(craft: &Craft, id: &str) -> Result<Vec<Installed>> {
    let s = craft.server(id)?;
    let Some(kind) = s.loader.addons() else {
        return Ok(vec![]);
    };
    let idx = load_index(&s.path);
    let mut out: Vec<Installed> = std::fs::read_dir(addon_dir(&s.path, kind))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let (file, enabled) = if let Some(base) = name.strip_suffix(".disabled") {
                (base.to_string(), false)
            } else {
                (name.clone(), true)
            };
            if !file.to_ascii_lowercase().ends_with(".jar") {
                return None;
            }
            let entry = idx.get(&file);
            Some(Installed {
                title: entry
                    .map(|x| x.title.clone())
                    .unwrap_or_else(|| file.trim_end_matches(".jar").to_string()),
                version: entry.map(|x| x.version.clone()).unwrap_or_default(),
                project_id: entry.map(|x| x.project_id.clone()),
                enabled,
                size: e.metadata().map(|m| m.len()).unwrap_or(0),
                file,
            })
        })
        .collect();
    out.sort_by_key(|i| i.title.to_lowercase());
    Ok(out)
}

fn checked_file(name: &str) -> Result<&str> {
    if name.contains(['/', '\\'])
        || name.contains("..")
        || !name.to_ascii_lowercase().ends_with(".jar")
    {
        bail!("not a plugin or mod file: {name}");
    }
    Ok(name)
}

pub fn remove(craft: &Craft, id: &str, file: &str) -> Result<()> {
    let s = craft.server(id)?;
    let kind = s
        .loader
        .addons()
        .ok_or_else(|| anyhow!("no plugins or mods here"))?;
    if craft.is_running(id) {
        bail!("stop the server first (Windows keeps loaded files locked)");
    }
    let file = checked_file(file)?;
    let dir = addon_dir(&s.path, kind);
    for candidate in [dir.join(file), dir.join(format!("{file}.disabled"))] {
        if candidate.exists() {
            trash::delete(&candidate)
                .or_else(|_| std::fs::remove_file(&candidate).map_err(anyhow::Error::from))?;
        }
    }
    let mut idx = load_index(&s.path);
    if idx.remove(file).is_some() {
        save_index(&s.path, &idx)?;
    }
    Ok(())
}

pub fn set_enabled(craft: &Craft, id: &str, file: &str, enabled: bool) -> Result<()> {
    let s = craft.server(id)?;
    let kind = s
        .loader
        .addons()
        .ok_or_else(|| anyhow!("no plugins or mods here"))?;
    if craft.is_running(id) {
        bail!("stop the server first (Windows keeps loaded files locked)");
    }
    let file = checked_file(file)?;
    let dir = addon_dir(&s.path, kind);
    let (on, off) = (dir.join(file), dir.join(format!("{file}.disabled")));
    if enabled && off.exists() {
        std::fs::rename(off, on)?;
    } else if !enabled && on.exists() {
        std::fs::rename(on, off)?;
    }
    Ok(())
}

/// The .mrpack file of a Modrinth modpack's newest version.
pub fn modpack_file(project_id: &str) -> Result<(FileRef, String)> {
    let v = best_version(project_id, &[], None)?;
    let f = primary_file(&v)?;
    if !f.name.ends_with(".mrpack") {
        bail!("that project's download isn't a Modrinth modpack");
    }
    let title = net::get_json(&format!("{API}/project/{project_id}"))
        .ok()
        .and_then(|p| p["title"].as_str().map(String::from))
        .unwrap_or_else(|| project_id.to_string());
    Ok((f, title))
}
