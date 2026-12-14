//! TomaCraft: Minecraft servers run by Tomahawk.
//!
//! Java servers (Vanilla, Paper, Purpur, Fabric, Forge, NeoForge, or any jar) and Bedrock
//! Dedicated Servers. Each server is a folder (by default `<root>\minecraft\<id>`) plus an
//! entry in `etc\tomacraft.json`. Servers are child processes of the app, like TomaCord bots:
//! Tomahawk owns their console (stdin/stdout), so it can show it, send commands, follow who
//! is online, take safe backups and relay chat to Discord.

pub mod backup;
pub mod bridge;
pub mod console;
pub mod import;
pub mod java;
pub mod modrinth;
pub mod net;
pub mod players;
pub mod props;
pub mod setup;
pub mod sources;

use crate::engine::EventSink;
use crate::layout::Layout;
use crate::util;
use anyhow::{anyhow, bail, Context, Result};
use console::Event;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant, SystemTime};

// ------------------------------------------------------------------ model

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum Loader {
    #[default]
    Vanilla,
    Paper,
    Purpur,
    Fabric,
    Forge,
    Neoforge,
    Bedrock,
    /// Any other Java server jar (Spigot, Mohist, a modpack's own start jar…).
    Custom,
}

impl Loader {
    pub const ALL: [Loader; 8] = [
        Self::Vanilla,
        Self::Paper,
        Self::Purpur,
        Self::Fabric,
        Self::Forge,
        Self::Neoforge,
        Self::Bedrock,
        Self::Custom,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|l| l.id() == s.trim().to_ascii_lowercase())
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Vanilla => "vanilla",
            Self::Paper => "paper",
            Self::Purpur => "purpur",
            Self::Fabric => "fabric",
            Self::Forge => "forge",
            Self::Neoforge => "neoforge",
            Self::Bedrock => "bedrock",
            Self::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Vanilla => "Vanilla",
            Self::Paper => "Paper",
            Self::Purpur => "Purpur",
            Self::Fabric => "Fabric",
            Self::Forge => "Forge",
            Self::Neoforge => "NeoForge",
            Self::Bedrock => "Bedrock",
            Self::Custom => "Custom",
        }
    }

    pub fn is_bedrock(self) -> bool {
        self == Self::Bedrock
    }

    /// What can be added to this server from Modrinth.
    pub fn addons(self) -> Option<Addons> {
        match self {
            Self::Paper | Self::Purpur => Some(Addons::Plugins),
            Self::Fabric | Self::Forge | Self::Neoforge => Some(Addons::Mods),
            _ => None,
        }
    }

    /// Modrinth loader names whose plugins/mods run here.
    pub fn modrinth_loaders(self) -> &'static [&'static str] {
        match self {
            Self::Paper => &["paper", "spigot", "bukkit"],
            Self::Purpur => &["purpur", "paper", "spigot", "bukkit"],
            Self::Fabric => &["fabric"],
            Self::Forge => &["forge"],
            Self::Neoforge => &["neoforge"],
            _ => &[],
        }
    }

    pub fn default_memory(self) -> u32 {
        match self {
            Self::Forge | Self::Neoforge => 4096,
            Self::Bedrock => 0,
            _ => 2048,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Addons {
    Plugins,
    Mods,
}

impl Addons {
    pub fn folder(self) -> &'static str {
        match self {
            Self::Plugins => "plugins",
            Self::Mods => "mods",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupPolicy {
    pub enabled: bool,
    pub every_hours: u32,
    /// Automatic backups to keep (manual ones are never deleted automatically).
    pub keep: u32,
    /// Skip a scheduled backup when nobody has joined since the last one.
    pub only_if_played: bool,
}

impl Default for BackupPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            every_hours: 6,
            keep: 10,
            only_if_played: true,
        }
    }
}

/// Relay between this server and a Discord channel, through a TomaCord bot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Bridge {
    pub bot: String,
    pub channel_id: String,
    /// Chat both ways (Discord → Minecraft for every server; Minecraft → Discord on Java).
    pub chat: bool,
    /// Joins, leaves, deaths, advancements, start/stop.
    pub events: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub name: String,
    pub path: PathBuf,
    pub loader: Loader,
    pub mc_version: String,
    pub loader_version: Option<String>,
    /// Java heap in MB (Java servers).
    pub memory_mb: u32,
    /// Java major version to use (None = what this Minecraft version needs).
    pub java: Option<u32>,
    /// Extra JVM arguments.
    pub jvm_args: String,
    /// Jar to run, relative to the folder (Custom servers, or to override detection).
    pub jar: Option<String>,
    /// Start with Tomahawk's "Start all".
    pub auto_start: bool,
    pub restart_on_crash: bool,
    /// An existing folder registered in place: removing the server leaves its files alone.
    pub adopted: bool,
    pub backups: BackupPolicy,
    pub bridge: Option<Bridge>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: PathBuf::new(),
            loader: Loader::Vanilla,
            mc_version: String::new(),
            loader_version: None,
            memory_mb: 2048,
            java: None,
            jvm_args: String::new(),
            jar: None,
            auto_start: false,
            restart_on_crash: true,
            adopted: false,
            backups: BackupPolicy::default(),
            bridge: None,
        }
    }
}

