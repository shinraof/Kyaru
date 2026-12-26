use std::io::BufReader;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::Utc;
use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose,
    SanType, PKCS_ECDSA_P256_SHA256,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::{ClientConfig, DigitallySignedStruct, Error as TlsError, ServerConfig, SignatureScheme};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::config::{load_host_identity, save_host_identity, HostIdentity};

pub fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[allow(deprecated)]
pub fn ensure_rustls_crypto_provider() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[allow(deprecated)]
pub fn ring_crypto_provider() -> Arc<CryptoProvider> {
    ensure_rustls_crypto_provider();
    Arc::new(rustls::crypto::ring::default_provider())
}

pub fn compute_cert_fingerprint_hex(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

pub fn short_fingerprint(full_hex: &str) -> String {
    full_hex.chars().take(16).collect()
}

pub fn normalize_fingerprint(raw: &str) -> Result<String, String> {
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| *c != ':' && !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if clean.len() != 64 || !clean.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("Certificate fingerprint must be a 64-character SHA-256 hex string".into());
    }
    Ok(clean)
}

pub fn generate_self_signed_identity(
    existing_host_id: Option<&str>,
    extra_san_ips: &[std::net::IpAddr],
) -> Result<HostIdentity, String> {
    let host_id = existing_host_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, format!("kyaru-connect-{host_id}"));
    dn.push(DnType::OrganizationName, "Kyaru Connect");
    params.distinguished_name = dn;

    // 10-year self-signed identity (clients pin the SHA-256 fingerprint directly).
    params.not_before = rcgen::date_time_ymd(2024, 1, 1);
    params.not_after = rcgen::date_time_ymd(2036, 12, 31);
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];

    params.subject_alt_names.push(SanType::DnsName(
        "localhost"
            .try_into()
            .map_err(|e| format!("Invalid SAN DNS: {e}"))?,
    ));
    params.subject_alt_names.push(SanType::DnsName(
        "kyaru.local"
            .try_into()
            .map_err(|e| format!("Invalid SAN DNS: {e}"))?,
    ));
    params
        .subject_alt_names
        .push(SanType::IpAddress(std::net::IpAddr::V4(
            std::net::Ipv4Addr::LOCALHOST,
        )));
    params
        .subject_alt_names
        .push(SanType::IpAddress(std::net::IpAddr::V6(
            std::net::Ipv6Addr::LOCALHOST,
        )));
    for ip in extra_san_ips {
        let san = SanType::IpAddress(*ip);
        if !params.subject_alt_names.contains(&san) {
            params.subject_alt_names.push(san);
        }
    }

    let key_pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .map_err(|e| format!("Failed generating ECDSA P-256 keypair: {e}"))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|e| format!("Failed generating self-signed certificate: {e}"))?;

    let der = cert.der();
    let cert_sha256_hex = compute_cert_fingerprint_hex(der.as_ref());
    let cert_pem = cert.pem();
    let key_pem = key_pair.serialize_pem();

    Ok(HostIdentity {
        host_id,
        cert_pem,
        key_pem,
        cert_sha256_hex,
        created_at_ms: Utc::now().timestamp_millis(),
    })
}

pub fn load_or_create_host_identity(
    app_data_dir: &std::path::Path,
) -> Result<HostIdentity, String> {
    if let Some(existing) = load_host_identity(app_data_dir) {
        if parse_identity_certs_and_key(&existing).is_ok() {
            return Ok(existing);
        }
    }
    let identity = generate_self_signed_identity(None, &[])?;
    save_host_identity(app_data_dir, &identity)?;
    Ok(identity)
}

pub fn regenerate_host_identity(
    app_data_dir: &std::path::Path,
    preserve_host_id: Option<&str>,
) -> Result<HostIdentity, String> {
    let identity = generate_self_signed_identity(preserve_host_id, &[])?;
    save_host_identity(app_data_dir, &identity)?;
    Ok(identity)
}

