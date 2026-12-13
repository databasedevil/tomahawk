//! Per-site Git: clone a repo into a new site, then pull, fetch and switch
//! branches for each site on its own. Uses Git from PATH (so Git Credential
//! Manager handles private repos) or the bundled MinGit.

use crate::util::{command, run_capture};
use anyhow::{bail, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Default)]
pub struct GitStatus {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Files changed, staged or untracked.
    pub changes: u32,
    pub remote_url: Option<String>,
    pub last_commit: Option<String>,
    pub last_commit_when: Option<String>,
}

pub struct Git {
    pub exe: PathBuf,
}

impl Git {
    fn cmd(&self, dir: &Path) -> Command {
        let mut c = command(&self.exe);
        c.arg("-C")
            .arg(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "auto");
        c
    }

    pub fn version(&self) -> Result<String> {
        run_capture(command(&self.exe).arg("--version"))
    }

    pub fn status(&self, dir: &Path) -> Result<GitStatus> {
        let text = run_capture(self.cmd(dir).args(["status", "--porcelain=v2", "--branch"]))?;
        let mut s = parse_status(&text);
        s.remote_url = run_capture(self.cmd(dir).args(["remote", "get-url", "origin"])).ok();
        if let Ok(log) = run_capture(self.cmd(dir).args(["log", "-1", "--format=%h %s%x09%cr"])) {
            let mut parts = log.splitn(2, '\t');
            s.last_commit = parts.next().map(str::to_string);
            s.last_commit_when = parts.next().map(str::to_string);
        }
        Ok(s)
    }

    pub fn fetch(&self, dir: &Path) -> Result<String> {
        run_capture(self.cmd(dir).args(["fetch", "--prune", "origin"]))
    }

    /// Fast-forward only, so a pull never creates surprise merge commits.
    pub fn pull(&self, dir: &Path) -> Result<String> {
        let out = run_capture(self.cmd(dir).args(["pull", "--ff-only"]));
        match out {
            Ok(o) => Ok(if o.is_empty() {
                "Already up to date.".into()
            } else {
                o
            }),
            Err(e) if e.to_string().contains("Not possible to fast-forward") => {
                bail!("this site has local commits that differ from the remote; pull or merge it in a terminal")
            }
            Err(e) => Err(e),
        }
    }

    pub fn branches(&self, dir: &Path) -> Result<Vec<String>> {
        let text = run_capture(self.cmd(dir).args([
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes/origin",
        ]))?;
        let mut out: Vec<String> = Vec::new();
        for line in text.lines() {
            let name = line.trim().trim_start_matches("origin/").to_string();
            if name.is_empty() || name == "HEAD" || name == "origin" || out.contains(&name) {
                continue;
            }
            out.push(name);
        }
        Ok(out)
    }

    pub fn checkout(&self, dir: &Path, branch: &str) -> Result<String> {
        if branch.starts_with('-') {
            bail!("invalid branch name");
        }
        run_capture(self.cmd(dir).args(["checkout", branch]))
    }

    pub fn clone(&self, url: &str, dest: &Path, branch: Option<&str>) -> Result<String> {
        if url.starts_with('-') {
            bail!("invalid repository URL");
        }
        let mut c = command(&self.exe);
        c.env("GIT_TERMINAL_PROMPT", "0").arg("clone");
        if let Some(b) = branch.filter(|b| !b.trim().is_empty()) {
            if b.starts_with('-') {
                bail!("invalid branch name");
            }
            c.args(["--branch", b]);
        }
        c.arg("--").arg(url).arg(dest);
        run_capture(&mut c)
    }
}

pub fn parse_status(text: &str) -> GitStatus {
    let mut s = GitStatus::default();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("# branch.head ") {
            s.branch = (v != "(detached)").then(|| v.to_string());
        } else if let Some(v) = line.strip_prefix("# branch.upstream ") {
            s.upstream = Some(v.to_string());
        } else if let Some(v) = line.strip_prefix("# branch.ab ") {
            for part in v.split_whitespace() {
                if let Some(n) = part.strip_prefix('+') {
                    s.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix('-') {
                    s.behind = n.parse().unwrap_or(0);
                }
            }
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            s.changes += 1;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_v2() {
        let t = "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -5\n1 .M N... 100644 100644 100644 a b README.md\n? new.txt\n";
        let s = parse_status(t);
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!((s.ahead, s.behind, s.changes), (2, 5, 2));
    }
}
