//! World backups: on demand or on a schedule, safe while the server runs.
//!
//! Java: `save-off`, `save-all flush`, wait for "Saved the game", zip, `save-on`.
//! Bedrock: `save hold`, poll `save query` until it lists the files (and their lengths, which
//! the copies are cut to), zip, `save resume`.
//! Backups go to `<root>\minecraft-backups\<id>\`.

use super::{now_unix, Craft, JobCtx, Server};
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use zip::write::SimpleFileOptions;

#[derive(Debug, Clone, Serialize)]
pub struct BackupFile {
    pub name: String,
    pub size: u64,
    pub created: u64,
    pub auto: bool,
}

pub fn list(craft: &Craft, id: &str) -> Result<Vec<BackupFile>> {
    let dir = craft.backups_dir(id);
    let mut out: Vec<BackupFile> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.ends_with(".zip") {
                return None;
            }
            let m = e.metadata().ok()?;
            Some(BackupFile {
                auto: name.ends_with(" auto.zip"),
                size: m.len(),
                created: m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                name,
            })
        })
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(b.created));
    Ok(out)
}

fn stamp() -> String {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    )
}

/// The world folders of a Java server: the main one plus Bukkit-style nether/end folders.
fn java_world_dirs(s: &Server) -> Vec<String> {
    let level = s.level_name();
    [
        level.clone(),
        format!("{level}_nether"),
        format!("{level}_the_end"),
    ]
    .into_iter()
    .filter(|d| s.path.join(d).is_dir())
    .collect()
}

/// Start a backup in the background.
pub fn start(craft: &Arc<Craft>, id: &str, auto: bool) -> Result<()> {
    let s = craft.server(id)?;
    let has_world = if s.loader.is_bedrock() {
        s.path.join("worlds").join(s.level_name()).is_dir()
    } else {
        !java_world_dirs(&s).is_empty()
    };
    if !has_world {
        bail!("there's no world to back up yet (start the server once)");
    }
    craft.run_job(id, "Backup", move |ctx| {
        let file = run(ctx, auto, if auto { "auto" } else { "manual" })?;
        ctx.log(format!(
            "Backup saved: {}",
            file.file_name().unwrap_or_default().to_string_lossy()
        ));
        if auto {
            prune(ctx.craft(), &ctx.id)?;
        }
        Ok(())
    })
}

fn run(ctx: &JobCtx, auto: bool, tag: &str) -> Result<PathBuf> {
    let craft = ctx.craft();
    let id = &ctx.id;
    let s = craft.server(id)?;
    let dir = craft.backups_dir(id);
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{id} {} {tag}.zip", stamp()));
    let running = craft.is_ready(id);
    craft.set_played(id, false);
    let result = if s.loader.is_bedrock() {
        if running {
            bedrock_live(ctx, &s, &dest)
        } else {
            ctx.status("Backing up the world…");
            let level = s.level_name();
            zip_dirs(&s.path.join("worlds"), &[level], &dest)
        }
    } else {
        let worlds = java_world_dirs(&s);
        if running {
            java_live(ctx, &s, &worlds, &dest)
        } else {
            ctx.status("Backing up the world…");
            zip_dirs(&s.path, &worlds, &dest)
        }
    };
    if let Err(e) = result {
        let _ = std::fs::remove_file(dest.with_extension("part"));
        if auto {
            craft.set_played(id, true);
        }
        return Err(e);
    }
    Ok(dest)
}

fn java_live(ctx: &JobCtx, s: &Server, worlds: &[String], dest: &Path) -> Result<()> {
    let craft = ctx.craft();
    let id = &ctx.id;
    ctx.status("Saving the world…");
    let before = craft.saves(id);
    craft.send(id, "save-off")?;
    craft.send(id, "save-all flush")?;
    let until = Instant::now() + Duration::from_secs(120);
    while craft.saves(id) == before && Instant::now() < until && craft.is_running(id) {
        std::thread::sleep(Duration::from_millis(250));
    }
    if craft.saves(id) == before {
        ctx.log("The server didn't confirm the save in time; backing up what's on disk.");
    }
    ctx.status("Backing up the world…");
    let r = zip_dirs(&s.path, worlds, dest);
    if craft.is_running(id) {
        let _ = craft.send(id, "save-on");
    }
    r
}

