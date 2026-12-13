//! Local HTTPS: a private certificate authority, created once per machine,
//! that signs a certificate for each site. Trusting the CA in Windows (one
//! prompt) makes every `https://<site>.test` show a padlock.

use crate::layout::Layout;
use anyhow::{Context, Result};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose,
};
use std::path::PathBuf;
use time::{Duration, OffsetDateTime};

pub fn ca_cert_path(layout: &Layout) -> PathBuf {
    layout.tls().join("ca.crt")
}
fn ca_key_path(layout: &Layout) -> PathBuf {
    layout.tls().join("ca.key")
}

pub fn site_cert_paths(layout: &Layout, domain: &str) -> (PathBuf, PathBuf) {
    let dir = layout.tls().join("sites");
    (
        dir.join(format!("{domain}.crt")),
        dir.join(format!("{domain}.key")),
    )
}

/// Create the CA if it doesn't exist yet. Returns true if it was just created.
pub fn ensure_ca(layout: &Layout) -> Result<bool> {
    if ca_cert_path(layout).exists() && ca_key_path(layout).exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(layout.tls().join("sites"))?;
    let key = KeyPair::generate()?;
    let mut params = CertificateParams::new(Vec::<String>::new())?;
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "local".into());
    params
        .distinguished_name
        .push(DnType::CommonName, format!("Tomahawk Local CA ({host})"));
    params
        .distinguished_name
        .push(DnType::OrganizationName, "Tomahawk development");
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    let now = OffsetDateTime::now_utc();
    params.not_before = now - Duration::days(1);
    params.not_after = now + Duration::days(365 * 10);
    let cert = params.self_signed(&key)?;
    std::fs::write(ca_cert_path(layout), cert.pem())?;
    std::fs::write(ca_key_path(layout), key.serialize_pem())?;
    Ok(true)
}

/// Make sure a site certificate exists, is signed by the current CA and covers `domain`.
pub fn ensure_site_cert(layout: &Layout, domain: &str) -> Result<(PathBuf, PathBuf)> {
    ensure_ca(layout)?;
    let (crt, key) = site_cert_paths(layout, domain);
    let ca_mtime = std::fs::metadata(ca_cert_path(layout))
        .and_then(|m| m.modified())
        .ok();
    let fresh = std::fs::metadata(&crt)
        .and_then(|m| m.modified())
        .ok()
        .is_some_and(|t| {
            ca_mtime.is_none_or(|ca| t >= ca)
                && t.elapsed()
                    .map(|e| e.as_secs() < 300 * 86400)
                    .unwrap_or(false)
        });
    if fresh && key.exists() {
        return Ok((crt, key));
    }

    let ca_key = KeyPair::from_pem(&std::fs::read_to_string(ca_key_path(layout))?)
        .context("reading CA key")?;
    let ca_pem = std::fs::read_to_string(ca_cert_path(layout))?;
    let ca_params =
        CertificateParams::from_ca_cert_pem(&ca_pem).context("reading CA certificate")?;
    let ca_cert = ca_params.self_signed(&ca_key)?;

    let leaf_key = KeyPair::generate()?;
    let mut params = CertificateParams::new(vec![domain.to_string(), format!("*.{domain}")])?;
    params.distinguished_name.push(DnType::CommonName, domain);
    params
        .distinguished_name
        .push(DnType::OrganizationName, "Tomahawk development");
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.use_authority_key_identifier_extension = true;
    let now = OffsetDateTime::now_utc();
    params.not_before = now - Duration::days(1);
    // Browsers reject leaf certificates valid for more than 398 days.
    params.not_after = now + Duration::days(397);
    let cert = params.signed_by(&leaf_key, &ca_cert, &ca_key)?;

    std::fs::write(&crt, format!("{}{}", cert.pem(), ca_pem))?;
    std::fs::write(&key, leaf_key.serialize_pem())?;
    Ok((crt, key))
}

