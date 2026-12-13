//! A database (and its own user) per site, on PostgreSQL, MariaDB or MySQL, so sites
//! don't all share one database. Uses the engines' own command-line clients
//! (psql, mariadb/mysql) as the local admin user; passwords go in Windows
//! Credential Manager ("Tomahawk databases").

use crate::layout::Layout;
use crate::settings::DbEngine;
use crate::util::{command, exe, run_capture};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;

pub const SECRET_SERVICE: &str = "Tomahawk databases";

/// What Tomahawk remembers about a site's database (stored in settings; no password).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiteDb {
    pub engine: DbEngine,
    pub name: String,
    pub user: String,
}

/// Everything a site needs to connect.
#[derive(Debug, Clone, Serialize)]
pub struct Credentials {
    pub engine: DbEngine,
    pub host: String,
    pub port: u16,
    pub name: String,
    pub user: String,
    pub password: Option<String>,
    /// PDO connection string.
    pub dsn: String,
    /// Opens Adminer already logged in to this database (when Adminer is on).
    pub adminer_url: Option<String>,
}

/// Database and user name for a site: lowercase letters, digits and _.
pub fn name_for(site: &str) -> String {
    let mut n: String = site
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    n = n.trim_matches('_').to_string();
    if n.is_empty() || n.starts_with(|c: char| c.is_ascii_digit()) {
        n = format!("site_{n}");
    }
    n.truncate(48);
    n
}

fn valid_ident(s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 63
        || !s
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        bail!("invalid database name {s:?}");
    }
    Ok(())
}

fn client(engine_dir: &Path, names: &[&str]) -> Result<PathBuf> {
    names
        .iter()
        .map(|n| engine_dir.join("bin").join(exe(n)))
        .find(|p| p.exists())
        .with_context(|| format!("{} was not found in {}", names[0], engine_dir.display()))
}

fn sql(engine: DbEngine, engine_dir: &Path, port: u16, statements: &str) -> Result<String> {
    match engine {
        DbEngine::Postgres => {
            let psql = client(engine_dir, &["psql"])?;
            run_capture(
                command(psql)
                    .args([
                        "-h",
                        "127.0.0.1",
                        "-p",
                        &port.to_string(),
                        "-U",
                        "postgres",
                        "-d",
                        "postgres",
                    ])
                    .args([
                        "-v",
                        "ON_ERROR_STOP=1",
                        "-X",
                        "-q",
                        "-t",
                        "-A",
                        "-c",
                        statements,
                    ])
                    .env("PGCONNECT_TIMEOUT", "5")
                    .stdin(Stdio::null()),
            )
        }
        DbEngine::Mariadb | DbEngine::Mysql => {
            let cli = client(engine_dir, &["mariadb", "mysql"])?;
            run_capture(
                command(cli)
                    .args([
                        "-u",
                        "root",
                        "-h",
                        "127.0.0.1",
                        &format!("--port={port}"),
                        "--connect-timeout=5",
                        "-N",
                        "-B",
                        "-e",
                        statements,
                    ])
                    .stdin(Stdio::null()),
            )
        }
    }
}

