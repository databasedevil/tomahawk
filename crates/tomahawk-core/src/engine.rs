//! The Tomahawk engine: one object the desktop app talks to.

use crate::catalog::{self, ComponentKind, Release};
use crate::git::{Git, GitStatus};
use crate::layout::Layout;
use crate::monitor::{DiskCache, Monitor, SystemUsage};
use crate::settings::{DbEngine, Settings, SiteOverride};
use crate::shims::ShimTargets;
use crate::sites::Site;
use crate::{bots, craft, hosts, install, nginx, php, services, shims, tls};
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;

/// Receives progress and change notifications (the desktop app forwards them to the UI).
pub trait EventSink: Send + Sync {
    fn emit(&self, event: &str, payload: Value);
}

pub struct NoopSink;
impl EventSink for NoopSink {
    fn emit(&self, _: &str, _: Value) {}
}

struct PhpWorker {
    port: u16,
    child: Child,
}

/// A set of php-cgi workers. Shared pools are keyed by PHP version ("8.6.0"); a site
/// whose .htaccess sets PHP options gets its own pool ("8.6.0@e666") started with those
/// options, so they can't carry over to other sites' requests.
#[derive(Debug, Clone, PartialEq)]
pub struct PoolSpec {
    pub version: String,
    pub site: Option<String>,
    pub ini_args: Vec<(String, String)>,
    pub workers: u16,
}

struct Pool {
    spec: PoolSpec,
    workers: Vec<PhpWorker>,
}

#[derive(Default)]
struct Desired {
    php: BTreeSet<String>,
}

pub struct Engine {
    layout: Layout,
    settings: RwLock<Settings>,
    monitor: Mutex<Monitor>,
    disk: DiskCache,
    php: Mutex<BTreeMap<String, Pool>>,
    /// The pools the current sites need (refreshed on start / regenerate).
    pool_plan: Mutex<Option<BTreeMap<String, PoolSpec>>>,
    desired: Mutex<Desired>,
    ops: Mutex<()>,
    installing: Mutex<HashSet<String>>,
    sink: Arc<dyn EventSink>,
    /// Running TomaCord bots by id.
    bots: Mutex<BTreeMap<String, bots::BotProc>>,
    /// TomaCraft: Minecraft servers.
    craft: Arc<craft::Craft>,
    /// Re-publish Tailscale shares (set when the web server starts).
    ts_pending: std::sync::atomic::AtomicBool,
    /// Bots Tomahawk stopped restarting, and why.
    bot_problems: Mutex<BTreeMap<String, String>>,
    /// The built-in name server, when on.
    dns: Mutex<Option<crate::dns::DnsServer>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServiceStatus {
    pub id: String,
    pub group: &'static str,
    pub label: String,
    pub version: Option<String>,
    pub installed: bool,
    pub running: bool,
    pub enabled: bool,
    pub ports: Vec<u16>,
    pub cpu: f32,
    pub memory: u64,
    pub processes: usize,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiskItem {
    pub label: String,
    pub group: &'static str,
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub root: PathBuf,
    pub services: Vec<ServiceStatus>,
    pub system: SystemUsage,
    pub tomahawk_cpu: f32,
    pub tomahawk_memory: u64,
    pub disk: Vec<DiskItem>,
    pub needs_setup: Vec<&'static str>,
    pub hosts_in_sync: bool,
    pub ca_trusted: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComponentInfo {
    pub kind: ComponentKind,
    pub label: &'static str,
    pub installed: Vec<String>,
    pub active: Option<String>,
    pub multi_version: bool,
}

impl Engine {
    pub fn open(root: impl Into<PathBuf>, sink: Arc<dyn EventSink>) -> Result<Arc<Self>> {
        let layout = Layout::new(root);
        std::fs::create_dir_all(&layout.root)
            .with_context(|| format!("cannot create {}", layout.root.display()))?;
        let settings = Settings::load_or_default(&layout.settings_file(), &layout.root)?;
        layout.ensure(&settings.www_dir)?;
        settings.save(&layout.settings_file())?;

        let craft = craft::Craft::open(layout.clone(), sink.clone());
        let engine = Arc::new(Self {
            craft,
            ts_pending: std::sync::atomic::AtomicBool::new(true),
            layout,
            settings: RwLock::new(settings),
            monitor: Mutex::new(Monitor::new()),
            disk: DiskCache::default(),
            php: Mutex::new(BTreeMap::new()),
            pool_plan: Mutex::new(None),
            desired: Mutex::new(Desired::default()),
            ops: Mutex::new(()),
            installing: Mutex::new(HashSet::new()),
            bots: Mutex::new(BTreeMap::new()),
            bot_problems: Mutex::new(BTreeMap::new()),
            dns: Mutex::new(None),
            sink,
        });

        // php-cgi workers left over from a previous session can't be supervised; replace them.
        // Nginx and the databases outlive the app (e.g. across an update); PHP workers and
        // bots are children of the app, so bring them back if the web server is still up.
        engine.kill_untracked_php();
        if engine.nginx_running() {
            let _ = engine.start_php_pools();
        }
        let resume = engine.layout.tmp().join("resume.json");
        if let Ok(text) = std::fs::read_to_string(&resume) {
            let _ = std::fs::remove_file(&resume);
            let bots: Vec<String> = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v.get("bots").cloned())
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let servers: Vec<String> = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v.get("craft").cloned())
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let e = engine.clone();
            std::thread::spawn(move || {
                for id in bots {
                    let _ = e.bot_start(&id);
                }
                for id in servers {
                    let _ = e.craft.start(&id);
                }
            });
        }
        Self::spawn_watchdog(Arc::downgrade(&engine));
        if engine.settings().dns_server {
            if let Err(e) = engine.start_dns() {
                engine.emit(
                    "log",
                    json!({ "message": format!("Tomahawk's name server didn't start: {e:#}") }),
                );
            }
        }
        if engine.settings().ca_trusted {
            // Older installs trusted the CA before Tomahawk configured Firefox.
            let _ = tls::firefox_for_current_user();
        }
        Ok(engine)
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    fn emit(&self, event: &str, payload: Value) {
        self.sink.emit(event, payload);
    }

    fn changed(&self) {
        self.emit("changed", json!({}));
    }

    // ------------------------------------------------------------- settings

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub fn update_settings(&self, new: Settings) -> Result<()> {
        if new.tld.trim().is_empty()
            || !new
                .tld
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            bail!("the domain suffix may only contain letters, digits and dashes");
        }
        if matches!(
            new.tld.as_str(),
            "com" | "net" | "org" | "dev" | "app" | "local"
        ) {
            bail!(
                ".{} is a real or reserved domain and would break browsing or HTTPS; use .test",
                new.tld
            );
        }
        let old = self.settings();
        let mut new = new;
        new.path_hosts = clean_path_hosts(&new.path_hosts, &new.tld)?;
        // These change only through their own actions (each needs an admin or Windows prompt).
        new.dns_server = old.dns_server;
        new.ca_trusted = old.ca_trusted;
        new.tomacraft = old.tomacraft;
        // Shares change only through Share (each one touches Tailscale).
        for (name, ov) in new.sites.iter_mut() {
            ov.share = old.sites.get(name).and_then(|o| o.share.clone());
        }
        self.layout.ensure(&new.www_dir)?;
        new.save(&self.layout.settings_file())?;
        *self.settings.write().unwrap() = new.clone();

        if new.dns_server && old.tld != new.tld {
            crate::dns::set_rule(&new.tld, true)?;
            self.start_dns()?;
        }
        if old.path_integration != new.path_integration {
            shims::set_path_integration(&self.layout, new.path_integration)?;
        }
        let php_changed = old.php_default != new.php_default || old.sites != new.sites;
        if php_changed || old.php_workers != new.php_workers {
            self.refresh_shims()?;
            if self.nginx_running() {
                if old.php_workers != new.php_workers {
                    self.stop_php_pools();
                }
                self.start_php_pools()?;
            }
        }
        self.apply_config()?;
        self.changed();
        Ok(())
    }

    fn save_settings(&self) -> Result<()> {
        self.settings
            .read()
            .unwrap()
            .save(&self.layout.settings_file())
    }

    // ------------------------------------------------------------- components

    pub fn installed(&self) -> BTreeMap<ComponentKind, Vec<String>> {
        install::installed(&self.layout)
    }

    /// The version in use for a component: the chosen one if still installed, else the newest.
    pub fn active_version(&self, kind: ComponentKind) -> Option<String> {
        let installed = self.installed().remove(&kind).unwrap_or_default();
        let s = self.settings.read().unwrap();
        let chosen = match kind {
            ComponentKind::Nginx => s.nginx_version.clone(),
            ComponentKind::Php => s.php_default.clone(),
            ComponentKind::Node => s.node_version.clone(),
            ComponentKind::Postgres => s.db(DbEngine::Postgres).version,
            ComponentKind::Mariadb => s.db(DbEngine::Mariadb).version,
            ComponentKind::Mysql => s.db(DbEngine::Mysql).version,
            _ => None,
        };
        chosen
            .filter(|v| installed.contains(v))
            .or_else(|| installed.first().cloned())
    }

    pub fn components(&self) -> Vec<ComponentInfo> {
        let installed = self.installed();
        ComponentKind::ALL
            .into_iter()
            .map(|k| ComponentInfo {
                kind: k,
                label: k.label(),
                installed: installed.get(&k).cloned().unwrap_or_default(),
                active: self.active_version(k),
                multi_version: k.multi_version(),
            })
            .collect()
    }

    pub fn available(&self, kind: ComponentKind) -> Result<Vec<Release>> {
        let url = self.settings.read().unwrap().catalog_url.clone();
        catalog::available(kind, url.as_deref())
    }

    /// Install a version listed in the catalog.
    pub fn install(&self, kind: ComponentKind, version: &str) -> Result<()> {
        let release = self
            .available(kind)?
            .into_iter()
            .find(|r| r.version == version)
            .ok_or_else(|| anyhow!("{} {version} is not in the download list", kind.label()))?;
        self.install_release(release)
    }

    /// Install from any URL or local zip (for in-house builds or older versions).
    pub fn install_from(&self, kind: ComponentKind, version: &str, url: &str) -> Result<()> {
        let version = version.trim();
        if version.is_empty()
            || version.contains("..")
            || !version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            bail!("enter a version number such as 8.3.14");
        }
        self.install_release(Release {
            kind,
            version: version.to_string(),
            url: url.trim().to_string(),
            sha256: None,
            channel: Some("Custom".into()),
            single_file: match kind {
                ComponentKind::Composer => Some("composer.phar".into()),
                ComponentKind::Adminer => Some("adminer.php".into()),
                _ => None,
            },
        })
    }

