//! Small helpers shared across the engine.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Create a `Command` that never pops up a console window on Windows.
pub fn command<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Name of an executable on the current platform (`nginx` -> `nginx.exe` on Windows).
pub fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// Path with forward slashes, which nginx and php.ini both accept on Windows.
pub fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// True if something is already listening on 127.0.0.1:port.
pub fn port_in_use(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    if TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok() {
        return true;
    }
    // Also catch listeners bound to 0.0.0.0 that refuse loopback connects.
    TcpListener::bind(("0.0.0.0", port)).is_err()
}

/// Wait until a port accepts connections (or the timeout passes).
pub fn wait_for_port(port: u16, timeout: Duration) -> bool {
    let start = std::time::Instant::now();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    while start.elapsed() < timeout {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

/// Total size of a directory tree in bytes (symlinks not followed).
pub fn dir_size(path: &Path) -> u64 {
    walkdir::WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// Compare dotted version strings numerically ("8.10.0" > "8.9.3").
pub fn cmp_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    parse(a).cmp(&parse(b))
}

/// "8.4.12" -> "8.4"
pub fn minor_of(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// "17.12" -> "17"
pub fn major_of(version: &str) -> String {
    version.split('.').next().unwrap_or(version).to_string()
}

/// A safe folder / host name: lowercase letters, digits and dashes.
pub fn sanitize_site_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if (c == '-' || c == '_' || c == ' ' || c == '.') && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// Run a command and return trimmed stdout, or an error carrying stderr.
pub fn run_capture(cmd: &mut Command) -> anyhow::Result<String> {
    let out = cmd.output()?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    } else {
        let mut msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if msg.is_empty() {
            msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
        }
        anyhow::bail!(
            "{}",
            if msg.is_empty() {
                format!("exited with {}", out.status)
            } else {
                msg
            }
        )
    }
}

/// Find a file by name somewhere below `dir` (shallow, max depth 4).
pub fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    walkdir::WalkDir::new(dir)
        .max_depth(4)
        .into_iter()
        .filter_map(Result::ok)
        .find(|e| {
            e.file_type().is_file() && e.file_name().to_string_lossy().eq_ignore_ascii_case(name)
        })
        .map(|e| e.into_path())
}

/// Quote one argument for a Windows command line (the rules CommandLineToArgvW reads).
pub fn win_quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            c => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// Run a program with administrator rights and wait for it: Windows shows its usual UAC
/// prompt. Returns the program's exit code. Uses ShellExecuteEx ("runas") directly, with no
/// script host in between.
#[cfg(windows)]
pub fn run_elevated(exe: &Path, args: &[&str]) -> anyhow::Result<u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, WaitForSingleObject, INFINITE,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let wide = |s: &std::ffi::OsStr| {
        s.encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let verb = wide(std::ffi::OsStr::new("runas"));
    let file = wide(exe.as_os_str());
    let params: String = args
        .iter()
        .map(|a| win_quote(a))
        .collect::<Vec<_>>()
        .join(" ");
    let params = wide(std::ffi::OsStr::new(&params));
    // SAFETY: SHELLEXECUTEINFOW is plain data; every pointer set below outlives the call.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;
    // SAFETY: info is fully initialised above.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        anyhow::bail!("administrator permission wasn't given");
    }
    if info.hProcess.is_null() {
        anyhow::bail!("Windows didn't start the elevated step");
    }
    let mut code: u32 = 1;
    // SAFETY: hProcess is a valid process handle owned by us until CloseHandle.
    unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(cmp_versions("8.10.0", "8.9.3"), std::cmp::Ordering::Greater);
        assert_eq!(cmp_versions("1.30.9", "1.30.9"), std::cmp::Ordering::Equal);
    }

    #[test]
    fn windows_arguments_are_quoted() {
        assert_eq!(win_quote("enable"), "enable");
        assert_eq!(
            win_quote(r"C:\Tomahawk\tmp\hosts.tomahawk"),
            r"C:\Tomahawk\tmp\hosts.tomahawk"
        );
        assert_eq!(
            win_quote(r"C:\Users\Jo Smith\tmp\"),
            r#""C:\Users\Jo Smith\tmp\\""#
        );
        assert_eq!(win_quote(r#"a"b"#), r#""a\"b""#);
        assert_eq!(win_quote(""), r#""""#);
    }

    #[test]
    fn site_names_are_sanitized() {
        assert_eq!(sanitize_site_name("My Cool_Site!"), "my-cool-site");
        assert_eq!(sanitize_site_name("  --shop.v2-- "), "shop-v2");
    }
}