/// Create the database and user (or reset the user's password if they exist).
pub fn create(
    engine: DbEngine,
    engine_dir: &Path,
    port: u16,
    name: &str,
    password: &str,
) -> Result<()> {
    valid_ident(name)?;
    if !password.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("unexpected password characters");
    }
    match engine {
        DbEngine::Postgres => {
            sql(engine, engine_dir, port, &format!(
                "DO $$ BEGIN IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{name}') THEN ALTER ROLE \"{name}\" LOGIN PASSWORD '{password}'; ELSE CREATE ROLE \"{name}\" LOGIN PASSWORD '{password}'; END IF; END $$;"
            ))?;
            let exists = sql(
                engine,
                engine_dir,
                port,
                &format!("SELECT 1 FROM pg_database WHERE datname = '{name}'"),
            )?;
            if exists.trim() != "1" {
                // CREATE DATABASE can't run inside DO/transaction blocks.
                sql(engine, engine_dir, port, &format!("CREATE DATABASE \"{name}\" OWNER \"{name}\" ENCODING 'UTF8' TEMPLATE template0"))?;
            } else {
                sql(
                    engine,
                    engine_dir,
                    port,
                    &format!("ALTER DATABASE \"{name}\" OWNER TO \"{name}\""),
                )?;
            }
        }
        DbEngine::Mariadb | DbEngine::Mysql => {
            let mut s = format!("CREATE DATABASE IF NOT EXISTS `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;");
            for host in ["localhost", "127.0.0.1"] {
                s.push_str(&format!(
                    "CREATE USER IF NOT EXISTS '{name}'@'{host}' IDENTIFIED BY '{password}';\
                     ALTER USER '{name}'@'{host}' IDENTIFIED BY '{password}';\
                     GRANT ALL PRIVILEGES ON `{name}`.* TO '{name}'@'{host}';"
                ));
            }
            s.push_str("FLUSH PRIVILEGES;");
            sql(engine, engine_dir, port, &s)?;
        }
    }
    Ok(())
}

/// Permanently delete the database and its user.
pub fn drop(engine: DbEngine, engine_dir: &Path, port: u16, name: &str) -> Result<()> {
    valid_ident(name)?;
    match engine {
        DbEngine::Postgres => {
            sql(
                engine,
                engine_dir,
                port,
                &format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
            )?;
            sql(
                engine,
                engine_dir,
                port,
                &format!("DROP ROLE IF EXISTS \"{name}\""),
            )?;
        }
        DbEngine::Mariadb | DbEngine::Mysql => {
            sql(engine, engine_dir, port, &format!(
                "DROP DATABASE IF EXISTS `{name}`; DROP USER IF EXISTS '{name}'@'localhost'; DROP USER IF EXISTS '{name}'@'127.0.0.1'; FLUSH PRIVILEGES;"
            ))?;
        }
    }
    Ok(())
}

pub fn secret_key(engine: DbEngine, name: &str) -> String {
    format!("{}:{name}", engine.id())
}

pub fn credentials(
    layout: &Layout,
    db: &SiteDb,
    port: u16,
    adminer_host: Option<&str>,
) -> Credentials {
    let password = crate::secrets::get(layout, SECRET_SERVICE, &secret_key(db.engine, &db.name));
    let dsn = match db.engine {
        DbEngine::Postgres => format!("pgsql:host=127.0.0.1;port={port};dbname={}", db.name),
        _ => format!(
            "mysql:host=127.0.0.1;port={port};dbname={};charset=utf8mb4",
            db.name
        ),
    };
    let adminer_url = adminer_host.map(|h| match db.engine {
        DbEngine::Postgres => format!(
            "{h}/?pgsql=127.0.0.1:{port}&username={}&db={}",
            db.user, db.name
        ),
        _ => format!(
            "{h}/?server=127.0.0.1:{port}&username={}&db={}",
            db.user, db.name
        ),
    });
    Credentials {
        engine: db.engine,
        host: "127.0.0.1".into(),
        port,
        name: db.name.clone(),
        user: db.user.clone(),
        password,
        dsn,
        adminer_url,
    }
}

pub fn new_password() -> String {
    let key = rcgen::KeyPair::generate()
        .map(|k| k.serialize_pem())
        .unwrap_or_default();
    let seed = format!(
        "{key}{:?}{}",
        std::time::SystemTime::now(),
        std::process::id()
    );
    crate::install::sha256_bytes(seed.as_bytes())
        .chars()
        .take(32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_identifiers() {
        assert_eq!(name_for("OfflineToyhouse"), "offlinetoyhouse");
        assert_eq!(name_for("e-666"), "e_666");
        assert_eq!(name_for("3DLab"), "site_3dlab");
        assert!(valid_ident(&name_for("Character Hub Site")).is_ok());
        assert!(valid_ident("x\"; DROP").is_err());
    }

    #[test]
    fn passwords_are_alphanumeric() {
        let p = new_password();
        assert_eq!(p.len(), 32);
        assert!(p.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(p, new_password());
    }
}
