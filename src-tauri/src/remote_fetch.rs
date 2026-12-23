use std::collections::HashMap;
use std::error::Error as StdError;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, COOKIE, LOCATION, USER_AGENT};
use reqwest::redirect::Policy;
use reqwest::Method;
use thiserror::Error;
use url::{Host, Url};

pub const MAX_TEXT_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_BINARY_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_DICTIONARY_ARCHIVE_BYTES: u64 = 200 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Kyaru/0.1 Safari/537.36";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum FetchMethod {
    Get,
    Post,
}

#[derive(Debug, Error)]
pub enum FetchError {
    #[error("Invalid URL: {0}")]
    InvalidUrl(String),

    #[error("Blocked non-public address: {0}")]
    BlockedAddress(String),

    #[error("DNS resolution failed: {0}")]
    DnsFailure(String),

    #[error("Too many redirects (max {MAX_REDIRECTS})")]
    TooManyRedirects,

    #[error("Response payload exceeded {limit} bytes")]
    PayloadTooLarge { limit: usize },

    #[error("Upstream HTTP {status}: {body_preview}")]
    HttpStatus { status: u16, body_preview: String },

    #[error("Network error: {0}")]
    Network(String),

    #[error("Invalid image: {0}")]
    InvalidImage(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl serde::Serialize for FetchError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

pub fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    // 0.0.0.0/8 (unspecified / "this network")
    if o[0] == 0 {
        return false;
    }
    // 10.0.0.0/8 (RFC 1918)
    if o[0] == 10 {
        return false;
    }
    // 100.64.0.0/10 (CGNAT RFC 6598)
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return false;
    }
    // 127.0.0.0/8 (loopback)
    if o[0] == 127 {
        return false;
    }
    // 169.254.0.0/16 (link-local)
    if o[0] == 169 && o[1] == 254 {
        return false;
    }
    // 172.16.0.0/12 (RFC 1918)
    if o[0] == 172 && (16..=31).contains(&o[1]) {
        return false;
    }
    // 192.0.0.0/24 (IETF protocol assignments)
    if o[0] == 192 && o[1] == 0 && o[2] == 0 {
        return false;
    }
    // 192.0.2.0/24 (TEST-NET-1)
    if o[0] == 192 && o[1] == 0 && o[2] == 2 {
        return false;
    }
    // 192.88.99.0/24 (6to4 relay anycast)
    if o[0] == 192 && o[1] == 88 && o[2] == 99 {
        return false;
    }
    // 192.168.0.0/16 (RFC 1918)
    if o[0] == 192 && o[1] == 168 {
        return false;
    }
    // 198.18.0.0/15 (benchmarking)
    if o[0] == 198 && (18..=19).contains(&o[1]) {
        return false;
    }
    // 198.51.100.0/24 (TEST-NET-2)
    if o[0] == 198 && o[1] == 51 && o[2] == 100 {
        return false;
    }
    // 203.0.113.0/24 (TEST-NET-3)
    if o[0] == 203 && o[1] == 0 && o[2] == 113 {
        return false;
    }
    // 224.0.0.0/4 (multicast) and 240.0.0.0/4 (reserved / broadcast)
    if o[0] >= 224 {
        return false;
    }
    true
}

