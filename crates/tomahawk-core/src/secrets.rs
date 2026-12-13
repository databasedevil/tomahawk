//! Secrets (bot tokens, database passwords) in Windows Credential Manager.
//! Off Windows (development only) they go in a private file under etc\.

use crate::layout::Layout;
#[cfg(windows)]
use anyhow::Context;
use anyhow::Result;

pub fn set(layout: &Layout, service: &str, key: &str, secret: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let _ = layout;
        keyring::Entry::new(service, key)?
            .set_password(secret)
            .context("saving to Windows Credential Manager")?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let mut all = file_secrets(layout);
        all.insert(format!("{service}/{key}"), secret.to_string());
        write_file_secrets(layout, &all)
    }
}

pub fn get(layout: &Layout, service: &str, key: &str) -> Option<String> {
    #[cfg(windows)]
    {
        let _ = layout;
        keyring::Entry::new(service, key).ok()?.get_password().ok()
    }
    #[cfg(not(windows))]
    {
        file_secrets(layout)
            .get(&format!("{service}/{key}"))
            .cloned()
    }
}

pub fn delete(layout: &Layout, service: &str, key: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let _ = layout;
        match keyring::Entry::new(service, key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    #[cfg(not(windows))]
    {
        let mut all = file_secrets(layout);
        all.remove(&format!("{service}/{key}"));
        write_file_secrets(layout, &all)
    }
}

#[cfg(not(windows))]
fn file_secrets(layout: &Layout) -> std::collections::BTreeMap<String, String> {
    std::fs::read_to_string(layout.etc().join("secrets.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn write_file_secrets(
    layout: &Layout,
    all: &std::collections::BTreeMap<String, String>,
) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(layout.etc())?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(layout.etc().join("secrets.json"))?;
    f.write_all(serde_json::to_string(all)?.as_bytes())?;
    Ok(())
}
