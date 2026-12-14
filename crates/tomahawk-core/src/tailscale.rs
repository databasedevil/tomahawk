//! Sharing sites through the Tailscale app installed on this PC.
//!
//! A shared site gets a port on this machine's Tailscale name (`https://pc.tailnet.ts.net:8443`).
//! Tailscale terminates HTTPS there (with its own certificate) and proxies to a private Nginx
//! listener on `127.0.0.1:<local port>` that serves only that site, so the browser's host name
//! doesn't matter to Nginx. "Public" uses Funnel instead of Serve, which puts the same address on
//! the internet; Funnel only allows ports 443, 8443 and 10000.
//!
//! Tomahawk only adds and removes the ports it uses, so other `tailscale serve` settings stay.

use crate::util;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

/// Ports Funnel can publish.
pub const FUNNEL_PORTS: [u16; 3] = [443, 8443, 10000];
/// Ports for tailnet-only shares once the Funnel-capable ones are taken.
const MORE_PORTS: std::ops::RangeInclusive<u16> = 9443..=9499;
/// Private Nginx listeners for shared sites.
pub const LOCAL_BASE: u16 = 18443;

/// How a site is shared (stored with the site's settings).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    /// HTTPS port on the Tailscale name.
    pub port: u16,
    /// On the internet (Funnel), not just the tailnet.
    pub public: bool,
    /// Nginx listens on 127.0.0.1:local_port for this site.
    pub local_port: u16,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Status {
    pub installed: bool,
    /// not_installed | stopped | needs_login | starting | running | error
    pub state: String,
    pub detail: Option<String>,
    /// e.g. "pc.tailnet.ts.net"
    pub dns_name: Option<String>,
    pub ips: Vec<String>,
    pub tailnet: Option<String>,
    pub magic_dns: bool,
    /// HTTPS certificates are turned on for the tailnet.
    pub https: bool,
    /// This machine may use Funnel.
    pub funnel: bool,
    pub login_url: Option<String>,
    pub version: Option<String>,
}

/// The tailscale CLI, if Tailscale is installed.
pub fn cli() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TOMAHAWK_TAILSCALE") {
        return Some(PathBuf::from(p));
    }
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Some(pf) = std::env::var_os(var) {
                let p = PathBuf::from(pf).join("Tailscale").join("tailscale.exe");
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    crate::shims::which(if cfg!(windows) {
        "tailscale.exe"
    } else {
        "tailscale"
    })
}

struct Output {
    text: String,
    ok: bool,
    /// A login.tailscale.com link the CLI printed and was waiting on.
    approval: Option<String>,
}