    fn install_release(&self, release: Release) -> Result<()> {
        let key = format!("{}:{}", release.kind.id(), release.version);
        if !self.installing.lock().unwrap().insert(key.clone()) {
            bail!(
                "{} {} is already being installed",
                release.kind.label(),
                release.version
            );
        }
        let result = self.install_inner(&release);
        self.installing.lock().unwrap().remove(&key);
        let ok = result.is_ok();
        self.emit(
            "install-progress",
            json!({ "kind": release.kind, "version": release.version, "stage": if ok { "done" } else { "failed" },
                    "error": result.as_ref().err().map(|e| format!("{e:#}")) }),
        );
        self.changed();
        result
    }

    fn install_inner(&self, release: &Release) -> Result<()> {
        let (kind, version) = (release.kind, release.version.clone());
        let sink = self.sink.clone();
        let progress = move |done: u64, total: Option<u64>| {
            sink.emit(
                "install-progress",
                json!({ "kind": kind, "version": version, "stage": "download", "done": done, "total": total }),
            );
        };
        install::install(&self.layout, release, &progress)?;
        self.emit(
            "install-progress",
            json!({ "kind": kind, "version": release.version, "stage": "configure" }),
        );

        // Post-install configuration.
        match kind {
            ComponentKind::Php => {
                if let Err(e) = install::ensure_ca_bundle(&self.layout) {
                    self.emit("log", json!({ "message": format!("Could not fetch the CA bundle for PHP: {e:#}") }));
                }
                php::ensure_ini(&self.layout, &release.version, false)?;
            }
            ComponentKind::Adminer => self.write_adminer_wrapper(&release.version)?,
            _ => {}
        }
        {
            // First install of a component becomes the active one.
            let mut s = self.settings.write().unwrap();
            let v = Some(release.version.clone());
            match kind {
                ComponentKind::Nginx if s.nginx_version.is_none() => s.nginx_version = v,
                ComponentKind::Php if s.php_default.is_none() => s.php_default = v,
                ComponentKind::Node if s.node_version.is_none() => s.node_version = v,
                _ => {}
            }
        }
        self.save_settings()?;
        self.refresh_shims()?;
        Ok(())
    }

    pub fn uninstall(&self, kind: ComponentKind, version: &str) -> Result<()> {
        let dir = self.layout.component_version_dir(kind, version);
        let busy = {
            let mut m = self.monitor.lock().unwrap();
            m.refresh();
            !m.usage_under(&dir).pids.is_empty()
        };
        if busy {
            bail!("{} {version} is running; stop it first", kind.label());
        }
        install::uninstall(&self.layout, kind, version)?;
        {
            let mut s = self.settings.write().unwrap();
            let clear = |slot: &mut Option<String>| {
                if slot.as_deref() == Some(version) {
                    *slot = None;
                }
            };
            match kind {
                ComponentKind::Nginx => clear(&mut s.nginx_version),
                ComponentKind::Php => clear(&mut s.php_default),
                ComponentKind::Node => clear(&mut s.node_version),
                ComponentKind::Postgres | ComponentKind::Mariadb | ComponentKind::Mysql => {
                    for c in s.databases.values_mut() {
                        clear(&mut c.version);
                    }
                }
                _ => {}
            }
        }
        self.save_settings()?;
        self.refresh_shims()?;
        self.changed();
        Ok(())
    }

    /// One-click setup: Nginx, newest PHP, PostgreSQL, Node LTS, Composer
    /// (and MinGit if Git isn't installed). Already-installed items are skipped.
    pub fn quick_setup(&self) -> Result<()> {
        let mut plan: Vec<(ComponentKind, Box<dyn Fn(&[Release]) -> Option<Release>>)> = vec![
            (
                ComponentKind::Nginx,
                Box::new(|l| {
                    l.iter()
                        .find(|r| r.channel.as_deref() == Some("Stable"))
                        .or(l.first())
                        .cloned()
                }),
            ),
            (ComponentKind::Php, Box::new(|l| l.first().cloned())),
            (ComponentKind::Postgres, Box::new(|l| l.first().cloned())),
            (
                ComponentKind::Node,
                Box::new(|l| {
                    l.iter()
                        .find(|r| r.channel.as_deref().is_some_and(|c| c.starts_with("LTS")))
                        .cloned()
                }),
            ),
            (ComponentKind::Composer, Box::new(|l| l.first().cloned())),
        ];
        if shims::which(if cfg!(windows) { "git.exe" } else { "git" }).is_none() {
            plan.push((ComponentKind::Git, Box::new(|l| l.first().cloned())));
        }
        let installed = self.installed();
        let mut errors = Vec::new();
        for (kind, pick) in plan {
            if installed.get(&kind).is_some_and(|v| !v.is_empty()) {
                continue;
            }
            let result = self.available(kind).and_then(|list| {
                let r = pick(&list).ok_or_else(|| anyhow!("no {} release found", kind.label()))?;
                self.install_release(r)
            });
            if let Err(e) = result {
                errors.push(format!("{}: {e:#}", kind.label()));
            }
        }
        let _ = tls::ensure_ca(&self.layout);
        if !errors.is_empty() {
            bail!(
                "some components could not be installed:\n{}",
                errors.join("\n")
            );
        }
        Ok(())
    }

    // ------------------------------------------------------------- sites

    pub fn sites(&self) -> Vec<Site> {
        let s = self.settings();
        let installed_php = self
            .installed()
            .remove(&ComponentKind::Php)
            .unwrap_or_default();
        crate::sites::scan(
            &s,
            self.active_version(ComponentKind::Php).as_deref(),
            &installed_php,
        )
    }

    pub fn site(&self, name: &str) -> Result<Site> {
        self.sites()
            .into_iter()
            .find(|s| s.name == name)
            .ok_or_else(|| anyhow!("site \"{name}\" not found"))
    }

    pub fn create_site(
        &self,
        name: &str,
        git_url: Option<&str>,
        branch: Option<&str>,
    ) -> Result<Site> {
        let clean = crate::util::sanitize_site_name(name);
        if clean.is_empty() {
            bail!("enter a site name using letters, digits or dashes");
        }
        let dir = self.settings().www_dir.join(&clean);
        if dir.exists() {
            bail!("a site named \"{clean}\" already exists");
        }
        match git_url.filter(|u| !u.trim().is_empty()) {
            Some(url) => {
                let git = self.git()?;
                git.clone(url.trim(), &dir, branch)
                    .context("git clone failed")?;
            }
            None => {
                std::fs::create_dir_all(&dir)?;
                std::fs::write(
                    dir.join("index.php"),
                    format!(
                        "<?php\n// {clean}: served by Tomahawk. Replace this file with your project.\n?>\n<!doctype html>\n<title>{clean}</title>\n<h1>{clean} works</h1>\n<p>PHP <?= PHP_VERSION ?> on Tomahawk.</p>\n"
                    ),
                )?;
            }
        }
        self.apply_config()?;
        self.changed();
        self.site(&clean)
    }

    /// Move a site's folder to the Recycle Bin.
    pub fn delete_site(&self, name: &str) -> Result<()> {
        let site = self.site(name)?;
        trash::delete(&site.path).context("moving the site to the Recycle Bin")?;
        if let Some(share) = &site.share {
            let _ = crate::tailscale::unpublish(share.port);
        }
        self.settings.write().unwrap().sites.remove(name);
        self.save_settings()?;
        self.apply_config()?;
        self.changed();
        Ok(())
    }

    pub fn update_site(&self, name: &str, ov: SiteOverride) -> Result<()> {
        let mut s = self.settings();
        if let Some(d) = &ov.docroot {
            if d.contains("..") || Path::new(d).is_absolute() {
                bail!("the web root must be a folder inside the site");
            }
        }
        s.sites.insert(name.to_string(), ov);
        self.update_settings(s)
    }

    /// Commands to post-install a freshly cloned project (composer install, npm install).
    pub fn site_setup_commands(&self, name: &str) -> Result<Vec<String>> {
        let site = self.site(name)?;
        let mut cmds = Vec::new();
        if site.path.join("composer.json").exists() {
            cmds.push("composer install".to_string());
        }
        if site.path.join("package.json").exists() {
            cmds.push("npm install".to_string());
        }
        if site.path.join(".env.example").exists() && !site.path.join(".env").exists() {
            cmds.push("copy .env.example .env".to_string());
        }
        Ok(cmds)
    }

    // ------------------------------------------------------------- git

    pub fn git(&self) -> Result<Git> {
        let s = self.settings();
        let system = shims::which(if cfg!(windows) { "git.exe" } else { "git" });
        let bundled = self
            .active_version(ComponentKind::Git)
            .map(|v| {
                self.layout
                    .component_version_dir(ComponentKind::Git, &v)
                    .join("cmd")
                    .join(crate::util::exe("git"))
            })
            .filter(|p| p.exists());
        let exe = if s.prefer_system_git {
            system.or(bundled)
        } else {
            bundled.or(system)
        };
        exe.map(|exe| Git { exe })
            .ok_or_else(|| anyhow!("Git is not installed; install it from Components (MinGit) or install Git for Windows"))
    }

    pub fn git_status(&self, site: &str) -> Result<GitStatus> {
        self.git()?.status(&self.site(site)?.path)
    }
    pub fn git_pull(&self, site: &str) -> Result<String> {
        let out = self.git()?.pull(&self.site(site)?.path)?;
        self.changed();
        Ok(out)
    }
    pub fn git_fetch(&self, site: &str) -> Result<String> {
        self.git()?.fetch(&self.site(site)?.path)
    }
    pub fn git_branches(&self, site: &str) -> Result<Vec<String>> {
        self.git()?.branches(&self.site(site)?.path)
    }
    pub fn git_checkout(&self, site: &str, branch: &str) -> Result<String> {
        let out = self.git()?.checkout(&self.site(site)?.path, branch)?;
        self.changed();
        Ok(out)
    }
    /// Pull every Git site; returns (site, result) pairs.
    pub fn git_pull_all(&self) -> Vec<(String, Result<String, String>)> {
        let Ok(git) = self.git() else { return vec![] };
        self.sites()
            .into_iter()
            .filter(|s| s.is_git)
            .map(|s| {
                (
                    s.name.clone(),
                    git.pull(&s.path).map_err(|e| format!("{e:#}")),
                )
            })
            .collect()
    }

    // ------------------------------------------------------------- configuration