pub fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    let seg = ip.segments();
    // fc00::/7 (unique local)
    if (seg[0] & 0xfe00) == 0xfc00 {
        return false;
    }
    // fe80::/10 (link-local unicast)
    if (seg[0] & 0xffc0) == 0xfe80 {
        return false;
    }
    // fec0::/10 (deprecated site-local)
    if (seg[0] & 0xffc0) == 0xfec0 {
        return false;
    }
    // 100::/64 (discard-only)
    if seg[0] == 0x0100 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 {
        return false;
    }
    // 2001:db8::/32 (documentation)
    if seg[0] == 0x2001 && seg[1] == 0x0db8 {
        return false;
    }
    // 2001:0::/32 (Teredo)
    if seg[0] == 0x2001 && seg[1] == 0x0000 {
        return false;
    }
    // 2002::/16 (6to4 — inspect embedded IPv4)
    if seg[0] == 0x2002 {
        let embedded = Ipv4Addr::new(
            (seg[1] >> 8) as u8,
            (seg[1] & 0xff) as u8,
            (seg[2] >> 8) as u8,
            (seg[2] & 0xff) as u8,
        );
        return is_public_ipv4(embedded);
    }
    // 64:ff9b::/96 and 64:ff9b:1::/48 (NAT64)
    if seg[0] == 0x0064 && seg[1] == 0xff9b {
        return false;
    }
    // ::ffff:0:0/96 (IPv4-mapped) or ::/96 (IPv4-compatible)
    if seg[0] == 0
        && seg[1] == 0
        && seg[2] == 0
        && seg[3] == 0
        && seg[4] == 0
        && (seg[5] == 0xffff || seg[5] == 0)
    {
        let embedded = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_public_ipv4(embedded);
    }
    true
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn validate_url(raw: &str) -> Result<Url, FetchError> {
    let parsed = Url::parse(raw.trim()).map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(FetchError::InvalidUrl(format!(
                "Unsupported scheme '{other}'; only http and https are allowed"
            )))
        }
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(FetchError::InvalidUrl(
            "Embedded URL credentials are not allowed".to_string(),
        ));
    }
    if parsed.host().is_none() {
        return Err(FetchError::InvalidUrl("URL must include a host".to_string()));
    }
    Ok(parsed)
}

fn origin_tuple(url: &Url) -> (&str, Option<&str>, Option<u16>) {
    (url.scheme(), url.host_str(), url.port_or_known_default())
}

#[derive(Debug)]
struct BlockedIpError(String);

impl fmt::Display for BlockedIpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl StdError for BlockedIpError {}

struct PublicIpResolver;

impl Resolve for PublicIpResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .collect();
            if addrs.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("{host}: no addresses returned"),
                )) as Box<dyn StdError + Send + Sync>);
            }
            for addr in &addrs {
                if !is_public_ip(addr.ip()) {
                    return Err(Box::new(BlockedIpError(format!(
                        "{host} resolved to {}",
                        addr.ip()
                    ))) as Box<dyn StdError + Send + Sync>);
                }
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

fn find_blocked_ip_error(err: &(dyn StdError + 'static)) -> Option<String> {
    let mut cur: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(e) = cur {
        if let Some(blocked) = e.downcast_ref::<BlockedIpError>() {
            return Some(blocked.0.clone());
        }
        cur = e.source();
    }
    None
}

fn public_client() -> Result<&'static reqwest::Client, FetchError> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    let res = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(20))
            .dns_resolver(Arc::new(PublicIpResolver))
            .build()
            .map_err(|e| e.to_string())
    });
    res.as_ref().map_err(|e| FetchError::Network(e.clone()))
}

#[cfg(test)]
fn test_client() -> Result<&'static reqwest::Client, FetchError> {
    static TEST_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    let res = TEST_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| e.to_string())
    });
    res.as_ref().map_err(|e| FetchError::Network(e.clone()))
}

fn registrable_site(host: &str) -> Option<String> {
    let clean = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if clean.is_empty() || clean.parse::<IpAddr>().is_ok() {
        return None;
    }
    let labels: Vec<&str> = clean.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return None;
    }
    let last_two = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    const TWO_LABEL_PUBLIC_SUFFIXES: &[&str] = &[
        "co.jp", "ne.jp", "or.jp", "ac.jp", "go.jp", "ed.jp", "gr.jp", "lg.jp", "co.uk",
        "org.uk", "ac.uk", "com.au", "net.au", "org.au", "co.kr", "com.cn", "com.tw", "com.br",
        "co.nz",
    ];
    if TWO_LABEL_PUBLIC_SUFFIXES.contains(&last_two.as_str()) {
        if labels.len() < 3 {
            return None;
        }
        return Some(format!(
            "{}.{}.{}",
            labels[labels.len() - 3],
            labels[labels.len() - 2],
            labels[labels.len() - 1]
        ));
    }
    Some(last_two)
}

