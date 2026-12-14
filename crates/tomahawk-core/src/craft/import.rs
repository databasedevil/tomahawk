//! Bringing servers in: an existing server folder (adopted in place or copied), a Modrinth
//! modpack (.mrpack, from a file or from Modrinth), or a CurseForge-style server pack (.zip).

use super::modrinth;
use super::net::{self, Hash};
use super::setup;
use super::sources;
use super::{java, props, Craft, JobCtx, Loader, Server};
use crate::util::cmp_versions;
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// What a folder turned out to be.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Detected {
    pub loader: Loader,
    pub mc_version: String,
    pub loader_version: Option<String>,
    /// The jar to run when it isn't one Tomahawk finds by itself.
    pub jar: Option<String>,
    /// Still to do before the first start (run an installer, fetch a loader).
    pub pending: Option<Pending>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Pending {
    /// A Forge/NeoForge installer jar that came with the pack.
    Installer(String),
    /// Fetch and install this loader version (from a pack's variables.txt).
    Loader(String),
}

fn jars(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.to_ascii_lowercase().ends_with(".jar"))
        .collect();
    v.sort();
    v
}

/// Jars in a server folder (for picking what to run).
pub fn list_jars(dir: &Path) -> Vec<String> {
    jars(dir)
}

fn mc_in(text: &str) -> Option<String> {
    let re =
        Regex::new(r"(?:MC: |^|[-_])((?:1\.)?\d{1,2}\.\d{1,2}(?:\.\d{1,2})?)(?:[-_.)]|$)").ok()?;
    re.captures(text).map(|c| c[1].to_string())
}

/// `version.json` inside a vanilla server jar.
fn jar_mc_version(jar: &Path) -> Option<String> {
    let mut a = zip::ZipArchive::new(std::fs::File::open(jar).ok()?).ok()?;
    let mut f = a.by_name("version.json").ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    let v: Value = serde_json::from_str(&s).ok()?;
    v["id"].as_str().or(v["name"].as_str()).map(String::from)
}

fn read_variables(dir: &Path) -> Option<(String, String, String)> {
    let text = std::fs::read_to_string(dir.join("variables.txt")).ok()?;
    let get = |k: &str| {
        text.lines().find_map(|l| {
            let (a, b) = l.split_once('=')?;
            (a.trim() == k).then(|| b.trim().trim_matches('"').to_string())
        })
    };
    Some((
        get("MINECRAFT_VERSION")?,
        get("MODLOADER")?,
        get("MODLOADER_VERSION")?,
    ))
}

