//! Command-line access: small `.cmd` shims in `bin\shims` that always point at
//! the default PHP / Node / Composer / Git, plus "Open terminal" for a site.

use crate::catalog::ComponentKind;
use crate::layout::Layout;
use anyhow::Result;
use std::path::{Path, PathBuf};

pub struct ShimTargets {
    pub php: Option<String>,
    pub node: Option<String>,
    pub composer: Option<String>,
    pub git: Option<String>,
}

fn write_shim(dir: &Path, name: &str, body: &str) -> Result<()> {
    std::fs::write(
        dir.join(format!("{name}.cmd")),
        format!("@echo off\r\n{body}\r\n"),
    )?;
    Ok(())
}

/// Rewrite all shims for the current defaults.
pub fn write_all(layout: &Layout, t: &ShimTargets) -> Result<()> {
    let dir = layout.shims();
    std::fs::create_dir_all(&dir)?;
    for e in std::fs::read_dir(&dir)?.filter_map(Result::ok) {
        if e.path().extension().is_some_and(|x| x == "cmd") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    if let Some(v) = &t.php {
        let php_dir = layout.component_version_dir(ComponentKind::Php, v);
        let ini = crate::php::ini_path(layout, v);
        write_shim(
            &dir,
            "php",
            &format!(
                "\"{}\" -c \"{}\" %*",
                php_dir.join("php.exe").display(),
                ini.display()
            ),
        )?;
        if let Some(c) = &t.composer {
            let phar = layout
                .component_version_dir(ComponentKind::Composer, c)
                .join("composer.phar");
            write_shim(
                &dir,
                "composer",
                &format!("call \"%~dp0php.cmd\" \"{}\" %*", phar.display()),
            )?;
        }
    }
    if let Some(v) = &t.node {
        let nd = layout.component_version_dir(ComponentKind::Node, v);
        write_shim(
            &dir,
            "node",
            &format!("\"{}\" %*", nd.join("node.exe").display()),
        )?;
        for tool in ["npm", "npx", "corepack"] {
            write_shim(
                &dir,
                tool,
                &format!("call \"{}\" %*", nd.join(format!("{tool}.cmd")).display()),
            )?;
        }
    }
    if let Some(v) = &t.git {
        let g = layout
            .component_version_dir(ComponentKind::Git, v)
            .join("cmd")
            .join("git.exe");
        write_shim(&dir, "git", &format!("\"{}\" %*", g.display()))?;
    }
    Ok(())
}

/// Directories to put first on PATH in a site terminal.
pub fn terminal_path_dirs(layout: &Layout, php: Option<&str>, t: &ShimTargets) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(v) = php {
        dirs.push(layout.component_version_dir(ComponentKind::Php, v));
    }
    if let Some(v) = &t.node {
        dirs.push(layout.component_version_dir(ComponentKind::Node, v));
    }
    if let Some(v) = &t.git {
        dirs.push(
            layout
                .component_version_dir(ComponentKind::Git, v)
                .join("cmd"),
        );
    }
    dirs.push(layout.shims());
    dirs
}

/// Open Windows Terminal (or cmd) in `dir` with Tomahawk's tools first on PATH.
pub fn open_terminal(
    dir: &Path,
    path_dirs: &[PathBuf],
    php_ini: Option<&Path>,
    title: &str,
) -> Result<()> {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut all: Vec<PathBuf> = path_dirs.to_vec();
    all.extend(std::env::split_paths(&current));
    let joined = std::env::join_paths(all)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        let mut c = if which("wt.exe").is_some() {
            let mut c = std::process::Command::new("wt.exe");
            c.args(["-d"])
                .arg(dir)
                .args(["--title", title, "cmd.exe", "/K"]);
            c
        } else {
            let mut c = std::process::Command::new("cmd.exe");
            c.args(["/K", &format!("title {title}")])
                .creation_flags(CREATE_NEW_CONSOLE);
            c
        };
        c.current_dir(dir).env("PATH", &joined);
        if let Some(ini) = php_ini {
            c.env("PHPRC", ini);
        }
        c.spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (dir, joined, php_ini, title);
        anyhow::bail!("opening a terminal is only supported on Windows")
    }
}

pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// The user's PATH with `dir` added at the front (or removed), keeping everything else.
pub fn edit_path(current: &str, dir: &str, enable: bool) -> String {
    let mut parts: Vec<&str> = current
        .split(';')
        .filter(|p| {
            !p.is_empty()
                && !p
                    .trim_end_matches('\\')
                    .eq_ignore_ascii_case(dir.trim_end_matches('\\'))
        })
        .collect();
    if enable {
        parts.insert(0, dir);
    }
    parts.join(";")
}

/// Add or remove `bin\shims` on the user's PATH (HKCU\Environment), then tell running
/// programs the environment changed (new terminals pick it up).
pub fn set_path_integration(layout: &Layout, enable: bool) -> Result<()> {
    #[cfg(windows)]
    {
        use anyhow::Context as _;
        use winreg::enums::{RegType, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
        use winreg::{RegKey, RegValue};
        let env = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)
            .context("opening your user environment settings")?;
        let (current, vtype) = match env.get_raw_value("Path") {
            Ok(v) => {
                let units: Vec<u16> = v
                    .bytes
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|u| *u != 0)
                    .collect();
                (String::from_utf16_lossy(&units), v.vtype)
            }
            Err(_) => (String::new(), RegType::REG_EXPAND_SZ),
        };
        let shims = layout.shims().display().to_string();
        let wanted = edit_path(&current, &shims, enable);
        if wanted != current {
            let bytes: Vec<u8> = wanted
                .encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(|u| u.to_le_bytes())
                .collect();
            let vtype = match vtype {
                RegType::REG_SZ => RegType::REG_SZ,
                _ => RegType::REG_EXPAND_SZ,
            };
            env.set_raw_value(
                "Path",
                &RegValue {
                    bytes: bytes.into(),
                    vtype,
                },
            )
            .context("saving your PATH")?;
            broadcast_environment_change();
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (layout, enable);
        anyhow::bail!("PATH integration is only supported on Windows")
    }
}

#[cfg(windows)]
fn broadcast_environment_change() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let name: Vec<u16> = "Environment"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut result = 0usize;
    // SAFETY: a standard broadcast; `name` lives until the call returns.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            name.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            2000,
            &mut result,
        );
    }
}

#[cfg(test)]
mod path_tests {
    use super::edit_path;
    #[test]
    fn path_edits_keep_other_entries() {
        let p = r"C:\Tools;C:\Tomahawk\bin\shims\;%USERPROFILE%\bin";
        assert_eq!(
            edit_path(p, r"C:\Tomahawk\bin\shims", true),
            r"C:\Tomahawk\bin\shims;C:\Tools;%USERPROFILE%\bin"
        );
        assert_eq!(
            edit_path(p, r"C:\Tomahawk\bin\shims", false),
            r"C:\Tools;%USERPROFILE%\bin"
        );
        assert_eq!(edit_path("", r"C:\x", true), r"C:\x");
    }
}
