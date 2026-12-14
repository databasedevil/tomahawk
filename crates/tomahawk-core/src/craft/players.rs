//! The player panel: who's online, the allow list, operators and bans.
//!
//! While a server runs, changes go through its own commands (so it applies them at once).
//! While it's stopped, Tomahawk edits the files itself; Java needs the player's UUID for that,
//! which comes from Mojang (online-mode servers only).

use super::{net, props, Craft};
use anyhow::{anyhow, bail, Result};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize)]
pub struct Ban {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlayerLists {
    pub online: Vec<String>,
    pub running: bool,
    pub bedrock: bool,
    /// Only listed players may join.
    pub allow_list_on: bool,
    pub allow_list: Vec<String>,
    pub ops: Vec<String>,
    pub banned: Vec<Ban>,
    /// Bedrock has no ban list.
    pub can_ban: bool,
}

fn read_json(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok())
        .unwrap_or_default()
}

fn names(list: &[Value]) -> Vec<String> {
    let mut v: Vec<String> = list
        .iter()
        .filter_map(|e| e["name"].as_str().map(String::from))
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

const KNOWN: &str = ".tomacraft-players.json";

/// Bedrock files list players by xuid; remember names as players connect.
pub fn remember_xuid(dir: &Path, name: &str, xuid: &str) {
    if xuid.is_empty() {
        return;
    }
    let path = dir.join(KNOWN);
    let mut map: BTreeMap<String, String> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if map.get(xuid).map(String::as_str) != Some(name) {
        map.insert(xuid.to_string(), name.to_string());
        let _ = std::fs::write(
            &path,
            serde_json::to_string_pretty(&map).unwrap_or_default(),
        );
    }
}

fn known_xuids(dir: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(dir.join(KNOWN))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn lists(craft: &Craft, id: &str) -> Result<PlayerLists> {
    let s = craft.server(id)?;
    let dir = &s.path;
    let bedrock = s.loader.is_bedrock();
    let prop_on = |k: &str| s.prop(k).is_some_and(|v| v.trim() == "true");
    if bedrock {
        let known = known_xuids(dir);
        let ops = read_json(&dir.join("permissions.json"))
            .iter()
            .filter(|e| e["permission"] == "operator")
            .filter_map(|e| e["xuid"].as_str())
            .map(|x| known.get(x).cloned().unwrap_or_else(|| format!("xuid {x}")))
            .collect();
        Ok(PlayerLists {
            online: craft.online_players(id),
            running: craft.is_running(id),
            bedrock,
            allow_list_on: prop_on("allow-list") || prop_on("white-list"),
            allow_list: names(&read_json(&dir.join("allowlist.json"))),
            ops,
            banned: vec![],
            can_ban: false,
        })
    } else {
        Ok(PlayerLists {
            online: craft.online_players(id),
            running: craft.is_running(id),
            bedrock,
            allow_list_on: prop_on("white-list"),
            allow_list: names(&read_json(&dir.join("whitelist.json"))),
            ops: names(&read_json(&dir.join("ops.json"))),
            banned: read_json(&dir.join("banned-players.json"))
                .iter()
                .filter_map(|e| {
                    Some(Ban {
                        name: e["name"].as_str()?.to_string(),
                        reason: e["reason"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect(),
            can_ban: true,
        })
    }
}

fn valid_name(name: &str, bedrock: bool) -> bool {
    static JAVA: OnceLock<Regex> = OnceLock::new();
    static BEDROCK: OnceLock<Regex> = OnceLock::new();
    if bedrock {
        BEDROCK
            .get_or_init(|| Regex::new(r"^[A-Za-z0-9 _#]{1,24}$").unwrap())
            .is_match(name)
    } else {
        // Floodgate (Bedrock players on Java) names start with a dot.
        JAVA.get_or_init(|| Regex::new(r"^\.?[A-Za-z0-9_]{1,16}$").unwrap())
            .is_match(name)
    }
}

/// Do something to a player. `action`: allow, disallow, op, deop, ban, unban, kick,
/// allow_list_on, allow_list_off. Returns a short note for the person.
pub fn act(craft: &Craft, id: &str, action: &str, name: &str, reason: &str) -> Result<String> {
    let s = craft.server(id)?;
    let bedrock = s.loader.is_bedrock();
    let running = craft.is_ready(id);
    let reason: String = reason
        .replace(['\n', '\r', '"'], " ")
        .trim()
        .chars()
        .take(120)
        .collect();

    if action == "allow_list_on" || action == "allow_list_off" {
        let on = action == "allow_list_on";
        let key = if bedrock { "allow-list" } else { "white-list" };
        props::set_many(
            &s.properties_path(),
            !bedrock,
            &[(key.into(), on.to_string())],
        )?;
        if !bedrock && running {
            craft.send(id, if on { "whitelist on" } else { "whitelist off" })?;
            return Ok(format!(
                "Allow list turned {}.",
                if on { "on" } else { "off" }
            ));
        }
        return Ok(if running {
            "Saved; restart the server to apply it.".into()
        } else {
            format!("Allow list turned {}.", if on { "on" } else { "off" })
        });
    }

    let name = name.trim();
    if !valid_name(name, bedrock) {
        bail!("“{name}” isn't a valid player name");
    }
    let q = |n: &str| {
        if bedrock {
            format!("\"{n}\"")
        } else {
            n.to_string()
        }
    };

    if running {
        let cmd = match (action, bedrock) {
            ("allow", false) => format!("whitelist add {name}"),
            ("disallow", false) => format!("whitelist remove {name}"),
            ("allow", true) => format!("allowlist add {}", q(name)),
            ("disallow", true) => format!("allowlist remove {}", q(name)),
            ("op", _) => format!("op {}", q(name)),
            ("deop", _) => format!("deop {}", q(name)),
            ("ban", false) if reason.is_empty() => format!("ban {name}"),
            ("ban", false) => format!("ban {name} {reason}"),
            ("unban", false) => format!("pardon {name}"),
            ("kick", _) if reason.is_empty() => format!("kick {}", q(name)),
            ("kick", _) => format!("kick {} {reason}", q(name)),
            ("ban" | "unban", true) => {
                bail!("Bedrock servers have no ban list; use the allow list instead")
            }
            _ => bail!("unknown action {action}"),
        };
        craft.send(id, &cmd)?;
        return Ok("Sent to the server.".into());
    }

    // Stopped: edit the files.
    let dir = &s.path;
    if action == "kick" {
        bail!("the server isn't running");
    }
    if bedrock {
        match action {
            "allow" | "disallow" => {
                let path = dir.join("allowlist.json");
                let mut list = read_json(&path);
                list.retain(|e| {
                    !e["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                });
                if action == "allow" {
                    list.push(json!({ "ignoresPlayerLimit": false, "name": name }));
                }
                write_json(&path, &list)?;
            }
            "op" | "deop" => {
                let xuid = known_xuids(dir)
                    .into_iter()
                    .find(|(_, n)| n.eq_ignore_ascii_case(name))
                    .map(|(x, _)| x)
                    .ok_or_else(|| {
                        anyhow!("{name} has to join once (or start the server) before they can be made an operator")
                    })?;
                let path = dir.join("permissions.json");
                let mut list = read_json(&path);
                list.retain(|e| e["xuid"] != xuid.as_str());
                if action == "op" {
                    list.push(json!({ "permission": "operator", "xuid": xuid }));
                }
                write_json(&path, &list)?;
            }
            "ban" | "unban" => {
                bail!("Bedrock servers have no ban list; use the allow list instead")
            }
            _ => bail!("unknown action {action}"),
        }
        return Ok("Saved.".into());
    }

    let (file, remove_only) = match action {
        "allow" => ("whitelist.json", false),
        "disallow" => ("whitelist.json", true),
        "op" => ("ops.json", false),
        "deop" => ("ops.json", true),
        "ban" => ("banned-players.json", false),
        "unban" => ("banned-players.json", true),
        _ => bail!("unknown action {action}"),
    };
    let path = dir.join(file);
    let mut list = read_json(&path);
    list.retain(|e| {
        !e["name"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    });
    if !remove_only {
        if s.prop("online-mode").is_some_and(|v| v.trim() == "false") {
            bail!("start the server to change players on an offline-mode server");
        }
        let (uuid, proper) = mojang_uuid(name)?;
        let entry = match action {
            "allow" => json!({ "uuid": uuid, "name": proper }),
            "op" => {
                json!({ "uuid": uuid, "name": proper, "level": 4, "bypassesPlayerLimit": false })
            }
            _ => json!({
                "uuid": uuid, "name": proper,
                "created": time_stamp(), "source": "Tomahawk", "expires": "forever",
                "reason": if reason.is_empty() { "Banned by an operator." } else { reason.as_str() },
            }),
        };
        list.push(entry);
    }
    write_json(&path, &list)?;
    Ok("Saved.".into())
}

fn write_json(path: &Path, list: &[Value]) -> Result<()> {
    std::fs::write(path, serde_json::to_string_pretty(list)?)?;
    Ok(())
}

/// Java player UUID (dashed) and the name as Mojang spells it.
fn mojang_uuid(name: &str) -> Result<(String, String)> {
    let v = net::get_json(&format!(
        "https://api.mojang.com/users/profiles/minecraft/{name}"
    ))
    .map_err(|_| anyhow!("Mojang doesn't know a player called {name}"))?;
    let raw = v["id"]
        .as_str()
        .ok_or_else(|| anyhow!("Mojang doesn't know a player called {name}"))?;
    Ok((
        dashed_uuid(raw).ok_or_else(|| anyhow!("unexpected UUID from Mojang"))?,
        v["name"].as_str().unwrap_or(name).to_string(),
    ))
}

pub fn dashed_uuid(raw: &str) -> Option<String> {
    if raw.len() != 32 || !raw.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!(
        "{}-{}-{}-{}-{}",
        &raw[0..8],
        &raw[8..12],
        &raw[12..16],
        &raw[16..20],
        &raw[20..32]
    ))
}

fn time_stamp() -> String {
    let now = time::OffsetDateTime::now_utc();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} +0000",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_uuids() {
        assert!(valid_name("Steve_01", false));
        assert!(valid_name(".BedrockKid", false));
        assert!(!valid_name("Steve\nop Bad", false));
        assert!(!valid_name("Ste ve", false));
        assert!(valid_name("Cool Kid 42", true));
        assert!(!valid_name("a\"; stop", true));
        assert_eq!(
            dashed_uuid("069a79f444e94726a5befca90e38aaf5").unwrap(),
            "069a79f4-44e9-4726-a5be-fca90e38aaf5"
        );
        assert!(dashed_uuid("nope").is_none());
    }
}
