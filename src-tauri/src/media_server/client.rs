use std::net::IpAddr;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::redirect::Policy;
use reqwest::Client;
use url::Url;

use crate::db::error::DbError;

pub const MAX_API_JSON_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SUBTITLE_DOWNLOAD_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_POSTER_DOWNLOAD_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
struct OriginKey {
    scheme: String,
    host: String,
    port: u16,
}

fn origin_key(url: &Url) -> Option<OriginKey> {
    let scheme = url.scheme().to_ascii_lowercase();
    let host = url.host_str()?.to_ascii_lowercase();
    let port = url.port_or_known_default()?;
    Some(OriginKey { scheme, host, port })
}

fn is_cloud_metadata_host(host: &str) -> bool {
    let clean = host.trim_matches(|c| c == '[' || c == ']');
    if clean.eq_ignore_ascii_case("metadata.google.internal") {
        return true;
    }
    if let Ok(ip) = clean.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                o[0] == 169 && o[1] == 254
            }
            IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
        };
    }
    false
}

/// Validates and normalizes a user-configured self-hosted Jellyfin or Plex server URL.
/// Intentionally permits LAN, Tailscale, and loopback addresses while rejecting
/// non-HTTP(S) schemes, embedded credentials, query/fragments, and cloud metadata IPs.
pub fn validate_and_normalize_server_url(raw: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation("Server URL cannot be empty".into()));
    }
    let mut parsed = Url::parse(trimmed)
        .map_err(|e| DbError::Validation(format!("Invalid server URL: {e}")))?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(DbError::Validation(
            "Server URL must start with http:// or https://".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(DbError::Validation(
            "Server URL must not contain embedded username or password".into(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(DbError::Validation(
            "Server URL must not contain query parameters or fragments".into(),
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| DbError::Validation("Server URL must include a host".into()))?;
    if is_cloud_metadata_host(host) {
        return Err(DbError::Validation(
            "Link-local metadata addresses are not allowed".into(),
        ));
    }

    let trimmed_path = parsed.path().trim_end_matches('/').to_string();
    parsed.set_path(&trimmed_path);
    Ok(parsed.to_string().trim_end_matches('/').to_string())
}

/// Joins a relative API path onto a normalized server base URL and verifies that
/// the resulting URL remains locked to the exact same origin.
pub fn join_server_url(base_url: &str, relative_path: &str) -> Result<Url, DbError> {
    let normalized = validate_and_normalize_server_url(base_url)?;
    let base = Url::parse(&normalized)
        .map_err(|e| DbError::Validation(format!("Invalid server URL: {e}")))?;
    let expected = origin_key(&base)
        .ok_or_else(|| DbError::Validation("Server URL missing valid origin".into()))?;

    let rel = relative_path.trim();
    if rel.starts_with("http://") || rel.starts_with("https://") || rel.starts_with("//") {
        return Err(DbError::Validation(
            "Upstream media server path must be relative".into(),
        ));
    }
    let joined_str = if rel.starts_with('/') {
        format!("{normalized}{rel}")
    } else {
        format!("{normalized}/{rel}")
    };
    let joined = Url::parse(&joined_str)
        .map_err(|e| DbError::Validation(format!("Failed to build upstream URL: {e}")))?;
    let actual = origin_key(&joined)
        .ok_or_else(|| DbError::Validation("Upstream URL missing valid origin".into()))?;
    if actual != expected {
        return Err(DbError::Validation(
            "Upstream media server URL escaped configured server origin".into(),
        ));
    }
    Ok(joined)
}

/// Builds a `reqwest::Client` locked strictly to the configured server origin:
/// redirects are followed only when scheme, host, and port remain identical.
pub fn build_origin_locked_client(base_url: &str, timeout_secs: u64) -> Result<Client, DbError> {
    let normalized = validate_and_normalize_server_url(base_url)?;
    let parsed = Url::parse(&normalized)
        .map_err(|e| DbError::Validation(format!("Invalid server URL: {e}")))?;
    let allowed_origin = origin_key(&parsed)
        .ok_or_else(|| DbError::Validation("Server URL missing valid origin".into()))?;

    let policy = Policy::custom(move |attempt| {
        if attempt.previous().len() >= 3 {
            return attempt.error("Too many redirects from media server");
        }
        match origin_key(attempt.url()) {
            Some(ref target) if target == &allowed_origin => attempt.follow(),
            _ => attempt.error("Blocked cross-origin redirect from media server"),
        }
    });

    Client::builder()
        .no_proxy()
        .redirect(policy)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| DbError::Validation(format!("Failed to initialize HTTP client: {e}")))
}

/// Builds a streaming HTTP client (no overall body timeout so long episodes can stream)
/// strictly locked to the configured media server origin.
pub fn build_origin_locked_stream_client(base_url: &str) -> Result<Client, DbError> {
    let normalized = validate_and_normalize_server_url(base_url)?;
    let parsed = Url::parse(&normalized)
        .map_err(|e| DbError::Validation(format!("Invalid server URL: {e}")))?;
    let allowed_origin = origin_key(&parsed)
        .ok_or_else(|| DbError::Validation("Server URL missing valid origin".into()))?;

    let policy = Policy::custom(move |attempt| {
        if attempt.previous().len() >= 3 {
            return attempt.error("Too many redirects from media server");
        }
        match origin_key(attempt.url()) {
            Some(ref target) if target == &allowed_origin => attempt.follow(),
            _ => attempt.error("Blocked cross-origin redirect from media server"),
        }
    });

    Client::builder()
        .no_proxy()
        .redirect(policy)
        .connect_timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| DbError::Validation(format!("Failed to initialize stream client: {e}")))
}

/// Builds a `reqwest::Client` pinned strictly to `https://plex.tv` for Plex PIN sign-in.
pub fn build_plex_tv_client() -> Result<Client, DbError> {
    let policy = Policy::custom(|attempt| {
        if attempt.previous().len() >= 2 {
            return attempt.error("Too many redirects from plex.tv");
        }
        if attempt.url().scheme() == "https" && attempt.url().host_str() == Some("plex.tv") {
            attempt.follow()
        } else {
            attempt.error("Blocked redirect outside https://plex.tv")
        }
    });
    Client::builder()
        .no_proxy()
        .redirect(policy)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| DbError::Validation(format!("Failed to initialize Plex auth client: {e}")))
}

/// Reads an HTTP response body with a strict upper bound to prevent runaway memory usage.
pub async fn read_capped_bytes(
    response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, DbError> {
    if let Some(len) = response.content_length() {
        if len as usize > max_bytes {
            return Err(DbError::Validation(format!(
                "Response payload ({len} bytes) exceeds limit of {max_bytes} bytes"
            )));
        }
    }
    let mut buf = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| DbError::Validation(format!("Network read failed: {e}")))?;
        if buf.len().saturating_add(bytes.len()) > max_bytes {
            return Err(DbError::Validation(format!(
                "Response payload exceeds limit of {max_bytes} bytes"
            )));
        }
        buf.extend_from_slice(&bytes);
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_normalizes_lan_and_https_urls() {
        assert_eq!(
            validate_and_normalize_server_url("http://192.168.1.50:8096/").unwrap(),
            "http://192.168.1.50:8096"
        );
        assert_eq!(
            validate_and_normalize_server_url("https://media.example.com/jellyfin/").unwrap(),
            "https://media.example.com/jellyfin"
        );
        assert_eq!(
            validate_and_normalize_server_url("http://100.64.0.10:32400").unwrap(),
            "http://100.64.0.10:32400"
        );
        assert!(validate_and_normalize_server_url("ftp://192.168.1.50").is_err());
        assert!(validate_and_normalize_server_url("http://user:pass@192.168.1.50:8096").is_err());
        assert!(validate_and_normalize_server_url("http://169.254.169.254/latest").is_err());
        assert!(validate_and_normalize_server_url("http://192.168.1.50:8096/?a=1").is_err());
    }

    #[test]
    fn join_server_url_blocks_origin_escape() {
        let ok = join_server_url("http://192.168.1.50:8096/jf", "/Users/Me").unwrap();
        assert_eq!(ok.as_str(), "http://192.168.1.50:8096/jf/Users/Me");
        assert!(join_server_url("http://192.168.1.50:8096", "https://evil.example/a").is_err());
        assert!(join_server_url("http://192.168.1.50:8096", "//evil.example/a").is_err());
    }
}
