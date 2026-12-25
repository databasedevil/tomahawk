//! Tomahawk's own name server for `*.test`, so new sites never need the hosts file
//! (and its administrator prompt).
//!
//! Windows sends only `.test` lookups here, through a Name Resolution Policy Table
//! rule (`Add-DnsClientNrptRule -Namespace .test -NameServers 127.0.0.1`), which is
//! added once with one administrator prompt. Every other lookup is untouched.
//! Answers: A → 127.0.0.1 for any name under the TLD; AAAA → no address (nginx
//! listens on IPv4), so browsers don't wait on a refused IPv6 connection.

use anyhow::{bail, Context, Result};
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[cfg_attr(not(windows), allow(dead_code))]
const RULE_COMMENT: &str = "Tomahawk";

/// Build the reply to one DNS query, or None if the packet isn't a query we understand.
pub fn answer(query: &[u8], tld: &str) -> Option<Vec<u8>> {
    if query.len() < 12 {
        return None;
    }
    let flags = u16::from_be_bytes([query[2], query[3]]);
    if flags & 0x8000 != 0 {
        return None; // a response, not a query
    }
    let qdcount = u16::from_be_bytes([query[4], query[5]]);
    let rd = flags & 0x0100;
    let opcode = flags & 0x7800;
    let reply = |rcode: u16, question: Option<&[u8]>, answer: Option<Ipv4Addr>| {
        let mut r = Vec::with_capacity(64);
        r.extend_from_slice(&query[0..2]);
        r.extend_from_slice(&(0x8000 | opcode | 0x0400 | rd | rcode).to_be_bytes());
        r.extend_from_slice(&(question.is_some() as u16).to_be_bytes());
        r.extend_from_slice(&(answer.is_some() as u16).to_be_bytes());
        r.extend_from_slice(&[0, 0, 0, 0]);
        if let Some(q) = question {
            r.extend_from_slice(q);
        }
        if let Some(ip) = answer {
            r.extend_from_slice(&[0xC0, 0x0C]); // pointer to the question name
            r.extend_from_slice(&[0, 1, 0, 1]); // A, IN
            r.extend_from_slice(&60u32.to_be_bytes()); // TTL
            r.extend_from_slice(&[0, 4]);
            r.extend_from_slice(&ip.octets());
        }
        r
    };
    if opcode != 0 || qdcount != 1 {
        return Some(reply(4, None, None)); // NOTIMP
    }
    // Read the question name.
    let mut i = 12;
    let mut labels: Vec<String> = Vec::new();
    loop {
        let len = *query.get(i)? as usize;
        if len == 0 {
            i += 1;
            break;
        }
        if len & 0xC0 != 0 || len > 63 {
            return Some(reply(1, None, None)); // FORMERR: no compression in queries
        }
        let label = query.get(i + 1..i + 1 + len)?;
        labels.push(String::from_utf8_lossy(label).to_ascii_lowercase());
        i += 1 + len;
    }
    let qtype = u16::from_be_bytes([*query.get(i)?, *query.get(i + 1)?]);
    let question = query.get(12..i + 4)?;
    let ours = labels.last().is_some_and(|l| l.eq_ignore_ascii_case(tld));
    if !ours {
        return Some(reply(5, Some(question), None)); // REFUSED
    }
    match qtype {
        1 => Some(reply(0, Some(question), Some(Ipv4Addr::LOCALHOST))),
        _ => Some(reply(0, Some(question), None)), // NOERROR, no records (AAAA etc.)
    }
}

/// A running name server. Dropping the handle doesn't stop it; call `stop`.
pub struct DnsServer {
    stop: Arc<AtomicBool>,
}

