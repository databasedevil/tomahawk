//! Installing a server into a folder, and working out how to launch it.

use super::sources::{self, ArtifactKind};
use super::{java, net, props, split_args, CreateRequest, JobCtx, Loader, Server};
use anyhow::{anyhow, bail, Context, Result};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// Files a Bedrock update must never overwrite.
const BEDROCK_KEEP: &[&str] = &[
    "server.properties",
    "allowlist.json",
    "permissions.json",
    "whitelist.json",
];

/// Install (or update) `loader` for Minecraft `mc` in `dir`. Returns the Minecraft and
/// loader versions actually installed.
pub fn install(
    ctx: &JobCtx,
    dir: &Path,
    loader: Loader,
    mc: &str,
    loader_version: Option<&str>,
) -> Result<(String, Option<String>)> {
    ctx.status(format!("Looking up {} {mc}…", loader.label()));
    let a = sources::artifact(loader, mc, loader_version)?;
    std::fs::create_dir_all(dir)?;
    match &a.kind {
        ArtifactKind::Jar(name) => {
            let what = format!("Downloading {} {}", loader.label(), a.mc_version);
            ctx.log(format!("{what} from {}", net::host_of(&a.url)));
            net::download(
                &a.url,
                &dir.join(name),
                a.hash.as_ref(),
                &ctx.progress(&what),
            )?;
        }
        ArtifactKind::Installer => {
            let major = sources::java_major(&a.mc_version);
            let java = java::ensure(ctx.layout(), major, &|m| ctx.status(m))?;
            let lv = a.loader_version.clone().unwrap_or_default();
            let installer = dir.join(format!("{}-{lv}-installer.jar", loader.id()));
            let what = format!("Downloading the {} {lv} installer", loader.label());
            ctx.log(format!("{what} from {}", net::host_of(&a.url)));
            net::download(&a.url, &installer, a.hash.as_ref(), &ctx.progress(&what))?;
            ctx.status(format!(
                "Running the {} installer (downloads libraries; can take a few minutes)…",
                loader.label()
            ));
            run_installer(ctx, &java, &installer, dir)?;
            let _ = std::fs::remove_file(&installer);
            let _ = std::fs::remove_file(installer.with_extension("jar.log"));
            let _ = std::fs::remove_file(dir.join("installer.log"));
        }
        ArtifactKind::BedrockZip => {
            let zip = ctx
                .layout()
                .tmp()
                .join(format!("bedrock-{}.zip", a.mc_version));
            let what = format!("Downloading Bedrock server {}", a.mc_version);
            ctx.log(format!("{what} from {}", net::host_of(&a.url)));
            net::download(&a.url, &zip, None, &ctx.progress(&what))?;
            ctx.status("Unpacking…");
            unpack_bedrock(&zip, dir)?;
            let _ = std::fs::remove_file(&zip);
        }
    }
    Ok((a.mc_version, a.loader_version))
}

pub fn run_installer(ctx: &JobCtx, java: &Path, installer: &Path, dir: &Path) -> Result<()> {
    let mut child = crate::util::command(java)
        .arg("-jar")
        .arg(installer)
        .arg("--installServer")
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting the installer")?;
    let err = child.stderr.take();
    let errs = std::thread::spawn(move || {
        err.map(|e| {
            BufReader::new(e)
                .lines()
                .map_while(Result::ok)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    });
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            ctx.raw(&format!("[installer] {line}"));
        }
    }
    let status = child.wait()?;
    for line in errs.join().unwrap_or_default() {
        ctx.raw(&format!("[installer] {line}"));
    }
    if !status.success() {
        bail!("the installer failed ({status}); its output is in the console");
    }
    Ok(())
}

fn unpack_bedrock(zip: &Path, dir: &Path) -> Result<()> {
    let staging = dir.with_extension("bedrock-update");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    crate::install::extract_zip(zip, &staging)?;
    for entry in walkdir::WalkDir::new(&staging).min_depth(1) {
        let entry = entry?;
        let rel = entry.path().strip_prefix(&staging)?;
        let dest = dir.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&dest)?;
            continue;
        }
        let top_level_keep = rel.components().count() == 1
            && BEDROCK_KEEP
                .iter()
                .any(|k| rel.as_os_str().eq_ignore_ascii_case(k));
        if top_level_keep && dest.exists() {
            continue;
        }
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::copy(entry.path(), &dest)
            .with_context(|| format!("updating {} (is the server running?)", rel.display()))?;
    }
    let _ = std::fs::remove_dir_all(&staging);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join("bedrock_server");
        if exe.exists() {
            let _ = std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755));
        }
    }
    Ok(())
}