pub fn parse_identity_certs_and_key(
    identity: &HostIdentity,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), String> {
    let mut cert_reader = BufReader::new(identity.cert_pem.as_bytes());
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut cert_reader)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Invalid host cert PEM: {e}"))?;
    if certs.is_empty() {
        return Err("Host identity contains no certificate".into());
    }

    let mut key_reader = BufReader::new(identity.key_pem.as_bytes());
    let key = rustls_pemfile::private_key(&mut key_reader)
        .map_err(|e| format!("Invalid host private key PEM: {e}"))?
        .ok_or_else(|| "Host identity contains no private key".to_string())?;

    Ok((certs, key))
}

pub fn build_server_config(identity: &HostIdentity) -> Result<Arc<ServerConfig>, String> {
    ensure_rustls_crypto_provider();
    let (certs, key) = parse_identity_certs_and_key(identity)?;
    let mut cfg = ServerConfig::builder_with_provider(ring_crypto_provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS protocol config error: {e}"))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("Failed configuring TLS server cert: {e}"))?;
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

#[derive(Debug)]
enum PinMode {
    Exact(String),
    TofuCapture(Arc<Mutex<Option<String>>>),
}

/// Custom rustls verifier that validates TLS handshake signatures cryptographically
/// while pinning the server's end-entity certificate directly by SHA-256 fingerprint
/// (or capturing it on first-contact TOFU during explicit pairing flows).
#[derive(Debug)]
struct PinnedFingerprintVerifier {
    mode: PinMode,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedFingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let actual = compute_cert_fingerprint_hex(end_entity.as_ref());
        match &self.mode {
            PinMode::Exact(expected) => {
                if constant_time_eq_bytes(actual.as_bytes(), expected.as_bytes()) {
                    Ok(ServerCertVerified::assertion())
                } else {
                    Err(TlsError::General(format!(
                        "Kyaru Connect certificate fingerprint mismatch (expected {}, got {})",
                        short_fingerprint(expected),
                        short_fingerprint(&actual)
                    )))
                }
            }
            PinMode::TofuCapture(slot) => {
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(actual);
                }
                Ok(ServerCertVerified::assertion())
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub fn build_pinned_tls_client_config(expected_fingerprint: &str) -> Result<ClientConfig, String> {
    let normalized = normalize_fingerprint(expected_fingerprint)?;
    let provider = ring_crypto_provider();
    let verifier = Arc::new(PinnedFingerprintVerifier {
        mode: PinMode::Exact(normalized),
        provider: provider.clone(),
    });
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS client protocol error: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    // reqwest is built without the `http2` feature; advertise HTTP/1.1 only so
    // TLS peers and reverse proxies never negotiate h2 over an HTTP/1.1 client.
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(cfg)
}

pub fn build_pinned_http_client(
    expected_fingerprint: &str,
    timeout: Duration,
) -> Result<reqwest::Client, String> {
    let tls_cfg = build_pinned_tls_client_config(expected_fingerprint)?;
    reqwest::Client::builder()
        .use_preconfigured_tls(tls_cfg)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .build()
        .map_err(|e| format!("Failed building pinned HTTPS client: {e}"))
}

pub fn build_pinned_streaming_client(expected_fingerprint: &str) -> Result<reqwest::Client, String> {
    let tls_cfg = build_pinned_tls_client_config(expected_fingerprint)?;
    reqwest::Client::builder()
        .use_preconfigured_tls(tls_cfg)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .build()
        .map_err(|e| format!("Failed building pinned streaming HTTPS client: {e}"))
}

pub type TofuFingerprintSlot = Arc<Mutex<Option<String>>>;

pub fn build_tofu_http_client(
    timeout: Duration,
) -> Result<(reqwest::Client, TofuFingerprintSlot), String> {
    let captured = Arc::new(Mutex::new(None));
    let provider = ring_crypto_provider();
    let verifier = Arc::new(PinnedFingerprintVerifier {
        mode: PinMode::TofuCapture(captured.clone()),
        provider: provider.clone(),
    });
    let mut tls_cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS TOFU client protocol error: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    tls_cfg.alpn_protocols = vec![b"http/1.1".to_vec()];

    let client = reqwest::Client::builder()
        .use_preconfigured_tls(tls_cfg)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .build()
        .map_err(|e| format!("Failed building TOFU HTTPS client: {e}"))?;

    Ok((client, captured))
}
