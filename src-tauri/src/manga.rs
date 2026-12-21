use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use image::ImageReader;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::covers::CoverStore;
use crate::db::error::DbError;
use crate::db::library::{create_work, get_unit_by_uid, get_work_detail, upsert_unit};
use crate::db::models::{
    CreateWorkInput, MediaCategory, TrackingStatus, Unit, UnitKind, UpsertUnitInput, WorkDetail,
    WorkStatus,
};
use crate::db::priority_writer::{DbHandle, DbPriority};
use crate::epub::{
    clean_epub_title, count_hoshi_chars_str, derive_work_and_unit_from_title,
    epub_strip_options_from_conn, match_existing_reading_work_conn, normalize_epub_path,
    EpubStripOptions,
};
use crate::media_assets::{
    bind_unit_local_path_conn, bind_unit_managed_conn, build_media_asset_info, parse_unit_progress,
    resolve_unit_backing_file, resolve_unit_mokuro_backing_file, validate_local_media_file,
    MangaReaderProgress, MediaAssetInfo, MediaAssetStore,
};

pub const MAX_MANGA_ENTRIES: usize = 16_384;
pub const MAX_MANGA_IMAGE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_MANGA_MOKURO_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_MANGA_CACHE_ENTRIES: usize = 8;
pub const MAX_COVER_STORE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_COVER_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
pub const DEFAULT_MANGA_SEARCH_LIMIT: usize = 60;
pub const MAX_MANGA_SEARCH_LIMIT: usize = 200;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MangaMokuroSource {
    Embedded,
    Sibling,
    Attached,
    Direct,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MangaOcrBlock {
    pub block_index: usize,
    #[serde(rename = "box")]
    pub box_coords: [f64; 4],
    pub vertical: bool,
    pub font_size: f64,
    pub lines: Vec<String>,
    pub text: String,
    pub char_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MangaPageInfo {
    pub index: usize,
    pub page_number: usize,
    pub file_name: String,
    pub image_url: String,
    pub width: u32,
    pub height: u32,
    pub char_count: u64,
    pub cumulative_char_start: u64,
    pub cumulative_char_end: u64,
    pub blocks: Vec<MangaOcrBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MangaVolumeManifest {
    pub unit_uid: String,
    pub title: String,
    pub raw_title: String,
    #[serde(default)]
    pub stripped_tags: Vec<String>,
    pub volume_name: Option<String>,
    pub page_count: usize,
    pub has_mokuro: bool,
    pub mokuro_source: MangaMokuroSource,
    pub mokuro_file_name: Option<String>,
    pub total_chars: u64,
    pub pages: Vec<MangaPageInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MangaSearchMatch {
    pub page_index: usize,
    pub page_number: usize,
    pub block_index: usize,
    pub snippet: String,
    pub match_text: String,
    pub char_offset: usize,
}

#[derive(Debug, Clone)]
pub struct MangaPagePayload {
    pub bytes: Vec<u8>,
    pub mime_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MangaImportPreview {
    pub file_name: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub raw_title: String,
    pub cleaned_title: String,
    #[serde(default)]
    pub stripped_tags: Vec<String>,
    pub volume_name: Option<String>,
    pub page_count: usize,
    pub has_mokuro: bool,
    pub mokuro_source: MangaMokuroSource,
    pub total_chars: u64,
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
pub struct ImportMangaTargetInput {
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub work_title: Option<String>,
    #[serde(default)]
    pub work_variant: Option<String>,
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
    #[serde(default)]
    pub extra_data: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedMangaResult {
    pub work: WorkDetail,
    pub unit: Unit,
    pub media_asset: MediaAssetInfo,
    pub manifest: MangaVolumeManifest,
    pub created_work: bool,
    pub created_unit: bool,
}

#[derive(Debug, Clone)]
enum PageBacking {
    ZipEntry(String),
    LocalFile(PathBuf),
}

#[derive(Debug, Clone)]
struct CachedPageDescriptor {
    backing: PageBacking,
    mime_type: String,
}

#[derive(Debug, Clone)]
struct ParsedManga {
    archive_path: Option<PathBuf>,
    raw_manifest: MangaVolumeManifest,
    page_descriptors: Vec<CachedPageDescriptor>,
}

#[derive(Debug, Clone)]
struct MangaCacheRecord {
    unit_uid: String,
    backing_path: PathBuf,
    modified_ms: i64,
    file_len: u64,
    mokuro_path: Option<PathBuf>,
    mokuro_modified_ms: i64,
    strip_options: EpubStripOptions,
    parsed: Arc<ParsedManga>,
}

#[derive(Clone, Default)]
pub struct MangaCache {
    inner: Arc<Mutex<Vec<MangaCacheRecord>>>,
}

impl MangaCache {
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
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();

    while let (Some(&ac), Some(&bc)) = (ai.peek(), bi.peek()) {
        if ac.is_ascii_digit() && bc.is_ascii_digit() {
            let mut a_digits = String::new();
            while let Some(&c) = ai.peek() {
                if c.is_ascii_digit() {
                    a_digits.push(c);
                    ai.next();
                } else {
                    break;
                }
            }
            let mut b_digits = String::new();
            while let Some(&c) = bi.peek() {
                if c.is_ascii_digit() {
                    b_digits.push(c);
                    bi.next();
                } else {
                    break;
                }
            }
            let a_trimmed = a_digits.trim_start_matches('0');
            let b_trimmed = b_digits.trim_start_matches('0');
            let a_norm = if a_trimmed.is_empty() { "0" } else { a_trimmed };
            let b_norm = if b_trimmed.is_empty() { "0" } else { b_trimmed };

            let ord = a_norm
                .len()
                .cmp(&b_norm.len())
                .then_with(|| a_norm.cmp(b_norm));
            if ord != Ordering::Equal {
                return ord;
            }
            let len_ord = a_digits.len().cmp(&b_digits.len());
            if len_ord != Ordering::Equal {
                return len_ord;
            }
        } else {
            let al = ac.to_lowercase().to_string();
            let bl = bc.to_lowercase().to_string();
            let ord = al.cmp(&bl);
            if ord != Ordering::Equal {
                return ord;
            }
            ai.next();
            bi.next();
        }
    }

    match (ai.peek(), bi.peek()) {
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        _ => a.cmp(b),
    }
}

pub fn is_supported_manga_image(path: &str) -> Option<&'static str> {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.trim().to_ascii_lowercase())?;
    match ext.as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "avif" => Some("image/avif"),
        "bmp" => Some("image/bmp"),
        _ => None,
    }
}

fn should_ignore_archive_entry(norm_path: &str) -> bool {
    if norm_path.starts_with("__MACOSX/") || norm_path == "__MACOSX" {
        return true;
    }
    let lower = norm_path.to_ascii_lowercase();
    if lower.ends_with("/thumbs.db") || lower == "thumbs.db" {
        return true;
    }
    norm_path
        .split('/')
        .any(|seg| seg.starts_with('.') && seg.len() > 1)
}

fn file_mtime_and_len(path: &Path) -> Result<(i64, u64), DbError> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(DbError::Validation(format!(
            "Manga file '{}' is not a regular file",
            path.display()
        )));
    }
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Ok((modified_ms, meta.len()))
}

fn read_zip_entry_capped<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    entry_name: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, DbError> {
    let entry = archive
        .by_name(entry_name)
        .map_err(|_| DbError::NotFound(format!("Archive entry not found: {entry_name}")))?;
    if entry.is_symlink()
        || entry
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170000) == 0o120000)
    {
        return Err(DbError::Validation(format!(
            "Archive entry '{entry_name}' is a symlink and is not permitted"
        )));
    }
    if entry.size() > max_bytes as u64 {
        return Err(DbError::Validation(format!(
            "Archive entry '{entry_name}' exceeds {} MiB limit",
            max_bytes / (1024 * 1024)
        )));
    }
    let mut out = Vec::new();
    entry
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut out)
        .map_err(|e| DbError::Validation(format!("Failed reading archive entry '{entry_name}': {e}")))?;
    if out.len() > max_bytes {
        return Err(DbError::Validation(format!(
            "Archive entry '{entry_name}' exceeds {} MiB limit",
            max_bytes / (1024 * 1024)
        )));
    }
    Ok(out)
}

fn read_local_file_capped(path: &Path, max_bytes: usize) -> Result<Vec<u8>, DbError> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(DbError::Validation(format!(
            "File '{}' is not a regular file",
            path.display()
        )));
    }
    if meta.len() > max_bytes as u64 {
        return Err(DbError::Validation(format!(
            "File '{}' exceeds {} MiB limit",
            path.display(),
            max_bytes / (1024 * 1024)
        )));
    }
    let mut out = Vec::new();
    File::open(path)?
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut out)?;
    if out.len() > max_bytes {
        return Err(DbError::Validation(format!(
            "File '{}' exceeds {} MiB limit",
            path.display(),
            max_bytes / (1024 * 1024)
        )));
    }
    Ok(out)
}

fn detect_image_dimensions(bytes: &[u8], mime_type: &str) -> (u32, u32) {
    if !matches!(
        mime_type,
        "image/jpeg" | "image/png" | "image/webp" | "image/gif"
    ) {
        return (0, 0);
    }
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .unwrap_or((0, 0))
}