pub fn write_eula(dir: &Path) -> Result<()> {
    std::fs::write(
        dir.join("eula.txt"),
        "#By changing the setting below to TRUE you are indicating your agreement to the EULA (https://aka.ms/MinecraftEULA).\n#Accepted in Tomahawk (TomaCraft).\neula=true\n",
    )?;
    Ok(())
}

/// First settings for a new server. Java servers fill in the rest on first start.
pub fn initial_properties(dir: &Path, bedrock: bool, port: u16, req: &CreateRequest) -> Result<()> {
    let clean = |v: &Option<String>| {
        v.as_deref()
            .map(|s| s.trim().replace(['\n', '\r'], " "))
            .filter(|s| !s.is_empty())
    };
    let mut kv: Vec<(String, String)> = vec![("server-port".into(), port.to_string())];
    if bedrock {
        kv.push(("server-portv6".into(), port.saturating_add(1).to_string()));
        kv.push((
            "server-name".into(),
            clean(&req.motd).unwrap_or_else(|| req.name.trim().to_string()),
        ));
    } else {
        kv.push((
            "motd".into(),
            clean(&req.motd).unwrap_or_else(|| req.name.trim().to_string()),
        ));
        kv.push(("enable-rcon".into(), "false".into()));
    }
    if let Some(seed) = clean(&req.seed) {
        kv.push(("level-seed".into(), seed));
    }
    for (key, val, allowed) in [
        (
            "gamemode",
            &req.gamemode,
            &["survival", "creative", "adventure"][..],
        ),
        (
            "difficulty",
            &req.difficulty,
            &["peaceful", "easy", "normal", "hard"][..],
        ),
    ] {
        if let Some(v) = clean(val) {
            if allowed.contains(&v.as_str()) {
                kv.push((key.into(), v));
            }
        }
    }
    props::set_many(&dir.join("server.properties"), !bedrock, &kv)
}

/// Copy a world (folder or .zip) into a new server.
pub fn import_world(ctx: &JobCtx, dir: &Path, bedrock: bool, source: &Path) -> Result<()> {
    ctx.status("Copying the world…");
    let tmp;
    let src_root = if source.is_file() {
        tmp = ctx.layout().tmp().join(format!("world-import-{}", ctx.id));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)?;
        crate::install::extract_zip(source, &tmp).context("unpacking the world .zip")?;
        tmp.clone()
    } else {
        tmp = PathBuf::new();
        source.to_path_buf()
    };
    let world = find_world(&src_root).ok_or_else(|| {
        anyhow!(
            "no Minecraft world (level.dat) was found in {}",
            source.display()
        )
    })?;
    let is_bedrock_world = world.join("db").is_dir();
    if is_bedrock_world != bedrock {
        bail!(
            "that's a {} world, but this is a {} server",
            if is_bedrock_world { "Bedrock" } else { "Java" },
            if bedrock { "Bedrock" } else { "Java" }
        );
    }
    let (dest, level_name) = if bedrock {
        let name = std::fs::read_to_string(world.join("levelname.txt"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.contains(['/', '\\', ':', '\n']))
            .unwrap_or_else(|| "Imported world".into());
        (dir.join("worlds").join(&name), name)
    } else {
        (dir.join("world"), "world".to_string())
    };
    if dest.exists() {
        bail!("{} already exists", dest.display());
    }
    copy_dir(&world, &dest)?;
    if !tmp.as_os_str().is_empty() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    props::set_many(
        &dir.join("server.properties"),
        !bedrock,
        &[("level-name".into(), level_name)],
    )?;
    ctx.log(format!("World copied from {}.", source.display()));
    Ok(())
}

/// The folder holding level.dat (the source itself, or one or two levels down).
pub fn find_world(root: &Path) -> Option<PathBuf> {
    walkdir::WalkDir::new(root)
        .max_depth(3)
        .into_iter()
        .filter_map(Result::ok)
        .find(|e| e.file_type().is_file() && e.file_name() == "level.dat")
        .and_then(|e| e.path().parent().map(Path::to_path_buf))
}

