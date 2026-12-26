pub mod epub_builder;
pub mod providers;
pub mod sanitize;
pub mod webview_fetch;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::covers::CoverStore;
use crate::db::library::get_work_detail;
use crate::db::models::{MediaCategory, UnitKind};
use crate::db::{DbError, DbHandle, DbPriority};
use crate::epub::{count_hoshi_chars_in_html, EpubCache, ImportEpubTargetInput};
use crate::media_assets::{bind_unit_managed_conn, MediaAssetStore};
use crate::remote_fetch::{self, FetchError, FetchMethod, MAX_BINARY_BYTES};
use crate::webnovel::epub_builder::{
    build_webnovel_epub, EpubBuildInput, EpubChapterInput, EpubImageAsset,
};
use crate::webnovel::providers::{
    is_cloudflare_challenge, parse_hameln_chapter, parse_hameln_toc, parse_narou_api_response,
    parse_narou_chapter, parse_narou_toc_page, parse_webnovel_url, ParsedNovelToc,
    ParsedWebnovelUrl, WebnovelChapterEntry, WebnovelProvider,
};
use crate::webnovel::sanitize::sanitize_html_to_xhtml;
use crate::webnovel::webview_fetch::WebviewFetchSession;

const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const MAX_NAROU_TOC_PAGES: u32 = 80;
const MAX_CHAPTER_IMAGES_PER_NOVEL: usize = 200;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

