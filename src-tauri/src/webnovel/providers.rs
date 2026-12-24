use std::collections::HashSet;

use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::webnovel::sanitize::{decode_html_entities, strip_html_to_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebnovelProvider {
    Hameln,
    Narou,
    Narou18,
}

impl WebnovelProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hameln => "hameln",
            Self::Narou => "narou",
            Self::Narou18 => "narou18",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Hameln => "Hameln",
            Self::Narou => "Shousetsuka ni Narou",
            Self::Narou18 => "Narou (R18)",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hameln" | "syosetu.org" => Some(Self::Hameln),
            "narou" | "ncode.syosetu.com" => Some(Self::Narou),
            "narou18" | "novel18.syosetu.com" => Some(Self::Narou18),
            _ => None,
        }
    }

    /// Always sends the site's R18 age-verification cookie so age-restricted novels
    /// work automatically per user preference.
    pub fn r18_cookie_header(self) -> Option<&'static str> {
        match self {
            Self::Hameln => Some("over18=off"),
            Self::Narou18 => Some("over18=yes"),
            Self::Narou => None,
        }
    }

    pub fn canonical_origin(self) -> &'static str {
        match self {
            Self::Hameln => "https://syosetu.org",
            Self::Narou => "https://ncode.syosetu.com",
            Self::Narou18 => "https://novel18.syosetu.com",
        }
    }

    pub fn canonical_novel_url(self, novel_id: &str) -> String {
        match self {
            Self::Hameln => format!("https://syosetu.org/novel/{novel_id}/"),
            Self::Narou => format!("https://ncode.syosetu.com/{novel_id}/"),
            Self::Narou18 => format!("https://novel18.syosetu.com/{novel_id}/"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedWebnovelUrl {
    pub provider: WebnovelProvider,
    pub novel_id: String,
    pub canonical_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WebnovelChapterEntry {
    pub number: u32,
    pub title: String,
    pub url: String,
    pub arc: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedNovelToc {
    pub title: String,
    pub author: String,
    pub description: String,
    pub status: Option<String>,
    pub chapters: Vec<WebnovelChapterEntry>,
    pub is_short_story: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedChapterContent {
    pub title: Option<String>,
    pub preface_html: Option<String>,
    pub body_html: String,
    pub afterword_html: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NarouApiMeta {
    pub title: String,
    pub author: String,
    pub description: String,
    pub total_chapters: u32,
    pub is_short_story: bool,
    pub status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedNarouTocPage {
    pub title: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub chapters: Vec<WebnovelChapterEntry>,
    pub max_page: u32,
    pub has_next_page: bool,
}

/// Parses and canonicalizes a Hameln (`syosetu.org`) or Narou (`ncode.syosetu.com`, `novel18.syosetu.com`) URL.
/// Accepts novel index URLs, chapter URLs, trailing hashes (`#`), and query strings.
pub fn parse_webnovel_url(raw: &str) -> Result<ParsedWebnovelUrl, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Please enter a Hameln or Narou web novel URL.".to_string());
    }
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.starts_with("syosetu.org/")
        || trimmed.starts_with("ncode.syosetu.com/")
        || trimmed.starts_with("novel18.syosetu.com/")
    {
        format!("https://{trimmed}")
    } else {
        return Err(
            "Unsupported URL. Enter a link from syosetu.org, ncode.syosetu.com, or novel18.syosetu.com."
                .to_string(),
        );
    };

    let parsed = Url::parse(&with_scheme)
        .map_err(|_| "That does not look like a valid web novel URL.".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Only http and https URLs are supported.".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("URLs containing credentials are not allowed.".to_string());
    }
    let host = parsed
        .host_str()
        .map(|h| h.to_ascii_lowercase())
        .ok_or_else(|| "URL is missing a host name.".to_string())?;

    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|it| it.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    match host.as_str() {
        "syosetu.org" | "www.syosetu.org" => {
            if segments.len() < 2 || segments[0] != "novel" {
                return Err(
                    "Expected a Hameln novel URL such as https://syosetu.org/novel/432227/."
                        .to_string(),
                );
            }
            let id = segments[1];
            if id.is_empty() || id.len() > 12 || !id.bytes().all(|b| b.is_ascii_digit()) {
                return Err("Invalid Hameln novel ID in URL.".to_string());
            }
            let novel_id = id.to_string();
            let canonical_url = WebnovelProvider::Hameln.canonical_novel_url(&novel_id);
            Ok(ParsedWebnovelUrl {
                provider: WebnovelProvider::Hameln,
                novel_id,
                canonical_url,
            })
        }
        "ncode.syosetu.com" | "novel18.syosetu.com" => {
            let provider = if host == "novel18.syosetu.com" {
                WebnovelProvider::Narou18
            } else {
                WebnovelProvider::Narou
            };
            let raw_ncode = segments.first().copied().ok_or_else(|| {
                format!(
                    "Expected a Narou novel URL such as {}/n1234ab/.",
                    provider.canonical_origin()
                )
            })?;
            let ncode = raw_ncode.to_ascii_lowercase();
            if !is_valid_narou_ncode(&ncode) {
                return Err(
                    "Invalid Narou novel code in URL (expected a code like n1234ab).".to_string(),
                );
            }
            let canonical_url = provider.canonical_novel_url(&ncode);
            Ok(ParsedWebnovelUrl {
                provider,
                novel_id: ncode,
                canonical_url,
            })
        }
        _ => Err(
            "Unsupported site. Kyaru currently supports Hameln (syosetu.org) and Shousetsuka ni Narou (ncode.syosetu.com / novel18.syosetu.com)."
                .to_string(),
        ),
    }
}

pub fn is_valid_narou_ncode(ncode: &str) -> bool {
    let bytes = ncode.as_bytes();
    bytes.len() >= 4
        && bytes.len() <= 14
        && bytes[0] == b'n'
        && bytes[1..].iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Strict host allowlist for the desktop site-verification WebView.
pub fn is_allowed_webview_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "syosetu.org"
            | "www.syosetu.org"
            | "ncode.syosetu.com"
            | "novel18.syosetu.com"
            | "challenges.cloudflare.com"
    ) || lower.ends_with(".syosetu.org")
}

/// Detects Cloudflare Turnstile / JS challenge interstitial pages.
pub fn is_cloudflare_challenge(status: u16, body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let has_cf_marker = lower.contains("just a moment...")
        || lower.contains("cf-browser-verification")
        || lower.contains("/cdn-cgi/challenge-platform")
        || lower.contains("_cf_chl_opt")
        || lower.contains("attention required! | cloudflare")
        || lower.contains("verify you are human")
        || lower.contains("cf-turnstile");
    if has_cf_marker {
        return true;
    }
    matches!(status, 403 | 503) && (lower.contains("cloudflare") || lower.contains("cf-ray"))
}

/// Parses a Narou official JSON API response (`novelapi` or `novel18api`).
pub fn parse_narou_api_response(raw_json: &str) -> Result<NarouApiMeta, String> {
    let val: serde_json::Value = serde_json::from_str(raw_json)
        .map_err(|e| format!("Failed to parse Narou API JSON: {e}"))?;
    let arr = val
        .as_array()
        .ok_or_else(|| "Unexpected Narou API response shape".to_string())?;
    let item = arr
        .get(1)
        .and_then(|v| v.as_object())
        .ok_or_else(|| "Novel was not found in the Narou API.".to_string())?;

    let title = item
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Narou API entry is missing a title".to_string())?
        .to_string();
    let author = item
        .get("writer")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let description = item
        .get("story")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let total_chapters = item
        .get("general_all_no")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let novel_type = item.get("novel_type").and_then(|v| v.as_u64()).unwrap_or(1);
    let end_flag = item.get("end").and_then(|v| v.as_u64());
    let is_short_story = novel_type == 2;
    let status = if is_short_story {
        Some("Completed".to_string())
    } else {
        match end_flag {
            Some(0) => Some("Completed".to_string()),
            Some(1) => Some("Ongoing".to_string()),
            _ => None,
        }
    };

    Ok(NarouApiMeta {
        title,
        author,
        description,
        total_chapters: if is_short_story {
            1
        } else {
            total_chapters
        },
        is_short_story,
        status,
    })
}

/// Parses a Hameln (`syosetu.org`) novel index HTML page.
pub fn parse_hameln_toc(novel_id: &str, html: &str) -> Result<ParsedNovelToc, String> {
    let canonical = WebnovelProvider::Hameln.canonical_novel_url(novel_id);

    // 1. Title: prefer <span itemprop="name">...</span>, then <title> stripped of " - ハーメルン"
    let title = extract_first_capture(
        html,
        r#"(?is)<span[^>]*\bitemprop\s*=\s*["']name["'][^>]*>(.*?)</span>"#,
    )
    .or_else(|| {
        extract_first_capture(
            html,
            r#"(?is)<a[^>]*\bhref\s*=\s*["'][^"']*/novel/\d+/?["'][^>]*>\s*<span[^>]*style="font-size:120%"[^>]*>(.*?)</span>"#,
        )
    })
    .or_else(|| extract_first_capture(html, r#"(?is)<title>(.*?)</title>"#))
    .map(|raw| {
        let t = strip_html_to_text(&raw);
        t.trim_end_matches(" - ハーメルン")
            .trim_end_matches(" | ハーメルン")
            .trim()
            .to_string()
    })
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| format!("Hameln #{novel_id}"));

    // 2. Author: <span itemprop="author">...</span> or 作：<a ...>...</a>
    let author = extract_first_capture(
        html,
        r#"(?is)<span[^>]*\bitemprop\s*=\s*["']author["'][^>]*>(.*?)</span>"#,
    )
    .or_else(|| extract_first_capture(html, r#"(?is)作\s*[：:]\s*<a[^>]*>(.*?)</a>"#))
    .map(|raw| strip_html_to_text(&raw).trim().to_string())
    .unwrap_or_default();

    // 3. Description: <div class="ss">...</div> that isn't the chapter table or title block,
    // or <meta name="description" content="...">
    let description = extract_hameln_synopsis(html)
        .or_else(|| {
            extract_first_capture(
                html,
                r#"(?is)<meta[^>]*\bname\s*=\s*["']description["'][^>]*\bcontent\s*=\s*["']([^"']*)["']"#,
            )
            .map(|s| decode_html_entities(&s).trim().to_string())
        })
        .unwrap_or_default();

    // 4. Ongoing / Completed status
    let status = if html.contains("連載(完結)") || html.contains("完結済") || html.contains("短編") {
        Some("Completed".to_string())
    } else if html.contains("連載(連載中)") || html.contains("連載中") {
        Some("Ongoing".to_string())
    } else {
        None
    };

    // 5. Chapter list + arc headings from TOC rows
    let mut chapters: Vec<WebnovelChapterEntry> = Vec::new();
    let mut seen_numbers: HashSet<u32> = HashSet::new();
    let mut current_arc: Option<String> = None;

    let row_re = Regex::new(r#"(?is)<tr\b[^>]*>(.*?)</tr>"#).unwrap();
    let arc_td_re =
        Regex::new(r#"(?is)<td[^>]*\bcolspan\s*=\s*["']?2["']?[^>]*>(.*?)</td>"#).unwrap();
    let ch_link_re = Regex::new(&format!(
        r#"(?is)<a[^>]*\bhref\s*=\s*["'](?:\./|/novel/{}/|https?://syosetu\.org/novel/{}/)?(\d+)\.html["'][^>]*>(.*?)</a>"#,
        regex::escape(novel_id),
        regex::escape(novel_id)
    ))
    .unwrap();
    let date_re = Regex::new(r#"(\d{4}年\d{2}月\d{2}日|\d{4}/\d{2}/\d{2})"#).unwrap();

    for row_cap in row_re.captures_iter(html) {
        let row_html = &row_cap[1];
        if let Some(link_cap) = ch_link_re.captures(row_html) {
            if let Ok(num) = link_cap[1].parse::<u32>() {
                if num > 0 && seen_numbers.insert(num) {
                    let ch_title = strip_html_to_text(&link_cap[2]).trim().to_string();
                    let updated_at = date_re.captures(row_html).map(|c| c[1].to_string());
                    chapters.push(WebnovelChapterEntry {
                        number: num,
                        title: if ch_title.is_empty() {
                            format!("第{num}話")
                        } else {
                            ch_title
                        },
                        url: format!("https://syosetu.org/novel/{novel_id}/{num}.html"),
                        arc: current_arc.clone(),
                        updated_at,
                    });
                }
            }
        } else if let Some(arc_cap) = arc_td_re.captures(row_html) {
            let arc_text = strip_html_to_text(&arc_cap[1]).trim().to_string();
            if !arc_text.is_empty() {
                current_arc = Some(arc_text);
            }
        }
    }

    // Fallback scan outside <tr> if mobile/compact Hameln layout was returned
    if chapters.is_empty() {
        for link_cap in ch_link_re.captures_iter(html) {
            if let Ok(num) = link_cap[1].parse::<u32>() {
                if num > 0 && seen_numbers.insert(num) {
                    let ch_title = strip_html_to_text(&link_cap[2]).trim().to_string();
                    chapters.push(WebnovelChapterEntry {
                        number: num,
                        title: if ch_title.is_empty() {
                            format!("第{num}話")
                        } else {
                            ch_title
                        },
                        url: format!("https://syosetu.org/novel/{novel_id}/{num}.html"),
                        arc: None,
                        updated_at: None,
                    });
                }
            }
        }
    }

    chapters.sort_by_key(|c| c.number);

    // 6. Short story fallback: #honbun directly on the index page
    if chapters.is_empty() {
        if extract_element_inner_by_id(html, "honbun").is_some() {
            chapters.push(WebnovelChapterEntry {
                number: 1,
                title: title.clone(),
                url: canonical,
                arc: None,
                updated_at: None,
            });
            return Ok(ParsedNovelToc {
                title,
                author,
                description,
                status: Some("Completed".to_string()),
                chapters,
                is_short_story: true,
            });
        }
        return Err(
            "Could not find any chapters on this Hameln page. The novel may be private, deleted, or blocked by site verification."
                .to_string(),
        );
    }

    Ok(ParsedNovelToc {
        title,
        author,
        description,
        status,
        chapters,
        is_short_story: false,
    })
}

fn extract_hameln_synopsis(html: &str) -> Option<String> {
    // Hameln commonly puts synopsis inside <div class="ss"> immediately after header metadata
    // or in a div with itemprop="description".
    if let Some(desc_html) = extract_element_inner_by_attr(html, "itemprop", "description") {
        let text = strip_html_to_text(&desc_html).trim().to_string();
        if !text.is_empty() {
            return Some(text);
        }
    }
    None
}

/// Parses a single Hameln chapter page (`#maegaki`, `#honbun`, `#atogaki`).
pub fn parse_hameln_chapter(html: &str) -> Result<ParsedChapterContent, String> {
    let body_html = extract_element_inner_by_id(html, "honbun")
        .ok_or_else(|| "Could not find chapter body (#honbun) on Hameln page.".to_string())?;
    let preface_html = extract_element_inner_by_id(html, "maegaki")
        .filter(|s| !strip_html_to_text(s).trim().is_empty());
    let afterword_html = extract_element_inner_by_id(html, "atogaki")
        .filter(|s| !strip_html_to_text(s).trim().is_empty());
    let title = extract_first_capture(
        html,
        r#"(?is)<span[^>]*style="font-size:120%"[^>]*>(.*?)</span>"#,
    )
    .or_else(|| extract_first_capture(html, r#"(?is)<h1[^>]*>(.*?)</h1>"#))
    .map(|raw| strip_html_to_text(&raw).trim().to_string())
    .filter(|s| !s.is_empty());

    Ok(ParsedChapterContent {
        title,
        preface_html,
        body_html,
        afterword_html,
    })
}

/// Parses a single page of a Narou (`ncode.syosetu.com` / `novel18.syosetu.com`) TOC HTML.
/// Handles both modern (2024+ `.p-eplist`) and legacy (`.index_box`) markup.
pub fn parse_narou_toc_page(
    provider: WebnovelProvider,
    novel_id: &str,
    html: &str,
) -> ParsedNarouTocPage {
    let origin = provider.canonical_origin();
    let title = extract_element_inner_by_class(html, "p-novel__title")
        .or_else(|| extract_element_inner_by_class(html, "novel_title"))
        .map(|s| strip_html_to_text(&s).trim().to_string())
        .filter(|s| !s.is_empty());

    let author = extract_element_inner_by_class(html, "p-novel__author")
        .or_else(|| extract_element_inner_by_class(html, "novel_writername"))
        .map(|s| {
            let cleaned = strip_html_to_text(&s);
            cleaned
                .trim()
                .trim_start_matches("作者：")
                .trim_start_matches("作者:")
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty());

    let description = extract_element_inner_by_id(html, "novel_ex")
        .or_else(|| extract_element_inner_by_class(html, "p-novel__summary"))
        .map(|s| strip_html_to_text(&s).trim().to_string())
        .filter(|s| !s.is_empty());

    let mut chapters: Vec<WebnovelChapterEntry> = Vec::new();
    let mut seen: HashSet<u32> = HashSet::new();
    let mut current_arc: Option<String> = None;

    // Scan sequentially for arc headings and chapter links to preserve arc assignment.
    let token_re = Regex::new(&format!(
        r#"(?is)<div[^>]*\bclass\s*=\s*["'][^"']*(?:p-eplist__chapter-title|chapter_title)[^"']*["'][^>]*>(.*?)</div>|<a[^>]*\bhref\s*=\s*["']/{}/(\d+)/?["'][^>]*>(.*?)</a>"#,
        regex::escape(novel_id)
    ))
    .unwrap();

    for cap in token_re.captures_iter(html) {
        if let Some(arc_match) = cap.get(1) {
            let arc_text = strip_html_to_text(arc_match.as_str()).trim().to_string();
            if !arc_text.is_empty() {
                current_arc = Some(arc_text);
            }
        } else if let (Some(num_m), Some(title_m)) = (cap.get(2), cap.get(3)) {
            if let Ok(num) = num_m.as_str().parse::<u32>() {
                if num > 0 && seen.insert(num) {
                    let ch_title = strip_html_to_text(title_m.as_str()).trim().to_string();
                    chapters.push(WebnovelChapterEntry {
                        number: num,
                        title: if ch_title.is_empty() {
                            format!("第{num}話")
                        } else {
                            ch_title
                        },
                        url: format!("{origin}/{novel_id}/{num}/"),
                        arc: current_arc.clone(),
                        updated_at: None,
                    });
                }
            }
        }
    }

    // Pagination detection: look for `?p=<n>` links
    let pager_re = Regex::new(&format!(
        r#"(?i)href\s*=\s*["'][^"']*/{}/?\?p=(\d+)["']"#,
        regex::escape(novel_id)
    ))
    .unwrap();
    let mut max_page: u32 = 1;
    for cap in pager_re.captures_iter(html) {
        if let Ok(p) = cap[1].parse::<u32>() {
            max_page = max_page.max(p);
        }
    }
    let has_next_page = html.contains("c-pager__item--next")
        || html.contains("novelview_pager-next")
        || max_page > 1;

    ParsedNarouTocPage {
        title,
        author,
        description,
        chapters,
        max_page,
        has_next_page,
    }
}

/// Parses a single Narou chapter page (modern `.p-novel__text` + legacy `#novel_honbun` / `#novel_p` / `#novel_a`).
pub fn parse_narou_chapter(html: &str) -> Result<ParsedChapterContent, String> {
    let title = extract_element_inner_by_class(html, "p-novel__title")
        .or_else(|| extract_element_inner_by_class(html, "novel_subtitle"))
        .map(|s| strip_html_to_text(&s).trim().to_string())
        .filter(|s| !s.is_empty());

    let preface_html = extract_element_inner_by_class(html, "p-novel__text--preface")
        .or_else(|| extract_element_inner_by_id(html, "novel_p"))
        .filter(|s| !strip_html_to_text(s).trim().is_empty());

    let afterword_html = extract_element_inner_by_class(html, "p-novel__text--afterword")
        .or_else(|| extract_element_inner_by_id(html, "novel_a"))
        .filter(|s| !strip_html_to_text(s).trim().is_empty());

    // Modern Narou uses `<div class="js-novel-text p-novel__text">` for main body,
    // while preface/afterword also include `p-novel__text` alongside `--preface`/`--afterword`.
    let body_html = extract_narou_main_body(html)
        .or_else(|| extract_element_inner_by_id(html, "novel_honbun"))
        .ok_or_else(|| {
            "Could not find chapter body on Narou page.".to_string()
        })?;

    Ok(ParsedChapterContent {
        title,
        preface_html,
        body_html,
        afterword_html,
    })
}

fn extract_narou_main_body(html: &str) -> Option<String> {
    let re = Regex::new(r#"(?is)<div\b([^>]*\bclass\s*=\s*["'][^"']*\bp-novel__text\b[^"']*["'][^>]*)>"#).unwrap();
    for m in re.find_iter(html) {
        let open_tag = m.as_str();
        if open_tag.contains("p-novel__text--preface")
            || open_tag.contains("p-novel__text--afterword")
        {
            continue;
        }
        if let Some(inner) = extract_balanced_inner(html, m.start(), "div") {
            return Some(inner);
        }
    }
    None
}

fn extract_first_capture(html: &str, pattern: &str) -> Option<String> {
    let re = Regex::new(pattern).ok()?;
    re.captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// Extracts inner HTML of the first element with matching `id="..."`, handling nested tags of the same name.
pub fn extract_element_inner_by_id(html: &str, target_id: &str) -> Option<String> {
    let re = Regex::new(&format!(
        r#"(?is)<([a-z0-9]+)\b[^>]*\bid\s*=\s*["']{}["'][^>]*>"#,
        regex::escape(target_id)
    ))
    .ok()?;
    let cap = re.captures(html)?;
    let full = cap.get(0)?;
    let tag_name = cap.get(1)?.as_str().to_ascii_lowercase();
    extract_balanced_inner(html, full.start(), &tag_name)
}

fn extract_element_inner_by_attr(html: &str, attr_name: &str, attr_val: &str) -> Option<String> {
    let re = Regex::new(&format!(
        r#"(?is)<([a-z0-9]+)\b[^>]*\b{}\s*=\s*["']{}["'][^>]*>"#,
        regex::escape(attr_name),
        regex::escape(attr_val)
    ))
    .ok()?;
    let cap = re.captures(html)?;
    let full = cap.get(0)?;
    let tag_name = cap.get(1)?.as_str().to_ascii_lowercase();
    extract_balanced_inner(html, full.start(), &tag_name)
}

pub fn extract_element_inner_by_class(html: &str, target_class: &str) -> Option<String> {
    let re = Regex::new(&format!(
        r#"(?is)<([a-z0-9]+)\b[^>]*\bclass\s*=\s*["'](?:[^"']*\s)?{}(?:\s[^"']*)?["'][^>]*>"#,
        regex::escape(target_class)
    ))
    .ok()?;
    let cap = re.captures(html)?;
    let full = cap.get(0)?;
    let tag_name = cap.get(1)?.as_str().to_ascii_lowercase();
    extract_balanced_inner(html, full.start(), &tag_name)
}

fn extract_balanced_inner(html: &str, open_start: usize, tag_name: &str) -> Option<String> {
    let first_gt = html[open_start..].find('>')? + open_start;
    let content_start = first_gt + 1;
    let tag_re = Regex::new(&format!(r#"(?is)<(/)?{}\b([^>]*)>"#, regex::escape(tag_name))).ok()?;

    let mut depth: usize = 1;
    for cap in tag_re.captures_iter(&html[content_start..]) {
        let m = cap.get(0)?;
        let is_closing = cap.get(1).is_some();
        let attrs = cap.get(2).map(|x| x.as_str()).unwrap_or("");
        let is_self_closing = !is_closing && attrs.trim_end().ends_with('/');
        if is_self_closing {
            continue;
        }
        if is_closing {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(html[content_start..content_start + m.start()].to_string());
            }
        } else {
            depth += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hameln_and_narou_urls_including_hash_and_chapters() {
        let h = parse_webnovel_url("https://syosetu.org/novel/432227/#").unwrap();
        assert_eq!(h.provider, WebnovelProvider::Hameln);
        assert_eq!(h.novel_id, "432227");
        assert_eq!(h.canonical_url, "https://syosetu.org/novel/432227/");

        let h_ch = parse_webnovel_url("https://syosetu.org/novel/432227/12.html").unwrap();
        assert_eq!(h_ch.canonical_url, "https://syosetu.org/novel/432227/");

        let n = parse_webnovel_url("https://ncode.syosetu.com/N1234AB/5/").unwrap();
        assert_eq!(n.provider, WebnovelProvider::Narou);
        assert_eq!(n.novel_id, "n1234ab");
        assert_eq!(n.canonical_url, "https://ncode.syosetu.com/n1234ab/");

        let r18 = parse_webnovel_url("https://novel18.syosetu.com/n9876cd/").unwrap();
        assert_eq!(r18.provider, WebnovelProvider::Narou18);
        assert_eq!(r18.r18_cookie(), Some("over18=yes"));

        assert!(parse_webnovel_url("https://example.com/novel/123").is_err());
        assert!(parse_webnovel_url("javascript:alert(1)").is_err());
        assert!(parse_webnovel_url("https://user:pass@syosetu.org/novel/123/").is_err());
    }

    impl ParsedWebnovelUrl {
        fn r18_cookie(&self) -> Option<&'static str> {
            self.provider.r18_cookie_header()
        }
    }

    #[test]
    fn parses_hameln_toc_and_chapter_with_notes() {
        let toc_html = r#"
        <html><head><title>異世界テスト - ハーメルン</title></head><body>
          <span itemprop="name">異世界テスト</span>
          作：<a href="/user/1/">テスト作者</a>
          <div itemprop="description">あらすじ本文<br>二行目</div>
          <div>連載(連載中)</div>
          <table>
            <tr><td colspan="2"><strong>第一章　旅立ち</strong></td></tr>
            <tr><td><a href="./1.html">第一話</a></td><td>2025年01月10日</td></tr>
            <tr><td><a href="./2.html">第二話</a></td><td>2025年01月12日</td></tr>
          </table>
        </body></html>"#;

        let toc = parse_hameln_toc("432227", toc_html).unwrap();
        assert_eq!(toc.title, "異世界テスト");
        assert_eq!(toc.author, "テスト作者");
        assert_eq!(toc.status.as_deref(), Some("Ongoing"));
        assert_eq!(toc.chapters.len(), 2);
        assert_eq!(toc.chapters[0].arc.as_deref(), Some("第一章　旅立ち"));
        assert_eq!(
            toc.chapters[1].url,
            "https://syosetu.org/novel/432227/2.html"
        );

        let ch_html = r#"
        <div id="maegaki"><p>前書き</p></div>
        <div id="honbun"><p id="1">本文<div class="inner">ネスト</div></p></div>
        <div id="atogaki"><p>後書き</p></div>
        "#;
        let ch = parse_hameln_chapter(ch_html).unwrap();
        assert!(ch.preface_html.unwrap().contains("前書き"));
        assert!(ch.body_html.contains("ネスト"));
        assert!(ch.afterword_html.unwrap().contains("後書き"));
    }

    #[test]
    fn parses_narou_api_modern_toc_and_chapter() {
        let api_json = r#"[{"allcount":1},{"title":"なろう小説","writer":"太郎","story":"紹介文","general_all_no":120,"novel_type":1,"end":1}]"#;
        let meta = parse_narou_api_response(api_json).unwrap();
        assert_eq!(meta.title, "なろう小説");
        assert_eq!(meta.total_chapters, 120);
        assert_eq!(meta.status.as_deref(), Some("Ongoing"));
        assert!(!meta.is_short_story);

        let toc_html = r#"
        <div class="p-eplist">
          <div class="p-eplist__chapter-title">序章</div>
          <div class="p-eplist__sublist">
            <a class="p-eplist__subtitle" href="/n1234ab/1/">プロローグ</a>
          </div>
          <div class="p-eplist__sublist">
            <a class="p-eplist__subtitle" href="/n1234ab/2/">本編開始</a>
          </div>
        </div>
        <a class="c-pager__item--last" href="/n1234ab/?p=2">最後へ</a>
        "#;
        let page = parse_narou_toc_page(WebnovelProvider::Narou, "n1234ab", toc_html);
        assert_eq!(page.chapters.len(), 2);
        assert_eq!(page.chapters[0].arc.as_deref(), Some("序章"));
        assert_eq!(page.max_page, 2);

        let ch_html = r#"
        <h1 class="p-novel__title">プロローグ</h1>
        <div class="js-novel-text p-novel__text p-novel__text--preface"><p>まえがき</p></div>
        <div class="js-novel-text p-novel__text"><p id="L1">ほんぶん</p></div>
        <div class="js-novel-text p-novel__text p-novel__text--afterword"><p>あとがき</p></div>
        "#;
        let ch = parse_narou_chapter(ch_html).unwrap();
        assert_eq!(ch.title.as_deref(), Some("プロローグ"));
        assert!(ch.preface_html.unwrap().contains("まえがき"));
        assert!(ch.body_html.contains("ほんぶん"));
        assert!(ch.afterword_html.unwrap().contains("あとがき"));
    }

    #[test]
    fn detects_cloudflare_challenge_and_validates_webview_hosts() {
        assert!(is_cloudflare_challenge(
            403,
            "<html><title>Just a moment...</title></html>"
        ));
        assert!(!is_cloudflare_challenge(
            200,
            "<html><div id=\"honbun\">本文</div></html>"
        ));
        assert!(is_allowed_webview_host("syosetu.org"));
        assert!(is_allowed_webview_host("challenges.cloudflare.com"));
        assert!(!is_allowed_webview_host("evil.example.com"));
    }
}
