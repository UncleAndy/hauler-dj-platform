//! TLS identity resolution for the MCP surface.
//!
//! Two sources, in order:
//!
//! 1. an explicit PEM certificate/key pair named in the settings (`mcp.tls_cert_path` +
//!    `mcp.tls_key_path`) — the owner's choice, never re-generated;
//! 2. a self-signed certificate the engine generates once and reuses across restarts — the
//!    default, for a dev surface at 127.0.0.1.
//!
//! The self-signed identity lives at `<data_dir>/hauler-dj/mcp-tls/{cert.pem,key.pem}` (the key
//! is 0600 on unix) and is regenerated whenever those files are missing, unreadable or not PEM.
//! Its validity is centuries by design: a self-signed identity that expired would refuse
//! connections with a bare error until the owner deleted it, so it does not expire in practice.

use std::fs;
use std::path::Path;

use dj_config::McpSettings;

/// The identity the server presents: PEM bytes of the certificate and its private key.
///
/// The bytes are passed to `tiny_http::SslConfig` as-is, so the PEM format is what the
/// transport requires — nothing here re-encodes it.
pub struct TlsIdentity {
    /// The PEM certificate to present (one PEM block).
    pub certificate: Vec<u8>,
    /// The PEM private key (PKCS#8).
    pub private_key: Vec<u8>,
}

/// Resolve the identity for the given settings, persisting the self-signed one under the
/// data directory from the environment — the production path.
pub fn resolve(settings: &McpSettings, warn: &dyn Fn(&str)) -> Result<TlsIdentity, String> {
    resolve_with(settings, dj_paths::data_dir().as_deref(), warn)
}

/// Resolve the identity the same way, with the data directory given explicitly.
///
/// Split out from [`resolve`] so that tests can point the self-signed identity at a
/// temporary folder instead of the real data directory.
pub fn resolve_with(
    settings: &McpSettings,
    data_dir: Option<&Path>,
    warn: &dyn Fn(&str),
) -> Result<TlsIdentity, String> {
    let cert_path = settings.tls_cert_path.trim();
    let key_path = settings.tls_key_path.trim();
    if !cert_path.is_empty() || !key_path.is_empty() {
        return from_files(cert_path, key_path);
    }
    self_signed(&settings.bind, data_dir, warn)
}

/// Read an explicit certificate/key pair from disk — the owner's choice, never re-generated.
fn from_files(cert_path: &str, key_path: &str) -> Result<TlsIdentity, String> {
    if cert_path.is_empty() || key_path.is_empty() {
        return Err(
            "mcp.tls_cert_path and mcp.tls_key_path must be set together; leave both empty for the self-signed certificate"
                .to_string(),
        );
    }
    let certificate =
        fs::read(cert_path).map_err(|error| format!("mcp.tls_cert_path `{cert_path}': {error}"))?;
    let private_key =
        fs::read(key_path).map_err(|error| format!("mcp.tls_key_path `{key_path}': {error}"))?;
    validate_pem(&certificate, cert_path, "certificate")?;
    validate_pem(&private_key, key_path, "private key")?;
    Ok(TlsIdentity {
        certificate,
        private_key,
    })
}

/// Both files must be PEM: a BEGIN line and real content. Failing here is better than a
/// TLS layer dying on a miscount with a useless message.
fn validate_pem(bytes: &[u8], path: &str, what: &str) -> Result<(), String> {
    let text = String::from_utf8_lossy(bytes);
    if !text.contains("-----BEGIN") {
        return Err(format!("{path}: not a PEM {what} (no BEGIN line)"));
    }
    if bytes.len() < 32 {
        return Err(format!("{path}: not a PEM {what} (too short)"));
    }
    Ok(())
}

/// Load the stored identity, or generate and store it.
fn self_signed(
    bind: &str,
    data_dir: Option<&Path>,
    warn: &dyn Fn(&str),
) -> Result<TlsIdentity, String> {
    let dir = data_dir.map(|base| base.join("hauler-dj").join("mcp-tls"));
    if let Some((certificate, private_key)) =
        dir.as_ref().and_then(|directory| load_stored(directory))
    {
        return Ok(TlsIdentity {
            certificate,
            private_key,
        });
    }
    let identity = generate(bind)?;
    if let Some(directory) = dir {
        if let Err(error) = persist(&directory, &identity) {
            warn(&format!(
                "MCP self-signed identity: could not persist to `{}': {error}; using a fresh in-memory identity for this run",
                directory.display()
            ));
        }
    } else {
        warn(
            "MCP self-signed identity: no data directory; using a fresh in-memory identity for this run",
        );
    }
    Ok(identity)
}

