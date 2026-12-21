use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::covers::CoverStore;
use crate::db::error::DbError;
use crate::db::models::UnitKind;
use crate::db::priority_writer::DbHandle;
use crate::epub::{clean_epub_title, derive_work_and_unit_from_title, EpubStripOptions};
use crate::manga::{
    import_staged_managed_manga, ImportMangaTargetInput, ImportedMangaResult, MangaCache,
    MAX_MANGA_MOKURO_BYTES,
};
use crate::media_assets::{MediaAssetStore, MAX_MANAGED_UPLOAD_BYTES};
use crate::remote_fetch::{
    fetch_public_bytes, fetch_public_text, fetch_public_to_file, FetchError, FetchMethod,
};

pub const DEFAULT_MOKURO_CATALOG_BASE_URL: &str = "https://mokuro.moe";

fn map_fetch_error(err: FetchError) -> DbError {
    DbError::Validation(err.to_string())
}

/// Normalizes a user-configured Mokuro catalog base URL.
/// Accepts e.g. `https://mokuro.moe`, `https://mokuro.moe/`, `https://mokuro.moe/catalog/`,
/// or a self-hosted WebDAV origin like `https://manga.example.com/root`.
pub fn normalize_catalog_base_url(raw: Option<&str>) -> Result<String, DbError> {
    let trimmed = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MOKURO_CATALOG_BASE_URL);
    let mut parsed = Url::parse(trimmed)
        .map_err(|e| DbError::Validation(format!("Invalid Mokuro catalog URL: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(DbError::Validation(
            "Mokuro catalog URL must use http:// or https://".to_string(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(DbError::Validation(
            "Mokuro catalog URL must not contain embedded credentials".to_string(),
        ));
    }
    parsed.set_query(None);
    parsed.set_fragment(None);

    let mut path = parsed.path().trim_end_matches('/').to_string();
    for suffix in ["/catalog", "/mokuro-reader"] {
        if let Some(stripped) = path.strip_suffix(suffix) {
            path = stripped.trim_end_matches('/').to_string();
        }
    }
    parsed.set_path(&path);
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

fn build_catalog_url(base_url: &str, segments: &[&str]) -> Result<String, DbError> {
    let mut url = Url::parse(base_url)
        .map_err(|e| DbError::Validation(format!("Invalid catalog base URL: {e}")))?;
    {
        let mut segs = url
            .path_segments_mut()
            .map_err(|_| DbError::Validation("Catalog base URL cannot be a base".to_string()))?;
        segs.pop_if_empty();
        for seg in segments {
            segs.push(seg);
        }
    }
    Ok(url.into())
}

fn build_cover_api_url(base_url: &str, cover_path: &str) -> Result<String, DbError> {
    let mut url = Url::parse(&build_catalog_url(base_url, &["catalog", "api", "cover"])?)
        .map_err(|e| DbError::Validation(format!("Invalid cover URL: {e}")))?;
    url.query_pairs_mut().append_pair("path", cover_path);
    Ok(url.into())
}

fn strip_outer_brackets(value: &str) -> String {
    let trimmed = value.trim();
    const PAIRS: &[(char, char)] = &[('(', ')'), ('[', ']'), ('（', '）'), ('【', '】')];
    for &(open, close) in PAIRS {
        if trimmed.starts_with(open) && trimmed.ends_with(close) {
            let inner = &trimmed[open.len_utf8()..trimmed.len() - close.len_utf8()];
            return inner.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn extract_volume_number_label(volume_title: &str) -> String {
    let mut last_num: Option<String> = None;
    let chars: Vec<char> = volume_title.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            let mut seen_dot = false;
            while i < chars.len() {
                if chars[i].is_ascii_digit() {
                    i += 1;
                } else if chars[i] == '.' && !seen_dot && i + 1 < chars.len() && chars[i + 1].is_ascii_digit() {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            let raw: String = chars[start..i].iter().collect();
            let normalized = if raw.contains('.') {
                raw
            } else {
                raw.trim_start_matches('0').to_string()
            };
            last_num = Some(if normalized.is_empty() {
                "0".to_string()
            } else {
                normalized
            });
        } else {
            i += 1;
        }
    }
    last_num.unwrap_or_default()
}

fn percent_decode_utf8(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// =========================================================================
// Wire DTOs from mokuro.moe / WebDAV JSON
// =========================================================================

#[derive(Debug, Deserialize)]
struct RawCatalogDto {
    #[serde(default)]
    series: Vec<RawCatalogSeriesDto>,
}

#[derive(Debug, Deserialize)]
struct RawCatalogSeriesDto {
    series_title: String,
    #[serde(default)]
    external_ids: Option<RawExternalIdsDto>,
    #[serde(default)]
    titles: Option<RawTitlesDto>,
    #[serde(default)]
    synonyms: Vec<String>,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    anilist: Option<RawAnilistMetaDto>,
    #[serde(default)]
    updated_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawAnilistMetaDto {
    #[serde(default)]
    genres: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawExternalIdsDto {
    #[serde(default)]
    anilist: Option<i64>,
    #[serde(default)]
    mal: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RawTitlesDto {
    #[serde(default)]
    native: Option<String>,
    #[serde(default)]
    romaji: Option<String>,
    #[serde(default)]
    english: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawLibraryDto {
    #[serde(default)]
    series: Vec<RawLibrarySeriesDto>,
}

#[derive(Debug, Deserialize)]
struct RawLibrarySeriesDto {
    name: String,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    anilist: Option<RawAnilistMetaDto>,
}

#[derive(Debug, Deserialize)]
struct RawSeriesDetailDto {
    series_title: String,
    #[serde(default)]
    external_ids: Option<RawExternalIdsDto>,
    #[serde(default)]
    titles: Option<RawTitlesDto>,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    volumes: Vec<RawVolumeDto>,
}

#[derive(Debug, Deserialize)]
struct RawVolumeDto {
    volume_title: String,
    #[serde(default)]
    mokuro_modified: Option<i64>,
}

// =========================================================================
// Public IPC / HTTP DTOs
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MokuroCatalogGenreCount {
    pub name: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MokuroCatalogSeries {
    pub series_title: String,
    pub native_title: Option<String>,
    pub romaji_title: Option<String>,
    pub english_title: Option<String>,
    pub synonyms: Vec<String>,
    pub tag: Option<String>,
    pub genres: Vec<String>,
    pub anilist_id: Option<i64>,
    pub mal_id: Option<i64>,
    pub updated_at: Option<String>,
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MokuroCatalogIndex {
    pub base_url: String,
    pub fetched_at_ms: i64,
    pub total_series: usize,
    pub tags: Vec<String>,
    pub genre_counts: Vec<MokuroCatalogGenreCount>,
    pub series: Vec<MokuroCatalogSeries>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MokuroCatalogVolume {
    pub volume_title: String,
    pub number_label: String,
    pub mokuro_modified: Option<i64>,
    pub cbz_url: String,
    pub mokuro_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MokuroCatalogSeriesDetail {
    pub base_url: String,
    pub series_title: String,
    pub display_title: String,
    pub native_title: Option<String>,
    pub romaji_title: Option<String>,
    pub english_title: Option<String>,
    pub tag: Option<String>,
    pub anilist_id: Option<i64>,
    pub mal_id: Option<i64>,
    pub volumes: Vec<MokuroCatalogVolume>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MokuroCatalogUrlResolution {
    #[serde(rename_all = "camelCase")]
    Series {
        base_url: String,
        series_title: String,
    },
    #[serde(rename_all = "camelCase")]
    DirectCbz {
        cbz_url: String,
        mokuro_url: Option<String>,
        file_name: String,
        suggested_work_title: String,
        suggested_number_label: String,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportMokuroCatalogVolumeInput {
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub series_title: Option<String>,
    #[serde(default)]
    pub volume_title: Option<String>,
    pub cbz_url: String,
    #[serde(default)]
    pub mokuro_url: Option<String>,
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
    pub number_label: Option<String>,
    #[serde(default)]
    pub unit_title: Option<String>,
    #[serde(default)]
    pub anilist_id: Option<i64>,
    #[serde(default)]
    pub mal_id: Option<i64>,
}

// =========================================================================
// Core Functions
// =========================================================================

pub async fn fetch_mokuro_catalog(base_url: Option<&str>) -> Result<MokuroCatalogIndex, DbError> {
    let base = normalize_catalog_base_url(base_url)?;
    let catalog_url = build_catalog_url(&base, &["mokuro-reader", "catalog.json"])?;
    let catalog_text = fetch_public_text(&catalog_url, FetchMethod::Get, None, None)
        .await
        .map_err(map_fetch_error)?;
    let raw_catalog: RawCatalogDto = serde_json::from_str(&catalog_text)
        .map_err(|e| DbError::Validation(format!("Invalid catalog.json payload: {e}")))?;

    // Best-effort cover & genre index fetch from /catalog/api/library (may not exist on self-hosted WebDAV mirrors).
    let mut cover_map: HashMap<String, String> = HashMap::new();
    let mut lib_genres_map: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(lib_url) = build_catalog_url(&base, &["catalog", "api", "library"]) {
        if let Ok(lib_text) = fetch_public_text(&lib_url, FetchMethod::Get, None, None).await {
            if let Ok(lib) = serde_json::from_str::<RawLibraryDto>(&lib_text) {
                for item in lib.series {
                    let key = item.name.to_lowercase();
                    if let Some(cover_path) = item.cover.filter(|c| !c.trim().is_empty()) {
                        if let Ok(full_cover) = build_cover_api_url(&base, &cover_path) {
                            cover_map.entry(key.clone()).or_insert(full_cover);
                        }
                    }
                    let mut collected = Vec::new();
                    collected.extend(item.genres);
                    collected.extend(item.tags);
                    if let Some(al) = item.anilist {
                        collected.extend(al.genres);
                    }
                    if !collected.is_empty() {
                        lib_genres_map.entry(key).or_default().extend(collected);
                    }
                }
            }
        }
    }

    let mut distinct_tags = BTreeSet::new();
    let mut genre_tally: HashMap<String, usize> = HashMap::new();
    let mut series = Vec::with_capacity(raw_catalog.series.len());
    for entry in raw_catalog.series {
        let clean_tag = entry
            .tag
            .as_deref()
            .map(strip_outer_brackets)
            .filter(|t| !t.is_empty());
        if let Some(ref t) = clean_tag {
            distinct_tags.insert(t.clone());
        }
        let key = entry.series_title.to_lowercase();
        let cover_url = cover_map.get(&key).cloned();

        let mut merged_genres: BTreeSet<String> = BTreeSet::new();
        for g in entry.genres.into_iter().chain(entry.tags) {
            let trimmed = g.trim();
            if !trimmed.is_empty() {
                merged_genres.insert(trimmed.to_string());
            }
        }
        if let Some(al) = entry.anilist {
            for g in al.genres {
                let trimmed = g.trim();
                if !trimmed.is_empty() {
                    merged_genres.insert(trimmed.to_string());
                }
            }
        }
        if let Some(lib_gs) = lib_genres_map.get(&key) {
            for g in lib_gs {
                let trimmed = g.trim();
                if !trimmed.is_empty() {
                    merged_genres.insert(trimmed.to_string());
                }
            }
        }
        let genres: Vec<String> = merged_genres.into_iter().collect();
        for g in &genres {
            *genre_tally.entry(g.clone()).or_insert(0) += 1;
        }

        series.push(MokuroCatalogSeries {
            series_title: entry.series_title,
            native_title: entry
                .titles
                .as_ref()
                .and_then(|t| t.native.clone())
                .filter(|s| !s.trim().is_empty()),
            romaji_title: entry
                .titles
                .as_ref()
                .and_then(|t| t.romaji.clone())
                .filter(|s| !s.trim().is_empty()),
            english_title: entry
                .titles
                .as_ref()
                .and_then(|t| t.english.clone())
                .filter(|s| !s.trim().is_empty()),
            synonyms: entry.synonyms,
            tag: clean_tag,
            genres,
            anilist_id: entry.external_ids.as_ref().and_then(|e| e.anilist),
            mal_id: entry.external_ids.as_ref().and_then(|e| e.mal),
            updated_at: entry.updated_at,
            cover_url,
        });
    }

    let mut genre_counts: Vec<MokuroCatalogGenreCount> = genre_tally
        .into_iter()
        .map(|(name, count)| MokuroCatalogGenreCount { name, count })
        .collect();
    genre_counts.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));

    Ok(MokuroCatalogIndex {
        base_url: base,
        fetched_at_ms: chrono::Utc::now().timestamp_millis(),
        total_series: series.len(),
        tags: distinct_tags.into_iter().collect(),
        genre_counts,
        series,
    })
}

pub async fn fetch_mokuro_series_detail(
    base_url: Option<&str>,
    series_title: &str,
) -> Result<MokuroCatalogSeriesDetail, DbError> {
    let base = normalize_catalog_base_url(base_url)?;
    let clean_series = series_title.trim();
    if clean_series.is_empty() {
        return Err(DbError::Validation(
            "Series title cannot be empty".to_string(),
        ));
    }

    let detail_url = build_catalog_url(&base, &["mokuro-reader", clean_series, "series.json"])?;
    let detail_text = fetch_public_text(&detail_url, FetchMethod::Get, None, None)
        .await
        .map_err(map_fetch_error)?;
    let raw: RawSeriesDetailDto = serde_json::from_str(&detail_text)
        .map_err(|e| DbError::Validation(format!("Invalid series.json payload: {e}")))?;

    let native_title = raw
        .titles
        .as_ref()
        .and_then(|t| t.native.clone())
        .filter(|s| !s.trim().is_empty());
    let romaji_title = raw
        .titles
        .as_ref()
        .and_then(|t| t.romaji.clone())
        .filter(|s| !s.trim().is_empty());
    let english_title = raw
        .titles
        .as_ref()
        .and_then(|t| t.english.clone())
        .filter(|s| !s.trim().is_empty());
    let display_title = native_title
        .clone()
        .or_else(|| romaji_title.clone())
        .or_else(|| english_title.clone())
        .unwrap_or_else(|| raw.series_title.clone());
    let tag = raw
        .tag
        .as_deref()
        .map(strip_outer_brackets)
        .filter(|t| !t.is_empty());

    let mut volumes = Vec::with_capacity(raw.volumes.len());
    for vol in raw.volumes {
        let cbz_name = format!("{}.cbz", vol.volume_title);
        let mokuro_name = format!("{}.mokuro", vol.volume_title);
        let cbz_url = build_catalog_url(&base, &["mokuro-reader", &raw.series_title, &cbz_name])?;
        let mokuro_url =
            build_catalog_url(&base, &["mokuro-reader", &raw.series_title, &mokuro_name])?;
        let number_label = extract_volume_number_label(&vol.volume_title);
        volumes.push(MokuroCatalogVolume {
            volume_title: vol.volume_title,
            number_label,
            mokuro_modified: vol.mokuro_modified,
            cbz_url,
            mokuro_url,
        });
    }

    Ok(MokuroCatalogSeriesDetail {
        base_url: base,
        series_title: raw.series_title,
        display_title,
        native_title,
        romaji_title,
        english_title,
        tag,
        anilist_id: raw.external_ids.as_ref().and_then(|e| e.anilist),
        mal_id: raw.external_ids.as_ref().and_then(|e| e.mal),
        volumes,
    })
}

/// Resolves a pasted Mokuro catalog URL, `reader.mokuro.app` link, WebDAV series link,
/// or direct `.cbz` URL into either a catalog series lookup or a direct CBZ download target.
pub fn resolve_mokuro_catalog_url(
    raw_url: &str,
    default_base_url: Option<&str>,
) -> Result<MokuroCatalogUrlResolution, DbError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation("URL cannot be empty".to_string()));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| DbError::Validation(format!("Invalid URL: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(DbError::Validation(
            "URL must use http:// or https://".to_string(),
        ));
    }

    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();

    // 1. reader.mokuro.app/#/upload?cbz=<encoded_cbz_url>
    if host == "reader.mokuro.app" {
        let cbz_param = parsed
            .fragment()
            .and_then(|frag| {
                frag.split('?')
                    .nth(1)
                    .and_then(|q| {
                        q.split('&')
                            .find_map(|pair| pair.strip_prefix("cbz="))
                            .map(percent_decode_utf8)
                    })
            })
            .or_else(|| {
                parsed
                    .query_pairs()
                    .find_map(|(k, v)| (k == "cbz").then(|| v.into_owned()))
            })
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                DbError::Validation(
                    "reader.mokuro.app link does not contain a ?cbz= parameter".to_string(),
                )
            })?;
        return resolve_mokuro_catalog_url(&cbz_param, default_base_url);
    }

    let origin = format!(
        "{}://{}{}",
        parsed.scheme(),
        parsed.host_str().unwrap_or_default(),
        parsed
            .port()
            .map(|p| format!(":{p}"))
            .unwrap_or_default()
    );

    // 2. <host>/catalog#<series_title>
    let path_trimmed = parsed.path().trim_end_matches('/');
    if path_trimmed.ends_with("/catalog") {
        if let Some(frag) = parsed.fragment().filter(|f| !f.trim().is_empty()) {
            let decoded = percent_decode_utf8(frag);
            let base_prefix = path_trimmed.strip_suffix("/catalog").unwrap_or("");
            let base_url = format!("{origin}{base_prefix}");
            return Ok(MokuroCatalogUrlResolution::Series {
                base_url,
                series_title: decoded,
            });
        }
        return Err(DbError::Validation(
            "Catalog URL does not specify a series (#SeriesName). Browse the catalog below instead."
                .to_string(),
        ));
    }

    // 3. Direct .cbz / .zip URL
    let segments: Vec<String> = parsed
        .path_segments()
        .map(|it| it.filter(|s| !s.is_empty()).map(percent_decode_utf8).collect())
        .unwrap_or_default();

    if let Some(last) = segments.last() {
        let lower = last.to_ascii_lowercase();
        if lower.ends_with(".cbz") || lower.ends_with(".zip") {
            let mokuro_url = if lower.ends_with(".cbz") {
                let mut m = parsed.clone();
                let new_path = format!("{}.mokuro", &parsed.path()[..parsed.path().len() - 4]);
                m.set_path(&new_path);
                m.set_query(None);
                m.set_fragment(None);
                Some(m.into())
            } else {
                None
            };
            let stem = last
                .rsplit_once('.')
                .map(|(s, _)| s)
                .unwrap_or(last);
            let strip_opts = EpubStripOptions::default();
            let cleaned = clean_epub_title(stem, None, &strip_opts);
            let derived =
                derive_work_and_unit_from_title(&cleaned.cleaned, None, None, last, &strip_opts);
            return Ok(MokuroCatalogUrlResolution::DirectCbz {
                cbz_url: parsed.into(),
                mokuro_url,
                file_name: last.clone(),
                suggested_work_title: derived.suggested_work_title,
                suggested_number_label: derived.suggested_number_label,
            });
        }
    }

    // 4. <host>/.../mokuro-reader/<series_title>[/series.json]
    if let Some(pos) = segments.iter().position(|s| s == "mokuro-reader") {
        if let Some(series_title) = segments.get(pos + 1).filter(|s| *s != "catalog.json") {
            let prefix = if pos == 0 {
                String::new()
            } else {
                format!("/{}", segments[..pos].join("/"))
            };
            let base_url = format!("{origin}{prefix}");
            return Ok(MokuroCatalogUrlResolution::Series {
                base_url,
                series_title: series_title.clone(),
            });
        }
    }

    let _ = default_base_url;
    Err(DbError::Validation(
        "Unsupported URL. Paste a mokuro.moe/catalog#<series> link, reader.mokuro.app link, or direct .cbz URL."
            .to_string(),
    ))
}

pub async fn import_mokuro_catalog_volume(
    db: &DbHandle,
    media_store: &MediaAssetStore,
    cover_store: &CoverStore,
    manga_cache: &MangaCache,
    input: ImportMokuroCatalogVolumeInput,
) -> Result<ImportedMangaResult, DbError> {
    let cbz_url = input.cbz_url.trim().to_string();
    if cbz_url.is_empty() {
        return Err(DbError::Validation("cbzUrl cannot be empty".to_string()));
    }
    let parsed_cbz = Url::parse(&cbz_url)
        .map_err(|e| DbError::Validation(format!("Invalid cbzUrl: {e}")))?;
    let inferred_file_name = parsed_cbz
        .path_segments()
        .and_then(|mut s| s.next_back())
        .map(percent_decode_utf8)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            let base = input
                .volume_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("volume");
            format!("{base}.cbz")
        });
    let file_name = if inferred_file_name.to_ascii_lowercase().ends_with(".cbz")
        || inferred_file_name.to_ascii_lowercase().ends_with(".zip")
    {
        inferred_file_name
    } else {
        format!("{inferred_file_name}.cbz")
    };

    let ext = if file_name.to_ascii_lowercase().ends_with(".zip") {
        "zip"
    } else {
        "cbz"
    };
    let temp_path = media_store.temp_staging_path(ext);

    let dl = fetch_public_to_file(&cbz_url, &temp_path, None, MAX_MANAGED_UPLOAD_BYTES as u64)
        .await
        .map_err(map_fetch_error)?;

    let (managed_uri, sha256, _, _) =
        media_store.commit_staged_file(&file_name, &temp_path, &dl.sha256, dl.size_bytes)?;

    // Best-effort fetch of sibling .mokuro OCR sidecar (falls back cleanly to embedded or image-only if absent).
    let mokuro_sidecar = if let Some(m_url) = input
        .mokuro_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match fetch_public_bytes(m_url, FetchMethod::Get, None, None, MAX_MANGA_MOKURO_BYTES).await
        {
            Ok(bytes) if !bytes.is_empty() => {
                let m_name = input
                    .volume_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|v| format!("{v}.mokuro"))
                    .unwrap_or_else(|| format!("{}.mokuro", file_name.trim_end_matches(".cbz")));
                Some((m_name, bytes))
            }
            _ => None,
        }
    } else {
        None
    };

    let mut extra_data = BTreeMap::new();
    if let Some(series) = input
        .series_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        extra_data.insert("mokuro_catalog_series".to_string(), series.to_string());
    }
    if let Some(al) = input.anilist_id.filter(|&id| id > 0) {
        extra_data.insert("anilist_id".to_string(), al.to_string());
    }
    if let Some(mal) = input.mal_id.filter(|&id| id > 0) {
        extra_data.insert("mal_id".to_string(), mal.to_string());
    }

    let target = ImportMangaTargetInput {
        work_uid: input.work_uid,
        work_title: input.work_title.or(input.series_title),
        work_variant: input.work_variant,
        subcategory: input.subcategory.or_else(|| Some("Manga".to_string())),
        language: input.language.or_else(|| Some("Japanese".to_string())),
        unit_kind: Some(UnitKind::Volume),
        number_label: input.number_label.or_else(|| {
            input
                .volume_title
                .as_deref()
                .map(extract_volume_number_label)
                .filter(|s| !s.is_empty())
        }),
        unit_title: input.unit_title.or(input.volume_title),
        sort_index: None,
        extra_data: if extra_data.is_empty() {
            None
        } else {
            Some(extra_data)
        },
    };

    import_staged_managed_manga(
        db,
        media_store,
        cover_store,
        manga_cache,
        &file_name,
        managed_uri,
        sha256,
        mokuro_sidecar,
        target,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::routing::get;
    use axum::Router;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;

    #[test]
    fn normalize_base_url_strips_catalog_and_trailing_slashes() {
        assert_eq!(
            normalize_catalog_base_url(None).unwrap(),
            "https://mokuro.moe"
        );
        assert_eq!(
            normalize_catalog_base_url(Some("https://mokuro.moe/catalog/")).unwrap(),
            "https://mokuro.moe"
        );
        assert_eq!(
            normalize_catalog_base_url(Some("https://mirror.example.org/jp/mokuro-reader/"))
                .unwrap(),
            "https://mirror.example.org/jp"
        );
        assert!(normalize_catalog_base_url(Some("file:///etc/passwd")).is_err());
        assert!(normalize_catalog_base_url(Some("https://user:pass@mokuro.moe")).is_err());
    }

    #[test]
    fn resolve_url_handles_catalog_reader_webdav_and_direct_cbz() {
        let r1 = resolve_mokuro_catalog_url(
            "https://mokuro.moe/catalog#%E3%82%88%E3%81%A4%E3%81%B0%E3%81%A8!",
            None,
        )
        .unwrap();
        assert_eq!(
            r1,
            MokuroCatalogUrlResolution::Series {
                base_url: "https://mokuro.moe".to_string(),
                series_title: "よつばと!".to_string(),
            }
        );

        let r2 = resolve_mokuro_catalog_url(
            "https://reader.mokuro.app/#/upload?cbz=https%3A%2F%2Fmokuro.moe%2Fmokuro-reader%2FYotsuba%2FYotsuba%252001.cbz",
            None,
        )
        .unwrap();
        assert_eq!(
            r2,
            MokuroCatalogUrlResolution::DirectCbz {
                cbz_url: "https://mokuro.moe/mokuro-reader/Yotsuba/Yotsuba%2001.cbz".to_string(),
                mokuro_url: Some(
                    "https://mokuro.moe/mokuro-reader/Yotsuba/Yotsuba%2001.mokuro".to_string()
                ),
                file_name: "Yotsuba 01.cbz".to_string(),
                suggested_work_title: "Yotsuba".to_string(),
                suggested_number_label: "1".to_string(),
            }
        );

        let r3 = resolve_mokuro_catalog_url(
            "https://custom.host/manga/mokuro-reader/Frieren/series.json",
            None,
        )
        .unwrap();
        assert_eq!(
            r3,
            MokuroCatalogUrlResolution::Series {
                base_url: "https://custom.host/manga".to_string(),
                series_title: "Frieren".to_string(),
            }
        );
    }

    #[tokio::test]
    async fn streaming_download_commits_staged_cbz_and_imports_with_mokuro() {
        // Build a minimal valid 1-page CBZ + matching .mokuro payload.
        let mut png_bytes = Vec::new();
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .unwrap();

        let mut cbz_buf = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut cbz_buf));
            zw.start_file("001.png", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(&png_bytes).unwrap();
            zw.finish().unwrap();
        }
        let mokuro_json = serde_json::json!({
            "version": "0.2.0",
            "title": "よつばと!",
            "volume": "よつばと! 01",
            "pages": [{
                "version": "0.2.0",
                "img_width": 4,
                "img_height": 4,
                "img_path": "001.png",
                "blocks": [{
                    "box": [0, 0, 4, 4],
                    "vertical": true,
                    "font_size": 16,
                    "lines": ["おはよう！"]
                }]
            }]
        })
        .to_string();

        let cbz_clone = cbz_buf.clone();
        let app = Router::new().route(
            "/vol1.cbz",
            get(move || {
                let bytes = cbz_clone.clone();
                async move { (StatusCode::OK, bytes) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let media_store = MediaAssetStore::new(dir.path().join("media")).unwrap();
        let cover_store = CoverStore::new(dir.path().join("covers")).unwrap();
        let manga_cache = MangaCache::new();

        let temp_path = media_store.temp_staging_path("cbz");
        let dl = crate::remote_fetch::fetch_to_file_allow_local_for_test(
            &format!("http://{addr}/vol1.cbz"),
            &temp_path,
            None,
            MAX_MANAGED_UPLOAD_BYTES as u64,
        )
        .await
        .unwrap();
        assert_eq!(dl.size_bytes, cbz_buf.len() as u64);

        let (managed_uri, sha256, _, _) = media_store
            .commit_staged_file("Yotsuba 01.cbz", &temp_path, &dl.sha256, dl.size_bytes)
            .unwrap();

        let mut extra = BTreeMap::new();
        extra.insert("anilist_id".to_string(), "30104".to_string());
        let imported = import_staged_managed_manga(
            &db,
            &media_store,
            &cover_store,
            &manga_cache,
            "Yotsuba 01.cbz",
            managed_uri,
            sha256,
            Some(("Yotsuba 01.mokuro".to_string(), mokuro_json.into_bytes())),
            ImportMangaTargetInput {
                work_title: Some("よつばと!".to_string()),
                work_variant: Some("HD Scan".to_string()),
                subcategory: Some("Manga".to_string()),
                number_label: Some("1".to_string()),
                unit_title: Some("よつばと! 01".to_string()),
                extra_data: Some(extra),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert!(imported.created_work);
        assert!(imported.created_unit);
        assert_eq!(imported.work.work.title, "よつばと!");
        assert_eq!(imported.work.work.variant, "HD Scan");
        assert_eq!(
            imported.work.work.extra_data.get("anilist_id").map(String::as_str),
            Some("30104")
        );
        assert!(imported.manifest.has_mokuro);
        assert_eq!(imported.manifest.total_chars, 5); // "おはよう！" (Hoshi non-whitespace count)
        server.abort();
    }
}
