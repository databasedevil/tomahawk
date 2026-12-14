//! Reading a server's console: what happened (joins, chat, deaths…) from each log line.
//! Java servers log in a few formats (Vanilla/Paper, Forge/NeoForge, Fabric); Bedrock
//! Dedicated Server has its own.

use regex::Regex;
use std::collections::BTreeSet;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Ready,
    Join(String),
    Leave(String),
    Chat(String, String),
    /// A death or advancement message, as the server printed it.
    Death(String),
    Advancement(String),
    /// `save-all flush` finished.
    Saved,
    /// Reply to `list`.
    Players(Vec<String>),
    /// Bedrock: a player connected (name, xuid).
    BedrockJoin(String, String),
    BedrockLeave(String),
    /// Bedrock `save query`: the world is ready to copy; the file list follows.
    BedrockSaveReady,
    BedrockFiles(Vec<(String, u64)>),
}

/// Remove ANSI colour codes and Minecraft § formatting.
pub fn clean(line: &str) -> String {
    static ANSI: OnceLock<Regex> = OnceLock::new();
    let re = ANSI.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap());
    let s = re.replace_all(line, "");
    let mut out = String::with_capacity(s.len());
    let mut skip = false;
    for c in s.chars() {
        if skip {
            skip = false;
            continue;
        }
        if c == '§' {
            skip = true;
            continue;
        }
        if c == '\r' {
            continue;
        }
        out.push(c);
    }
    out
}

/// The message part of a Java server log line, if it's an INFO line.
fn java_message(line: &str) -> Option<&str> {
    if !line.starts_with('[') {
        return None;
    }
    if let Some(i) = line.find("]: ") {
        let prefix = &line[..i];
        if prefix.contains("INFO") {
            return Some(&line[i + 3..]);
        }
        return None;
    }
    // Fabric: [12:00:00] [Server thread/INFO] (Minecraft) message
    static FABRIC: OnceLock<Regex> = OnceLock::new();
    let re =
        FABRIC.get_or_init(|| Regex::new(r"^\[[^\]]*\] \[[^\]]*INFO\] \([^)]*\) (.*)$").unwrap());
    re.captures(line).map(|c| c.get(1).unwrap().as_str())
}

struct JavaPatterns {
    join: Regex,
    leave: Regex,
    chat: Regex,
    advancement: Regex,
    death: Regex,
    list: Regex,
}

fn java_patterns() -> &'static JavaPatterns {
    static P: OnceLock<JavaPatterns> = OnceLock::new();
    P.get_or_init(|| JavaPatterns {
        join: Regex::new(r"^([A-Za-z0-9_.]{1,20}) joined the game$").unwrap(),
        leave: Regex::new(r"^([A-Za-z0-9_.]{1,20}) left the game$").unwrap(),
        chat: Regex::new(r"^(?:\[Not Secure\] )?<([A-Za-z0-9_.]{1,20})> (.*)$").unwrap(),
        advancement: Regex::new(
            r"^([A-Za-z0-9_.]{1,20}) has (made the advancement|completed the challenge|reached the goal) \[.+\]$",
        )
        .unwrap(),
        death: Regex::new(
            r"^([A-Za-z0-9_.]{1,20}) (was |were |drowned|died|fell |blew up|burned|went up in flames|went off with a bang|walked into|tried to swim in lava|hit the ground|starved|suffocated|froze|withered|experienced kinetic energy|discovered the floor was lava|didn't want to live|left the confines|is no more)",
        )
        .unwrap(),
        list: Regex::new(r"^There are \d+ of a max(?: of)? \d+ players online:\s*(.*)$").unwrap(),
    })
}

/// What a console line means. `online` is who's on now (deaths are only believed for them).
pub fn parse(line: &str, bedrock: bool, online: &BTreeSet<String>) -> Option<Event> {
    if bedrock {
        return parse_bedrock(line);
    }
    let msg = java_message(line)?.trim_end();
    let p = java_patterns();
    if msg.starts_with("Done (") && msg.contains("For help") {
        return Some(Event::Ready);
    }
    if msg == "Saved the game" {
        return Some(Event::Saved);
    }
    if let Some(c) = p.chat.captures(msg) {
        return Some(Event::Chat(c[1].to_string(), c[2].to_string()));
    }
    if let Some(c) = p.join.captures(msg) {
        return Some(Event::Join(c[1].to_string()));
    }
    if let Some(c) = p.leave.captures(msg) {
        return Some(Event::Leave(c[1].to_string()));
    }
    if let Some(c) = p.list.captures(msg) {
        let names = c[1]
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        return Some(Event::Players(names));
    }
    if p.advancement.is_match(msg) {
        return Some(Event::Advancement(msg.to_string()));
    }
    if let Some(c) = p.death.captures(msg) {
        if online.contains(&c[1]) {
            return Some(Event::Death(msg.to_string()));
        }
    }
    None
}