impl DnsServer {
    pub fn start(tld: &str, port: u16) -> Result<Self> {
        let socket = UdpSocket::bind(("127.0.0.1", port)).with_context(|| {
            format!("can't listen on 127.0.0.1:{port} for DNS (is another DNS server using it?)")
        })?;
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let tld = tld.to_ascii_lowercase();
        std::thread::Builder::new()
            .name("tomahawk-dns".into())
            .spawn(move || {
                let mut buf = [0u8; 512];
                while !flag.load(Ordering::Relaxed) {
                    match socket.recv_from(&mut buf) {
                        Ok((n, from)) => {
                            if let Some(r) = answer(&buf[..n], &tld) {
                                let _ = socket.send_to(&r, from);
                            }
                        }
                        Err(_) => continue, // timeout: check the stop flag
                    }
                }
            })?;
        Ok(Self { stop })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn valid_tld(tld: &str) -> Result<()> {
    if tld.is_empty() || !tld.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        bail!("invalid domain suffix");
    }
    Ok(())
}

/// Add (or remove) the rule that sends `.tld` lookups to Tomahawk. Tomahawk runs itself
/// elevated for this one step (`tomahawk.exe --dns-rule enable|disable <tld>`), so Windows
/// shows a single administrator prompt.
pub fn set_rule(tld: &str, enable: bool) -> Result<()> {
    valid_tld(tld)?;
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()?;
        let mode = if enable { "enable" } else { "disable" };
        let code = crate::util::run_elevated(&exe, &["--dns-rule", mode, tld]).context(
            "administrator permission is needed to change how Windows looks up .test names",
        )?;
        if code != 0 {
            bail!("Windows didn't apply the change (code {code})");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = enable;
        bail!("the built-in name server is only available on Windows")
    }
}

/// Runs in the elevated helper: change the Name Resolution Policy Table rule, drop the
/// hosts-file block when the name server takes over, then flush the DNS cache.
/// The rule is changed with Windows' own DnsClient commands; the script is plain text and
/// only ever contains the checked suffix.
pub fn apply_rule(tld: &str, enable: bool) -> Result<()> {
    valid_tld(tld)?;
    let remove = format!(
        "Get-DnsClientNrptRule | Where-Object {{ $_.Comment -eq '{RULE_COMMENT}' }} | Remove-DnsClientNrptRule -Force"
    );
    let script = if enable {
        format!(
            "{remove}; Add-DnsClientNrptRule -Namespace '.{tld}' -NameServers '127.0.0.1' -Comment '{RULE_COMMENT}'; \
             if (@(Get-DnsClientNrptRule | Where-Object {{ $_.Comment -eq '{RULE_COMMENT}' }}).Count -gt 0) {{ exit 0 }} else {{ exit 3 }}"
        )
    } else {
        format!(
            "{remove}; if (@(Get-DnsClientNrptRule | Where-Object {{ $_.Comment -eq '{RULE_COMMENT}' }}).Count -eq 0) {{ exit 0 }} else {{ exit 3 }}"
        )
    };
    let status = crate::util::command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .status()
        .context("running the DnsClient commands")?;
    if !status.success() {
        bail!("Windows didn't apply the rule");
    }
    if enable {
        crate::hosts::remove_block()?;
    }
    let _ = crate::util::command("ipconfig").arg("/flushdns").output();
    Ok(())
}

/// Ask the operating system to resolve a name under the TLD (what browsers will see).
pub fn self_test(tld: &str) -> Result<()> {
    use std::net::ToSocketAddrs;
    let name = format!("tomahawk-check.{tld}:80");
    let addrs: Vec<_> = name
        .to_socket_addrs()
        .with_context(|| format!("Windows couldn't look up {name}"))?
        .collect();
    if addrs.iter().any(|a| a.ip().is_loopback()) {
        Ok(())
    } else {
        bail!("{name} resolved to {:?}, not this computer", addrs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(name: &str, qtype: u16) -> Vec<u8> {
        let mut q = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        for l in name.split('.') {
            q.push(l.len() as u8);
            q.extend_from_slice(l.as_bytes());
        }
        q.push(0);
        q.extend_from_slice(&qtype.to_be_bytes());
        q.extend_from_slice(&[0, 1]);
        q
    }

    #[test]
    fn answers_a_for_test_names() {
        let r = answer(&query("e666.TEST", 1), "test").unwrap();
        assert_eq!(&r[0..2], &[0x12, 0x34]);
        assert_eq!(r[3] & 0x0F, 0, "NOERROR");
        assert_eq!(u16::from_be_bytes([r[6], r[7]]), 1, "one answer");
        assert_eq!(&r[r.len() - 4..], &[127, 0, 0, 1]);
    }

    #[test]
    fn aaaa_is_empty_and_others_refused() {
        let r = answer(&query("www.e666.test", 28), "test").unwrap();
        assert_eq!((r[3] & 0x0F, u16::from_be_bytes([r[6], r[7]])), (0, 0));
        let r = answer(&query("example.com", 1), "test").unwrap();
        assert_eq!(r[3] & 0x0F, 5, "REFUSED");
        assert!(answer(&[1, 2, 3], "test").is_none());
    }

    #[test]
    fn server_answers_over_udp() {
        let s = DnsServer::start("test", 0).ok();
        // Port 0 can't be queried without knowing it; just check a real port works when free.
        drop(s);
        let port = 53530;
        let srv = DnsServer::start("test", port).unwrap();
        let c = UdpSocket::bind("127.0.0.1:0").unwrap();
        c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        c.send_to(&query("shop.test", 1), ("127.0.0.1", port))
            .unwrap();
        let mut buf = [0u8; 512];
        let (n, _) = c.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[n - 4..n], &[127, 0, 0, 1]);
        srv.stop();
    }
}
