//! The Tomahawk engine: one object the desktop app talks to.

use crate::catalog::{self, ComponentKind, Release};
use crate::git::{Git, GitStatus};
use crate::layout::Layout;
use crate::monitor::{DiskCache, Monitor, SystemUsage};
use crate::settings::{DbEngine, Settings, SiteOverride};
use crate::shims::ShimTargets;
use crate::sites::Site;
use crate::{hosts, install, nginx, php, services, shims, tls};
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

#[derive(Default)]
struct Desired {
    php: BTreeSet<String>,
}

pub struct Engine {
    layout: Layout,
    settings: RwLock<Settings>,
    monitor: Mutex<Monitor>,
    disk: DiskCache,
    php: Mutex<BTreeMap<String, Vec<PhpWorker>>>,
    desired: Mutex<Desired>,
    ops: Mutex<()>,
    installing: Mutex<HashSet<String>>,
    sink: Arc<dyn EventSink>,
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

        let engine = Arc::new(Self {
            layout,
            settings: RwLock::new(settings),
            monitor: Mutex::new(Monitor::new()),
            disk: DiskCache::default(),
            php: Mutex::new(BTreeMap::new()),
            desired: Mutex::new(Desired::default()),
            ops: Mutex::new(()),
            installing: Mutex::new(HashSet::new()),
            sink,
        });

        // php-cgi workers left over from a previous session can't be supervised; replace them.
        let leftover = engine.kill_untracked_php();
        if leftover > 0 && engine.nginx_running() {
            let _ = engine.start_php_pools();
        }
        Self::spawn_watchdog(Arc::downgrade(&engine));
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
        self.layout.ensure(&new.www_dir)?;
        new.save(&self.layout.settings_file())?;
        *self.settings.write().unwrap() = new.clone();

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

    fn php_versions_in_use(&self) -> BTreeSet<String> {
        let installed = self
            .installed()
            .remove(&ComponentKind::Php)
            .unwrap_or_default();
        let mut set = BTreeSet::new();
        if let Some(v) = self.active_version(ComponentKind::Php) {
            set.insert(v);
        }
        for ov in self.settings.read().unwrap().sites.values() {
            if let Some(v) = ov.php.as_ref().filter(|v| installed.contains(v)) {
                set.insert(v.clone());
            }
        }
        set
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
        let pools: BTreeMap<String, Vec<u16>> = {
            let running = self.php.lock().unwrap();
            if running.is_empty() {
                // Not started yet: plan the ports nginx will use.
                self.plan_php_ports()
            } else {
                running
                    .iter()
                    .map(|(v, w)| (v.clone(), w.iter().map(|w| w.port).collect()))
                    .collect()
            }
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

        if let Err(e) = hosts::sync(&domains, &self.layout.tmp()) {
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
        self.apply_config()?;
        services::nginx_test(&self.layout, &dir)?;
        let sites = self.sites();
        let php = sites.iter().filter(|s| s.uses_php).count();
        self.changed();
        Ok(format!(
            "Regenerated {} site configs ({php} PHP, {} static); nginx -t passed{}",
            sites.len(),
            sites.len() - php,
            if self.nginx_running() {
                " and nginx reloaded"
            } else {
                ""
            }
        ))
    }

    pub fn hosts_in_sync(&self) -> bool {
        let s = self.settings();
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
        self.php_versions_in_use()
            .into_iter()
            .enumerate()
            .map(|(slot, v)| {
                let base = s.php_base_port + (slot as u16) * 20;
                (
                    v,
                    (0..s.php_workers.max(1) as u16).map(|i| base + i).collect(),
                )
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
        let wanted = self.php_versions_in_use();
        let s = self.settings();
        let mut pools = self.php.lock().unwrap();
        // Stop pools no longer needed.
        let stale: Vec<String> = pools
            .keys()
            .filter(|v| !wanted.contains(*v))
            .cloned()
            .collect();
        for v in stale {
            if let Some(mut ws) = pools.remove(&v) {
                for w in ws.iter_mut() {
                    let _ = w.child.kill();
                }
            }
        }
        let used: HashSet<u16> = pools.values().flatten().map(|w| w.port).collect();
        for v in &wanted {
            if pools.contains_key(v) {
                continue;
            }
            let n = s.php_workers.max(1) as u16;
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
                workers.push(PhpWorker {
                    port,
                    child: services::php_worker_start(&self.layout, v, port)?,
                });
            }
            pools.insert(v.clone(), workers);
        }
        self.desired.lock().unwrap().php = wanted;
        Ok(())
    }

    fn stop_php_pools(&self) {
        self.desired.lock().unwrap().php.clear();
        let mut pools = self.php.lock().unwrap();
        for ws in pools.values_mut() {
            for w in ws.iter_mut() {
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
                for (v, ws) in pools.iter_mut() {
                    if !desired.contains(v) {
                        continue;
                    }
                    for w in ws.iter_mut() {
                        if matches!(w.child.try_wait(), Ok(Some(_))) {
                            if let Ok(c) = services::php_worker_start(&e.layout, v, w.port) {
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
        if errors.is_empty() {
            Ok(())
        } else {
            bail!("{}", errors.join("\n"))
        }
    }

    pub fn stop_all(&self) -> Result<()> {
        let mut errors = Vec::new();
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

        let pools = self.php.lock().unwrap();
        let in_use = self.php_versions_in_use();
        for v in installed
            .get(&ComponentKind::Php)
            .cloned()
            .unwrap_or_default()
        {
            let workers = pools.get(&v);
            let pids: Vec<u32> = workers
                .map(|ws| ws.iter().map(|w| w.child.id()).collect())
                .unwrap_or_default();
            let u = monitor.usage_of(&pids);
            let is_default = self.active_version(ComponentKind::Php).as_deref() == Some(v.as_str());
            services.push(ServiceStatus {
                id: format!("php:{v}"),
                group: "php",
                label: format!("PHP {}", crate::util::minor_of(&v)),
                version: Some(v.clone()),
                installed: true,
                running: !u.pids.is_empty(),
                enabled: in_use.contains(&v),
                ports: workers
                    .map(|ws| ws.iter().map(|w| w.port).collect())
                    .unwrap_or_default(),
                cpu: u.cpu,
                memory: u.memory,
                processes: u.pids.len(),
                hint: Some(if is_default {
                    "Default PHP · runs with the web server".into()
                } else if in_use.contains(&v) {
                    "Used by some sites · runs with the web server".into()
                } else {
                    "Not used by any site".into()
                }),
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

fn db_from_id(id: &str) -> Option<DbEngine> {
    DbEngine::ALL.into_iter().find(|e| e.id() == id)
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Ok(mut pools) = self.php.lock() {
            for ws in pools.values_mut() {
                for w in ws.iter_mut() {
                    let _ = w.child.kill();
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