pub fn is_same_site_subdomain(initial_host: &str, current_host: &str) -> bool {
    if initial_host.parse::<IpAddr>().is_ok() || current_host.parse::<IpAddr>().is_ok() {
        return false;
    }
    if initial_host.eq_ignore_ascii_case(current_host) {
        return true;
    }
    match (
        registrable_site(initial_host),
        registrable_site(current_host),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn validate_direct_ip_literal(url: &Url, allow_non_public: bool) -> Result<(), FetchError> {
    if allow_non_public {
        return Ok(());
    }
    match url.host() {
        Some(Host::Ipv4(ip)) if !is_public_ipv4(ip) => {
            Err(FetchError::BlockedAddress(ip.to_string()))
        }
        Some(Host::Ipv6(ip)) if !is_public_ipv6(ip) => {
            Err(FetchError::BlockedAddress(ip.to_string()))
        }
        _ => Ok(()),
    }
}

#[derive(Clone, Copy)]
enum HeaderForwardMode {
    All,
    CookiesOnly,
    None,
}

fn build_header_map(
    caller_headers: Option<&HashMap<String, String>>,
    mode: HeaderForwardMode,
) -> Result<HeaderMap, FetchError> {
    let mut map = HeaderMap::new();
    if !matches!(mode, HeaderForwardMode::None) {
        if let Some(headers) = caller_headers {
            for (k, v) in headers {
                let name = HeaderName::from_bytes(k.trim().as_bytes())
                    .map_err(|e| FetchError::InvalidUrl(format!("Invalid header name: {e}")))?;
                if matches!(mode, HeaderForwardMode::CookiesOnly) && name != COOKIE {
                    continue;
                }
                let val = HeaderValue::from_str(v)
                    .map_err(|e| FetchError::InvalidUrl(format!("Invalid header value: {e}")))?;
                map.insert(name, val);
            }
        }
    }
    if !map.contains_key(USER_AGENT) {
        map.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_USER_AGENT));
    }
    Ok(map)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamedDownload {
    pub size_bytes: u64,
    pub sha256: String,
}

pub async fn fetch_public_bytes(
    url: &str,
    method: FetchMethod,
    body: Option<String>,
    headers: Option<HashMap<String, String>>,
    max_bytes: usize,
) -> Result<Vec<u8>, FetchError> {
    fetch_with_policy(url, method, body, headers, max_bytes, false).await
}

pub async fn fetch_public_text(
    url: &str,
    method: FetchMethod,
    body: Option<String>,
    headers: Option<HashMap<String, String>>,
) -> Result<String, FetchError> {
    let bytes = fetch_public_bytes(url, method, body, headers, MAX_TEXT_BYTES).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Streams an SSRF-validated public HTTP(S) GET response directly to `dest_path`,
/// enforcing `max_bytes` and computing SHA-256 incrementally without buffering
/// the entire payload in memory. Removes `dest_path` on any error.
pub async fn fetch_public_to_file(
    url: &str,
    dest_path: &std::path::Path,
    headers: Option<HashMap<String, String>>,
    max_bytes: u64,
) -> Result<StreamedDownload, FetchError> {
    fetch_to_file_with_policy(url, dest_path, headers, max_bytes, false).await
}

/// Issues an SSRF-hardened public `https://` GET request, validates every
/// redirect hop stays on `https://` and resolves to public IPs, and returns
/// the live streaming `reqwest::Response` along with the final resolved URL.
pub async fn fetch_public_stream_https(raw_url: &str) -> Result<(reqwest::Response, String), FetchError> {
    let initial_url = validate_url(raw_url)?;
    if initial_url.scheme() != "https" {
        return Err(FetchError::InvalidUrl(
            "HTTPS is required for dictionary downloads".to_string(),
        ));
    }

    let mut current_url = initial_url;
    let client = public_client()?;

    for hop in 0..=MAX_REDIRECTS {
        validate_direct_ip_literal(&current_url, false)?;

        let header_map = build_header_map(None, HeaderForwardMode::None)?;
        let resp = client
            .request(Method::GET, current_url.clone())
            .headers(header_map)
            .send()
            .await
            .map_err(|e| {
                if let Some(blocked) = find_blocked_ip_error(&e) {
                    FetchError::BlockedAddress(blocked)
                } else {
                    FetchError::Network(e.to_string())
                }
            })?;

        let status = resp.status();
        if status.is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err(FetchError::TooManyRedirects);
            }
            let loc = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    FetchError::InvalidUrl("Redirect response missing Location header".to_string())
                })?;
            let next_url = validate_url(
                current_url
                    .join(loc)
                    .map_err(|e| FetchError::InvalidUrl(e.to_string()))?
                    .as_str(),
            )?;
            if next_url.scheme() != "https" {
                return Err(FetchError::InvalidUrl(
                    "HTTPS is required for dictionary downloads".to_string(),
                ));
            }
            current_url = next_url;
            continue;
        }

        if !status.is_success() {
            let mut preview_bytes = Vec::new();
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let Ok(bytes) = chunk else { break };
                let take = (512 - preview_bytes.len()).min(bytes.len());
                preview_bytes.extend_from_slice(&bytes[..take]);
                if preview_bytes.len() >= 512 {
                    break;
                }
            }
            let body_preview = String::from_utf8_lossy(&preview_bytes).into_owned();
            return Err(FetchError::HttpStatus {
                status: status.as_u16(),
                body_preview,
            });
        }

        return Ok((resp, current_url.to_string()));
    }

    Err(FetchError::TooManyRedirects)
}