impl Server {
    pub fn properties_path(&self) -> PathBuf {
        self.path.join("server.properties")
    }
    pub fn prop(&self, key: &str) -> Option<String> {
        props::get(&self.properties_path(), !self.loader.is_bedrock(), key)
    }
    pub fn port(&self) -> u16 {
        self.prop("server-port")
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or(if self.loader.is_bedrock() {
                19132
            } else {
                25565
            })
    }
    pub fn level_name(&self) -> String {
        self.prop("level-name")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if self.loader.is_bedrock() {
                    "Bedrock level".into()
                } else {
                    "world".into()
                }
            })
    }
    pub fn eula_accepted(&self) -> bool {
        if self.loader.is_bedrock() {
            return true;
        }
        std::fs::read_to_string(self.path.join("eula.txt"))
            .map(|t| {
                t.lines()
                    .any(|l| l.trim().replace(' ', "").eq_ignore_ascii_case("eula=true"))
            })
            .unwrap_or(false)
    }
    /// Java this server runs on: its own choice, else what its Minecraft version needs.
    pub fn java_major_offline(&self) -> u32 {
        self.java.unwrap_or_else(|| {
            if self.mc_version.is_empty() {
                21
            } else {
                sources::java_major_offline(&self.mc_version)
            }
        })
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    servers: BTreeMap<String, Server>,
}

// ------------------------------------------------------------------ live state

const CONSOLE_LINES: usize = 2000;
const CONSOLE_LOG_MAX: u64 = 10 * 1024 * 1024;

pub struct Live {
    console: Mutex<ConsoleBuf>,
    state: Mutex<LiveState>,
}

struct ConsoleBuf {
    lines: VecDeque<(u64, String)>,
    next: u64,
    file: Option<File>,
}

#[derive(Default)]
struct LiveState {
    ready: bool,
    players: BTreeSet<String>,
    played_since_backup: bool,
    crashes: Vec<Instant>,
    last_error: Option<String>,
    /// "Saved the game" replies seen (backups wait for the count to go up).
    saves: u64,
    bedrock_expect_files: bool,
    bedrock_files: Option<Vec<(String, u64)>>,
    /// What a background job is doing right now ("Downloading Paper… 40%").
    job: Option<String>,
}

impl Live {
    fn new(log: &Path) -> Self {
        let mut lines = VecDeque::new();
        let mut next = 1;
        // Show the end of the previous session's console.
        if let Ok(mut f) = File::open(log) {
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            let start = len.saturating_sub(256 * 1024);
            let _ = f.seek(SeekFrom::Start(start));
            let mut buf = Vec::new();
            let _ = f.read_to_end(&mut buf);
            let text = String::from_utf8_lossy(&buf);
            let all: Vec<&str> = text.lines().collect();
            let skip = usize::from(start > 0);
            for l in all.iter().skip(skip).rev().take(500).rev() {
                lines.push_back((next, l.to_string()));
                next += 1;
            }
        }
        if let Some(parent) = log.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::metadata(log).map(|m| m.len()).unwrap_or(0) > CONSOLE_LOG_MAX {
            let _ = std::fs::rename(log, log.with_extension("log.1"));
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .ok();
        Self {
            console: Mutex::new(ConsoleBuf { lines, next, file }),
            state: Mutex::new(LiveState::default()),
        }
    }

    fn push(&self, line: &str) -> u64 {
        let mut c = self.console.lock().unwrap();
        let seq = c.next;
        c.next += 1;
        c.lines.push_back((seq, line.to_string()));
        while c.lines.len() > CONSOLE_LINES {
            c.lines.pop_front();
        }
        if let Some(f) = c.file.as_mut() {
            let _ = writeln!(f, "{line}");
        }
        seq
    }

    fn note(&self, msg: &str) {
        self.push(&format!("[Tomahawk] {msg}"));
    }
}

struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
    started: Instant,
    stopping: Option<Instant>,
    /// Start again once it has stopped (Restart button).
    restart_after: bool,
}

// ------------------------------------------------------------------ API types