#[derive(Debug, Clone, Deserialize)]
struct RawMokuroFile {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    volume: Option<String>,
    #[serde(default)]
    pages: Vec<RawMokuroPage>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawMokuroPage {
    #[serde(default)]
    img_path: Option<String>,
    #[serde(default)]
    img_width: Option<u32>,
    #[serde(default)]
    img_height: Option<u32>,
    #[serde(default)]
    blocks: Vec<RawMokuroBlock>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawMokuroBlock {
    #[serde(rename = "box")]
    box_coords: [f64; 4],
    #[serde(default)]
    vertical: Option<bool>,
    #[serde(default)]
    font_size: Option<f64>,
    #[serde(default)]
    lines: Vec<String>,
}

fn parse_mokuro_blocks(raw_blocks: &[RawMokuroBlock]) -> (Vec<MangaOcrBlock>, u64) {
    let mut blocks = Vec::with_capacity(raw_blocks.len());
    let mut total_chars = 0_u64;
    for (idx, b) in raw_blocks.iter().enumerate() {
        let [x1, y1, x2, y2] = b.box_coords;
        if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
            continue;
        }
        let clean_lines: Vec<String> = b.lines.iter().map(|s| s.to_string()).collect();
        let text = clean_lines.join("").trim().to_string();
        let char_count = count_hoshi_chars_str(&text);
        total_chars = total_chars.saturating_add(char_count);
        let box_w = (x2 - x1).abs();
        let box_h = (y2 - y1).abs();
        let vertical = b.vertical.unwrap_or(box_h >= box_w);
        let font_size = b
            .font_size
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or_else(|| {
                let line_count = clean_lines.len().max(1) as f64;
                let span = if vertical { box_w } else { box_h };
                (span / (line_count * 1.45)).clamp(12.0, 64.0)
            });
        blocks.push(MangaOcrBlock {
            block_index: idx,
            box_coords: [x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)],
            vertical,
            font_size,
            lines: clean_lines,
            text,
            char_count,
        });
    }
    (blocks, total_chars)
}

fn parse_mokuro_file_bytes(bytes: &[u8]) -> Result<RawMokuroFile, DbError> {
    if bytes.is_empty() {
        return Err(DbError::Validation("Mokuro OCR file is empty".to_string()));
    }
    if bytes.len() > MAX_MANGA_MOKURO_BYTES {
        return Err(DbError::Validation(format!(
            "Mokuro OCR file exceeds {} MiB limit",
            MAX_MANGA_MOKURO_BYTES / (1024 * 1024)
        )));
    }
    let parsed: RawMokuroFile = serde_json::from_slice(bytes)
        .map_err(|e| DbError::Validation(format!("Invalid Mokuro JSON format: {e}")))?;
    Ok(parsed)
}

fn file_stem_lower(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn base_name_lower(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn match_mokuro_pages_to_images<'a>(
    image_paths: &[String],
    mokuro_pages: &'a [RawMokuroPage],
) -> HashMap<usize, &'a RawMokuroPage> {
    let mut matched: HashMap<usize, &RawMokuroPage> = HashMap::new();
    let img_norm_lower: Vec<String> = image_paths.iter().map(|p| p.to_ascii_lowercase()).collect();
    let img_base_lower: Vec<String> = image_paths.iter().map(|p| base_name_lower(p)).collect();
    let img_stem_lower: Vec<String> = image_paths.iter().map(|p| file_stem_lower(p)).collect();

    for mp in mokuro_pages {
        let Some(raw_img) = mp.img_path.as_deref() else {
            continue;
        };
        let Ok(norm_mp) = normalize_epub_path(raw_img) else {
            continue;
        };
        let norm_lower = norm_mp.to_ascii_lowercase();
        let base_lower = base_name_lower(&norm_mp);
        let stem_lower = file_stem_lower(&norm_mp);

        let found_idx = img_norm_lower
            .iter()
            .position(|p| p == &norm_lower)
            .or_else(|| {
                let suffix = format!("/{norm_lower}");
                img_norm_lower.iter().position(|p| p.ends_with(&suffix))
            })
            .or_else(|| img_base_lower.iter().position(|b| !base_lower.is_empty() && b == &base_lower))
            .or_else(|| img_stem_lower.iter().position(|s| !stem_lower.is_empty() && s == &stem_lower));

        if let Some(idx) = found_idx {
            matched.entry(idx).or_insert(mp);
        }
    }

    if matched.is_empty() && mokuro_pages.len() == image_paths.len() {
        for (idx, mp) in mokuro_pages.iter().enumerate() {
            matched.insert(idx, mp);
        }
    }
    matched
}

fn is_path_inside_dir(path: &Path, maybe_dir: Option<&Path>) -> bool {
    let Some(dir) = maybe_dir else {
        return false;
    };
    let Ok(canon_dir) = std::fs::canonicalize(dir) else {
        return false;
    };
    let Ok(canon_path) = std::fs::canonicalize(path) else {
        return false;
    };
    canon_path.starts_with(&canon_dir)
}

fn find_sibling_mokuro(backing_path: &Path, managed_dir: Option<&Path>) -> Option<PathBuf> {
    if is_path_inside_dir(backing_path, managed_dir) {
        return None;
    }
    let parent = backing_path.parent()?;
    let stem = backing_path.file_stem()?.to_str()?;
    let candidate = parent.join(format!("{stem}.mokuro"));
    if candidate.is_file() {
        return Some(candidate);
    }
    None
}