/// Work out what kind of server a folder holds.
pub fn detect(dir: &Path) -> Result<Detected> {
    let d = |loader, mc: &str, lv: Option<String>| Detected {
        loader,
        mc_version: mc.to_string(),
        loader_version: lv,
        jar: None,
        pending: None,
    };
    if dir.join("bedrock_server.exe").is_file() || dir.join("bedrock_server").is_file() {
        return Ok(d(Loader::Bedrock, "", None));
    }
    let all = jars(dir);

    // Forge / NeoForge already installed.
    let newest_sub = |base: &str| -> Option<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir.join(base))
            .ok()?
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        v.sort_by(|a, b| cmp_versions(b, a));
        v.into_iter().next()
    };
    if let Some(v) = newest_sub("libraries/net/neoforged/neoforge") {
        let mc = sources::neoforge_mc(&v).unwrap_or_default();
        return Ok(d(Loader::Neoforge, &mc, Some(v)));
    }
    if let Some(v) = newest_sub("libraries/net/minecraftforge/forge") {
        // "1.20.1-47.3.0"
        let (mc, lv) = v.split_once('-').unwrap_or((&v, ""));
        if setup::forge_args_file(dir, None).is_some() || setup::legacy_forge_jar(dir).is_some() {
            return Ok(d(
                Loader::Forge,
                mc,
                Some(lv.to_string()).filter(|s| !s.is_empty()),
            ));
        }
    }

    // A pack made with ServerPackCreator says what to install.
    if let Some((mc, loader, lv)) = read_variables(dir) {
        let loader = match loader.to_ascii_lowercase().as_str() {
            "forge" => Loader::Forge,
            "neoforge" => Loader::Neoforge,
            "fabric" => Loader::Fabric,
            other => bail!("this pack uses {other}, which TomaCraft doesn't run"),
        };
        let mut r = d(loader, &mc, Some(lv.clone()));
        r.pending = Some(Pending::Loader(lv));
        return Ok(r);
    }

    // An installer that came with the pack.
    if let Some(inst) = all.iter().find(|j| {
        let l = j.to_ascii_lowercase();
        l.contains("installer") && (l.starts_with("forge-") || l.starts_with("neoforge-"))
    }) {
        let l = inst.to_ascii_lowercase();
        let core = l.trim_end_matches("-installer.jar");
        let (loader, mc, lv) = if let Some(v) = core.strip_prefix("neoforge-") {
            (
                Loader::Neoforge,
                sources::neoforge_mc(v).unwrap_or_default(),
                v.to_string(),
            )
        } else {
            let v = core.trim_start_matches("forge-");
            let (mc, lv) = v.split_once('-').unwrap_or((v, ""));
            (Loader::Forge, mc.to_string(), lv.to_string())
        };
        let mut r = d(loader, &mc, Some(lv));
        r.pending = Some(Pending::Installer(inst.clone()));
        return Ok(r);
    }

    let has = |n: &str| dir.join(n).exists();
    if has("fabric-server-launch.jar") || has("fabric-server-launcher.jar") || has(".fabric") {
        let mc = jar_mc_version(&dir.join("server.jar")).unwrap_or_default();
        let mut r = d(Loader::Fabric, &mc, None);
        if !has("fabric-server-launch.jar") && !has("fabric-server-launcher.jar") {
            r.pending = Some(Pending::Loader(String::new()));
        }
        return Ok(r);
    }
    if let Some(j) = setup::legacy_forge_jar(dir) {
        let name = j.to_string_lossy().to_string();
        let core = name
            .trim_start_matches("forge-")
            .trim_end_matches(".jar")
            .trim_end_matches("-universal");
        let (mc, lv) = core.split_once('-').unwrap_or((core, ""));
        let mut r = d(
            Loader::Forge,
            mc,
            Some(lv.to_string()).filter(|s| !s.is_empty()),
        );
        r.jar = Some(name);
        return Ok(r);
    }
    for (prefix, loader) in [("purpur", Loader::Purpur), ("paper", Loader::Paper)] {
        if let Some(j) = setup::jar_starting(dir, prefix) {
            let name = j.to_string_lossy().to_string();
            let history =
                std::fs::read_to_string(dir.join("version_history.json")).unwrap_or_default();
            let mc = mc_in(&history).or_else(|| mc_in(&name)).unwrap_or_default();
            return Ok(d(loader, &mc, None));
        }
    }
    if has("server.jar") {
        let mc = jar_mc_version(&dir.join("server.jar")).unwrap_or_default();
        return Ok(d(Loader::Vanilla, &mc, None));
    }
    if let Some(j) = setup::jar_starting(dir, "minecraft_server") {
        let name = j.to_string_lossy().to_string();
        let mc = mc_in(&name).unwrap_or_default();
        return Ok(d(Loader::Vanilla, &mc, None));
    }
    // Anything else that runs from a jar (Spigot, Mohist, ServerStarter packs…).
    let candidates: Vec<&String> = all
        .iter()
        .filter(|j| !j.to_ascii_lowercase().contains("installer"))
        .collect();
    let pick = candidates
        .iter()
        .find(|j| j.to_ascii_lowercase().contains("serverstarter"))
        .or_else(|| {
            candidates
                .iter()
                .find(|j| j.to_ascii_lowercase().contains("server"))
        })
        .or(if candidates.len() == 1 {
            candidates.first()
        } else {
            None
        });
    if let Some(j) = pick {
        let mut r = d(Loader::Custom, &mc_in(j).unwrap_or_default(), None);
        r.jar = Some((*j).clone());
        return Ok(r);
    }
    if dir.join("mods").is_dir() {
        bail!("this folder has mods but no Forge, NeoForge or Fabric server files to run them");
    }
    bail!("no Minecraft server was found in {}", dir.display())
}