fn parse_bedrock(line: &str) -> Option<Event> {
    static JOIN: OnceLock<Regex> = OnceLock::new();
    static LEAVE: OnceLock<Regex> = OnceLock::new();
    let msg = match line.find("] ") {
        Some(i) if line.starts_with('[') => &line[i + 2..],
        _ => line,
    }
    .trim_end();
    if msg.contains("Files are now ready to be copied") {
        return Some(Event::BedrockSaveReady);
    }
    if msg.starts_with("Server started.") {
        return Some(Event::Ready);
    }
    let join = JOIN.get_or_init(|| Regex::new(r"^Player connected: (.+?), xuid: (\d*)").unwrap());
    if let Some(c) = join.captures(msg) {
        return Some(Event::BedrockJoin(c[1].to_string(), c[2].to_string()));
    }
    let leave = LEAVE.get_or_init(|| Regex::new(r"^Player disconnected: (.+?), xuid").unwrap());
    if let Some(c) = leave.captures(msg) {
        return Some(Event::BedrockLeave(c[1].to_string()));
    }
    None
}

/// Bedrock's file list after "Files are now ready to be copied":
/// `Bedrock level/db/000005.ldb:2215, Bedrock level/level.dat:1234`
pub fn bedrock_files(line: &str) -> Option<Vec<(String, u64)>> {
    let mut out = vec![];
    for part in line.trim().split(", ") {
        let (path, len) = part.rsplit_once(':')?;
        out.push((path.to_string(), len.trim().parse().ok()?));
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    #[test]
    fn vanilla_and_paper_lines() {
        let on: BTreeSet<String> = ["Steve".to_string()].into();
        assert_eq!(
            parse(
                "[18:00:01] [Server thread/INFO]: Done (3.104s)! For help, type \"help\"",
                false,
                &none()
            ),
            Some(Event::Ready)
        );
        assert_eq!(
            parse("[18:00:02 INFO]: Steve joined the game", false, &none()),
            Some(Event::Join("Steve".into()))
        );
        assert_eq!(
            parse(
                "[18:00:03] [Server thread/INFO]: [Not Secure] <Steve> hello <world>",
                false,
                &none()
            ),
            Some(Event::Chat("Steve".into(), "hello <world>".into()))
        );
        assert_eq!(
            parse(
                "[18:00:04] [Server thread/INFO]: Steve was slain by Zombie",
                false,
                &on
            ),
            Some(Event::Death("Steve was slain by Zombie".into()))
        );
        // Not believed for someone who isn't online.
        assert_eq!(
            parse(
                "[18:00:04] [Server thread/INFO]: Alex was slain by Zombie",
                false,
                &on
            ),
            None
        );
        assert_eq!(
            parse(
                "[18:00:05] [Server thread/INFO]: Steve has made the advancement [Stone Age]",
                false,
                &on
            ),
            Some(Event::Advancement(
                "Steve has made the advancement [Stone Age]".into()
            ))
        );
        assert_eq!(
            parse("[18:00:06] [Server thread/INFO]: There are 2 of a max of 20 players online: Steve, Alex", false, &on),
            Some(Event::Players(vec!["Steve".into(), "Alex".into()]))
        );
        assert_eq!(
            parse(
                "[18:00:07] [Server thread/INFO]: Saved the game",
                false,
                &on
            ),
            Some(Event::Saved)
        );
        assert_eq!(
            parse(
                "[18:00:08] [Server thread/WARN]: Steve joined the game",
                false,
                &on
            ),
            None
        );
        // A chat line can't pretend to be a join.
        assert_eq!(
            parse(
                "[18:00:09] [Server thread/INFO]: <Alex> Steve joined the game",
                false,
                &on
            ),
            Some(Event::Chat("Alex".into(), "Steve joined the game".into()))
        );
    }

    #[test]
    fn forge_and_fabric_lines() {
        assert_eq!(
            parse("[13Dec2026 18:00:00.123] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: Steve left the game", false, &none()),
            Some(Event::Leave("Steve".into()))
        );
        assert_eq!(
            parse(
                "[18:00:00] [Server thread/INFO] (Minecraft) Done (5.2s)! For help, type \"help\"",
                false,
                &none()
            ),
            Some(Event::Ready)
        );
    }

    #[test]
    fn bedrock_lines() {
        assert_eq!(
            parse(
                "[2026-12-13 18:00:00:123 INFO] Server started.",
                true,
                &none()
            ),
            Some(Event::Ready)
        );
        assert_eq!(
            parse("[2026-12-13 18:00:01:000 INFO] Player connected: Cool Kid 42, xuid: 2535412345678901", true, &none()),
            Some(Event::BedrockJoin("Cool Kid 42".into(), "2535412345678901".into()))
        );
        assert_eq!(
            parse("[2026-12-13 18:00:02:000 INFO] Player disconnected: Cool Kid 42, xuid: 2535412345678901, pfid: abc", true, &none()),
            Some(Event::BedrockLeave("Cool Kid 42".into()))
        );
        assert_eq!(
            parse(
                "Data saved. Files are now ready to be copied.",
                true,
                &none()
            ),
            Some(Event::BedrockSaveReady)
        );
        assert_eq!(
            bedrock_files("Bedrock level/db/000005.ldb:2215, Bedrock level/level.dat:1234"),
            Some(vec![
                ("Bedrock level/db/000005.ldb".into(), 2215),
                ("Bedrock level/level.dat".into(), 1234)
            ])
        );
    }

    #[test]
    fn colours_are_removed() {
        assert_eq!(clean("\x1b[32mHello\x1b[0m §aworld\r"), "Hello world");
    }
}