fn build_mokuro_title(raw_mokuro: &RawMokuroFile, file_name: &str) -> String {
    let title = raw_mokuro.title.as_deref().map(str::trim).unwrap_or("");
    let vol = raw_mokuro.volume.as_deref().map(str::trim).unwrap_or("");
    if !title.is_empty() && !vol.is_empty() {
        if vol.to_ascii_lowercase().contains(&title.to_ascii_lowercase()) {
            vol.to_string()
        } else {
            format!("{title} {vol}")
        }
    } else if !vol.is_empty() {
        vol.to_string()
    } else if !title.is_empty() {
        title.to_string()
    } else {
        Path::new(file_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Manga Volume")
            .trim()
            .to_string()
    }
}

struct ParsedMangaWithCover {
    parsed: ParsedManga,
    cover_bytes: Option<Vec<u8>>,
}

#[allow(clippy::too_many_arguments)]
fn parse_cbz_archive<R: Read + Seek>(
    reader: R,
    unit_uid: &str,
    file_name: &str,
    archive_path: Option<PathBuf>,
    attached_mokuro_path: Option<&Path>,
    managed_dir: Option<&Path>,
    strip_options: &EpubStripOptions,
    capture_cover: bool,
) -> Result<ParsedMangaWithCover, DbError> {
    let mut archive = ZipArchive::new(reader)
        .map_err(|e| DbError::Validation(format!("Invalid CBZ/ZIP manga archive: {e}")))?;
    if archive.len() > MAX_MANGA_ENTRIES {
        return Err(DbError::Validation(format!(
            "Manga archive exceeds max entry limit ({MAX_MANGA_ENTRIES})"
        )));
    }

    let mut image_entries: Vec<(String, String, &'static str)> = Vec::new(); // (raw_name, norm_path, mime)
    let mut embedded_mokuro_entry: Option<(String, String)> = None; // (raw_name, norm_path)
    let mut legacy_ocr_entries: Vec<(String, String)> = Vec::new(); // (raw_name, norm_path)

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| DbError::Validation(format!("Corrupt archive entry #{i}: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|e| DbError::Validation(format!("Invalid archive entry name: {e}")))?
            .into_owned();
        if entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| (mode & 0o170000) == 0o120000)
        {
            return Err(DbError::Validation(format!(
                "Archive entry '{raw_name}' is a symlink and is not permitted"
            )));
        }
        let norm_path = normalize_epub_path(&raw_name)?;
        if should_ignore_archive_entry(&norm_path) {
            continue;
        }
        if let Some(mime) = is_supported_manga_image(&norm_path) {
            image_entries.push((raw_name, norm_path, mime));
            continue;
        }
        let lower = norm_path.to_ascii_lowercase();
        if lower.ends_with(".mokuro") {
            if embedded_mokuro_entry.is_none() {
                embedded_mokuro_entry = Some((raw_name, norm_path));
            }
        } else if lower.ends_with(".json")
            && (lower.contains("_ocr/") || !lower.starts_with("meta-inf/"))
        {
            legacy_ocr_entries.push((raw_name, norm_path));
        }
    }

    if image_entries.is_empty() {
        return Err(DbError::Validation(
            "Manga archive contains no supported images (jpg/png/webp/gif/avif/bmp)".to_string(),
        ));
    }

    image_entries.sort_by(|a, b| natural_cmp(&a.1, &b.1));
    let image_norm_paths: Vec<String> = image_entries.iter().map(|(_, n, _)| n.clone()).collect();

    // Mokuro precedence: Attached > Sibling (local in-place only) > Embedded (.mokuro or _ocr/*.json) > None
    let mut mokuro_source = MangaMokuroSource::None;
    let mut mokuro_file_name: Option<String> = None;
    let mut mokuro_file: Option<RawMokuroFile> = None;

    if let Some(m_path) = attached_mokuro_path {
        if m_path.is_file() {
            let bytes = read_local_file_capped(m_path, MAX_MANGA_MOKURO_BYTES)?;
            mokuro_file = Some(parse_mokuro_file_bytes(&bytes)?);
            mokuro_source = MangaMokuroSource::Attached;
            mokuro_file_name = m_path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToString::to_string);
        }
    }

    if mokuro_file.is_none() {
        if let Some(ref ap) = archive_path {
            if let Some(sibling) = find_sibling_mokuro(ap, managed_dir) {
                if let Ok(bytes) = read_local_file_capped(&sibling, MAX_MANGA_MOKURO_BYTES) {
                    if let Ok(parsed) = parse_mokuro_file_bytes(&bytes) {
                        mokuro_file = Some(parsed);
                        mokuro_source = MangaMokuroSource::Sibling;
                        mokuro_file_name = sibling
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(ToString::to_string);
                    }
                }
            }
        }
    }

    if mokuro_file.is_none() {
        if let Some((ref raw_entry, ref norm_entry)) = embedded_mokuro_entry {
            let bytes = read_zip_entry_capped(&mut archive, raw_entry, MAX_MANGA_MOKURO_BYTES)?;
            mokuro_file = Some(parse_mokuro_file_bytes(&bytes)?);
            mokuro_source = MangaMokuroSource::Embedded;
            mokuro_file_name = Path::new(norm_entry)
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToString::to_string);
        }
    }

    let mut legacy_ocr_by_page: HashMap<usize, RawMokuroPage> = HashMap::new();
    if mokuro_file.is_none() && !legacy_ocr_entries.is_empty() {
        // Build stem index once for legacy _ocr/*.json matching.
        let stem_to_idx: HashMap<String, usize> = image_entries
            .iter()
            .enumerate()
            .map(|(i, (_, norm, _))| (file_stem_lower(norm), i))
            .collect();
        for (raw_json, norm_json) in legacy_ocr_entries {
            let lower = norm_json.to_ascii_lowercase();
            if !lower.contains("_ocr/") && !stem_to_idx.contains_key(&file_stem_lower(&norm_json)) {
                continue;
            }
            let Ok(bytes) = read_zip_entry_capped(&mut archive, &raw_json, MAX_MANGA_MOKURO_BYTES)
            else {
                continue;
            };
            if let Ok(page_json) = serde_json::from_slice::<RawMokuroPage>(&bytes) {
                let target_idx = page_json
                    .img_path
                    .as_deref()
                    .and_then(|ip| stem_to_idx.get(&file_stem_lower(ip)).copied())
                    .or_else(|| stem_to_idx.get(&file_stem_lower(&norm_json)).copied());
                if let Some(idx) = target_idx {
                    legacy_ocr_by_page.entry(idx).or_insert(page_json);
                }
            }
        }
        if !legacy_ocr_by_page.is_empty() {
            mokuro_source = MangaMokuroSource::Embedded;
            mokuro_file_name = Some("_ocr/*.json".to_string());
        }
    }

    let matched_mokuro_pages: HashMap<usize, &RawMokuroPage> = mokuro_file
        .as_ref()
        .map(|mf| match_mokuro_pages_to_images(&image_norm_paths, &mf.pages))
        .unwrap_or_default();

    let mut pages = Vec::with_capacity(image_entries.len());
    let mut page_descriptors = Vec::with_capacity(image_entries.len());
    let mut cumulative_chars = 0_u64;
    let mut cover_bytes: Option<Vec<u8>> = None;

    for (idx, (raw_name, norm_path, mime)) in image_entries.into_iter().enumerate() {
        let ocr_page: Option<&RawMokuroPage> = matched_mokuro_pages
            .get(&idx)
            .copied()
            .or_else(|| legacy_ocr_by_page.get(&idx));

        let (mut width, mut height) = ocr_page
            .map(|p| (p.img_width.unwrap_or(0), p.img_height.unwrap_or(0)))
            .unwrap_or((0, 0));

        let need_header = (width == 0 || height == 0)
            && matches!(
                mime,
                "image/jpeg" | "image/png" | "image/webp" | "image/gif"
            );
        if (idx == 0 && capture_cover) || need_header {
            if let Ok(bytes) = read_zip_entry_capped(&mut archive, &raw_name, MAX_MANGA_IMAGE_BYTES) {
                if need_header {
                    let (w, h) = detect_image_dimensions(&bytes, mime);
                    width = w;
                    height = h;
                }
                if idx == 0 && capture_cover && bytes.len() <= MAX_COVER_STORE_BYTES {
                    cover_bytes = Some(bytes);
                }
            }
        }

        let (blocks, page_chars) = ocr_page
            .map(|p| parse_mokuro_blocks(&p.blocks))
            .unwrap_or_else(|| (Vec::new(), 0));

        let start = cumulative_chars;
        cumulative_chars = cumulative_chars.saturating_add(page_chars);

        let file_label = Path::new(&norm_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&norm_path)
            .to_string();

        pages.push(MangaPageInfo {
            index: idx,
            page_number: idx + 1,
            file_name: file_label,
            image_url: String::new(),
            width,
            height,
            char_count: page_chars,
            cumulative_char_start: start,
            cumulative_char_end: cumulative_chars,
            blocks,
        });
        page_descriptors.push(CachedPageDescriptor {
            backing: PageBacking::ZipEntry(raw_name),
            mime_type: mime.to_string(),
        });
    }

    let raw_title = mokuro_file
        .as_ref()
        .map(|mf| build_mokuro_title(mf, file_name))
        .unwrap_or_else(|| {
            Path::new(file_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Manga Volume")
                .trim()
                .to_string()
        });
    let cleaned = clean_epub_title(&raw_title, None, strip_options);
    let volume_name = mokuro_file
        .as_ref()
        .and_then(|mf| mf.volume.clone())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let has_mokuro = mokuro_source != MangaMokuroSource::None;

    let manifest = MangaVolumeManifest {
        unit_uid: unit_uid.to_string(),
        title: cleaned.cleaned,
        raw_title: cleaned.raw,
        stripped_tags: cleaned.stripped_tags,
        volume_name,
        page_count: pages.len(),
        has_mokuro,
        mokuro_source,
        mokuro_file_name,
        total_chars: cumulative_chars,
        pages,
    };

    Ok(ParsedMangaWithCover {
        parsed: ParsedManga {
            archive_path,
            raw_manifest: manifest,
            page_descriptors,
        },
        cover_bytes,
    })
}

fn parse_standalone_mokuro(
    mokuro_path: &Path,
    unit_uid: &str,
    strip_options: &EpubStripOptions,
    capture_cover: bool,
) -> Result<ParsedMangaWithCover, DbError> {
    let canonical_mokuro = std::fs::canonicalize(mokuro_path).map_err(|e| {
        DbError::Validation(format!(
            "Cannot access Mokuro file '{}': {e}",
            mokuro_path.display()
        ))
    })?;
    let bytes = read_local_file_capped(&canonical_mokuro, MAX_MANGA_MOKURO_BYTES)?;
    let raw_mokuro = parse_mokuro_file_bytes(&bytes)?;
    if raw_mokuro.pages.is_empty() {
        return Err(DbError::Validation(
            "Mokuro file contains no pages".to_string(),
        ));
    }

    let parent = canonical_mokuro.parent().ok_or_else(|| {
        DbError::Validation("Mokuro file has no parent directory".to_string())
    })?;
    let stem = canonical_mokuro
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let stem_dir = parent.join(stem);
    let allowed_root_candidate = if stem_dir.is_dir() {
        stem_dir
    } else {
        parent.to_path_buf()
    };
    let canon_root = std::fs::canonicalize(&allowed_root_candidate)?;

    let mut pages = Vec::with_capacity(raw_mokuro.pages.len());
    let mut page_descriptors = Vec::with_capacity(raw_mokuro.pages.len());
    let mut cumulative_chars = 0_u64;
    let mut cover_bytes: Option<Vec<u8>> = None;

    for mp in &raw_mokuro.pages {
        let raw_img_path = mp.img_path.as_deref().ok_or_else(|| {
            DbError::Validation("Mokuro page is missing img_path".to_string())
        })?;
        let norm_rel = normalize_epub_path(raw_img_path)?;
        let mime = is_supported_manga_image(&norm_rel).ok_or_else(|| {
            DbError::Validation(format!("Unsupported manga image '{norm_rel}'"))
        })?;

        let joined = canon_root.join(&norm_rel);
        let canon_img = std::fs::canonicalize(&joined).map_err(|e| {
            DbError::NotFound(format!(
                "Mokuro page image '{}' not found under '{}': {e}",
                norm_rel,
                canon_root.display()
            ))
        })?;
        if !canon_img.starts_with(&canon_root) || !canon_img.is_file() {
            return Err(DbError::Validation(format!(
                "Mokuro page image '{norm_rel}' escapes allowed directory"
            )));
        }

        let (mut width, mut height) = (mp.img_width.unwrap_or(0), mp.img_height.unwrap_or(0));
        let idx = pages.len();
        let need_header = (width == 0 || height == 0)
            && matches!(
                mime,
                "image/jpeg" | "image/png" | "image/webp" | "image/gif"
            );
        if (idx == 0 && capture_cover) || need_header {
            if let Ok(img_bytes) = read_local_file_capped(&canon_img, MAX_MANGA_IMAGE_BYTES) {
                if need_header {
                    let (w, h) = detect_image_dimensions(&img_bytes, mime);
                    width = w;
                    height = h;
                }
                if idx == 0 && capture_cover && img_bytes.len() <= MAX_COVER_STORE_BYTES {
                    cover_bytes = Some(img_bytes);
                }
            }
        }

        let (blocks, page_chars) = parse_mokuro_blocks(&mp.blocks);
        let start = cumulative_chars;
        cumulative_chars = cumulative_chars.saturating_add(page_chars);

        let file_label = Path::new(&norm_rel)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&norm_rel)
            .to_string();

        pages.push(MangaPageInfo {
            index: idx,
            page_number: idx + 1,
            file_name: file_label,
            image_url: String::new(),
            width,
            height,
            char_count: page_chars,
            cumulative_char_start: start,
            cumulative_char_end: cumulative_chars,
            blocks,
        });
        page_descriptors.push(CachedPageDescriptor {
            backing: PageBacking::LocalFile(canon_img),
            mime_type: mime.to_string(),
        });
    }

    let file_name = canonical_mokuro
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("manga.mokuro");
    let raw_title = build_mokuro_title(&raw_mokuro, file_name);
    let cleaned = clean_epub_title(&raw_title, None, strip_options);
    let volume_name = raw_mokuro
        .volume
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToString::to_string);

    let manifest = MangaVolumeManifest {
        unit_uid: unit_uid.to_string(),
        title: cleaned.cleaned,
        raw_title: cleaned.raw,
        stripped_tags: cleaned.stripped_tags,
        volume_name,
        page_count: pages.len(),
        has_mokuro: true,
        mokuro_source: MangaMokuroSource::Direct,
        mokuro_file_name: Some(file_name.to_string()),
        total_chars: cumulative_chars,
        pages,
    };

    Ok(ParsedMangaWithCover {
        parsed: ParsedManga {
            archive_path: None,
            raw_manifest: manifest,
            page_descriptors,
        },
        cover_bytes,
    })
}