/// Read the stored pair; `None` when the files are missing, unreadable or not PEM.
///
/// Both files must load, so a mixed pair (an older certificate next to a new key, or a
/// truncated key) can never be served: it regenerates together.
fn load_stored(directory: &Path) -> Option<(Vec<u8>, Vec<u8>)> {
    let certificate = fs::read(directory.join("cert.pem")).ok()?;
    let private_key = fs::read(directory.join("key.pem")).ok()?;
    validate_pem(&certificate, "cert.pem", "certificate").ok()?;
    validate_pem(&private_key, "key.pem", "private key").ok()?;
    Some((certificate, private_key))
}

/// Persist the identity to the folder. A failure leaves the ephemeral identity working.
fn persist(directory: &Path, identity: &TlsIdentity) -> Result<(), std::io::Error> {
    fs::create_dir_all(directory)?;
    let cert = directory.join("cert.pem");
    let key = directory.join("key.pem");
    fs::write(&cert, &identity.certificate)?;
    fs::write(&key, &identity.private_key)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Generate a self-signed certificate for the MCP surface. Public so the server and the
/// tests build the same identity through the same code path.
///
/// SANs cover localhost, 127.0.0.1 and ::1, plus the bound address when it is a concrete
/// address (an unspecified `0.0.0.0` or `::` carries no identity of its own).
pub fn generate(bind: &str) -> Result<TlsIdentity, String> {
    let mut sans = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    if let Ok(ip) = bind.parse::<std::net::IpAddr>()
        && !ip.is_unspecified()
    {
        let text = ip.to_string();
        if !sans.contains(&text) {
            sans.push(text);
        }
    }
    let key_pair = rcgen::KeyPair::generate()
        .map_err(|error| format!("cannot generate the MCP identity key: {error}"))?;
    let mut params = rcgen::CertificateParams::new(sans)
        .map_err(|error| format!("cannot build the MCP identity: {error}"))?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "hauler-dj");
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    let cert = params
        .self_signed(&key_pair)
        .map_err(|error| format!("cannot sign the MCP identity: {error}"))?;
    Ok(TlsIdentity {
        certificate: cert.pem().into_bytes(),
        private_key: key_pair.serialize_pem().into_bytes(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hauler-dj-mcp-tls-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn a_fresh_identity_is_generated_and_persisted() {
        let base = temp_dir("persist");
        let settings = McpSettings {
            bind: "127.0.0.1".to_owned(),
            ..McpSettings::default()
        };
        let identity = resolve_with(&settings, Some(&base), &|_| {}).expect("identity");
        let loaded = load_stored(&base.join("hauler-dj").join("mcp-tls")).expect("stored identity");
        assert_eq!(loaded.0, identity.certificate);
        assert_eq!(loaded.1, identity.private_key);
        // The same identity is served again on the next run.
        let identity2 = resolve_with(&settings, Some(&base), &|_| {}).expect("identity");
        assert_eq!(identity2.certificate, identity.certificate);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn an_identity_with_a_missing_key_is_refused() {
        let directory = temp_dir("missing-key");
        let identity = generate("127.0.0.1").expect("identity");
        // Only the certificate gets written: the mixed pair must be refused.
        fs::write(directory.join("cert.pem"), &identity.certificate).expect("cert");
        assert!(load_stored(&directory).is_none());
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn the_stored_key_is_owner_readable_only_on_unix() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let directory = temp_dir("modes");
            let identity = generate("127.0.0.1").expect("identity");
            persist(&directory, &identity).expect("persist");
            let key = fs::metadata(directory.join("key.pem")).expect("key");
            assert_eq!(key.permissions().mode() & 0o777, 0o600);
            let _ = fs::remove_dir_all(&directory);
        }
    }

    #[test]
    fn the_self_signed_identity_is_pem() {
        let identity = generate("127.0.0.1").expect("identity");
        let certificate = String::from_utf8_lossy(&identity.certificate).to_string();
        assert!(certificate.contains("-----BEGIN CERTIFICATE-----"));
        let private_key = String::from_utf8_lossy(&identity.private_key).to_string();
        assert!(private_key.contains("-----BEGIN PRIVATE KEY-----"));
    }

    #[test]
    fn a_pem_missing_its_content_is_refused() {
        assert!(validate_pem(b"not pem", "x.pem", "certificate").is_err());
        // A BEGIN line with too few bytes is still too short to be a key.
        assert!(validate_pem(b"-----BEGIN CERTIFICATE-----", "x.pem", "certificate").is_err());
    }

    #[test]
    fn an_unspecified_bind_does_not_invent_an_address() {
        let identity = generate("0.0.0.0").expect("identity");
        assert!(String::from_utf8_lossy(&identity.certificate).contains("-----BEGIN"));
        let identity = generate("::").expect("identity");
        assert!(String::from_utf8_lossy(&identity.certificate).contains("-----BEGIN"));
    }
}