fn new_server(name: &str, path: PathBuf, det: &Detected, adopted: bool) -> Server {
    Server {
        name: name.to_string(),
        path,
        loader: det.loader,
        mc_version: det.mc_version.clone(),
        loader_version: det.loader_version.clone(),
        memory_mb: det.loader.default_memory().max(2048),
        jar: det.jar.clone(),
        adopted,
        ..Default::default()
    }
}

fn finish_pending(ctx: &JobCtx, dir: &Path, det: &Detected) -> Result<()> {
    match &det.pending {
        None => Ok(()),
        Some(Pending::Installer(file)) => {
            let major = sources::java_major(&det.mc_version);
            let java = java::ensure(ctx.layout(), major, &|m| ctx.status(m))?;
            ctx.status(format!(
                "Running the {} installer (can take a few minutes)…",
                det.loader.label()
            ));
            setup::run_installer(ctx, &java, &dir.join(file), dir)?;
            Ok(())
        }
        Some(Pending::Loader(v)) => {
            let lv = Some(v.as_str()).filter(|v| !v.is_empty());
            let (mc, lv) = setup::install(ctx, dir, det.loader, &det.mc_version, lv)?;
            ctx.craft().edit(&ctx.id, |s| {
                s.mc_version = mc;
                s.loader_version = lv;
            })
        }
    }
}

fn folder_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Minecraft server".into())
}

/// Register an existing server folder: in place (`copy` false) or as a copy under Tomahawk.
pub fn folder(craft: &Arc<Craft>, path: &Path, name: Option<&str>, copy: bool) -> Result<String> {
    if !path.is_dir() {
        bail!("{} isn't a folder", path.display());
    }
    if craft.servers().values().any(|s| s.path == path) {
        bail!("that folder is already a TomaCraft server");
    }
    let det = detect(path)?;
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from)
        .unwrap_or_else(|| folder_name(path));
    let id = craft.new_id(&name);
    let dest = if copy {
        craft.servers_dir().join(&id)
    } else {
        path.to_path_buf()
    };
    craft.register(&id, new_server(&name, dest.clone(), &det, !copy))?;
    let src = path.to_path_buf();
    if !copy && det.pending.is_none() {
        return Ok(id);
    }
    craft.run_job(&id, if copy { "Copy" } else { "Set up" }, move |ctx| {
        if copy {
            ctx.status("Copying the server…");
            let n = setup::copy_dir(&src, &dest)?;
            ctx.log(format!("Copied {n} files from {}.", src.display()));
        }
        finish_pending(ctx, &dest, &det)?;
        ctx.log("Imported. Check the port and memory in Settings, then press Start.");
        Ok(())
    })?;
    Ok(id)
}

