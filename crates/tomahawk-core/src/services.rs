//! Starting and stopping Nginx, PHP FastCGI workers and the databases.

use crate::catalog::ComponentKind;
use crate::layout::Layout;
use crate::settings::{DbEngine, Settings};
use crate::util::{command, exe, port_in_use, run_capture, slash, wait_for_port};
use anyhow::{bail, Context, Result};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::Duration;

fn log_file(layout: &Layout, name: &str) -> Result<(Stdio, Stdio)> {
    std::fs::create_dir_all(layout.logs())?;
    let f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(layout.logs().join(format!("{name}.log")))?;
    let g = f.try_clone()?;
    Ok((Stdio::from(f), Stdio::from(g)))
}

/// Explain a busy port in plain words.
fn ensure_port_free(port: u16, what: &str) -> Result<()> {
    if port_in_use(port) {
        let hint = match port {
            80 | 443 => " (often IIS, Skype, or another local server such as XAMPP; stop it or change the port in Settings)",
            5432 => " (another PostgreSQL may be running as a Windows service)",
            3306 | 3307 => " (another MySQL/MariaDB may be running as a Windows service)",
            _ => "",
        };
        bail!("port {port} needed by {what} is already in use{hint}");
    }
    Ok(())
}

// ------------------------------------------------------------------ Nginx

pub fn nginx_exe(dir: &Path) -> PathBuf {
    dir.join(exe("nginx"))
}

fn nginx_base(layout: &Layout, dir: &Path) -> std::process::Command {
    let mut c = command(nginx_exe(dir));
    c.current_dir(dir)
        .arg("-p")
        .arg(format!("{}/", slash(&layout.nginx_prefix())))
        .arg("-c")
        .arg(slash(&crate::nginx::main_conf_path(layout)));
    c
}

pub fn nginx_test(layout: &Layout, dir: &Path) -> Result<()> {
    let out = nginx_base(layout, dir)
        .arg("-t")
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        bail!("nginx configuration problem:\n{}", msg.trim());
    }
    Ok(())
}

pub fn nginx_start(layout: &Layout, settings: &Settings, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(layout.nginx_prefix().join("logs"))?;
    std::fs::create_dir_all(layout.nginx_prefix().join("temp"))?;
    ensure_port_free(settings.http_port, "Nginx")?;
    if settings.https_default || settings.sites.values().any(|o| o.https == Some(true)) {
        ensure_port_free(settings.https_port, "Nginx (HTTPS)")?;
    }
    nginx_test(layout, dir)?;
    let (o, e) = log_file(layout, "nginx")?;
    nginx_base(layout, dir)
        .stdin(Stdio::null())
        .stdout(o)
        .stderr(e)
        .spawn()
        .context("starting nginx")?;
    if !wait_for_port(settings.http_port, Duration::from_secs(8)) {
        bail!(
            "nginx did not start listening on port {}; see logs\\nginx-error.log",
            settings.http_port
        );
    }
    Ok(())
}

pub fn nginx_reload(layout: &Layout, dir: &Path) -> Result<()> {
    nginx_test(layout, dir)?;
    run_capture(
        nginx_base(layout, dir)
            .args(["-s", "reload"])
            .stdin(Stdio::null()),
    )?;
    Ok(())
}

pub fn nginx_stop(layout: &Layout, dir: &Path) -> Result<()> {
    let _ = nginx_base(layout, dir)
        .args(["-s", "quit"])
        .stdin(Stdio::null())
        .output();
    Ok(())
}

// ------------------------------------------------------------------ PHP

pub const PHP_MAX_REQUESTS: &str = "500";

pub fn php_cgi_exe(layout: &Layout, version: &str) -> PathBuf {
    crate::php::php_dir(layout, version).join(exe("php-cgi"))
}