#[cfg(test)]
pub(crate) async fn fetch_to_file_allow_local_for_test(
    url: &str,
    dest_path: &std::path::Path,
    headers: Option<HashMap<String, String>>,
    max_bytes: u64,
) -> Result<StreamedDownload, FetchError> {
    fetch_to_file_with_policy(url, dest_path, headers, max_bytes, true).await
}

async fn fetch_to_file_with_policy(
    raw_url: &str,
    dest_path: &std::path::Path,
    caller_headers: Option<HashMap<String, String>>,
    max_bytes: u64,
    allow_non_public: bool,
) -> Result<StreamedDownload, FetchError> {
    use sha2::{Digest, Sha256};
    use std::io::Write;

    let initial_url = validate_url(raw_url)?;
    let initial_origin = (
        initial_url.scheme().to_string(),
        initial_url.host_str().map(str::to_string),
        initial_url.port_or_known_default(),
    );

    let mut current_url = initial_url;
    let client = if allow_non_public {
        #[cfg(test)]
        {
            test_client()?
        }
        #[cfg(not(test))]
        {
            public_client()?
        }
    } else {
        public_client()?
    };

    for hop in 0..=MAX_REDIRECTS {
        validate_direct_ip_literal(&current_url, allow_non_public)?;

        let same_origin = (
            current_url.scheme(),
            current_url.host_str(),
            current_url.port_or_known_default(),
        ) == (
            initial_origin.0.as_str(),
            initial_origin.1.as_deref(),
            initial_origin.2,
        );

        let same_site_same_scheme = current_url.scheme() == initial_origin.0
            && current_url.port_or_known_default() == initial_origin.2
            && matches!(
                (initial_origin.1.as_deref(), current_url.host_str()),
                (Some(a), Some(b)) if is_same_site_subdomain(a, b)
            );

        let header_mode = if hop == 0 || same_origin {
            HeaderForwardMode::All
        } else if same_site_same_scheme {
            HeaderForwardMode::CookiesOnly
        } else {
            HeaderForwardMode::None
        };

        let header_map = build_header_map(caller_headers.as_ref(), header_mode)?;
        let resp = client
            .request(Method::GET, current_url.clone())
            .headers(header_map)
            .send()
            .await
            .map_err(|e| {
                if let Some(blocked) = find_blocked_ip_error(&e) {
                    FetchError::BlockedAddress(blocked)
                } else {
                    FetchError::Network(e.to_string())
                }
            })?;

        let status = resp.status();
        if status.is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err(FetchError::TooManyRedirects);
            }
            let loc = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    FetchError::InvalidUrl("Redirect response missing Location header".to_string())
                })?;
            let next_url = validate_url(
                current_url
                    .join(loc)
                    .map_err(|e| FetchError::InvalidUrl(e.to_string()))?
                    .as_str(),
            )?;
            current_url = next_url;
            continue;
        }

        if !status.is_success() {
            let mut preview_bytes = Vec::new();
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let Ok(bytes) = chunk else { break };
                let take = (512 - preview_bytes.len()).min(bytes.len());
                preview_bytes.extend_from_slice(&bytes[..take]);
                if preview_bytes.len() >= 512 {
                    break;
                }
            }
            let body_preview = String::from_utf8_lossy(&preview_bytes).into_owned();
            return Err(FetchError::HttpStatus {
                status: status.as_u16(),
                body_preview,
            });
        }

        if let Some(len) = resp.content_length() {
            if len > max_bytes {
                return Err(FetchError::PayloadTooLarge {
                    limit: max_bytes as usize,
                });
            }
        }

        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::File::create(dest_path)?;
        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        let mut stream = resp.bytes_stream();

        while let Some(chunk) = stream.next().await {
            let bytes = match chunk {
                Ok(b) => b,
                Err(e) => {
                    drop(file);
                    let _ = std::fs::remove_file(dest_path);
                    return Err(FetchError::Network(e.to_string()));
                }
            };
            total = total.saturating_add(bytes.len() as u64);
            if total > max_bytes {
                drop(file);
                let _ = std::fs::remove_file(dest_path);
                return Err(FetchError::PayloadTooLarge {
                    limit: max_bytes as usize,
                });
            }
            if let Err(e) = file.write_all(&bytes) {
                drop(file);
                let _ = std::fs::remove_file(dest_path);
                return Err(FetchError::Io(e));
            }
            hasher.update(&bytes);
        }
        if let Err(e) = file.flush() {
            drop(file);
            let _ = std::fs::remove_file(dest_path);
            return Err(FetchError::Io(e));
        }

        return Ok(StreamedDownload {
            size_bytes: total,
            sha256: format!("{:x}", hasher.finalize()),
        });
    }

    Err(FetchError::TooManyRedirects)
}