fn bedrock_live(ctx: &JobCtx, s: &Server, dest: &Path) -> Result<()> {
    let craft = ctx.craft();
    let id = &ctx.id;
    ctx.status("Pausing saves…");
    craft.take_bedrock_files(id);
    craft.send(id, "save hold")?;
    let r = (|| {
        let until = Instant::now() + Duration::from_secs(90);
        let files = loop {
            std::thread::sleep(Duration::from_secs(1));
            if let Some(f) = craft.take_bedrock_files(id) {
                break f;
            }
            if Instant::now() > until || !craft.is_running(id) {
                bail!("the server didn't get the world ready to copy");
            }
            craft.send(id, "save query")?;
        };
        ctx.status("Backing up the world…");
        zip_bedrock_files(&s.path.join("worlds"), &files, dest)
    })();
    if craft.is_running(id) {
        let _ = craft.send(id, "save resume");
    }
    r
}

fn options() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true)
}

/// Zip `dirs` (relative to `base`), skipping session.lock (Java holds it open).
pub fn zip_dirs(base: &Path, dirs: &[String], dest: &Path) -> Result<()> {
    let part = dest.with_extension("part");
    let mut w = zip::ZipWriter::new(File::create(&part)?);
    let mut buf = vec![0u8; 256 * 1024];
    for d in dirs {
        for entry in walkdir::WalkDir::new(base.join(d)) {
            let entry = entry?;
            let rel = entry.path().strip_prefix(base)?;
            let name = crate::util::slash(rel);
            if entry.file_type().is_dir() {
                w.add_directory(format!("{name}/"), options())?;
                continue;
            }
            if !entry.file_type().is_file() || entry.file_name() == "session.lock" {
                continue;
            }
            let mut f = match File::open(entry.path()) {
                Ok(f) => f,
                Err(e) => {
                    return Err(e).with_context(|| format!("reading {name}"));
                }
            };
            w.start_file(name, options())?;
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                w.write_all(&buf[..n])?;
            }
        }
    }
    w.finish()?;
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// Bedrock: copy exactly the listed files, each cut to the length the server gave.
fn zip_bedrock_files(worlds: &Path, files: &[(String, u64)], dest: &Path) -> Result<()> {
    let part = dest.with_extension("part");
    let mut w = zip::ZipWriter::new(File::create(&part)?);
    let mut buf = vec![0u8; 256 * 1024];
    for (rel, len) in files {
        if rel.contains("..") {
            bail!("unexpected file name from the server: {rel}");
        }
        let mut f = File::open(worlds.join(rel)).with_context(|| format!("reading {rel}"))?;
        w.start_file(rel.replace('\\', "/"), options())?;
        let mut left = *len;
        while left > 0 {
            let want = buf.len().min(left as usize);
            let n = f.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            w.write_all(&buf[..n])?;
            left -= n as u64;
        }
    }
    w.finish()?;
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// Delete automatic backups beyond the number to keep.
fn prune(craft: &Craft, id: &str) -> Result<()> {
    let keep = craft.server(id)?.backups.keep.max(1) as usize;
    let dir = craft.backups_dir(id);
    for b in list(craft, id)?.into_iter().filter(|b| b.auto).skip(keep) {
        let _ = std::fs::remove_file(dir.join(&b.name));
    }
    Ok(())
}

fn safe_name(name: &str) -> Result<&str> {
    if name.contains(['/', '\\']) || name.contains("..") || !name.ends_with(".zip") {
        bail!("not a backup: {name}");
    }
    Ok(name)
}

pub fn delete(craft: &Craft, id: &str, name: &str) -> Result<()> {
    let path = craft.backups_dir(id).join(safe_name(name)?);
    trash::delete(&path).or_else(|_| std::fs::remove_file(&path).map_err(anyhow::Error::from))?;
    Ok(())
}

/// Put a backup back (server must be stopped). The current world is backed up first.
pub fn restore(craft: &Arc<Craft>, id: &str, name: &str) -> Result<()> {
    let s = craft.server(id)?;
    if craft.is_running(id) {
        bail!("stop the server before restoring a backup");
    }
    let file = craft.backups_dir(id).join(safe_name(name)?);
    if !file.is_file() {
        bail!("{name} is gone");
    }
    let name = name.to_string();
    craft.run_job(id, "Restore", move |ctx| {
        let has_world = if s.loader.is_bedrock() {
            s.path.join("worlds").join(s.level_name()).is_dir()
        } else {
            !java_world_dirs(&s).is_empty()
        };
        if has_world {
            ctx.status("Backing up the current world first…");
            let safety = run(ctx, false, "before-restore")?;
            ctx.log(format!(
                "Current world saved as {}",
                safety.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        ctx.status("Restoring…");
        let (base, dirs) = if s.loader.is_bedrock() {
            (s.path.join("worlds"), vec![s.level_name()])
        } else {
            (s.path.clone(), java_world_dirs(&s))
        };
        for d in &dirs {
            std::fs::remove_dir_all(base.join(d))
                .with_context(|| format!("removing the current {d}"))?;
        }
        extract_into(&file, &base)?;
        ctx.log(format!("Restored {name}."));
        Ok(())
    })
}

/// Unzip keeping paths as they are (no top-folder stripping), refusing unsafe paths.
fn extract_into(zip_path: &Path, dest: &Path) -> Result<()> {
    let mut a = zip::ZipArchive::new(File::open(zip_path)?)?;
    for i in 0..a.len() {
        let mut f = a.by_index(i)?;
        let rel = f
            .enclosed_name()
            .ok_or_else(|| anyhow!("unsafe path in backup: {}", f.name()))?;
        let out = dest.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut w = File::create(&out)?;
            std::io::copy(&mut f, &mut w)?;
        }
    }
    Ok(())
}

/// Every minute: start scheduled backups that are due.
pub(super) fn schedule_tick(craft: &Arc<Craft>) {
    let now = now_unix();
    for (id, s) in craft.servers() {
        if !s.backups.enabled || s.backups.every_hours == 0 || craft.job(&id).is_some() {
            continue;
        }
        let last_auto = list(craft, &id)
            .ok()
            .and_then(|l| l.into_iter().find(|b| b.auto).map(|b| b.created));
        let due = match last_auto {
            None => true,
            Some(t) => now.saturating_sub(t) >= u64::from(s.backups.every_hours) * 3600,
        };
        if !due {
            continue;
        }
        let played = craft.played(&id) || !craft.online_players(&id).is_empty();
        if s.backups.only_if_played && last_auto.is_some() && !played {
            continue;
        }
        let has_world = if s.loader.is_bedrock() {
            s.path.join("worlds").join(s.level_name()).is_dir()
        } else {
            s.path.join(s.level_name()).is_dir()
        };
        if has_world {
            let _ = start(craft, &id, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zips_and_restores_without_session_lock() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path();
        std::fs::create_dir_all(base.join("world/region")).unwrap();
        std::fs::write(base.join("world/level.dat"), "L").unwrap();
        std::fs::write(base.join("world/session.lock"), "lock").unwrap();
        std::fs::write(base.join("world/region/r.0.0.mca"), vec![7u8; 5000]).unwrap();
        std::fs::create_dir_all(base.join("world_nether/DIM-1")).unwrap();
        let dest = base.join("b.zip");
        zip_dirs(base, &["world".into(), "world_nether".into()], &dest).unwrap();
        let out = base.join("restored");
        extract_into(&dest, &out).unwrap();
        assert_eq!(
            std::fs::read(out.join("world/region/r.0.0.mca"))
                .unwrap()
                .len(),
            5000
        );
        assert!(!out.join("world/session.lock").exists());
        assert!(out.join("world_nether/DIM-1").is_dir());
    }

    #[test]
    fn bedrock_copies_are_cut_to_length() {
        let d = tempfile::tempdir().unwrap();
        let worlds = d.path();
        std::fs::create_dir_all(worlds.join("Bedrock level/db")).unwrap();
        std::fs::write(worlds.join("Bedrock level/db/000005.ldb"), b"0123456789").unwrap();
        std::fs::write(worlds.join("Bedrock level/level.dat"), b"abc").unwrap();
        let dest = worlds.join("b.zip");
        zip_bedrock_files(
            worlds,
            &[
                ("Bedrock level/db/000005.ldb".into(), 4),
                ("Bedrock level/level.dat".into(), 3),
            ],
            &dest,
        )
        .unwrap();
        let out = worlds.join("r");
        extract_into(&dest, &out).unwrap();
        assert_eq!(
            std::fs::read(out.join("Bedrock level/db/000005.ldb")).unwrap(),
            b"0123"
        );
        assert!(safe_name("../x.zip").is_err());
    }
}
