use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use regex::{Regex, RegexBuilder};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::covers::CoverStore;
use crate::db::error::DbError;
use crate::db::library::{create_work, get_work_detail, upsert_unit};
use crate::db::models::{
    CreateWorkInput, MediaCategory, TrackingStatus, Unit, UnitKind, UpsertUnitInput, WorkDetail,
    WorkStatus,
};
use crate::db::priority_writer::{DbHandle, DbPriority};
use crate::media_assets::{
    bind_unit_local_path_conn, bind_unit_managed_conn, build_media_asset_info,
    infer_asset_kind_and_mime, validate_local_media_file, MediaAssetInfo, MediaAssetKind,
};

const MAX_EPUB_ENTRIES: usize = 16_384;
const MAX_EPUB_XML_BYTES: usize = 8 * 1024 * 1024;
const MAX_EPUB_ENTRY_BYTES: usize = 32 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 8;
const DEFAULT_SEARCH_LIMIT: usize = 50;
const MAX_SEARCH_LIMIT: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EpubStripOptions {
    #[serde(default = "default_epub_strip_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub custom_patterns: Vec<String>,
}

fn default_epub_strip_enabled() -> bool {
    true
}

impl Default for EpubStripOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            custom_patterns: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TitleCleanResult {
    pub cleaned: String,
    pub raw: String,
    #[serde(default)]
    pub stripped_tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DerivedEpubTarget {
    pub suggested_work_title: String,
    pub suggested_unit_title: String,
    pub suggested_number_label: String,
    pub suggested_unit_kind: UnitKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpubImportPreview {
    pub file_name: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub raw_title: String,
    pub cleaned_title: String,
    #[serde(default)]
    pub stripped_tags: Vec<String>,
    pub author: Option<String>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub book_id: String,
    pub total_chars: u64,
    pub chapter_count: usize,
    pub direction: String,
    pub suggested_work_title: String,
    pub suggested_unit_title: String,
    pub suggested_number_label: String,
    pub suggested_unit_kind: UnitKind,
    pub matched_work_uid: Option<String>,
    pub matched_work_title: Option<String>,
    pub cover_preview_data_url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportEpubTargetInput {
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub work_title: Option<String>,
    #[serde(default)]
    pub subcategory: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub unit_kind: Option<UnitKind>,
    #[serde(default)]
    pub number_label: Option<String>,
    #[serde(default)]
    pub unit_title: Option<String>,
    #[serde(default)]
    pub sort_index: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedEpubResult {
    pub work: WorkDetail,
    pub unit: Unit,
    pub media_asset: MediaAssetInfo,
    pub manifest: EpubBookManifest,
    pub created_work: bool,
    pub created_unit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EpubTocEntry {
    pub label: String,
    pub href: String,
    pub chapter_index: Option<u32>,
    pub char_offset: Option<u64>,
    #[serde(default)]
    pub children: Vec<EpubTocEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EpubSpineChapter {
    pub index: u32,
    pub href: String,
    pub id: String,
    pub media_type: String,
    pub title: Option<String>,
    pub char_count: u64,
    pub cumulative_char_start: u64,
    pub cumulative_char_end: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EpubBookManifest {
    pub unit_uid: String,
    pub book_id: String,
    pub title: String,
    pub raw_title: String,
    #[serde(default)]
    pub stripped_tags: Vec<String>,
    pub author: Option<String>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub direction: String,
    pub cover_href: Option<String>,
    pub total_chars: u64,
    pub spine: Vec<EpubSpineChapter>,
    pub toc: Vec<EpubTocEntry>,
    pub stylesheet_hrefs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EpubChapterContent {
    pub unit_uid: String,
    pub chapter_index: u32,
    pub href: String,
    pub base_dir: String,
    pub body_html: String,
    pub scoped_styles: String,
    pub char_count: u64,
    pub cumulative_char_start: u64,
    pub cumulative_char_end: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EpubSearchMatch {
    pub chapter_index: u32,
    pub chapter_title: Option<String>,
    pub char_offset: u64,
    pub global_char_offset: u64,
    pub snippet: String,
    pub match_text: String,
}

#[derive(Debug, Clone)]
pub struct EpubResourcePayload {
    pub bytes: Vec<u8>,
    pub mime_type: String,
}

#[derive(Debug, Clone)]
struct CachedChapterData {
    index: u32,
    href: String,
    id: String,
    media_type: String,
    title: Option<String>,
    raw_xhtml: String,
    plain_text: String,
    char_count: u64,
    cumulative_char_start: u64,
    cumulative_char_end: u64,
    fragment_offsets: HashMap<String, u64>,
}

#[derive(Debug, Clone)]
struct ParsedEpub {
    file_path: PathBuf,
    raw_manifest: EpubBookManifest,
    cover_zip_path: Option<String>,
    series: Option<String>,
    series_index: Option<String>,
    raw_stylesheets: HashMap<String, String>,
    chapters: Vec<CachedChapterData>,
    mime_by_path: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct CacheRecord {
    unit_uid: String,
    file_path: PathBuf,
    modified_ms: i64,
    file_len: u64,
    strip_options: EpubStripOptions,
    parsed: Arc<ParsedEpub>,
}

#[derive(Clone, Default)]
pub struct EpubCache {
    inner: Arc<Mutex<Vec<CacheRecord>>>,
}

impl EpubCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn invalidate_unit(&self, unit_uid: &str) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.retain(|r| r.unit_uid != unit_uid);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear();
        }
    }

    fn get_if_fresh(
        &self,
        unit_uid: &str,
        file_path: &Path,
        modified_ms: i64,
        file_len: u64,
        strip_options: Option<&EpubStripOptions>,
    ) -> Option<Arc<ParsedEpub>> {
        let mut guard = self.inner.lock().ok()?;
        let pos = guard.iter().position(|r| {
            r.unit_uid == unit_uid
                && r.file_path == file_path
                && r.modified_ms == modified_ms
                && r.file_len == file_len
                && strip_options.map(|o| &r.strip_options == o).unwrap_or(true)
        })?;
        let rec = guard.remove(pos);
        let parsed = Arc::clone(&rec.parsed);
        guard.push(rec);
        Some(parsed)
    }

    fn insert(
        &self,
        unit_uid: String,
        file_path: PathBuf,
        modified_ms: i64,
        file_len: u64,
        strip_options: EpubStripOptions,
        parsed: Arc<ParsedEpub>,
    ) {
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        guard.retain(|r| r.unit_uid != unit_uid);
        while guard.len() >= MAX_CACHE_ENTRIES {
            guard.remove(0);
        }
        guard.push(CacheRecord {
            unit_uid,
            file_path,
            modified_ms,
            file_len,
            strip_options,
            parsed,
        });
    }
}

/// Validates and normalizes an internal EPUB ZIP path, rejecting traversal or NUL bytes.
pub fn normalize_epub_path(raw_path: &str) -> Result<String, DbError> {
    if raw_path.contains('\0') {
        return Err(DbError::Validation("EPUB path contains NUL byte".into()));
    }
    let without_frag = raw_path.split(['#', '?']).next().unwrap_or("");
    let decoded = percent_decode_utf8(without_frag);
    let unified = decoded.replace('\\', "/");
    let mut stack: Vec<&str> = Vec::new();
    for seg in unified.split('/') {
        match seg {
            "" | "." => continue,
            ".." => {
                if stack.pop().is_none() {
                    return Err(DbError::Validation(format!(
                        "EPUB path escapes archive root: {raw_path}"
                    )));
                }
            }
            part => stack.push(part),
        }
    }
    if stack.is_empty() {
        return Err(DbError::Validation("EPUB path cannot be empty".into()));
    }
    Ok(stack.join("/"))
}

/// Resolves a relative href within an EPUB against `base_dir` (empty string or `OEBPS/Text`).
/// Returns `None` for external or blocked schemes (`http:`, `javascript:`, `data:`, etc.).
pub fn resolve_epub_href(base_dir: &str, raw_href: &str) -> Option<(String, Option<String>)> {
    let trimmed = raw_href.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(colon) = lower.find(':') {
        let scheme = &lower[..colon];
        if !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return None;
        }
    }

    let (path_and_query, frag) = match trimmed.split_once('#') {
        Some((p, f)) => {
            let f_trimmed = f.trim();
            (
                p,
                if f_trimmed.is_empty() {
                    None
                } else {
                    Some(percent_decode_utf8(f_trimmed))
                },
            )
        }
        None => (trimmed, None),
    };
    let path_only = path_and_query.split('?').next().unwrap_or("");
    let decoded = percent_decode_utf8(path_only).replace('\\', "/");

    let combined = if decoded.starts_with('/') {
        decoded.trim_start_matches('/').to_string()
    } else if base_dir.is_empty() {
        decoded
    } else {
        format!("{}/{decoded}", base_dir.trim_end_matches('/'))
    };

    let normalized = normalize_epub_path(&combined).ok()?;
    Some((normalized, frag))
}

fn parent_dir(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

pub fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for (idx, seg) in path.split('/').enumerate() {
        if idx > 0 {
            out.push('/');
        }
        for b in seg.as_bytes() {
            if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~') {
                out.push(*b as char);
            } else {
                out.push('%');
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0F) as usize] as char);
            }
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Counts Japanese + alphanumeric characters following the ttu/Hoshi standard:
/// excludes whitespace (including ideographic space U+3000), ASCII punctuation/symbols,
/// and control characters.
pub fn is_hoshi_countable_char(c: char) -> bool {
    if c.is_whitespace() || c.is_control() || c == '\u{3000}' || c == '\u{FEFF}' {
        return false;
    }
    let code = c as u32;
    c.is_ascii_alphanumeric()
        || (0x3001..=0x303F).contains(&code)
        || (0x3040..=0x309F).contains(&code)
        || (0x30A0..=0x30FF).contains(&code)
        || (0x31F0..=0x31FF).contains(&code)
        || (0x3400..=0x4DBF).contains(&code)
        || (0x4E00..=0x9FFF).contains(&code)
        || (0xF900..=0xFAFF).contains(&code)
        || (0xFF01..=0xFF60).contains(&code)
        || (0xFF65..=0xFF9F).contains(&code)
        || (0xFFE0..=0xFFE6).contains(&code)
        || (0x20000..=0x2FA1F).contains(&code)
        || matches!(
            c,
            '…' | '‥' | '―' | '—' | '─' | '‼' | '⁉' | '⁇' | '⁈' | '・' | '※'
        )
}

pub fn count_hoshi_chars_str(text: &str) -> u64 {
    text.chars().filter(|&c| is_hoshi_countable_char(c)).count() as u64
}

/// Counts countable characters in XHTML/HTML while ignoring `<head>`, `<script>`,
/// `<style>`, `<noscript>`, `<template>`, `<svg>`, `<rt>`, and `<rp>` tags.
pub fn count_hoshi_chars_in_html(raw_xhtml: &str) -> u64 {
    extract_chapter_text_and_fragments(raw_xhtml).0
}

fn extract_chapter_text_and_fragments(raw_xhtml: &str) -> (u64, String, HashMap<String, u64>) {
    let mut reader = Reader::from_str(raw_xhtml);
    reader.config_mut().check_end_names = false;
    reader.config_mut().trim_text(false);

    let mut buf = Vec::new();
    let mut in_body = !raw_xhtml.to_ascii_lowercase().contains("<body");
    let mut skip_stack: Vec<String> = Vec::new();
    let mut countable_total: u64 = 0;
    let mut plain_text = String::new();
    let mut fragments: HashMap<String, u64> = HashMap::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = local_name_lower(e.name().into_inner().as_ref());
                if name == "body" {
                    in_body = true;
                } else if !in_body {
                    // Wait until <body> begins.
                } else if is_text_excluded_tag(&name) {
                    skip_stack.push(name);
                } else {
                    if let Some(id_val) = attr_value(&e, b"id") {
                        let trimmed = id_val.trim();
                        if !trimmed.is_empty() {
                            fragments.entry(trimmed.to_string()).or_insert(countable_total);
                        }
                    }
                    if is_block_break_tag(&name) && !plain_text.is_empty() && !plain_text.ends_with('\n') {
                        plain_text.push('\n');
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let name = local_name_lower(e.name().into_inner().as_ref());
                if in_body && skip_stack.is_empty() {
                    if let Some(id_val) = attr_value(&e, b"id") {
                        let trimmed = id_val.trim();
                        if !trimmed.is_empty() {
                            fragments.entry(trimmed.to_string()).or_insert(countable_total);
                        }
                    }
                    if is_block_break_tag(&name) && !plain_text.is_empty() && !plain_text.ends_with('\n') {
                        plain_text.push('\n');
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = local_name_lower(e.name().into_inner().as_ref());
                if name == "body" {
                    in_body = false;
                } else if let Some(pos) = skip_stack.iter().rposition(|t| t == &name) {
                    skip_stack.truncate(pos);
                } else if in_body && skip_stack.is_empty() && is_block_break_tag(&name) && !plain_text.is_empty() && !plain_text.ends_with('\n') {
                    plain_text.push('\n');
                }
            }
            Ok(Event::Text(t)) => {
                if in_body && skip_stack.is_empty() {
                    let decoded = decode_xml_or_html_text(&t.xml10_content());
                    for ch in decoded.chars() {
                        if is_hoshi_countable_char(ch) {
                            countable_total += 1;
                        }
                        if ch == '\r' {
                            continue;
                        }
                        if ch == '\n' || ch == '\t' {
                            if !plain_text.ends_with('\n') && !plain_text.ends_with(' ') {
                                plain_text.push(' ');
                            }
                        } else {
                            plain_text.push(ch);
                        }
                    }
                }
            }
            Ok(Event::CData(t)) => {
                if in_body && skip_stack.is_empty() {
                    let text: &str = t.as_ref();
                    for ch in text.chars() {
                        if is_hoshi_countable_char(ch) {
                            countable_total += 1;
                        }
                        if ch != '\r' {
                            plain_text.push(ch);
                        }
                    }
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if in_body && skip_stack.is_empty() {
                    if let Some(resolved) = resolve_general_ref(r.as_ref().as_bytes()) {
                        for ch in resolved.chars() {
                            if is_hoshi_countable_char(ch) {
                                countable_total += 1;
                            }
                            if ch != '\r' {
                                plain_text.push(ch);
                            }
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    (countable_total, plain_text, fragments)
}

fn is_text_excluded_tag(name: &str) -> bool {
    matches!(
        name,
        "head" | "script" | "style" | "noscript" | "template" | "svg" | "rt" | "rp"
    )
}

fn is_block_break_tag(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "br"
            | "hr"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "blockquote"
            | "tr"
            | "section"
            | "article"
            | "header"
            | "footer"
    )
}

fn resolve_general_ref(raw: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(raw).ok()?.trim();
    if let Some(hex) = s.strip_prefix("#x").or_else(|| s.strip_prefix("#X")) {
        let code = u32::from_str_radix(hex, 16).ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    if let Some(dec) = s.strip_prefix('#') {
        let code = dec.parse::<u32>().ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    html_named_entity(s).map(|v| v.to_string())
}

fn html_named_entity(name: &str) -> Option<&'static str> {
    match name {
        "amp" => Some("&"),
        "lt" => Some("<"),
        "gt" => Some(">"),
        "quot" => Some("\""),
        "apos" => Some("'"),
        "nbsp" => Some("\u{00A0}"),
        "emsp" => Some("\u{2003}"),
        "ensp" => Some("\u{2002}"),
        "thinsp" => Some("\u{2009}"),
        "ndash" => Some("–"),
        "mdash" => Some("—"),
        "hellip" => Some("…"),
        "lsquo" => Some("‘"),
        "rsquo" => Some("’"),
        "ldquo" => Some("“"),
        "rdquo" => Some("”"),
        "laquo" => Some("«"),
        "raquo" => Some("»"),
        "middot" => Some("·"),
        "bull" => Some("•"),
        "copy" => Some("©"),
        "reg" => Some("®"),
        "trade" => Some("™"),
        "times" => Some("×"),
        "divide" => Some("÷"),
        "plusmn" => Some("±"),
        "yen" => Some("¥"),
        "euro" => Some("€"),
        "cent" => Some("¢"),
        "deg" => Some("°"),
        _ => None,
    }
}

fn decode_xml_or_html_text(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        if let Some(semi) = after_amp.find(';') {
            if semi > 0 && semi <= 12 {
                let name = &after_amp[..semi];
                if let Some(val) = resolve_general_ref(name.as_bytes()) {
                    out.push_str(&val);
                    rest = &after_amp[semi + 1..];
                    continue;
                }
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn local_name_lower(raw: &[u8]) -> String {
    let slice = match raw.iter().rposition(|&b| b == b':') {
        Some(idx) => &raw[idx + 1..],
        None => raw,
    };
    String::from_utf8_lossy(slice).to_ascii_lowercase()
}

fn full_name_lower(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).to_ascii_lowercase()
}

fn attr_value(tag: &BytesStart<'_>, target_local_name: &[u8]) -> Option<String> {
    for attr in tag.attributes().flatten() {
        let key = attr.key.as_ref().as_bytes();
        let local = match key.iter().rposition(|&b| b == b':') {
            Some(idx) => &key[idx + 1..],
            None => key,
        };
        if local.eq_ignore_ascii_case(target_local_name) {
            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                return Some(v.into_owned());
            }
        }
    }
    None
}

struct ZipIndex {
    exact: HashMap<String, usize>,
    lower: HashMap<String, usize>,
}

fn build_zip_index<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Result<ZipIndex, DbError> {
    if archive.len() > MAX_EPUB_ENTRIES {
        return Err(DbError::Validation(format!(
            "EPUB archive has too many entries ({})",
            archive.len()
        )));
    }
    let mut exact = HashMap::with_capacity(archive.len());
    let mut lower = HashMap::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| DbError::Validation(format!("Invalid EPUB ZIP entry #{i}: {e}")))?;
        if entry.is_symlink() || entry.is_dir() {
            continue;
        }
        let raw_name = String::from_utf8_lossy(entry.name_raw()).into_owned();
        if entry.enclosed_name().is_none() {
            return Err(DbError::Validation(format!(
                "Unsafe path in EPUB archive: {raw_name}"
            )));
        }
        if let Ok(norm) = normalize_epub_path(&raw_name) {
            lower.entry(norm.to_ascii_lowercase()).or_insert(i);
            exact.entry(norm).or_insert(i);
        }
    }
    Ok(ZipIndex { exact, lower })
}

fn read_zip_entry_bytes<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: &ZipIndex,
    epub_path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, DbError> {
    let norm = normalize_epub_path(epub_path)?;
    let entry_idx = index
        .exact
        .get(&norm)
        .copied()
        .or_else(|| index.lower.get(&norm.to_ascii_lowercase()).copied())
        .ok_or_else(|| DbError::NotFound(format!("EPUB entry not found: {norm}")))?;

    let mut entry = archive
        .by_index(entry_idx)
        .map_err(|e| DbError::Validation(format!("Failed reading EPUB entry {norm}: {e}")))?;
    if entry.is_symlink() {
        return Err(DbError::Validation(format!(
            "EPUB entry '{norm}' is a symlink"
        )));
    }
    if entry.size() > max_bytes as u64 {
        return Err(DbError::Validation(format!(
            "EPUB entry '{norm}' exceeds maximum allowed size ({max_bytes} bytes)"
        )));
    }
    let mut buf = Vec::new();
    let n = (&mut entry)
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)?;
    if n > max_bytes {
        return Err(DbError::Validation(format!(
            "EPUB entry '{norm}' decompressed size exceeds limit"
        )));
    }
    Ok(buf)
}

fn read_zip_entry_string<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: &ZipIndex,
    epub_path: &str,
    max_bytes: usize,
) -> Result<String, DbError> {
    let bytes = read_zip_entry_bytes(archive, index, epub_path, max_bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[derive(Debug, Clone)]
struct OpfManifestItem {
    id: String,
    href: String,
    media_type: String,
    properties: Vec<String>,
}

#[derive(Debug, Clone)]
struct OpfSpineItemRef {
    idref: String,
}

#[derive(Debug, Default)]
struct OpfPackage {
    title: String,
    author: Option<String>,
    publisher: Option<String>,
    series: Option<String>,
    series_index: Option<String>,
    language: Option<String>,
    book_identifier: Option<String>,
    direction: String,
    cover_meta_id: Option<String>,
    spine_toc_id: Option<String>,
    manifest: HashMap<String, OpfManifestItem>,
    manifest_order: Vec<OpfManifestItem>,
    spine: Vec<OpfSpineItemRef>,
}

fn parse_container_opf_path(container_xml: &str) -> Result<String, DbError> {
    let mut reader = Reader::from_str(container_xml);
    let mut buf = Vec::new();
    let mut fallback: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if local_name_lower(e.name().into_inner().as_ref()) == "rootfile" {
                    if let Some(full_path) = attr_value(&e, b"full-path") {
                        let media = attr_value(&e, b"media-type").unwrap_or_default();
                        let norm = normalize_epub_path(&full_path)?;
                        if media.eq_ignore_ascii_case("application/oebps-package+xml") {
                            return Ok(norm);
                        }
                        if fallback.is_none() {
                            fallback = Some(norm);
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(DbError::Validation(format!(
                    "Invalid EPUB container.xml: {e}"
                )))
            }
            _ => {}
        }
        buf.clear();
    }

    fallback.ok_or_else(|| DbError::Validation("EPUB container.xml has no rootfile".into()))
}

fn record_opf_meta_attrs(pkg: &mut OpfPackage, e: &BytesStart<'_>) {
    let Some(name) = attr_value(e, b"name") else {
        return;
    };
    let Some(content) = attr_value(e, b"content") else {
        return;
    };
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return;
    }
    if name.eq_ignore_ascii_case("cover") {
        pkg.cover_meta_id = Some(trimmed.to_string());
    } else if name.eq_ignore_ascii_case("calibre:series") && pkg.series.is_none() {
        pkg.series = Some(trimmed.to_string());
    } else if name.eq_ignore_ascii_case("calibre:series_index") && pkg.series_index.is_none() {
        pkg.series_index = Some(trimmed.to_string());
    }
}

fn parse_opf(opf_xml: &str, opf_dir: &str) -> Result<OpfPackage, DbError> {
    let mut reader = Reader::from_str(opf_xml);
    let mut buf = Vec::new();
    let mut pkg = OpfPackage {
        direction: "ltr".to_string(),
        ..Default::default()
    };

    let mut in_metadata = false;
    let mut in_manifest = false;
    let mut in_spine = false;
    let mut cur_meta_tag = String::new();
    let mut cur_meta_property: Option<String> = None;
    let mut cur_text = String::new();
    let mut unique_identifier_id: Option<String> = None;
    let mut first_identifier: Option<String> = None;
    let mut matching_unique_identifier: Option<String> = None;
    let mut cur_ident_id: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                match local.as_str() {
                    "package" => {
                        unique_identifier_id = attr_value(&e, b"unique-identifier");
                    }
                    "metadata" => in_metadata = true,
                    "manifest" => in_manifest = true,
                    "spine" => {
                        in_spine = true;
                        if let Some(ppd) = attr_value(&e, b"page-progression-direction") {
                            if ppd.eq_ignore_ascii_case("rtl") {
                                pkg.direction = "rtl".to_string();
                            } else if ppd.eq_ignore_ascii_case("ltr") {
                                pkg.direction = "ltr".to_string();
                            }
                        }
                        if pkg.spine_toc_id.is_none() {
                            pkg.spine_toc_id = attr_value(&e, b"toc");
                        }
                    }
                    "meta" if in_metadata => {
                        record_opf_meta_attrs(&mut pkg, &e);
                        cur_meta_tag = local;
                        cur_meta_property = attr_value(&e, b"property");
                        cur_text.clear();
                        cur_ident_id = attr_value(&e, b"id");
                    }
                    "item" if in_manifest => {
                        record_opf_manifest_item(&mut pkg, &e, opf_dir);
                    }
                    "itemref" if in_spine => {
                        if let Some(idref) = attr_value(&e, b"idref") {
                            pkg.spine.push(OpfSpineItemRef { idref });
                        }
                    }
                    _ if in_metadata => {
                        cur_meta_tag = local;
                        cur_meta_property = None;
                        cur_text.clear();
                        cur_ident_id = attr_value(&e, b"id");
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                match local.as_str() {
                    "meta" if in_metadata => {
                        record_opf_meta_attrs(&mut pkg, &e);
                    }
                    "item" if in_manifest => {
                        record_opf_manifest_item(&mut pkg, &e, opf_dir);
                    }
                    "itemref" if in_spine => {
                        if let Some(idref) = attr_value(&e, b"idref") {
                            pkg.spine.push(OpfSpineItemRef { idref });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
                if in_metadata && !cur_meta_tag.is_empty() {
                    cur_text.push_str(&decode_xml_or_html_text(&t.xml10_content()));
                }
            }
            Ok(Event::CData(t)) => {
                if in_metadata && !cur_meta_tag.is_empty() {
                    cur_text.push_str(t.as_ref());
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                match local.as_str() {
                    "metadata" => in_metadata = false,
                    "manifest" => in_manifest = false,
                    "spine" => in_spine = false,
                    _ if in_metadata && local == cur_meta_tag => {
                        let trimmed = cur_text.trim().to_string();
                        if !trimmed.is_empty() {
                            match local.as_str() {
                                "title" if pkg.title.is_empty() => pkg.title = trimmed,
                                "creator" if pkg.author.is_none() => pkg.author = Some(trimmed),
                                "publisher" if pkg.publisher.is_none() => {
                                    pkg.publisher = Some(trimmed)
                                }
                                "language" if pkg.language.is_none() => {
                                    pkg.language = Some(trimmed)
                                }
                                "meta" => {
                                    if let Some(prop) = cur_meta_property.as_deref() {
                                        if prop.eq_ignore_ascii_case("belongs-to-collection")
                                            && pkg.series.is_none()
                                        {
                                            pkg.series = Some(trimmed);
                                        } else if prop.eq_ignore_ascii_case("group-position")
                                            && pkg.series_index.is_none()
                                        {
                                            pkg.series_index = Some(trimmed);
                                        }
                                    }
                                }
                                "identifier" => {
                                    if first_identifier.is_none() {
                                        first_identifier = Some(trimmed.clone());
                                    }
                                    if let (Some(target), Some(cur)) =
                                        (&unique_identifier_id, &cur_ident_id)
                                    {
                                        if target == cur {
                                            matching_unique_identifier = Some(trimmed);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        cur_meta_tag.clear();
                        cur_meta_property = None;
                        cur_text.clear();
                        cur_ident_id = None;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(DbError::Validation(format!("Invalid OPF XML: {e}"))),
            _ => {}
        }
        buf.clear();
    }

    pkg.book_identifier = matching_unique_identifier.or(first_identifier);
    Ok(pkg)
}

fn record_opf_manifest_item(pkg: &mut OpfPackage, e: &BytesStart<'_>, opf_dir: &str) {
    let Some(id) = attr_value(e, b"id") else {
        return;
    };
    let Some(raw_href) = attr_value(e, b"href") else {
        return;
    };
    let Some((href, _)) = resolve_epub_href(opf_dir, &raw_href) else {
        return;
    };
    let media_type = attr_value(e, b"media-type").unwrap_or_default();
    let properties = attr_value(e, b"properties")
        .unwrap_or_default()
        .split_ascii_whitespace()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    let item = OpfManifestItem {
        id: id.clone(),
        href,
        media_type,
        properties,
    };
    pkg.manifest_order.push(item.clone());
    pkg.manifest.insert(id, item);
}

fn is_xhtml_media_type(media_type: &str, href: &str) -> bool {
    let mt = media_type.to_ascii_lowercase();
    if mt == "application/xhtml+xml" || mt == "text/html" || mt == "image/svg+xml" {
        return true;
    }
    let lower = href.to_ascii_lowercase();
    mt.is_empty()
        && (lower.ends_with(".xhtml")
            || lower.ends_with(".html")
            || lower.ends_with(".htm")
            || lower.ends_with(".svg"))
}

fn resolve_cover_zip_path(pkg: &OpfPackage) -> Option<String> {
    if let Some(cover_id) = &pkg.cover_meta_id {
        if let Some(item) = pkg.manifest.get(cover_id) {
            if item.media_type.starts_with("image/") {
                return Some(item.href.clone());
            }
        }
    }
    for item in &pkg.manifest_order {
        if item.properties.iter().any(|p| p == "cover-image")
            && item.media_type.starts_with("image/")
        {
            return Some(item.href.clone());
        }
    }
    for item in &pkg.manifest_order {
        if item.media_type.starts_with("image/")
            && (item.id.to_ascii_lowercase().contains("cover")
                || item.href.to_ascii_lowercase().contains("cover"))
        {
            return Some(item.href.clone());
        }
    }
    None
}

#[derive(Debug, Clone)]
struct RawTocEntry {
    label: String,
    href: String,
    children: Vec<RawTocEntry>,
}

fn parse_epub3_nav_toc(nav_xhtml: &str, nav_dir: &str) -> Vec<RawTocEntry> {
    let mut reader = Reader::from_str(nav_xhtml);
    reader.config_mut().check_end_names = false;
    let mut buf = Vec::new();

    // Capture either epub:type="toc" nav or the first <nav> as fallback.
    let mut toc_nav_entries: Option<Vec<RawTocEntry>> = None;
    let mut first_nav_entries: Option<Vec<RawTocEntry>> = None;

    let mut in_nav = false;
    let mut nav_is_toc = false;
    let mut nav_depth: usize = 0;

    // Stack of `li` frames -> each holds (label, href, children)
    #[derive(Default)]
    struct LiFrame {
        label: String,
        href: String,
        children: Vec<RawTocEntry>,
    }
    let mut root_lists: Vec<Vec<RawTocEntry>> = Vec::new();
    let mut li_stack: Vec<LiFrame> = Vec::new();
    let mut in_anchor_or_span = false;
    let mut rt_rp_depth: usize = 0;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                if !in_nav {
                    if local == "nav" {
                        in_nav = true;
                        nav_depth = 1;
                        let epub_type = attr_value(&e, b"type").unwrap_or_default();
                        let role = attr_value(&e, b"role").unwrap_or_default();
                        nav_is_toc = epub_type
                            .split_ascii_whitespace()
                            .any(|t| t.eq_ignore_ascii_case("toc"))
                            || role.eq_ignore_ascii_case("doc-toc");
                        root_lists.clear();
                        li_stack.clear();
                    }
                } else {
                    nav_depth += 1;
                    match local.as_str() {
                        "ol" => {
                            root_lists.push(Vec::new());
                        }
                        "li" => {
                            li_stack.push(LiFrame::default());
                        }
                        "a" if !li_stack.is_empty() => {
                            if li_stack.last().map(|f| f.href.is_empty()).unwrap_or(false) {
                                if let Some(raw_href) = attr_value(&e, b"href") {
                                    if let Some((resolved, frag)) =
                                        resolve_epub_href(nav_dir, &raw_href)
                                    {
                                        if let Some(frame) = li_stack.last_mut() {
                                            frame.href = match frag {
                                                Some(f) => format!("{resolved}#{f}"),
                                                None => resolved,
                                            };
                                        }
                                    }
                                }
                                in_anchor_or_span = true;
                            }
                        }
                        "span" if !li_stack.is_empty() => {
                            if li_stack.last().map(|f| f.label.is_empty()).unwrap_or(false) {
                                in_anchor_or_span = true;
                            }
                        }
                        "rt" | "rp" if in_anchor_or_span => {
                            rt_rp_depth += 1;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if in_nav && in_anchor_or_span && rt_rp_depth == 0 {
                    if let Some(frame) = li_stack.last_mut() {
                        frame
                            .label
                            .push_str(&decode_xml_or_html_text(&t.xml10_content()));
                    }
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if in_nav && in_anchor_or_span && rt_rp_depth == 0 {
                    if let (Some(frame), Some(s)) = (
                        li_stack.last_mut(),
                        resolve_general_ref(r.as_ref().as_bytes()),
                    ) {
                        frame.label.push_str(&s);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                if in_nav {
                    match local.as_str() {
                        "rt" | "rp" if in_anchor_or_span && rt_rp_depth > 0 => {
                            rt_rp_depth -= 1;
                        }
                        "a" | "span" if in_anchor_or_span => {
                            in_anchor_or_span = false;
                            rt_rp_depth = 0;
                        }
                        "ol" => {
                            if let Some(completed_list) = root_lists.pop() {
                                if let Some(parent_li) = li_stack.last_mut() {
                                    parent_li.children.extend(completed_list);
                                } else if let Some(top_list) = root_lists.last_mut() {
                                    if let Some(last_entry) = top_list.last_mut() {
                                        last_entry.children.extend(completed_list);
                                    }
                                } else if nav_is_toc {
                                    toc_nav_entries = Some(completed_list);
                                } else if first_nav_entries.is_none() && !completed_list.is_empty() {
                                    first_nav_entries = Some(completed_list);
                                }
                            }
                        }
                        "li" => {
                            if let Some(frame) = li_stack.pop() {
                                let label = frame.label.split_whitespace().collect::<Vec<_>>().join(" ");
                                if !label.is_empty() && (!frame.href.is_empty() || !frame.children.is_empty()) {
                                    let entry = RawTocEntry {
                                        label,
                                        href: frame.href,
                                        children: frame.children,
                                    };
                                    if let Some(list) = root_lists.last_mut() {
                                        list.push(entry);
                                    }
                                }
                            }
                        }
                        "nav" => {}
                        _ => {}
                    }
                    nav_depth = nav_depth.saturating_sub(1);
                    if nav_depth == 0 {
                        in_nav = false;
                        nav_is_toc = false;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    toc_nav_entries
        .or(first_nav_entries)
        .unwrap_or_default()
}

fn parse_ncx_toc(ncx_xml: &str, ncx_dir: &str) -> Vec<RawTocEntry> {
    let mut reader = Reader::from_str(ncx_xml);
    let mut buf = Vec::new();

    #[derive(Default)]
    struct PointFrame {
        label: String,
        href: String,
        children: Vec<RawTocEntry>,
    }

    let mut roots: Vec<RawTocEntry> = Vec::new();
    let mut stack: Vec<PointFrame> = Vec::new();
    let mut in_nav_map = false;
    let mut in_nav_label = false;
    let mut in_text = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                match local.as_str() {
                    "navmap" => in_nav_map = true,
                    "navpoint" if in_nav_map => stack.push(PointFrame::default()),
                    "navlabel" if !stack.is_empty() => in_nav_label = true,
                    "text" if in_nav_label => in_text = true,
                    "content" if !stack.is_empty() => {
                        if let Some(src) = attr_value(&e, b"src") {
                            if let Some((resolved, frag)) = resolve_epub_href(ncx_dir, &src) {
                                if let Some(frame) = stack.last_mut() {
                                    frame.href = match frag {
                                        Some(f) => format!("{resolved}#{f}"),
                                        None => resolved,
                                    };
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                if local == "content" && !stack.is_empty() {
                    if let Some(src) = attr_value(&e, b"src") {
                        if let Some((resolved, frag)) = resolve_epub_href(ncx_dir, &src) {
                            if let Some(frame) = stack.last_mut() {
                                frame.href = match frag {
                                    Some(f) => format!("{resolved}#{f}"),
                                    None => resolved,
                                };
                            }
                        }
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if in_text {
                    if let Some(frame) = stack.last_mut() {
                        frame
                            .label
                            .push_str(&decode_xml_or_html_text(&t.xml10_content()));
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                match local.as_str() {
                    "navmap" => in_nav_map = false,
                    "navlabel" => in_nav_label = false,
                    "text" => in_text = false,
                    "navpoint" => {
                        if let Some(frame) = stack.pop() {
                            let label = frame.label.split_whitespace().collect::<Vec<_>>().join(" ");
                            if !label.is_empty() && (!frame.href.is_empty() || !frame.children.is_empty()) {
                                let entry = RawTocEntry {
                                    label,
                                    href: frame.href,
                                    children: frame.children,
                                };
                                if let Some(parent) = stack.last_mut() {
                                    parent.children.push(entry);
                                } else {
                                    roots.push(entry);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    roots
}

fn resolve_toc_entries(
    raw: &[RawTocEntry],
    chapters: &[CachedChapterData],
    href_to_index: &HashMap<String, u32>,
) -> Vec<EpubTocEntry> {
    raw.iter()
        .map(|entry| {
            let (path_only, frag) = match entry.href.split_once('#') {
                Some((p, f)) => (p, Some(f)),
                None => (entry.href.as_str(), None),
            };
            let chapter_index = if path_only.is_empty() {
                None
            } else {
                href_to_index
                    .get(path_only)
                    .copied()
                    .or_else(|| href_to_index.get(&path_only.to_ascii_lowercase()).copied())
            };
            let char_offset = match chapter_index {
                Some(idx) => {
                    let ch = &chapters[idx as usize];
                    let rel = frag
                        .and_then(|f| ch.fragment_offsets.get(f).copied())
                        .unwrap_or(0);
                    Some(ch.cumulative_char_start.saturating_add(rel))
                }
                None => None,
            };
            EpubTocEntry {
                label: entry.label.clone(),
                href: entry.href.clone(),
                chapter_index,
                char_offset,
                children: resolve_toc_entries(&entry.children, chapters, href_to_index),
            }
        })
        .collect()
}

fn first_toc_label_for_chapter(toc: &[EpubTocEntry], target_index: u32) -> Option<String> {
    for item in toc {
        if item.chapter_index == Some(target_index) && !item.label.is_empty() {
            return Some(item.label.clone());
        }
        if let Some(found) = first_toc_label_for_chapter(&item.children, target_index) {
            return Some(found);
        }
    }
    None
}

fn extract_html_title(raw_xhtml: &str) -> Option<String> {
    let mut reader = Reader::from_str(raw_xhtml);
    reader.config_mut().check_end_names = false;
    let mut buf = Vec::new();
    let mut in_title = false;
    let mut out = String::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                if local == "title" {
                    in_title = true;
                } else if local == "body" {
                    break;
                }
            }
            Ok(Event::Text(t)) if in_title => {
                out.push_str(&decode_xml_or_html_text(&t.xml10_content()));
            }
            Ok(Event::End(e)) if local_name_lower(e.name().into_inner().as_ref()) == "title" => {
                break;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn opening_to_closing_bracket(ch: char) -> Option<char> {
    match ch {
        '【' => Some('】'),
        '〔' => Some('〕'),
        '［' => Some('］'),
        '[' => Some(']'),
        '(' => Some(')'),
        '（' => Some('）'),
        '〈' => Some('〉'),
        '《' => Some('》'),
        '『' => Some('』'),
        '「' => Some('」'),
        _ => None,
    }
}

fn normalize_for_tag_match(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        let mapped = match ch {
            '\u{3000}' | '\t' | '\n' | '\r' => ' ',
            '\u{FF01}'..='\u{FF5E}' => {
                char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)
            }
            other => other,
        };
        if mapped.is_whitespace() {
            if !out.is_empty() && !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            for lc in mapped.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn strip_corp_affixes(raw: &str) -> String {
    let norm = normalize_for_tag_match(raw);
    let mut s = norm.as_str();
    for prefix in ["株式会社", "有限会社", "合同会社", "(株)", "（株）"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim();
        }
    }
    for suffix in ["株式会社", "有限会社", "合同会社", "co., ltd.", "co.,ltd.", "inc."] {
        if let Some(rest) = s.strip_suffix(suffix) {
            s = rest.trim();
        }
    }
    s.trim().to_string()
}

fn is_protected_non_tag(norm: &str) -> bool {
    if matches!(
        norm,
        "上" | "中"
            | "下"
            | "前"
            | "後"
            | "前編"
            | "後編"
            | "前篇"
            | "後篇"
            | "完"
            | "完結"
            | "外伝"
            | "番外編"
            | "特別編"
            | "小説"
            | "コミック"
            | "漫画"
            | "原作"
            | "続"
    ) {
        return true;
    }
    static NUMERIC_OR_VOL_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = NUMERIC_OR_VOL_RE.get_or_init(|| {
        Regex::new(r"^(?:第?\d{1,4}(?:巻|話)?|vol\.?\s*\d{1,4}|#?\d{1,4})$").unwrap()
    });
    re.is_match(norm)
}

fn matches_builtin_epub_tag(
    open_ch: char,
    inner: &str,
    publisher_hint: Option<&str>,
) -> bool {
    let trimmed = inner.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 80 {
        return false;
    }
    let norm = normalize_for_tag_match(trimmed);
    if norm.is_empty() || is_protected_non_tag(&norm) {
        return false;
    }

    if let Some(pub_raw) = publisher_hint {
        let pub_clean = strip_corp_affixes(pub_raw);
        let tag_clean = strip_corp_affixes(&norm);
        if pub_clean.chars().count() >= 2 && tag_clean == pub_clean {
            return true;
        }
    }

    const EXPLICIT_BONUS_OR_STORE_SUBSTRINGS: &[&str] = &[
        "電子特典",
        "電子限定",
        "電子書籍限定",
        "電子版",
        "電子書籍",
        "電書",
        "特典付き",
        "特典付",
        "限定特典",
        "店舗特典",
        "書店特典",
        "購入特典",
        "予約特典",
        "早期特典",
        "初回特典",
        "特別特典",
        "巻末特典",
        "デジタル特典",
        "有償特典",
        "特典ss",
        "ss付き",
        "ss付",
        "ショートストーリー付き",
        "小冊子付き",
        "小冊子付",
        "イラスト付き",
        "描き下ろし",
        "書き下ろし",
        "ペーパー付き",
        "おまけ付き",
        "おまけ付",
        "カバー下収録",
        "試し読み",
        "試読",
        "無料版",
        "無料公開",
        "期間限定",
        "合本版",
        "合冊版",
        "分冊版",
        "単話版",
        "連載版",
        "マイクロ版",
        "デジタル版",
        "フルカラー版",
        "モノクロ版",
        "電子単行本",
        "book☆walker",
        "bookwalker",
        "kindle",
        "dmm限定",
        "dmmブックス",
        "dmm電子",
        "楽天kobo",
        "楽天ブックス",
        "booklive",
        "ebookjapan",
        "コミックシーモア",
        "アニメイト特典",
        "メロンブックス特典",
        "ゲーマーズ特典",
        "とらのあな特典",
        "アニメ化記念",
        "フェア",
    ];
    if EXPLICIT_BONUS_OR_STORE_SUBSTRINGS
        .iter()
        .any(|kw| norm.contains(kw))
    {
        return true;
    }

    let is_conservative_quote = matches!(open_ch, '『' | '「' | '〈' | '《');
    if is_conservative_quote {
        return matches!(
            norm.as_str(),
            "単話" | "合本" | "分冊" | "特典" | "限定版" | "特装版" | "新装版" | "完全版"
        );
    }

    const EXACT_PUBLISHERS_IMPRINTS_AND_EDITIONS: &[&str] = &[
        "kadokawa",
        "角川",
        "角川書店",
        "富士見書房",
        "エンターブレイン",
        "メディアファクトリー",
        "アスキー・メディアワークス",
        "集英社",
        "shueisha",
        "講談社",
        "kodansha",
        "小学館",
        "shogakukan",
        "白泉社",
        "hakusensha",
        "秋田書店",
        "芳文社",
        "竹書房",
        "一迅社",
        "ichijinsha",
        "新潮社",
        "光文社",
        "文藝春秋",
        "徳間書店",
        "双葉社",
        "扶桑社",
        "幻冬舎",
        "宝島社",
        "早川書房",
        "東京創元社",
        "河出書房新社",
        "sbクリエイティブ",
        "sb creative",
        "オーバーラップ",
        "overlap",
        "ホビージャパン",
        "hobby japan",
        "アルファポリス",
        "alphapolis",
        "アース・スター",
        "アーススター",
        "マイクロマガジン社",
        "フロンティアワークス",
        "リイド社",
        "日本文芸社",
        "中央公論新社",
        "スクウェア・エニックス",
        "square enix",
        "toブックス",
        "to books",
        "ツギクル",
        "ツギクルブックス",
        "mfc",
        "mfブックス",
        "カドカワbooks",
        "電撃の新文芸",
        "電撃コミックスnext",
        "ドラゴンノベルス",
        "gcノベルズ",
        "hjノベルス",
        "mノベルス",
        "dreノベルス",
        "sqexノベル",
        "kcデラックス",
        "kcdx",
        "kc",
        "kdp",
        "kobo",
        "dmm",
        "ebj",
        "cmoa",
        "renta",
        "dlsite",
        "fanza",
        "ピッコマ",
        "piccoma",
        "めちゃコミック",
        "lineマンガ",
        "アニメイト",
        "animate",
        "メロンブックス",
        "melonbooks",
        "ゲーマーズ",
        "gamers",
        "とらのあな",
        "toranoana",
        "ガガガ",
        "gaノベル",
        "ファンタジア",
        "新装版",
        "新装",
        "完全版",
        "愛蔵版",
        "文庫版",
        "普及版",
        "特装版",
        "限定版",
        "通常版",
        "決定版",
        "改訂版",
        "増補版",
        "廉価版",
        "デラックス版",
        "豪華版",
        "デジタル",
        "digital",
        "digital edition",
        "electronic edition",
        "ebook edition",
        "単話",
        "プチキス",
        "特典",
    ];
    if EXACT_PUBLISHERS_IMPRINTS_AND_EDITIONS.contains(&norm.as_str()) {
        return true;
    }

    static IMPRINT_SUFFIX_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let suffix_re = IMPRINT_SUFFIX_RE.get_or_init(|| {
        Regex::new(
            r"^(?:.{1,24}(?:文庫(?:\s*[a-z0-9]{1,3})?|ノベルズ|ノベルス|ノベル|ブックス|コミックス|新書|選書|books|novels|comics|publishing|publishers|shobo|shoten))$",
        )
        .unwrap()
    });
    suffix_re.is_match(&norm)
}

#[derive(Debug)]
struct BracketSpan {
    start: usize,
    end: usize,
    open_ch: char,
    full: String,
    inner: String,
}

fn scan_outer_bracket_spans(s: &str) -> Vec<BracketSpan> {
    let mut spans = Vec::new();
    let mut iter = s.char_indices().peekable();
    while let Some((start, open_ch)) = iter.next() {
        let Some(close_ch) = opening_to_closing_bracket(open_ch) else {
            continue;
        };
        let mut depth = 1usize;
        let inner_start = start + open_ch.len_utf8();
        let mut found_end: Option<(usize, usize)> = None;
        for (pos, ch) in iter.clone() {
            if ch == open_ch {
                depth += 1;
            } else if ch == close_ch {
                depth -= 1;
                if depth == 0 {
                    found_end = Some((pos, pos + ch.len_utf8()));
                    break;
                }
            }
        }
        if let Some((inner_end, span_end)) = found_end {
            spans.push(BracketSpan {
                start,
                end: span_end,
                open_ch,
                full: s[start..span_end].to_string(),
                inner: s[inner_start..inner_end].to_string(),
            });
            while let Some(&(pos, _)) = iter.peek() {
                if pos < span_end {
                    iter.next();
                } else {
                    break;
                }
            }
        }
    }
    spans
}

fn remove_byte_ranges(input: &str, ranges: &[(usize, usize)]) -> String {
    if ranges.is_empty() {
        return input.trim().to_string();
    }
    let mut sorted = ranges.to_vec();
    sorted.sort_by_key(|r| (r.0, r.1));
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    for (start, end) in sorted {
        let s = start.max(cursor).min(input.len());
        let e = end.max(s).min(input.len());
        let seg = &input[cursor..s];
        if !seg.is_empty() {
            if out.chars().last().map(|c| c.is_whitespace()).unwrap_or(false)
                && seg.chars().next().map(|c| c.is_whitespace()).unwrap_or(false)
            {
                let trimmed = seg.trim_start();
                out.push_str(trimmed);
            } else {
                out.push_str(seg);
            }
        }
        cursor = e;
    }
    if cursor < input.len() {
        let seg = &input[cursor..];
        if out.chars().last().map(|c| c.is_whitespace()).unwrap_or(false)
            && seg.chars().next().map(|c| c.is_whitespace()).unwrap_or(false)
        {
            out.push_str(seg.trim_start());
        } else {
            out.push_str(seg);
        }
    }
    out.trim().to_string()
}

pub fn epub_strip_options_from_conn(conn: &Connection) -> EpubStripOptions {
    crate::telemetry::load_telemetry_config(conn)
        .map(|cfg| EpubStripOptions {
            enabled: cfg.epub_strip_publisher_tags,
            custom_patterns: cfg.epub_custom_strip_patterns,
        })
        .unwrap_or_default()
}

pub fn clean_epub_title(
    raw_title: &str,
    publisher_hint: Option<&str>,
    options: &EpubStripOptions,
) -> TitleCleanResult {
    let raw = raw_title.trim().to_string();
    if raw.is_empty() || !options.enabled {
        return TitleCleanResult {
            cleaned: raw.clone(),
            raw,
            stripped_tags: Vec::new(),
        };
    }

    let mut custom_regexes: Vec<Regex> = Vec::new();
    let mut custom_literals: Vec<&str> = Vec::new();
    for raw_pat in &options.custom_patterns {
        let trimmed = raw_pat.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.len() > 2 && trimmed.starts_with('/') && trimmed.ends_with('/') {
            let body = &trimmed[1..trimmed.len() - 1];
            if let Ok(re) = RegexBuilder::new(body).size_limit(1 << 16).build() {
                custom_regexes.push(re);
            }
        } else {
            custom_literals.push(trimmed);
        }
    }

    let mut stripped_tags: Vec<String> = Vec::new();
    let mut work = raw.clone();

    // Pass 1: Strip matching bracketed publisher/imprint/store/bonus tags + custom literals
    let spans = scan_outer_bracket_spans(&work);
    let mut remove_ranges: Vec<(usize, usize)> = Vec::new();
    let mut stripped_at_start = false;
    let mut stripped_at_end = false;
    for span in &spans {
        let norm_full = normalize_for_tag_match(&span.full);
        let norm_inner = normalize_for_tag_match(&span.inner);
        let matches_custom = custom_literals.iter().any(|lit| {
            let norm_lit = normalize_for_tag_match(lit);
            !norm_lit.is_empty() && (norm_full == norm_lit || norm_inner == norm_lit)
        });
        if matches_custom || matches_builtin_epub_tag(span.open_ch, &span.inner, publisher_hint) {
            if span.start == 0 {
                stripped_at_start = true;
            }
            if span.end == work.len() {
                stripped_at_end = true;
            }
            remove_ranges.push((span.start, span.end));
            stripped_tags.push(span.full.clone());
        }
    }
    if !remove_ranges.is_empty() {
        work = remove_byte_ranges(&work, &remove_ranges);
        if stripped_at_start {
            for sep in ['-', '－', '/', '／'] {
                if let Some(rest) = work.strip_prefix(sep) {
                    if rest.starts_with(char::is_whitespace) {
                        work = rest.trim_start().to_string();
                    }
                }
            }
        }
        if stripped_at_end {
            for sep in ['-', '－', '/', '／'] {
                if let Some(rest) = work.strip_suffix(sep) {
                    if rest.ends_with(char::is_whitespace) {
                        work = rest.trim_end().to_string();
                    }
                }
            }
        }
    }

    // Pass 2: Custom regexes and literal substring matches
    for re in &custom_regexes {
        let mut ranges = Vec::new();
        for m in re.find_iter(&work) {
            if !m.as_str().trim().is_empty() {
                ranges.push((m.start(), m.end()));
                stripped_tags.push(m.as_str().trim().to_string());
            }
        }
        if !ranges.is_empty() {
            work = remove_byte_ranges(&work, &ranges);
        }
    }
    for lit in &custom_literals {
        let mut ranges = Vec::new();
        for (idx, matched) in work.match_indices(lit) {
            ranges.push((idx, idx + matched.len()));
            stripped_tags.push(matched.to_string());
        }
        if !ranges.is_empty() {
            work = remove_byte_ranges(&work, &ranges);
        }
    }

    // Pass 3: Unbracketed unambiguous trailing store/bonus markers
    static TRAILING_UNBRACKETED_BONUS_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let trailing_re = TRAILING_UNBRACKETED_BONUS_RE.get_or_init(|| {
        Regex::new(
            r"(?i)[\s\u3000]+(?:電子(?:書籍)?(?:限定)?特典(?:付き|付)?|電子限定(?:特典(?:付き|付)?)?|BOOK☆WALKER限定(?:特典付き)?|Kindle限定(?:特典付き)?|DMM限定(?:特典付き)?)$",
        )
        .unwrap()
    });
    if let Some(m) = trailing_re.find(&work) {
        let tag_text = m.as_str().trim().to_string();
        if !tag_text.is_empty() {
            stripped_tags.push(tag_text);
            work = work[..m.start()].trim().to_string();
        }
    }

    let final_cleaned = work.trim().to_string();
    if final_cleaned.is_empty() {
        return TitleCleanResult {
            cleaned: raw.clone(),
            raw,
            stripped_tags: Vec::new(),
        };
    }

    TitleCleanResult {
        cleaned: final_cleaned,
        raw,
        stripped_tags,
    }
}

pub fn derive_work_and_unit_from_title(
    cleaned_title: &str,
    opf_series: Option<&str>,
    opf_series_index: Option<&str>,
    file_name: &str,
    strip_options: &EpubStripOptions,
) -> DerivedEpubTarget {
    let fallback_stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| clean_epub_title(s, None, strip_options).cleaned)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Untitled EPUB".to_string());

    let unit_title = if cleaned_title.trim().is_empty() {
        fallback_stem.clone()
    } else {
        cleaned_title.trim().to_string()
    };

    if let Some(raw_series) = opf_series.map(str::trim).filter(|s| !s.is_empty()) {
        let cleaned_series = clean_epub_title(raw_series, None, strip_options).cleaned;
        let num = opf_series_index
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches(".0").to_string())
            .unwrap_or_else(|| "1".to_string());
        if !cleaned_series.is_empty() {
            return DerivedEpubTarget {
                suggested_work_title: cleaned_series,
                suggested_unit_title: unit_title,
                suggested_number_label: num,
                suggested_unit_kind: UnitKind::Volume,
            };
        }
    }

    static VOL_KAN_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let kan_re = VOL_KAN_RE.get_or_init(|| {
        Regex::new(r"^(.+?)(?:[\s\u3000]*)(?:第\s*)?(\d{1,3})\s*(巻|話)$").unwrap()
    });
    if let Some(caps) = kan_re.captures(&unit_title) {
        let base = caps[1].trim().to_string();
        let num = caps[2].to_string();
        let suffix_is_chapter = &caps[3] == "話";
        if !base.is_empty() {
            return DerivedEpubTarget {
                suggested_work_title: base,
                suggested_unit_title: unit_title,
                suggested_number_label: num,
                suggested_unit_kind: if suffix_is_chapter {
                    UnitKind::Chapter
                } else {
                    UnitKind::Volume
                },
            };
        }
    }

    static VOL_PAREN_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let paren_re = VOL_PAREN_RE.get_or_init(|| {
        Regex::new(r"^(.+?)\s*[（(](?i:vol\.?\s*)?(\d{1,3})[)）]$").unwrap()
    });
    if let Some(caps) = paren_re.captures(&unit_title) {
        let base = caps[1].trim().to_string();
        let num = caps[2].to_string();
        if !base.is_empty() {
            return DerivedEpubTarget {
                suggested_work_title: base,
                suggested_unit_title: unit_title,
                suggested_number_label: num,
                suggested_unit_kind: UnitKind::Volume,
            };
        }
    }

    static VOL_TRAILING_NUM_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let trailing_num_re = VOL_TRAILING_NUM_RE.get_or_init(|| {
        Regex::new(r"^(.+?)[\s\u3000]+(?i:vol\.?\s*|#)?(\d{1,3})$").unwrap()
    });
    if let Some(caps) = trailing_num_re.captures(&unit_title) {
        let base = caps[1].trim().to_string();
        if let Ok(parsed_num) = caps[2].parse::<u32>() {
            if !base.is_empty() && (1..=200).contains(&parsed_num) {
                return DerivedEpubTarget {
                    suggested_work_title: base,
                    suggested_unit_title: unit_title,
                    suggested_number_label: parsed_num.to_string(),
                    suggested_unit_kind: UnitKind::Volume,
                };
            }
        }
    }

    static VOL_PART_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let part_re = VOL_PART_RE.get_or_init(|| {
        Regex::new(r"^(.+?)(?:[\s\u3000]+[（(]?|[（(])(上|中|下)[)）]?$").unwrap()
    });
    if let Some(caps) = part_re.captures(&unit_title) {
        let base = caps[1].trim().to_string();
        let label = caps[2].to_string();
        if !base.is_empty() {
            return DerivedEpubTarget {
                suggested_work_title: base,
                suggested_unit_title: unit_title,
                suggested_number_label: label,
                suggested_unit_kind: UnitKind::Volume,
            };
        }
    }

    DerivedEpubTarget {
        suggested_work_title: unit_title.clone(),
        suggested_unit_title: unit_title,
        suggested_number_label: "1".to_string(),
        suggested_unit_kind: UnitKind::Volume,
    }
}

fn normalize_epub_language(lang: Option<&str>) -> String {
    let trimmed = lang.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return "Japanese".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "ja"
        || lower.starts_with("ja-")
        || lower == "jpn"
        || lower == "japanese"
        || trimmed == "日本語"
    {
        "Japanese".to_string()
    } else if lower == "en" || lower.starts_with("en-") || lower == "eng" || lower == "english" {
        "English".to_string()
    } else {
        trimmed.to_string()
    }
}

struct ParsedEpubWithCover {
    parsed: ParsedEpub,
    cover_bytes: Option<Vec<u8>>,
}

fn parse_epub_archive<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    file_path: &Path,
    fallback_stem: &str,
    unit_uid: &str,
    strip_options: &EpubStripOptions,
    extract_cover: bool,
) -> Result<ParsedEpubWithCover, DbError> {
    let zip_index = build_zip_index(archive)?;

    let container_xml = read_zip_entry_string(
        archive,
        &zip_index,
        "META-INF/container.xml",
        MAX_EPUB_XML_BYTES,
    )?;
    let opf_path = parse_container_opf_path(&container_xml)?;
    let opf_dir = parent_dir(&opf_path);
    let opf_xml = read_zip_entry_string(archive, &zip_index, &opf_path, MAX_EPUB_XML_BYTES)?;
    let opf = parse_opf(&opf_xml, &opf_dir)?;

    let mut mime_by_path: HashMap<String, String> = HashMap::new();
    let mut stylesheet_hrefs: Vec<String> = Vec::new();
    let mut raw_stylesheets: HashMap<String, String> = HashMap::new();

    for item in &opf.manifest_order {
        if !item.media_type.is_empty() {
            mime_by_path.insert(item.href.clone(), item.media_type.clone());
            mime_by_path.insert(item.href.to_ascii_lowercase(), item.media_type.clone());
        }
        if (item.media_type.eq_ignore_ascii_case("text/css")
            || item.href.to_ascii_lowercase().ends_with(".css"))
            && !stylesheet_hrefs.contains(&item.href)
        {
            stylesheet_hrefs.push(item.href.clone());
            if let Ok(css_raw) =
                read_zip_entry_string(archive, &zip_index, &item.href, MAX_EPUB_ENTRY_BYTES)
            {
                let lower_href = item.href.to_ascii_lowercase();
                if lower_href != item.href {
                    raw_stylesheets.entry(lower_href).or_insert_with(|| css_raw.clone());
                }
                raw_stylesheets.insert(item.href.clone(), css_raw);
            }
        }
    }

    let mut chapters: Vec<CachedChapterData> = Vec::new();
    let mut href_to_index: HashMap<String, u32> = HashMap::new();
    let mut cumulative_chars: u64 = 0;

    for itemref in &opf.spine {
        let Some(item) = opf.manifest.get(&itemref.idref) else {
            continue;
        };
        if !is_xhtml_media_type(&item.media_type, &item.href) {
            continue;
        }
        let Ok(raw_xhtml) =
            read_zip_entry_string(archive, &zip_index, &item.href, MAX_EPUB_ENTRY_BYTES)
        else {
            continue;
        };
        let (char_count, plain_text, fragment_offsets) =
            extract_chapter_text_and_fragments(&raw_xhtml);
        let chapter_index = chapters.len() as u32;
        let cum_start = cumulative_chars;
        let cum_end = cum_start.saturating_add(char_count);
        cumulative_chars = cum_end;

        href_to_index.entry(item.href.clone()).or_insert(chapter_index);
        href_to_index
            .entry(item.href.to_ascii_lowercase())
            .or_insert(chapter_index);

        let html_title = extract_html_title(&raw_xhtml);
        chapters.push(CachedChapterData {
            index: chapter_index,
            href: item.href.clone(),
            id: item.id.clone(),
            media_type: if item.media_type.is_empty() {
                "application/xhtml+xml".to_string()
            } else {
                item.media_type.clone()
            },
            title: html_title,
            raw_xhtml,
            plain_text,
            char_count,
            cumulative_char_start: cum_start,
            cumulative_char_end: cum_end,
            fragment_offsets,
        });
    }

    // Parse TOC (EPUB 3 nav first, fallback EPUB 2 NCX)
    let mut raw_toc: Vec<RawTocEntry> = Vec::new();
    if let Some(nav_item) = opf
        .manifest_order
        .iter()
        .find(|item| item.properties.iter().any(|p| p == "nav"))
    {
        if let Ok(nav_xhtml) =
            read_zip_entry_string(archive, &zip_index, &nav_item.href, MAX_EPUB_XML_BYTES)
        {
            raw_toc = parse_epub3_nav_toc(&nav_xhtml, &parent_dir(&nav_item.href));
        }
    }
    if raw_toc.is_empty() {
        let ncx_item = opf
            .spine_toc_id
            .as_ref()
            .and_then(|id| opf.manifest.get(id))
            .or_else(|| {
                opf.manifest_order.iter().find(|item| {
                    item.media_type.eq_ignore_ascii_case("application/x-dtbncx+xml")
                        || item.href.to_ascii_lowercase().ends_with(".ncx")
                })
            });
        if let Some(ncx) = ncx_item {
            if let Ok(ncx_xml) =
                read_zip_entry_string(archive, &zip_index, &ncx.href, MAX_EPUB_XML_BYTES)
            {
                raw_toc = parse_ncx_toc(&ncx_xml, &parent_dir(&ncx.href));
            }
        }
    }

    let toc = resolve_toc_entries(&raw_toc, &chapters, &href_to_index);

    // Enrich spine chapter titles from TOC where available
    let spine: Vec<EpubSpineChapter> = chapters
        .iter()
        .map(|ch| {
            let title = first_toc_label_for_chapter(&toc, ch.index).or_else(|| ch.title.clone());
            EpubSpineChapter {
                index: ch.index,
                href: ch.href.clone(),
                id: ch.id.clone(),
                media_type: ch.media_type.clone(),
                title,
                char_count: ch.char_count,
                cumulative_char_start: ch.cumulative_char_start,
                cumulative_char_end: ch.cumulative_char_end,
            }
        })
        .collect();

    let cover_zip_path = resolve_cover_zip_path(&opf);
    let cover_bytes = if extract_cover {
        cover_zip_path.as_deref().and_then(|p| {
            let bytes = read_zip_entry_bytes(archive, &zip_index, p, MAX_EPUB_ENTRY_BYTES).ok()?;
            CoverStore::validate_image_bytes(&bytes).ok()?;
            Some(bytes)
        })
    } else {
        None
    };

    let raw_title = if opf.title.trim().is_empty() {
        let stem = fallback_stem.trim();
        if stem.is_empty() {
            "Untitled EPUB".to_string()
        } else {
            stem.to_string()
        }
    } else {
        opf.title.trim().to_string()
    };

    let clean_res = clean_epub_title(&raw_title, opf.publisher.as_deref(), strip_options);

    let book_id = opf
        .book_identifier
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("kyaru-epub-{unit_uid}"));

    Ok(ParsedEpubWithCover {
        parsed: ParsedEpub {
            file_path: file_path.to_path_buf(),
            raw_manifest: EpubBookManifest {
                unit_uid: unit_uid.to_string(),
                book_id,
                title: clean_res.cleaned,
                raw_title: clean_res.raw,
                stripped_tags: clean_res.stripped_tags,
                author: opf.author,
                publisher: opf.publisher,
                language: opf.language,
                direction: opf.direction,
                cover_href: None,
                total_chars: cumulative_chars,
                spine,
                toc,
                stylesheet_hrefs,
            },
            cover_zip_path,
            series: opf.series,
            series_index: opf.series_index,
            raw_stylesheets,
            chapters,
            mime_by_path,
        },
        cover_bytes,
    })
}

fn parse_epub_sync(
    file_path: &Path,
    unit_uid: &str,
    strip_options: &EpubStripOptions,
) -> Result<ParsedEpub, DbError> {
    let file = File::open(file_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| DbError::Validation(format!("Invalid EPUB ZIP archive: {e}")))?;
    let stem = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled EPUB");
    Ok(
        parse_epub_archive(&mut archive, file_path, stem, unit_uid, strip_options, false)?
            .parsed,
    )
}

pub async fn parse_epub_summary_for_bind(
    file_path: &Path,
    unit_uid: &str,
    strip_options: &EpubStripOptions,
) -> Result<(String, u64), DbError> {
    let path_buf = file_path.to_path_buf();
    let uid_owned = unit_uid.to_string();
    let opts = strip_options.clone();
    tokio::task::spawn_blocking(move || {
        let parsed = parse_epub_sync(&path_buf, &uid_owned, &opts)?;
        Ok((parsed.raw_manifest.title, parsed.raw_manifest.total_chars))
    })
    .await
    .map_err(|e| DbError::Validation(format!("EPUB parse join error: {e}")))?
}

pub(crate) fn match_existing_reading_work_conn(
    conn: &Connection,
    suggested_work_title: &str,
    strip_options: &EpubStripOptions,
) -> Result<Option<(String, String)>, DbError> {
    let target = suggested_work_title.trim();
    if target.is_empty() {
        return Ok(None);
    }
    let mut stmt = conn.prepare(
        "SELECT uid, title FROM works
         WHERE category = ?1
         ORDER BY CASE WHEN TRIM(variant) = '' THEN 0 ELSE 1 END, updated_at DESC",
    )?;
    let rows = stmt.query_map(params![MediaCategory::Reading.as_str()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (uid, title) = row?;
        if title.trim().eq_ignore_ascii_case(target)
            || clean_epub_title(&title, None, strip_options)
                .cleaned
                .eq_ignore_ascii_case(target)
        {
            return Ok(Some((uid, title)));
        }
    }
    Ok(None)
}

fn validate_epub_file_name(file_name: &str) -> Result<String, DbError> {
    let cleaned = Path::new(file_name.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Missing EPUB file name".to_string()))?
        .to_string();
    let Some((kind, _, _)) = infer_asset_kind_and_mime(&cleaned) else {
        return Err(DbError::Validation(format!(
            "Unsupported file type '{}'; expected .epub",
            cleaned
        )));
    };
    if kind != MediaAssetKind::Epub {
        return Err(DbError::Validation(format!(
            "File '{}' is not an .epub archive",
            cleaned
        )));
    }
    Ok(cleaned)
}

async fn build_epub_import_preview(
    db: &DbHandle,
    file_name: String,
    size_bytes: u64,
    sha256: String,
    with_cover: ParsedEpubWithCover,
    strip_options: EpubStripOptions,
) -> Result<EpubImportPreview, DbError> {
    let manifest = with_cover.parsed.raw_manifest;
    let derived = derive_work_and_unit_from_title(
        &manifest.title,
        with_cover.parsed.series.as_deref(),
        with_cover.parsed.series_index.as_deref(),
        &file_name,
        &strip_options,
    );
    let cover_preview_data_url = with_cover
        .cover_bytes
        .as_deref()
        .and_then(|b| CoverStore::bytes_to_preview_data_url(b).ok());

    let suggested_for_db = derived.suggested_work_title.clone();
    let opts_for_db = strip_options.clone();
    let matched = db
        .read(move |conn| match_existing_reading_work_conn(conn, &suggested_for_db, &opts_for_db))
        .await?;

    Ok(EpubImportPreview {
        file_name,
        size_bytes,
        sha256,
        raw_title: manifest.raw_title,
        cleaned_title: manifest.title,
        stripped_tags: manifest.stripped_tags,
        author: manifest.author,
        publisher: manifest.publisher,
        language: manifest.language,
        book_id: manifest.book_id,
        total_chars: manifest.total_chars,
        chapter_count: manifest.spine.len(),
        direction: manifest.direction,
        suggested_work_title: derived.suggested_work_title,
        suggested_unit_title: derived.suggested_unit_title,
        suggested_number_label: derived.suggested_number_label,
        suggested_unit_kind: derived.suggested_unit_kind,
        matched_work_uid: matched.as_ref().map(|m| m.0.clone()),
        matched_work_title: matched.map(|m| m.1),
        cover_preview_data_url,
    })
}

pub async fn inspect_uploaded_epub(
    db: &DbHandle,
    file_name: &str,
    bytes: Vec<u8>,
) -> Result<EpubImportPreview, DbError> {
    let clean_name = validate_epub_file_name(file_name)?;
    if bytes.is_empty() {
        return Err(DbError::Validation(
            "Uploaded EPUB file cannot be empty".to_string(),
        ));
    }
    if bytes.len() > crate::media_assets::MAX_MANAGED_UPLOAD_BYTES {
        return Err(DbError::Validation(format!(
            "Uploaded EPUB exceeds {} MiB limit",
            crate::media_assets::MAX_MANAGED_UPLOAD_BYTES / (1024 * 1024)
        )));
    }
    let strip_options = db
        .read(|conn| Ok(epub_strip_options_from_conn(conn)))
        .await?;
    let name_clone = clean_name.clone();
    let opts_clone = strip_options.clone();
    let size_bytes = bytes.len() as u64;
    let (sha256, with_cover) = tokio::task::spawn_blocking(move || -> Result<(String, ParsedEpubWithCover), DbError> {
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let sha = format!("{:x}", hasher.finalize());
        let stem = Path::new(&name_clone)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled EPUB");
        let cursor = Cursor::new(&bytes);
        let mut archive = ZipArchive::new(cursor)
            .map_err(|e| DbError::Validation(format!("Invalid EPUB ZIP archive: {e}")))?;
        let parsed = parse_epub_archive(
            &mut archive,
            Path::new(&name_clone),
            stem,
            "preview",
            &opts_clone,
            true,
        )?;
        Ok((sha, parsed))
    })
    .await
    .map_err(|e| DbError::Validation(format!("EPUB inspect join error: {e}")))??;

    build_epub_import_preview(db, clean_name, size_bytes, sha256, with_cover, strip_options).await
}

pub async fn inspect_local_epub(
    db: &DbHandle,
    raw_path: &str,
) -> Result<EpubImportPreview, DbError> {
    let raw_owned = raw_path.to_string();
    let (canonical, size_bytes) =
        tokio::task::spawn_blocking(move || validate_local_media_file(&raw_owned))
            .await
            .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;
    let clean_name = canonical
        .file_name()
        .and_then(|s| s.to_str())
        .map(validate_epub_file_name)
        .transpose()?
        .ok_or_else(|| DbError::Validation("Invalid EPUB file path".to_string()))?;

    let strip_options = db
        .read(|conn| Ok(epub_strip_options_from_conn(conn)))
        .await?;
    let opts_clone = strip_options.clone();
    let path_clone = canonical.clone();
    let (sha256, with_cover) = tokio::task::spawn_blocking(move || -> Result<(String, ParsedEpubWithCover), DbError> {
        let (sha, _) = crate::media_assets::compute_file_sha256_sync(&path_clone)?;
        let file = File::open(&path_clone)?;
        let mut archive = ZipArchive::new(file)
            .map_err(|e| DbError::Validation(format!("Invalid EPUB ZIP archive: {e}")))?;
        let stem = path_clone
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled EPUB");
        let parsed =
            parse_epub_archive(&mut archive, &path_clone, stem, "preview", &opts_clone, true)?;
        Ok((sha, parsed))
    })
    .await
    .map_err(|e| DbError::Validation(format!("EPUB inspect join error: {e}")))??;

    build_epub_import_preview(db, clean_name, size_bytes, sha256, with_cover, strip_options).await
}

enum ImportedEpubSource {
    Uploaded {
        managed_uri: String,
        sha256: String,
    },
    Local {
        canonical_path: PathBuf,
        sha256: String,
    },
}

struct EpubImportServices<'a> {
    db: &'a DbHandle,
    media_store: &'a crate::media_assets::MediaAssetStore,
    cover_store: &'a CoverStore,
    epub_cache: &'a EpubCache,
}

async fn finish_epub_import(
    svc: EpubImportServices<'_>,
    file_name: &str,
    source: ImportedEpubSource,
    with_cover: ParsedEpubWithCover,
    strip_options: EpubStripOptions,
    target: ImportEpubTargetInput,
) -> Result<ImportedEpubResult, DbError> {
    let db = svc.db;
    let media_store = svc.media_store;
    let cover_store = svc.cover_store;
    let epub_cache = svc.epub_cache;
    let cover_sha = if let Some(bytes) = with_cover.cover_bytes.clone() {
        let store_clone = cover_store.clone();
        tokio::task::spawn_blocking(move || store_clone.store_bytes(&bytes).ok())
            .await
            .ok()
            .flatten()
    } else {
        None
    };

    let manifest_raw = with_cover.parsed.raw_manifest;
    let derived = derive_work_and_unit_from_title(
        &manifest_raw.title,
        with_cover.parsed.series.as_deref(),
        with_cover.parsed.series_index.as_deref(),
        file_name,
        &strip_options,
    );

    let final_work_title = target
        .work_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or(derived.suggested_work_title);
    let final_subcategory = target
        .subcategory
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| "Light Novel".to_string());
    let final_language = target
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| normalize_epub_language(manifest_raw.language.as_deref()));
    let final_unit_kind = target.unit_kind.unwrap_or(derived.suggested_unit_kind);
    let final_number_label = target
        .number_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or(derived.suggested_number_label);
    let final_unit_title = target
        .unit_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or(derived.suggested_unit_title);
    let total_chars = manifest_raw.total_chars as i64;

    let device_id = db.device_id().to_string();
    let media_store_clone = media_store.clone();
    let strip_opts_db = strip_options.clone();
    let work_uid_opt = target
        .work_uid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let explicit_sort = target.sort_index;

    let (work_detail, unit, created_work, created_unit) = db
        .write(DbPriority::High, move |conn| {
            let mut created_work = false;
            let resolved_work = if let Some(uid) = work_uid_opt.as_deref() {
                get_work_detail(conn, uid)?
            } else if let Some((existing_uid, _)) =
                match_existing_reading_work_conn(conn, &final_work_title, &strip_opts_db)?
            {
                get_work_detail(conn, &existing_uid)?
            } else {
                created_work = true;
                create_work(
                    conn,
                    &device_id,
                    CreateWorkInput {
                        title: final_work_title.clone(),
                        variant: String::new(),
                        category: MediaCategory::Reading,
                        subcategory: final_subcategory.clone(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: final_language.clone(),
                        description: String::new(),
                        cover_blob_sha256: cover_sha.clone(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data: BTreeMap::new(),
                        tag_uids: Vec::new(),
                    },
                )?
            };

            if resolved_work.work.cover_blob_sha256.is_none() {
                if let Some(ref csha) = cover_sha {
                    let now = chrono::Utc::now().timestamp_millis();
                    conn.execute(
                        "UPDATE works
                         SET cover_blob_sha256 = ?2,
                             updated_at = ?3,
                             updated_by_device_id = ?4
                         WHERE uid = ?1 AND cover_blob_sha256 IS NULL",
                        params![resolved_work.work.uid, csha, now, device_id],
                    )?;
                }
            }

            let source_sha = match &source {
                ImportedEpubSource::Uploaded { sha256, .. } => sha256.as_str(),
                ImportedEpubSource::Local { sha256, .. } => sha256.as_str(),
            };

            let matched_existing_unit = resolved_work
                .units
                .iter()
                .find(|u| u.media_asset_sha256.as_deref() == Some(source_sha))
                .or_else(|| {
                    resolved_work.units.iter().find(|u| {
                        u.media_asset_uri.is_none()
                            && !final_number_label.is_empty()
                            && u.number_label.trim() == final_number_label.trim()
                    })
                })
                .cloned();

            let next_sort = resolved_work
                .units
                .iter()
                .map(|u| u.sort_index)
                .max()
                .unwrap_or(0)
                + 1;

            let created_unit = matched_existing_unit.is_none();
            let unit_before_bind = upsert_unit(
                conn,
                &device_id,
                UpsertUnitInput {
                    uid: matched_existing_unit.as_ref().map(|u| u.uid.clone()),
                    work_uid: resolved_work.work.uid.clone(),
                    unit_kind: matched_existing_unit
                        .as_ref()
                        .filter(|_| target.unit_kind.is_none())
                        .map(|u| u.unit_kind)
                        .unwrap_or(final_unit_kind),
                    sort_index: explicit_sort.unwrap_or_else(|| {
                        matched_existing_unit
                            .as_ref()
                            .map(|u| u.sort_index)
                            .unwrap_or(next_sort)
                    }),
                    number_label: final_number_label.clone(),
                    title: final_unit_title.clone(),
                    character_count: total_chars,
                    page_count: matched_existing_unit
                        .as_ref()
                        .map(|u| u.page_count)
                        .unwrap_or(0),
                    duration_seconds: matched_existing_unit
                        .as_ref()
                        .map(|u| u.duration_seconds)
                        .unwrap_or(0),
                    cover_blob_sha256: matched_existing_unit
                        .as_ref()
                        .and_then(|u| u.cover_blob_sha256.clone())
                        .or_else(|| cover_sha.clone()),
                    tracking_status: matched_existing_unit
                        .as_ref()
                        .map(|u| u.tracking_status)
                        .unwrap_or(TrackingStatus::Ongoing),
                },
            )?;

            let bound_unit = match source {
                ImportedEpubSource::Uploaded {
                    managed_uri,
                    sha256,
                } => bind_unit_managed_conn(
                    conn,
                    &device_id,
                    &unit_before_bind.uid,
                    &managed_uri,
                    &sha256,
                )?,
                ImportedEpubSource::Local {
                    canonical_path,
                    sha256,
                } => bind_unit_local_path_conn(
                    conn,
                    &device_id,
                    &unit_before_bind.uid,
                    &canonical_path,
                    Some(&sha256),
                )?,
            };
            let _ = media_store_clone.prune_unreferenced_managed_from_db(conn);

            let updated_work = get_work_detail(conn, &resolved_work.work.uid)?;
            Ok((updated_work, bound_unit, created_work, created_unit))
        })
        .await?;

    epub_cache.invalidate_unit(&unit.uid);
    let media_asset = build_media_asset_info(&unit, media_store);
    let mut manifest = manifest_raw;
    manifest.unit_uid = unit.uid.clone();

    Ok(ImportedEpubResult {
        work: work_detail,
        unit,
        media_asset,
        manifest,
        created_work,
        created_unit,
    })
}

pub async fn import_uploaded_epub(
    db: &DbHandle,
    media_store: &crate::media_assets::MediaAssetStore,
    cover_store: &CoverStore,
    epub_cache: &EpubCache,
    file_name: &str,
    bytes: Vec<u8>,
    target: ImportEpubTargetInput,
) -> Result<ImportedEpubResult, DbError> {
    let clean_name = validate_epub_file_name(file_name)?;
    let strip_options = db
        .read(|conn| Ok(epub_strip_options_from_conn(conn)))
        .await?;
    let name_clone = clean_name.clone();
    let opts_clone = strip_options.clone();
    let store_clone = media_store.clone();
    let (managed_uri, sha256, with_cover) = tokio::task::spawn_blocking(
        move || -> Result<(String, String, ParsedEpubWithCover), DbError> {
            let stem = Path::new(&name_clone)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled EPUB");
            let cursor = Cursor::new(&bytes);
            let mut archive = ZipArchive::new(cursor)
                .map_err(|e| DbError::Validation(format!("Invalid EPUB ZIP archive: {e}")))?;
            let parsed = parse_epub_archive(
                &mut archive,
                Path::new(&name_clone),
                stem,
                "import",
                &opts_clone,
                true,
            )?;
            let (managed_uri, sha256, _, _) = store_clone.store_uploaded_bytes(&name_clone, &bytes)?;
            Ok((managed_uri, sha256, parsed))
        },
    )
    .await
    .map_err(|e| DbError::Validation(format!("EPUB upload import join error: {e}")))??;

    finish_epub_import(
        EpubImportServices {
            db,
            media_store,
            cover_store,
            epub_cache,
        },
        &clean_name,
        ImportedEpubSource::Uploaded {
            managed_uri,
            sha256,
        },
        with_cover,
        strip_options,
        target,
    )
    .await
}

pub async fn import_local_epub(
    db: &DbHandle,
    media_store: &crate::media_assets::MediaAssetStore,
    cover_store: &CoverStore,
    epub_cache: &EpubCache,
    raw_path: &str,
    target: ImportEpubTargetInput,
) -> Result<ImportedEpubResult, DbError> {
    let raw_owned = raw_path.to_string();
    let (canonical, _) =
        tokio::task::spawn_blocking(move || validate_local_media_file(&raw_owned))
            .await
            .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;
    let clean_name = canonical
        .file_name()
        .and_then(|s| s.to_str())
        .map(validate_epub_file_name)
        .transpose()?
        .ok_or_else(|| DbError::Validation("Invalid EPUB file path".to_string()))?;

    let strip_options = db
        .read(|conn| Ok(epub_strip_options_from_conn(conn)))
        .await?;
    let opts_clone = strip_options.clone();
    let path_clone = canonical.clone();
    let (sha256, with_cover) = tokio::task::spawn_blocking(
        move || -> Result<(String, ParsedEpubWithCover), DbError> {
            let (sha, _) = crate::media_assets::compute_file_sha256_sync(&path_clone)?;
            let file = File::open(&path_clone)?;
            let mut archive = ZipArchive::new(file)
                .map_err(|e| DbError::Validation(format!("Invalid EPUB ZIP archive: {e}")))?;
            let stem = path_clone
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled EPUB");
            let parsed = parse_epub_archive(
                &mut archive,
                &path_clone,
                stem,
                "import",
                &opts_clone,
                true,
            )?;
            Ok((sha, parsed))
        },
    )
    .await
    .map_err(|e| DbError::Validation(format!("EPUB local import join error: {e}")))??;

    finish_epub_import(
        EpubImportServices {
            db,
            media_store,
            cover_store,
            epub_cache,
        },
        &clean_name,
        ImportedEpubSource::Local {
            canonical_path: canonical,
            sha256,
        },
        with_cover,
        strip_options,
        target,
    )
    .await
}

fn file_fingerprint(path: &Path) -> Result<(i64, u64), DbError> {
    let meta = std::fs::metadata(path)?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Ok((modified_ms, meta.len()))
}

async fn get_or_parse_epub(
    cache: &EpubCache,
    unit_uid: &str,
    file_path: &Path,
    strip_options: Option<&EpubStripOptions>,
) -> Result<Arc<ParsedEpub>, DbError> {
    let path_buf = file_path.to_path_buf();
    let (modified_ms, file_len) = tokio::task::spawn_blocking({
        let path_clone = path_buf.clone();
        move || file_fingerprint(&path_clone)
    })
    .await
    .map_err(|e| DbError::Validation(format!("EPUB stat join error: {e}")))??;

    if let Some(cached) =
        cache.get_if_fresh(unit_uid, &path_buf, modified_ms, file_len, strip_options)
    {
        return Ok(cached);
    }

    let effective_opts = strip_options.cloned().unwrap_or_default();
    let opts_for_parse = effective_opts.clone();
    let uid_owned = unit_uid.to_string();
    let parsed = tokio::task::spawn_blocking(move || {
        parse_epub_sync(&path_buf, &uid_owned, &opts_for_parse)
    })
    .await
    .map_err(|e| DbError::Validation(format!("EPUB parse join error: {e}")))??;

    let arc = Arc::new(parsed);
    cache.insert(
        unit_uid.to_string(),
        file_path.to_path_buf(),
        modified_ms,
        file_len,
        effective_opts,
        Arc::clone(&arc),
    );
    Ok(arc)
}

pub async fn open_unit_epub(
    cache: &EpubCache,
    unit_uid: &str,
    file_path: &Path,
    asset_base_url: &str,
    strip_options: &EpubStripOptions,
) -> Result<EpubBookManifest, DbError> {
    let parsed = get_or_parse_epub(cache, unit_uid, file_path, Some(strip_options)).await?;
    let mut manifest = parsed.raw_manifest.clone();
    let base = asset_base_url.trim_end_matches('/');
    manifest.cover_href = parsed
        .cover_zip_path
        .as_ref()
        .map(|p| format!("{base}/{}", percent_encode_path(p)));
    Ok(manifest)
}

pub async fn load_unit_epub_chapter(
    cache: &EpubCache,
    unit_uid: &str,
    file_path: &Path,
    chapter_index: u32,
    asset_base_url: &str,
    scope_selector: &str,
) -> Result<EpubChapterContent, DbError> {
    let parsed = get_or_parse_epub(cache, unit_uid, file_path, None).await?;
    let ch = parsed
        .chapters
        .get(chapter_index as usize)
        .ok_or_else(|| {
            DbError::NotFound(format!(
                "EPUB chapter index {chapter_index} out of range (total {})",
                parsed.chapters.len()
            ))
        })?;

    let base_dir = parent_dir(&ch.href);
    let asset_base = asset_base_url.trim_end_matches('/');
    let (body_html, linked_css_hrefs, inline_styles) =
        sanitize_chapter_xhtml(&ch.raw_xhtml, &base_dir, asset_base);

    let mut scoped_styles = String::new();
    let mut seen_css = Vec::new();
    for css_href in linked_css_hrefs {
        if seen_css.contains(&css_href) {
            continue;
        }
        seen_css.push(css_href.clone());
        if let Some(raw_css) = parsed
            .raw_stylesheets
            .get(&css_href)
            .or_else(|| parsed.raw_stylesheets.get(&css_href.to_ascii_lowercase()))
        {
            let css_dir = parent_dir(&css_href);
            let s = sanitize_and_scope_css(raw_css, &css_dir, asset_base, scope_selector);
            if !s.is_empty() {
                scoped_styles.push_str(&s);
                scoped_styles.push('\n');
            }
        }
    }
    for inline in inline_styles {
        let s = sanitize_and_scope_css(&inline, &base_dir, asset_base, scope_selector);
        if !s.is_empty() {
            scoped_styles.push_str(&s);
            scoped_styles.push('\n');
        }
    }

    Ok(EpubChapterContent {
        unit_uid: unit_uid.to_string(),
        chapter_index: ch.index,
        href: ch.href.clone(),
        base_dir,
        body_html,
        scoped_styles,
        char_count: ch.char_count,
        cumulative_char_start: ch.cumulative_char_start,
        cumulative_char_end: ch.cumulative_char_end,
    })
}

pub async fn read_unit_epub_resource(
    cache: &EpubCache,
    unit_uid: &str,
    file_path: &Path,
    raw_resource_path: &str,
) -> Result<EpubResourcePayload, DbError> {
    let parsed = get_or_parse_epub(cache, unit_uid, file_path, None).await?;
    let norm = normalize_epub_path(raw_resource_path)?;
    let path_clone = parsed.file_path.clone();
    let norm_clone = norm.clone();

    let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, DbError> {
        let file = File::open(&path_clone)?;
        let mut archive = ZipArchive::new(file)
            .map_err(|e| DbError::Validation(format!("Invalid EPUB ZIP archive: {e}")))?;
        let index = build_zip_index(&mut archive)?;
        read_zip_entry_bytes(&mut archive, &index, &norm_clone, MAX_EPUB_ENTRY_BYTES)
    })
    .await
    .map_err(|e| DbError::Validation(format!("EPUB resource read join error: {e}")))??;

    let manifest_mime = parsed
        .mime_by_path
        .get(&norm)
        .or_else(|| parsed.mime_by_path.get(&norm.to_ascii_lowercase()))
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("application/octet-stream"));

    let mime_type = match manifest_mime {
        Some(m) if m.eq_ignore_ascii_case("image/jpg") => "image/jpeg".to_string(),
        Some(m) => m.to_string(),
        None => {
            let ext_mime = infer_epub_mime(&norm);
            if ext_mime != "application/octet-stream" {
                ext_mime.to_string()
            } else {
                sniff_epub_image_mime(&bytes)
                    .unwrap_or("application/octet-stream")
                    .to_string()
            }
        }
    };

    Ok(EpubResourcePayload { bytes, mime_type })
}

pub async fn search_unit_epub(
    cache: &EpubCache,
    unit_uid: &str,
    file_path: &Path,
    query: &str,
    limit: Option<usize>,
) -> Result<Vec<EpubSearchMatch>, DbError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let max_hits = limit.unwrap_or(DEFAULT_SEARCH_LIMIT).clamp(1, MAX_SEARCH_LIMIT);
    let parsed = get_or_parse_epub(cache, unit_uid, file_path, None).await?;
    let needle_lower = trimmed.to_ascii_lowercase();
    let mut matches = Vec::new();

    for (idx, ch) in parsed.chapters.iter().enumerate() {
        if matches.len() >= max_hits {
            break;
        }
        let chapter_title = parsed
            .raw_manifest
            .spine
            .get(idx)
            .and_then(|s| s.title.clone());
        let text = &ch.plain_text;
        let text_lower = text.to_ascii_lowercase();
        let mut search_from = 0usize;

        while matches.len() < max_hits {
            let Some(rel_pos) = text_lower[search_from..].find(&needle_lower) else {
                break;
            };
            let abs_byte = search_from + rel_pos;
            // Ensure abs_byte lands on a UTF-8 boundary in original text (safe when case-folding matches byte lengths for Japanese + ASCII).
            let safe_byte = clamp_char_boundary(text, abs_byte);
            let safe_end = clamp_char_boundary(text, abs_byte.saturating_add(needle_lower.len()));
            let char_offset = count_hoshi_chars_str(&text[..safe_byte]);
            let global_char_offset = ch.cumulative_char_start.saturating_add(char_offset);
            let match_text = text[safe_byte..safe_end].to_string();
            let snippet = build_snippet(text, safe_byte, safe_end, 28);

            matches.push(EpubSearchMatch {
                chapter_index: ch.index,
                chapter_title: chapter_title.clone(),
                char_offset,
                global_char_offset,
                snippet,
                match_text,
            });

            let advance = text[safe_byte..]
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(1);
            search_from = safe_byte.saturating_add(advance.max(1));
            if search_from >= text_lower.len() {
                break;
            }
        }
    }

    Ok(matches)
}

fn clamp_char_boundary(s: &str, mut byte_idx: usize) -> usize {
    if byte_idx >= s.len() {
        return s.len();
    }
    while byte_idx > 0 && !s.is_char_boundary(byte_idx) {
        byte_idx -= 1;
    }
    byte_idx
}

fn build_snippet(text: &str, start_byte: usize, end_byte: usize, context_chars: usize) -> String {
    let prefix_chars: Vec<(usize, char)> = text[..start_byte].char_indices().collect();
    let snippet_start = if prefix_chars.len() > context_chars {
        prefix_chars[prefix_chars.len() - context_chars].0
    } else {
        0
    };
    let mut suffix_end = end_byte;
    for (count, (rel_idx, ch)) in text[end_byte..].char_indices().enumerate() {
        if count >= context_chars {
            break;
        }
        suffix_end = end_byte + rel_idx + ch.len_utf8();
    }
    let slice = text[snippet_start..suffix_end]
        .replace('\n', " ")
        .trim()
        .to_string();
    let mut out = String::new();
    if snippet_start > 0 {
        out.push('…');
    }
    out.push_str(&slice);
    if suffix_end < text.len() {
        out.push('…');
    }
    out
}

fn infer_epub_mime(path: &str) -> &'static str {
    let ext = path
        .rsplit('.')
        .next()
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "xhtml" => "application/xhtml+xml; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp3" => "audio/mpeg",
        "m4a" | "mp4" => "audio/mp4",
        "ogg" => "audio/ogg",
        _ => "application/octet-stream",
    }
}

fn sniff_epub_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && (&bytes[8..12] == b"avif" || &bytes[8..12] == b"avis")
    {
        Some("image/avif")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

/// Sanitizes chapter XHTML into safe body HTML, extracts linked CSS paths and inline `<style>`
/// blocks, and rewrites internal resource references to `asset_base/{encoded_path}`.
pub fn sanitize_chapter_xhtml(
    raw_xhtml: &str,
    chapter_dir: &str,
    asset_base: &str,
) -> (String, Vec<String>, Vec<String>) {
    let mut reader = Reader::from_str(raw_xhtml);
    reader.config_mut().check_end_names = false;
    reader.config_mut().trim_text(false);

    let has_body_tag = raw_xhtml.to_ascii_lowercase().contains("<body");
    let mut in_head = false;
    let mut in_body = !has_body_tag;
    let mut drop_stack: Vec<String> = Vec::new();
    let mut open_tags: Vec<String> = Vec::new();
    let mut in_style_block = false;
    let mut cur_style = String::new();

    let mut body_out = String::with_capacity(raw_xhtml.len());
    let mut linked_css: Vec<String> = Vec::new();
    let mut inline_styles: Vec<String> = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                if local == "head" {
                    in_head = true;
                } else if local == "body" {
                    in_body = true;
                } else if in_head && local == "link" {
                    maybe_collect_stylesheet_link(&e, chapter_dir, &mut linked_css);
                } else if local == "style" && (in_head || in_body) {
                    in_style_block = true;
                    cur_style.clear();
                } else if in_body {
                    if is_forbidden_html_tag(&local) || !drop_stack.is_empty() {
                        if !is_void_html_tag(&local) {
                            drop_stack.push(local);
                        }
                    } else if is_allowed_html_tag(&local) {
                        let rendered_tag = map_allowed_tag(&local);
                        write_sanitized_start_tag(
                            &mut body_out,
                            &e,
                            rendered_tag,
                            chapter_dir,
                            asset_base,
                            false,
                        );
                        if !is_void_html_tag(rendered_tag) {
                            open_tags.push(rendered_tag.to_string());
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                if in_head && local == "link" {
                    maybe_collect_stylesheet_link(&e, chapter_dir, &mut linked_css);
                } else if in_body && drop_stack.is_empty() && is_allowed_html_tag(&local) {
                    let rendered_tag = map_allowed_tag(&local);
                    write_sanitized_start_tag(
                        &mut body_out,
                        &e,
                        rendered_tag,
                        chapter_dir,
                        asset_base,
                        is_void_html_tag(rendered_tag),
                    );
                    if !is_void_html_tag(rendered_tag) {
                        body_out.push_str(&format!("</{rendered_tag}>"));
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name_lower(e.name().into_inner().as_ref());
                if local == "head" {
                    in_head = false;
                } else if local == "body" {
                    in_body = false;
                } else if local == "style" && in_style_block {
                    in_style_block = false;
                    if !cur_style.trim().is_empty() {
                        inline_styles.push(std::mem::take(&mut cur_style));
                    }
                } else if let Some(pos) = drop_stack.iter().rposition(|t| t == &local) {
                    drop_stack.truncate(pos);
                } else if in_body && is_allowed_html_tag(&local) {
                    let rendered_tag = map_allowed_tag(&local);
                    if !is_void_html_tag(rendered_tag) {
                        if let Some(pos) = open_tags.iter().rposition(|t| t == rendered_tag) {
                            while open_tags.len() > pos {
                                let popped = open_tags.pop().expect("non-empty");
                                body_out.push_str("</");
                                body_out.push_str(&popped);
                                body_out.push('>');
                            }
                        }
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let text = decode_xml_or_html_text(&t.xml10_content());
                if in_style_block {
                    cur_style.push_str(&text);
                } else if in_body && drop_stack.is_empty() {
                    push_escaped_html_text(&mut body_out, &text);
                }
            }
            Ok(Event::CData(t)) => {
                let text: &str = t.as_ref();
                if in_style_block {
                    cur_style.push_str(text);
                } else if in_body && drop_stack.is_empty() {
                    push_escaped_html_text(&mut body_out, text);
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if !in_style_block && in_body && drop_stack.is_empty() {
                    if let Some(val) = resolve_general_ref(r.as_ref().as_bytes()) {
                        push_escaped_html_text(&mut body_out, &val);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    while let Some(popped) = open_tags.pop() {
        body_out.push_str("</");
        body_out.push_str(&popped);
        body_out.push('>');
    }

    (body_out, linked_css, inline_styles)
}

fn maybe_collect_stylesheet_link(
    e: &BytesStart<'_>,
    chapter_dir: &str,
    linked_css: &mut Vec<String>,
) {
    let rel = attr_value(e, b"rel").unwrap_or_default();
    let media_type = attr_value(e, b"type").unwrap_or_default();
    let is_css = rel
        .split_ascii_whitespace()
        .any(|t| t.eq_ignore_ascii_case("stylesheet"))
        || media_type.eq_ignore_ascii_case("text/css");
    if !is_css {
        return;
    }
    if let Some(raw_href) = attr_value(e, b"href") {
        if let Some((resolved, _)) = resolve_epub_href(chapter_dir, &raw_href) {
            if !linked_css.contains(&resolved) {
                linked_css.push(resolved);
            }
        }
    }
}

fn is_forbidden_html_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script"
            | "iframe"
            | "object"
            | "embed"
            | "applet"
            | "base"
            | "meta"
            | "link"
            | "noscript"
            | "template"
            | "frame"
            | "frameset"
            | "foreignobject"
            | "form"
            | "input"
            | "textarea"
            | "select"
            | "button"
            | "audio"
            | "video"
    )
}

fn is_allowed_html_tag(tag: &str) -> bool {
    matches!(
        tag,
        "div"
            | "span"
            | "p"
            | "br"
            | "hr"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "pre"
            | "code"
            | "em"
            | "strong"
            | "b"
            | "i"
            | "u"
            | "s"
            | "del"
            | "ins"
            | "sub"
            | "sup"
            | "small"
            | "mark"
            | "q"
            | "cite"
            | "ruby"
            | "rt"
            | "rp"
            | "rb"
            | "rtc"
            | "ul"
            | "ol"
            | "li"
            | "dl"
            | "dt"
            | "dd"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "th"
            | "td"
            | "caption"
            | "colgroup"
            | "col"
            | "figure"
            | "figcaption"
            | "section"
            | "article"
            | "aside"
            | "header"
            | "footer"
            | "main"
            | "nav"
            | "a"
            | "img"
            | "svg"
            | "image"
            | "g"
            | "title"
    )
}

fn map_allowed_tag(tag: &str) -> &str {
    tag
}

fn is_void_html_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "image"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn write_sanitized_start_tag(
    out: &mut String,
    e: &BytesStart<'_>,
    tag_name: &str,
    chapter_dir: &str,
    asset_base: &str,
    self_close: bool,
) {
    out.push('<');
    out.push_str(tag_name);

    let mut is_external_anchor = false;
    let is_svg_image = tag_name == "image";
    let mut wrote_img_src = false;
    let mut deferred_img_data_src: Option<String> = None;
    let mut wrote_svg_image_href = false;

    for attr in e.attributes().flatten() {
        let full_key = full_name_lower(attr.key.as_ref().as_bytes());
        let local_key = local_name_lower(attr.key.as_ref().as_bytes());
        if local_key.starts_with("on") || full_key.starts_with("xmlns:") {
            continue;
        }
        let owned_val = match attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
            Ok(v) => v.into_owned(),
            Err(_) => decode_xml_or_html_text(&String::from_utf8_lossy(&attr.value)),
        };
        let val = owned_val.as_str();

        match local_key.as_str() {
            "id" | "class" | "title" | "lang" | "dir" | "alt" | "colspan" | "rowspan"
            | "headers" | "scope" | "start" | "reversed" | "viewbox" | "preserveaspectratio"
            | "width" | "height" | "x" | "y" => {
                let canonical = if local_key == "viewbox" {
                    "viewBox"
                } else if local_key == "preserveaspectratio" {
                    "preserveAspectRatio"
                } else {
                    local_key.as_str()
                };
                write_html_attr(out, canonical, val);
            }
            "type" if full_key == "epub:type" => {
                write_html_attr(out, "data-epub-type", val);
            }
            "style" => {
                let clean = sanitize_inline_css_declarations(val, chapter_dir, asset_base);
                if !clean.is_empty() {
                    write_html_attr(out, "style", &clean);
                }
            }
            "src" if tag_name == "img" => {
                if !wrote_img_src {
                    if let Some(safe_url) = resolve_safe_image_url(val, chapter_dir, asset_base) {
                        write_html_attr(out, "src", &safe_url);
                        wrote_img_src = true;
                    }
                }
            }
            "data-src" if tag_name == "img" => {
                if deferred_img_data_src.is_none() {
                    deferred_img_data_src = resolve_safe_image_url(val, chapter_dir, asset_base);
                }
            }
            "href" => {
                if is_svg_image {
                    if !wrote_svg_image_href {
                        if let Some(safe_url) =
                            resolve_safe_image_url(val, chapter_dir, asset_base)
                        {
                            write_html_attr(out, "href", &safe_url);
                            write_html_attr(out, "xlink:href", &safe_url);
                            wrote_svg_image_href = true;
                        }
                    }
                } else if tag_name == "a" {
                    let trimmed = val.trim();
                    let lower = trimmed.to_ascii_lowercase();
                    if trimmed.starts_with('#') {
                        write_html_attr(out, "href", trimmed);
                    } else if lower.starts_with("http://") || lower.starts_with("https://") {
                        write_html_attr(out, "href", trimmed);
                        is_external_anchor = true;
                    } else if let Some((resolved, frag)) = resolve_epub_href(chapter_dir, trimmed) {
                        let target = match frag {
                            Some(f) => format!("{resolved}#{f}"),
                            None => resolved,
                        };
                        write_html_attr(out, "data-kyaru-href", &target);
                        write_html_attr(out, "href", &format!("#kyaru-nav:{target}"));
                    }
                }
            }
            _ => {}
        }
    }

    if tag_name == "img" && !wrote_img_src {
        if let Some(safe_url) = deferred_img_data_src {
            write_html_attr(out, "src", &safe_url);
        }
    }

    if is_external_anchor {
        write_html_attr(out, "target", "_blank");
        write_html_attr(out, "rel", "noopener noreferrer");
    }

    if tag_name == "svg" {
        write_html_attr(out, "xmlns", "http://www.w3.org/2000/svg");
        write_html_attr(out, "xmlns:xlink", "http://www.w3.org/1999/xlink");
    }

    if self_close || tag_name == "image" {
        out.push_str(" />");
    } else {
        out.push('>');
    }
}

fn resolve_safe_image_url(raw: &str, chapter_dir: &str, asset_base: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("data:") {
        // Allow raster images only; reject SVG/HTML data URIs.
        let safe_prefix = [
            "data:image/png;",
            "data:image/jpeg;",
            "data:image/jpg;",
            "data:image/gif;",
            "data:image/webp;",
            "data:image/avif;",
            "data:image/bmp;",
        ];
        if safe_prefix.iter().any(|p| lower.starts_with(p)) {
            return Some(trimmed.to_string());
        }
        return None;
    }
    let (resolved, _) = resolve_epub_href(chapter_dir, trimmed)?;
    let base = asset_base.trim_end_matches('/');
    Some(format!("{base}/{}", percent_encode_path(&resolved)))
}

fn write_html_attr(out: &mut String, name: &str, value: &str) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out.push('"');
}

fn push_escaped_html_text(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

fn sanitize_inline_css_declarations(raw_decl: &str, css_dir: &str, asset_base: &str) -> String {
    sanitize_declarations_block(raw_decl, css_dir, asset_base, false)
}

fn sanitize_declarations_block(
    raw_block: &str,
    css_dir: &str,
    asset_base: &str,
    is_root_selector: bool,
) -> String {
    let mut out = Vec::new();
    for decl in raw_block.split(';') {
        let trimmed = decl.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((prop_raw, val_raw)) = trimmed.split_once(':') else {
            continue;
        };
        let prop = prop_raw.trim().to_ascii_lowercase();
        let val = val_raw.trim();
        if prop.is_empty() || val.is_empty() {
            continue;
        }
        let val_lower = val.to_ascii_lowercase();
        if prop == "behavior"
            || prop == "-moz-binding"
            || val_lower.contains("expression(")
            || val_lower.contains("javascript:")
            || val_lower.contains("vbscript:")
        {
            continue;
        }
        if prop == "position"
            && (val_lower.starts_with("fixed") || val_lower.starts_with("sticky"))
        {
            continue;
        }
        // Preserve `text-combine-upright` & general ruby/layout styling, but prevent publisher
        // `html`/`body` writing-mode overrides from fighting user horizontal/vertical selection.
        if is_root_selector
            && matches!(
                prop.as_str(),
                "writing-mode" | "-webkit-writing-mode" | "-epub-writing-mode"
            )
        {
            continue;
        }
        let rewritten_val = rewrite_css_urls(val, css_dir, asset_base);
        out.push(format!("{prop}: {rewritten_val}"));
    }
    out.join("; ")
}

fn rewrite_css_urls(css_val: &str, css_dir: &str, asset_base: &str) -> String {
    let url_re = Regex::new(r#"(?i)url\(\s*(?:'([^']*)'|"([^"]*)"|([^)\s'"]+))\s*\)"#)
        .expect("valid url regex");
    let base = asset_base.trim_end_matches('/');
    url_re
        .replace_all(css_val, |caps: &regex::Captures<'_>| {
            let target = caps
                .get(1)
                .or_else(|| caps.get(2))
                .or_else(|| caps.get(3))
                .map(|m| m.as_str())
                .unwrap_or("");
            let lower = target.to_ascii_lowercase();
            if lower.starts_with("data:image/png")
                || lower.starts_with("data:image/jpeg")
                || lower.starts_with("data:image/webp")
                || lower.starts_with("data:image/gif")
            {
                return format!("url('{target}')");
            }
            if let Some((resolved, _)) = resolve_epub_href(css_dir, target) {
                return format!("url('{base}/{}')", percent_encode_path(&resolved));
            }
            "none".to_string()
        })
        .into_owned()
}

/// Strips dangerous directives (`@import`, `expression(`, `javascript:`, `position: fixed`),
/// rewrites relative `url(...)` paths, and scopes all rules inside `scope_selector`.
pub fn sanitize_and_scope_css(
    raw_css: &str,
    css_dir: &str,
    asset_base: &str,
    scope_selector: &str,
) -> String {
    let comment_re = Regex::new(r"/\*[\s\S]*?\*/").expect("valid css comment regex");
    let stripped = comment_re.replace_all(raw_css, "");
    sanitize_css_stream(&stripped, css_dir, asset_base, scope_selector)
}

fn sanitize_css_stream(css: &str, css_dir: &str, asset_base: &str, scope_selector: &str) -> String {
    let mut out = String::new();
    let bytes = css.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        // Read prelude up to `{` or `;`
        let prelude_start = i;
        while i < bytes.len() && bytes[i] != b'{' && bytes[i] != b';' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let prelude = css[prelude_start..i].trim();
        if bytes[i] == b';' {
            // Drop top-level @import / @charset / @namespace statements.
            i += 1;
            continue;
        }

        // bytes[i] == b'{' -> find matching '}'
        i += 1;
        let body_start = i;
        let mut depth = 1usize;
        let mut in_single = false;
        let mut in_double = false;
        while i < bytes.len() && depth > 0 {
            let b = bytes[i];
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'\'' && !in_double {
                in_single = !in_single;
            } else if b == b'"' && !in_single {
                in_double = !in_double;
            } else if !in_single && !in_double {
                if b == b'{' {
                    depth += 1;
                } else if b == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            i += 1;
        }
        let body = &css[body_start..i];
        if i < bytes.len() && bytes[i] == b'}' {
            i += 1;
        }

        if prelude.is_empty() {
            continue;
        }
        let prelude_lower = prelude.to_ascii_lowercase();
        if prelude_lower.starts_with("@font-face") {
            let decls = sanitize_declarations_block(body, css_dir, asset_base, false);
            if !decls.is_empty() {
                out.push_str("@font-face { ");
                out.push_str(&decls);
                out.push_str(" }\n");
            }
        } else if prelude_lower.starts_with("@media") || prelude_lower.starts_with("@supports") {
            let inner = sanitize_css_stream(body, css_dir, asset_base, scope_selector);
            if !inner.is_empty() {
                out.push_str(prelude);
                out.push_str(" {\n");
                out.push_str(&inner);
                out.push_str("}\n");
            }
        } else if prelude.starts_with('@') {
            // Skip @page, @keyframes, etc.
            continue;
        } else {
            let mut is_root_selector = false;
            let mut scoped_selectors = Vec::new();
            for sel in prelude.split(',') {
                let s = sel.trim();
                if s.is_empty() {
                    continue;
                }
                let s_lower = s.to_ascii_lowercase();
                if s_lower == "html" || s_lower == "body" || s_lower == ":root" {
                    is_root_selector = true;
                    scoped_selectors.push(scope_selector.to_string());
                } else if let Some(rest) = s_lower
                    .strip_prefix("body ")
                    .or_else(|| s_lower.strip_prefix("html "))
                {
                    let orig_rest = &s[s.len() - rest.len()..];
                    scoped_selectors.push(format!("{scope_selector} {}", orig_rest.trim()));
                } else {
                    scoped_selectors.push(format!("{scope_selector} {s}"));
                }
            }
            if scoped_selectors.is_empty() {
                continue;
            }
            let decls = sanitize_declarations_block(body, css_dir, asset_base, is_root_selector);
            if !decls.is_empty() {
                out.push_str(&scoped_selectors.join(", "));
                out.push_str(" { ");
                out.push_str(&decls);
                out.push_str(" }\n");
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_sample_epub3_zip() -> NamedTempFile {
        let tmp = NamedTempFile::new().expect("temp file");
        let file = tmp.reopen().expect("reopen");
        let mut zw = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        zw.start_file("mimetype", opts).unwrap();
        zw.write_all(b"application/epub+zip").unwrap();

        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/package.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
        )
        .unwrap();

        zw.start_file("OEBPS/package.opf", opts).unwrap();
        zw.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:kyaru-test-001</dc:identifier>
    <dc:title>魔女の宅急便</dc:title>
    <dc:creator>角野栄子</dc:creator>
    <dc:language>ja</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="css1" href="Styles/style.css" media-type="text/css"/>
    <item id="cover" href="Images/cover.png" media-type="image/png" properties="cover-image"/>
    <item id="ch1" href="Text/ch01.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="Text/ch02.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine page-progression-direction="rtl">
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>"#
                .as_bytes(),
        )
        .unwrap();

        zw.start_file("OEBPS/Styles/style.css", opts).unwrap();
        zw.write_all(
            br#"@import url("https://evil.example/track.css");
body { writing-mode: vertical-rl; font-family: serif; position: fixed; }
.bg { background-image: url("../Images/cover.png"); }
p { text-indent: 1em; }"#,
        )
        .unwrap();

        zw.start_file("OEBPS/Images/cover.png", opts).unwrap();
        zw.write_all(b"\x89PNG\r\n\x1a\nMOCKPNG").unwrap();

        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li><a href="Text/ch01.xhtml">第一章 <ruby>魔女<rt>まじょ</rt></ruby>の出発</a></li>
      <li><a href="Text/ch01.xhtml#sec2">節二</a></li>
      <li><a href="Text/ch02.xhtml">第二章 海辺の町</a></li>
    </ol>
  </nav>
</body>
</html>"#
                .as_bytes(),
        )
        .unwrap();

        zw.start_file("OEBPS/Text/ch01.xhtml", opts).unwrap();
        zw.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
  <title>Chapter One</title>
  <link rel="stylesheet" type="text/css" href="../Styles/style.css"/>
  <script>alert("xss")</script>
</head>
<body>
  <p id="sec1" onclick="evil()">　<ruby>魔女<rt>まじょ</rt></ruby>は飛んだ。</p>
  <p id="sec2">空を見た。</p>
  <img src="../Images/cover.png" onerror="evil()" alt="cover"/>
  <a href="https://example.com">ext</a>
  <a href="javascript:alert(1)">bad</a>
  <a href="ch02.xhtml#top">next</a>
</body>
</html>"#
                .as_bytes(),
        )
        .unwrap();

        zw.start_file("OEBPS/Text/ch02.xhtml", opts).unwrap();
        zw.write_all(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<head><title>Chapter Two</title></head>
<body>
  <p id="top">キキは新しい町に着いた。</p>
</body>
</html>"#
                .as_bytes(),
        )
        .unwrap();

        zw.finish().unwrap();
        tmp
    }

    #[tokio::test]
    async fn epub3_open_chapter_sanitization_search_and_traversal() {
        let epub = build_sample_epub3_zip();
        let cache = EpubCache::new();
        let asset_base = "kyaru-media://localhost/epub/unit-1";

        let manifest = open_unit_epub(
            &cache,
            "unit-1",
            epub.path(),
            asset_base,
            &EpubStripOptions::default(),
        )
        .await
        .expect("open epub");
        assert_eq!(manifest.title, "魔女の宅急便");
        assert_eq!(manifest.author.as_deref(), Some("角野栄子"));
        assert_eq!(manifest.direction, "rtl");
        assert_eq!(
            manifest.cover_href.as_deref(),
            Some("kyaru-media://localhost/epub/unit-1/OEBPS/Images/cover.png")
        );
        // ch1: 魔女は飛んだ。(7) + 空を見た。(5) + ext(3) + bad(3) + next(4) = 22 (excludes U+3000 & <rt>まじょ</rt>)
        // ch2: キキは新しい町に着いた。(12)
        assert_eq!(manifest.spine.len(), 2);
        assert_eq!(manifest.spine[0].char_count, 22);
        assert_eq!(manifest.spine[1].char_count, 12);
        assert_eq!(manifest.total_chars, 34);
        assert_eq!(manifest.toc[0].label, "第一章 魔女の出発");
        assert_eq!(manifest.toc[1].chapter_index, Some(0));
        assert_eq!(manifest.toc[1].char_offset, Some(7));
        assert_eq!(manifest.toc[2].chapter_index, Some(1));
        assert_eq!(manifest.toc[2].char_offset, Some(22));

        let ch1 = load_unit_epub_chapter(
            &cache,
            "unit-1",
            epub.path(),
            0,
            asset_base,
            ".kyaru-epub-content",
        )
        .await
        .expect("chapter 1");
        assert!(!ch1.body_html.contains("<script"));
        assert!(!ch1.body_html.contains("onclick"));
        assert!(!ch1.body_html.contains("onerror"));
        assert!(!ch1.body_html.contains("javascript:"));
        assert!(ch1
            .body_html
            .contains("src=\"kyaru-media://localhost/epub/unit-1/OEBPS/Images/cover.png\""));
        assert!(ch1.body_html.contains("data-kyaru-href=\"OEBPS/Text/ch02.xhtml#top\""));
        assert!(ch1.scoped_styles.contains(".kyaru-epub-content .bg"));
        assert!(ch1.scoped_styles.contains("url('kyaru-media://localhost/epub/unit-1/OEBPS/Images/cover.png')"));
        assert!(!ch1.scoped_styles.contains("@import"));
        assert!(!ch1.scoped_styles.contains("writing-mode"));
        assert!(!ch1.scoped_styles.contains("position: fixed"));

        let hits = search_unit_epub(&cache, "unit-1", epub.path(), "新しい町", None)
            .await
            .expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].chapter_index, 1);
        assert_eq!(hits[0].global_char_offset, 25);
        assert_eq!(hits[0].match_text, "新しい町");

        let res = read_unit_epub_resource(&cache, "unit-1", epub.path(), "OEBPS/Images/cover.png")
            .await
            .expect("cover bytes");
        assert_eq!(res.mime_type, "image/png");
        assert!(res.bytes.starts_with(b"\x89PNG"));

        let traversal =
            read_unit_epub_resource(&cache, "unit-1", epub.path(), "../../etc/passwd").await;
        assert!(traversal.is_err());
    }

    #[tokio::test]
    async fn epub2_ncx_fallback_parses_toc_cleanly() {
        let tmp = NamedTempFile::new().expect("temp file");
        let file = tmp.reopen().expect("reopen");
        let mut zw = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
        )
        .unwrap();

        zw.start_file("content.opf", opts).unwrap();
        zw.write_all(
            r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="b">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>吾輩は猫である</dc:title>
    <dc:identifier id="b">wagahai-1</dc:identifier>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="p1" href="part1.html" media-type="text/html"/>
  </manifest>
  <spine toc="ncx"><itemref idref="p1"/></spine>
</package>"#
                .as_bytes(),
        )
        .unwrap();

        zw.start_file("toc.ncx", opts).unwrap();
        zw.write_all(
            r#"<?xml version="1.0"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <navMap>
    <navPoint id="n1" playOrder="1">
      <navLabel><text>一</text></navLabel>
      <content src="part1.html"/>
    </navPoint>
  </navMap>
</ncx>"#
                .as_bytes(),
        )
        .unwrap();

        zw.start_file("part1.html", opts).unwrap();
        zw.write_all(
            "<html><body><p>吾輩は猫である。名前はまだ無い。</p></body></html>".as_bytes(),
        )
        .unwrap();
        zw.finish().unwrap();

        let cache = EpubCache::new();
        let manifest = open_unit_epub(
            &cache,
            "unit-2",
            tmp.path(),
            "/api/v1/units/unit-2/epub/assets",
            &EpubStripOptions::default(),
        )
        .await
        .expect("open epub2");
        assert_eq!(manifest.toc.len(), 1);
        assert_eq!(manifest.toc[0].label, "一");
        assert_eq!(manifest.toc[0].chapter_index, Some(0));
        assert_eq!(manifest.total_chars, 16);
    }

    fn build_tagged_epub_bytes(
        title: &str,
        publisher: Option<&str>,
        series: Option<&str>,
        series_index: Option<&str>,
        body_text: &str,
    ) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();

            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#,
            )
            .unwrap();

            let pub_xml = publisher
                .map(|p| format!("<dc:publisher>{p}</dc:publisher>"))
                .unwrap_or_default();
            let series_xml = series
                .map(|s| format!(r#"<meta name="calibre:series" content="{s}"/>"#))
                .unwrap_or_default();
            let index_xml = series_index
                .map(|idx| format!(r#"<meta name="calibre:series_index" content="{idx}"/>"#))
                .unwrap_or_default();

            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(
                format!(
                    r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>{title}</dc:title>
    <dc:creator>犬塚惇平</dc:creator>
    <dc:language>ja</dc:language>
    {pub_xml}
    {series_xml}
    {index_xml}
    <dc:identifier id="uid">book-{title}</dc:identifier>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="cover" href="cover.png" media-type="image/png" properties="cover-image"/>
    <item id="ch1" href="ch01.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine page-progression-direction="rtl"><itemref idref="ch1"/></spine>
</package>"#
                )
                .as_bytes(),
            )
            .unwrap();

            zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol><li><a href="ch01.xhtml">First</a></li></ol></nav></body>
</html>"#,
            )
            .unwrap();

            // Minimal valid 1x1 PNG
            const TINY_PNG: &[u8] = &[
                0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
                0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
                0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
                0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
                0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
            ];
            zw.start_file("OEBPS/cover.png", opts).unwrap();
            zw.write_all(TINY_PNG).unwrap();

            zw.start_file("OEBPS/ch01.xhtml", opts).unwrap();
            zw.write_all(
                format!(
                    r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body><p>{body_text}</p></body>
</html>"#
                )
                .as_bytes(),
            )
            .unwrap();

            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn clean_epub_title_strips_publisher_store_and_imprint_tags() {
        let opts = EpubStripOptions::default();

        let r1 = clean_epub_title("転生したらスライムだった件 第12巻【電子特典付き】", None, &opts);
        assert_eq!(r1.cleaned, "転生したらスライムだった件 第12巻");
        assert_eq!(r1.stripped_tags, vec!["【電子特典付き】"]);

        let r2 = clean_epub_title(
            "青春ブタ野郎はバニーガール先輩の夢を見ない (電撃文庫)",
            None,
            &opts,
        );
        assert_eq!(r2.cleaned, "青春ブタ野郎はバニーガール先輩の夢を見ない");
        assert_eq!(r2.stripped_tags, vec!["(電撃文庫)"]);

        let r3 = clean_epub_title(
            "【電子版限定特典付き】異世界迷宮でハーレムを 1 [ヒーロー文庫]",
            None,
            &opts,
        );
        assert_eq!(r3.cleaned, "異世界迷宮でハーレムを 1");
        assert_eq!(
            r3.stripped_tags,
            vec!["【電子版限定特典付き】", "[ヒーロー文庫]"]
        );

        let r4 = clean_epub_title("魔法使いの嫁　（ＫＡＤＯＫＡＷＡ）", None, &opts);
        assert_eq!(r4.cleaned, "魔法使いの嫁");

        let r5 = clean_epub_title(
            "【悲報】お嬢様系底辺ダンジョン配信者 (1)",
            None,
            &opts,
        );
        assert_eq!(r5.cleaned, "【悲報】お嬢様系底辺ダンジョン配信者 (1)");
        assert!(r5.stripped_tags.is_empty());

        let r6 = clean_epub_title("物語シリーズ (上)", None, &opts);
        assert_eq!(r6.cleaned, "物語シリーズ (上)");
        assert!(r6.stripped_tags.is_empty());

        let r_pub = clean_epub_title(
            "マイナー小説 [インディーズ出版社X]",
            Some("株式会社インディーズ出版社X"),
            &opts,
        );
        assert_eq!(r_pub.cleaned, "マイナー小説");
        assert_eq!(r_pub.stripped_tags, vec!["[インディーズ出版社X]"]);

        let custom_opts = EpubStripOptions {
            enabled: true,
            custom_patterns: vec![
                "特別小冊子".to_string(),
                r"/\s*\[MyStore-\d+\]/".to_string(),
            ],
        };
        let r_custom = clean_epub_title("作品名【特別小冊子】 [MyStore-42]", None, &custom_opts);
        assert_eq!(r_custom.cleaned, "作品名");
        assert_eq!(r_custom.stripped_tags.len(), 2);

        let disabled_opts = EpubStripOptions {
            enabled: false,
            custom_patterns: vec![],
        };
        let r_disabled = clean_epub_title("作品名 (電撃文庫)", None, &disabled_opts);
        assert_eq!(r_disabled.cleaned, "作品名 (電撃文庫)");
        assert!(r_disabled.stripped_tags.is_empty());

        let r_fallback = clean_epub_title("【電子特典付き】", None, &opts);
        assert_eq!(r_fallback.cleaned, "【電子特典付き】");
        assert!(r_fallback.stripped_tags.is_empty());
    }

    #[test]
    fn derive_work_and_unit_from_title_parses_series_and_volumes() {
        let opts = EpubStripOptions::default();

        let d1 = derive_work_and_unit_from_title(
            "異世界食堂 第12巻",
            None,
            None,
            "file.epub",
            &opts,
        );
        assert_eq!(d1.suggested_work_title, "異世界食堂");
        assert_eq!(d1.suggested_number_label, "12");
        assert_eq!(d1.suggested_unit_kind, UnitKind::Volume);

        let d2 = derive_work_and_unit_from_title("無職転生 10", None, None, "file.epub", &opts);
        assert_eq!(d2.suggested_work_title, "無職転生");
        assert_eq!(d2.suggested_number_label, "10");

        let d3 = derive_work_and_unit_from_title(
            "サブタイトル",
            Some("本好きの下剋上 (TOブックス)"),
            Some("4.0"),
            "file.epub",
            &opts,
        );
        assert_eq!(d3.suggested_work_title, "本好きの下剋上");
        assert_eq!(d3.suggested_number_label, "4");
    }

    #[tokio::test]
    async fn inspect_and_import_epub_strips_tags_preserves_sha_and_groups_series() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("open db");
        let media_store = crate::media_assets::MediaAssetStore::new(dir.path().join("media_assets"))
            .expect("media store");
        let cover_store = CoverStore::new(dir.path().join("covers")).expect("cover store");
        let cache = EpubCache::new();

        let v1_bytes = build_tagged_epub_bytes(
            "異世界食堂 第1巻【電子特典付き】",
            Some("主婦の友社"),
            None,
            None,
            "おいしい洋食を食べる。",
        );
        let mut expected_sha_hasher = Sha256::new();
        expected_sha_hasher.update(&v1_bytes);
        let expected_v1_sha = format!("{:x}", expected_sha_hasher.finalize());

        let preview = inspect_uploaded_epub(&db, "食堂1【電子特典付き】.epub", v1_bytes.clone())
            .await
            .expect("inspect v1");
        assert_eq!(preview.raw_title, "異世界食堂 第1巻【電子特典付き】");
        assert_eq!(preview.cleaned_title, "異世界食堂 第1巻");
        assert_eq!(preview.stripped_tags, vec!["【電子特典付き】"]);
        assert_eq!(preview.suggested_work_title, "異世界食堂");
        assert_eq!(preview.suggested_number_label, "1");
        assert_eq!(preview.sha256, expected_v1_sha);
        assert!(preview.cover_preview_data_url.is_some());

        let res1 = import_uploaded_epub(
            &db,
            &media_store,
            &cover_store,
            &cache,
            "食堂1.epub",
            v1_bytes,
            ImportEpubTargetInput::default(),
        )
        .await
        .expect("import v1");
        assert!(res1.created_work);
        assert!(res1.created_unit);
        assert_eq!(res1.work.work.title, "異世界食堂");
        assert_eq!(res1.unit.title, "異世界食堂 第1巻");
        assert_eq!(res1.unit.number_label, "1");
        assert_eq!(res1.unit.character_count, 11);
        assert_eq!(
            res1.unit.media_asset_sha256.as_deref(),
            Some(expected_v1_sha.as_str())
        );
        assert!(res1.work.work.cover_blob_sha256.is_some());

        let v2_bytes = build_tagged_epub_bytes(
            "異世界食堂 第2巻 (ヒーロー文庫)",
            Some("主婦の友社"),
            None,
            None,
            "二巻目のおいしい話。",
        );
        let res2 = import_uploaded_epub(
            &db,
            &media_store,
            &cover_store,
            &cache,
            "食堂2.epub",
            v2_bytes,
            ImportEpubTargetInput::default(),
        )
        .await
        .expect("import v2");
        assert!(!res2.created_work);
        assert!(res2.created_unit);
        assert_eq!(res2.work.work.uid, res1.work.work.uid);
        assert_eq!(res2.work.units.len(), 2);
        assert_eq!(res2.unit.title, "異世界食堂 第2巻");
        assert_eq!(res2.unit.sort_index, 2);

        let managed_path = media_store
            .resolve_managed_path(res1.unit.media_asset_uri.as_deref().unwrap())
            .expect("resolve v1 managed");
        let reopened_raw = open_unit_epub(
            &cache,
            &res1.unit.uid,
            &managed_path,
            "/api/v1/units/u/epub/assets",
            &EpubStripOptions {
                enabled: false,
                custom_patterns: vec![],
            },
        )
        .await
        .expect("reopen with stripping disabled");
        assert_eq!(reopened_raw.title, "異世界食堂 第1巻【電子特典付き】");
    }

    #[test]
    fn sanitize_chapter_xhtml_preserves_svg_images_data_src_and_handles_void_forbidden_tags() {
        let raw = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:xlink="http://www.w3.org/1999/xlink">
<body>
  <meta name="viewport" content="width=1200,height=1700">
  <svg viewBox="0 0 1200 1700" width="100%" height="100%">
    <image width="1200" height="1700" xlink:href="../image/i-001.jpg"/>
  </svg>
  <img data-src="../image/lazy &amp; cover.png" alt="Lazy & Cover">
</body>
</html>"#;
        let (html, _, _) =
            sanitize_chapter_xhtml(raw, "item/xhtml", "kyaru-media://localhost/epub/u1");
        assert!(html.contains(r#"xmlns:xlink="http://www.w3.org/1999/xlink""#));
        assert!(html.contains(r#"href="kyaru-media://localhost/epub/u1/item/image/i-001.jpg""#));
        assert!(
            html.contains(r#"xlink:href="kyaru-media://localhost/epub/u1/item/image/i-001.jpg""#)
        );
        assert!(html.contains(
            r#"src="kyaru-media://localhost/epub/u1/item/image/lazy%20%26%20cover.png""#
        ));
    }

    #[test]
    fn sniff_epub_image_mime_detects_common_raster_formats() {
        assert_eq!(
            sniff_epub_image_mime(b"\x89PNG\r\n\x1a\nrest"),
            Some("image/png")
        );
        assert_eq!(
            sniff_epub_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        assert_eq!(
            sniff_epub_image_mime(b"RIFF\x00\x00\x00\x00WEBP"),
            Some("image/webp")
        );
        assert_eq!(sniff_epub_image_mime(b"plain text"), None);
    }
}