    /// Which PHP pools the sites need, recomputed from settings and .htaccess files.
    fn compute_pool_plan(&self) -> BTreeMap<String, PoolSpec> {
        let installed = self
            .installed()
            .remove(&ComponentKind::Php)
            .unwrap_or_default();
        let s = self.settings();
        let shared_workers = s.php_workers.max(1) as u16;
        let mut plan = BTreeMap::new();
        let shared = |plan: &mut BTreeMap<String, PoolSpec>, v: &str| {
            plan.entry(v.to_string()).or_insert_with(|| PoolSpec {
                version: v.to_string(),
                site: None,
                ini_args: vec![],
                workers: shared_workers,
            });
        };
        if let Some(v) = self.active_version(ComponentKind::Php) {
            shared(&mut plan, &v);
        }
        for site in self.sites().into_iter().filter(|x| x.uses_php && !x.parked) {
            let Some(v) = site.php.clone().filter(|v| installed.contains(v)) else {
                continue;
            };
            let rules = crate::htaccess::scan_all(&site.docroot);
            let mut args: Vec<(String, String)> = rules
                .php_values
                .iter()
                .chain(rules.php_admin_values.iter())
                .filter(|(k, val)| php_ini_safe(k) && php_ini_safe(val))
                .cloned()
                .collect();
            if args.is_empty() {
                shared(&mut plan, &v);
                continue;
            }
            // Later lines win, as in Apache.
            let mut seen = HashSet::new();
            args.reverse();
            args.retain(|(k, _)| seen.insert(k.to_ascii_lowercase()));
            args.reverse();
            plan.insert(
                format!("{v}@{}", site.name),
                PoolSpec {
                    version: v,
                    site: Some(site.name.clone()),
                    ini_args: args,
                    workers: (shared_workers / 2).max(2),
                },
            );
        }
        plan
    }

    fn pool_plan(&self) -> BTreeMap<String, PoolSpec> {
        let plan = self.compute_pool_plan();
        *self.pool_plan.lock().unwrap() = Some(plan.clone());
        plan
    }

    /// The last computed plan (cheap; used by the overview poll).
    fn cached_pool_plan(&self) -> BTreeMap<String, PoolSpec> {
        let cached = self.pool_plan.lock().unwrap().clone();
        cached.unwrap_or_else(|| self.pool_plan())
    }

    fn tool_sites(&self) -> Result<Vec<nginx::ToolSite>> {
        let s = self.settings();
        let mut tools = Vec::new();
        if s.adminer {
            if let Some(v) = self.active_version(ComponentKind::Adminer) {
                self.write_adminer_wrapper(&v)?;
                tools.push(nginx::ToolSite {
                    host: format!("adminer.{}", s.tld),
                    root: self
                        .layout
                        .component_version_dir(ComponentKind::Adminer, &v),
                    index: "index.php",
                });
            }
        }
        if s.phpmyadmin {
            if let Some(v) = self.active_version(ComponentKind::Phpmyadmin) {
                self.write_phpmyadmin_config(&v)?;
                tools.push(nginx::ToolSite {
                    host: format!("phpmyadmin.{}", s.tld),
                    root: self
                        .layout
                        .component_version_dir(ComponentKind::Phpmyadmin, &v),
                    index: "index.php",
                });
            }
        }
        Ok(tools)
    }

    /// Adminer refuses password-less logins (and servers that accept any
    /// password, like PostgreSQL in trust mode). For local development we
    /// allow them with a tiny wrapper.
    fn write_adminer_wrapper(&self, version: &str) -> Result<()> {
        let dir = self
            .layout
            .component_version_dir(ComponentKind::Adminer, version);
        let php = r#"<?php
// Generated by Tomahawk: local development only. Lets you log in without a
// password (root / postgres have none by default in Tomahawk).
function adminer_object() {
    if (class_exists('Adminer\Adminer')) {
        class TomahawkAdminer extends \Adminer\Adminer {
            function name() { return 'Tomahawk · Adminer'; }
            function login($login, $password) { return true; }
        }
        return new TomahawkAdminer;
    }
    class TomahawkAdminerLegacy extends \Adminer {
        function name() { return 'Tomahawk · Adminer'; }
        function login($login, $password) { return true; }
    }
    return new TomahawkAdminerLegacy;
}
include __DIR__ . '/adminer.php';
"#;
        std::fs::write(dir.join("index.php"), php)?;
        Ok(())
    }

    fn write_phpmyadmin_config(&self, version: &str) -> Result<()> {
        let dir = self
            .layout
            .component_version_dir(ComponentKind::Phpmyadmin, version);
        let path = dir.join("config.inc.php");
        let s = self.settings();
        let secret_file = self.layout.etc().join("phpmyadmin.secret");
        let secret = match std::fs::read_to_string(&secret_file) {
            Ok(x) if x.trim().len() == 32 => x.trim().to_string(),
            _ => {
                let key = rcgen::KeyPair::generate()?;
                let raw = install::sha256_bytes(key.serialize_pem().as_bytes());
                let secret: String = raw.chars().take(32).collect();
                std::fs::write(&secret_file, &secret)?;
                secret
            }
        };
        let mut servers = String::new();
        let mut i = 1;
        for engine in [DbEngine::Mariadb, DbEngine::Mysql] {
            let c = s.db(engine);
            servers.push_str(&format!(
                "$i = {i};\n$cfg['Servers'][$i]['verbose'] = '{label} (port {port})';\n$cfg['Servers'][$i]['host'] = '127.0.0.1';\n$cfg['Servers'][$i]['port'] = '{port}';\n$cfg['Servers'][$i]['auth_type'] = 'cookie';\n$cfg['Servers'][$i]['AllowNoPassword'] = true;\n\n",
                label = engine.label(),
                port = c.port
            ));
            i += 1;
        }
        let text = format!(
            "<?php\n// Generated by Tomahawk\n$cfg['blowfish_secret'] = '{secret}';\n$cfg['TempDir'] = '{tmp}';\n$cfg['ServerDefault'] = 1;\n{servers}",
            tmp = crate::util::slash(&self.layout.tmp())
        );
        std::fs::write(path, text)?;
        Ok(())
    }

    /// Regenerate nginx config, site certificates, the landing page and hosts
    /// entries; reload nginx if it is running.
    pub fn apply_config(&self) -> Result<nginx::WriteStats> {
        let Some(nginx_version) = self.active_version(ComponentKind::Nginx) else {
            return Ok(nginx::WriteStats::default()); // nothing to configure yet
        };
        let settings = self.settings();
        let sites = self.sites();
        let nginx_dir = self
            .layout
            .component_version_dir(ComponentKind::Nginx, &nginx_version);
        // When PHP is running, bring the pools in line with the sites first (a site may have
        // gained or lost .htaccess PHP options); otherwise plan the ports nginx will use.
        let running = !self.php.lock().unwrap().is_empty();
        if running {
            self.start_php_pools()?;
        }
        let pools: BTreeMap<String, Vec<u16>> = if running {
            self.php
                .lock()
                .unwrap()
                .iter()
                .map(|(k, p)| (k.clone(), p.workers.iter().map(|w| w.port).collect()))
                .collect()
        } else {
            self.plan_php_ports()
        };
        let default_php = self.active_version(ComponentKind::Php);
        let tools = self.tool_sites()?;
        let mut domains: Vec<String> = sites.iter().map(|s| s.domain.clone()).collect();
        domains.extend(tools.iter().map(|t| t.host.clone()));

        if sites.iter().any(|s| s.https) || settings.https_default {
            tls::ensure_ca(&self.layout)?;
        }
        let stats = nginx::write_all(&nginx::NginxInput {
            layout: &self.layout,
            settings: &settings,
            nginx_dir: &nginx_dir,
            sites: &sites,
            php_pools: &pools,
            default_php: default_php.as_deref(),
            tools,
        })?;

        if settings.dns_server {
            // Names are answered by Tomahawk's own name server; the hosts file isn't needed.
        } else if let Err(e) = hosts::sync(&domains, &self.layout.tmp()) {
            self.emit(
                "log",
                json!({ "message": format!("Hosts file not updated: {e:#}") }),
            );
            self.emit("hosts-out-of-sync", json!({ "error": format!("{e:#}") }));
        }
        if self.nginx_running() {
            services::nginx_reload(&self.layout, &nginx_dir)?;
        }
        Ok(stats)
    }

    /// Rewrite every generated config, check it with `nginx -t`, and reload
    /// nginx if it is running. Returns a short summary.
    pub fn regenerate(&self) -> Result<String> {
        let dir = self
            .nginx_dir()
            .ok_or_else(|| anyhow!("install Nginx first (Components)"))?;
        for v in self
            .installed()
            .remove(&ComponentKind::Php)
            .unwrap_or_default()
        {
            php::ensure_ini(&self.layout, &v, false)?;
        }
        let stats = self.apply_config()?;
        services::nginx_test(&self.layout, &dir)?;
        let sites = self.sites();
        let parked = sites.iter().filter(|s| s.parked).count();
        let php = sites.iter().filter(|s| s.uses_php && !s.parked).count();
        self.changed();
        let mut msg = format!(
            "Rewrote {} of {} site configs ({php} PHP, {} static, {parked} parked)",
            stats.written,
            sites.len(),
            sites.len() - php - parked
        );
        if stats.kept > 0 {
            msg.push_str(&format!(
                "; {} kept because they contain a '# tomahawk:keep' line",
                stats.kept
            ));
        }
        if sites.is_empty() {
            msg.push_str(&format!(
                ". No sites found in {}: check the web root in Settings",
                self.settings().www_dir.display()
            ));
        }
        msg.push_str(if self.nginx_running() {
            ". nginx -t passed and nginx reloaded."
        } else {
            ". nginx -t passed."
        });
        Ok(msg)
    }

    fn start_dns(&self) -> Result<()> {
        let tld = self.settings().tld;
        let mut slot = self.dns.lock().unwrap();
        if let Some(old) = slot.take() {
            old.stop();
            std::thread::sleep(Duration::from_millis(600));
        }
        *slot = Some(crate::dns::DnsServer::start(&tld, 53)?);
        Ok(())
    }

    fn stop_dns(&self) {
        if let Some(s) = self.dns.lock().unwrap().take() {
            s.stop();
        }
    }

    /// Switch to Tomahawk's own name server for *.<tld>: one administrator prompt, and the
    /// hosts file is never touched again for new sites.
    pub fn enable_dns(&self) -> Result<String> {
        let tld = self.settings().tld;
        self.start_dns()?;
        if let Err(e) = crate::dns::set_rule(&tld, true) {
            self.stop_dns();
            return Err(e);
        }
        {
            let mut s = self.settings.write().unwrap();
            s.dns_server = true;
        }
        self.save_settings()?;
        self.changed();
        std::thread::sleep(Duration::from_millis(400));
        Ok(match crate::dns::self_test(&tld) {
            Ok(()) => format!("Windows now asks Tomahawk for every .{tld} name. New sites work right away, with no prompts."),
            Err(e) => format!("The name server is on, but the first check failed ({e:#}). Try Test again in a few seconds."),
        })
    }

    // ------------------------------------------------------------- per-site databases

