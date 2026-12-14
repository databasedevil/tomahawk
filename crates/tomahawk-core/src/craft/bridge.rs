//! TomaCraft ↔ TomaCord: relay a server's chat and events to a Discord channel.
//!
//! Tomahawk and the bot (runtime.js) talk through files in `data\tomacraft\bridge`:
//! - `<server>.out.jsonl`: events for Discord, appended by Tomahawk, taken by the bot;
//! - `<server>.in.jsonl`: Discord messages for the game, appended by the bot, taken here;
//! - `<server>.status.json`: who's online, for the bot's /minecraft command.
//!
//! A file is "taken" by renaming it first, so neither side reads half a line.

use super::console::Event;
use super::Craft;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const OUT_MAX: u64 = 512 * 1024;
static LAST_STATUS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn out_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.out.jsonl"))
}
fn in_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.in.jsonl"))
}
fn status_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.status.json"))
}

fn post(craft: &Craft, id: &str, event: Value, chat: bool) {
    let Ok(s) = craft.server(id) else { return };
    let Some(b) = s
        .bridge
        .filter(|b| !b.channel_id.is_empty() && !b.bot.is_empty())
    else {
        return;
    };
    if (chat && !b.chat) || (!chat && !b.events) {
        return;
    }
    let dir = craft.bridge_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = out_file(&dir, id);
    // Nobody is taking events (bot off): don't let the file grow forever.
    if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > OUT_MAX {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{event}");
    }
}

pub(super) fn on_event(craft: &Craft, id: &str, event: &Event) {
    let (v, chat) = match event {
        Event::Ready => (json!({ "kind": "start" }), false),
        Event::Join(p) | Event::BedrockJoin(p, _) => {
            (json!({ "kind": "join", "player": p }), false)
        }
        Event::Leave(p) | Event::BedrockLeave(p) => {
            (json!({ "kind": "leave", "player": p }), false)
        }
        Event::Chat(p, t) => (json!({ "kind": "chat", "player": p, "text": t }), true),
        Event::Death(t) => (json!({ "kind": "death", "text": t }), false),
        Event::Advancement(t) => (json!({ "kind": "advancement", "text": t }), false),
        _ => return,
    };
    post(craft, id, v, chat);
}

pub(super) fn on_stopped(craft: &Craft, id: &str, crashed: bool) {
    post(
        craft,
        id,
        json!({ "kind": if crashed { "crash" } else { "stop" } }),
        false,
    );
}

/// Take everything in a queue file.
fn take(path: &Path) -> Vec<Value> {
    if !path.exists() {
        return vec![];
    }
    let taking = path.with_extension("jsonl.taking");
    if std::fs::rename(path, &taking).is_err() {
        return vec![];
    }
    let text = std::fs::read_to_string(&taking).unwrap_or_default();
    let _ = std::fs::remove_file(&taking);
    text.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn strip(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| *c != '§' && !c.is_control())
        .take(max)
        .collect()
}

/// The console command that shows a Discord message in game.
pub fn tellraw(bedrock: bool, author: &str, text: &str) -> String {
    let author = strip(author, 32);
    let text = strip(text, 240);
    if bedrock {
        let body = format!("§9[Discord]§r <{author}> {text}");
        format!("tellraw @a {}", json!({ "rawtext": [ { "text": body } ] }))
    } else {
        format!(
            "tellraw @a {}",
            json!([
                "",
                { "text": "[Discord] ", "color": "blue" },
                { "text": format!("<{author}> "), "color": "gray" },
                { "text": text }
            ])
        )
    }
}

/// Every second: deliver Discord messages to servers, refresh status files.
pub(super) fn tick(craft: &Craft) {
    let dir = craft.bridge_dir();
    for (id, s) in craft.servers() {
        let Some(b) = s.bridge.as_ref().filter(|b| !b.channel_id.is_empty()) else {
            continue;
        };
        if b.chat {
            for m in take(&in_file(&dir, &id)) {
                let (Some(author), Some(text)) = (m["author"].as_str(), m["text"].as_str()) else {
                    continue;
                };
                if craft.is_ready(&id) {
                    let _ = craft.send(&id, &tellraw(s.loader.is_bedrock(), author, text));
                }
            }
        }
        if let Ok(info) = craft.info(&id) {
            let status = json!({
                "name": info.name,
                "state": info.state,
                "players": info.players,
                "max": info.max_players,
                "version": info.mc_version,
                "loader": info.loader_label,
            })
            .to_string();
            let mut last = LAST_STATUS.lock().unwrap();
            let map = last.get_or_insert_with(HashMap::new);
            if map.get(&id) != Some(&status)
                && std::fs::create_dir_all(&dir).is_ok()
                && std::fs::write(status_file(&dir, &id), &status).is_ok()
            {
                map.insert(id.clone(), status);
            }
        }
    }
}

pub(super) fn forget(craft: &Craft, id: &str) {
    let dir = craft.bridge_dir();
    for p in [out_file(&dir, id), in_file(&dir, id), status_file(&dir, id)] {
        let _ = std::fs::remove_file(p);
    }
    if let Some(m) = LAST_STATUS.lock().unwrap().as_mut() {
        m.remove(id);
    }
}

/// What a bot needs to know to relay its servers (passed as TOMACRAFT_BRIDGES).
pub fn for_bot(craft: &Craft, bot: &str) -> Vec<Value> {
    let dir = craft.bridge_dir();
    let _ = std::fs::create_dir_all(&dir);
    craft
        .servers()
        .into_iter()
        .filter_map(|(id, s)| {
            let b = s.bridge?;
            (b.bot == bot && !b.channel_id.is_empty()).then(|| {
                json!({
                    "server": id,
                    "name": s.name,
                    "channel": b.channel_id,
                    "chat": b.chat,
                    "events": b.events,
                    "bedrock": s.loader.is_bedrock(),
                    "dir": dir,
                })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tellraw_is_escaped() {
        let j = tellraw(false, "Ann§c", "hi \"there\"\nop me");
        assert!(j.starts_with("tellraw @a [\"\",{"));
        assert!(j.contains(r#"hi \"there\"op me"#));
        assert!(!j.contains('§'));
        assert!(!j.contains('\n'));
        let b = tellraw(true, "Ann", "yo");
        assert_eq!(
            b,
            r#"tellraw @a {"rawtext":[{"text":"§9[Discord]§r <Ann> yo"}]}"#
        );
    }

    #[test]
    fn queues_are_taken_once() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.in.jsonl");
        std::fs::write(
            &p,
            "{\"author\":\"a\",\"text\":\"1\"}\nnot json\n{\"author\":\"b\",\"text\":\"2\"}\n",
        )
        .unwrap();
        let got = take(&p);
        assert_eq!(got.len(), 2);
        assert!(take(&p).is_empty());
    }
}