pub fn copy_dir(from: &Path, to: &Path) -> Result<u64> {
    let mut n = 0;
    for entry in walkdir::WalkDir::new(from) {
        let entry = entry?;
        let rel = entry.path().strip_prefix(from)?;
        let dest = to.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&dest)?;
        } else if entry.file_type().is_file() {
            if let Some(p) = dest.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::copy(entry.path(), &dest)
                .with_context(|| format!("copying {}", entry.path().display()))?;
            n += 1;
        }
    }
    Ok(n)
}

// ------------------------------------------------------------------ launching

#[derive(Debug, Clone, PartialEq)]
pub enum Launch {
    /// `java -jar <jar> nogui` (path relative to the server folder).
    Jar(PathBuf),
    /// Modern Forge/NeoForge: `java @<args file> nogui`.
    ArgFile(PathBuf),
    /// Bedrock Dedicated Server.
    Exe(PathBuf),
}

fn args_file_name() -> &'static str {
    if cfg!(windows) {
        "win_args.txt"
    } else {
        "unix_args.txt"
    }
}

/// How to run this server, from what's in its folder.
pub fn launch(s: &Server) -> Result<Launch> {
    let dir = &s.path;
    if s.loader.is_bedrock() {
        let exe = dir.join(if cfg!(windows) {
            "bedrock_server.exe"
        } else {
            "bedrock_server"
        });
        if !exe.exists() {
            bail!("bedrock_server isn't in {}", dir.display());
        }
        return Ok(Launch::Exe(exe));
    }
    if let Some(j) = s.jar.as_deref().filter(|j| !j.trim().is_empty()) {
        if !dir.join(j).is_file() {
            bail!("{j} isn't in the server folder");
        }
        return Ok(Launch::Jar(PathBuf::from(j)));
    }
    let found = match s.loader {
        Loader::Forge | Loader::Neoforge => forge_args_file(dir, s.loader_version.as_deref())
            .map(Launch::ArgFile)
            .or_else(|| legacy_forge_jar(dir).map(Launch::Jar)),
        Loader::Fabric => existing(
            dir,
            &["fabric-server-launch.jar", "fabric-server-launcher.jar"],
        )
        .map(Launch::Jar),
        Loader::Paper => existing(dir, &["paper.jar"])
            .or_else(|| jar_starting(dir, "paper"))
            .map(Launch::Jar),
        Loader::Purpur => existing(dir, &["purpur.jar"])
            .or_else(|| jar_starting(dir, "purpur"))
            .map(Launch::Jar),
        Loader::Vanilla => existing(dir, &["server.jar"])
            .or_else(|| jar_starting(dir, "minecraft_server"))
            .map(Launch::Jar),
        Loader::Custom | Loader::Bedrock => None,
    };
    found.ok_or_else(|| {
        anyhow!(
            "couldn't find the {} server files in {}",
            s.loader.label(),
            dir.display()
        )
    })
}

fn existing(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .find(|n| dir.join(n).is_file())
        .map(PathBuf::from)
}

pub fn jar_starting(dir: &Path, prefix: &str) -> Option<PathBuf> {
    let mut jars: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            l.starts_with(prefix) && l.ends_with(".jar") && !l.contains("installer")
        })
        .collect();
    jars.sort_by(|a, b| crate::util::cmp_versions(b, a));
    jars.into_iter().next().map(PathBuf::from)
}

/// `libraries/net/(minecraftforge/forge|neoforged/neoforge|neoforged/forge)/<v>/win_args.txt`,
/// preferring the installed loader version.
pub fn forge_args_file(dir: &Path, want: Option<&str>) -> Option<PathBuf> {
    let mut found: Vec<(PathBuf, std::time::SystemTime)> = vec![];
    for base in [
        "libraries/net/minecraftforge/forge",
        "libraries/net/neoforged/neoforge",
        "libraries/net/neoforged/forge",
    ] {
        for e in std::fs::read_dir(dir.join(base))
            .into_iter()
            .flatten()
            .flatten()
        {
            let f = e.path().join(args_file_name());
            if f.is_file() {
                let rel = PathBuf::from(base)
                    .join(e.file_name())
                    .join(args_file_name());
                let t = f
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                found.push((rel, t));
            }
        }
    }
    if let Some(w) = want {
        if let Some((p, _)) = found.iter().find(|(p, _)| {
            p.parent()
                .and_then(|d| d.file_name())
                .is_some_and(|n| n.to_string_lossy().ends_with(w))
        }) {
            return Some(p.clone());
        }
    }
    found.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    found.into_iter().next().map(|(p, _)| p)
}