    fn adminer_base(&self) -> Option<String> {
        let s = self.settings();
        (s.adminer && self.active_version(ComponentKind::Adminer).is_some()).then(|| {
            format!(
                "{}://adminer.{}",
                if s.https_default { "https" } else { "http" },
                s.tld
            )
        })
    }

    /// The site's database and how to connect, if it has one.
    pub fn site_db(&self, site: &str) -> Result<Option<crate::sitedb::Credentials>> {
        let s = self.settings();
        let Some(db) = s.sites.get(site).and_then(|o| o.database.clone()) else {
            return Ok(None);
        };
        let port = s.db(db.engine).port;
        Ok(Some(crate::sitedb::credentials(
            &self.layout,
            &db,
            port,
            self.adminer_base().as_deref(),
        )))
    }

    /// Create a database and user for a site on the given engine (which must be running).
    pub fn site_db_create(
        &self,
        site: &str,
        engine: DbEngine,
    ) -> Result<crate::sitedb::Credentials> {
        self.site(site)?;
        let version = self
            .running_version(engine.kind())
            .ok_or_else(|| anyhow!("start {} first (Databases)", engine.label()))?;
        let dir = self.layout.component_version_dir(engine.kind(), &version);
        let port = self.settings().db(engine).port;
        let name = crate::sitedb::name_for(site);
        let password = crate::sitedb::new_password();
        crate::sitedb::create(engine, &dir, port, &name, &password)
            .with_context(|| format!("creating the {} database {name}", engine.label()))?;
        crate::secrets::set(
            &self.layout,
            crate::sitedb::SECRET_SERVICE,
            &crate::sitedb::secret_key(engine, &name),
            &password,
        )?;
        {
            let mut s = self.settings.write().unwrap();
            s.sites.entry(site.to_string()).or_default().database = Some(crate::sitedb::SiteDb {
                engine,
                name: name.clone(),
                user: name,
            });
        }
        self.save_settings()?;
        self.changed();
        Ok(self.site_db(site)?.expect("just created"))
    }

    /// Permanently delete a site's database and its user.
    pub fn site_db_drop(&self, site: &str) -> Result<()> {
        let s = self.settings();
        let db = s
            .sites
            .get(site)
            .and_then(|o| o.database.clone())
            .ok_or_else(|| anyhow!("{site} has no database"))?;
        let version = self
            .running_version(db.engine.kind())
            .ok_or_else(|| anyhow!("start {} first (Databases)", db.engine.label()))?;
        let dir = self
            .layout
            .component_version_dir(db.engine.kind(), &version);
        crate::sitedb::drop(db.engine, &dir, s.db(db.engine).port, &db.name)?;
        crate::secrets::delete(
            &self.layout,
            crate::sitedb::SECRET_SERVICE,
            &crate::sitedb::secret_key(db.engine, &db.name),
        )?;
        if let Some(o) = self.settings.write().unwrap().sites.get_mut(site) {
            o.database = None;
        }
        self.save_settings()?;
        self.changed();
        Ok(())
    }

    // ------------------------------------------------------------- per-site logs

    /// Last lines of a site's log: kind is "php", "error" or "access".
    pub fn site_log(&self, site: &str, kind: &str, lines: usize) -> Result<String> {
        if !matches!(kind, "php" | "error" | "access") {
            bail!("unknown log");
        }
        let domain = self.site(site)?.domain;
        let path = nginx::site_log(&self.layout, &domain, kind);
        let text = match std::fs::read(&path) {
            Ok(t) => t,
            Err(_) => return Ok(String::new()),
        };
        let tail = &text[text.len().saturating_sub(512 * 1024)..];
        let text = String::from_utf8_lossy(tail);
        let all: Vec<&str> = text.lines().collect();
        Ok(all[all.len().saturating_sub(lines)..].join("\n"))
    }

    /// PHP fatal and parse errors logged today, per site name (sites with none are left out).
    pub fn site_error_counts(&self) -> BTreeMap<String, usize> {
        let today = time::OffsetDateTime::now_utc().date();
        let stamp = format!(
            "[{:02}-{}-{}",
            today.day(),
            &format!("{:?}", today.month())[..3],
            today.year()
        );
        let mut out = BTreeMap::new();
        for site in self.sites() {
            let path = nginx::site_log(&self.layout, &site.domain, "php");
            let Ok(text) = std::fs::read(&path) else {
                continue;
            };
            let tail = &text[text.len().saturating_sub(512 * 1024)..];
            let n = String::from_utf8_lossy(tail)
                .lines()
                .filter(|l| {
                    l.starts_with(&stamp)
                        && (l.contains("PHP Fatal error") || l.contains("PHP Parse error"))
                })
                .count();
            if n > 0 {
                out.insert(site.name, n);
            }
        }
        out
    }

    /// Go back to the hosts file (one administrator prompt to remove the rule; the hosts
    /// file is updated again on the next change).
    pub fn disable_dns(&self) -> Result<()> {
        let tld = self.settings().tld;
        crate::dns::set_rule(&tld, false)?;
        self.stop_dns();
        self.settings.write().unwrap().dns_server = false;
        self.save_settings()?;
        self.apply_config()?;
        self.changed();
        Ok(())
    }

    pub fn dns_test(&self) -> Result<String> {
        let s = self.settings();
        if !s.dns_server {
            bail!("Tomahawk's name server is off; sites use the hosts file");
        }
        if self.dns.lock().unwrap().is_none() {
            bail!("the name server isn't running (port 53 may be in use); restart Tomahawk");
        }
        crate::dns::self_test(&s.tld)?;
        Ok(format!(
            "Windows resolves *.{} to this computer through Tomahawk.",
            s.tld
        ))
    }

    pub fn hosts_in_sync(&self) -> bool {
        let s = self.settings();
        if s.dns_server {
            return self.dns.lock().unwrap().is_some();
        }
        let mut domains: Vec<String> = self.sites().iter().map(|x| x.domain.clone()).collect();
        if s.adminer && self.active_version(ComponentKind::Adminer).is_some() {
            domains.push(format!("adminer.{}", s.tld));
        }
        if s.phpmyadmin && self.active_version(ComponentKind::Phpmyadmin).is_some() {
            domains.push(format!("phpmyadmin.{}", s.tld));
        }
        hosts::in_sync(&domains)
    }

    fn plan_php_ports(&self) -> BTreeMap<String, Vec<u16>> {
        let s = self.settings();
        self.pool_plan()
            .into_iter()
            .enumerate()
            .map(|(slot, (key, spec))| {
                let base = s.php_base_port + (slot as u16) * 20;
                (key, (0..spec.workers).map(|i| base + i).collect())
            })
            .collect()
    }

    // ------------------------------------------------------------- services

    fn nginx_dir(&self) -> Option<PathBuf> {
        self.active_version(ComponentKind::Nginx)
            .map(|v| self.layout.component_version_dir(ComponentKind::Nginx, &v))
    }

    pub fn nginx_running(&self) -> bool {
        let mut m = self.monitor.lock().unwrap();
        m.refresh();
        let dir = self.layout.component_dir(ComponentKind::Nginx);
        !m.usage_under(&dir).pids.is_empty()
    }

    fn running_version(&self, kind: ComponentKind) -> Option<String> {
        let installed = self.installed().remove(&kind).unwrap_or_default();
        let mut m = self.monitor.lock().unwrap();
        m.refresh();
        installed.into_iter().find(|v| {
            !m.usage_under(&self.layout.component_version_dir(kind, v))
                .pids
                .is_empty()
        })
    }

    fn start_php_pools(&self) -> Result<()> {
        let wanted = self.pool_plan();
        let s = self.settings();
        let mut pools = self.php.lock().unwrap();
        // Stop pools that are no longer needed or whose options changed.
        let stale: Vec<String> = pools
            .iter()
            .filter(|(k, p)| wanted.get(*k) != Some(&p.spec))
            .map(|(k, _)| k.clone())
            .collect();
        for k in stale {
            if let Some(mut p) = pools.remove(&k) {
                for w in p.workers.iter_mut() {
                    let _ = w.child.kill();
                    let _ = w.child.wait();
                }
            }
        }
        let mut used: HashSet<u16> = pools
            .values()
            .flat_map(|p| p.workers.iter().map(|w| w.port))
            .collect();
        for (key, spec) in &wanted {
            if pools.contains_key(key) {
                continue;
            }
            let n = spec.workers.max(1);
            // First block of free ports (in steps of 20) not used by another pool.
            let mut base = s.php_base_port;
            while (0..n).any(|i| used.contains(&(base + i)) || crate::util::port_in_use(base + i)) {
                base += 20;
                if base > 65000 {
                    bail!("no free ports for PHP workers");
                }
            }
            let mut workers = Vec::new();
            for i in 0..n {
                let port = base + i;
                used.insert(port);
                workers.push(PhpWorker {
                    port,
                    child: services::php_worker_start(
                        &self.layout,
                        &spec.version,
                        port,
                        &spec.ini_args,
                    )?,
                });
            }
            pools.insert(
                key.clone(),
                Pool {
                    spec: spec.clone(),
                    workers,
                },
            );
        }
        self.desired.lock().unwrap().php = wanted.keys().cloned().collect();
        Ok(())
    }

    fn stop_php_pools(&self) {
        self.desired.lock().unwrap().php.clear();
        let mut pools = self.php.lock().unwrap();
        for p in pools.values_mut() {
            for w in p.workers.iter_mut() {
                let _ = w.child.kill();
                let _ = w.child.wait();
            }
        }
        pools.clear();
    }

    fn kill_untracked_php(&self) -> usize {
        let dir = self.layout.component_dir(ComponentKind::Php);
        self.monitor
            .lock()
            .unwrap()
            .kill_named_under(&dir, "php-cgi")
    }

