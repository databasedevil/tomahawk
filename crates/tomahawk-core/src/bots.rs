//! TomaCord: create, import and run Discord bots.
//!
//! Two kinds of bot live side by side:
//! - **TomaCord bots** have a `tomacord.json` describing slash commands and
//!   event functions. Each command or function is either a list of simple
//!   actions (reply, send, DM, roles, react) or a JavaScript file. Tomahawk runs
//!   them with its bundled runtime (`runtime.js`, discord.js 14).
//! - **Project bots** are any existing Node.js bot folder; Tomahawk runs its
//!   start script and passes the token in an environment variable.
//!
//! Tokens are stored in Windows Credential Manager, never in files.

use crate::layout::Layout;
use crate::util::{command, sanitize_site_name};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

pub const RUNTIME_JS: &str = include_str!("../tomacord/runtime.js");
pub const DISCORD_JS_VERSION: &str = "^14.28.1";
const API: &str = "https://discord.com/api/v10";
/// Exit code the runtime uses for problems a restart won't fix (bad token, missing intents).
pub const EXIT_CONFIG_ERROR: i32 = 78;

// ------------------------------------------------------------------ model

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BotKind {
    #[default]
    Tomacord,
    Project,
}

/// Tomahawk's record of a bot (stored in settings).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct BotEntry {
    pub path: PathBuf,
    pub kind: BotKind,
    /// Start with Tomahawk's "Start all".
    pub auto_start: bool,
    /// Project bots: environment variable that receives the token (DISCORD_TOKEN is always set too).
    pub token_env: Option<String>,
    /// Project bots: command to run, e.g. "npm start" (None = detect).
    pub start_command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub format: u32,
    pub name: String,
    pub description: String,
    /// Register commands in this server only (updates instantly while developing).
    pub dev_guild_id: Option<String>,
    pub presence: Presence,
    pub commands: Vec<Command>,
    pub functions: Vec<Function>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            format: 1,
            name: String::new(),
            description: String::new(),
            dev_guild_id: None,
            presence: Presence::default(),
            commands: vec![],
            functions: vec![],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Presence {
    /// online, idle, dnd, invisible
    pub status: String,
    /// Playing, Listening, Watching, Competing, Custom
    pub activity_type: String,
    pub activity_text: String,
}

