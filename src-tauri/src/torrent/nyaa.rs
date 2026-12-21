//! Nyaa.si RSS search. Requests go through the SSRF-hardened `remote_fetch`
//! proxy; results carry a ready-to-add magnet link built from the info hash.

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::db::error::DbError;
use crate::remote_fetch::{fetch_public_text, FetchMethod};

const NYAA_BASE: &str = "https://nyaa.si/";

/// Public trackers appended to magnets built from Nyaa info hashes.
const NYAA_TRACKERS: &[&str] = &[
    "http://nyaa.tracker.wf:7777/announce",
    "udp://open.stealth.si:80/announce",
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://exodus.desync.com:6969/announce",
    "udp://tracker.torrent.eu.org:451/announce",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NyaaCategory {
    #[default]
    AnimeRaw,
    AnimeAll,
    AnimeEnglish,
    AnimeNonEnglish,
    LiveActionRaw,
    All,
}

impl NyaaCategory {
    fn code(self) -> &'static str {
        match self {
            Self::AnimeRaw => "1_4",
            Self::AnimeAll => "1_0",
            Self::AnimeEnglish => "1_2",
            Self::AnimeNonEnglish => "1_3",
            Self::LiveActionRaw => "4_4",
            Self::All => "0_0",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NyaaFilter {
    #[default]
    None,
    NoRemakes,
    TrustedOnly,
}

impl NyaaFilter {
    fn code(self) -> &'static str {
        match self {
            Self::None => "0",
            Self::NoRemakes => "1",
            Self::TrustedOnly => "2",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NyaaSearchInput {
    pub query: String,
    #[serde(default)]
    pub category: NyaaCategory,
    #[serde(default)]
    pub filter: NyaaFilter,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NyaaSearchResult {
    pub title: String,
    pub info_hash: String,
    pub magnet: String,
    pub torrent_url: Option<String>,
    pub view_url: Option<String>,
    pub size: String,
    pub size_bytes: u64,
    pub seeders: i64,
    pub leechers: i64,
    pub downloads: i64,
    pub category: String,
    pub published_at: Option<i64>,
    pub trusted: bool,
    pub remake: bool,
}

pub fn build_search_url(input: &NyaaSearchInput) -> Result<String, DbError> {
    let query = input.query.trim();
    if query.is_empty() {
        return Err(DbError::Validation("Search query cannot be empty".into()));
    }
    if query.chars().count() > 200 {
        return Err(DbError::Validation("Search query is too long".into()));
    }
    let mut url = Url::parse(NYAA_BASE).map_err(|e| DbError::Validation(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("page", "rss")
        .append_pair("q", query)
        .append_pair("c", input.category.code())
        .append_pair("f", input.filter.code());
    Ok(url.to_string())
}

pub fn build_magnet(info_hash: &str, name: &str) -> String {
    let mut url = String::from("magnet:?xt=urn:btih:");
    url.push_str(&info_hash.to_ascii_lowercase());
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    ser.append_pair("dn", name);
    for tr in NYAA_TRACKERS {
        ser.append_pair("tr", tr);
    }
    url.push('&');
    url.push_str(&ser.finish());
    url
}

pub fn is_valid_info_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parses "1.2 GiB" / "350.4 MiB" / "999 Bytes" into bytes.
pub fn parse_size(raw: &str) -> u64 {
    let mut parts = raw.split_whitespace();
    let Some(num) = parts.next().and_then(|n| n.parse::<f64>().ok()) else {
        return 0;
    };
    let mult: f64 = match parts.next().unwrap_or("").to_ascii_lowercase().as_str() {
        "kib" | "kb" => 1024.0,
        "mib" | "mb" => 1024.0 * 1024.0,
        "gib" | "gb" => 1024.0 * 1024.0 * 1024.0,
        "tib" | "tb" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    (num * mult).max(0.0) as u64
}

#[derive(Default)]
struct ItemBuilder {
    title: String,
    link: String,
    guid: String,
    pub_date: String,
    seeders: String,
    leechers: String,
    downloads: String,
    info_hash: String,
    category: String,
    size: String,
    trusted: String,
    remake: String,
}

impl ItemBuilder {
    fn finish(self) -> Option<NyaaSearchResult> {
        let info_hash = self.info_hash.trim().to_ascii_lowercase();
        if !is_valid_info_hash(&info_hash) {
            return None;
        }
        let title = self.title.trim().to_string();
        let https = |s: &str| {
            let t = s.trim();
            (t.starts_with("https://") || t.starts_with("http://")).then(|| t.to_string())
        };
        let size = self.size.trim().to_string();
        Some(NyaaSearchResult {
            magnet: build_magnet(&info_hash, &title),
            info_hash,
            torrent_url: https(&self.link),
            view_url: https(&self.guid),
            size_bytes: parse_size(&size),
            size,
            seeders: self.seeders.trim().parse().unwrap_or(0),
            leechers: self.leechers.trim().parse().unwrap_or(0),
            downloads: self.downloads.trim().parse().unwrap_or(0),
            category: self.category.trim().to_string(),
            published_at: chrono::DateTime::parse_from_rfc2822(self.pub_date.trim())
                .ok()
                .map(|d| d.timestamp_millis()),
            trusted: self.trusted.trim().eq_ignore_ascii_case("yes"),
            remake: self.remake.trim().eq_ignore_ascii_case("yes"),
            title,
        })
    }

    fn field(&mut self, tag: &str) -> Option<&mut String> {
        Some(match tag {
            "title" => &mut self.title,
            "link" => &mut self.link,
            "guid" => &mut self.guid,
            "pubDate" => &mut self.pub_date,
            "nyaa:seeders" => &mut self.seeders,
            "nyaa:leechers" => &mut self.leechers,
            "nyaa:downloads" => &mut self.downloads,
            "nyaa:infoHash" => &mut self.info_hash,
            "nyaa:category" => &mut self.category,
            "nyaa:size" => &mut self.size,
            "nyaa:trusted" => &mut self.trusted,
            "nyaa:remake" => &mut self.remake,
            _ => return None,
        })
    }
}

fn decode_xml_ref(name: &str) -> Option<String> {
    match name {
        "lt" => Some("<".into()),
        "gt" => Some(">".into()),
        "quot" => Some("\"".into()),
        "apos" => Some("'".into()),
        "amp" => Some("&".into()),
        _ if name.starts_with("#x") || name.starts_with("#X") => {
            u32::from_str_radix(&name[2..], 16)
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string())
        }
        _ if name.starts_with('#') => name[1..]
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string()),
        _ => None,
    }
}

fn unescape_basic(raw: &str) -> String {
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn lossy<T: AsRef<[u8]> + ?Sized>(bytes: &T) -> String {
    String::from_utf8_lossy(bytes.as_ref()).into_owned()
}

pub fn parse_nyaa_rss(xml: &str) -> Result<Vec<NyaaSearchResult>, DbError> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut current: Option<ItemBuilder> = None;
    let mut tag: Option<String> = None;
    let mut saw_channel = false;
    let mut out = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = lossy(e.name().into_inner());
                if name == "channel" {
                    saw_channel = true;
                }
                if name == "item" {
                    current = Some(ItemBuilder::default());
                    tag = None;
                } else if current.is_some() {
                    tag = Some(name);
                }
            }
            Ok(Event::End(e)) => {
                let name = lossy(e.name().into_inner());
                if name == "item" {
                    if let Some(item) = current.take().and_then(ItemBuilder::finish) {
                        out.push(item);
                    }
                }
                tag = None;
            }
            Ok(Event::Text(t)) => {
                if let (Some(item), Some(tg)) = (current.as_mut(), tag.as_deref()) {
                    if let Some(f) = item.field(tg) {
                        f.push_str(&unescape_basic(&lossy(t.as_ref())));
                    }
                }
            }
            Ok(Event::CData(t)) => {
                if let (Some(item), Some(tg)) = (current.as_mut(), tag.as_deref()) {
                    if let Some(f) = item.field(tg) {
                        f.push_str(&lossy(t.as_ref()));
                    }
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if let (Some(item), Some(tg)) = (current.as_mut(), tag.as_deref()) {
                    if let Some(f) = item.field(tg) {
                        let name = lossy(r.as_ref());
                        if let Some(decoded) = decode_xml_ref(&name) {
                            f.push_str(&decoded);
                        } else {
                            f.push('&');
                            f.push_str(&name);
                            f.push(';');
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(DbError::Validation(format!("Invalid Nyaa RSS: {e}"))),
            _ => {}
        }
        buf.clear();
    }
    if !saw_channel {
        return Err(DbError::Validation("Nyaa response is not an RSS feed".into()));
    }
    Ok(out)
}

pub async fn search_nyaa(input: NyaaSearchInput) -> Result<Vec<NyaaSearchResult>, DbError> {
    let url = build_search_url(&input)?;
    let text = fetch_public_text(&url, FetchMethod::Get, None, None)
        .await
        .map_err(|e| DbError::Validation(format!("Nyaa search failed: {e}")))?;
    parse_nyaa_rss(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rss xmlns:atom="http://www.w3.org/2005/Atom" xmlns:nyaa="https://nyaa.si/xmlns/nyaa" version="2.0">
  <channel>
    <title>Nyaa - "frieren" - Torrent File RSS</title>
    <item>
      <title>[Raws] Sousou no Frieren - 05 (BS11 1920x1080 x264 AAC).mp4</title>
      <link>https://nyaa.si/download/1234567.torrent</link>
      <guid isPermaLink="true">https://nyaa.si/view/1234567</guid>
      <pubDate>Fri, 29 Sep 2023 15:30:00 -0000</pubDate>
      <nyaa:seeders>42</nyaa:seeders>
      <nyaa:leechers>3</nyaa:leechers>
      <nyaa:downloads>1500</nyaa:downloads>
      <nyaa:infoHash>0123456789ABCDEF0123456789abcdef01234567</nyaa:infoHash>
      <nyaa:categoryId>1_4</nyaa:categoryId>
      <nyaa:category>Anime - Raw</nyaa:category>
      <nyaa:size>1.2 GiB</nyaa:size>
      <nyaa:trusted>Yes</nyaa:trusted>
      <nyaa:remake>No</nyaa:remake>
    </item>
    <item>
      <title>Broken &amp; no hash</title>
      <nyaa:infoHash>zzz</nyaa:infoHash>
    </item>
  </channel>
</rss>"#;

    #[test]
    fn parses_rss_items_and_skips_invalid_hashes() {
        let items = parse_nyaa_rss(SAMPLE).unwrap();
        assert_eq!(items.len(), 1);
        let it = &items[0];
        assert_eq!(it.info_hash, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(it.seeders, 42);
        assert_eq!(it.leechers, 3);
        assert_eq!(it.downloads, 1500);
        assert!(it.trusted);
        assert!(!it.remake);
        assert_eq!(it.size_bytes, (1.2f64 * 1024.0 * 1024.0 * 1024.0) as u64);
        assert_eq!(it.torrent_url.as_deref(), Some("https://nyaa.si/download/1234567.torrent"));
        assert!(it.magnet.starts_with("magnet:?xt=urn:btih:0123456789abcdef"));
        assert!(it.magnet.contains("&dn="));
        assert!(it.published_at.is_some());
    }

    #[test]
    fn decodes_numeric_xml_entities() {
        let xml = r#"<rss><channel><item>
            <title>Show&#x3000;Part&#8217;s &amp; Ep 1</title>
            <nyaa:infoHash>0123456789abcdef0123456789abcdef01234567</nyaa:infoHash>
        </item></channel></rss>"#;
        let items = parse_nyaa_rss(xml).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Show\u{3000}Part\u{2019}s & Ep 1");
    }

    #[test]
    fn rejects_non_rss() {
        assert!(parse_nyaa_rss("<html><body>Cloudflare</body></html>").is_err());
    }

    #[test]
    fn builds_search_url() {
        let url = build_search_url(&NyaaSearchInput {
            query: "葬送のフリーレン 05".into(),
            category: NyaaCategory::AnimeRaw,
            filter: NyaaFilter::TrustedOnly,
        })
        .unwrap();
        assert!(url.starts_with("https://nyaa.si/?page=rss&q="));
        assert!(url.contains("&c=1_4&f=2"));
        assert!(build_search_url(&NyaaSearchInput {
            query: "  ".into(),
            category: NyaaCategory::default(),
            filter: NyaaFilter::default()
        })
        .is_err());
    }

    #[test]
    fn parses_sizes() {
        assert_eq!(parse_size("350.0 MiB"), 350 * 1024 * 1024);
        assert_eq!(parse_size("999 Bytes"), 999);
        assert_eq!(parse_size("garbage"), 0);
    }
}