/// Run the CLI with a deadline. If it prints a login.tailscale.com link (to turn on HTTPS,
/// Serve or Funnel for the tailnet) it would wait for that, so stop it and hand the link back.
fn run(args: &[&str], timeout: Duration) -> Result<Output> {
    let exe = cli().ok_or_else(|| anyhow!("Tailscale isn't installed"))?;
    let mut child = util::command(&exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running tailscale")?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut buf = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0
                    || tx
                        .send(String::from_utf8_lossy(&buf[..n]).into_owned())
                        .is_err()
                {
                    break;
                }
            }
        });
    }
    drop(tx);
    let until = Instant::now() + timeout;
    let mut text = String::new();
    loop {
        while let Ok(chunk) = rx.try_recv() {
            text.push_str(&chunk);
        }
        if let Some(url) = approval_link(&text) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Output {
                text,
                ok: false,
                approval: Some(url),
            });
        }
        if let Some(status) = child.try_wait()? {
            std::thread::sleep(Duration::from_millis(50));
            while let Ok(chunk) = rx.try_recv() {
                text.push_str(&chunk);
            }
            return Ok(Output {
                approval: approval_link(&text),
                ok: status.success(),
                text,
            });
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            bail!("tailscale didn't answer in time");
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn approval_link(text: &str) -> Option<String> {
    let start = text.find("https://login.tailscale.com/")?;
    let url: String = text[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '"')
        .collect();
    // Only once the whole link has been printed.
    text[start + url.len()..].chars().next().map(|_| url)
}

pub fn status() -> Status {
    if cli().is_none() {
        return Status {
            state: "not_installed".into(),
            ..Default::default()
        };
    }
    let version = run(&["version"], Duration::from_secs(8))
        .ok()
        .and_then(|o| o.text.lines().next().map(|l| l.trim().to_string()))
        .filter(|v| !v.is_empty());
    let mut st = match run(&["status", "--json"], Duration::from_secs(10)) {
        Ok(o) => match serde_json::from_str::<Value>(&o.text) {
            Ok(v) => parse_status(&v),
            Err(_) => Status {
                installed: true,
                state: if o.text.to_lowercase().contains("stopped") {
                    "stopped".into()
                } else {
                    "error".into()
                },
                detail: Some(o.text.trim().chars().take(300).collect()),
                ..Default::default()
            },
        },
        Err(e) => Status {
            installed: true,
            state: "error".into(),
            detail: Some(format!("{e:#}")),
            ..Default::default()
        },
    };
    st.version = version;
    st
}

pub fn parse_status(v: &Value) -> Status {
    let backend = v["BackendState"].as_str().unwrap_or("");
    let state = match backend {
        "Running" => "running",
        "NeedsLogin" | "NeedsMachineAuth" => "needs_login",
        "Stopped" => "stopped",
        "Starting" | "NoState" => "starting",
        _ => "error",
    };
    let self_ = &v["Self"];
    let dns = self_["DNSName"]
        .as_str()
        .map(|s| s.trim_end_matches('.').to_string())
        .filter(|s| !s.is_empty());
    let has_cap = |name: &str| {
        let in_map = self_["CapMap"]
            .as_object()
            .is_some_and(|m| m.keys().any(|k| k.contains(name)));
        let in_list = self_["Capabilities"].as_array().is_some_and(|a| {
            a.iter()
                .any(|c| c.as_str().is_some_and(|c| c.contains(name)))
        });
        in_map || in_list
    };
    let cert_domains = v["CertDomains"].as_array().is_some_and(|a| !a.is_empty());
    Status {
        installed: true,
        state: state.into(),
        detail: (state == "error").then(|| format!("Tailscale is {backend}")),
        ips: self_["TailscaleIPs"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
        tailnet: v["CurrentTailnet"]["Name"].as_str().map(String::from),
        magic_dns: v["CurrentTailnet"]["MagicDNSEnabled"]
            .as_bool()
            .unwrap_or(dns.is_some()),
        https: cert_domains || has_cap("https"),
        funnel: has_cap("funnel"),
        login_url: v["AuthURL"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from),
        dns_name: dns,
        version: None,
    }
}

/// What `tailscale serve status --json` says each HTTPS port does: port → (proxy target, funnel).
pub fn current() -> Result<BTreeMap<u16, (String, bool)>> {
    let o = run(&["serve", "status", "--json"], Duration::from_secs(10))?;
    if !o.ok {
        bail!("{}", o.text.trim());
    }
    let t = o.text.trim();
    if t.is_empty() || t == "{}" || t.starts_with("No serve config") {
        return Ok(BTreeMap::new());
    }
    Ok(parse_serve_config(
        &serde_json::from_str(t).context("reading tailscale serve status")?,
    ))
}

pub fn parse_serve_config(v: &Value) -> BTreeMap<u16, (String, bool)> {
    let mut out = BTreeMap::new();
    let port_of = |hostport: &str| {
        hostport
            .rsplit(':')
            .next()
            .and_then(|p| p.parse::<u16>().ok())
    };
    if let Some(web) = v["Web"].as_object() {
        for (hostport, cfg) in web {
            let Some(port) = port_of(hostport) else {
                continue;
            };
            let target = cfg["Handlers"]["/"]["Proxy"]
                .as_str()
                .or_else(|| {
                    cfg["Handlers"]
                        .as_object()
                        .and_then(|h| h.values().find_map(|x| x["Proxy"].as_str()))
                })
                .unwrap_or("")
                .to_string();
            let funnel = v["AllowFunnel"][hostport.as_str()]
                .as_bool()
                .unwrap_or(false);
            out.insert(port, (target, funnel));
        }
    }
    // Ports used for plain TCP forwarding count as taken too.
    if let Some(tcp) = v["TCP"].as_object() {
        for (p, cfg) in tcp {
            if let Ok(port) = p.parse::<u16>() {
                out.entry(port).or_insert_with(|| {
                    (
                        cfg["TCPForward"].as_str().unwrap_or("tcp").to_string(),
                        false,
                    )
                });
            }
        }
    }
    out
}

pub fn target(local_port: u16) -> String {
    format!("http://127.0.0.1:{local_port}")
}

/// Result of publishing a share.
#[derive(Debug, Clone, Serialize)]
pub struct Applied {
    /// Tailscale asked for something to be turned on first (open this link, then try again).
    pub approval_url: Option<String>,
}

/// Point a Tailscale HTTPS port at a local listener (Serve), or publish it (Funnel).
pub fn publish(share: &Share) -> Result<Applied> {
    let mode = if share.public { "funnel" } else { "serve" };
    let https = format!("--https={}", share.port);
    let target = target(share.local_port);
    let mut args = vec![mode, "--bg", "--yes", https.as_str(), target.as_str()];
    let mut o = run(&args, Duration::from_secs(30))?;
    if !o.ok && o.approval.is_none() && o.text.contains("flag provided but not defined: -yes") {
        args.retain(|a| *a != "--yes");
        o = run(&args, Duration::from_secs(30))?;
    }
    if let Some(url) = o.approval {
        return Ok(Applied {
            approval_url: Some(url),
        });
    }
    if !o.ok {
        bail!("{}", friendly(o.text.trim()));
    }
    Ok(Applied { approval_url: None })
}

/// Take a port back (whether it was Serve or Funnel).
pub fn unpublish(port: u16) -> Result<()> {
    let https = format!("--https={port}");
    let a = run(&["funnel", https.as_str(), "off"], Duration::from_secs(20));
    let b = run(&["serve", https.as_str(), "off"], Duration::from_secs(20))?;
    let gone_msg = |t: &str| {
        let t = t.to_lowercase();
        t.contains("not found") || t.contains("does not exist") || t.contains("no serve config")
    };
    if !b.ok && !gone_msg(&b.text) && !a.as_ref().is_ok_and(|a| a.ok) {
        bail!("{}", friendly(b.text.trim()));
    }
    Ok(())
}

fn friendly(text: &str) -> String {
    let t = text.to_lowercase();
    if t.contains("access denied") || t.contains("must be a windows local admin") {
        "Tailscale refused the change (access denied). Make sure the Tailscale app is signed in as your Windows user.".into()
    } else if t.contains("funnel not available") || t.contains("funnel is not enabled") {
        "Funnel isn't allowed for this machine yet: turn it on in the Tailscale admin console (Access controls → funnel).".into()
    } else if text.is_empty() {
        "tailscale failed without saying why".into()
    } else {
        text.chars().take(400).collect()
    }
}

/// A free Tailscale port for a share. Public shares need one of the Funnel ports.
pub fn pick_port(public: bool, taken: &[u16]) -> Result<u16> {
    let free = |p: &u16| !taken.contains(p);
    if let Some(p) = FUNNEL_PORTS.iter().copied().find(free) {
        return Ok(p);
    }
    if public {
        bail!("Funnel can publish three sites at a time (ports 443, 8443 and 10000); stop sharing one publicly first");
    }
    MORE_PORTS
        .clone()
        .find(free)
        .ok_or_else(|| anyhow!("no free Tailscale port left for sharing"))
}

/// The address people open.
pub fn url(dns_name: &str, port: u16) -> String {
    if port == 443 {
        format!("https://{dns_name}/")
    } else {
        format!("https://{dns_name}:{port}/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_is_read() {
        let v = json!({
            "Version": "1.90.1",
            "BackendState": "Running",
            "AuthURL": "",
            "Self": {
                "DNSName": "den-pc.tail1234.ts.net.",
                "TailscaleIPs": ["100.101.102.103", "fd7a:115c:a1e0::1"],
                "CapMap": { "https": null, "https://tailscale.com/cap/funnel": null, "funnel-ports?ports=443,8443,10000": null }
            },
            "CurrentTailnet": { "Name": "den@example.com", "MagicDNSSuffix": "tail1234.ts.net", "MagicDNSEnabled": true },
            "CertDomains": ["den-pc.tail1234.ts.net"]
        });
        let s = parse_status(&v);
        assert_eq!(s.state, "running");
        assert_eq!(s.dns_name.as_deref(), Some("den-pc.tail1234.ts.net"));
        assert!(s.https && s.funnel && s.magic_dns);
        assert_eq!(s.ips[0], "100.101.102.103");

        let s = parse_status(
            &json!({ "BackendState": "NeedsLogin", "AuthURL": "https://login.tailscale.com/a/abc", "Self": {} }),
        );
        assert_eq!(s.state, "needs_login");
        assert_eq!(
            s.login_url.as_deref(),
            Some("https://login.tailscale.com/a/abc")
        );
        assert!(!s.https && !s.funnel);
    }

    #[test]
    fn serve_config_is_read() {
        let v = json!({
            "TCP": { "443": { "HTTPS": true }, "8443": { "HTTPS": true }, "2222": { "TCPForward": "127.0.0.1:22" } },
            "Web": {
                "den-pc.tail1234.ts.net:443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:18443" } } },
                "den-pc.tail1234.ts.net:8443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:3000" } } }
            },
            "AllowFunnel": { "den-pc.tail1234.ts.net:8443": true }
        });
        let c = parse_serve_config(&v);
        assert_eq!(c[&443], ("http://127.0.0.1:18443".to_string(), false));
        assert_eq!(c[&8443], ("http://127.0.0.1:3000".to_string(), true));
        assert_eq!(c[&2222].0, "127.0.0.1:22");
    }

    #[test]
    fn ports_and_links() {
        assert_eq!(pick_port(false, &[]).unwrap(), 443);
        assert_eq!(pick_port(true, &[443]).unwrap(), 8443);
        assert_eq!(pick_port(false, &[443, 8443, 10000]).unwrap(), 9443);
        assert!(pick_port(true, &[443, 8443, 10000]).is_err());
        assert_eq!(url("pc.t.ts.net", 443), "https://pc.t.ts.net/");
        assert_eq!(url("pc.t.ts.net", 8443), "https://pc.t.ts.net:8443/");
        assert_eq!(
            approval_link("Serve is not enabled on your tailnet.\nTo enable, visit:\n\n         https://login.tailscale.com/f/serve?node=abc\n"),
            Some("https://login.tailscale.com/f/serve?node=abc".into())
        );
        assert_eq!(
            approval_link("visit https://login.tailscale.com/f/ser"),
            None
        );
    }
}