impl Default for Presence {
    fn default() -> Self {
        Self {
            status: "online".into(),
            activity_type: "Playing".into(),
            activity_text: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Simple,
    Code,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Command {
    pub name: String,
    pub description: String,
    pub options: Vec<CommandOption>,
    pub mode: Mode,
    pub actions: Vec<Action>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CommandOption {
    pub name: String,
    pub description: String,
    /// string, integer, number, boolean, user, role, channel
    pub kind: String,
    pub required: bool,
}

/// One step of a simple command or function. Which fields matter depends on `type`:
/// reply, send, dm (content/embed), add_role/remove_role (role_id, target), react (emoji).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Action {
    #[serde(rename = "type")]
    pub kind: String,
    pub content: String,
    pub embed: Option<Embed>,
    pub ephemeral: bool,
    pub channel_id: String,
    pub role_id: String,
    /// Name of a user option to act on (empty = the person who triggered it).
    pub target: String,
    pub emoji: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Embed {
    pub title: String,
    pub description: String,
    pub color: String,
    pub footer: String,
    pub image_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Function {
    pub name: String,
    /// ready, message, member_join, member_leave, reaction_add, interval
    pub event: String,
    pub mode: Mode,
    pub actions: Vec<Action>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// message: only when the text contains this (case-insensitive; empty = every message).
    pub contains: String,
    /// interval: minutes between runs.
    pub interval_minutes: u32,
    /// interval / member events: channel for `send` actions without their own channel.
    pub channel_id: String,
}

pub const EVENTS: &[&str] = &[
    "ready",
    "message",
    "member_join",
    "member_leave",
    "reaction_add",
    "interval",
];
const OPTION_KINDS: &[&str] = &[
    "string", "integer", "number", "boolean", "user", "role", "channel",
];
const ACTION_KINDS: &[&str] = &["reply", "send", "dm", "add_role", "remove_role", "react"];

fn valid_slash_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 32
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

impl Manifest {
    pub fn starter(name: &str) -> Self {
        Self {
            name: name.to_string(),
            description: "A bot made with TomaCord".into(),
            commands: vec![
                Command {
                    name: "ping".into(),
                    description: "Check that the bot is alive".into(),
                    enabled: true,
                    actions: vec![Action {
                        kind: "reply".into(),
                        content: "Pong! 🏓".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Command {
                    name: "hello".into(),
                    description: "Say hello to someone".into(),
                    enabled: true,
                    options: vec![CommandOption {
                        name: "who".into(),
                        description: "Who to greet".into(),
                        kind: "user".into(),
                        required: false,
                    }],
                    actions: vec![Action {
                        kind: "reply".into(),
                        content: "Hello {option.who}! 👋 (from {user.name})".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            functions: vec![Function {
                name: "welcome".into(),
                event: "member_join".into(),
                enabled: false,
                actions: vec![Action {
                    kind: "send".into(),
                    content: "Welcome to {server}, {user}! 🎉".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// Check what Discord would reject, with messages a person can act on.
    pub fn validate(&mut self) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for c in &mut self.commands {
            c.name = c.name.trim().to_lowercase();
            if !valid_slash_name(&c.name) {
                bail!(
                    "command \"/{}\": names use 1–32 lowercase letters, digits, - or _",
                    c.name
                );
            }
            if !seen.insert(c.name.clone()) {
                bail!("there are two commands named /{}", c.name);
            }
            c.description = c.description.trim().to_string();
            if c.description.is_empty() || c.description.chars().count() > 100 {
                bail!("/{}: the description must be 1–100 characters", c.name);
            }
            let mut names = std::collections::HashSet::new();
            for o in &mut c.options {
                o.name = o.name.trim().to_lowercase();
                if !valid_slash_name(&o.name) || !names.insert(o.name.clone()) {
                    bail!(
                        "/{}: option \"{}\" needs a unique lowercase name",
                        c.name,
                        o.name
                    );
                }
                if !OPTION_KINDS.contains(&o.kind.as_str()) {
                    bail!("/{} {}: unknown option type \"{}\"", c.name, o.name, o.kind);
                }
                if o.description.trim().is_empty() {
                    o.description = o.name.clone();
                }
            }
            // Discord requires required options to come first.
            c.options.sort_by_key(|o| !o.required);
            if c.options.len() > 25 {
                bail!("/{}: Discord allows at most 25 options", c.name);
            }
            check_actions(&c.actions, &format!("/{}", c.name))?;
        }
        if self.commands.len() > 100 {
            bail!("Discord allows at most 100 commands per bot");
        }
        let mut fnames = std::collections::HashSet::new();
        for f in &mut self.functions {
            f.name = sanitize_site_name(&f.name);
            if f.name.is_empty() || !fnames.insert(f.name.clone()) {
                bail!("every function needs a unique name");
            }
            if !EVENTS.contains(&f.event.as_str()) {
                bail!("function {}: unknown event \"{}\"", f.name, f.event);
            }
            if f.event == "interval" && f.interval_minutes == 0 {
                f.interval_minutes = 60;
            }
            check_actions(&f.actions, &f.name)?;
        }
        Ok(())
    }
}

fn check_actions(actions: &[Action], what: &str) -> Result<()> {
    for a in actions {
        if !ACTION_KINDS.contains(&a.kind.as_str()) {
            bail!("{what}: unknown action \"{}\"", a.kind);
        }
        if matches!(a.kind.as_str(), "add_role" | "remove_role") && !is_snowflake(&a.role_id) {
            bail!("{what}: enter the role's ID (right-click the role in Discord → Copy Role ID)");
        }
        if !a.channel_id.is_empty() && !is_snowflake(&a.channel_id) {
            bail!(
                "{what}: channel IDs are long numbers (right-click the channel → Copy Channel ID)"
            );
        }
    }
    Ok(())
}

fn is_snowflake(s: &str) -> bool {
    (15..=21).contains(&s.len()) && s.chars().all(|c| c.is_ascii_digit())
}

// ------------------------------------------------------------------ files

pub fn bots_dir(layout: &Layout) -> PathBuf {
    layout.root.join("bots")
}
pub fn runtime_dir(layout: &Layout) -> PathBuf {
    bots_dir(layout).join("_runtime")
}
pub fn manifest_path(dir: &Path) -> PathBuf {
    dir.join("tomacord.json")
}

pub fn load_manifest(dir: &Path) -> Result<Manifest> {
    let text = std::fs::read_to_string(manifest_path(dir))
        .with_context(|| format!("no tomacord.json in {}", dir.display()))?;
    Ok(serde_json::from_str(&text)?)
}

pub fn save_manifest(dir: &Path, m: &Manifest) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(manifest_path(dir), serde_json::to_string_pretty(m)?)?;
    // Code-mode entries get a starter file the first time.
    for c in m.commands.iter().filter(|c| c.mode == Mode::Code) {
        let p = code_path(dir, "commands", &c.name);
        if !p.exists() {
            std::fs::create_dir_all(p.parent().unwrap())?;
            std::fs::write(&p, command_template(c))?;
        }
    }
    for f in m.functions.iter().filter(|f| f.mode == Mode::Code) {
        let p = code_path(dir, "functions", &f.name);
        if !p.exists() {
            std::fs::create_dir_all(p.parent().unwrap())?;
            std::fs::write(&p, function_template(f))?;
        }
    }
    Ok(())
}

pub fn code_path(dir: &Path, group: &str, name: &str) -> PathBuf {
    dir.join(group).join(format!("{name}.js"))
}

fn command_template(c: &Command) -> String {
    let opts: String = c
        .options
        .iter()
        .map(|o| {
            let getter = match o.kind.as_str() {
                "integer" => "getInteger",
                "number" => "getNumber",
                "boolean" => "getBoolean",
                "user" => "getUser",
                "role" => "getRole",
                "channel" => "getChannel",
                _ => "getString",
            };
            format!(
                "  const {n} = interaction.options.{getter}(\"{n}\");\n",
                n = o.name
            )
        })
        .collect();
    format!(
        "// /{name}: {desc}\n// Runs when someone uses the command. `interaction` is a discord.js ChatInputCommandInteraction.\n// ctx: {{ client, discord, store, render, log }}. store.get/set keep data between restarts.\n\nmodule.exports = async (interaction, ctx) => {{\n{opts}  await interaction.reply(`Hello from /{name}, ${{interaction.user.username}}!`);\n}};\n",
        name = c.name,
        desc = c.description
    )
}

fn function_template(f: &Function) -> String {
    let (args, body) = match f.event.as_str() {
        "message" => ("message, ctx", "  if (message.content.toLowerCase().includes(\"hello\")) {\n    await message.react(\"👋\");\n  }"),
        "member_join" => ("member, ctx", "  ctx.log(`${member.user.username} joined ${member.guild.name}`);"),
        "member_leave" => ("member, ctx", "  ctx.log(`${member.user.username} left ${member.guild.name}`);"),
        "reaction_add" => ("reaction, user, ctx", "  ctx.log(`${user.username} reacted ${reaction.emoji.name}`);"),
        "interval" => ("ctx", "  const runs = (ctx.store.get(\"runs\") || 0) + 1;\n  ctx.store.set(\"runs\", runs);\n  ctx.log(`interval ran ${runs} times`);"),
        _ => ("client, ctx", "  ctx.log(`Logged in as ${client.user.tag}`);"),
    };
    format!(
        "// Function \"{name}\" (event: {ev}).\n// ctx: {{ client, discord, store, render, log }}.\n\nmodule.exports = async ({args}) => {{\n{body}\n}};\n",
        name = f.name,
        ev = f.event
    )
}

/// Pick the command that starts a project bot.
pub fn detect_start(dir: &Path) -> Result<String> {
    let pkg: serde_json::Value = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if pkg.pointer("/scripts/start").is_some() {
        return Ok("npm start".into());
    }
    if let Some(main) = pkg.get("main").and_then(|m| m.as_str()) {
        return Ok(format!("node {main}"));
    }
    for f in ["index.js", "bot.js", "main.js", "src/index.js", "index.mjs"] {
        if dir.join(f).exists() {
            return Ok(format!("node {f}"));
        }
    }
    bail!("couldn't find how to start this bot (no start script, main file or index.js); set a start command")
}

/// Zip a TomaCord bot (manifest + code, no token, no node_modules) into a `.tomacord` file.
pub fn export(dir: &Path, dest: &Path) -> Result<()> {
    load_manifest(dir)?;
    let mut z = zip::ZipWriter::new(File::create(dest)?);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for e in walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some("node_modules" | ".git" | "data.json")
            )
        })
        .filter_map(Result::ok)
    {
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(dir)?
            .to_string_lossy()
            .replace('\\', "/");
        let top = rel.split('/').next().unwrap_or("");
        if rel == "tomacord.json" || matches!(top, "commands" | "functions" | "lib" | "assets") {
            z.start_file(rel, opts)?;
            z.write_all(&std::fs::read(e.path())?)?;
        }
    }
    z.finish()?;
    Ok(())
}

/// Unpack a `.tomacord` file into `dest` (must not exist yet).
pub fn import_file(file: &Path, dest: &Path) -> Result<Manifest> {
    if dest.exists() {
        bail!("{} already exists", dest.display());
    }
    std::fs::create_dir_all(dest)?;
    let r = (|| {
        crate::install::extract_zip(file, dest)?;
        load_manifest(dest)
    })();
    if r.is_err() {
        let _ = std::fs::remove_dir_all(dest);
    }
    r.context("not a valid TomaCord export")
}

pub fn unique_id(layout: &Layout, wanted: &str, taken: &dyn Fn(&str) -> bool) -> Result<String> {
    let base = sanitize_site_name(wanted);
    if base.is_empty() {
        bail!("enter a bot name using letters or digits");
    }
    let mut id = base.clone();
    let mut n = 2;
    while taken(&id) || bots_dir(layout).join(&id).exists() || id == "_runtime" {
        id = format!("{base}-{n}");
        n += 1;
    }
    Ok(id)
}

// ------------------------------------------------------------------ tokens

#[cfg_attr(not(windows), allow(dead_code))]
const KEYRING_SERVICE: &str = "Tomahawk TomaCord";

pub fn set_token(layout: &Layout, id: &str, token: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let _ = layout;
        keyring::Entry::new(KEYRING_SERVICE, id)?
            .set_password(token)
            .context("saving to Windows Credential Manager")?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        // Development fallback off Windows: a private file.
        let mut all = file_tokens(layout);
        all.insert(id.to_string(), token.to_string());
        write_file_tokens(layout, &all)
    }
}

pub fn get_token(layout: &Layout, id: &str) -> Option<String> {
    #[cfg(windows)]
    {
        let _ = layout;
        keyring::Entry::new(KEYRING_SERVICE, id)
            .ok()?
            .get_password()
            .ok()
    }
    #[cfg(not(windows))]
    {
        file_tokens(layout).get(id).cloned()
    }
}

pub fn delete_token(layout: &Layout, id: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let _ = layout;
        match keyring::Entry::new(KEYRING_SERVICE, id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    #[cfg(not(windows))]
    {
        let mut all = file_tokens(layout);
        all.remove(id);
        write_file_tokens(layout, &all)
    }
}

#[cfg(not(windows))]
fn file_tokens(layout: &Layout) -> std::collections::BTreeMap<String, String> {
    std::fs::read_to_string(layout.etc().join("bot-tokens.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn write_file_tokens(
    layout: &Layout,
    all: &std::collections::BTreeMap<String, String>,
) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(layout.etc())?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(layout.etc().join("bot-tokens.json"))?;
    f.write_all(serde_json::to_string(all)?.as_bytes())?;
    Ok(())
}

// ------------------------------------------------------------------ Discord API

#[derive(Debug, Clone, Serialize, Default)]
pub struct Identity {
    pub user_id: String,
    pub username: String,
    pub avatar_url: Option<String>,
    pub application_id: String,
    pub invite_url: String,
    pub developer_portal_url: String,
    /// Privileged intents switched on in the Developer Portal.
    pub intent_message_content: bool,
    pub intent_members: bool,
    pub intent_presence: bool,
}

fn discord(method: reqwest::Method, path: &str, token: &str) -> reqwest::blocking::RequestBuilder {
    crate::catalog::http()
        .request(method, format!("{API}{path}"))
        .header("Authorization", format!("Bot {}", token.trim()))
        .timeout(Duration::from_secs(20))
}

fn discord_error(resp: reqwest::blocking::Response) -> anyhow::Error {
    let status = resp.status();
    let body: serde_json::Value = resp.json().unwrap_or_default();
    let detail = body
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let errors = body
        .get("errors")
        .map(|e| e.to_string())
        .unwrap_or_default();
    match status.as_u16() {
        401 => anyhow!("Discord rejected the token. Copy a fresh one from the Developer Portal → Bot → Reset Token."),
        429 => anyhow!("Discord is rate-limiting this change (bot names can change about twice an hour). Try again later."),
        _ if errors.contains("USERNAME_RATE_LIMIT") => anyhow!("Discord allows only a couple of name changes per hour. Try again later."),
        _ => anyhow!("Discord said {status}: {detail} {errors}"),
    }
}

pub fn identity(token: &str) -> Result<Identity> {
    let me = discord(reqwest::Method::GET, "/users/@me", token).send()?;
    if !me.status().is_success() {
        return Err(discord_error(me));
    }
    let me: serde_json::Value = me.json()?;
    let app = discord(reqwest::Method::GET, "/applications/@me", token).send()?;
    let app: serde_json::Value = if app.status().is_success() {
        app.json()?
    } else {
        serde_json::Value::Null
    };
    Ok(identity_from(&me, &app))
}

fn identity_from(me: &serde_json::Value, app: &serde_json::Value) -> Identity {
    let s = |v: &serde_json::Value, k: &str| {
        v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
    };
    let user_id = s(me, "id");
    let avatar = me
        .get("avatar")
        .and_then(|x| x.as_str())
        .map(|h| format!("https://cdn.discordapp.com/avatars/{user_id}/{h}.png?size=256"));
    let application_id = Some(s(app, "id"))
        .filter(|x| !x.is_empty())
        .unwrap_or_else(|| user_id.clone());
    let flags = app.get("flags").and_then(|f| f.as_u64()).unwrap_or(0);
    let has = |full: u32, limited: u32| flags & ((1 << full) | (1 << limited)) != 0;
    Identity {
        username: s(me, "username"),
        avatar_url: avatar,
        // Send Messages, Embed Links, Add Reactions, Read History, View Channels, Manage Roles.
        invite_url: format!(
            "https://discord.com/oauth2/authorize?client_id={application_id}&scope=bot+applications.commands&permissions=268520512"
        ),
        developer_portal_url: format!("https://discord.com/developers/applications/{application_id}/bot"),
        application_id,
        user_id,
        intent_presence: has(12, 13),
        intent_members: has(14, 15),
        intent_message_content: has(18, 19),
    }
}

/// Change the bot's username and/or avatar (PNG, JPEG, GIF or WebP file).
pub fn set_identity(
    token: &str,
    username: Option<&str>,
    avatar_file: Option<&Path>,
) -> Result<Identity> {
    use base64::Engine as _;
    let mut body = serde_json::Map::new();
    if let Some(name) = username.map(str::trim).filter(|n| !n.is_empty()) {
        if !(2..=32).contains(&name.chars().count()) {
            bail!("bot names must be 2–32 characters");
        }
        body.insert("username".into(), name.into());
    }
    if let Some(file) = avatar_file {
        let bytes = std::fs::read(file)?;
        if bytes.len() > 8 * 1024 * 1024 {
            bail!("avatar images must be under 8 MB");
        }
        let mime = match file
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("gif") => "image/gif",
            Some("webp") => "image/webp",
            _ => bail!("use a PNG, JPEG, GIF or WebP image"),
        };
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        body.insert("avatar".into(), format!("data:{mime};base64,{data}").into());
    }
    if !body.is_empty() {
        let resp = discord(reqwest::Method::PATCH, "/users/@me", token)
            .json(&body)
            .send()?;
        if !resp.status().is_success() {
            return Err(discord_error(resp));
        }
    }
    identity(token)
}

// ------------------------------------------------------------------ processes

pub struct BotProc {
    pub child: Child,
    pub started: Instant,
    pub crashes: Vec<Instant>,
}

/// Last status line the runtime printed ("TOMACORD_STATUS <state> <detail>").
pub fn last_status(layout: &Layout, id: &str) -> Option<(String, String)> {
    let text = std::fs::read(layout.logs().join(log_name(id))).ok()?;
    let tail = &text[text.len().saturating_sub(64 * 1024)..];
    String::from_utf8_lossy(tail).lines().rev().find_map(|l| {
        let rest = l.split_once("TOMACORD_STATUS ")?.1;
        let (state, detail) = rest.split_once(' ').unwrap_or((rest, ""));
        Some((state.to_string(), detail.trim().to_string()))
    })
}

pub fn log_name(id: &str) -> String {
    format!("bot-{id}.log")
}

pub fn log_line(layout: &Layout, id: &str, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(layout.logs().join(log_name(id)))
    {
        let _ = writeln!(f, "[tomahawk] {line}");
    }
}

/// Make sure the shared runtime (runtime.js + discord.js) is ready, installing discord.js with npm if needed.
pub fn ensure_runtime(layout: &Layout, node_dir: &Path, log_id: &str) -> Result<PathBuf> {
    let dir = runtime_dir(layout);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("runtime.js"), RUNTIME_JS)?;
    let pkg = serde_json::json!({
        "name": "tomacord-runtime", "private": true,
        "dependencies": { "discord.js": DISCORD_JS_VERSION }
    });
    std::fs::write(
        dir.join("package.json"),
        serde_json::to_string_pretty(&pkg)?,
    )?;
    if !dir
        .join("node_modules")
        .join("discord.js")
        .join("package.json")
        .exists()
    {
        log_line(
            layout,
            log_id,
            "Installing discord.js for TomaCord (first run only)…",
        );
        npm(
            layout,
            node_dir,
            &dir,
            &["install", "--no-audit", "--no-fund", "--omit=dev"],
            log_id,
        )
        .context("installing discord.js failed; see the bot's log")?;
    }
    Ok(dir)
}

fn npm_exe(node_dir: &Path) -> PathBuf {
    if cfg!(windows) {
        node_dir.join("npm.cmd")
    } else {
        node_dir.join("bin").join("npm")
    }
}

pub fn node_exe(node_dir: &Path) -> PathBuf {
    if cfg!(windows) {
        node_dir.join("node.exe")
    } else {
        node_dir.join("bin").join("node")
    }
}

fn path_with(node_dir: &Path) -> Result<std::ffi::OsString> {
    let mut paths = vec![node_dir.to_path_buf(), node_dir.join("bin")];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    Ok(std::env::join_paths(paths)?)
}

fn log_stdio(layout: &Layout, id: &str) -> Result<(Stdio, Stdio)> {
    std::fs::create_dir_all(layout.logs())?;
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(layout.logs().join(log_name(id)))?;
    Ok((Stdio::from(f.try_clone()?), Stdio::from(f)))
}

pub fn npm(
    layout: &Layout,
    node_dir: &Path,
    cwd: &Path,
    args: &[&str],
    log_id: &str,
) -> Result<()> {
    let (o, e) = log_stdio(layout, log_id)?;
    let status = command(npm_exe(node_dir))
        .args(args)
        .current_dir(cwd)
        .env("PATH", path_with(node_dir)?)
        .stdin(Stdio::null())
        .stdout(o)
        .stderr(e)
        .status()
        .context("running npm")?;
    if !status.success() {
        bail!("npm {} failed", args.join(" "));
    }
    Ok(())
}

/// Start a bot process. Output goes to `logs\bot-<id>.log`.
pub fn spawn(
    layout: &Layout,
    id: &str,
    entry: &BotEntry,
    node_dir: &Path,
    token: &str,
) -> Result<Child> {
    let (o, e) = log_stdio(layout, id)?;
    log_line(layout, id, &format!("Starting {id}"));
    let mut cmd = match entry.kind {
        BotKind::Tomacord => {
            let rt = ensure_runtime(layout, node_dir, id)?;
            let mut c = command(node_exe(node_dir));
            c.arg(rt.join("runtime.js"))
                .arg(&entry.path)
                .env("NODE_PATH", rt.join("node_modules"))
                .env("TOMACORD_TOKEN", token);
            c
        }
        BotKind::Project => {
            if entry.path.join("package.json").exists() && !entry.path.join("node_modules").exists()
            {
                log_line(layout, id, "Running npm install (first run only)…");
                npm(
                    layout,
                    node_dir,
                    &entry.path,
                    &["install", "--no-audit", "--no-fund"],
                    id,
                )?;
            }
            let start = match entry
                .start_command
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(s) => s.to_string(),
                None => detect_start(&entry.path)?,
            };
            let mut c = if cfg!(windows) {
                let mut c = command("cmd.exe");
                c.args(["/D", "/S", "/C", &start]);
                c
            } else {
                let mut c = command("sh");
                c.args(["-c", &start]);
                c
            };
            if let Some(var) = entry
                .token_env
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                c.env(var, token);
            }
            c
        }
    };
    cmd.current_dir(&entry.path)
        .env("PATH", path_with(node_dir)?)
        .env("DISCORD_TOKEN", token)
        .env("FORCE_COLOR", "0")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(o)
        .stderr(e);
    cmd.spawn().with_context(|| format!("starting bot {id}"))
}

/// Stop a bot and anything it started (npm start runs node as a child).
pub fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = command("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_validates_and_roundtrips() {
        let mut m = Manifest::starter("Test Bot");
        m.validate().unwrap();
        let t = tempfile::tempdir().unwrap();
        save_manifest(t.path(), &m).unwrap();
        assert_eq!(load_manifest(t.path()).unwrap(), m);
    }

    #[test]
    fn validation_catches_discord_rules() {
        let mut m = Manifest::starter("x");
        m.commands[0].name = "Bad Name".into();
        assert!(m.validate().is_err());

        let mut m = Manifest::starter("x");
        m.commands[1].options.push(CommandOption {
            name: "reason".into(),
            kind: "string".into(),
            required: true,
            ..Default::default()
        });
        m.validate().unwrap();
        assert_eq!(
            m.commands[1].options[0].name, "reason",
            "required options are moved first"
        );

        let mut m = Manifest::starter("x");
        m.commands[0].actions.push(Action {
            kind: "add_role".into(),
            role_id: "abc".into(),
            ..Default::default()
        });
        assert!(m.validate().unwrap_err().to_string().contains("role's ID"));
    }

    #[test]
    fn code_mode_creates_template_once() {
        let t = tempfile::tempdir().unwrap();
        let mut m = Manifest::starter("x");
        m.commands[1].mode = Mode::Code;
        save_manifest(t.path(), &m).unwrap();
        let p = code_path(t.path(), "commands", "hello");
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("interaction.options.getUser(\"who\")"));
        std::fs::write(&p, "// mine").unwrap();
        save_manifest(t.path(), &m).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "// mine");
    }

    #[test]
    fn export_import_roundtrip_without_secrets() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        let mut m = Manifest::starter("x");
        m.functions[0].mode = Mode::Code;
        save_manifest(&src, &m).unwrap();
        std::fs::write(src.join("data.json"), "{}").unwrap();
        std::fs::create_dir_all(src.join("node_modules/x")).unwrap();
        std::fs::write(src.join(".env"), "DISCORD_TOKEN=secret").unwrap();
        let file = t.path().join("x.tomacord");
        export(&src, &file).unwrap();
        let dest = t.path().join("dest");
        assert_eq!(import_file(&file, &dest).unwrap(), m);
        assert!(dest.join("functions/welcome.js").exists());
        assert!(
            !dest.join("data.json").exists()
                && !dest.join(".env").exists()
                && !dest.join("node_modules").exists()
        );
    }

    #[test]
    fn project_start_detection() {
        let t = tempfile::tempdir().unwrap();
        assert!(detect_start(t.path()).is_err());
        std::fs::write(t.path().join("index.js"), "").unwrap();
        assert_eq!(detect_start(t.path()).unwrap(), "node index.js");
        std::fs::write(t.path().join("package.json"), r#"{"main":"src/bot.js"}"#).unwrap();
        assert_eq!(detect_start(t.path()).unwrap(), "node src/bot.js");
        std::fs::write(
            t.path().join("package.json"),
            r#"{"scripts":{"start":"node ."}}"#,
        )
        .unwrap();
        assert_eq!(detect_start(t.path()).unwrap(), "npm start");
    }

    #[test]
    fn identity_reads_intent_flags() {
        let me = serde_json::json!({"id":"123456789012345678","username":"Toma","avatar":"abc"});
        let app = serde_json::json!({"id":"999999999999999999","flags": (1u64<<19) | (1u64<<15)});
        let i = identity_from(&me, &app);
        assert!(i.intent_message_content && i.intent_members && !i.intent_presence);
        assert!(i.invite_url.contains("client_id=999999999999999999"));
        assert_eq!(
            i.avatar_url.as_deref(),
            Some("https://cdn.discordapp.com/avatars/123456789012345678/abc.png?size=256")
        );
    }

    #[test]
    fn status_line_is_read_from_log() {
        let t = tempfile::tempdir().unwrap();
        let layout = Layout::new(t.path());
        std::fs::create_dir_all(layout.logs()).unwrap();
        std::fs::write(
            layout.logs().join(log_name("b")),
            "x\nTOMACORD_STATUS starting\n2026 TOMACORD_STATUS connected Toma#0001\nother\n",
        )
        .unwrap();
        assert_eq!(
            last_status(&layout, "b"),
            Some(("connected".into(), "Toma#0001".into()))
        );
    }
}