/// Forge for Minecraft 1.16 and older: `forge-1.12.2-14.23.5.2860.jar` in the folder.
pub fn legacy_forge_jar(dir: &Path) -> Option<PathBuf> {
    jar_starting(dir, "forge-")
}

/// java arguments for a launch (memory, encoding, the user's extras, then what to run).
pub fn java_args(s: &Server, launch: &Launch) -> Vec<String> {
    let mem = s.memory_mb.max(512);
    let mut args = vec![
        format!("-Xms{}M", mem.min(1024)),
        format!("-Xmx{mem}M"),
        "-XX:+UseG1GC".into(),
        "-XX:+ParallelRefProcEnabled".into(),
        "-XX:MaxGCPauseMillis=200".into(),
        "-XX:+DisableExplicitGC".into(),
        "-Dfile.encoding=UTF-8".into(),
    ];
    if s.java_major_offline() >= 18 {
        args.push("-Dstdout.encoding=UTF-8".into());
        args.push("-Dstderr.encoding=UTF-8".into());
    }
    args.extend(split_args(&s.jvm_args));
    match launch {
        Launch::Jar(j) => {
            args.push("-jar".into());
            args.push(crate::util::slash(j));
        }
        Launch::ArgFile(f) => args.push(format!("@{}", crate::util::slash(f))),
        Launch::Exe(_) => {}
    }
    args.push("nogui".into());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(dir: &Path, loader: Loader) -> Server {
        Server {
            name: "t".into(),
            path: dir.to_path_buf(),
            loader,
            mc_version: "1.21.1".into(),
            ..Default::default()
        }
    }

    #[test]
    fn launch_detection() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert!(launch(&server(p, Loader::Paper)).is_err());
        std::fs::write(p.join("paper-1.21.1-120.jar"), "").unwrap();
        std::fs::write(p.join("paper-1.21.1-99.jar"), "").unwrap();
        assert_eq!(
            launch(&server(p, Loader::Paper)).unwrap(),
            Launch::Jar("paper-1.21.1-120.jar".into())
        );
        std::fs::write(p.join("paper.jar"), "").unwrap();
        assert_eq!(
            launch(&server(p, Loader::Paper)).unwrap(),
            Launch::Jar("paper.jar".into())
        );

        let args_dir = p.join("libraries/net/neoforged/neoforge/21.1.77");
        std::fs::create_dir_all(&args_dir).unwrap();
        std::fs::write(args_dir.join(args_file_name()), "").unwrap();
        let mut s = server(p, Loader::Neoforge);
        s.loader_version = Some("21.1.77".into());
        let l = launch(&s).unwrap();
        assert_eq!(
            l,
            Launch::ArgFile(
                PathBuf::from("libraries/net/neoforged/neoforge/21.1.77").join(args_file_name())
            )
        );
        s.memory_mb = 4096;
        s.jvm_args = "-Dfoo=\"a b\"".into();
        let a = java_args(&s, &l);
        assert_eq!(a[1], "-Xmx4096M");
        assert!(a.contains(&"-Dfoo=a b".to_string()));
        assert!(a[a.len() - 2].starts_with("@libraries/net/neoforged/neoforge/21.1.77/"));
        assert_eq!(a.last().unwrap(), "nogui");
    }

    #[test]
    fn bedrock_update_keeps_settings() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("srv");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("server.properties"), "server-name=Mine\n").unwrap();
        let zip = d.path().join("bds.zip");
        {
            let f = std::fs::File::create(&zip).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let o = zip::write::SimpleFileOptions::default();
            use std::io::Write;
            w.start_file("bedrock_server.exe", o).unwrap();
            w.write_all(b"new exe").unwrap();
            w.start_file("server.properties", o).unwrap();
            w.write_all(b"server-name=Dedicated Server\n").unwrap();
            w.start_file("behavior_packs/vanilla/manifest.json", o)
                .unwrap();
            w.write_all(b"{}").unwrap();
            w.finish().unwrap();
        }
        unpack_bedrock(&zip, &dir).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("server.properties")).unwrap(),
            "server-name=Mine\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("bedrock_server.exe")).unwrap(),
            "new exe"
        );
        assert!(dir.join("behavior_packs/vanilla/manifest.json").exists());
    }

    #[test]
    fn worlds_are_found() {
        let d = tempfile::tempdir().unwrap();
        let w = d.path().join("saves/My World");
        std::fs::create_dir_all(w.join("region")).unwrap();
        std::fs::write(w.join("level.dat"), "x").unwrap();
        assert_eq!(find_world(d.path()).unwrap(), w);
    }
}