/// A server as the TomaCraft screen shows it.
#[derive(Debug, Clone, Serialize)]
pub struct ServerInfo {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub loader: Loader,
    pub loader_label: &'static str,
    pub mc_version: String,
    pub loader_version: Option<String>,
    /// stopped | starting | running | stopping | busy
    pub state: &'static str,
    /// What a background job is doing (installing, backing up…).
    pub job: Option<String>,
    pub last_error: Option<String>,
    pub eula_needed: bool,
    pub players: Vec<String>,
    pub max_players: Option<u32>,
    pub port: u16,
    pub lan_address: Option<String>,
    pub motd: Option<String>,
    pub pid: Option<u32>,
    pub uptime_secs: u64,
    pub memory_mb: u32,
    pub java: Option<u32>,
    pub java_auto: u32,
    pub jvm_args: String,
    pub jar: Option<String>,
    pub auto_start: bool,
    pub restart_on_crash: bool,
    pub adopted: bool,
    pub addons: Option<Addons>,
    pub backups: BackupPolicy,
    pub bridge: Option<Bridge>,
    pub backups_path: PathBuf,
    /// Filled in by the engine from its resource monitor.
    pub cpu: Option<f32>,
    pub memory_used: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConsoleChunk {
    pub lines: Vec<(u64, String)>,
    pub next: u64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct CreateRequest {
    pub name: String,
    pub loader: Loader,
    pub mc_version: String,
    pub memory_mb: Option<u32>,
    pub port: Option<u16>,
    /// The person accepted the Minecraft EULA (and, for Bedrock, the privacy policy).
    pub eula: bool,
    /// A world to start from: a folder or a .zip.
    pub world: Option<PathBuf>,
    pub seed: Option<String>,
    pub gamemode: Option<String>,
    pub difficulty: Option<String>,
    pub motd: Option<String>,
}

/// Settings the TomaCraft screen can change.
#[derive(Debug, Clone, Deserialize)]
pub struct ServerUpdate {
    pub name: String,
    pub memory_mb: u32,
    pub java: Option<u32>,
    pub jvm_args: String,
    pub jar: Option<String>,
    pub auto_start: bool,
    pub restart_on_crash: bool,
    pub port: u16,
    pub backups: BackupPolicy,
}

/// Handle for a background job (install, import, backup…).
pub struct JobCtx {
    craft: Arc<Craft>,
    pub id: String,
}

impl JobCtx {
    pub fn status(&self, s: impl Into<String>) {
        self.craft.live(&self.id).state.lock().unwrap().job = Some(s.into());
    }
    pub fn log(&self, msg: impl AsRef<str>) {
        self.craft.live(&self.id).note(msg.as_ref());
    }
    /// A line from a tool (installer) as-is.
    pub fn raw(&self, line: &str) {
        self.craft.live(&self.id).push(line);
    }
    pub fn craft(&self) -> &Arc<Craft> {
        &self.craft
    }
    pub fn layout(&self) -> &Layout {
        &self.craft.layout
    }
    /// Show download progress as the job's status.
    pub fn progress<'a>(&'a self, what: &'a str) -> impl Fn(u64, Option<u64>) + 'a {
        move |done, total| {
            self.status(match total {
                Some(t) if t > 0 => format!("{what}… {}%", done * 100 / t),
                _ => format!("{what}… {:.1} MB", done as f64 / 1_048_576.0),
            })
        }
    }
}

// ------------------------------------------------------------------ manager

pub struct Craft {
    layout: Layout,
    store: RwLock<Store>,
    procs: Mutex<BTreeMap<String, Proc>>,
    live: Mutex<BTreeMap<String, Arc<Live>>>,
    sink: Arc<dyn EventSink>,
    stopping_all: AtomicBool,
}

impl Craft {
    pub fn open(layout: Layout, sink: Arc<dyn EventSink>) -> Arc<Self> {
        let store: Store = std::fs::read_to_string(layout.etc().join("tomacraft.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let craft = Arc::new(Self {
            layout,
            store: RwLock::new(store),
            procs: Mutex::new(BTreeMap::new()),
            live: Mutex::new(BTreeMap::new()),
            sink,
            stopping_all: AtomicBool::new(false),
        });
        let weak: Weak<Craft> = Arc::downgrade(&craft);
        std::thread::spawn(move || {
            let mut n: u64 = 0;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some(c) = weak.upgrade() else { break };
                n += 1;
                c.tick(n);
            }
        });
        craft
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    fn save(&self) -> Result<()> {
        std::fs::create_dir_all(self.layout.etc())?;
        let text = serde_json::to_string_pretty(&*self.store.read().unwrap())?;
        let path = self.layout.etc().join("tomacraft.json");
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    /// Where new servers go.
    pub fn servers_dir(&self) -> PathBuf {
        self.layout.root.join("minecraft")
    }

    pub fn backups_dir(&self, id: &str) -> PathBuf {
        self.layout.root.join("minecraft-backups").join(id)
    }

    pub fn bridge_dir(&self) -> PathBuf {
        self.layout.data().join("tomacraft").join("bridge")
    }

    fn console_log(&self, id: &str) -> PathBuf {
        self.layout
            .logs()
            .join("tomacraft")
            .join(format!("{id}.log"))
    }

    pub fn server(&self, id: &str) -> Result<Server> {
        self.store
            .read()
            .unwrap()
            .servers
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("server \"{id}\" not found"))
    }

    pub fn servers(&self) -> BTreeMap<String, Server> {
        self.store.read().unwrap().servers.clone()
    }

    pub(crate) fn edit(&self, id: &str, f: impl FnOnce(&mut Server)) -> Result<()> {
        {
            let mut st = self.store.write().unwrap();
            let s = st
                .servers
                .get_mut(id)
                .ok_or_else(|| anyhow!("server \"{id}\" not found"))?;
            f(s);
        }
        self.save()
    }

    fn live(&self, id: &str) -> Arc<Live> {
        let mut map = self.live.lock().unwrap();
        map.entry(id.to_string())
            .or_insert_with(|| Arc::new(Live::new(&self.console_log(id))))
            .clone()
    }

    pub(crate) fn changed(&self) {
        self.sink.emit("craft", json!({}));
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.procs.lock().unwrap().contains_key(id)
    }

    pub fn running_ids(&self) -> Vec<String> {
        self.procs.lock().unwrap().keys().cloned().collect()
    }

    pub fn is_ready(&self, id: &str) -> bool {
        self.is_running(id) && self.live(id).state.lock().unwrap().ready
    }

    pub fn online_players(&self, id: &str) -> Vec<String> {
        self.live(id)
            .state
            .lock()
            .unwrap()
            .players
            .iter()
            .cloned()
            .collect()
    }

    fn busy(&self, id: &str) -> Option<String> {
        self.job(id)
    }

    /// What the server's background job is doing, if one is running.
    pub fn job(&self, id: &str) -> Option<String> {
        self.live(id).state.lock().unwrap().job.clone()
    }

    pub(crate) fn saves(&self, id: &str) -> u64 {
        self.live(id).state.lock().unwrap().saves
    }

    pub(crate) fn played(&self, id: &str) -> bool {
        self.live(id).state.lock().unwrap().played_since_backup
    }

    pub(crate) fn set_played(&self, id: &str, v: bool) {
        self.live(id).state.lock().unwrap().played_since_backup = v;
    }

    /// Bedrock `save query` result, once the server has listed the files.
    pub(crate) fn take_bedrock_files(&self, id: &str) -> Option<Vec<(String, u64)>> {
        let live = self.live(id);
        let mut st = live.state.lock().unwrap();
        st.bedrock_expect_files = false;
        st.bedrock_files.take()
    }

    pub(crate) fn new_id(&self, name: &str) -> String {
        self.unique_id(name)
    }

    pub fn list(&self) -> Vec<ServerInfo> {
        let ids: Vec<String> = self.store.read().unwrap().servers.keys().cloned().collect();
        ids.iter().filter_map(|id| self.info(id).ok()).collect()
    }

    pub fn info(&self, id: &str) -> Result<ServerInfo> {
        let s = self.server(id)?;
        let live = self.live(id);
        let st = live.state.lock().unwrap();
        let (pid, uptime, stopping) = match self.procs.lock().unwrap().get(id) {
            Some(p) => (
                Some(p.child.id()),
                p.started.elapsed().as_secs(),
                p.stopping.is_some(),
            ),
            None => (None, 0, false),
        };
        let state = match (pid.is_some(), st.job.is_some()) {
            (true, _) if stopping => "stopping",
            (true, _) if st.ready => "running",
            (true, _) => "starting",
            (false, true) => "busy",
            (false, false) => "stopped",
        };
        let port = s.port();
        Ok(ServerInfo {
            id: id.to_string(),
            name: s.name.clone(),
            path: s.path.clone(),
            loader: s.loader,
            loader_label: s.loader.label(),
            mc_version: s.mc_version.clone(),
            loader_version: s.loader_version.clone(),
            state,
            job: st.job.clone(),
            last_error: st.last_error.clone(),
            eula_needed: !s.eula_accepted() && s.path.exists() && st.job.is_none(),
            players: st.players.iter().cloned().collect(),
            max_players: s.prop("max-players").and_then(|v| v.trim().parse().ok()),
            port,
            lan_address: lan_ip().map(|ip| {
                if s.loader.is_bedrock() || port != 25565 {
                    format!("{ip}:{port}")
                } else {
                    ip
                }
            }),
            motd: s.prop(if s.loader.is_bedrock() {
                "server-name"
            } else {
                "motd"
            }),
            pid,
            uptime_secs: uptime,
            memory_mb: s.memory_mb,
            java: s.java,
            java_auto: if s.mc_version.is_empty() {
                21
            } else {
                sources::java_major_offline(&s.mc_version)
            },
            jvm_args: s.jvm_args.clone(),
            jar: s.jar.clone(),
            auto_start: s.auto_start,
            restart_on_crash: s.restart_on_crash,
            adopted: s.adopted,
            addons: s.loader.addons(),
            backups: s.backups.clone(),
            bridge: s.bridge.clone(),
            backups_path: self.backups_dir(id),
            cpu: None,
            memory_used: None,
        })
    }

    pub fn pid(&self, id: &str) -> Option<u32> {
        self.procs.lock().unwrap().get(id).map(|p| p.child.id())
    }

    pub fn console(&self, id: &str, after: u64) -> ConsoleChunk {
        let live = self.live(id);
        let c = live.console.lock().unwrap();
        let lines: Vec<(u64, String)> = c
            .lines
            .iter()
            .filter(|(n, _)| *n > after)
            .cloned()
            .collect();
        let skip = lines.len().saturating_sub(1000);
        ConsoleChunk {
            lines: lines.into_iter().skip(skip).collect(),
            next: c.next - 1,
        }
    }

    // ------------------------------------------------------------- jobs

    /// Run `f` in the background as the server's one current job.
    pub(crate) fn run_job<F>(self: &Arc<Self>, id: &str, label: &str, f: F) -> Result<()>
    where
        F: FnOnce(&JobCtx) -> Result<()> + Send + 'static,
    {
        let live = self.live(id);
        {
            let mut st = live.state.lock().unwrap();
            if let Some(j) = &st.job {
                bail!("busy: {j}");
            }
            st.job = Some(format!("{label}…"));
            st.last_error = None;
        }
        self.changed();
        let ctx = JobCtx {
            craft: self.clone(),
            id: id.to_string(),
        };
        let label = label.to_string();
        std::thread::spawn(move || {
            let r = f(&ctx);
            let live = ctx.craft.live(&ctx.id);
            {
                let mut st = live.state.lock().unwrap();
                st.job = None;
                if let Err(e) = &r {
                    st.last_error = Some(format!("{label} failed: {e:#}"));
                }
            }
            if let Err(e) = r {
                live.note(&format!("{label} failed: {e:#}"));
            }
            ctx.craft.changed();
        });
        Ok(())
    }

    // ------------------------------------------------------------- create

    fn unique_id(&self, name: &str) -> String {
        let base = match util::sanitize_site_name(name) {
            s if s.is_empty() => "server".to_string(),
            s => s.chars().take(40).collect(),
        };
        let taken = |id: &str| {
            self.store.read().unwrap().servers.contains_key(id)
                || self.servers_dir().join(id).exists()
        };
        if !taken(&base) {
            return base;
        }
        (2..)
            .map(|n| format!("{base}-{n}"))
            .find(|id| !taken(id))
            .unwrap()
    }

    /// A port no other TomaCraft server uses (and, for Java, nothing else is listening on).
    pub fn free_port(&self, bedrock: bool) -> u16 {
        let used: BTreeSet<u16> = self
            .servers()
            .values()
            .flat_map(|s| {
                let p = s.port();
                if s.loader.is_bedrock() {
                    vec![p, p.saturating_add(1)]
                } else {
                    vec![p]
                }
            })
            .collect();
        let (mut p, step) = if bedrock {
            (19132u16, 2u16)
        } else {
            (25565, 1)
        };
        while used.contains(&p)
            || (bedrock && used.contains(&(p + 1)))
            || (!bedrock && util::port_in_use(p))
        {
            p = p.saturating_add(step);
        }
        p
    }

    pub(crate) fn register(&self, id: &str, server: Server) -> Result<()> {
        self.store
            .write()
            .unwrap()
            .servers
            .insert(id.to_string(), server);
        self.save()?;
        self.changed();
        Ok(())
    }

    /// Create a new server and install it in the background. Returns its id.
    pub fn create(self: &Arc<Self>, req: CreateRequest) -> Result<String> {
        let name = req.name.trim().to_string();
        if name.is_empty() {
            bail!("give the server a name");
        }
        if req.loader == Loader::Custom {
            bail!("a custom server is added with Import, by picking its folder");
        }
        if !req.eula {
            bail!("the Minecraft EULA has to be accepted to run a server");
        }
        let bedrock = req.loader.is_bedrock();
        if !bedrock && req.mc_version.trim().is_empty() {
            bail!("pick a Minecraft version");
        }
        let id = self.unique_id(&name);
        let dir = self.servers_dir().join(&id);
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let port = req.port.unwrap_or_else(|| self.free_port(bedrock));
        let server = Server {
            name,
            path: dir.clone(),
            loader: req.loader,
            mc_version: req.mc_version.trim().to_string(),
            memory_mb: req.memory_mb.unwrap_or_else(|| req.loader.default_memory()),
            ..Default::default()
        };
        self.register(&id, server)?;
        self.run_job(&id, "Install", move |ctx| {
            let (mc, lv) = setup::install(ctx, &dir, req.loader, &req.mc_version, None)?;
            ctx.craft().edit(&ctx.id, |s| {
                s.mc_version = mc;
                s.loader_version = lv;
            })?;
            if !bedrock {
                setup::write_eula(&dir)?;
            }
            setup::initial_properties(&dir, bedrock, port, &req)?;
            if let Some(world) = &req.world {
                setup::import_world(ctx, &dir, bedrock, world)?;
            }
            ctx.log("Installed. Press Start to run the server for the first time.");
            Ok(())
        })?;
        Ok(id)
    }

    // ------------------------------------------------------------- run

    pub fn accept_eula(&self, id: &str) -> Result<()> {
        let s = self.server(id)?;
        setup::write_eula(&s.path)?;
        self.changed();
        Ok(())
    }

    pub fn start(self: &Arc<Self>, id: &str) -> Result<()> {
        let s = self.server(id)?;
        if self.is_running(id) {
            return Ok(());
        }
        if let Some(job) = self.busy(id) {
            bail!("{} is busy: {job}", s.name);
        }
        if !s.path.is_dir() {
            bail!("the server folder {} is missing", s.path.display());
        }
        if !s.eula_accepted() {
            bail!(
                "EULA: the Minecraft EULA has to be accepted before {} can start",
                s.name
            );
        }
        let port = s.port();
        for (other_id, other) in self.servers() {
            if other_id != id && self.is_running(&other_id) && other.port() == port {
                bail!(
                    "{} is already using port {port}; change one of their ports",
                    other.name
                );
            }
        }
        if !s.loader.is_bedrock() && util::port_in_use(port) {
            bail!("port {port} is already in use by another program");
        }
        let launch = setup::launch(&s)?;
        if s.loader.is_bedrock() {
            return self.spawn(id, &s, &launch, None);
        }
        let major = s.java.unwrap_or_else(|| {
            if s.mc_version.is_empty() {
                21
            } else {
                sources::java_major(&s.mc_version)
            }
        });
        if let Some(java) = java::find(&self.layout, major) {
            return self.spawn(id, &s, &launch, Some(java));
        }
        // First run on this Java: download it, then start.
        let id2 = id.to_string();
        self.run_job(id, &format!("Getting Java {major}"), move |ctx| {
            let java = java::ensure(ctx.layout(), major, &|m| ctx.status(m))?;
            ctx.status("Starting…");
            let s = ctx.craft().server(&id2)?;
            ctx.craft().spawn(&id2, &s, &launch, Some(java))
        })
    }

    fn spawn(
        self: &Arc<Self>,
        id: &str,
        s: &Server,
        launch: &setup::Launch,
        java: Option<PathBuf>,
    ) -> Result<()> {
        let mut cmd = match (launch, java) {
            (setup::Launch::Exe(exe), _) => {
                let mut c = util::command(exe);
                if !cfg!(windows) {
                    c.env("LD_LIBRARY_PATH", &s.path);
                }
                c
            }
            (launch, Some(java)) => {
                let mut c = util::command(java);
                c.args(setup::java_args(s, launch));
                c
            }
            (_, None) => bail!("no Java for {}", s.name),
        };
        cmd.current_dir(&s.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let live = self.live(id);
        {
            let mut st = live.state.lock().unwrap();
            st.ready = false;
            st.players.clear();
            st.last_error = None;
        }
        live.note(&format!(
            "Starting {} ({})",
            s.name,
            format!("{} {}", s.loader.label(), s.mc_version).trim()
        ));
        let mut child = cmd
            .spawn()
            .with_context(|| format!("starting {}", s.name))?;
        let bedrock = s.loader.is_bedrock();
        for out in [
            child
                .stdout
                .take()
                .map(|o| Box::new(o) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|e| Box::new(e) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let me = Arc::downgrade(self);
            let live = live.clone();
            let id = id.to_string();
            std::thread::spawn(move || {
                let mut r = BufReader::new(out);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match r.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let line = console::clean(String::from_utf8_lossy(&buf).trim_end_matches('\n'));
                    live.push(&line);
                    if let Some(c) = me.upgrade() {
                        c.on_line(&id, &live, &line, bedrock);
                    }
                }
            });
        }
        let stdin = child.stdin.take();
        self.procs.lock().unwrap().insert(
            id.to_string(),
            Proc {
                child,
                stdin,
                started: Instant::now(),
                stopping: None,
                restart_after: false,
            },
        );
        self.changed();
        Ok(())
    }

    fn on_line(&self, id: &str, live: &Live, line: &str, bedrock: bool) {
        let event = {
            let mut st = live.state.lock().unwrap();
            if st.bedrock_expect_files {
                if let Some(files) = console::bedrock_files(line) {
                    st.bedrock_expect_files = false;
                    st.bedrock_files = Some(files);
                    return;
                }
            }
            let Some(ev) = console::parse(line, bedrock, &st.players) else {
                return;
            };
            match &ev {
                Event::Ready => st.ready = true,
                Event::Join(n) | Event::BedrockJoin(n, _) => {
                    st.players.insert(n.clone());
                    st.played_since_backup = true;
                }
                Event::Leave(n) | Event::BedrockLeave(n) => {
                    st.players.remove(n);
                }
                Event::Players(list) => st.players = list.iter().cloned().collect(),
                Event::Saved => st.saves += 1,
                Event::BedrockSaveReady => st.bedrock_expect_files = true,
                _ => {}
            }
            ev
        };
        if let Event::BedrockJoin(name, xuid) = &event {
            if let Ok(s) = self.server(id) {
                players::remember_xuid(&s.path, name, xuid);
            }
        }
        if matches!(
            event,
            Event::Ready
                | Event::Join(_)
                | Event::Leave(_)
                | Event::BedrockJoin(..)
                | Event::BedrockLeave(_)
        ) {
            self.changed();
        }
        bridge::on_event(self, id, &event);
    }

    /// Send a console command (no leading slash needed).
    pub fn send(&self, id: &str, command: &str) -> Result<()> {
        let cmd = command.trim().trim_start_matches('/');
        if cmd.is_empty() {
            return Ok(());
        }
        if cmd.contains(['\n', '\r']) {
            bail!("one command at a time");
        }
        let mut procs = self.procs.lock().unwrap();
        let p = procs
            .get_mut(id)
            .ok_or_else(|| anyhow!("the server isn't running"))?;
        let stdin = p
            .stdin
            .as_mut()
            .ok_or_else(|| anyhow!("the server's console is closed"))?;
        stdin
            .write_all(format!("{cmd}\n").as_bytes())
            .and_then(|_| stdin.flush())
            .context("writing to the server console")?;
        Ok(())
    }

    /// Typed by the person in the console: echo it too.
    pub fn send_from_console(&self, id: &str, command: &str) -> Result<()> {
        self.send(id, command)?;
        self.live(id).push(&format!("> {}", command.trim()));
        Ok(())
    }

    /// Ask the server to stop (saves the world). Killed if it hasn't exited in 90 s.
    pub fn stop(&self, id: &str) -> Result<()> {
        let mut procs = self.procs.lock().unwrap();
        let Some(p) = procs.get_mut(id) else {
            return Ok(());
        };
        if p.stopping.is_none() {
            p.stopping = Some(Instant::now());
            let ok = p
                .stdin
                .as_mut()
                .map(|s| s.write_all(b"stop\n").and_then(|_| s.flush()).is_ok())
                .unwrap_or(false);
            if !ok {
                crate::bots::kill_tree(&mut p.child);
            }
        }
        drop(procs);
        self.live(id).note("Stopping…");
        self.changed();
        Ok(())
    }

    pub fn restart(&self, id: &str) -> Result<()> {
        if !self.is_running(id) {
            bail!("the server isn't running");
        }
        if let Some(p) = self.procs.lock().unwrap().get_mut(id) {
            p.restart_after = true;
        }
        self.stop(id)
    }

    /// End the process now (unsaved progress is lost).
    pub fn kill(&self, id: &str) -> Result<()> {
        if let Some(mut p) = self.procs.lock().unwrap().remove(id) {
            crate::bots::kill_tree(&mut p.child);
        }
        let live = self.live(id);
        {
            let mut st = live.state.lock().unwrap();
            st.ready = false;
            st.players.clear();
        }
        live.note("Server was ended.");
        bridge::on_stopped(self, id, false);
        self.changed();
        Ok(())
    }

    /// Stop every running server and wait for them (used when Tomahawk quits or updates).
    pub fn stop_all_wait(&self, timeout: Duration) {
        let ids = self.running_ids();
        if ids.is_empty() {
            return;
        }
        self.stopping_all.store(true, Ordering::SeqCst);
        for id in &ids {
            let _ = self.stop(id);
        }
        let until = Instant::now() + timeout;
        while Instant::now() < until && !self.procs.lock().unwrap().is_empty() {
            self.reap();
            std::thread::sleep(Duration::from_millis(250));
        }
        let rest: Vec<String> = self.running_ids();
        for id in rest {
            let _ = self.kill(&id);
        }
        self.stopping_all.store(false, Ordering::SeqCst);
    }

    /// Collect servers that have exited; restart ones that crashed (if allowed).
    fn reap(&self) -> Vec<(String, bool)> {
        let mut exited = Vec::new();
        {
            let mut procs = self.procs.lock().unwrap();
            let mut gone = Vec::new();
            for (id, p) in procs.iter_mut() {
                match p.child.try_wait() {
                    Ok(Some(status)) => gone.push((id.clone(), status)),
                    Ok(None) => {
                        if p.stopping
                            .is_some_and(|t| t.elapsed() > Duration::from_secs(90))
                        {
                            crate::bots::kill_tree(&mut p.child);
                        }
                    }
                    Err(_) => {}
                }
            }
            for (id, status) in gone {
                if let Some(p) = procs.remove(&id) {
                    exited.push((id, status, p));
                }
            }
        }
        let mut out = Vec::new();
        for (id, status, p) in exited {
            let live = self.live(&id);
            let was_ready = {
                let mut st = live.state.lock().unwrap();
                let r = st.ready;
                st.ready = false;
                st.players.clear();
                r
            };
            if p.stopping.is_some() {
                live.note("Server stopped.");
                bridge::on_stopped(self, &id, false);
                out.push((id, p.restart_after));
            } else {
                let code = status
                    .code()
                    .map(|c| format!("exit code {c}"))
                    .unwrap_or_else(|| "ended".into());
                let msg = format!("The server stopped unexpectedly ({code}); see the console.");
                live.note(&msg);
                bridge::on_stopped(self, &id, true);
                let restart = {
                    let mut st = live.state.lock().unwrap();
                    st.last_error = Some(msg);
                    st.crashes
                        .retain(|t| t.elapsed() < Duration::from_secs(600));
                    let allowed = was_ready
                        && st.crashes.len() < 3
                        && self
                            .server(&id)
                            .map(|s| s.restart_on_crash)
                            .unwrap_or(false)
                        && !self.stopping_all.load(Ordering::SeqCst);
                    if allowed {
                        st.crashes.push(Instant::now());
                    }
                    allowed
                };
                if restart {
                    live.note("Restarting after the crash…");
                }
                out.push((id, restart));
            }
            self.changed();
        }
        out
    }

    fn tick(self: &Arc<Self>, n: u64) {
        for (id, again) in self.reap() {
            if again && !self.stopping_all.load(Ordering::SeqCst) {
                if let Err(e) = self.start(&id) {
                    self.live(&id).note(&format!("Couldn't start again: {e:#}"));
                }
            }
        }
        bridge::tick(self);
        if n.is_multiple_of(60) {
            backup::schedule_tick(self);
        }
    }

    // ------------------------------------------------------------- settings

    pub fn update(&self, id: &str, u: ServerUpdate) -> Result<()> {
        let s = self.server(id)?;
        if u.name.trim().is_empty() {
            bail!("the server needs a name");
        }
        if !s.loader.is_bedrock() && !(512..=262_144).contains(&u.memory_mb) {
            bail!("memory must be between 512 MB and 256 GB");
        }
        if u.port == 0 {
            bail!("pick a port between 1 and 65535");
        }
        if let Some(j) = &u.jar {
            if j.contains("..") || Path::new(j).is_absolute() {
                bail!("the jar must be inside the server folder");
            }
        }
        if u.port != s.port() {
            let mut changes = vec![("server-port".to_string(), u.port.to_string())];
            if s.loader.is_bedrock() {
                changes.push((
                    "server-portv6".into(),
                    (u.port.saturating_add(1)).to_string(),
                ));
            }
            props::set_many(&s.properties_path(), !s.loader.is_bedrock(), &changes)?;
        }
        self.edit(id, |s| {
            s.name = u.name.trim().to_string();
            s.memory_mb = u.memory_mb;
            s.java = u.java;
            s.jvm_args = u.jvm_args.trim().to_string();
            s.jar = u.jar.filter(|j| !j.trim().is_empty());
            s.auto_start = u.auto_start;
            s.restart_on_crash = u.restart_on_crash;
            s.backups = u.backups;
        })?;
        self.changed();
        Ok(())
    }

    pub fn properties(&self, id: &str) -> Result<Vec<(String, String)>> {
        let s = self.server(id)?;
        Ok(props::read(&s.properties_path(), !s.loader.is_bedrock()))
    }

    pub fn set_properties(&self, id: &str, changes: Vec<(String, String)>) -> Result<()> {
        let s = self.server(id)?;
        props::set_many(&s.properties_path(), !s.loader.is_bedrock(), &changes)?;
        self.changed();
        Ok(())
    }

    /// Install another Minecraft (or loader) version into a stopped server.
    pub fn change_version(self: &Arc<Self>, id: &str, mc_version: &str) -> Result<()> {
        let s = self.server(id)?;
        if self.is_running(id) {
            bail!("stop the server first");
        }
        if s.loader == Loader::Custom {
            bail!("a custom server's version is changed by replacing its jar");
        }
        let mc = mc_version.trim().to_string();
        self.run_job(id, "Change version", move |ctx| {
            let (mc, lv) = setup::install(ctx, &s.path, s.loader, &mc, None)?;
            ctx.craft().edit(&ctx.id, |x| {
                x.mc_version = mc.clone();
                x.loader_version = lv;
            })?;
            ctx.log(format!("Now on {} {mc}.", s.loader.label()));
            Ok(())
        })
    }

    /// Forget a server; with `delete_files`, also move its folder to the Recycle Bin.
    pub fn remove(&self, id: &str, delete_files: bool) -> Result<()> {
        let s = self.server(id)?;
        if self.is_running(id) {
            bail!("stop the server first");
        }
        if let Some(job) = self.busy(id) {
            bail!("wait for “{job}” to finish");
        }
        if delete_files && s.path.exists() {
            trash::delete(&s.path)
                .with_context(|| format!("moving {} to the Recycle Bin", s.path.display()))?;
        }
        self.store.write().unwrap().servers.remove(id);
        self.save()?;
        self.live.lock().unwrap().remove(id);
        bridge::forget(self, id);
        self.changed();
        Ok(())
    }

    /// Set (or clear) the Discord relay. The engine checks the bot and restarts it.
    pub fn set_bridge(&self, id: &str, bridge: Option<Bridge>) -> Result<()> {
        self.edit(id, |s| s.bridge = bridge)?;
        self.changed();
        Ok(())
    }

    pub fn clear_error(&self, id: &str) {
        self.live(id).state.lock().unwrap().last_error = None;
    }
}

/// This PC's address on the local network (no traffic is sent).
pub fn lan_ip() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("10.254.254.254:1").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

/// Split JVM arguments on spaces, keeping "quoted parts" together.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jvm_args_split() {
        assert_eq!(
            split_args(r#"-XX:+UseG1GC  -Dname="Den Server" -Dx="""#),
            vec!["-XX:+UseG1GC", "-Dname=Den Server", "-Dx="]
        );
    }

    #[test]
    fn loaders_round_trip() {
        for l in Loader::ALL {
            assert_eq!(Loader::parse(l.id()), Some(l));
        }
        assert_eq!(
            serde_json::to_string(&Loader::Neoforge).unwrap(),
            "\"neoforge\""
        );
    }
}
