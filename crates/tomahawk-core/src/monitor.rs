//! Resource usage: CPU and RAM per service (all processes started from a
//! component's folder), plus disk usage of components, databases and sites.

use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};

#[derive(Debug, Clone, Default, Serialize)]
pub struct Usage {
    pub cpu: f32,
    pub memory: u64,
    pub pids: Vec<u32>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SystemUsage {
    pub cpu: f32,
    pub memory_used: u64,
    pub memory_total: u64,
    pub cpus: usize,
}

pub struct Monitor {
    sys: System,
    last_refresh: Option<Instant>,
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}

impl Monitor {
    pub fn new() -> Self {
        let sys = System::new_with_specifics(RefreshKind::nothing());
        Self {
            sys,
            last_refresh: None,
        }
    }

    pub fn refresh(&mut self) {
        // CPU percentages need two samples; avoid refreshing faster than sysinfo's minimum.
        if self
            .last_refresh
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
        {
            return;
        }
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .with_exe(UpdateKind::OnlyIfNotSet),
        );
        self.last_refresh = Some(Instant::now());
    }

    pub fn system(&self) -> SystemUsage {
        SystemUsage {
            cpu: self.sys.global_cpu_usage(),
            memory_used: self.sys.used_memory(),
            memory_total: self.sys.total_memory(),
            cpus: self.sys.cpus().len().max(1),
        }
    }

    /// Usage of all processes whose executable lives under `dir`.
    pub fn usage_under(&self, dir: &Path) -> Usage {
        let cpus = self.sys.cpus().len().max(1) as f32;
        let mut u = Usage::default();
        for (pid, p) in self.sys.processes() {
            if p.exe().is_some_and(|e| starts_with_ci(e, dir)) {
                // sysinfo reports per-core percentages; normalise to whole-machine.
                u.cpu += p.cpu_usage() / cpus;
                u.memory += p.memory();
                u.pids.push(pid.as_u32());
            }
        }
        u
    }

    /// Usage of specific processes.
    pub fn usage_of(&self, pids: &[u32]) -> Usage {
        let cpus = self.sys.cpus().len().max(1) as f32;
        let mut u = Usage::default();
        for pid in pids {
            if let Some(p) = self.sys.process(sysinfo::Pid::from_u32(*pid)) {
                u.cpu += p.cpu_usage() / cpus;
                u.memory += p.memory();
                u.pids.push(*pid);
            }
        }
        u
    }

    /// Usage of a process plus all of its descendants (e.g. `npm start` → node).
    pub fn usage_tree(&self, root: u32) -> Usage {
        let mut pids = vec![root];
        let mut i = 0;
        while i < pids.len() {
            let parent = pids[i];
            for (pid, p) in self.sys.processes() {
                // On Linux, sysinfo also lists threads; count real processes only.
                if p.thread_kind().is_none()
                    && p.parent().map(|x| x.as_u32()) == Some(parent)
                    && !pids.contains(&pid.as_u32())
                {
                    pids.push(pid.as_u32());
                }
            }
            i += 1;
        }
        self.usage_of(&pids)
    }

    /// Kill processes under `dir` whose file name starts with `name` (e.g. "php-cgi").
    pub fn kill_named_under(&mut self, dir: &Path, name: &str) -> usize {
        self.last_refresh = None;
        self.refresh();
        let mut n = 0;
        for p in self.sys.processes().values() {
            let matches = p.exe().is_some_and(|e| {
                starts_with_ci(e, dir)
                    && e.file_name()
                        .is_some_and(|f| f.to_string_lossy().to_lowercase().starts_with(name))
            });
            if matches && p.kill() {
                n += 1;
            }
        }
        n
    }

    /// Kill every process started from `dir` (used when a graceful stop didn't work).
    pub fn kill_under(&mut self, dir: &Path) -> usize {
        self.last_refresh = None;
        self.refresh();
        let mut n = 0;
        for p in self.sys.processes().values() {
            if p.exe().is_some_and(|e| starts_with_ci(e, dir)) && p.kill() {
                n += 1;
            }
        }
        n
    }
}

/// Windows paths are case-insensitive.
fn starts_with_ci(path: &Path, prefix: &Path) -> bool {
    if cfg!(windows) {
        let p = path.to_string_lossy().to_lowercase().replace('/', "\\");
        let mut pre = prefix.to_string_lossy().to_lowercase().replace('/', "\\");
        if !pre.ends_with('\\') {
            pre.push('\\');
        }
        p.starts_with(&pre)
    } else {
        path.starts_with(prefix)
    }
}

/// Folder sizes, measured in the background and cached (large `node_modules`
/// or `vendor` folders can take a few seconds to walk).
#[derive(Clone, Default)]
pub struct DiskCache {
    inner: Arc<Mutex<HashMap<PathBuf, (u64, Instant)>>>,
    pending: Arc<Mutex<std::collections::HashSet<PathBuf>>>,
}

impl DiskCache {
    const TTL: Duration = Duration::from_secs(90);

    /// Cached size (None if not measured yet). Schedules a re-measure when stale.
    pub fn size(&self, dir: &Path) -> Option<u64> {
        let cached = self.inner.lock().unwrap().get(dir).copied();
        let stale = cached.is_none_or(|(_, t)| t.elapsed() > Self::TTL);
        if stale && dir.exists() {
            let mut pending = self.pending.lock().unwrap();
            if pending.insert(dir.to_path_buf()) {
                let inner = self.inner.clone();
                let pending2 = self.pending.clone();
                let d = dir.to_path_buf();
                std::thread::spawn(move || {
                    let size = crate::util::dir_size(&d);
                    inner
                        .lock()
                        .unwrap()
                        .insert(d.clone(), (size, Instant::now()));
                    pending2.lock().unwrap().remove(&d);
                });
            }
        }
        cached.map(|(s, _)| s)
    }

    pub fn invalidate(&self, dir: &Path) {
        self.inner.lock().unwrap().remove(dir);
    }
}