// Canonical `works.extra_data` tracking keys (zero DB schema migration).
pub const EXTRA_KEY_PROVIDER: &str = "webnovel_provider";
pub const EXTRA_KEY_ID: &str = "webnovel_id";
pub const EXTRA_KEY_URL: &str = "webnovel_url";
pub const EXTRA_KEY_CHAPTERS_COUNT: &str = "webnovel_chapters_count";
pub const EXTRA_KEY_INCLUDE_NOTES: &str = "webnovel_include_notes";
pub const EXTRA_KEY_LAST_UPDATED_AT: &str = "webnovel_last_updated_at";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebnovelInspectResult {
    pub provider: WebnovelProvider,
    pub novel_id: String,
    pub canonical_url: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub chapter_count: u32,
    pub status: Option<String>,
    pub is_short_story: bool,
    pub chapters: Vec<WebnovelChapterEntry>,
    pub matched_work_uid: Option<String>,
    pub matched_work_title: Option<String>,
    pub existing_chapter_count: Option<u32>,
    pub existing_include_notes: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebnovelDownloadRequest {
    pub url: String,
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub work_title: Option<String>,
    #[serde(default)]
    pub subcategory: Option<String>,
    #[serde(default = "default_include_notes")]
    pub include_notes: bool,
}

fn default_include_notes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebnovelProgressEvent {
    pub job_id: String,
    pub stage: String, // "inspecting" | "awaiting_verification" | "downloading" | "building" | "importing" | "completed" | "failed" | "cancelled"
    pub current: u32,
    pub total: u32,
    pub chapter_title: Option<String>,
    pub message: Option<String>,
    pub work_uid: Option<String>,
    pub unit_uid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebnovelDownloadResult {
    pub job_id: String,
    pub work_uid: String,
    pub unit_uid: String,
    pub title: String,
    pub chapters_downloaded: u32,
    pub total_chapters: u32,
    pub new_chapters_added: u32,
    pub created_work: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebnovelCheckUpdateResult {
    pub work_uid: String,
    pub provider: WebnovelProvider,
    pub novel_id: String,
    pub canonical_url: String,
    pub local_chapters: u32,
    pub remote_chapters: u32,
    pub new_chapters_count: u32,
    pub latest_chapter_title: Option<String>,
    pub include_notes: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebnovelUpdateRequest {
    pub work_uid: String,
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub include_notes: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedChapterDisk {
    chapter_number: u32,
    title: String,
    arc: Option<String>,
    source_url: String,
    preface_html: Option<String>,
    body_html: String,
    afterword_html: Option<String>,
}

#[derive(Clone)]
pub struct WebnovelController {
    cache_root: PathBuf,
    db: DbHandle,
    media_assets: MediaAssetStore,
    covers: CoverStore,
    epub_cache: EpubCache,
    progress_tx: broadcast::Sender<WebnovelProgressEvent>,
    cancel_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    #[cfg(desktop)]
    app_handle: Arc<Mutex<Option<tauri::AppHandle>>>,
}

impl WebnovelController {
    pub fn new(
        app_data_dir: PathBuf,
        db: DbHandle,
        media_assets: MediaAssetStore,
        covers: CoverStore,
        epub_cache: EpubCache,
    ) -> Self {
        let cache_root = app_data_dir.join("webnovel_cache");
        let _ = std::fs::create_dir_all(&cache_root);
        let (progress_tx, _) = broadcast::channel(256);
        Self {
            cache_root,
            db,
            media_assets,
            covers,
            epub_cache,
            progress_tx,
            cancel_flags: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(desktop)]
            app_handle: Arc::new(Mutex::new(None)),
        }
    }

    #[cfg(desktop)]
    pub fn set_app_handle(&self, handle: tauri::AppHandle) {
        if let Ok(mut guard) = self.app_handle.lock() {
            *guard = Some(handle);
        }
    }

    pub fn subscribe_progress(&self) -> broadcast::Receiver<WebnovelProgressEvent> {
        self.progress_tx.subscribe()
    }

    pub fn cancel_job(&self, job_id: &str) -> bool {
        if let Ok(guard) = self.cancel_flags.lock() {
            if let Some(flag) = guard.get(job_id) {
                flag.store(true, Ordering::SeqCst);
                return true;
            }
        }
        false
    }

    fn register_job(&self, job_id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.cancel_flags.lock() {
            guard.insert(job_id.to_string(), Arc::clone(&flag));
        }
        flag
    }

    fn unregister_job(&self, job_id: &str) {
        if let Ok(mut guard) = self.cancel_flags.lock() {
            guard.remove(job_id);
        }
    }

    fn emit_progress(&self, ev: WebnovelProgressEvent) {
        let _ = self.progress_tx.send(ev);
    }

    fn novel_cache_dir(&self, provider: WebnovelProvider, novel_id: &str) -> Result<PathBuf, DbError> {
        // Defense-in-depth: novel_id has already been strictly validated by parse_webnovel_url
        // (digits for Hameln, lowercase alphanumeric starting with 'n' for Narou).
        if novel_id.is_empty()
            || !novel_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric())
        {
            return Err(DbError::Validation("Invalid web novel identifier".to_string()));
        }
        let dir = self
            .cache_root
            .join(format!("{}_{}", provider.as_str(), novel_id));
        std::fs::create_dir_all(dir.join("chapters"))?;
        std::fs::create_dir_all(dir.join("images"))?;
        Ok(dir)
    }

    fn build_request_headers(&self, provider: WebnovelProvider) -> HashMap<String, String> {
        let mut headers = HashMap::new();
        headers.insert("User-Agent".to_string(), DEFAULT_USER_AGENT.to_string());
        headers.insert(
            "Accept".to_string(),
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8".to_string(),
        );
        headers.insert("Accept-Language".to_string(), "ja,en-US;q=0.7,en;q=0.3".to_string());
        if let Some(cookie) = provider.r18_cookie_header() {
            headers.insert("Cookie".to_string(), cookie.to_string());
        }
        headers
    }

    async fn open_webview_session(
        &self,
        provider: WebnovelProvider,
        start_url: &str,
        job_id: Option<&str>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<WebviewFetchSession, String> {
        if let Some(jid) = job_id {
            self.emit_progress(WebnovelProgressEvent {
                job_id: jid.to_string(),
                stage: "awaiting_verification".to_string(),
                current: 0,
                total: 0,
                chapter_title: None,
                message: Some(
                    "Complete the site check in the verification window to continue.".to_string(),
                ),
                work_uid: None,
                unit_uid: None,
            });
        }
        #[cfg(desktop)]
        {
            let handle = self
                .app_handle
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .ok_or_else(|| {
                    "This site requires interactive browser verification, which is only available in the Kyaru desktop app."
                        .to_string()
                })?;
            WebviewFetchSession::open(&handle, provider, start_url, cancel).await
        }
        #[cfg(not(desktop))]
        {
            WebviewFetchSession::open(provider, start_url, cancel).await
        }
    }

    /// Fetches an HTML page using direct DNS-pinned HTTP first, falling back seamlessly
    /// to an authenticated desktop WebView session if Cloudflare blocks the request.
    async fn fetch_html_with_fallback(
        &self,
        provider: WebnovelProvider,
        url: &str,
        webview: &mut Option<WebviewFetchSession>,
        job_id: Option<&str>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<String, DbError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(DbError::Validation("Download cancelled.".to_string()));
        }

        // Reuse an already-verified WebView session if one is active for this job.
        if let Some(session) = webview.as_ref() {
            return session
                .fetch_text(url, cancel)
                .await
                .map_err(DbError::Validation);
        }

        let headers = self.build_request_headers(provider);
        let mut last_err: Option<String> = None;

        for attempt in 0..3u32 {
            if cancel.load(Ordering::SeqCst) {
                return Err(DbError::Validation("Download cancelled.".to_string()));
            }
            match remote_fetch::fetch_public_text(
                url,
                FetchMethod::Get,
                None,
                Some(headers.clone()),
            )
            .await
            {
                Ok(body) => {
                    if is_cloudflare_challenge(200, &body) {
                        let session = self
                            .open_webview_session(provider, url, job_id, cancel)
                            .await
                            .map_err(DbError::Validation)?;
                        let html = session
                            .fetch_text(url, cancel)
                            .await
                            .map_err(DbError::Validation)?;
                        *webview = Some(session);
                        return Ok(html);
                    }
                    return Ok(body);
                }
                Err(FetchError::HttpStatus {
                    status,
                    body_preview,
                }) => {
                    if is_cloudflare_challenge(status, &body_preview) || status == 403 {
                        let session = self
                            .open_webview_session(provider, url, job_id, cancel)
                            .await
                            .map_err(DbError::Validation)?;
                        let html = session
                            .fetch_text(url, cancel)
                            .await
                            .map_err(DbError::Validation)?;
                        *webview = Some(session);
                        return Ok(html);
                    }
                    if status == 429 || status == 503 {
                        let wait_ms = 2000u64 * (1u64 << attempt);
                        tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                        last_err = Some(format!(
                            "Site temporarily rate-limited requests (HTTP {status})."
                        ));
                        continue;
                    }
                    return Err(DbError::Validation(format!(
                        "Site returned HTTP {status} for {url}."
                    )));
                }
                Err(e) => {
                    last_err = Some(e.to_string());
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(1200 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }

        Err(DbError::Validation(
            last_err.unwrap_or_else(|| format!("Failed to fetch {url}")),
        ))
    }

    async fn fetch_toc(
        &self,
        parsed: &ParsedWebnovelUrl,
        webview: &mut Option<WebviewFetchSession>,
        job_id: Option<&str>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<ParsedNovelToc, DbError> {
        match parsed.provider {
            WebnovelProvider::Hameln => {
                let html = self
                    .fetch_html_with_fallback(
                        parsed.provider,
                        &parsed.canonical_url,
                        webview,
                        job_id,
                        cancel,
                    )
                    .await?;
                parse_hameln_toc(&parsed.novel_id, &html).map_err(DbError::Validation)
            }
            WebnovelProvider::Narou | WebnovelProvider::Narou18 => {
                self.fetch_narou_toc(parsed, webview, job_id, cancel).await
            }
        }
    }

    async fn fetch_narou_toc(
        &self,
        parsed: &ParsedWebnovelUrl,
        webview: &mut Option<WebviewFetchSession>,
        job_id: Option<&str>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<ParsedNovelToc, DbError> {
        let api_endpoint = match parsed.provider {
            WebnovelProvider::Narou => format!(
                "https://api.syosetu.com/novelapi/api/?out=json&of=t-w-s-ga-nt-e&ncode={}",
                parsed.novel_id
            ),
            WebnovelProvider::Narou18 => format!(
                "https://api.syosetu.com/novel18api/api/?out=json&of=t-w-s-ga-nt-e&ncode={}",
                parsed.novel_id
            ),
            WebnovelProvider::Hameln => unreachable!(),
        };

        let api_headers = self.build_request_headers(parsed.provider);
        let api_meta = match remote_fetch::fetch_public_text(
            &api_endpoint,
            FetchMethod::Get,
            None,
            Some(api_headers),
        )
        .await
        {
            Ok(body) => parse_narou_api_response(&body).ok(),
            _ => None,
        };

        if let Some(ref meta) = api_meta {
            if meta.is_short_story {
                return Ok(ParsedNovelToc {
                    title: meta.title.clone(),
                    author: meta.author.clone(),
                    description: meta.description.clone(),
                    status: meta.status.clone(),
                    chapters: vec![WebnovelChapterEntry {
                        number: 1,
                        title: meta.title.clone(),
                        url: parsed.canonical_url.clone(),
                        arc: None,
                        updated_at: None,
                    }],
                    is_short_story: true,
                });
            }
        }

        // Fetch TOC page 1 (and subsequent pages if paginated)
        let page1_html = self
            .fetch_html_with_fallback(
                parsed.provider,
                &parsed.canonical_url,
                webview,
                job_id,
                cancel,
            )
            .await?;
        let first_page = parse_narou_toc_page(parsed.provider, &parsed.novel_id, &page1_html);

        let mut chapters = first_page.chapters.clone();
        let mut seen_nums: std::collections::HashSet<u32> =
            chapters.iter().map(|c| c.number).collect();

        // Check if this is actually a short story when API wasn't available
        if chapters.is_empty() && parse_narou_chapter(&page1_html).is_ok() {
            let title = api_meta
                .as_ref()
                .map(|m| m.title.clone())
                .or(first_page.title.clone())
                .unwrap_or_else(|| parsed.novel_id.clone());
            return Ok(ParsedNovelToc {
                title: title.clone(),
                author: api_meta
                    .as_ref()
                    .map(|m| m.author.clone())
                    .or(first_page.author)
                    .unwrap_or_default(),
                description: api_meta
                    .as_ref()
                    .map(|m| m.description.clone())
                    .or(first_page.description)
                    .unwrap_or_default(),
                status: api_meta
                    .as_ref()
                    .and_then(|m| m.status.clone())
                    .or_else(|| Some("Completed".to_string())),
                chapters: vec![WebnovelChapterEntry {
                    number: 1,
                    title,
                    url: parsed.canonical_url.clone(),
                    arc: None,
                    updated_at: None,
                }],
                is_short_story: true,
            });
        }

        let mut max_page = first_page.max_page.min(MAX_NAROU_TOC_PAGES);
        let mut page_num: u32 = 2;
        while page_num <= max_page {
            if cancel.load(Ordering::SeqCst) {
                return Err(DbError::Validation("Download cancelled.".to_string()));
            }
            tokio::time::sleep(Duration::from_millis(550)).await;
            let page_url = format!("{}?p={page_num}", parsed.canonical_url);
            let html = self
                .fetch_html_with_fallback(parsed.provider, &page_url, webview, job_id, cancel)
                .await?;
            let parsed_page = parse_narou_toc_page(parsed.provider, &parsed.novel_id, &html);
            if parsed_page.chapters.is_empty() {
                break;
            }
            for ch in parsed_page.chapters {
                if seen_nums.insert(ch.number) {
                    chapters.push(ch);
                }
            }
            max_page = max_page.max(parsed_page.max_page).min(MAX_NAROU_TOC_PAGES);
            page_num += 1;
        }

        chapters.sort_by_key(|c| c.number);

        // If HTML TOC yielded nothing (e.g. layout change) but API gave total_chapters, synthesize sequential URLs.
        if chapters.is_empty() {
            if let Some(ref meta) = api_meta {
                if meta.total_chapters > 0 {
                    for n in 1..=meta.total_chapters {
                        chapters.push(WebnovelChapterEntry {
                            number: n,
                            title: format!("第{n}話"),
                            url: format!("{}{n}/", parsed.canonical_url),
                            arc: None,
                            updated_at: None,
                        });
                    }
                }
            }
        }

        if chapters.is_empty() {
            return Err(DbError::Validation(
                "Could not find any chapters on this Narou page.".to_string(),
            ));
        }

        let title = api_meta
            .as_ref()
            .map(|m| m.title.clone())
            .or(first_page.title)
            .unwrap_or_else(|| parsed.novel_id.clone());
        let author = api_meta
            .as_ref()
            .map(|m| m.author.clone())
            .or(first_page.author)
            .unwrap_or_default();
        let description = api_meta
            .as_ref()
            .map(|m| m.description.clone())
            .or(first_page.description)
            .unwrap_or_default();
        let status = api_meta.and_then(|m| m.status);

        Ok(ParsedNovelToc {
            title,
            author,
            description,
            status,
            chapters,
            is_short_story: false,
        })
    }

    async fn find_matching_work(
        &self,
        parsed: &ParsedWebnovelUrl,
        title: &str,
    ) -> Result<Option<(String, String, Option<u32>, Option<bool>)>, DbError> {
        let canonical = parsed.canonical_url.clone();
        let provider_str = parsed.provider.as_str().to_string();
        let novel_id = parsed.novel_id.clone();
        let norm_title = title.trim().to_lowercase();

        self.db
            .read(move |conn| {
                let mut stmt = conn.prepare_cached(
                    "SELECT uid, title, category, extra_data FROM works WHERE status = 'Active'",
                )?;
                let rows: Vec<(String, String, String, BTreeMap<String, String>)> = stmt
                    .query_map([], |row| {
                        let uid: String = row.get(0)?;
                        let title: String = row.get(1)?;
                        let category: String = row.get(2)?;
                        let extra_json: String = row.get(3)?;
                        let extra: BTreeMap<String, String> =
                            serde_json::from_str(&extra_json).unwrap_or_default();
                        Ok((uid, title, category, extra))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;

                // 1. Exact match by webnovel_url or (webnovel_provider + webnovel_id)
                for (uid, w_title, _, extra_data) in &rows {
                    let url_match = extra_data
                        .get(EXTRA_KEY_URL)
                        .map(|u| u.trim() == canonical)
                        .unwrap_or(false);
                    let id_match = extra_data.get(EXTRA_KEY_PROVIDER).map(String::as_str)
                        == Some(provider_str.as_str())
                        && extra_data.get(EXTRA_KEY_ID).map(String::as_str)
                            == Some(novel_id.as_str());
                    if url_match || id_match {
                        let existing_ch = extra_data
                            .get(EXTRA_KEY_CHAPTERS_COUNT)
                            .and_then(|v| v.trim().parse::<u32>().ok());
                        let existing_notes = extra_data
                            .get(EXTRA_KEY_INCLUDE_NOTES)
                            .map(|v| v.trim() != "false");
                        return Ok(Some((
                            uid.clone(),
                            w_title.clone(),
                            existing_ch,
                            existing_notes,
                        )));
                    }
                }
                // 2. Soft fallback match by identical Reading title
                for (uid, w_title, category, extra_data) in &rows {
                    if category == MediaCategory::Reading.as_str()
                        && !norm_title.is_empty()
                        && w_title.trim().to_lowercase() == norm_title
                    {
                        let existing_ch = extra_data
                            .get(EXTRA_KEY_CHAPTERS_COUNT)
                            .and_then(|v| v.trim().parse::<u32>().ok());
                        let existing_notes = extra_data
                            .get(EXTRA_KEY_INCLUDE_NOTES)
                            .map(|v| v.trim() != "false");
                        return Ok(Some((
                            uid.clone(),
                            w_title.clone(),
                            existing_ch,
                            existing_notes,
                        )));
                    }
                }
                Ok(None)
            })
            .await
    }

    pub async fn inspect_url(&self, raw_url: &str) -> Result<WebnovelInspectResult, DbError> {
        let parsed = parse_webnovel_url(raw_url).map_err(DbError::Validation)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let mut webview: Option<WebviewFetchSession> = None;

        let toc = self.fetch_toc(&parsed, &mut webview, None, &cancel).await?;
        let matched = self.find_matching_work(&parsed, &toc.title).await?;
        let (matched_work_uid, matched_work_title, existing_chapter_count, existing_include_notes) =
            match matched {
                Some((uid, title, ch_count, inc_notes)) => {
                    (Some(uid), Some(title), ch_count, inc_notes)
                }
                None => (None, None, None, None),
            };

        Ok(WebnovelInspectResult {
            provider: parsed.provider,
            novel_id: parsed.novel_id,
            canonical_url: parsed.canonical_url,
            title: toc.title,
            author: toc.author,
            description: toc.description,
            chapter_count: toc.chapters.len() as u32,
            status: toc.status,
            is_short_story: toc.is_short_story,
            chapters: toc.chapters,
            matched_work_uid,
            matched_work_title,
            existing_chapter_count,
            existing_include_notes,
        })
    }

    pub async fn download_and_import(
        &self,
        req: WebnovelDownloadRequest,
    ) -> Result<WebnovelDownloadResult, DbError> {
        let job_id = req
            .job_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let cancel = self.register_job(&job_id);
        let result = self
            .run_download_job(&job_id, req, &cancel)
            .await;
        self.unregister_job(&job_id);

        if let Err(ref err) = result {
            let stage = if cancel.load(Ordering::SeqCst) {
                "cancelled"
            } else {
                "failed"
            };
            self.emit_progress(WebnovelProgressEvent {
                job_id: job_id.clone(),
                stage: stage.to_string(),
                current: 0,
                total: 0,
                chapter_title: None,
                message: Some(err.to_string()),
                work_uid: None,
                unit_uid: None,
            });
        }
        result
    }

    async fn run_download_job(
        &self,
        job_id: &str,
        req: WebnovelDownloadRequest,
        cancel: &Arc<AtomicBool>,
    ) -> Result<WebnovelDownloadResult, DbError> {
        let parsed = parse_webnovel_url(&req.url).map_err(DbError::Validation)?;
        let cache_dir = self.novel_cache_dir(parsed.provider, &parsed.novel_id)?;
        let mut webview: Option<WebviewFetchSession> = None;

        self.emit_progress(WebnovelProgressEvent {
            job_id: job_id.to_string(),
            stage: "inspecting".to_string(),
            current: 0,
            total: 0,
            chapter_title: None,
            message: Some("Fetching table of contents…".to_string()),
            work_uid: req.work_uid.clone(),
            unit_uid: None,
        });

        let toc = self
            .fetch_toc(&parsed, &mut webview, Some(job_id), cancel)
            .await?;

        let total_chapters = toc.chapters.len() as u32;
        let mut downloaded_chapters: Vec<EpubChapterInput> = Vec::with_capacity(toc.chapters.len());
        let mut fetched_from_network: u32 = 0;

        for (idx, entry) in toc.chapters.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                return Err(DbError::Validation("Download cancelled.".to_string()));
            }
            let current = (idx + 1) as u32;
            let ch_cache_path = cache_dir
                .join("chapters")
                .join(format!("{:05}.json", entry.number));

            if let Ok(raw_cached) = std::fs::read_to_string(&ch_cache_path) {
                if let Ok(cached) = serde_json::from_str::<CachedChapterDisk>(&raw_cached) {
                    downloaded_chapters.push(EpubChapterInput {
                        chapter_number: cached.chapter_number,
                        title: if entry.title.trim().is_empty() {
                            cached.title
                        } else {
                            entry.title.clone()
                        },
                        arc: entry.arc.clone().or(cached.arc),
                        source_url: entry.url.clone(),
                        preface_html: cached.preface_html,
                        body_html: cached.body_html,
                        afterword_html: cached.afterword_html,
                    });
                    if current % 10 == 0 || current == total_chapters {
                        self.emit_progress(WebnovelProgressEvent {
                            job_id: job_id.to_string(),
                            stage: "downloading".to_string(),
                            current,
                            total: total_chapters,
                            chapter_title: Some(entry.title.clone()),
                            message: Some("Loaded from local cache".to_string()),
                            work_uid: req.work_uid.clone(),
                            unit_uid: None,
                        });
                    }
                    continue;
                }
            }

            // Polite sequential throttling (750–1250ms with deterministic jitter)
            if fetched_from_network > 0 {
                let jitter_ms = ((entry.number as u64 * 173) % 500) + 750;
                tokio::time::sleep(Duration::from_millis(jitter_ms)).await;
            }

            self.emit_progress(WebnovelProgressEvent {
                job_id: job_id.to_string(),
                stage: "downloading".to_string(),
                current,
                total: total_chapters,
                chapter_title: Some(entry.title.clone()),
                message: None,
                work_uid: req.work_uid.clone(),
                unit_uid: None,
            });

            let html = self
                .fetch_html_with_fallback(
                    parsed.provider,
                    &entry.url,
                    &mut webview,
                    Some(job_id),
                    cancel,
                )
                .await?;
            fetched_from_network += 1;

            let ch_parsed = match parsed.provider {
                WebnovelProvider::Hameln => parse_hameln_chapter(&html),
                WebnovelProvider::Narou | WebnovelProvider::Narou18 => parse_narou_chapter(&html),
            }
            .map_err(DbError::Validation)?;

            let final_ch_title = if !entry.title.trim().is_empty() {
                entry.title.clone()
            } else {
                ch_parsed
                    .title
                    .clone()
                    .unwrap_or_else(|| format!("第{}話", entry.number))
            };

            let disk_rec = CachedChapterDisk {
                chapter_number: entry.number,
                title: final_ch_title.clone(),
                arc: entry.arc.clone(),
                source_url: entry.url.clone(),
                preface_html: ch_parsed.preface_html.clone(),
                body_html: ch_parsed.body_html.clone(),
                afterword_html: ch_parsed.afterword_html.clone(),
            };
            if let Ok(json_str) = serde_json::to_string(&disk_rec) {
                let tmp = cache_dir
                    .join("chapters")
                    .join(format!(".tmp-{:05}-{}.json", entry.number, Uuid::new_v4()));
                if std::fs::write(&tmp, json_str).is_ok() {
                    let _ = std::fs::rename(&tmp, &ch_cache_path);
                }
            }

            downloaded_chapters.push(EpubChapterInput {
                chapter_number: entry.number,
                title: final_ch_title,
                arc: entry.arc.clone(),
                source_url: entry.url.clone(),
                preface_html: ch_parsed.preface_html,
                body_html: ch_parsed.body_html,
                afterword_html: ch_parsed.afterword_html,
            });
        }

        // Release verification window as soon as HTML fetches finish
        drop(webview);

        // Extract and download inline illustrations via DNS-pinned remote_fetch
        self.emit_progress(WebnovelProgressEvent {
            job_id: job_id.to_string(),
            stage: "building".to_string(),
            current: total_chapters,
            total: total_chapters,
            chapter_title: None,
            message: Some("Bundling chapters and illustrations into EPUB…".to_string()),
            work_uid: req.work_uid.clone(),
            unit_uid: None,
        });

        let (image_url_to_href, images) = self
            .collect_chapter_images(
                &cache_dir,
                parsed.provider,
                &downloaded_chapters,
                req.include_notes,
                cancel,
            )
            .await;

        let final_title = req
            .work_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| toc.title.clone());
        let final_subcategory = req
            .subcategory
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| "Web Novel".to_string());

        let build_input = EpubBuildInput {
            identifier: format!("urn:kyaru:webnovel:{}:{}", parsed.provider.as_str(), parsed.novel_id),
            title: final_title.clone(),
            author: toc.author.clone(),
            description: toc.description.clone(),
            source_url: parsed.canonical_url.clone(),
            language: "ja".to_string(),
            include_notes: req.include_notes,
            chapters: downloaded_chapters,
            image_url_to_href,
            images,
        };

        let epub_bytes = tokio::task::spawn_blocking(move || build_webnovel_epub(&build_input))
            .await
            .map_err(|e| DbError::Validation(format!("EPUB builder join error: {e}")))?
            .map_err(DbError::Validation)?;

        self.emit_progress(WebnovelProgressEvent {
            job_id: job_id.to_string(),
            stage: "importing".to_string(),
            current: total_chapters,
            total: total_chapters,
            chapter_title: None,
            message: Some("Saving to Kyaru library…".to_string()),
            work_uid: req.work_uid.clone(),
            unit_uid: None,
        });

        // Resolve existing target work (either explicit work_uid or matched by webnovel_url/id)
        let explicit_work_uid = req
            .work_uid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let target_work_uid = if explicit_work_uid.is_some() {
            explicit_work_uid
        } else {
            self.find_matching_work(&parsed, &final_title)
                .await?
                .map(|(uid, _, _, _)| uid)
        };

        let file_name = format!("{}_{}.epub", parsed.provider.as_str(), parsed.novel_id);

        // If target work already exists and already has a bound EPUB unit, update in-place
        // so `reader_progress_json` and bookmarks stay 100% intact.
        let existing_unit_info = if let Some(ref wuid) = target_work_uid {
            let wuid_owned = wuid.clone();
            self.db
                .read(move |conn| {
                    let detail = get_work_detail(conn, &wuid_owned)?;
                    let prev_chapters = detail
                        .work
                        .extra_data
                        .get(EXTRA_KEY_CHAPTERS_COUNT)
                        .and_then(|v| v.trim().parse::<u32>().ok())
                        .unwrap_or(0);
                    let existing_unit = detail
                        .units
                        .iter()
                        .find(|u| u.media_asset_uri.is_some())
                        .or_else(|| detail.units.first())
                        .cloned();
                    Ok(existing_unit.map(|u| (detail.work.uid, u.uid, prev_chapters)))
                })
                .await
                .ok()
                .flatten()
        } else {
            None
        };

        let (work_uid, unit_uid, created_work, prev_chapters_count) =
            if let Some((wuid, u_uid, prev_ch)) = existing_unit_info {
                let bytes_for_store = epub_bytes.clone();
                let fname_clone = file_name.clone();
                let store_clone = self.media_assets.clone();
                let (managed_uri, sha256, total_chars) = tokio::task::spawn_blocking(move || {
                    let (uri, sha, _, _) =
                        store_clone.store_uploaded_bytes(&fname_clone, &bytes_for_store)?;
                    let chars = count_epub_chars(&bytes_for_store);
                    Ok::<(String, String, i64), DbError>((uri, sha, chars))
                })
                .await
                .map_err(|e| DbError::Validation(format!("EPUB store join error: {e}")))??;

                let device_id = self.db.device_id().to_string();
                let wuid_db = wuid.clone();
                let u_uid_db = u_uid.clone();
                let store_prune = self.media_assets.clone();
                self.db
                    .write(DbPriority::High, move |conn| {
                        let now = chrono::Utc::now().timestamp_millis();
                        conn.execute(
                            "UPDATE units
                             SET character_count = ?2,
                                 updated_at = ?3,
                                 updated_by_device_id = ?4
                             WHERE uid = ?1",
                            params![u_uid_db, total_chars, now, device_id],
                        )?;
                        bind_unit_managed_conn(
                            conn,
                            &device_id,
                            &u_uid_db,
                            &managed_uri,
                            &sha256,
                        )?;
                        let _ = store_prune.prune_unreferenced_managed_from_db(conn);
                        Ok(())
                    })
                    .await?;
                self.epub_cache.invalidate_unit(&u_uid);
                (wuid_db, u_uid, false, prev_ch)
            } else {
                let imported = crate::epub::import_uploaded_epub(
                    &self.db,
                    &self.media_assets,
                    &self.covers,
                    &self.epub_cache,
                    &file_name,
                    epub_bytes,
                    ImportEpubTargetInput {
                        work_uid: target_work_uid,
                        work_title: Some(final_title.clone()),
                        subcategory: Some(final_subcategory),
                        language: Some("ja".to_string()),
                        unit_kind: Some(UnitKind::Volume),
                        number_label: Some("1".to_string()),
                        unit_title: Some(final_title.clone()),
                        sort_index: Some(1),
                    },
                )
                .await?;
                (
                    imported.work.work.uid,
                    imported.unit.uid,
                    imported.created_work,
                    0,
                )
            };

        // Persist webnovel tracking metadata into `works.extra_data` (and fill empty description)
        self.persist_webnovel_metadata(
            &work_uid,
            &parsed,
            &toc.author,
            &toc.description,
            total_chapters,
            req.include_notes,
        )
        .await?;

        let new_chapters_added = total_chapters.saturating_sub(prev_chapters_count);

        self.emit_progress(WebnovelProgressEvent {
            job_id: job_id.to_string(),
            stage: "completed".to_string(),
            current: total_chapters,
            total: total_chapters,
            chapter_title: None,
            message: Some(if prev_chapters_count > 0 && new_chapters_added > 0 {
                format!("Added {new_chapters_added} new chapters ({total_chapters} total)")
            } else {
                format!("Imported {total_chapters} chapters")
            }),
            work_uid: Some(work_uid.clone()),
            unit_uid: Some(unit_uid.clone()),
        });

        Ok(WebnovelDownloadResult {
            job_id: job_id.to_string(),
            work_uid,
            unit_uid,
            title: final_title,
            chapters_downloaded: fetched_from_network,
            total_chapters,
            new_chapters_added,
            created_work,
        })
    }

    async fn persist_webnovel_metadata(
        &self,
        work_uid: &str,
        parsed: &ParsedWebnovelUrl,
        author: &str,
        description: &str,
        total_chapters: u32,
        include_notes: bool,
    ) -> Result<(), DbError> {
        let wuid = work_uid.to_string();
        let provider_str = parsed.provider.as_str().to_string();
        let novel_id = parsed.novel_id.clone();
        let canonical_url = parsed.canonical_url.clone();
        let author_owned = author.trim().to_string();
        let desc_owned = description.trim().to_string();
        let device_id = self.db.device_id().to_string();

        self.db
            .write(DbPriority::High, move |conn| {
                let detail = get_work_detail(conn, &wuid)?;
                let mut extra: BTreeMap<String, String> = detail.work.extra_data.clone();
                extra.insert(EXTRA_KEY_PROVIDER.to_string(), provider_str);
                extra.insert(EXTRA_KEY_ID.to_string(), novel_id);
                extra.insert(EXTRA_KEY_URL.to_string(), canonical_url);
                extra.insert(
                    EXTRA_KEY_CHAPTERS_COUNT.to_string(),
                    total_chapters.to_string(),
                );
                extra.insert(
                    EXTRA_KEY_INCLUDE_NOTES.to_string(),
                    if include_notes { "true" } else { "false" }.to_string(),
                );
                extra.insert(
                    EXTRA_KEY_LAST_UPDATED_AT.to_string(),
                    chrono::Utc::now().timestamp_millis().to_string(),
                );
                if !author_owned.is_empty() && !extra.contains_key("author") {
                    extra.insert("author".to_string(), author_owned);
                }

                let extra_json = serde_json::to_string(&extra)
                    .map_err(|e| DbError::Validation(format!("Serialize extra_data failed: {e}")))?;
                let next_desc = if detail.work.description.trim().is_empty() && !desc_owned.is_empty()
                {
                    desc_owned
                } else {
                    detail.work.description
                };
                let now = chrono::Utc::now().timestamp_millis();
                conn.execute(
                    "UPDATE works
                     SET extra_data = ?2,
                         description = ?3,
                         updated_at = ?4,
                         updated_by_device_id = ?5
                     WHERE uid = ?1",
                    params![wuid, extra_json, next_desc, now, device_id],
                )?;
                Ok(())
            })
            .await
    }

    async fn collect_chapter_images(
        &self,
        cache_dir: &Path,
        provider: WebnovelProvider,
        chapters: &[EpubChapterInput],
        include_notes: bool,
        cancel: &Arc<AtomicBool>,
    ) -> (HashMap<String, String>, Vec<EpubImageAsset>) {
        let mut unique_urls: Vec<String> = Vec::new();
        for ch in chapters {
            let mut fragments: Vec<&str> = vec![ch.body_html.as_str()];
            if include_notes {
                if let Some(ref p) = ch.preface_html {
                    fragments.push(p.as_str());
                }
                if let Some(ref a) = ch.afterword_html {
                    fragments.push(a.as_str());
                }
            }
            for frag in fragments {
                let scanned = sanitize_html_to_xhtml(frag, Some(ch.source_url.as_str()), None);
                for url in scanned.image_urls {
                    if !unique_urls.contains(&url)
                        && unique_urls.len() < MAX_CHAPTER_IMAGES_PER_NOVEL
                    {
                        unique_urls.push(url);
                    }
                }
            }
        }

        let mut url_to_href: HashMap<String, String> = HashMap::new();
        let mut assets: Vec<EpubImageAsset> = Vec::new();
        let headers = self.build_request_headers(provider);

        for (idx, img_url) in unique_urls.into_iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            let hash = sha256_hex(img_url.as_bytes());
            let cached_bytes = load_cached_image(cache_dir, &hash);
            let bytes = match cached_bytes {
                Some(b) => b,
                None => {
                    match remote_fetch::fetch_public_bytes(
                        &img_url,
                        FetchMethod::Get,
                        None,
                        Some(headers.clone()),
                        MAX_IMAGE_BYTES.min(MAX_BINARY_BYTES),
                    )
                    .await
                    {
                        Ok(fetched) if !fetched.is_empty() => {
                            let _ = std::fs::write(
                                cache_dir.join("images").join(format!("{hash}.bin")),
                                &fetched,
                            );
                            fetched
                        }
                        _ => continue,
                    }
                }
            };

            let Some((ext, mime)) = sniff_image_format(&bytes) else {
                continue;
            };
            let href = format!("images/img_{:04}.{ext}", idx + 1);
            url_to_href.insert(img_url, href.clone());
            assets.push(EpubImageAsset {
                epub_href: href,
                mime_type: mime.to_string(),
                bytes,
            });
        }

        (url_to_href, assets)
    }

    pub async fn check_for_updates(
        &self,
        work_uid: &str,
    ) -> Result<WebnovelCheckUpdateResult, DbError> {
        let wuid = work_uid.to_string();
        let (url, local_chapters, include_notes) = self
            .db
            .read(move |conn| {
                let detail = get_work_detail(conn, &wuid)?;
                let url = detail
                    .work
                    .extra_data
                    .get(EXTRA_KEY_URL)
                    .cloned()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        DbError::Validation(
                            "This work does not have a linked web novel source URL.".to_string(),
                        )
                    })?;
                let local_chapters = detail
                    .work
                    .extra_data
                    .get(EXTRA_KEY_CHAPTERS_COUNT)
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .unwrap_or(0);
                let include_notes = detail
                    .work
                    .extra_data
                    .get(EXTRA_KEY_INCLUDE_NOTES)
                    .map(|v| v.trim() != "false")
                    .unwrap_or(true);
                Ok((url, local_chapters, include_notes))
            })
            .await?;

        let parsed = parse_webnovel_url(&url).map_err(DbError::Validation)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let mut webview: Option<WebviewFetchSession> = None;
        let toc = self.fetch_toc(&parsed, &mut webview, None, &cancel).await?;
        let remote_chapters = toc.chapters.len() as u32;
        let new_chapters_count = remote_chapters.saturating_sub(local_chapters);
        let latest_chapter_title = toc.chapters.last().map(|c| c.title.clone());

        Ok(WebnovelCheckUpdateResult {
            work_uid: work_uid.to_string(),
            provider: parsed.provider,
            novel_id: parsed.novel_id,
            canonical_url: parsed.canonical_url,
            local_chapters,
            remote_chapters,
            new_chapters_count,
            latest_chapter_title,
            include_notes,
        })
    }

    pub async fn update_work(
        &self,
        req: WebnovelUpdateRequest,
    ) -> Result<WebnovelDownloadResult, DbError> {
        let wuid = req.work_uid.clone();
        let (url, work_title, subcategory, saved_include_notes) = self
            .db
            .read(move |conn| {
                let detail = get_work_detail(conn, &wuid)?;
                let url = detail
                    .work
                    .extra_data
                    .get(EXTRA_KEY_URL)
                    .cloned()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| {
                        DbError::Validation(
                            "This work does not have a linked web novel source URL.".to_string(),
                        )
                    })?;
                let saved_notes = detail
                    .work
                    .extra_data
                    .get(EXTRA_KEY_INCLUDE_NOTES)
                    .map(|v| v.trim() != "false")
                    .unwrap_or(true);
                Ok((
                    url,
                    detail.work.title,
                    detail.work.subcategory,
                    saved_notes,
                ))
            })
            .await?;

        self.download_and_import(WebnovelDownloadRequest {
            url,
            job_id: req.job_id,
            work_uid: Some(req.work_uid),
            work_title: Some(work_title),
            subcategory: Some(subcategory),
            include_notes: req.include_notes.unwrap_or(saved_include_notes),
        })
        .await
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn load_cached_image(cache_dir: &Path, hash: &str) -> Option<Vec<u8>> {
    std::fs::read(cache_dir.join("images").join(format!("{hash}.bin"))).ok()
}

fn sniff_image_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Jpeg => Some(("jpg", "image/jpeg")),
        image::ImageFormat::Png => Some(("png", "image/png")),
        image::ImageFormat::WebP => Some(("webp", "image/webp")),
        image::ImageFormat::Gif => Some(("gif", "image/gif")),
        _ => None,
    }
}

fn count_epub_chars(epub_bytes: &[u8]) -> i64 {
    let cursor = std::io::Cursor::new(epub_bytes);
    let Ok(mut archive) = zip::ZipArchive::new(cursor) else {
        return 0;
    };
    let mut total: u64 = 0;
    for i in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(i) else {
            continue;
        };
        let Ok(raw_name) = entry.name() else {
            continue;
        };
        let name = raw_name.into_owned();
        if name.starts_with("OEBPS/ch_") && name.ends_with(".xhtml") {
            let mut content = String::new();
            if std::io::Read::read_to_string(&mut entry, &mut content).is_ok() {
                total = total.saturating_add(count_hoshi_chars_in_html(&content));
            }
        }
    }
    total as i64
}