/// Start one php-cgi worker. php-cgi can't fork on Windows, so Tomahawk runs
/// several workers per version and nginx balances across them.
/// `ini` are extra php.ini settings for this worker only (`-d name=value`), used for
/// sites whose .htaccess sets PHP options, so they never leak into other sites.
pub fn php_worker_start(
    layout: &Layout,
    version: &str,
    port: u16,
    ini_args: &[(String, String)],
) -> Result<Child> {
    let dir = crate::php::php_dir(layout, version);
    let ini = crate::php::ensure_ini(layout, version, false)?;
    let (o, e) = log_file(layout, &format!("php-{version}"))?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![dir.clone()];
    paths.extend(std::env::split_paths(&path));
    let child = command(php_cgi_exe(layout, version))
        .current_dir(&dir)
        .arg("-b")
        .arg(format!("127.0.0.1:{port}"))
        .arg("-c")
        .arg(&ini)
        .args(
            ini_args
                .iter()
                .flat_map(|(k, v)| ["-d".to_string(), format!("{k}={v}")]),
        )
        // Each worker exits after this many requests (bounding memory leaks);
        // Tomahawk's watchdog starts a replacement on the same port within a second.
        .env("PHP_FCGI_MAX_REQUESTS", PHP_MAX_REQUESTS)
        .env("PATH", std::env::join_paths(paths)?)
        .stdin(Stdio::null())
        .stdout(o)
        .stderr(e)
        .spawn()
        .with_context(|| format!("starting PHP {version}"))?;
    Ok(child)
}

// ------------------------------------------------------------------ databases

pub fn db_dir(layout: &Layout, engine: DbEngine, version: &str) -> PathBuf {
    layout.component_version_dir(engine.kind(), version)
}

/// Data directory, one per major version so upgrades don't clobber data.
pub fn db_data_dir(layout: &Layout, engine: DbEngine, version: &str) -> PathBuf {
    let key = match engine {
        DbEngine::Postgres => crate::util::major_of(version),
        _ => crate::util::minor_of(version),
    };
    layout.data().join(engine.id()).join(key)
}

fn bin_of(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .map(|n| dir.join("bin").join(exe(n)))
        .find(|p| p.exists())
}

pub fn db_initialized(layout: &Layout, engine: DbEngine, version: &str) -> bool {
    let data = db_data_dir(layout, engine, version);
    match engine {
        DbEngine::Postgres => data.join("PG_VERSION").exists(),
        _ => data.join("mysql").is_dir(),
    }
}

fn my_ini(layout: &Layout, engine: DbEngine, version: &str, port: u16) -> Result<PathBuf> {
    let dir = layout.etc().join(engine.id());
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("my-{}.ini", crate::util::minor_of(version)));
    let data = db_data_dir(layout, engine, version);
    let base = db_dir(layout, engine, version);
    let text = format!(
        "# Generated by Tomahawk\n[mysqld]\nbasedir=\"{base}\"\ndatadir=\"{data}\"\nport={port}\nbind-address=127.0.0.1\n\
         character-set-server=utf8mb4\ncollation-server=utf8mb4_unicode_ci\nmax_allowed_packet=256M\n\
         log-error=\"{log}\"\n\n[client]\nport={port}\nhost=127.0.0.1\ndefault-character-set=utf8mb4\n",
        base = slash(&base),
        data = slash(&data),
        log = slash(&layout.logs().join(format!("{}.log", engine.id()))),
    );
    std::fs::write(&path, text)?;
    Ok(path)
}

pub fn db_init(layout: &Layout, engine: DbEngine, version: &str, port: u16) -> Result<()> {
    if db_initialized(layout, engine, version) {
        return Ok(());
    }
    let dir = db_dir(layout, engine, version);
    let data = db_data_dir(layout, engine, version);
    std::fs::create_dir_all(data.parent().unwrap_or(&data))?;
    match engine {
        DbEngine::Postgres => {
            let initdb =
                bin_of(&dir, &["initdb"]).context("initdb not found in the PostgreSQL download")?;
            run_capture(
                command(initdb)
                    .arg("-D")
                    .arg(&data)
                    .args(["-U", "postgres", "-A", "trust", "-E", "UTF8", "--locale=C"])
                    .stdin(Stdio::null()),
            )
            .context("initializing PostgreSQL data directory")?;
        }
        DbEngine::Mariadb => {
            let tool = bin_of(&dir, &["mariadb-install-db", "mysql_install_db"])
                .context("mariadb-install-db not found in the MariaDB download")?;
            run_capture(
                command(tool)
                    .arg(format!("--datadir={}", data.display()))
                    .arg(format!("--port={port}"))
                    .stdin(Stdio::null()),
            )
            .context("initializing MariaDB data directory")?;
        }
        DbEngine::Mysql => {
            let ini = my_ini(layout, engine, version, port)?;
            std::fs::create_dir_all(&data)?;
            // --initialize refuses a non-empty datadir; it was just created empty.
            let _ = std::fs::remove_dir(&data);
            let mysqld =
                bin_of(&dir, &["mysqld"]).context("mysqld not found in the MySQL download")?;
            run_capture(
                command(mysqld)
                    .arg(format!("--defaults-file={}", ini.display()))
                    .args(["--initialize-insecure", "--console"])
                    .stdin(Stdio::null()),
            )
            .context("initializing MySQL data directory")?;
        }
    }
    Ok(())
}

