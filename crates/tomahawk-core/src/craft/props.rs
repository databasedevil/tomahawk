//! `server.properties`: read every setting and change some, keeping comments and order.
//! Java servers use Java's properties escaping (`\:`, `\uXXXX`); Bedrock's file is plain text.

use anyhow::{bail, Result};
use std::path::Path;

pub fn read(path: &Path, java: bool) -> Vec<(String, String)> {
    let Ok(bytes) = std::fs::read(path) else {
        return vec![];
    };
    let text = String::from_utf8_lossy(&bytes);
    text.lines()
        .filter_map(|line| parse_line(line, java))
        .collect()
}

pub fn get(path: &Path, java: bool, key: &str) -> Option<String> {
    read(path, java)
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

fn parse_line(line: &str, java: bool) -> Option<(String, String)> {
    let t = line.trim_start();
    if t.is_empty() || t.starts_with('#') || t.starts_with('!') {
        return None;
    }
    // The first unescaped '=' or ':' separates key and value.
    let mut esc = false;
    let mut split = None;
    for (i, c) in t.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        if c == '\\' && java {
            esc = true;
            continue;
        }
        if c == '=' || (java && c == ':') {
            split = Some(i);
            break;
        }
    }
    let (k, v) = match split {
        Some(i) => (&t[..i], &t[i + 1..]),
        None => (t, ""),
    };
    let k = k.trim();
    let v = v.trim_start();
    if java {
        Some((unescape(k), unescape(v)))
    } else {
        Some((k.to_string(), v.trim_end().to_string()))
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\x0c'),
            Some('u') => {
                let hex: String = it.by_ref().take(4).collect();
                if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn escape(s: &str, key: bool) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ':' | '=' | '#' | '!' => {
                out.push('\\');
                out.push(c);
            }
            ' ' if key || i == 0 => out.push_str("\\ "),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04X}", u));
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Set keys (adding any that are missing at the end). Values must be one line.
pub fn set_many(path: &Path, java: bool, changes: &[(String, String)]) -> Result<()> {
    for (k, v) in changes {
        if k.trim().is_empty() || k.contains(['\n', '\r', '=']) || v.contains(['\n', '\r']) {
            bail!("settings must be single lines without '=' in the name");
        }
    }
    let text = std::fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mut remaining: Vec<&(String, String)> = changes.iter().collect();
    let line = |k: &str, v: &str| {
        if java {
            format!("{}={}", escape(k, true), escape(v, false))
        } else {
            format!("{k}={v}")
        }
    };
    let mut out: Vec<String> = text
        .lines()
        .map(|l| match parse_line(l, java) {
            Some((k, _)) => match remaining.iter().position(|(ck, _)| *ck == k) {
                Some(i) => {
                    let (ck, cv) = remaining.remove(i);
                    line(ck, cv)
                }
                None => l.to_string(),
            },
            None => l.to_string(),
        })
        .collect();
    for (k, v) in remaining {
        out.push(line(k, v));
    }
    let mut body = out.join(if cfg!(windows) { "\r\n" } else { "\n" });
    body.push_str(if cfg!(windows) { "\r\n" } else { "\n" });
    std::fs::write(path, body)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_properties_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("server.properties");
        std::fs::write(
            &p,
            "#Minecraft server properties\n#Sat Dec 13\nmotd=A Minecraft Server\nserver-port=25565\nlevel-seed=\nresource-pack=https\\://example.com/p.zip\n",
        )
        .unwrap();
        let all = read(&p, true);
        assert_eq!(all[0], ("motd".into(), "A Minecraft Server".into()));
        assert_eq!(
            get(&p, true, "resource-pack").unwrap(),
            "https://example.com/p.zip"
        );
        set_many(
            &p,
            true,
            &[
                ("server-port".into(), "25570".into()),
                ("motd".into(), "Tomahawk § ünï: cool=yes".into()),
                ("white-list".into(), "true".into()),
            ],
        )
        .unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.starts_with("#Minecraft server properties"));
        assert!(text.contains("server-port=25570"));
        assert!(text.contains("white-list=true"));
        assert!(text.contains("resource-pack=https\\://example.com/p.zip"));
        assert_eq!(get(&p, true, "motd").unwrap(), "Tomahawk § ünï: cool=yes");
        assert!(set_many(&p, true, &[("motd".into(), "two\nlines".into())]).is_err());
    }

    #[test]
    fn bedrock_properties_are_plain() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("server.properties");
        std::fs::write(&p, "server-name=Dedicated Server\n# Used as the server name\n# Allowed values: Any string\n\ngamemode=survival\n").unwrap();
        set_many(&p, false, &[("server-name".into(), "Den: Bedrock".into())]).unwrap();
        assert_eq!(get(&p, false, "server-name").unwrap(), "Den: Bedrock");
        assert!(std::fs::read_to_string(&p)
            .unwrap()
            .contains("# Allowed values"));
    }
}