    /// Restart php-cgi workers that exit (crash, or a fatal error in a request).
    fn spawn_watchdog(engine: Weak<Engine>) {
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            let Some(e) = engine.upgrade() else { break };
            let desired = e.desired.lock().unwrap().php.clone();
            let mut restarted = 0;
            {
                let mut pools = e.php.lock().unwrap();
                for (k, p) in pools.iter_mut() {
                    if !desired.contains(k) {
                        continue;
                    }
                    for w in p.workers.iter_mut() {
                        if matches!(w.child.try_wait(), Ok(Some(_))) {
                            if let Ok(c) = services::php_worker_start(
                                &e.layout,
                                &p.spec.version,
                                w.port,
                                &p.spec.ini_args,
                            ) {
                                w.child = c;
                                restarted += 1;
                            }
                        }
                    }
                }
            }
            if restarted > 0 {
                e.emit(
                    "log",
                    json!({ "message": format!("Restarted {restarted} PHP worker(s)") }),
                );
            }
            e.supervise_bots();
            if e.ts_pending
                .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                let e2 = e.clone();
                std::thread::spawn(move || e2.ts_sync());
            }
        });
    }

    pub fn start(&self, id: &str) -> Result<()> {
        let _guard = self.ops.lock().unwrap();
        let result = self.start_inner(id);
        self.changed();
        result
    }

    fn start_inner(&self, id: &str) -> Result<()> {
        match id {
            "nginx" | "web" => {
                let dir = self
                    .nginx_dir()
                    .ok_or_else(|| anyhow!("install Nginx first (Components)"))?;
                self.start_php_pools()?;
                self.apply_config()?;
                if !self.nginx_running() {
                    services::nginx_start(&self.layout, &self.settings(), &dir)?;
                }
                self.ts_pending
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }
            other => {
                let engine = db_from_id(other).ok_or_else(|| anyhow!("unknown service {other}"))?;
                let version = self
                    .active_version(engine.kind())
                    .ok_or_else(|| anyhow!("install {} first (Components)", engine.label()))?;
                if self.running_version(engine.kind()).is_some() {
                    return Ok(());
                }
                let port = self.settings().db(engine).port;
                services::db_start(&self.layout, engine, &version, port)
            }
        }
    }

    pub fn stop(&self, id: &str) -> Result<()> {
        let _guard = self.ops.lock().unwrap();
        let result = self.stop_inner(id);
        self.changed();
        result
    }

    fn stop_inner(&self, id: &str) -> Result<()> {
        match id {
            "nginx" | "web" => {
                if let Some(dir) = self.nginx_dir() {
                    services::nginx_stop(&self.layout, &dir)?;
                }
                self.stop_php_pools();
                std::thread::sleep(Duration::from_millis(600));
                let all = self.layout.component_dir(ComponentKind::Nginx);
                let mut m = self.monitor.lock().unwrap();
                m.kill_under(&all);
                Ok(())
            }
            other => {
                let engine = db_from_id(other).ok_or_else(|| anyhow!("unknown service {other}"))?;
                let Some(version) = self.running_version(engine.kind()) else {
                    return Ok(());
                };
                let port = self.settings().db(engine).port;
                services::db_stop(&self.layout, engine, &version, port)?;
                // Give it time to shut down cleanly before forcing.
                let dir = self.layout.component_version_dir(engine.kind(), &version);
                for _ in 0..40 {
                    std::thread::sleep(Duration::from_millis(250));
                    let mut m = self.monitor.lock().unwrap();
                    m.refresh();
                    if m.usage_under(&dir).pids.is_empty() {
                        return Ok(());
                    }
                }
                self.monitor.lock().unwrap().kill_under(&dir);
                Ok(())
            }
        }
    }

    /// Before the app is replaced by an update: remember which bots were running and stop
    /// the processes that belong to the app. Nginx and the databases keep running.
    pub fn prepare_for_update(&self) -> Result<()> {
        let running: Vec<String> = self.bots.lock().unwrap().keys().cloned().collect();
        let servers = self.craft.running_ids();
        std::fs::create_dir_all(self.layout.tmp())?;
        std::fs::write(
            self.layout.tmp().join("resume.json"),
            json!({ "bots": running, "craft": servers }).to_string(),
        )?;
        // Minecraft servers save their worlds as they stop.
        self.craft.stop_all_wait(Duration::from_secs(60));
        for id in &running {
            let _ = self.bot_stop(id);
        }
        self.stop_php_pools();
        Ok(())
    }

    pub fn restart(&self, id: &str) -> Result<()> {
        self.stop(id)?;
        self.start(id)
    }

    /// Start the web server and every enabled database. Errors are collected so one
    /// failure doesn't block the rest.
    pub fn start_all(&self) -> Result<()> {
        let mut errors = Vec::new();
        if let Err(e) = self.start("nginx") {
            errors.push(format!("Web server: {e:#}"));
        }
        let s = self.settings();
        for engine in DbEngine::ALL {
            if s.db(engine).enabled && self.active_version(engine.kind()).is_some() {
                if let Err(e) = self.start(engine.id()) {
                    errors.push(format!("{}: {e:#}", engine.label()));
                }
            }
        }
        for (id, b) in &s.bots {
            if b.auto_start {
                if let Err(e) = self.bot_start(id) {
                    errors.push(format!("Bot {id}: {e:#}"));
                }
            }
        }
        if s.tomacraft {
            for (id, srv) in self.craft.servers() {
                if srv.auto_start {
                    if let Err(e) = self.craft.start(&id) {
                        errors.push(format!("{}: {e:#}", srv.name));
                    }
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            bail!("{}", errors.join("\n"))
        }
    }

    pub fn stop_all(&self) -> Result<()> {
        let mut errors = Vec::new();
        // Minecraft servers first: each saves its world as it stops.
        self.craft.stop_all_wait(Duration::from_secs(60));
        let running: Vec<String> = self.bots.lock().unwrap().keys().cloned().collect();
        for id in running {
            let _ = self.bot_stop(&id);
        }
        for id in ["nginx", "postgres", "mariadb", "mysql"] {
            if let Err(e) = self.stop(id) {
                errors.push(format!("{id}: {e:#}"));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            bail!("{}", errors.join("\n"))
        }
    }

    // ------------------------------------------------------------- overview

    pub fn overview(&self) -> Overview {
        let settings = self.settings();
        let installed = self.installed();
        let mut monitor = self.monitor.lock().unwrap();
        monitor.refresh();
        let mut services = Vec::new();

        // Web server = nginx (+ PHP pools listed separately).
        let nginx_v = self.active_version(ComponentKind::Nginx);
        let nginx_use = monitor.usage_under(&self.layout.component_dir(ComponentKind::Nginx));
        services.push(ServiceStatus {
            id: "nginx".into(),
            group: "web",
            label: "Nginx".into(),
            version: nginx_v.clone(),
            installed: nginx_v.is_some(),
            running: !nginx_use.pids.is_empty(),
            enabled: true,
            ports: if settings.https_default {
                vec![settings.http_port, settings.https_port]
            } else {
                vec![settings.http_port]
            },
            cpu: nginx_use.cpu,
            memory: nginx_use.memory,
            processes: nginx_use.pids.len(),
            hint: Some(format!("Sites at *.{}", settings.tld)),
        });

        let plan = self.cached_pool_plan();
        let pools = self.php.lock().unwrap();
        let default_php = self.active_version(ComponentKind::Php);
        let mut php_rows: Vec<(String, PoolSpec, bool)> = installed
            .get(&ComponentKind::Php)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|v| {
                let used = plan.contains_key(&v);
                (
                    v.clone(),
                    PoolSpec {
                        version: v,
                        site: None,
                        ini_args: vec![],
                        workers: 0,
                    },
                    used,
                )
            })
            .collect();
        php_rows.extend(
            plan.iter()
                .filter(|(_, sp)| sp.site.is_some())
                .map(|(k, sp)| (k.clone(), sp.clone(), true)),
        );
        for (key, spec, in_use) in php_rows {
            let pool = pools.get(&key);
            let pids: Vec<u32> = pool
                .map(|p| p.workers.iter().map(|w| w.child.id()).collect())
                .unwrap_or_default();
            let u = monitor.usage_of(&pids);
            let v = &spec.version;
            let (label, hint) = match &spec.site {
                Some(site) => (
                    format!("PHP {} · {site}", crate::util::minor_of(v)),
                    format!(
                        "Own workers for {site}: its .htaccess sets {}",
                        spec.ini_args
                            .iter()
                            .map(|(k, _)| k.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ),
                None => (
                    format!("PHP {}", crate::util::minor_of(v)),
                    if default_php.as_deref() == Some(v.as_str()) {
                        "Default PHP · runs with the web server".into()
                    } else if in_use {
                        "Used by some sites · runs with the web server".into()
                    } else {
                        "Not used by any site".into()
                    },
                ),
            };
            services.push(ServiceStatus {
                id: format!("php:{key}"),
                group: "php",
                label,
                version: Some(v.clone()),
                installed: true,
                running: !u.pids.is_empty(),
                enabled: in_use,
                ports: pool
                    .map(|p| p.workers.iter().map(|w| w.port).collect())
                    .unwrap_or_default(),
                cpu: u.cpu,
                memory: u.memory,
                processes: u.pids.len(),
                hint: Some(hint),
            });
        }
        drop(pools);

        for engine in DbEngine::ALL {
            let cfg = settings.db(engine);
            let kind = engine.kind();
            let versions = installed.get(&kind).cloned().unwrap_or_default();
            let running_v = versions
                .iter()
                .find(|v| {
                    !monitor
                        .usage_under(&self.layout.component_version_dir(kind, v))
                        .pids
                        .is_empty()
                })
                .cloned();
            let shown = running_v.clone().or_else(|| self.active_version(kind));
            let u = shown
                .as_ref()
                .map(|v| monitor.usage_under(&self.layout.component_version_dir(kind, v)))
                .unwrap_or_default();
            services.push(ServiceStatus {
                id: engine.id().into(),
                group: "db",
                label: if engine == settings.primary_db {
                    format!("{} · primary", engine.label())
                } else {
                    engine.label().to_string()
                },
                version: shown,
                installed: !versions.is_empty(),
                running: running_v.is_some(),
                enabled: cfg.enabled,
                ports: vec![cfg.port],
                cpu: u.cpu,
                memory: u.memory,
                processes: u.pids.len(),
                hint: Some(services::db_connection_hint(engine, cfg.port)),
            });
        }

        // TomaCord bots.
        {
            let procs = self.bots.lock().unwrap();
            for (id, entry) in &settings.bots {
                let u = procs
                    .get(id)
                    .map(|p| monitor.usage_tree(p.child.id()))
                    .unwrap_or_default();
                services.push(ServiceStatus {
                    id: format!("bot:{id}"),
                    group: "bot",
                    label: id.clone(),
                    version: None,
                    installed: true,
                    running: procs.contains_key(id),
                    enabled: entry.auto_start,
                    ports: vec![],
                    cpu: u.cpu,
                    memory: u.memory,
                    processes: u.pids.len(),
                    hint: Some(match entry.kind {
                        bots::BotKind::Tomacord => "TomaCord bot".into(),
                        bots::BotKind::Project => "Node.js bot project".into(),
                    }),
                });
            }
        }

        // TomaCraft servers.
        if settings.tomacraft {
            for info in self.craft.list() {
                let u = info.pid.map(|p| monitor.usage_tree(p)).unwrap_or_default();
                services.push(ServiceStatus {
                    id: format!("craft:{}", info.id),
                    group: "craft",
                    label: info.name.clone(),
                    version: Some(
                        format!("{} {}", info.loader_label, info.mc_version)
                            .trim()
                            .to_string(),
                    ),
                    installed: true,
                    running: info.pid.is_some(),
                    enabled: info.auto_start,
                    ports: vec![info.port],
                    cpu: u.cpu,
                    memory: u.memory,
                    processes: u.pids.len(),
                    hint: Some(match info.state {
                        "running" => match info.players.len() {
                            0 => "Minecraft server · nobody online".to_string(),
                            1 => "Minecraft server · 1 player online".to_string(),
                            n => format!("Minecraft server · {n} players online"),
                        },
                        "starting" => "Minecraft server · starting…".into(),
                        "stopping" => "Minecraft server · stopping…".into(),
                        _ => info.job.unwrap_or_else(|| "Minecraft server".into()),
                    }),
                });
            }
        }

        let me = monitor.usage_of(&[std::process::id()]);
        let system = monitor.system();
        drop(monitor);

        // Disk usage (measured in the background, so early values may be missing).
        let mut disk = Vec::new();
        for kind in ComponentKind::ALL {
            let dir = self.layout.component_dir(kind);
            if dir.exists() {
                disk.push(DiskItem {
                    label: kind.label().into(),
                    group: "components",
                    bytes: self.disk.size(&dir),
                });
            }
        }
        for engine in DbEngine::ALL {
            let dir = self.layout.data().join(engine.id());
            if dir.exists() {
                disk.push(DiskItem {
                    label: format!("{} data", engine.label()),
                    group: "databases",
                    bytes: self.disk.size(&dir),
                });
            }
        }
        for site in self.sites() {
            disk.push(DiskItem {
                label: site.name.clone(),
                group: "sites",
                bytes: self.disk.size(&site.path),
            });
        }
        disk.push(DiskItem {
            label: "Logs".into(),
            group: "other",
            bytes: self.disk.size(&self.layout.logs()),
        });

        let mut needs = Vec::new();
        if nginx_v.is_none() {
            needs.push("nginx");
        }
        if installed
            .get(&ComponentKind::Php)
            .is_none_or(|v| v.is_empty())
        {
            needs.push("php");
        }
        if self.active_version(settings.primary_db.kind()).is_none() {
            needs.push("database");
        }

        Overview {
            root: self.layout.root.clone(),
            services,
            system,
            tomahawk_cpu: me.cpu,
            tomahawk_memory: me.memory,
            disk,
            needs_setup: needs,
            hosts_in_sync: self.hosts_in_sync(),
            ca_trusted: settings.ca_trusted,
        }
    }

    // ------------------------------------------------------------- misc

    pub fn trust_ca(&self) -> Result<()> {
        tls::ensure_ca(&self.layout)?;
        tls::trust_ca(&self.layout)?;
        let _ = install::ensure_ca_bundle(&self.layout);
        self.settings.write().unwrap().ca_trusted = true;
        self.save_settings()?;
        self.changed();
        Ok(())
    }

    pub fn sync_hosts(&self) -> Result<()> {
        self.apply_config()?;
        if !self.hosts_in_sync() {
            bail!("the hosts file is still out of date");
        }
        self.changed();
        Ok(())
    }

    pub fn reset_php_ini(&self, version: &str) -> Result<PathBuf> {
        let p = php::ensure_ini(&self.layout, version, true)?;
        if self.php.lock().unwrap().contains_key(version) {
            self.stop_php_pools();
            self.start_php_pools()?;
        }
        Ok(p)
    }

    pub fn php_ini_path(&self, version: &str) -> Result<PathBuf> {
        php::ensure_ini(&self.layout, version, false)
    }

    fn shim_targets(&self) -> ShimTargets {
        ShimTargets {
            php: self.active_version(ComponentKind::Php),
            node: self.active_version(ComponentKind::Node),
            composer: self.active_version(ComponentKind::Composer),
            git: self.active_version(ComponentKind::Git),
        }
    }

    fn refresh_shims(&self) -> Result<()> {
        shims::write_all(&self.layout, &self.shim_targets())
    }

    pub fn open_terminal(&self, site: Option<&str>) -> Result<()> {
        let (dir, php, title) = match site {
            Some(name) => {
                let s = self.site(name)?;
                (
                    s.path.clone(),
                    s.php.clone(),
                    format!("Tomahawk · {}", s.domain),
                )
            }
            None => (
                self.settings().www_dir,
                self.active_version(ComponentKind::Php),
                "Tomahawk".to_string(),
            ),
        };
        let targets = self.shim_targets();
        let dirs = shims::terminal_path_dirs(&self.layout, php.as_deref(), &targets);
        let ini = php.as_deref().map(|v| php::ini_path(&self.layout, v));
        shims::open_terminal(&dir, &dirs, ini.as_deref(), &title)
    }

    /// Last `lines` lines of a log file in `logs\`.
    pub fn log_tail(&self, name: &str, lines: usize) -> Result<String> {
        if name.contains(['/', '\\']) || name.contains("..") {
            bail!("invalid log name");
        }
        let path = self.layout.logs().join(name);
        let text = std::fs::read(&path).with_context(|| format!("{name} has no entries yet"))?;
        let text = String::from_utf8_lossy(&text);
        let all: Vec<&str> = text.lines().collect();
        Ok(all[all.len().saturating_sub(lines)..].join("\n"))
    }

    pub fn log_files(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.layout.logs())
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        v.sort();
        v
    }
}

/// A bot as shown in the TomaCord screen.
#[derive(Debug, Clone, Serialize)]
pub struct BotInfo {
    pub id: String,
    pub name: String,
    pub kind: bots::BotKind,
    pub path: PathBuf,
    pub running: bool,
    /// stopped, starting, connected, error, no_token
    pub state: String,
    pub detail: String,
    pub has_token: bool,
    pub auto_start: bool,
    pub token_env: Option<String>,
    pub start_command: Option<String>,
    pub detected_start: Option<String>,
    pub commands: usize,
    pub functions: usize,
}

impl Engine {
    fn node_dir(&self) -> Result<PathBuf> {
        self.active_version(ComponentKind::Node)
            .map(|v| self.layout.component_version_dir(ComponentKind::Node, &v))
            .ok_or_else(|| anyhow!("install Node.js from Components to run bots"))
    }

    pub fn bot_entry(&self, id: &str) -> Result<bots::BotEntry> {
        self.settings
            .read()
            .unwrap()
            .bots
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("bot \"{id}\" not found"))
    }

    pub fn bots(&self) -> Vec<BotInfo> {
        let settings = self.settings();
        let running: HashSet<String> = self.bots.lock().unwrap().keys().cloned().collect();
        let problems = self.bot_problems.lock().unwrap().clone();
        settings
            .bots
            .iter()
            .map(|(id, e)| {
                let manifest = if e.kind == bots::BotKind::Tomacord {
                    bots::load_manifest(&e.path).ok()
                } else {
                    None
                };
                let has_token = bots::get_token(&self.layout, id).is_some();
                let is_running = running.contains(id);
                let (state, detail) = if !has_token {
                    (
                        "no_token".to_string(),
                        "Add the bot's token to start it".to_string(),
                    )
                } else if let Some(p) = problems.get(id) {
                    ("error".to_string(), p.clone())
                } else if is_running {
                    match bots::last_status(&self.layout, id) {
                        Some((s, d)) if s == "connected" || s == "starting" => (s, d),
                        Some((s, d)) if s == "error" => (s, d),
                        _ => ("running".to_string(), String::new()),
                    }
                } else {
                    ("stopped".to_string(), String::new())
                };
                BotInfo {
                    id: id.clone(),
                    name: manifest
                        .as_ref()
                        .map(|m| m.name.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| id.clone()),
                    kind: e.kind,
                    path: e.path.clone(),
                    running: is_running,
                    state,
                    detail,
                    has_token,
                    auto_start: e.auto_start,
                    token_env: e.token_env.clone(),
                    start_command: e.start_command.clone(),
                    detected_start: (e.kind == bots::BotKind::Project)
                        .then(|| bots::detect_start(&e.path).ok())
                        .flatten(),
                    commands: manifest.as_ref().map_or(0, |m| m.commands.len()),
                    functions: manifest.as_ref().map_or(0, |m| m.functions.len()),
                }
            })
            .collect()
    }

    fn new_bot_id(&self, wanted: &str) -> Result<String> {
        let taken: HashSet<String> = self.settings.read().unwrap().bots.keys().cloned().collect();
        bots::unique_id(&self.layout, wanted, &|id| taken.contains(id))
    }

    fn register_bot(&self, id: &str, entry: bots::BotEntry) -> Result<()> {
        self.settings
            .write()
            .unwrap()
            .bots
            .insert(id.to_string(), entry);
        self.save_settings()?;
        self.changed();
        Ok(())
    }

    pub fn bot_create(&self, name: &str) -> Result<String> {
        let id = self.new_bot_id(name)?;
        let dir = bots::bots_dir(&self.layout).join(&id);
        let mut m = bots::Manifest::starter(name.trim());
        m.validate()?;
        bots::save_manifest(&dir, &m)?;
        self.register_bot(
            &id,
            bots::BotEntry {
                path: dir,
                kind: bots::BotKind::Tomacord,
                ..Default::default()
            },
        )?;
        Ok(id)
    }

    /// Register an existing folder in place (a TomaCord bot if it has tomacord.json, else a Node project).
    pub fn bot_import_folder(&self, path: &Path, name: Option<&str>) -> Result<String> {
        if !path.is_dir() {
            bail!("{} is not a folder", path.display());
        }
        if self.settings().bots.values().any(|b| b.path == path) {
            bail!("this folder is already in TomaCord");
        }
        let kind = if bots::manifest_path(path).exists() {
            bots::load_manifest(path).context("tomacord.json is not valid")?;
            bots::BotKind::Tomacord
        } else if path.join("package.json").exists() || bots::detect_start(path).is_ok() {
            bots::BotKind::Project
        } else {
            bail!(
                "this folder doesn't look like a bot (no tomacord.json, package.json or index.js)"
            );
        };
        let fallback = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "bot".into());
        let id = self.new_bot_id(name.filter(|n| !n.trim().is_empty()).unwrap_or(&fallback))?;
        let token_env = (kind == bots::BotKind::Project)
            .then(|| guess_token_env(path))
            .flatten();
        self.register_bot(
            &id,
            bots::BotEntry {
                path: path.to_path_buf(),
                kind,
                token_env,
                ..Default::default()
            },
        )?;
        Ok(id)
    }

    pub fn bot_import_git(
        &self,
        url: &str,
        branch: Option<&str>,
        name: Option<&str>,
    ) -> Result<String> {
        let fallback = url
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .rsplit(['/', ':'])
            .next()
            .unwrap_or("bot")
            .to_string();
        let id = self.new_bot_id(name.filter(|n| !n.trim().is_empty()).unwrap_or(&fallback))?;
        let dir = bots::bots_dir(&self.layout).join(&id);
        std::fs::create_dir_all(bots::bots_dir(&self.layout))?;
        self.git()?
            .clone(url.trim(), &dir, branch)
            .context("git clone failed")?;
        match self.bot_import_folder(&dir, Some(&id)) {
            Ok(id) => Ok(id),
            Err(e) => {
                let _ = trash::delete(&dir);
                Err(e)
            }
        }
    }

    pub fn bot_import_file(&self, file: &Path) -> Result<String> {
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "bot".into());
        let id = self.new_bot_id(&stem)?;
        let dir = bots::bots_dir(&self.layout).join(&id);
        let mut m = bots::import_file(file, &dir)?;
        if let Err(e) = m.validate() {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e.context("the imported bot has invalid commands"));
        }
        self.register_bot(
            &id,
            bots::BotEntry {
                path: dir,
                kind: bots::BotKind::Tomacord,
                ..Default::default()
            },
        )?;
        Ok(id)
    }

    pub fn bot_export(&self, id: &str, dest: &Path) -> Result<()> {
        let e = self.bot_entry(id)?;
        if e.kind != bots::BotKind::Tomacord {
            bail!("only TomaCord bots can be exported; share project bots with Git");
        }
        bots::export(&e.path, dest)
    }

    /// Remove a bot from TomaCord. Its token is deleted; files are moved to the
    /// Recycle Bin only for bots stored in Tomahawk's own bots folder.
    pub fn bot_remove(&self, id: &str, delete_files: bool) -> Result<()> {
        let e = self.bot_entry(id)?;
        let _ = self.bot_stop(id);
        bots::delete_token(&self.layout, id)?;
        if delete_files && e.path.starts_with(bots::bots_dir(&self.layout)) && e.path.exists() {
            trash::delete(&e.path).context("moving the bot to the Recycle Bin")?;
        }
        self.settings.write().unwrap().bots.remove(id);
        self.bot_problems.lock().unwrap().remove(id);
        self.save_settings()?;
        self.changed();
        Ok(())
    }

    pub fn bot_update(
        &self,
        id: &str,
        auto_start: bool,
        token_env: Option<String>,
        start_command: Option<String>,
    ) -> Result<()> {
        let clean = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let token_env = clean(token_env);
        if let Some(v) = &token_env {
            if !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                bail!("environment variable names use letters, digits and _");
            }
        }
        {
            let mut s = self.settings.write().unwrap();
            let e = s
                .bots
                .get_mut(id)
                .ok_or_else(|| anyhow!("bot \"{id}\" not found"))?;
            e.auto_start = auto_start;
            e.token_env = token_env;
            e.start_command = clean(start_command);
        }
        self.save_settings()?;
        self.changed();
        Ok(())
    }

    pub fn bot_manifest(&self, id: &str) -> Result<bots::Manifest> {
        bots::load_manifest(&self.bot_entry(id)?.path)
    }

    /// Save commands/functions; restarts the bot if it is running so changes apply.
    pub fn bot_save_manifest(&self, id: &str, mut m: bots::Manifest) -> Result<bots::Manifest> {
        let e = self.bot_entry(id)?;
        m.validate()?;
        bots::save_manifest(&e.path, &m)?;
        self.restart_bot_if_running(id)?;
        self.changed();
        Ok(m)
    }

    fn code_file(&self, id: &str, group: &str, name: &str) -> Result<PathBuf> {
        if !matches!(group, "commands" | "functions") {
            bail!("unknown code group");
        }
        let clean: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if clean.is_empty() || clean != name {
            bail!("invalid name");
        }
        Ok(bots::code_path(&self.bot_entry(id)?.path, group, &clean))
    }

    pub fn bot_code(&self, id: &str, group: &str, name: &str) -> Result<String> {
        let p = self.code_file(id, group, name)?;
        std::fs::read_to_string(&p)
            .with_context(|| format!("{} doesn't exist yet; save the bot first", p.display()))
    }

    pub fn bot_save_code(&self, id: &str, group: &str, name: &str, code: &str) -> Result<()> {
        let p = self.code_file(id, group, name)?;
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(&p, code)?;
        self.restart_bot_if_running(id)
    }

    fn restart_bot_if_running(&self, id: &str) -> Result<()> {
        if self.bots.lock().unwrap().contains_key(id) {
            self.bot_stop(id)?;
            self.bot_start(id)?;
        }
        Ok(())
    }

    /// Check the token with Discord, then store it in Windows Credential Manager.
    pub fn bot_set_token(&self, id: &str, token: &str) -> Result<bots::Identity> {
        self.bot_entry(id)?;
        let token = token.trim().trim_start_matches("Bot ").trim();
        if token.len() < 50 || token.contains(char::is_whitespace) {
            bail!("that doesn't look like a bot token; copy it from the Developer Portal → Bot → Reset Token");
        }
        let identity = bots::identity(token)?;
        bots::set_token(&self.layout, id, token)?;
        self.bot_problems.lock().unwrap().remove(id);
        self.restart_bot_if_running(id)?;
        self.changed();
        Ok(identity)
    }

    pub fn bot_clear_token(&self, id: &str) -> Result<()> {
        let _ = self.bot_stop(id);
        bots::delete_token(&self.layout, id)?;
        self.changed();
        Ok(())
    }

    fn token(&self, id: &str) -> Result<String> {
        bots::get_token(&self.layout, id).ok_or_else(|| anyhow!("add this bot's token first"))
    }

    pub fn bot_identity(&self, id: &str) -> Result<bots::Identity> {
        bots::identity(&self.token(id)?)
    }

    pub fn bot_set_identity(
        &self,
        id: &str,
        username: Option<&str>,
        avatar: Option<&Path>,
    ) -> Result<bots::Identity> {
        let i = bots::set_identity(&self.token(id)?, username, avatar)?;
        self.changed();
        Ok(i)
    }

    pub fn bot_start(&self, id: &str) -> Result<()> {
        let entry = self.bot_entry(id)?;
        if self.bots.lock().unwrap().contains_key(id) {
            return Ok(());
        }
        let token = self.token(id)?;
        let node = self.node_dir()?;
        self.bot_problems.lock().unwrap().remove(id);
        let child = bots::spawn(&self.layout, id, &entry, &node, &token, &self.bot_env(id))?;
        let mut procs = self.bots.lock().unwrap();
        if procs.contains_key(id) {
            let mut c = child;
            bots::kill_tree(&mut c);
        } else {
            procs.insert(
                id.to_string(),
                bots::BotProc {
                    child,
                    started: std::time::Instant::now(),
                    crashes: vec![],
                },
            );
        }
        drop(procs);
        self.changed();
        Ok(())
    }

    pub fn bot_stop(&self, id: &str) -> Result<()> {
        let proc = self.bots.lock().unwrap().remove(id);
        if let Some(mut p) = proc {
            bots::kill_tree(&mut p.child);
            bots::log_line(&self.layout, id, "Stopped");
        }
        self.changed();
        Ok(())
    }

    pub fn bot_restart(&self, id: &str) -> Result<()> {
        self.bot_stop(id)?;
        self.bot_start(id)
    }

    /// Restart bots that exit unexpectedly; give up on configuration errors
    /// (exit 78) or after 5 crashes in 2 minutes.
    fn supervise_bots(&self) {
        let mut exited = Vec::new();
        {
            let mut procs = self.bots.lock().unwrap();
            for (id, p) in procs.iter_mut() {
                if let Ok(Some(status)) = p.child.try_wait() {
                    exited.push((id.clone(), status.code(), p.crashes.clone()));
                }
            }
            for (id, _, _) in &exited {
                procs.remove(id);
            }
        }
        for (id, code, mut crashes) in exited {
            let reason = if code == Some(bots::EXIT_CONFIG_ERROR) {
                Some(
                    bots::last_status(&self.layout, &id)
                        .map(|(_, d)| d)
                        .unwrap_or_else(|| "configuration problem".into()),
                )
            } else {
                crashes.retain(|t| t.elapsed() < Duration::from_secs(120));
                crashes.push(std::time::Instant::now());
                (crashes.len() >= 5)
                    .then(|| "crashed 5 times in 2 minutes; see the log".to_string())
            };
            if let Some(reason) = reason {
                bots::log_line(&self.layout, &id, &format!("Not restarting: {reason}"));
                self.bot_problems
                    .lock()
                    .unwrap()
                    .insert(id.clone(), reason.clone());
                self.emit(
                    "log",
                    json!({ "message": format!("Bot {id} stopped: {reason}") }),
                );
                self.changed();
                continue;
            }
            bots::log_line(
                &self.layout,
                &id,
                &format!(
                    "Exited ({}); restarting",
                    code.map(|c| c.to_string()).unwrap_or("signal".into())
                ),
            );
            let restarted = self.bot_entry(&id).and_then(|entry| {
                let child = bots::spawn(
                    &self.layout,
                    &id,
                    &entry,
                    &self.node_dir()?,
                    &self.token(&id)?,
                    &self.bot_env(&id),
                )?;
                self.bots.lock().unwrap().insert(
                    id.clone(),
                    bots::BotProc {
                        child,
                        started: std::time::Instant::now(),
                        crashes,
                    },
                );
                Ok(())
            });
            if let Err(e) = restarted {
                self.bot_problems
                    .lock()
                    .unwrap()
                    .insert(id.clone(), format!("{e:#}"));
            }
            self.changed();
        }
    }
}