/// Is this path inside a pack safe to write (relative, no `..`, no drive)?
pub fn safe_rel(p: &str) -> Option<PathBuf> {
    let path = Path::new(p);
    if p.is_empty() || p.contains(':') || p.starts_with('/') || p.starts_with('\\') {
        return None;
    }
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Normal(x) => out.push(x),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

struct PackInfo {
    name: String,
    loader: Loader,
    mc: String,
    loader_version: Option<String>,
}

fn read_pack(file: &Path) -> Result<(PackInfo, Value)> {
    let mut a = zip::ZipArchive::new(
        std::fs::File::open(file).with_context(|| format!("opening {}", file.display()))?,
    )
    .context("that isn't a .mrpack (zip) file")?;
    let mut s = String::new();
    a.by_name("modrinth.index.json")
        .map_err(|_| anyhow!("modrinth.index.json is missing; this isn't a Modrinth modpack"))?
        .read_to_string(&mut s)?;
    let index: Value = serde_json::from_str(&s).context("reading modrinth.index.json")?;
    if index["game"] != "minecraft" {
        bail!("this modpack isn't for Minecraft");
    }
    let deps = &index["dependencies"];
    let mc = deps["minecraft"]
        .as_str()
        .ok_or_else(|| anyhow!("the modpack doesn't say its Minecraft version"))?
        .to_string();
    let (loader, lv) = if let Some(v) = deps["fabric-loader"].as_str() {
        (Loader::Fabric, Some(v.to_string()))
    } else if let Some(v) = deps["neoforge"].as_str() {
        (Loader::Neoforge, Some(v.to_string()))
    } else if let Some(v) = deps["forge"].as_str() {
        (Loader::Forge, Some(v.to_string()))
    } else if deps["quilt-loader"].is_string() {
        bail!("this modpack needs Quilt, which TomaCraft doesn't run");
    } else {
        (Loader::Vanilla, None)
    };
    Ok((
        PackInfo {
            name: index["name"].as_str().unwrap_or("Modpack").to_string(),
            loader,
            mc,
            loader_version: lv,
        },
        index,
    ))
}

/// Install a .mrpack into `dir`: the loader, the server-side files, then the overrides.
fn install_mrpack(ctx: &JobCtx, dir: &Path, file: &Path) -> Result<()> {
    let (info, index) = read_pack(file)?;
    let (mc, lv) = setup::install(
        ctx,
        dir,
        info.loader,
        &info.mc,
        info.loader_version.as_deref(),
    )?;
    ctx.craft().edit(&ctx.id, |s| {
        s.loader = info.loader;
        s.mc_version = mc;
        s.loader_version = lv;
    })?;
    let files: Vec<Value> = index["files"].as_array().cloned().unwrap_or_default();
    let wanted: Vec<&Value> = files
        .iter()
        .filter(|f| f["env"]["server"] != "unsupported")
        .collect();
    let total = wanted.len();
    for (i, f) in wanted.iter().enumerate() {
        let rel = f["path"]
            .as_str()
            .and_then(safe_rel)
            .ok_or_else(|| anyhow!("unsafe path in the modpack: {}", f["path"]))?;
        let url = f["downloads"]
            .as_array()
            .and_then(|d| {
                d.iter()
                    .filter_map(|u| u.as_str())
                    .find(|u| modrinth::check_host(u).is_ok())
            })
            .ok_or_else(|| anyhow!("{} has no download from an allowed site", rel.display()))?;
        let hash = f["hashes"]["sha512"]
            .as_str()
            .map(|h| Hash::Sha512(h.into()))
            .or_else(|| f["hashes"]["sha1"].as_str().map(|h| Hash::Sha1(h.into())));
        ctx.status(format!("Downloading modpack files… {}/{total}", i + 1));
        net::download(url, &dir.join(&rel), hash.as_ref(), &|_, _| {})
            .with_context(|| format!("downloading {}", rel.display()))?;
    }
    ctx.status("Copying the modpack's settings…");
    let mut a = zip::ZipArchive::new(std::fs::File::open(file)?)?;
    for prefix in ["overrides/", "server-overrides/"] {
        for i in 0..a.len() {
            let mut entry = a.by_index(i)?;
            let name = entry.name().replace('\\', "/");
            let Some(rest) = name.strip_prefix(prefix) else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            let rel =
                safe_rel(rest).ok_or_else(|| anyhow!("unsafe path in the modpack: {name}"))?;
            let out = dir.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out)?;
            } else {
                if let Some(p) = out.parent() {
                    std::fs::create_dir_all(p)?;
                }
                let mut w = std::fs::File::create(&out)?;
                std::io::copy(&mut entry, &mut w)?;
            }
        }
    }
    ctx.log(format!(
        "Modpack installed: {} files on {} {}.",
        total,
        info.loader.label(),
        info.mc
    ));
    Ok(())
}

fn finish_new(dir: &Path, name: &str, eula: bool, port: u16) -> Result<()> {
    if eula {
        setup::write_eula(dir)?;
    }
    let path = dir.join("server.properties");
    let mut kv = vec![];
    if props::get(&path, true, "server-port").is_none() {
        kv.push(("server-port".to_string(), port.to_string()));
    }
    if props::get(&path, true, "motd").is_none() {
        kv.push(("motd".to_string(), name.to_string()));
    }
    if !kv.is_empty() {
        props::set_many(&path, true, &kv)?;
    }
    Ok(())
}