pub fn db_start(layout: &Layout, engine: DbEngine, version: &str, port: u16) -> Result<()> {
    ensure_port_free(port, engine.label())?;
    db_init(layout, engine, version, port)?;
    let dir = db_dir(layout, engine, version);
    let data = db_data_dir(layout, engine, version);
    match engine {
        DbEngine::Postgres => {
            let pg_ctl = bin_of(&dir, &["pg_ctl"]).context("pg_ctl not found")?;
            // Output goes to a log file: pg_ctl's child would otherwise hold our pipes open.
            let (o, e) = log_file(layout, "postgres-ctl")?;
            let status = command(pg_ctl)
                .arg("-D")
                .arg(&data)
                .arg("-l")
                .arg(layout.logs().join("postgres.log"))
                .arg("-o")
                .arg(format!("-p {port} -h 127.0.0.1"))
                .args(["-w", "-t", "60", "start"])
                .stdin(Stdio::null())
                .stdout(o)
                .stderr(e)
                .status()?;
            if !status.success() {
                bail!("PostgreSQL failed to start; see logs\\postgres.log");
            }
        }
        DbEngine::Mariadb | DbEngine::Mysql => {
            let ini = my_ini(layout, engine, version, port)?;
            let server = bin_of(&dir, &["mariadbd", "mysqld"])
                .context("database server executable not found")?;
            let (o, e) = log_file(layout, &format!("{}-console", engine.id()))?;
            command(server)
                .arg(format!("--defaults-file={}", ini.display()))
                .current_dir(&dir)
                .stdin(Stdio::null())
                .stdout(o)
                .stderr(e)
                .spawn()?;
            if !wait_for_port(port, Duration::from_secs(30)) {
                bail!(
                    "{} did not start; see logs\\{}.log",
                    engine.label(),
                    engine.id()
                );
            }
        }
    }
    Ok(())
}

pub fn db_stop(layout: &Layout, engine: DbEngine, version: &str, port: u16) -> Result<()> {
    let dir = db_dir(layout, engine, version);
    match engine {
        DbEngine::Postgres => {
            let pg_ctl = bin_of(&dir, &["pg_ctl"]).context("pg_ctl not found")?;
            let _ = command(pg_ctl)
                .arg("-D")
                .arg(db_data_dir(layout, engine, version))
                .args(["-m", "fast", "-w", "-t", "30", "stop"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        DbEngine::Mariadb | DbEngine::Mysql => {
            if let Some(admin) = bin_of(&dir, &["mariadb-admin", "mysqladmin"]) {
                let _ = command(admin)
                    .args(["-u", "root", "-h", "127.0.0.1"])
                    .arg(format!("--port={port}"))
                    .arg("shutdown")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }
    Ok(())
}

/// Connection details shown in the UI.
pub fn db_connection_hint(engine: DbEngine, port: u16) -> String {
    match engine {
        DbEngine::Postgres => format!("host 127.0.0.1 · port {port} · user postgres · no password"),
        _ => format!("host 127.0.0.1 · port {port} · user root · no password"),
    }
}

/// The directory whose processes belong to a component version (for status and resource use).
pub fn component_root(layout: &Layout, kind: ComponentKind, version: &str) -> PathBuf {
    layout.component_version_dir(kind, version)
}