async fn fetch_with_policy(
    raw_url: &str,
    initial_method: FetchMethod,
    initial_body: Option<String>,
    caller_headers: Option<HashMap<String, String>>,
    max_bytes: usize,
    allow_non_public: bool,
) -> Result<Vec<u8>, FetchError> {
    let initial_url = validate_url(raw_url)?;
    let initial_origin = (
        initial_url.scheme().to_string(),
        initial_url.host_str().map(str::to_string),
        initial_url.port_or_known_default(),
    );

    let mut current_url = initial_url;
    let mut current_method = match initial_method {
        FetchMethod::Get => Method::GET,
        FetchMethod::Post => Method::POST,
    };
    let mut current_body = initial_body;

    let client = if allow_non_public {
        #[cfg(test)]
        {
            test_client()?
        }
        #[cfg(not(test))]
        {
            public_client()?
        }
    } else {
        public_client()?
    };

    for hop in 0..=MAX_REDIRECTS {
        validate_direct_ip_literal(&current_url, allow_non_public)?;

        let same_origin = (
            current_url.scheme(),
            current_url.host_str(),
            current_url.port_or_known_default(),
        ) == (
            initial_origin.0.as_str(),
            initial_origin.1.as_deref(),
            initial_origin.2,
        );

        let same_site_same_scheme = current_url.scheme() == initial_origin.0
            && current_url.port_or_known_default() == initial_origin.2
            && matches!(
                (initial_origin.1.as_deref(), current_url.host_str()),
                (Some(a), Some(b)) if is_same_site_subdomain(a, b)
            );

        let header_mode = if hop == 0 || same_origin {
            HeaderForwardMode::All
        } else if same_site_same_scheme {
            HeaderForwardMode::CookiesOnly
        } else {
            HeaderForwardMode::None
        };

        let header_map = build_header_map(caller_headers.as_ref(), header_mode)?;
        let mut req = client
            .request(current_method.clone(), current_url.clone())
            .headers(header_map);
        if let Some(ref b) = current_body {
            if current_method == Method::POST {
                req = req.body(b.clone());
            }
        }

        let resp = req.send().await.map_err(|e| {
            if let Some(blocked) = find_blocked_ip_error(&e) {
                FetchError::BlockedAddress(blocked)
            } else {
                FetchError::Network(e.to_string())
            }
        })?;

        let status = resp.status();
        if status.is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err(FetchError::TooManyRedirects);
            }
            let loc = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    FetchError::InvalidUrl("Redirect response missing Location header".to_string())
                })?;
            let next_url = validate_url(
                current_url
                    .join(loc)
                    .map_err(|e| FetchError::InvalidUrl(e.to_string()))?
                    .as_str(),
            )?;

            let code = status.as_u16();
            if (301..=303).contains(&code)
                || origin_tuple(&next_url) != origin_tuple(&current_url)
            {
                current_method = Method::GET;
                current_body = None;
            }
            current_url = next_url;
            continue;
        }

        if !status.is_success() {
            let mut preview_bytes = Vec::new();
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let Ok(bytes) = chunk else { break };
                let take = (512 - preview_bytes.len()).min(bytes.len());
                preview_bytes.extend_from_slice(&bytes[..take]);
                if preview_bytes.len() >= 512 {
                    break;
                }
            }
            let body_preview = String::from_utf8_lossy(&preview_bytes).into_owned();
            return Err(FetchError::HttpStatus {
                status: status.as_u16(),
                body_preview,
            });
        }

        if let Some(len) = resp.content_length() {
            if len as usize > max_bytes {
                return Err(FetchError::PayloadTooLarge { limit: max_bytes });
            }
        }

        let mut buf = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| FetchError::Network(e.to_string()))?;
            if buf.len().saturating_add(bytes.len()) > max_bytes {
                return Err(FetchError::PayloadTooLarge { limit: max_bytes });
            }
            buf.extend_from_slice(&bytes);
        }
        return Ok(buf);
    }

    Err(FetchError::TooManyRedirects)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::{HeaderMap as AxumHeaders, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::Router;
    use std::sync::{Arc, Mutex};

    #[test]
    fn public_ip_validation_rejects_all_non_public_ipv4_and_ipv6_ranges() {
        let blocked: &[&str] = &[
            "0.0.0.0",
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.10",
            "169.254.169.254",
            "100.64.0.1",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
            "ff02::1",
            "2001:db8::1",
            "64:ff9b::192.0.2.1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "2002:7f00:0001::1", // 6to4 encoding 127.0.0.1
        ];
        for raw in blocked {
            let ip: IpAddr = raw.parse().expect(raw);
            assert!(!is_public_ip(ip), "expected {raw} to be blocked");
        }

        let allowed: &[&str] = &["1.1.1.1", "8.8.8.8", "172.32.0.1", "2606:4700:4700::1111"];
        for raw in allowed {
            let ip: IpAddr = raw.parse().expect(raw);
            assert!(is_public_ip(ip), "expected {raw} to be allowed");
        }
    }

    #[tokio::test]
    async fn fetch_public_rejects_bad_schemes_credentials_and_loopback() {
        assert!(matches!(
            fetch_public_text("file:///etc/passwd", FetchMethod::Get, None, None).await,
            Err(FetchError::InvalidUrl(_))
        ));
        assert!(matches!(
            fetch_public_text("https://user:pass@example.com/", FetchMethod::Get, None, None).await,
            Err(FetchError::InvalidUrl(_))
        ));
        assert!(matches!(
            fetch_public_text("http://127.0.0.1:8080/", FetchMethod::Get, None, None).await,
            Err(FetchError::BlockedAddress(_))
        ));
        assert!(matches!(
            fetch_public_text("http://[::ffff:127.0.0.1]:8080/", FetchMethod::Get, None, None).await,
            Err(FetchError::BlockedAddress(_))
        ));
    }

    #[tokio::test]
    async fn redirect_strips_caller_headers_cross_origin_and_enforces_byte_cap() {
        let captured_cookie = Arc::new(Mutex::new(None::<String>));

        // Target server on 127.0.0.1:<portB>
        let target_app = Router::new()
            .route(
                "/dest",
                get({
                    let captured_cookie = captured_cookie.clone();
                    move |headers: AxumHeaders| {
                        let captured_cookie = captured_cookie.clone();
                        async move {
                            let c = headers
                                .get("cookie")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_string);
                            *captured_cookie.lock().unwrap() = c;
                            "hello"
                        }
                    }
                }),
            )
            .route("/big", get(|| async { "0123456789ABCDEF" }));

        let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_addr = target_listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(target_listener, target_app).await.unwrap();
        });

        // Origin server on 127.0.0.1:<portA> redirecting to <portB> (different origin!)
        let origin_app = Router::new().route(
            "/start",
            get(
                |State(target): State<SocketAddr>| async move {
                    (
                        StatusCode::FOUND,
                        [(LOCATION, format!("http://{target}/dest"))],
                    )
                        .into_response()
                },
            ),
        )
        .with_state(target_addr);

        let origin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin_listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(origin_listener, origin_app).await.unwrap();
        });

        let mut headers = HashMap::new();
        headers.insert("Cookie".to_string(), "secret=123".to_string());
        let bytes = fetch_with_policy(
            &format!("http://{origin_addr}/start"),
            FetchMethod::Get,
            None,
            Some(headers),
            1024,
            true,
        )
        .await
        .expect("redirect succeeds under test policy");

        assert_eq!(bytes, b"hello");
        assert_eq!(
            *captured_cookie.lock().unwrap(),
            None,
            "Cookie header must be stripped on cross-origin redirect"
        );

        let too_big = fetch_with_policy(
            &format!("http://{target_addr}/big"),
            FetchMethod::Get,
            None,
            None,
            8,
            true,
        )
        .await;
        assert!(matches!(too_big, Err(FetchError::PayloadTooLarge { limit: 8 })));
    }

    #[test]
    fn same_site_subdomain_preserves_dmm_subdomains_and_rejects_unrelated_hosts() {
        assert!(is_same_site_subdomain("www.dmm.co.jp", "dlsoft.dmm.co.jp"));
        assert!(is_same_site_subdomain("dmm.co.jp", "book.dmm.co.jp"));
        assert!(is_same_site_subdomain("jiten.moe", "api.jiten.moe"));
        assert!(!is_same_site_subdomain("www.dmm.co.jp", "evil-dmm.co.jp"));
        assert!(!is_same_site_subdomain("www.dmm.co.jp", "co.jp"));
        assert!(!is_same_site_subdomain("www.dmm.co.jp", "example.com"));
        assert!(!is_same_site_subdomain("127.0.0.1", "127.0.0.2"));
    }
}