/// A .mrpack file from disk.
pub fn mrpack(craft: &Arc<Craft>, file: &Path, name: Option<&str>, eula: bool) -> Result<String> {
    if !eula {
        bail!("the Minecraft EULA has to be accepted to run a server");
    }
    let (info, _) = read_pack(file)?;
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from)
        .unwrap_or(info.name.clone());
    let id = craft.new_id(&name);
    let dir = craft.servers_dir().join(&id);
    std::fs::create_dir_all(&dir)?;
    let port = craft.free_port(false);
    craft.register(
        &id,
        Server {
            name: name.clone(),
            path: dir.clone(),
            loader: info.loader,
            mc_version: info.mc.clone(),
            memory_mb: 6144,
            ..Default::default()
        },
    )?;
    let file = file.to_path_buf();
    craft.run_job(&id, "Install modpack", move |ctx| {
        install_mrpack(ctx, &dir, &file)?;
        finish_new(&dir, &name, eula, port)?;
        ctx.log("Ready. Press Start to run it.");
        Ok(())
    })?;
    Ok(id)
}

/// A modpack straight from Modrinth (its newest version).
pub fn modrinth_pack(craft: &Arc<Craft>, project_id: &str, eula: bool) -> Result<String> {
    if !eula {
        bail!("the Minecraft EULA has to be accepted to run a server");
    }
    let (file, title) = modrinth::modpack_file(project_id)?;
    let id = craft.new_id(&title);
    let dir = craft.servers_dir().join(&id);
    std::fs::create_dir_all(&dir)?;
    let port = craft.free_port(false);
    craft.register(
        &id,
        Server {
            name: title.clone(),
            path: dir.clone(),
            loader: Loader::Fabric,
            memory_mb: 6144,
            ..Default::default()
        },
    )?;
    craft.run_job(&id, "Install modpack", move |ctx| {
        let pack = ctx.layout().tmp().join(format!("{}.mrpack", ctx.id));
        let what = format!("Downloading {title}");
        net::download(&file.url, &pack, file.hash.as_ref(), &ctx.progress(&what))?;
        let r = install_mrpack(ctx, &dir, &pack);
        let _ = std::fs::remove_file(&pack);
        r?;
        finish_new(&dir, &title, eula, port)?;
        ctx.log("Ready. Press Start to run it.");
        Ok(())
    })?;
    Ok(id)
}