/// Add the CA to the current user's Trusted Root store (Windows shows one confirmation prompt).
pub fn trust_ca(layout: &Layout) -> Result<()> {
    ensure_ca(layout)?;
    #[cfg(windows)]
    {
        let ca = ca_cert_path(layout);
        crate::util::run_capture(
            crate::util::command("certutil")
                .args(["-user", "-addstore", "Root"])
                .arg(&ca),
        )
        .context("Windows did not add the certificate (the prompt may have been declined)")?;
        let _ = firefox_for_current_user();
        Ok(())
    }
    #[cfg(not(windows))]
    {
        anyhow::bail!(
            "trusting the CA is only automated on Windows; import {} manually",
            ca_cert_path(layout).display()
        )
    }
}

const FIREFOX_PREF: &str = "user_pref(\"security.enterprise_roots.enabled\", true);";

/// Firefox keeps its own certificate store. Setting `security.enterprise_roots.enabled`
/// in each profile's user.js makes it trust certificates from the Windows store,
/// including Tomahawk's CA. Takes effect when Firefox restarts. Returns the number
/// of profiles changed.
pub fn firefox_use_windows_roots(profiles_dir: &std::path::Path) -> Result<usize> {
    let mut changed = 0;
    for e in std::fs::read_dir(profiles_dir)?.filter_map(Result::ok) {
        if !e.path().join("prefs.js").exists() {
            continue;
        }
        let user_js = e.path().join("user.js");
        let current = std::fs::read_to_string(&user_js).unwrap_or_default();
        if current.contains("security.enterprise_roots.enabled") {
            continue;
        }
        let mut text = current;
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("// Added by Tomahawk: trust certificates from the Windows store (local HTTPS sites).\n");
        text.push_str(FIREFOX_PREF);
        text.push('\n');
        std::fs::write(&user_js, text)?;
        changed += 1;
    }
    Ok(changed)
}

/// Apply [`firefox_use_windows_roots`] to the current Windows user's Firefox profiles.
pub fn firefox_for_current_user() -> Result<usize> {
    let appdata = std::env::var_os("APPDATA").ok_or_else(|| anyhow::anyhow!("APPDATA not set"))?;
    let dir = std::path::Path::new(&appdata)
        .join("Mozilla")
        .join("Firefox")
        .join("Profiles");
    if !dir.is_dir() {
        return Ok(0);
    }
    firefox_use_windows_roots(&dir)
}

/// Remove the CA from the Windows user store.
pub fn untrust_ca(layout: &Layout) -> Result<()> {
    #[cfg(windows)]
    {
        let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "local".into());
        let _ = layout;
        crate::util::run_capture(
            crate::util::command("certutil")
                .args(["-user", "-delstore", "Root"])
                .arg(format!("Tomahawk Local CA ({host})")),
        )?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = layout;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firefox_profiles_get_pref_once() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("abc.default-release");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("prefs.js"), "").unwrap();
        std::fs::create_dir_all(t.path().join("not-a-profile")).unwrap();
        assert_eq!(firefox_use_windows_roots(t.path()).unwrap(), 1);
        assert_eq!(firefox_use_windows_roots(t.path()).unwrap(), 0);
        assert!(std::fs::read_to_string(p.join("user.js"))
            .unwrap()
            .contains("enterprise_roots.enabled\", true"));
    }

    #[test]
    fn issues_site_cert_signed_by_ca() {
        let t = tempfile::tempdir().unwrap();
        let layout = Layout::new(t.path());
        assert!(ensure_ca(&layout).unwrap());
        assert!(!ensure_ca(&layout).unwrap());
        let (crt, key) = ensure_site_cert(&layout, "shop.test").unwrap();
        let pem = std::fs::read_to_string(crt).unwrap();
        assert_eq!(
            pem.matches("BEGIN CERTIFICATE").count(),
            2,
            "leaf + CA chain"
        );
        assert!(std::fs::read_to_string(key)
            .unwrap()
            .contains("PRIVATE KEY"));
    }
}