/// Guess which environment variable a project bot reads its token from.
fn guess_token_env(dir: &Path) -> Option<String> {
    let mut text = String::new();
    for f in [".env.example", ".env.sample", "config.example.json"] {
        text.push_str(&std::fs::read_to_string(dir.join(f)).unwrap_or_default());
    }
    for e in walkdir::WalkDir::new(dir)
        .max_depth(3)
        .into_iter()
        .filter_entry(|e| e.file_name() != "node_modules" && e.file_name() != ".git")
        .filter_map(Result::ok)
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x == "js" || x == "ts" || x == "mjs" || x == "cjs")
        })
        .take(200)
    {
        text.push_str(&std::fs::read_to_string(e.path()).unwrap_or_default());
    }
    [
        "DISCORD_TOKEN",
        "BOT_TOKEN",
        "DISCORD_BOT_TOKEN",
        "TOKEN",
        "CLIENT_TOKEN",
    ]
    .into_iter()
    .find(|v| text.contains(&format!("process.env.{v}")) || text.contains(&format!("{v}=")))
    .filter(|v| *v != "DISCORD_TOKEN") // always set anyway
    .map(str::to_string)
}

/// php.ini names/values passed on the php-cgi command line: no line breaks or quotes.
fn php_ini_safe(s: &str) -> bool {
    !s.is_empty() && !s.contains(['\n', '\r', '"', '\0'])
}