/// A server pack zip (as CurseForge modpacks publish).
pub fn server_pack(
    craft: &Arc<Craft>,
    zip_file: &Path,
    name: Option<&str>,
    eula: bool,
) -> Result<String> {
    if !eula {
        bail!("the Minecraft EULA has to be accepted to run a server");
    }
    if !zip_file.is_file() {
        bail!("{} isn't a file", zip_file.display());
    }
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            zip_file
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Server pack".into())
        });
    let id = craft.new_id(&name);
    let dir = craft.servers_dir().join(&id);
    std::fs::create_dir_all(&dir)?;
    let port = craft.free_port(false);
    craft.register(
        &id,
        Server {
            name: name.clone(),
            path: dir.clone(),
            loader: Loader::Custom,
            memory_mb: 6144,
            ..Default::default()
        },
    )?;
    let zip_file = zip_file.to_path_buf();
    craft.run_job(&id, "Install server pack", move |ctx| {
        ctx.status("Unpacking the server pack…");
        crate::install::extract_zip(&zip_file, &dir).context("unpacking the server pack")?;
        let det = detect(&dir)?;
        ctx.craft().edit(&ctx.id, |s| {
            s.loader = det.loader;
            s.mc_version = det.mc_version.clone();
            s.loader_version = det.loader_version.clone();
            s.jar = det.jar.clone();
        })?;
        ctx.log(format!(
            "Found {} {}.",
            det.loader.label(),
            if det.mc_version.is_empty() {
                "server"
            } else {
                det.mc_version.as_str()
            }
        ));
        finish_pending(ctx, &dir, &det)?;
        finish_new(&dir, &name, eula, port)?;
        ctx.log("Ready. Press Start to run it.");
        Ok(())
    })?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_layouts() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();

        std::fs::write(p.join("paper-1.21.1-120.jar"), "").unwrap();
        let r = detect(p).unwrap();
        assert_eq!((r.loader, r.mc_version.as_str()), (Loader::Paper, "1.21.1"));

        std::fs::write(
            p.join("version_history.json"),
            r#"{"currentVersion":"git-Paper-196 (MC: 1.21.4)"}"#,
        )
        .unwrap();
        assert_eq!(detect(p).unwrap().mc_version, "1.21.4");

        let n = tempfile::tempdir().unwrap();
        let lib = n.path().join("libraries/net/neoforged/neoforge/21.1.77");
        std::fs::create_dir_all(&lib).unwrap();
        let r = detect(n.path()).unwrap();
        assert_eq!(r.loader, Loader::Neoforge);
        assert_eq!(r.mc_version, "1.21.1");
        assert_eq!(r.loader_version.as_deref(), Some("21.1.77"));

        let f = tempfile::tempdir().unwrap();
        std::fs::write(f.path().join("forge-1.20.1-47.3.0-installer.jar"), "").unwrap();
        std::fs::create_dir_all(f.path().join("mods")).unwrap();
        let r = detect(f.path()).unwrap();
        assert_eq!(r.loader, Loader::Forge);
        assert_eq!(r.mc_version, "1.20.1");
        assert_eq!(r.loader_version.as_deref(), Some("47.3.0"));
        assert_eq!(
            r.pending,
            Some(Pending::Installer(
                "forge-1.20.1-47.3.0-installer.jar".into()
            ))
        );

        let v = tempfile::tempdir().unwrap();
        std::fs::write(
            v.path().join("variables.txt"),
            "MINECRAFT_VERSION=1.20.1\nMODLOADER=Fabric\nMODLOADER_VERSION=0.16.10\n",
        )
        .unwrap();
        let r = detect(v.path()).unwrap();
        assert_eq!(r.loader, Loader::Fabric);
        assert_eq!(r.pending, Some(Pending::Loader("0.16.10".into())));

        let b = tempfile::tempdir().unwrap();
        std::fs::write(b.path().join("bedrock_server.exe"), "").unwrap();
        assert_eq!(detect(b.path()).unwrap().loader, Loader::Bedrock);

        let c = tempfile::tempdir().unwrap();
        std::fs::write(c.path().join("spigot-1.21.1.jar"), "").unwrap();
        let r = detect(c.path()).unwrap();
        assert_eq!(r.loader, Loader::Custom);
        assert_eq!(r.jar.as_deref(), Some("spigot-1.21.1.jar"));

        let e = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(e.path().join("mods")).unwrap();
        assert!(detect(e.path()).is_err());
    }

    #[test]
    fn pack_paths_are_checked() {
        assert_eq!(safe_rel("mods/a.jar"), Some(PathBuf::from("mods/a.jar")));
        assert_eq!(safe_rel("../evil.jar"), None);
        assert_eq!(safe_rel("C:/Windows/x"), None);
        assert_eq!(safe_rel("/etc/passwd"), None);
        assert_eq!(
            safe_rel("config/./x.toml"),
            Some(PathBuf::from("config/x.toml"))
        );
    }

    #[test]
    fn mrpack_index_is_read() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("pack.mrpack");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            use std::io::Write;
            w.start_file("modrinth.index.json", o).unwrap();
            w.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"1","name":"Cozy","files":[],"dependencies":{"minecraft":"1.21.1","fabric-loader":"0.16.10"}}"#).unwrap();
            w.finish().unwrap();
        }
        let (info, _) = read_pack(&file).unwrap();
        assert_eq!(info.name, "Cozy");
        assert_eq!(info.loader, Loader::Fabric);
        assert_eq!(info.loader_version.as_deref(), Some("0.16.10"));
    }
}
