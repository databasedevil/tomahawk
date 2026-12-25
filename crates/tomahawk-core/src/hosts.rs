//! Keeps a marked block of `127.0.0.1 <site>.test` lines in the Windows hosts file.
//! Writing it needs administrator rights, so the app re-launches itself elevated
//! (`tomahawk.exe --apply-hosts <file>`) for that one step; Windows shows a UAC prompt.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

const BEGIN: &str = "# >>> Tomahawk (managed automatically - do not edit inside this block)";
const END: &str = "# <<< Tomahawk";

pub fn hosts_path() -> PathBuf {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        PathBuf::from(root).join(r"System32\drivers\etc\hosts")
    } else {
        PathBuf::from("/etc/hosts")
    }
}

/// Return the hosts file text with Tomahawk's block replaced by `domains`.
pub fn render(current: &str, domains: &[String]) -> String {
    let newline = if current.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in current.lines() {
        if line.trim() == BEGIN {
            inside = true;
            continue;
        }
        if inside {
            if line.trim() == END {
                inside = false;
            }
            continue;
        }
        out.push(line);
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    let mut text = out.join(newline);
    if !domains.is_empty() {
        if !text.is_empty() {
            text.push_str(newline);
            text.push_str(newline);
        }
        text.push_str(BEGIN);
        text.push_str(newline);
        for d in domains {
            text.push_str(&format!("127.0.0.1 {d}{newline}::1 {d}{newline}"));
        }
        text.push_str(END);
    }
    text.push_str(newline);
    text
}

/// True if the hosts file already has exactly these entries.
pub fn in_sync(domains: &[String]) -> bool {
    let current = std::fs::read_to_string(hosts_path()).unwrap_or_default();
    render(&current, domains) == current || (domains.is_empty() && !current.contains(BEGIN))
}

/// Update the hosts file, asking Windows for elevation if needed.
pub fn sync(domains: &[String], scratch_dir: &Path) -> Result<bool> {
    let path = hosts_path();
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    let wanted = render(&current, domains);
    if wanted == current {
        return Ok(false);
    }
    match std::fs::write(&path, &wanted) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            std::fs::create_dir_all(scratch_dir)?;
            let staged = scratch_dir.join("hosts.tomahawk");
            std::fs::write(&staged, &wanted)?;
            elevate_apply(&staged)?;
            let after = std::fs::read_to_string(&path).unwrap_or_default();
            if after != wanted {
                anyhow::bail!("the hosts file was not updated (the administrator prompt may have been declined)");
            }
            Ok(true)
        }
        Err(e) => Err(e).context("writing the hosts file"),
    }
}

/// Called in the elevated helper when the built-in name server takes over: drop
/// Tomahawk's block (the name server answers for those names now).
pub fn remove_block() -> Result<()> {
    let current = std::fs::read_to_string(hosts_path()).unwrap_or_default();
    let wanted = render(&current, &[]);
    if wanted != current {
        std::fs::write(hosts_path(), wanted)?;
    }
    Ok(())
}

/// Called in the elevated child process: copy the staged file over the hosts file.
pub fn apply_staged(staged: &Path) -> Result<()> {
    let text = std::fs::read_to_string(staged)?;
    // Only ever let the elevated process write content that keeps the user's
    // own lines intact: re-render from the live file using the staged block.
    let domains = domains_in(&text);
    let current = std::fs::read_to_string(hosts_path()).unwrap_or_default();
    std::fs::write(hosts_path(), render(&current, &domains))?;
    #[cfg(windows)]
    {
        let _ = crate::util::command("ipconfig").arg("/flushdns").output();
    }
    Ok(())
}

fn domains_in(text: &str) -> Vec<String> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t == BEGIN {
            inside = true;
        } else if t == END {
            inside = false;
        } else if inside {
            if let Some(d) = t.strip_prefix("127.0.0.1 ") {
                let d = d.trim();
                // Hostname characters only, so nothing odd can be smuggled in.
                if !d.is_empty()
                    && d.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
                {
                    out.push(d.to_string());
                }
            }
        }
    }
    out
}

fn elevate_apply(staged: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()?;
        let staged = staged.display().to_string();
        let code = crate::util::run_elevated(&exe, &["--apply-hosts", &staged])
            .context("administrator permission is needed to update the hosts file")?;
        if code != 0 {
            anyhow::bail!("updating the hosts file failed (code {code})");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        anyhow::bail!(
            "cannot write {}; run with sudo or add entries manually (staged at {})",
            hosts_path().display(),
            staged.display()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_managed_block() {
        let original = "127.0.0.1 localhost\n# my stuff\n10.0.0.5 nas\n";
        let a = render(original, &["shop.test".into()]);
        assert!(a.starts_with(original.trim_end()));
        assert!(a.contains("127.0.0.1 shop.test"));
        let b = render(&a, &["blog.test".into()]);
        assert!(!b.contains("shop.test"));
        assert!(b.contains("blog.test"));
        assert!(b.contains("10.0.0.5 nas"));
        let c = render(&b, &[]);
        assert_eq!(c, original);
    }

    #[test]
    fn staged_block_is_filtered() {
        let text = format!("{BEGIN}\n127.0.0.1 ok.test\n127.0.0.1 bad.test; rm\n{END}\n");
        assert_eq!(domains_in(&text), vec!["ok.test".to_string()]);
    }

    #[test]
    fn keeps_crlf() {
        let a = render("127.0.0.1 localhost\r\n", &["x.test".into()]);
        assert!(a.contains("\r\n127.0.0.1 x.test\r\n"));
    }
}