fn db_from_id(id: &str) -> Option<DbEngine> {
    DbEngine::ALL.into_iter().find(|e| e.id() == id)
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Ok(mut pools) = self.php.lock() {
            for p in pools.values_mut() {
                for w in p.workers.iter_mut() {
                    let _ = w.child.kill();
                }
            }
        }
    }
}

/// Check and tidy path-mode host names (lowercase, no duplicates).
fn clean_path_hosts(
    hosts: &[crate::settings::PathHost],
    tld: &str,
) -> Result<Vec<crate::settings::PathHost>> {
    let mut out: Vec<crate::settings::PathHost> = Vec::new();
    for h in hosts {
        let name = h.hostname.trim().trim_end_matches('.').to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        let ok = name.len() <= 253
            && name.split('.').all(|l| {
                !l.is_empty()
                    && l.len() <= 63
                    && !l.starts_with('-')
                    && !l.ends_with('-')
                    && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            });
        if !ok {
            bail!("“{}” isn't a valid host name", h.hostname.trim());
        }
        if name == "localhost" || name.ends_with(&format!(".{tld}")) {
            bail!("{name} is already used by Tomahawk; pick another name for path mode");
        }
        if out.iter().any(|o| o.hostname == name) {
            continue;
        }
        out.push(crate::settings::PathHost {
            hostname: name,
            behind_https_proxy: h.behind_https_proxy,
        });
    }
    Ok(out)
}