fn is_mokuro_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mokuro"))
}

fn parse_manga_from_disk(
    backing_path: &Path,
    mokuro_path: Option<&Path>,
    managed_dir: Option<&Path>,
    unit_uid: &str,
    strip_options: &EpubStripOptions,
    capture_cover: bool,
) -> Result<ParsedMangaWithCover, DbError> {
    if is_mokuro_file(backing_path) {
        return parse_standalone_mokuro(backing_path, unit_uid, strip_options, capture_cover);
    }
    let file = File::open(backing_path).map_err(|e| {
        DbError::NotFound(format!(
            "Cannot open manga file '{}': {e}",
            backing_path.display()
        ))
    })?;
    let file_name = backing_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("manga.cbz");
    parse_cbz_archive(
        file,
        unit_uid,
        file_name,
        Some(backing_path.to_path_buf()),
        mokuro_path,
        managed_dir,
        strip_options,
        capture_cover,
    )
}

async fn get_or_load_parsed_manga(
    cache: &MangaCache,
    unit_uid: &str,
    backing_path: &Path,
    mokuro_path: Option<&Path>,
    managed_dir: Option<&Path>,
    strip_options: &EpubStripOptions,
) -> Result<Arc<ParsedManga>, DbError> {
    let (modified_ms, file_len) = file_mtime_and_len(backing_path)?;
    let mokuro_modified_ms = mokuro_path
        .and_then(|p| file_mtime_and_len(p).ok())
        .map(|(m, _)| m)
        .unwrap_or(0);
    let sibling_mtime = if mokuro_path.is_none() && !is_mokuro_file(backing_path) {
        find_sibling_mokuro(backing_path, managed_dir)
            .and_then(|p| file_mtime_and_len(&p).ok())
            .map(|(m, _)| m)
            .unwrap_or(0)
    } else {
        0
    };
    let effective_mokuro_mtime = mokuro_modified_ms.max(sibling_mtime);

    if let Ok(mut guard) = cache.inner.lock() {
        if let Some(pos) = guard.iter().position(|r| {
            r.unit_uid == unit_uid
                && r.backing_path == backing_path
                && r.modified_ms == modified_ms
                && r.file_len == file_len
                && r.mokuro_path.as_deref() == mokuro_path
                && r.mokuro_modified_ms == effective_mokuro_mtime
                && r.strip_options == *strip_options
        }) {
            let rec = guard.remove(pos);
            let parsed = Arc::clone(&rec.parsed);
            guard.push(rec);
            return Ok(parsed);
        }
    }

    let bp = backing_path.to_path_buf();
    let mp = mokuro_path.map(Path::to_path_buf);
    let md = managed_dir.map(Path::to_path_buf);
    let uid_owned = unit_uid.to_string();
    let strip_clone = strip_options.clone();

    let with_cover = tokio::task::spawn_blocking(move || {
        parse_manga_from_disk(
            &bp,
            mp.as_deref(),
            md.as_deref(),
            &uid_owned,
            &strip_clone,
            false,
        )
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    let parsed = Arc::new(with_cover.parsed);
    if let Ok(mut guard) = cache.inner.lock() {
        guard.retain(|r| r.unit_uid != unit_uid);
        if guard.len() >= MAX_MANGA_CACHE_ENTRIES {
            guard.remove(0);
        }
        guard.push(MangaCacheRecord {
            unit_uid: unit_uid.to_string(),
            backing_path: backing_path.to_path_buf(),
            modified_ms,
            file_len,
            mokuro_path: mokuro_path.map(Path::to_path_buf),
            mokuro_modified_ms: effective_mokuro_mtime,
            strip_options: strip_options.clone(),
            parsed: Arc::clone(&parsed),
        });
    }
    Ok(parsed)
}

fn manifest_with_page_urls(raw: &MangaVolumeManifest, page_base_url: &str) -> MangaVolumeManifest {
    let base = page_base_url.trim_end_matches('/');
    let mut out = raw.clone();
    for page in &mut out.pages {
        page.image_url = format!("{base}/{}", page.index);
    }
    out
}

pub async fn open_unit_manga(
    cache: &MangaCache,
    unit_uid: &str,
    backing_path: &Path,
    mokuro_path: Option<&Path>,
    managed_dir: Option<&Path>,
    page_base_url: &str,
    strip_options: &EpubStripOptions,
) -> Result<MangaVolumeManifest, DbError> {
    let parsed = get_or_load_parsed_manga(
        cache,
        unit_uid,
        backing_path,
        mokuro_path,
        managed_dir,
        strip_options,
    )
    .await?;
    Ok(manifest_with_page_urls(&parsed.raw_manifest, page_base_url))
}

pub async fn read_unit_manga_page(
    cache: &MangaCache,
    unit_uid: &str,
    backing_path: &Path,
    mokuro_path: Option<&Path>,
    managed_dir: Option<&Path>,
    page_index: usize,
) -> Result<MangaPagePayload, DbError> {
    let parsed = get_or_load_parsed_manga(
        cache,
        unit_uid,
        backing_path,
        mokuro_path,
        managed_dir,
        &EpubStripOptions::default(),
    )
    .await?;
    let desc = parsed
        .page_descriptors
        .get(page_index)
        .cloned()
        .ok_or_else(|| DbError::NotFound(format!("Manga page {page_index} out of range")))?;
    let archive_path = parsed.archive_path.clone();

    tokio::task::spawn_blocking(move || match desc.backing {
        PageBacking::ZipEntry(entry_name) => {
            let ap = archive_path.ok_or_else(|| {
                DbError::Validation("Missing backing archive path for ZIP page".to_string())
            })?;
            let file = File::open(&ap)?;
            let mut archive = ZipArchive::new(file)
                .map_err(|e| DbError::Validation(format!("Invalid manga archive: {e}")))?;
            let bytes = read_zip_entry_capped(&mut archive, &entry_name, MAX_MANGA_IMAGE_BYTES)?;
            Ok(MangaPagePayload {
                bytes,
                mime_type: desc.mime_type,
            })
        }
        PageBacking::LocalFile(img_path) => {
            let bytes = read_local_file_capped(&img_path, MAX_MANGA_IMAGE_BYTES)?;
            Ok(MangaPagePayload {
                bytes,
                mime_type: desc.mime_type,
            })
        }
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))?
}

fn make_snippet(text: &str, byte_start: usize, byte_len: usize) -> String {
    let total_chars = text.chars().count();
    let match_char_start = text[..byte_start].chars().count();
    let match_char_end = text[..byte_start + byte_len].chars().count();
    let ctx = 24usize;
    let start_char = match_char_start.saturating_sub(ctx);
    let end_char = (match_char_end + ctx).min(total_chars);
    let core: String = text
        .chars()
        .skip(start_char)
        .take(end_char - start_char)
        .collect();
    let prefix = if start_char > 0 { "…" } else { "" };
    let suffix = if end_char < total_chars { "…" } else { "" };
    format!("{prefix}{core}{suffix}")
}

pub async fn search_unit_manga(
    cache: &MangaCache,
    unit_uid: &str,
    backing_path: &Path,
    mokuro_path: Option<&Path>,
    managed_dir: Option<&Path>,
    query: &str,
    limit: Option<usize>,
) -> Result<Vec<MangaSearchMatch>, DbError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let cap = limit
        .unwrap_or(DEFAULT_MANGA_SEARCH_LIMIT)
        .clamp(1, MAX_MANGA_SEARCH_LIMIT);

    let parsed = get_or_load_parsed_manga(
        cache,
        unit_uid,
        backing_path,
        mokuro_path,
        managed_dir,
        &EpubStripOptions::default(),
    )
    .await?;

    let needle_lower = trimmed.to_lowercase();
    let mut results = Vec::new();

    for page in &parsed.raw_manifest.pages {
        for block in &page.blocks {
            if block.text.is_empty() {
                continue;
            }
            let hay_lower = block.text.to_lowercase();
            let mut search_from = 0usize;
            while let Some(rel_pos) = hay_lower[search_from..].find(&needle_lower) {
                let abs_pos = search_from + rel_pos;
                let char_offset = hay_lower[..abs_pos].chars().count();
                let match_len_chars = needle_lower.chars().count();
                let match_orig: String = block
                    .text
                    .chars()
                    .skip(char_offset)
                    .take(match_len_chars)
                    .collect();
                // Map char span back onto original UTF-8 byte offsets safely.
                let orig_byte_start = block
                    .text
                    .char_indices()
                    .nth(char_offset)
                    .map(|(b, _)| b)
                    .unwrap_or(0);
                let orig_byte_end = block
                    .text
                    .char_indices()
                    .nth(char_offset + match_len_chars)
                    .map(|(b, _)| b)
                    .unwrap_or(block.text.len());
                let snippet = make_snippet(
                    &block.text,
                    orig_byte_start,
                    orig_byte_end.saturating_sub(orig_byte_start),
                );
                results.push(MangaSearchMatch {
                    page_index: page.index,
                    page_number: page.page_number,
                    block_index: block.block_index,
                    snippet,
                    match_text: match_orig,
                    char_offset,
                });
                if results.len() >= cap {
                    return Ok(results);
                }
                let advance = needle_lower.len().max(1);
                search_from = abs_pos + advance;
                if search_from >= hay_lower.len() {
                    break;
                }
            }
        }
    }
    Ok(results)
}

pub async fn parse_manga_summary_for_bind(
    backing_path: &Path,
    mokuro_path: Option<&Path>,
    strip_options: &EpubStripOptions,
) -> Result<(String, usize, u64), DbError> {
    let bp = backing_path.to_path_buf();
    let mp = mokuro_path.map(Path::to_path_buf);
    let opts = strip_options.clone();
    let with_cover = tokio::task::spawn_blocking(move || {
        parse_manga_from_disk(&bp, mp.as_deref(), None, "bind-preview", &opts, false)
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;
    Ok((
        with_cover.parsed.raw_manifest.title,
        with_cover.parsed.raw_manifest.page_count,
        with_cover.parsed.raw_manifest.total_chars,
    ))
}

fn validate_manga_upload_file_name(raw_name: &str) -> Result<String, DbError> {
    let base = raw_name
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if base.is_empty() {
        return Err(DbError::Validation("Missing manga file name".to_string()));
    }
    let ext = Path::new(&base)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "cbz" | "zip") {
        return Err(DbError::Validation(format!(
            "Unsupported manga archive extension for '{base}'. Upload .cbz or .zip."
        )));
    }
    Ok(base)
}

fn cover_bytes_to_data_url(cover_bytes: Option<&[u8]>) -> Option<String> {
    let bytes = cover_bytes?;
    if bytes.is_empty() || bytes.len() > MAX_COVER_PREVIEW_BYTES {
        return None;
    }
    let mime = if bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47]) {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else {
        return None;
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:{mime};base64,{encoded}"))
}

fn build_manga_preview_from_parsed(
    conn: &Connection,
    file_name: &str,
    size_bytes: u64,
    sha256: &str,
    with_cover: &ParsedMangaWithCover,
    strip_options: &EpubStripOptions,
) -> Result<MangaImportPreview, DbError> {
    let m = &with_cover.parsed.raw_manifest;
    let derived = derive_work_and_unit_from_title(&m.raw_title, None, None, file_name, strip_options);
    let matched = match_existing_reading_work_conn(conn, &derived.suggested_work_title, strip_options)?;
    Ok(MangaImportPreview {
        file_name: file_name.to_string(),
        size_bytes,
        sha256: sha256.to_string(),
        raw_title: m.raw_title.clone(),
        cleaned_title: m.title.clone(),
        stripped_tags: m.stripped_tags.clone(),
        volume_name: m.volume_name.clone(),
        page_count: m.page_count,
        has_mokuro: m.has_mokuro,
        mokuro_source: m.mokuro_source,
        total_chars: m.total_chars,
        suggested_work_title: derived.suggested_work_title,
        suggested_unit_title: derived.suggested_unit_title,
        suggested_number_label: derived.suggested_number_label,
        suggested_unit_kind: derived.suggested_unit_kind,
        matched_work_uid: matched.as_ref().map(|(u, _)| u.clone()),
        matched_work_title: matched.map(|(_, t)| t),
        cover_preview_data_url: cover_bytes_to_data_url(with_cover.cover_bytes.as_deref()),
    })
}

pub async fn inspect_uploaded_manga(
    db: &DbHandle,
    file_name: &str,
    bytes: Vec<u8>,
) -> Result<MangaImportPreview, DbError> {
    let clean_name = validate_manga_upload_file_name(file_name)?;
    if bytes.is_empty() {
        return Err(DbError::Validation(
            "Uploaded manga archive is empty".to_string(),
        ));
    }
    if bytes.len() > crate::media_assets::MAX_MANAGED_UPLOAD_BYTES {
        return Err(DbError::Validation(format!(
            "Uploaded manga archive exceeds {} MiB limit",
            crate::media_assets::MAX_MANAGED_UPLOAD_BYTES / (1024 * 1024)
        )));
    }
    let strip_options = db.read(|conn| Ok(epub_strip_options_from_conn(conn))).await?;
    let name_clone = clean_name.clone();
    let opts_clone = strip_options.clone();
    let size_bytes = bytes.len() as u64;

    let (sha256, with_cover) = tokio::task::spawn_blocking(move || {
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let sha = format!("{:x}", hasher.finalize());
        let parsed = parse_cbz_archive(
            Cursor::new(&bytes),
            "preview",
            &name_clone,
            None,
            None,
            None,
            &opts_clone,
            true,
        )?;
        Ok::<_, DbError>((sha, parsed))
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    db.read(move |conn| {
        build_manga_preview_from_parsed(
            conn,
            &clean_name,
            size_bytes,
            &sha256,
            &with_cover,
            &strip_options,
        )
    })
    .await
}

pub async fn inspect_local_manga(
    db: &DbHandle,
    local_path: &str,
) -> Result<MangaImportPreview, DbError> {
    let strip_options = db.read(|conn| Ok(epub_strip_options_from_conn(conn))).await?;
    let raw_owned = local_path.to_string();
    let opts_clone = strip_options.clone();

    let (clean_name, size_bytes, sha256, with_cover) = tokio::task::spawn_blocking(move || {
        let (canonical, size_bytes) = validate_local_media_file(&raw_owned)?;
        let ext = canonical
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "cbz" | "zip" | "mokuro") {
            return Err(DbError::Validation(
                "Local manga import supports .cbz, .zip, or .mokuro files".to_string(),
            ));
        }
        let (sha, _) = crate::media_assets::compute_file_sha256_sync(&canonical)?;
        let file_name = canonical
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("manga.cbz")
            .to_string();
        let parsed = parse_manga_from_disk(&canonical, None, None, "preview", &opts_clone, true)?;
        Ok::<_, DbError>((file_name, size_bytes, sha, parsed))
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    db.read(move |conn| {
        build_manga_preview_from_parsed(
            conn,
            &clean_name,
            size_bytes,
            &sha256,
            &with_cover,
            &strip_options,
        )
    })
    .await
}

enum ImportedMangaSource {
    Uploaded { managed_uri: String, sha256: String },
    Local { canonical_path: PathBuf, sha256: String },
}

struct MangaImportServices<'a> {
    db: &'a DbHandle,
    media_store: &'a MediaAssetStore,
    cover_store: &'a CoverStore,
    manga_cache: &'a MangaCache,
}

async fn finish_manga_import(
    svc: MangaImportServices<'_>,
    file_name: &str,
    source: ImportedMangaSource,
    with_cover: ParsedMangaWithCover,
    strip_options: EpubStripOptions,
    target: ImportMangaTargetInput,
) -> Result<ImportedMangaResult, DbError> {
    let db = svc.db;
    let media_store = svc.media_store;
    let cover_store = svc.cover_store;
    let manga_cache = svc.manga_cache;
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
        &manifest_raw.raw_title,
        None,
        None,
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
        .unwrap_or_else(|| "Manga".to_string());
    let final_language = target
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| "Japanese".to_string());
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
    let total_pages = manifest_raw.page_count as i64;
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

    let final_work_variant = target
        .work_variant
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let initial_extra_data = target.extra_data.unwrap_or_default();

    let (work_detail, unit, created_work, created_unit) = db
        .write(DbPriority::High, move |conn| {
            let mut created_work = false;
            let resolved_work = if let Some(uid) = work_uid_opt.as_deref() {
                get_work_detail(conn, uid)?
            } else if final_work_variant.is_empty() {
                if let Some((existing_uid, _)) =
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
                            extra_data: initial_extra_data.clone(),
                            tag_uids: Vec::new(),
                        },
                    )?
                }
            } else {
                let existing_variant_uid: Option<String> = conn
                    .query_row(
                        "SELECT uid FROM works
                         WHERE category = 'Reading'
                           AND lower(trim(title)) = lower(trim(?1))
                           AND lower(trim(variant)) = lower(trim(?2))
                         LIMIT 1",
                        params![final_work_title, final_work_variant],
                        |r| r.get(0),
                    )
                    .ok();
                if let Some(uid) = existing_variant_uid {
                    get_work_detail(conn, &uid)?
                } else {
                    created_work = true;
                    create_work(
                        conn,
                        &device_id,
                        CreateWorkInput {
                            title: final_work_title.clone(),
                            variant: final_work_variant.clone(),
                            category: MediaCategory::Reading,
                            subcategory: final_subcategory.clone(),
                            status: WorkStatus::Active,
                            tracking_status: TrackingStatus::Ongoing,
                            language: final_language.clone(),
                            description: String::new(),
                            cover_blob_sha256: cover_sha.clone(),
                            character_count_target: 0,
                            unit_count_target: 0,
                            extra_data: initial_extra_data.clone(),
                            tag_uids: Vec::new(),
                        },
                    )?
                }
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
                ImportedMangaSource::Uploaded { sha256, .. } => sha256.as_str(),
                ImportedMangaSource::Local { sha256, .. } => sha256.as_str(),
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
                    character_count: if total_chars > 0 {
                        total_chars
                    } else {
                        matched_existing_unit
                            .as_ref()
                            .map(|u| u.character_count)
                            .unwrap_or(0)
                    },
                    page_count: total_pages,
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
                ImportedMangaSource::Uploaded {
                    managed_uri,
                    sha256,
                } => bind_unit_managed_conn(
                    conn,
                    &device_id,
                    &unit_before_bind.uid,
                    &managed_uri,
                    &sha256,
                )?,
                ImportedMangaSource::Local {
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

    manga_cache.invalidate_unit(&unit.uid);
    let media_asset = build_media_asset_info(&unit, media_store);
    let mut manifest = manifest_raw;
    manifest.unit_uid = unit.uid.clone();

    Ok(ImportedMangaResult {
        work: work_detail,
        unit,
        media_asset,
        manifest,
        created_work,
        created_unit,
    })
}

pub async fn import_uploaded_manga(
    db: &DbHandle,
    media_store: &MediaAssetStore,
    cover_store: &CoverStore,
    manga_cache: &MangaCache,
    file_name: &str,
    bytes: Vec<u8>,
    target: ImportMangaTargetInput,
) -> Result<ImportedMangaResult, DbError> {
    let clean_name = validate_manga_upload_file_name(file_name)?;
    let strip_options = db.read(|conn| Ok(epub_strip_options_from_conn(conn))).await?;
    let name_clone = clean_name.clone();
    let opts_clone = strip_options.clone();
    let store_clone = media_store.clone();

    let (managed_uri, sha256, with_cover) = tokio::task::spawn_blocking(move || {
        let parsed = parse_cbz_archive(
            Cursor::new(&bytes),
            "importing",
            &name_clone,
            None,
            None,
            None,
            &opts_clone,
            true,
        )?;
        let (managed_uri, sha, _, _) = store_clone.store_uploaded_bytes(&name_clone, &bytes)?;
        Ok::<_, DbError>((managed_uri, sha, parsed))
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    finish_manga_import(
        MangaImportServices {
            db,
            media_store,
            cover_store,
            manga_cache,
        },
        &clean_name,
        ImportedMangaSource::Uploaded {
            managed_uri,
            sha256,
        },
        with_cover,
        strip_options,
        target,
    )
    .await
}

pub async fn import_local_manga(
    db: &DbHandle,
    media_store: &MediaAssetStore,
    cover_store: &CoverStore,
    manga_cache: &MangaCache,
    local_path: &str,
    target: ImportMangaTargetInput,
) -> Result<ImportedMangaResult, DbError> {
    let strip_options = db.read(|conn| Ok(epub_strip_options_from_conn(conn))).await?;
    let raw_owned = local_path.to_string();
    let opts_clone = strip_options.clone();

    let (clean_name, canonical_path, sha256, with_cover) =
        tokio::task::spawn_blocking(move || {
            let (canonical, _) = validate_local_media_file(&raw_owned)?;
            let ext = canonical
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if !matches!(ext.as_str(), "cbz" | "zip" | "mokuro") {
                return Err(DbError::Validation(
                    "Local manga import supports .cbz, .zip, or .mokuro files".to_string(),
                ));
            }
            let (sha, _) = crate::media_assets::compute_file_sha256_sync(&canonical)?;
            let file_name = canonical
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("manga.cbz")
                .to_string();
            let parsed =
                parse_manga_from_disk(&canonical, None, None, "importing", &opts_clone, true)?;
            Ok::<_, DbError>((file_name, canonical, sha, parsed))
        })
        .await
        .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    finish_manga_import(
        MangaImportServices {
            db,
            media_store,
            cover_store,
            manga_cache,
        },
        &clean_name,
        ImportedMangaSource::Local {
            canonical_path,
            sha256,
        },
        with_cover,
        strip_options,
        target,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn import_staged_managed_manga(
    db: &DbHandle,
    media_store: &MediaAssetStore,
    cover_store: &CoverStore,
    manga_cache: &MangaCache,
    file_name: &str,
    managed_uri: String,
    sha256: String,
    mokuro_sidecar: Option<(String, Vec<u8>)>,
    target: ImportMangaTargetInput,
) -> Result<ImportedMangaResult, DbError> {
    let clean_name = validate_manga_upload_file_name(file_name)?;
    let strip_options = db.read(|conn| Ok(epub_strip_options_from_conn(conn))).await?;
    let backing_path = media_store.resolve_managed_path(&managed_uri)?;
    let managed_dir = media_store.dir().to_path_buf();
    let opts_clone = strip_options.clone();

    let (attached_mokuro_uri, attached_mokuro_path) = if let Some((m_name, m_bytes)) = mokuro_sidecar {
        let store_clone = media_store.clone();
        tokio::task::spawn_blocking(move || {
            let _ = parse_mokuro_file_bytes(&m_bytes)?;
            let safe_name = if m_name.to_ascii_lowercase().ends_with(".mokuro") {
                m_name
            } else {
                format!("{m_name}.mokuro")
            };
            let (m_uri, _, _, _) = store_clone.store_uploaded_bytes(&safe_name, &m_bytes)?;
            let m_path = store_clone.resolve_managed_path(&m_uri)?;
            Ok::<_, DbError>((Some(m_uri), Some(m_path)))
        })
        .await
        .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??
    } else {
        (None, None)
    };

    let with_cover = tokio::task::spawn_blocking(move || {
        parse_manga_from_disk(
            &backing_path,
            attached_mokuro_path.as_deref(),
            Some(&managed_dir),
            "importing",
            &opts_clone,
            true,
        )
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    let mut result = finish_manga_import(
        MangaImportServices {
            db,
            media_store,
            cover_store,
            manga_cache,
        },
        &clean_name,
        ImportedMangaSource::Uploaded {
            managed_uri,
            sha256,
        },
        with_cover,
        strip_options,
        target,
    )
    .await?;

    if let Some(m_uri) = attached_mokuro_uri {
        let unit_uid = result.unit.uid.clone();
        let device_id = db.device_id().to_string();
        let total_chars_backfill = result.manifest.total_chars as i64;
        let updated_unit = db
            .write(DbPriority::High, move |conn| {
                set_unit_mokuro_uri_conn(
                    conn,
                    &device_id,
                    &unit_uid,
                    Some(m_uri),
                    total_chars_backfill,
                )
            })
            .await?;
        manga_cache.invalidate_unit(&updated_unit.uid);
        result.unit = updated_unit;
        let work_uid = result.work.work.uid.clone();
        result.work = db.read(move |conn| get_work_detail(conn, &work_uid)).await?;
    }

    Ok(result)
}

fn set_unit_mokuro_uri_conn(
    conn: &mut Connection,
    device_id: &str,
    unit_uid: &str,
    mokuro_uri: Option<String>,
    total_chars_backfill: i64,
) -> Result<Unit, DbError> {
    let unit = get_unit_by_uid(conn, unit_uid)?;
    let mut progress = parse_unit_progress(&unit.reader_progress_json);
    let mut manga = progress.manga.unwrap_or(MangaReaderProgress {
        current_page: 1,
        total_pages: unit.page_count.max(1),
        page_mode: Some("spread".to_string()),
        reading_direction: Some("rtl".to_string()),
        zoom_mode: Some("fit_screen".to_string()),
        first_page_single: Some(true),
        mokuro_visible: Some(true),
        mokuro_display_mode: Some("hover".to_string()),
        mokuro_font_scale: None,
        reader_theme: None,
        mokuro_asset_uri: None,
    });
    manga.mokuro_asset_uri = mokuro_uri;
    progress.manga = Some(manga);
    let now = chrono::Utc::now().timestamp_millis();
    progress.updated_at = now;
    let json = serde_json::to_string(&progress)
        .map_err(|e| DbError::Validation(format!("Failed to serialize reader progress: {e}")))?;
    conn.execute(
        "UPDATE units
         SET reader_progress_json = ?2,
             character_count = CASE WHEN character_count <= 0 AND ?3 > 0 THEN ?3 ELSE character_count END,
             updated_at = ?4,
             updated_by_device_id = ?5
         WHERE uid = ?1",
        params![unit_uid, json, total_chars_backfill, now, device_id],
    )?;
    get_unit_by_uid(conn, unit_uid)
}

pub async fn attach_unit_uploaded_mokuro(
    db: &DbHandle,
    media_store: &MediaAssetStore,
    manga_cache: &MangaCache,
    unit_uid: &str,
    file_name: &str,
    bytes: Vec<u8>,
    page_base_url: &str,
) -> Result<MangaVolumeManifest, DbError> {
    let uid_owned = unit_uid.to_string();
    let store_check = media_store.clone();
    let (backing_path, strip_opts) = db
        .read(move |conn| {
            let unit = get_unit_by_uid(conn, &uid_owned)?;
            let path = resolve_unit_backing_file(&unit, &store_check)?.ok_or_else(|| {
                DbError::Validation("Unit does not have a local/managed manga archive bound".to_string())
            })?;
            Ok((path, epub_strip_options_from_conn(conn)))
        })
        .await?;

    let clean_name = file_name
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or("sidecar.mokuro")
        .trim()
        .to_string();
    if !clean_name.to_ascii_lowercase().ends_with(".mokuro") {
        return Err(DbError::Validation(
            "Mokuro sidecar file must have a .mokuro extension".to_string(),
        ));
    }

    let store_write = media_store.clone();
    let managed_uri = tokio::task::spawn_blocking(move || {
        let _ = parse_mokuro_file_bytes(&bytes)?;
        let (uri, _, _, _) = store_write.store_uploaded_bytes(&clean_name, &bytes)?;
        Ok::<_, DbError>(uri)
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    let mokuro_path = media_store.resolve_managed_path(&managed_uri)?;
    let (_, _, total_chars) =
        parse_manga_summary_for_bind(&backing_path, Some(&mokuro_path), &strip_opts).await?;

    let device_id = db.device_id().to_string();
    let uid_write = unit_uid.to_string();
    let store_prune = media_store.clone();
    db.write(DbPriority::High, move |conn| {
        let _ = set_unit_mokuro_uri_conn(
            conn,
            &device_id,
            &uid_write,
            Some(managed_uri),
            total_chars as i64,
        )?;
        let _ = store_prune.prune_unreferenced_managed_from_db(conn);
        Ok(())
    })
    .await?;

    manga_cache.invalidate_unit(unit_uid);
    open_unit_manga(
        manga_cache,
        unit_uid,
        &backing_path,
        Some(&mokuro_path),
        Some(media_store.dir()),
        page_base_url,
        &strip_opts,
    )
    .await
}

pub async fn attach_unit_local_mokuro(
    db: &DbHandle,
    media_store: &MediaAssetStore,
    manga_cache: &MangaCache,
    unit_uid: &str,
    local_path: &str,
    page_base_url: &str,
) -> Result<MangaVolumeManifest, DbError> {
    let uid_owned = unit_uid.to_string();
    let store_check = media_store.clone();
    let (backing_path, strip_opts) = db
        .read(move |conn| {
            let unit = get_unit_by_uid(conn, &uid_owned)?;
            let path = resolve_unit_backing_file(&unit, &store_check)?.ok_or_else(|| {
                DbError::Validation("Unit does not have a local/managed manga archive bound".to_string())
            })?;
            Ok((path, epub_strip_options_from_conn(conn)))
        })
        .await?;

    let raw_owned = local_path.to_string();
    let canonical_mokuro = tokio::task::spawn_blocking(move || {
        let (canonical, _) = validate_local_media_file(&raw_owned)?;
        if !is_mokuro_file(&canonical) {
            return Err(DbError::Validation(
                "Mokuro sidecar file must have a .mokuro extension".to_string(),
            ));
        }
        let bytes = read_local_file_capped(&canonical, MAX_MANGA_MOKURO_BYTES)?;
        let _ = parse_mokuro_file_bytes(&bytes)?;
        Ok::<_, DbError>(canonical)
    })
    .await
    .map_err(|e| DbError::Io(std::io::Error::other(e.to_string())))??;

    let (_, _, total_chars) =
        parse_manga_summary_for_bind(&backing_path, Some(&canonical_mokuro), &strip_opts).await?;

    let uri_str = canonical_mokuro.to_string_lossy().to_string();
    let device_id = db.device_id().to_string();
    let uid_write = unit_uid.to_string();
    let store_prune = media_store.clone();
    db.write(DbPriority::High, move |conn| {
        let _ = set_unit_mokuro_uri_conn(
            conn,
            &device_id,
            &uid_write,
            Some(uri_str),
            total_chars as i64,
        )?;
        let _ = store_prune.prune_unreferenced_managed_from_db(conn);
        Ok(())
    })
    .await?;

    manga_cache.invalidate_unit(unit_uid);
    open_unit_manga(
        manga_cache,
        unit_uid,
        &backing_path,
        Some(&canonical_mokuro),
        Some(media_store.dir()),
        page_base_url,
        &strip_opts,
    )
    .await
}

pub async fn detach_unit_mokuro(
    db: &DbHandle,
    media_store: &MediaAssetStore,
    manga_cache: &MangaCache,
    unit_uid: &str,
    page_base_url: &str,
) -> Result<MangaVolumeManifest, DbError> {
    let device_id = db.device_id().to_string();
    let uid_write = unit_uid.to_string();
    let store_prune = media_store.clone();
    let (backing_path, strip_opts, remaining_mokuro) = db
        .write(DbPriority::High, move |conn| {
            let unit = set_unit_mokuro_uri_conn(conn, &device_id, &uid_write, None, 0)?;
            let _ = store_prune.prune_unreferenced_managed_from_db(conn);
            let backing = resolve_unit_backing_file(&unit, &store_prune)?.ok_or_else(|| {
                DbError::Validation("Unit does not have a local/managed manga file bound".to_string())
            })?;
            let remaining = resolve_unit_mokuro_backing_file(&unit, &store_prune)?;
            Ok((backing, epub_strip_options_from_conn(conn), remaining))
        })
        .await?;

    manga_cache.invalidate_unit(unit_uid);
    open_unit_manga(
        manga_cache,
        unit_uid,
        &backing_path,
        remaining_mokuro.as_deref(),
        Some(media_store.dir()),
        page_base_url,
        &strip_opts,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn tiny_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 6, image::Rgba([240, 240, 245, 255]));
        let mut cursor = Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Png).expect("png");
        cursor.into_inner()
    }

    fn build_cbz(entries: &[(&str, &[u8], Option<u32>)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut buf);
            for (name, data, unix_mode) in entries {
                if unix_mode.is_some_and(|m| (m & 0o170000) == 0o120000) {
                    let target = String::from_utf8_lossy(data);
                    zw.add_symlink(*name, target, SimpleFileOptions::default())
                        .expect("add_symlink");
                    continue;
                }
                let mut opts = SimpleFileOptions::default();
                if let Some(m) = unix_mode {
                    opts = opts.unix_permissions(*m);
                }
                zw.start_file(*name, opts).expect("start_file");
                zw.write_all(data).expect("write");
            }
            zw.finish().expect("finish");
        }
        buf.into_inner()
    }

    #[test]
    fn natural_sort_orders_manga_pages_numerically() {
        let mut files = vec!["10.jpg", "2.jpg", "1.jpg", "003.png", "page_11.webp", "page_2.webp"];
        files.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            files,
            vec!["1.jpg", "2.jpg", "003.png", "10.jpg", "page_2.webp", "page_11.webp"]
        );
    }

    #[tokio::test]
    async fn open_cbz_with_embedded_mokuro_and_legacy_ocr_and_stem_matching() {
        let dir = TempDir::new().expect("tmpdir");
        let png = tiny_png();
        let mokuro_json = serde_json::json!({
            "title": "よつばと!",
            "volume": "よつばと! 第1巻【電子特典付き】",
            "pages": [
                {
                    "img_path": "001.png",
                    "img_width": 800,
                    "img_height": 1200,
                    "blocks": [
                        {
                            "box": [100, 80, 220, 420],
                            "vertical": true,
                            "font_size": 24,
                            "lines": ["アイス食べる！", "おいしいな。"]
                        }
                    ]
                },
                {
                    "img_path": "002.png",
                    "img_width": 800,
                    "img_height": 1200,
                    "blocks": [
                        {
                            "box": [200, 120, 340, 300],
                            "lines": ["とーちゃん！"]
                        }
                    ]
                }
            ]
        })
        .to_string();

        // Archive re-encoded 001.png -> 001.webp / 002.png to test stem matching + PNG fallback
        let cbz_bytes = build_cbz(&[
            ("vol1/002.png", &png, None),
            ("vol1/001.png", &png, None),
            ("vol1/vol1.mokuro", mokuro_json.as_bytes(), None),
            ("__MACOSX/._001.png", b"junk", None),
        ]);
        let cbz_path = dir.path().join("yotsuba_01.cbz");
        std::fs::write(&cbz_path, &cbz_bytes).expect("write cbz");

        let cache = MangaCache::new();
        let manifest = open_unit_manga(
            &cache,
            "unit-1",
            &cbz_path,
            None,
            None,
            "/api/v1/units/unit-1/manga/pages",
            &EpubStripOptions::default(),
        )
        .await
        .expect("open manga");

        assert_eq!(manifest.page_count, 2);
        assert!(manifest.has_mokuro);
        assert_eq!(manifest.mokuro_source, MangaMokuroSource::Embedded);
        assert_eq!(manifest.title, "よつばと! 第1巻");
        assert_eq!(manifest.stripped_tags, vec!["【電子特典付き】"]);
        assert_eq!(manifest.pages[0].file_name, "001.png");
        assert_eq!(manifest.pages[0].image_url, "/api/v1/units/unit-1/manga/pages/0");
        assert_eq!(manifest.pages[0].blocks.len(), 1);
        assert_eq!(manifest.pages[0].blocks[0].text, "アイス食べる！おいしいな。");
        assert!(manifest.total_chars > 0);

        let hits = search_unit_manga(&cache, "unit-1", &cbz_path, None, None, "アイス", Some(10))
            .await
            .expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page_index, 0);
        assert_eq!(hits[0].match_text, "アイス");

        // Legacy _ocr/*.json archive
        let legacy_ocr = serde_json::json!({
            "img_width": 600,
            "img_height": 900,
            "blocks": [{ "box": [10, 20, 100, 200], "vertical": true, "lines": ["おはよう"] }]
        })
        .to_string();
        let legacy_cbz = dir.path().join("legacy.cbz");
        std::fs::write(
            &legacy_cbz,
            build_cbz(&[
                ("001.png", &png, None),
                ("_ocr/001.json", legacy_ocr.as_bytes(), None),
            ]),
        )
        .expect("write legacy");
        let legacy_manifest = open_unit_manga(
            &cache,
            "unit-legacy",
            &legacy_cbz,
            None,
            None,
            "/p",
            &EpubStripOptions::default(),
        )
        .await
        .expect("open legacy");
        assert_eq!(legacy_manifest.mokuro_source, MangaMokuroSource::Embedded);
        assert_eq!(legacy_manifest.pages[0].blocks[0].text, "おはよう");
    }

    #[test]
    fn rejects_zip_traversal_and_symlinks_in_cbz() {
        let png = tiny_png();
        let traversal = build_cbz(&[("../escape.png", &png, None)]);
        let err = parse_cbz_archive(
            Cursor::new(&traversal),
            "u",
            "bad.cbz",
            None,
            None,
            None,
            &EpubStripOptions::default(),
            false,
        );
        assert!(err.is_err());

        let symlink = build_cbz(&[("001.png", b"/etc/passwd", Some(0o120777))]);
        let err2 = parse_cbz_archive(
            Cursor::new(&symlink),
            "u",
            "sym.cbz",
            None,
            None,
            None,
            &EpubStripOptions::default(),
            false,
        );
        assert!(err2.is_err());
    }

    #[tokio::test]
    async fn standalone_mokuro_resolves_sibling_images_and_blocks_escape() {
        let dir = TempDir::new().expect("tmpdir");
        let img_dir = dir.path().join("vol1");
        std::fs::create_dir_all(&img_dir).expect("mkdir");
        std::fs::write(img_dir.join("001.png"), tiny_png()).expect("write img");

        let outside = dir.path().join("outside.png");
        std::fs::write(&outside, tiny_png()).expect("write outside");

        let ok_mokuro = dir.path().join("vol1.mokuro");
        std::fs::write(
            &ok_mokuro,
            serde_json::json!({
                "title": "Test",
                "volume": "Vol 1",
                "pages": [{
                    "img_path": "001.png",
                    "img_width": 4,
                    "img_height": 6,
                    "blocks": [{ "box": [0, 0, 4, 6], "lines": ["テスト"] }]
                }]
            })
            .to_string(),
        )
        .expect("write mokuro");

        let cache = MangaCache::new();
        let manifest = open_unit_manga(
            &cache,
            "u-direct",
            &ok_mokuro,
            None,
            None,
            "/p",
            &EpubStripOptions::default(),
        )
        .await
        .expect("open direct mokuro");
        assert_eq!(manifest.mokuro_source, MangaMokuroSource::Direct);
        assert_eq!(manifest.pages[0].blocks[0].text, "テスト");

        let bad_mokuro = dir.path().join("escape.mokuro");
        std::fs::write(
            &bad_mokuro,
            serde_json::json!({
                "pages": [{ "img_path": "../outside.png", "blocks": [] }]
            })
            .to_string(),
        )
        .expect("write bad mokuro");
        let escaped = parse_standalone_mokuro(&bad_mokuro, "u", &EpubStripOptions::default(), false);
        assert!(escaped.is_err());
    }

    #[tokio::test]
    async fn import_uploaded_cbz_and_attach_detach_mokuro_sidecar() {
        let dir = TempDir::new().expect("tmpdir");
        let db = DbHandle::open(dir.path().join("kyaru.db")).expect("db");
        let media_store = MediaAssetStore::new(dir.path().join("media")).expect("media");
        let cover_store = CoverStore::new(dir.path().join("covers")).expect("covers");
        let cache = MangaCache::new();
        let png = tiny_png();
        let cbz = build_cbz(&[("001.png", &png, None), ("002.png", &png, None)]);

        let imported = import_uploaded_manga(
            &db,
            &media_store,
            &cover_store,
            &cache,
            "よつばと! 3.cbz",
            cbz,
            ImportMangaTargetInput::default(),
        )
        .await
        .expect("import cbz");

        assert!(imported.created_work);
        assert!(imported.created_unit);
        assert_eq!(imported.unit.page_count, 2);
        assert!(imported.work.work.cover_blob_sha256.is_some());
        assert!(!imported.manifest.has_mokuro);

        let sidecar = serde_json::json!({
            "title": "よつばと!",
            "volume": "よつばと! 3",
            "pages": [{
                "img_path": "001.png",
                "img_width": 4,
                "img_height": 6,
                "blocks": [{ "box": [0, 0, 4, 6], "vertical": true, "lines": ["スーパーへ行こう"] }]
            }]
        })
        .to_string();

        let attached = attach_unit_uploaded_mokuro(
            &db,
            &media_store,
            &cache,
            &imported.unit.uid,
            "yotsuba_3.mokuro",
            sidecar.into_bytes(),
            "/p",
        )
        .await
        .expect("attach mokuro");
        assert!(attached.has_mokuro);
        assert_eq!(attached.mokuro_source, MangaMokuroSource::Attached);
        assert!(attached.total_chars > 0);

        // Managed .mokuro sidecar must survive orphan pruning while attached
        let uid_check = imported.unit.uid.clone();
        let store_prune = media_store.clone();
        let (mokuro_file, char_count) = db
            .read(move |conn| {
                let _ = store_prune.prune_unreferenced_managed_from_db(conn)?;
                let u = get_unit_by_uid(conn, &uid_check)?;
                Ok((resolve_unit_mokuro_backing_file(&u, &store_prune)?, u.character_count))
            })
            .await
            .expect("check attached");
        let mokuro_file = mokuro_file.expect("mokuro file path");
        assert!(mokuro_file.exists());
        assert!(char_count > 0);

        // Local mokuroAssetUri redacts cleanly for LAN
        let mut fake_unit = imported.unit.clone();
        fake_unit.reader_progress_json = serde_json::json!({
            "schemaVersion": 1,
            "activeSurface": "manga",
            "percentComplete": 0,
            "manga": {
                "currentPage": 1,
                "totalPages": 2,
                "mokuroAssetUri": "/home/alice/manga/vol3.mokuro"
            }
        })
        .to_string();
        crate::media_assets::sanitize_unit_for_lan(&mut fake_unit);
        let parsed = parse_unit_progress(&fake_unit.reader_progress_json);
        assert_eq!(
            parsed.manga.unwrap().mokuro_asset_uri.as_deref(),
            Some("local:///vol3.mokuro")
        );

        // Detach removes sidecar and prunes managed blob
        let detached = detach_unit_mokuro(&db, &media_store, &cache, &imported.unit.uid, "/p")
            .await
            .expect("detach mokuro");
        assert!(!detached.has_mokuro);
        assert_eq!(detached.mokuro_source, MangaMokuroSource::None);
        assert!(!mokuro_file.exists());
    }
}