// ------------------------------------------------------------------ TomaCraft

impl Engine {
    pub fn craft(&self) -> &Arc<craft::Craft> {
        &self.craft
    }

    /// Turn the TomaCraft screen on or off (servers are left as they are).
    pub fn set_tomacraft(&self, on: bool) -> Result<()> {
        let mut s = self.settings();
        s.tomacraft = on;
        s.save(&self.layout.settings_file())?;
        *self.settings.write().unwrap() = s;
        self.changed();
        Ok(())
    }

    /// Servers with their CPU and memory use.
    pub fn craft_servers(&self) -> Vec<craft::ServerInfo> {
        let mut list = self.craft.list();
        let mut monitor = self.monitor.lock().unwrap();
        monitor.refresh();
        for s in &mut list {
            if let Some(pid) = s.pid {
                let u = monitor.usage_tree(pid);
                s.cpu = Some(u.cpu);
                s.memory_used = Some(u.memory);
            }
        }
        list
    }

    /// Environment for a bot: the Minecraft servers it relays.
    fn bot_env(&self, id: &str) -> Vec<(String, String)> {
        let bridges = craft::bridge::for_bot(&self.craft, id);
        if bridges.is_empty() {
            vec![]
        } else {
            vec![(
                "TOMACRAFT_BRIDGES".to_string(),
                Value::Array(bridges).to_string(),
            )]
        }
    }

    /// Relay a server to a Discord channel through a TomaCord bot (None turns it off).
    /// Bots that are running are restarted so they pick up the change.
    pub fn craft_set_bridge(&self, id: &str, bridge: Option<craft::Bridge>) -> Result<()> {
        let old = self.craft.server(id)?.bridge.map(|b| b.bot);
        let bridge = match bridge {
            Some(mut b) => {
                b.channel_id = b.channel_id.trim().to_string();
                let entry = self.bot_entry(&b.bot)?;
                if entry.kind != bots::BotKind::Tomacord {
                    bail!("only TomaCord-built bots can relay Minecraft (not Node.js projects)");
                }
                if !(17..=20).contains(&b.channel_id.len())
                    || !b.channel_id.chars().all(|c| c.is_ascii_digit())
                {
                    bail!("paste the channel's ID (right-click the channel → Copy Channel ID; turn on Developer Mode in Discord's Advanced settings)");
                }
                if !b.chat && !b.events {
                    bail!("pick chat, events or both");
                }
                Some(b)
            }
            None => None,
        };
        let new = bridge.as_ref().map(|b| b.bot.clone());
        self.craft.set_bridge(id, bridge)?;
        let running: HashSet<String> = self.bots.lock().unwrap().keys().cloned().collect();
        for bot in [old, new].into_iter().flatten().collect::<HashSet<_>>() {
            if running.contains(&bot) {
                self.bot_restart(&bot)?;
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ Tailscale

/// A shared site, for the UI.
#[derive(Debug, Clone, Serialize)]
pub struct ShareInfo {
    pub site: String,
    pub port: u16,
    pub public: bool,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TailscaleOverview {
    pub status: crate::tailscale::Status,
    pub shares: Vec<ShareInfo>,
}

/// Result of sharing a site.
#[derive(Debug, Clone, Serialize)]
pub struct ShareResult {
    pub url: Option<String>,
    /// Tailscale needs HTTPS/Serve/Funnel turned on first: open this, then try again.
    pub approval_url: Option<String>,
    /// Something to tell the person (e.g. start the web server).
    pub note: Option<String>,
}

impl Engine {
    fn share_list(&self, dns: Option<&str>) -> Vec<ShareInfo> {
        self.settings()
            .sites
            .iter()
            .filter_map(|(name, ov)| {
                let sh = ov.share.as_ref()?;
                Some(ShareInfo {
                    site: name.clone(),
                    port: sh.port,
                    public: sh.public,
                    url: dns.map(|d| crate::tailscale::url(d, sh.port)),
                })
            })
            .collect()
    }

    pub fn tailscale(&self) -> TailscaleOverview {
        let status = crate::tailscale::status();
        let shares = self.share_list(status.dns_name.as_deref());
        TailscaleOverview { status, shares }
    }

    /// Share a site through Tailscale: `mode` is "tailnet", "public" (Funnel) or "off".
    pub fn site_share(&self, name: &str, mode: &str) -> Result<ShareResult> {
        use crate::tailscale as ts;
        let site = self.site(name)?;
        let existing = site.share.clone();
        if mode == "off" {
            if let Some(sh) = existing {
                self.settings
                    .write()
                    .unwrap()
                    .sites
                    .entry(name.to_string())
                    .or_default()
                    .share = None;
                self.save_settings()?;
                self.apply_config()?;
                ts::unpublish(sh.port)?;
                self.changed();
            }
            return Ok(ShareResult {
                url: None,
                approval_url: None,
                note: None,
            });
        }
        let public = match mode {
            "public" => true,
            "tailnet" => false,
            other => bail!("unknown share mode {other}"),
        };
        let st = ts::status();
        match st.state.as_str() {
            "running" => {}
            "not_installed" => bail!("Tailscale isn't installed on this PC"),
            "needs_login" => bail!("sign in to Tailscale first (its icon in the taskbar)"),
            "stopped" => bail!("Tailscale is disconnected; connect it from its taskbar icon"),
            _ => bail!(
                "Tailscale isn't ready: {}",
                st.detail.clone().unwrap_or(st.state.clone())
            ),
        }
        let dns = st.dns_name.clone().ok_or_else(|| {
            anyhow!("turn on MagicDNS for your tailnet (Tailscale admin console → DNS)")
        })?;

        // Ports in use on the Tailscale name, other than this site's own.
        let current = ts::current().unwrap_or_default();
        let others: Vec<(String, ts::Share)> = self
            .settings()
            .sites
            .iter()
            .filter(|(n, _)| n.as_str() != name)
            .filter_map(|(n, o)| o.share.clone().map(|s| (n.clone(), s)))
            .collect();
        let mine = existing.as_ref().map(|e| ts::target(e.local_port));
        let mut taken: Vec<u16> = current
            .iter()
            .filter(|(_, (target, _))| Some(target) != mine.as_ref())
            .map(|(p, _)| *p)
            .collect();
        taken.extend(others.iter().map(|(_, s)| s.port));
        let port = match &existing {
            Some(e)
                if !taken.contains(&e.port) && (!public || ts::FUNNEL_PORTS.contains(&e.port)) =>
            {
                e.port
            }
            _ => ts::pick_port(public, &taken)?,
        };
        let local_port = match &existing {
            Some(e) => e.local_port,
            None => {
                let used: Vec<u16> = others.iter().map(|(_, s)| s.local_port).collect();
                (ts::LOCAL_BASE..ts::LOCAL_BASE + 500)
                    .find(|p| !used.contains(p) && !crate::util::port_in_use(*p))
                    .ok_or_else(|| anyhow!("no free local port for sharing"))?
            }
        };
        if let Some(e) = &existing {
            if e.port != port {
                let _ = ts::unpublish(e.port);
            }
        }
        let share = ts::Share {
            port,
            public,
            local_port,
        };
        self.settings
            .write()
            .unwrap()
            .sites
            .entry(name.to_string())
            .or_default()
            .share = Some(share.clone());
        self.save_settings()?;
        self.apply_config()?;
        self.changed();

        let applied = ts::publish(&share)?;
        let mut note = None;
        if !self.nginx_running() {
            note = Some("Start the web server so the link works.".to_string());
        } else if site.parked {
            note = Some("The site is parked, so the link shows the parked page.".to_string());
        } else if public && !st.funnel && applied.approval_url.is_none() {
            note = Some("Public links can take up to 10 minutes to start working.".to_string());
        }
        Ok(ShareResult {
            url: Some(ts::url(&dns, port)),
            approval_url: applied.approval_url,
            note,
        })
    }

    /// Make Tailscale match the shares in settings (after the web server starts).
    pub fn ts_sync(&self) {
        let shares: Vec<crate::tailscale::Share> = self
            .settings()
            .sites
            .values()
            .filter_map(|o| o.share.clone())
            .collect();
        if shares.is_empty() || crate::tailscale::cli().is_none() {
            return;
        }
        if crate::tailscale::status().state != "running" {
            return;
        }
        let current = crate::tailscale::current().unwrap_or_default();
        for sh in shares {
            let ok = current.get(&sh.port).is_some_and(|(target, funnel)| {
                *target == crate::tailscale::target(sh.local_port) && *funnel == sh.public
            });
            if !ok {
                if let Err(e) = crate::tailscale::publish(&sh) {
                    self.emit(
                        "log",
                        json!({ "message": format!("Tailscale share on port {}: {e:#}", sh.port) }),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_fresh_root_and_lists_sites() {
        let t = tempfile::tempdir().unwrap();
        let e = Engine::open(t.path(), Arc::new(NoopSink)).unwrap();
        assert!(t.path().join("tomahawk.json").exists());
        assert!(e.sites().is_empty());
        let o = e.overview();
        assert!(o.needs_setup.contains(&"nginx"));
        assert_eq!(o.services.iter().filter(|s| s.group == "db").count(), 3);
    }

    #[test]
    fn rejects_real_tlds() {
        let t = tempfile::tempdir().unwrap();
        let e = Engine::open(t.path(), Arc::new(NoopSink)).unwrap();
        let mut s = e.settings();
        s.tld = "com".into();
        assert!(e.update_settings(s).is_err());
    }
}
