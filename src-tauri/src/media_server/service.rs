use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use rusqlite::params;
use uuid::Uuid;

use crate::covers::CoverStore;
use crate::db::error::DbError;
use crate::db::library::{create_work, get_unit_by_uid, get_work_detail, update_work, upsert_unit};
use crate::db::models::{
    CreateWorkInput, MediaCategory, TrackingStatus, UnitKind, UpdateWorkInput, UpsertUnitInput,
    WorkStatus,
};
use crate::db::{DbHandle, DbPriority};
use crate::media_assets::{
    infer_mime_fallback, parse_unit_progress, MediaAssetStore, MediaPlaybackProgress,
    UnitReaderProgress,
};
use crate::video::{attach_unit_subtitle_bytes, get_unit_subtitles, VideoSubtitleTrack};

use super::client::validate_and_normalize_server_url;
use super::config::{
    find_server_by_uid, load_all_servers, load_or_create_client_id, save_all_servers,
};
use super::jellyfin;
use super::plex::{self, PlexPinCheckOutcome, PlexResourceWithToken};
use super::types::*;
use super::{format_media_server_uri, parse_media_server_uri};

const STREAM_TARGET_CACHE_TTL: Duration = Duration::from_secs(300);
const PLEX_PIN_SESSION_TTL: Duration = Duration::from_secs(900);

#[derive(Debug, Clone)]
pub struct UpstreamStreamTarget {
    pub base_url: String,
    pub stream_url: String,
    pub headers: Vec<(String, String)>,
    pub mime_type: String,
}

struct CachedStreamTarget {
    target: UpstreamStreamTarget,
    expires_at: Instant,
}

struct PendingPlexPinSession {
    auth_token: String,
    username: Option<String>,
    servers: Vec<PlexResourceWithToken>,
    created_at: Instant,
}

#[derive(Clone)]
pub struct MediaServerController {
    db: DbHandle,
    covers: CoverStore,
    media_assets: MediaAssetStore,
    stream_cache: Arc<Mutex<HashMap<String, CachedStreamTarget>>>,
    plex_pins: Arc<Mutex<HashMap<u64, PendingPlexPinSession>>>,
}

impl MediaServerController {
    pub fn new(db: DbHandle, covers: CoverStore, media_assets: MediaAssetStore) -> Self {
        Self {
            db,
            covers,
            media_assets,
            stream_cache: Arc::new(Mutex::new(HashMap::new())),
            plex_pins: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn client_id(&self) -> Result<String, DbError> {
        let dev = self.db.device_id().to_string();
        self.db
            .write_internal(DbPriority::Normal, move |conn| {
                load_or_create_client_id(conn, &dev)
            })
            .await
    }

    fn invalidate_server_stream_cache(&self) {
        if let Ok(mut guard) = self.stream_cache.lock() {
            guard.clear();
        }
    }

    fn put_stream_cache(&self, unit_uid: &str, target: UpstreamStreamTarget) {
        if let Ok(mut guard) = self.stream_cache.lock() {
            let now = Instant::now();
            guard.retain(|_, v| v.expires_at > now);
            guard.insert(
                unit_uid.to_string(),
                CachedStreamTarget {
                    target,
                    expires_at: now + STREAM_TARGET_CACHE_TTL,
                },
            );
        }
    }

    fn get_stream_cache(&self, unit_uid: &str) -> Option<UpstreamStreamTarget> {
        if let Ok(guard) = self.stream_cache.lock() {
            if let Some(entry) = guard.get(unit_uid) {
                if entry.expires_at > Instant::now() {
                    return Some(entry.target.clone());
                }
            }
        }
        None
    }

    // -----------------------------------------------------------------------
    // Server Registry & Authentication
    // -----------------------------------------------------------------------

    pub async fn list_servers(&self) -> Result<Vec<MediaServerSummary>, DbError> {
        let records = self.db.read(load_all_servers).await?;
        Ok(records.into_iter().map(|r| r.to_summary()).collect())
    }

    pub async fn save_server(
        &self,
        input: SaveMediaServerInput,
    ) -> Result<MediaServerSummary, DbError> {
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(DbError::Validation("Server name cannot be empty".into()));
        }
        let base_url = validate_and_normalize_server_url(&input.base_url)?;
        let now = Utc::now().timestamp_millis();
        let dev = self.db.device_id().to_string();

        let saved = self
            .db
            .write_internal(DbPriority::High, move |conn| {
                let mut all = load_all_servers(conn)?;
                if let Some(existing_uid) = input.uid.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let pos = all
                        .iter()
                        .position(|s| s.uid == existing_uid)
                        .ok_or_else(|| {
                            DbError::NotFound(format!("Media server '{existing_uid}' not found"))
                        })?;
                    let existing = &mut all[pos];
                    let next_token = input
                        .token
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .unwrap_or_else(|| existing.token.clone());
                    if next_token.is_empty() {
                        return Err(DbError::Validation("Authentication token is required".into()));
                    }
                    existing.kind = input.kind;
                    existing.name = name;
                    existing.base_url = base_url;
                    existing.token = next_token;
                    if input.user_id.is_some() {
                        existing.user_id = input.user_id.filter(|s| !s.trim().is_empty());
                    }
                    if input.username.is_some() {
                        existing.username = input.username.filter(|s| !s.trim().is_empty());
                    }
                    if input.machine_identifier.is_some() {
                        existing.machine_identifier =
                            input.machine_identifier.filter(|s| !s.trim().is_empty());
                    }
                    existing.sync_progress_two_way = input.sync_progress_two_way;
                    existing.updated_at = now;
                    let summary = existing.to_summary();
                    save_all_servers(conn, &dev, &all)?;
                    Ok(summary)
                } else {
                    let token = input
                        .token
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            DbError::Validation("Authentication token or API key is required".into())
                        })?
                        .to_string();
                    let record = MediaServerConfigRecord {
                        uid: Uuid::new_v4().to_string(),
                        kind: input.kind,
                        name,
                        base_url,
                        token,
                        user_id: input.user_id.filter(|s| !s.trim().is_empty()),
                        username: input.username.filter(|s| !s.trim().is_empty()),
                        machine_identifier: input
                            .machine_identifier
                            .filter(|s| !s.trim().is_empty()),
                        sync_progress_two_way: input.sync_progress_two_way,
                        created_at: now,
                        updated_at: now,
                    };
                    let summary = record.to_summary();
                    all.push(record);
                    save_all_servers(conn, &dev, &all)?;
                    Ok(summary)
                }
            })
            .await?;

        self.invalidate_server_stream_cache();
        Ok(saved)
    }

    pub async fn delete_server(&self, server_uid: &str) -> Result<(), DbError> {
        let uid = server_uid.to_string();
        let dev = self.db.device_id().to_string();
        self.db
            .write_internal(DbPriority::High, move |conn| {
                let mut all = load_all_servers(conn)?;
                let before = all.len();
                all.retain(|s| s.uid != uid);
                if all.len() == before {
                    return Err(DbError::NotFound(format!("Media server '{uid}' not found")));
                }
                save_all_servers(conn, &dev, &all)?;
                Ok(())
            })
            .await?;
        self.invalidate_server_stream_cache();
        Ok(())
    }

    pub async fn test_server(&self, server_uid: &str) -> Result<MediaServerTestResult, DbError> {
        let uid = server_uid.to_string();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &uid))
            .await?;
        let client_id = self.client_id().await?;
        Ok(match record.kind {
            MediaServerKind::Jellyfin => jellyfin::test_connection(&record, &client_id).await,
            MediaServerKind::Plex => plex::test_connection(&record, &client_id).await,
        })
    }

    pub async fn sign_in_jellyfin(
        &self,
        input: JellyfinSignInInput,
    ) -> Result<MediaServerSummary, DbError> {
        let base_url = validate_and_normalize_server_url(&input.base_url)?;
        let username = input.username.trim();
        if username.is_empty() {
            return Err(DbError::Validation("Jellyfin username is required".into()));
        }
        let client_id = self.client_id().await?;
        let auth =
            jellyfin::authenticate_by_name(&base_url, &client_id, username, &input.password)
                .await?;
        let display_name = if input.name.trim().is_empty() {
            auth.server_name.unwrap_or_else(|| "Jellyfin".to_string())
        } else {
            input.name.trim().to_string()
        };
        self.save_server(SaveMediaServerInput {
            uid: input.existing_uid,
            kind: MediaServerKind::Jellyfin,
            name: display_name,
            base_url,
            token: Some(auth.access_token),
            user_id: Some(auth.user_id),
            username: Some(auth.username),
            machine_identifier: None,
            sync_progress_two_way: input.sync_progress_two_way,
        })
        .await
    }

    pub async fn list_jellyfin_users(
        &self,
        input: ListJellyfinUsersInput,
    ) -> Result<Vec<JellyfinUserOption>, DbError> {
        let base_url = validate_and_normalize_server_url(&input.base_url)?;
        let token = if let Some(key) = input.api_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            key.to_string()
        } else if let Some(uid) = input.server_uid.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let lookup = uid.to_string();
            let rec = self
                .db
                .read(move |conn| find_server_by_uid(conn, &lookup))
                .await?;
            rec.token
        } else {
            return Err(DbError::Validation("API key is required to load Jellyfin users".into()));
        };
        let client_id = self.client_id().await?;
        jellyfin::list_users(&base_url, &client_id, &token).await
    }

    pub async fn start_plex_pin(&self) -> Result<PlexPinStartResult, DbError> {
        let client_id = self.client_id().await?;
        plex::start_pin_auth(&client_id).await
    }

    pub async fn poll_plex_pin(&self, pin_id: u64) -> Result<PlexPinPollResult, DbError> {
        if let Ok(mut guard) = self.plex_pins.lock() {
            let now = Instant::now();
            guard.retain(|_, s| now.duration_since(s.created_at) < PLEX_PIN_SESSION_TTL);
            if let Some(existing) = guard.get(&pin_id) {
                return Ok(PlexPinPollResult {
                    completed: true,
                    expired: false,
                    username: existing.username.clone(),
                    discovered_servers: existing
                        .servers
                        .iter()
                        .map(|s| s.public_info.clone())
                        .collect(),
                });
            }
        }

        let client_id = self.client_id().await?;
        match plex::check_pin_auth(&client_id, pin_id).await? {
            PlexPinCheckOutcome::Pending => Ok(PlexPinPollResult {
                completed: false,
                expired: false,
                username: None,
                discovered_servers: Vec::new(),
            }),
            PlexPinCheckOutcome::Expired => Ok(PlexPinPollResult {
                completed: false,
                expired: true,
                username: None,
                discovered_servers: Vec::new(),
            }),
            PlexPinCheckOutcome::Completed(auth_token) => {
                let (username, servers) =
                    plex::discover_user_and_servers(&client_id, &auth_token).await?;
                let public_servers: Vec<PlexDiscoveredServer> =
                    servers.iter().map(|s| s.public_info.clone()).collect();
                if let Ok(mut guard) = self.plex_pins.lock() {
                    guard.insert(
                        pin_id,
                        PendingPlexPinSession {
                            auth_token,
                            username: username.clone(),
                            servers,
                            created_at: Instant::now(),
                        },
                    );
                }
                Ok(PlexPinPollResult {
                    completed: true,
                    expired: false,
                    username,
                    discovered_servers: public_servers,
                })
            }
        }
    }

    pub async fn complete_plex_pin_server(
        &self,
        input: CompletePlexPinServerInput,
    ) -> Result<MediaServerSummary, DbError> {
        let base_url = validate_and_normalize_server_url(&input.base_url)?;
        let (token, username) = {
            let mut guard = self
                .plex_pins
                .lock()
                .map_err(|_| DbError::Validation("Plex PIN session lock poisoned".into()))?;
            let session = guard.remove(&input.pin_id).ok_or_else(|| {
                DbError::Validation(
                    "Plex sign-in session expired or not completed yet. Start Plex sign-in again."
                        .into(),
                )
            })?;
            let server_token = input
                .machine_identifier
                .as_deref()
                .and_then(|mid| {
                    session
                        .servers
                        .iter()
                        .find(|s| s.public_info.machine_identifier == mid)
                        .and_then(|s| s.access_token.clone())
                })
                .unwrap_or(session.auth_token);
            (server_token, session.username)
        };

        let name = if input.name.trim().is_empty() {
            "Plex".to_string()
        } else {
            input.name.trim().to_string()
        };

        self.save_server(SaveMediaServerInput {
            uid: input.existing_uid,
            kind: MediaServerKind::Plex,
            name,
            base_url,
            token: Some(token),
            user_id: None,
            username,
            machine_identifier: input.machine_identifier,
            sync_progress_two_way: input.sync_progress_two_way,
        })
        .await
    }

    // -----------------------------------------------------------------------
    // Library Browsing & Selective Series Import
    // -----------------------------------------------------------------------

    pub async fn list_libraries(&self, server_uid: &str) -> Result<Vec<MediaServerLibrary>, DbError> {
        let uid = server_uid.to_string();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &uid))
            .await?;
        let client_id = self.client_id().await?;
        match record.kind {
            MediaServerKind::Jellyfin => jellyfin::list_libraries(&record, &client_id).await,
            MediaServerKind::Plex => plex::list_libraries(&record, &client_id).await,
        }
    }

    pub async fn list_series(
        &self,
        server_uid: &str,
        library_id: &str,
        search_query: Option<&str>,
    ) -> Result<Vec<MediaServerSeries>, DbError> {
        let uid = server_uid.to_string();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &uid))
            .await?;
        let client_id = self.client_id().await?;
        let mut series = match record.kind {
            MediaServerKind::Jellyfin => {
                jellyfin::list_series(&record, &client_id, library_id, search_query).await?
            }
            MediaServerKind::Plex => {
                plex::list_series(&record, &client_id, library_id, search_query).await?
            }
        };

        let existing_map = self.find_imported_series_map(&record.uid).await?;
        for s in &mut series {
            s.already_imported_work_uid = existing_map.get(&s.id).cloned();
        }
        Ok(series)
    }

    pub async fn get_series_detail(
        &self,
        server_uid: &str,
        series_id: &str,
    ) -> Result<MediaServerSeriesDetail, DbError> {
        let uid = server_uid.to_string();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &uid))
            .await?;
        let client_id = self.client_id().await?;
        let mut detail = match record.kind {
            MediaServerKind::Jellyfin => {
                jellyfin::get_series_detail(&record, &client_id, series_id).await?
            }
            MediaServerKind::Plex => {
                plex::get_series_detail(&record, &client_id, series_id).await?
            }
        };

        let existing_series = self.find_imported_series_map(&record.uid).await?;
        detail.series.already_imported_work_uid = existing_series.get(&detail.series.id).cloned();

        let existing_units = self.find_imported_units_by_uri(&record.uid).await?;
        for ep in &mut detail.episodes {
            let uri = format_media_server_uri(&record.uid, &ep.id);
            ep.already_imported_unit_uid = existing_units.get(&uri).cloned();
        }
        Ok(detail)
    }

    async fn find_imported_series_map(
        &self,
        server_uid: &str,
    ) -> Result<HashMap<String, String>, DbError> {
        let srv = server_uid.to_string();
        self.db
            .read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT uid, extra_data FROM works WHERE category = ?1",
                )?;
                let mut out = HashMap::new();
                let rows = stmt.query_map(params![MediaCategory::Watching.as_str()], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for r in rows {
                    let (work_uid, extra_json) = r?;
                    if let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&extra_json) {
                        if map.get("media_server_uid").map(String::as_str) == Some(srv.as_str()) {
                            if let Some(series_id) = map.get("media_server_series_id") {
                                out.insert(series_id.clone(), work_uid);
                            }
                        }
                    }
                }
                Ok(out)
            })
            .await
    }

    async fn find_imported_units_by_uri(
        &self,
        server_uid: &str,
    ) -> Result<HashMap<String, String>, DbError> {
        let prefix = format!("kyaru-mediaserver://{server_uid}/%");
        self.db
            .read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT uid, media_asset_uri FROM units WHERE media_asset_uri LIKE ?1",
                )?;
                let mut out = HashMap::new();
                let rows = stmt.query_map(params![prefix], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for r in rows {
                    let (unit_uid, uri) = r?;
                    out.insert(uri, unit_uid);
                }
                Ok(out)
            })
            .await
    }

    pub async fn fetch_poster_bytes(
        &self,
        server_uid: &str,
        item_id: &str,
    ) -> Result<(Vec<u8>, &'static str), DbError> {
        let uid = server_uid.to_string();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &uid))
            .await?;
        let client_id = self.client_id().await?;
        let bytes = match record.kind {
            MediaServerKind::Jellyfin => {
                jellyfin::fetch_poster_bytes(&record, &client_id, item_id).await?
            }
            MediaServerKind::Plex => {
                plex::fetch_poster_bytes(&record, &client_id, item_id).await?
            }
        };
        let (_, mime) = CoverStore::validate_image_bytes(&bytes)
            .map_err(|e| DbError::Validation(format!("Invalid server poster image: {e}")))?;
        Ok((bytes, mime))
    }

    pub async fn import_series(
        &self,
        input: ImportMediaServerSeriesInput,
    ) -> Result<ImportMediaServerSeriesResult, DbError> {
        let uid = input.server_uid.clone();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &uid))
            .await?;
        let detail = self
            .get_series_detail(&input.server_uid, &input.series_id)
            .await?;

        let selected_set: HashSet<String> = input.episode_ids.iter().cloned().collect();
        let selected_eps: Vec<MediaServerEpisode> = if selected_set.is_empty() {
            detail.episodes.clone()
        } else {
            detail
                .episodes
                .iter()
                .filter(|e| selected_set.contains(&e.id))
                .cloned()
                .collect()
        };
        if selected_eps.is_empty() {
            return Err(DbError::Validation(
                "Select at least one episode to import".into(),
            ));
        }

        // Best-effort poster caching into content-addressed CoverStore
        let cover_sha = if detail.series.has_poster {
            match self.fetch_poster_bytes(&record.uid, &detail.series.id).await {
                Ok((bytes, _)) => self.covers.store_bytes(&bytes).ok(),
                Err(_) => None,
            }
        } else {
            None
        };

        let subcategory = input
            .subcategory
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Anime")
            .to_string();
        let target_work_uid = input
            .target_work_uid
            .filter(|s| !s.trim().is_empty())
            .or_else(|| detail.series.already_imported_work_uid.clone());

        let device_id = self.db.device_id().to_string();
        let server_uid = record.uid.clone();
        let server_kind = record.kind;
        let sync_two_way = record.sync_progress_two_way;
        let series_info = detail.series.clone();
        let total_ep_count = detail.episodes.len() as i64;

        self.db
            .write(DbPriority::High, move |conn| {
                let mut extra_patch = BTreeMap::new();
                extra_patch.insert("media_server_uid".to_string(), server_uid.clone());
                extra_patch.insert(
                    "media_server_kind".to_string(),
                    server_kind.as_str().to_string(),
                );
                extra_patch.insert("media_server_series_id".to_string(), series_info.id.clone());
                for (k, v) in &series_info.provider_ids {
                    if matches!(k.as_str(), "anilist" | "tmdb" | "tvdb" | "anidb" | "imdb") {
                        extra_patch.insert(format!("{k}_id"), v.clone());
                    }
                }

                let work_detail = if let Some(existing_uid) = target_work_uid {
                    let current = get_work_detail(conn, &existing_uid)?;
                    let mut merged_extra = current.work.extra_data.clone();
                    for (k, v) in extra_patch {
                        merged_extra.insert(k, v);
                    }
                    update_work(
                        conn,
                        &device_id,
                        UpdateWorkInput {
                            uid: current.work.uid.clone(),
                            title: current.work.title.clone(),
                            variant: current.work.variant.clone(),
                            category: current.work.category,
                            subcategory: current.work.subcategory.clone(),
                            status: current.work.status,
                            tracking_status: current.work.tracking_status,
                            language: current.work.language.clone(),
                            description: if current.work.description.trim().is_empty() {
                                series_info.overview.clone()
                            } else {
                                current.work.description.clone()
                            },
                            cover_blob_sha256: current.work.cover_blob_sha256.or(cover_sha),
                            character_count_target: current.work.character_count_target,
                            unit_count_target: current.work.unit_count_target.max(total_ep_count),
                            extra_data: merged_extra,
                            tag_uids: None,
                            expected_updated_at: None,
                        },
                    )?
                } else {
                    // Check if a work with the same title + empty variant already exists to avoid duplicate identity error
                    let existing_by_title: Option<String> = conn
                        .query_row(
                            "SELECT uid FROM works WHERE lower(title) = lower(?1) AND variant = '' LIMIT 1",
                            params![series_info.title.trim()],
                            |r| r.get(0),
                        )
                        .ok();
                    if let Some(found_uid) = existing_by_title {
                        let current = get_work_detail(conn, &found_uid)?;
                        let mut merged_extra = current.work.extra_data.clone();
                        for (k, v) in extra_patch {
                            merged_extra.insert(k, v);
                        }
                        update_work(
                            conn,
                            &device_id,
                            UpdateWorkInput {
                                uid: current.work.uid.clone(),
                                title: current.work.title.clone(),
                                variant: current.work.variant.clone(),
                                category: current.work.category,
                                subcategory: current.work.subcategory.clone(),
                                status: current.work.status,
                                tracking_status: current.work.tracking_status,
                                language: current.work.language.clone(),
                                description: if current.work.description.trim().is_empty() {
                                    series_info.overview.clone()
                                } else {
                                    current.work.description.clone()
                                },
                                cover_blob_sha256: current.work.cover_blob_sha256.or(cover_sha),
                                character_count_target: current.work.character_count_target,
                                unit_count_target: current
                                    .work
                                    .unit_count_target
                                    .max(total_ep_count),
                                extra_data: merged_extra,
                                tag_uids: None,
                                expected_updated_at: None,
                            },
                        )?
                    } else {
                        create_work(
                            conn,
                            &device_id,
                            CreateWorkInput {
                                title: series_info.title.clone(),
                                variant: String::new(),
                                category: MediaCategory::Watching,
                                subcategory,
                                status: WorkStatus::Active,
                                tracking_status: TrackingStatus::Ongoing,
                                language: "ja".to_string(),
                                description: series_info.overview.clone(),
                                cover_blob_sha256: cover_sha,
                                character_count_target: 0,
                                unit_count_target: total_ep_count,
                                extra_data: extra_patch,
                                tag_uids: Vec::new(),
                            },
                        )?
                    }
                };

                let mut existing_by_uri: HashMap<String, crate::db::models::Unit> = HashMap::new();
                for u in &work_detail.units {
                    if let Some(uri) = u.media_asset_uri.as_deref() {
                        existing_by_uri.insert(uri.to_string(), u.clone());
                    }
                }

                let mut imported_count = 0usize;
                let mut updated_count = 0usize;
                let mut first_unit_uid: Option<String> = None;
                let now = Utc::now().timestamp_millis();

                for (idx, ep) in selected_eps.iter().enumerate() {
                    let uri = format_media_server_uri(&server_uid, &ep.id);
                    let sort_index = if ep.season_number > 0 {
                        (ep.season_number as i64) * 10_000 + (ep.episode_number as i64)
                    } else {
                        900_000 + (ep.episode_number as i64) + (idx as i64)
                    };
                    let dur_i64 = ep.duration_seconds.round() as i64;
                    let existing = existing_by_uri.get(&uri);
                    let tracking = if let Some(ex) = existing {
                        ex.tracking_status
                    } else if ep.watched && sync_two_way {
                        TrackingStatus::Complete
                    } else {
                        TrackingStatus::Ongoing
                    };

                    let unit = upsert_unit(
                        conn,
                        &device_id,
                        UpsertUnitInput {
                            uid: existing.map(|u| u.uid.clone()),
                            work_uid: work_detail.work.uid.clone(),
                            unit_kind: UnitKind::Episode,
                            sort_index,
                            number_label: ep.number_label.clone(),
                            title: ep.title.clone(),
                            character_count: existing.map(|u| u.character_count).unwrap_or(0),
                            page_count: existing.map(|u| u.page_count).unwrap_or(0),
                            duration_seconds: dur_i64,
                            cover_blob_sha256: existing.and_then(|u| u.cover_blob_sha256.clone()),
                            tracking_status: tracking,
                        },
                    )?;

                    conn.execute(
                        "UPDATE units
                         SET media_asset_uri = ?1, updated_at = ?2, updated_by_device_id = ?3
                         WHERE uid = ?4",
                        params![uri, now, device_id, unit.uid],
                    )?;

                    // Seed initial remote progress for newly imported episodes when 2-way sync is active
                    if existing.is_none()
                        && sync_two_way
                        && (ep.resume_position_seconds > 1.0 || ep.watched)
                    {
                        let pct = if ep.watched {
                            1.0
                        } else if ep.duration_seconds > 0.0 {
                            (ep.resume_position_seconds / ep.duration_seconds).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let progress = UnitReaderProgress {
                            schema_version: 1,
                            active_surface: Some("video".to_string()),
                            percent_complete: pct,
                            epub: None,
                            manga: None,
                            playback: Some(MediaPlaybackProgress {
                                position_seconds: ep.resume_position_seconds,
                                duration_seconds: ep.duration_seconds,
                                playback_rate: 1.0,
                                subtitle_track: None,
                                audio_track: None,
                                subtitle_offset_seconds: None,
                                subtitle_asset_uri: None,
                            }),
                            updated_at: now,
                            last_opened_at: Some(now),
                            extra: BTreeMap::new(),
                        };
                        if let Ok(json) = serde_json::to_string(&progress) {
                            let _ = conn.execute(
                                "UPDATE units
                                 SET reader_progress_json = ?1, updated_at = ?2, updated_by_device_id = ?3
                                 WHERE uid = ?4",
                                params![json, now, device_id, unit.uid],
                            );
                        }
                    }

                    if existing.is_some() {
                        updated_count += 1;
                    } else {
                        imported_count += 1;
                    }
                    if first_unit_uid.is_none() {
                        first_unit_uid = Some(unit.uid);
                    }
                }

                Ok(ImportMediaServerSeriesResult {
                    work_uid: work_detail.work.uid,
                    title: work_detail.work.title,
                    imported_count,
                    updated_count,
                    first_unit_uid,
                })
            })
            .await
    }

    pub async fn refresh_work_episodes(
        &self,
        work_uid: &str,
    ) -> Result<RefreshMediaServerWorkResult, DbError> {
        let lookup = work_uid.to_string();
        let detail = self
            .db
            .read(move |conn| get_work_detail(conn, &lookup))
            .await?;
        let server_uid = detail
            .work
            .extra_data
            .get("media_server_uid")
            .cloned()
            .ok_or_else(|| {
                DbError::Validation("This show is not linked to a media server".into())
            })?;
        let series_id = detail
            .work
            .extra_data
            .get("media_server_series_id")
            .cloned()
            .ok_or_else(|| {
                DbError::Validation("Show is missing its media server series reference".into())
            })?;

        let imported = self
            .import_series(ImportMediaServerSeriesInput {
                server_uid,
                series_id,
                episode_ids: Vec::new(),
                target_work_uid: Some(work_uid.to_string()),
                subcategory: Some(detail.work.subcategory),
            })
            .await?;

        Ok(RefreshMediaServerWorkResult {
            work_uid: imported.work_uid,
            added_count: imported.imported_count,
            updated_count: imported.updated_count,
            total_episodes: imported.imported_count + imported.updated_count,
        })
    }

    // -----------------------------------------------------------------------
    // Playback Preparation, Stream Target Resolution, Subtitles & 2-Way Sync
    // -----------------------------------------------------------------------

    pub async fn resolve_upstream_stream_target(
        &self,
        unit_uid: &str,
    ) -> Result<UpstreamStreamTarget, DbError> {
        if let Some(cached) = self.get_stream_cache(unit_uid) {
            return Ok(cached);
        }

        let uid = unit_uid.to_string();
        let unit = self
            .db
            .read(move |conn| get_unit_by_uid(conn, &uid))
            .await?;
        let uri = unit.media_asset_uri.unwrap_or_default();
        let (server_uid, item_id) = parse_media_server_uri(&uri).ok_or_else(|| {
            DbError::Validation("Unit is not bound to a media server episode".into())
        })?;
        let srv_lookup = server_uid.clone();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &srv_lookup))
            .await?;
        let client_id = self.client_id().await?;

        let target = match record.kind {
            MediaServerKind::Jellyfin => {
                let info = jellyfin::get_episode_playback_info(&record, &client_id, &item_id).await?;
                let stream_url =
                    jellyfin::build_direct_stream_url(&record, &item_id, &info.media_source_id)?;
                let mime_type = infer_mime_fallback(&format!("video.{}", info.container)).to_string();
                UpstreamStreamTarget {
                    base_url: record.base_url.clone(),
                    stream_url,
                    headers: vec![(
                        "Authorization".to_string(),
                        jellyfin::build_auth_header(&client_id, Some(&record.token)),
                    )],
                    mime_type,
                }
            }
            MediaServerKind::Plex => {
                let info = plex::get_episode_playback_info(&record, &client_id, &item_id).await?;
                let stream_url = plex::build_direct_stream_url(&record, &info.part_key)?;
                let mime_type = infer_mime_fallback(&format!("video.{}", info.container)).to_string();
                UpstreamStreamTarget {
                    base_url: record.base_url.clone(),
                    stream_url,
                    headers: vec![
                        ("X-Plex-Token".to_string(), record.token.clone()),
                        ("X-Plex-Client-Identifier".to_string(), client_id),
                        ("X-Plex-Product".to_string(), "Kyaru".to_string()),
                    ],
                    mime_type,
                }
            }
        };

        self.put_stream_cache(unit_uid, target.clone());
        Ok(target)
    }

    pub async fn prepare_episode_playback(
        &self,
        unit_uid: &str,
    ) -> Result<MediaServerPlaybackContext, DbError> {
        let uid = unit_uid.to_string();
        let unit = self
            .db
            .read(move |conn| get_unit_by_uid(conn, &uid))
            .await?;
        let uri = unit.media_asset_uri.clone().unwrap_or_default();
        let (server_uid, item_id) = parse_media_server_uri(&uri).ok_or_else(|| {
            DbError::Validation("Unit is not bound to a media server episode".into())
        })?;
        let srv_lookup = server_uid.clone();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &srv_lookup))
            .await?;
        let client_id = self.client_id().await?;

        // Check whether unit already has cached subtitles
        let sub_uid = unit_uid.to_string();
        let store_clone = self.media_assets.clone();
        let existing_subs = self
            .db
            .read(move |conn| get_unit_subtitles(conn, &store_clone, &sub_uid, false))
            .await
            .ok();
        let already_has_cues = existing_subs
            .as_ref()
            .map(|t| !t.cues.is_empty())
            .unwrap_or(false);

        let mut auto_fetched_subtitles: Option<VideoSubtitleTrack> = None;
        let mut subtitle_notice: Option<String> = None;

        let (
            remote_position_seconds,
            remote_duration_seconds,
            remote_watched,
            remote_last_played_ms,
            subtitle_tracks,
        ) = match record.kind {
            MediaServerKind::Jellyfin => {
                let info = jellyfin::get_episode_playback_info(&record, &client_id, &item_id).await?;
                let stream_url =
                    jellyfin::build_direct_stream_url(&record, &item_id, &info.media_source_id)?;
                let mime_type = infer_mime_fallback(&format!("video.{}", info.container)).to_string();
                self.put_stream_cache(
                    unit_uid,
                    UpstreamStreamTarget {
                        base_url: record.base_url.clone(),
                        stream_url,
                        headers: vec![(
                            "Authorization".to_string(),
                            jellyfin::build_auth_header(&client_id, Some(&record.token)),
                        )],
                        mime_type,
                    },
                );

                if !already_has_cues {
                    if let Some(best) = pick_best_japanese_downloadable_track(&info.subtitle_tracks)
                    {
                        match jellyfin::fetch_subtitle_bytes(
                            &record,
                            &client_id,
                            &item_id,
                            &info.media_source_id,
                            best.stream_index,
                            &best.codec,
                        )
                        .await
                        {
                            Ok((bytes, ext)) => {
                                let label = best
                                    .title
                                    .clone()
                                    .or_else(|| best.language.clone())
                                    .unwrap_or_else(|| "Japanese".to_string());
                                let file_name = format!("{label}.{ext}");
                                match self
                                    .attach_fetched_subtitles(unit_uid, &file_name, bytes)
                                    .await
                                {
                                    Ok(track) if !track.cues.is_empty() => {
                                        auto_fetched_subtitles = Some(track);
                                    }
                                    Ok(_) => {
                                        subtitle_notice = Some(
                                            "Fetched Japanese subtitle track contained no readable cues."
                                                .to_string(),
                                        );
                                    }
                                    Err(err) => {
                                        subtitle_notice =
                                            Some(format!("Could not cache Japanese subtitles: {err}"));
                                    }
                                }
                            }
                            Err(err) => {
                                subtitle_notice =
                                    Some(format!("Could not fetch Jellyfin subtitles: {err}"));
                            }
                        }
                    } else if info.subtitle_tracks.iter().any(|t| t.is_japanese && !t.is_text) {
                        subtitle_notice = Some(
                            "Server only has image-based (PGS/VobSub) Japanese subtitles; attach an external .srt/.ass for transcript & stats."
                                .to_string(),
                        );
                    }
                }

                (
                    info.position_seconds,
                    info.duration_seconds,
                    info.watched,
                    info.last_played_ms,
                    info.subtitle_tracks,
                )
            }
            MediaServerKind::Plex => {
                let info = plex::get_episode_playback_info(&record, &client_id, &item_id).await?;
                let stream_url = plex::build_direct_stream_url(&record, &info.part_key)?;
                let mime_type = infer_mime_fallback(&format!("video.{}", info.container)).to_string();
                self.put_stream_cache(
                    unit_uid,
                    UpstreamStreamTarget {
                        base_url: record.base_url.clone(),
                        stream_url,
                        headers: vec![
                            ("X-Plex-Token".to_string(), record.token.clone()),
                            ("X-Plex-Client-Identifier".to_string(), client_id.clone()),
                            ("X-Plex-Product".to_string(), "Kyaru".to_string()),
                        ],
                        mime_type,
                    },
                );

                let public_tracks: Vec<MediaServerSubtitleTrackInfo> =
                    info.subtitle_tracks.iter().map(|(t, _)| t.clone()).collect();

                if !already_has_cues {
                    if let Some((best, Some(stream_key))) = info
                        .subtitle_tracks
                        .iter()
                        .find(|(t, k)| t.is_japanese && t.is_text && k.is_some())
                    {
                        match plex::fetch_subtitle_bytes(
                            &record,
                            &client_id,
                            stream_key,
                            &best.codec,
                        )
                        .await
                        {
                            Ok((bytes, ext)) => {
                                let label = best
                                    .title
                                    .clone()
                                    .or_else(|| best.language.clone())
                                    .unwrap_or_else(|| "Japanese".to_string());
                                let file_name = format!("{label}.{ext}");
                                match self
                                    .attach_fetched_subtitles(unit_uid, &file_name, bytes)
                                    .await
                                {
                                    Ok(track) if !track.cues.is_empty() => {
                                        auto_fetched_subtitles = Some(track);
                                    }
                                    Ok(_) => {
                                        subtitle_notice = Some(
                                            "Fetched Plex subtitle track contained no readable cues."
                                                .to_string(),
                                        );
                                    }
                                    Err(err) => {
                                        subtitle_notice =
                                            Some(format!("Could not cache Plex subtitles: {err}"));
                                    }
                                }
                            }
                            Err(err) => {
                                subtitle_notice =
                                    Some(format!("Could not fetch Plex subtitles: {err}"));
                            }
                        }
                    } else if public_tracks.iter().any(|t| t.is_japanese && t.is_text && !t.downloadable) {
                        subtitle_notice = Some(
                            "Plex embedded Japanese subtitle plays live in native player; attach an external .srt/.ass for full transcript."
                                .to_string(),
                        );
                    } else if public_tracks.iter().any(|t| t.is_japanese && !t.is_text) {
                        subtitle_notice = Some(
                            "Server only has image-based (PGS/VobSub) Japanese subtitles; attach an external .srt/.ass for transcript & stats."
                                .to_string(),
                        );
                    }
                }

                (
                    info.position_seconds,
                    info.duration_seconds,
                    info.watched,
                    info.last_played_ms,
                    public_tracks,
                )
            }
        };

        // Reconcile local progress with remote resume state if two-way sync is enabled
        // and the server has a more recent playback timestamp than local storage.
        if record.sync_progress_two_way && remote_position_seconds > 1.0 {
            let local_progress = parse_unit_progress(&unit.reader_progress_json);
            let local_ts = local_progress.last_opened_at.unwrap_or(0);
            let local_pos = local_progress
                .playback
                .as_ref()
                .map(|p| p.position_seconds)
                .unwrap_or(0.0);
            let remote_newer = match remote_last_played_ms {
                Some(rms) => rms > local_ts,
                None => local_pos < 1.0,
            };
            if remote_newer {
                let mut updated = local_progress;
                let dur = if remote_duration_seconds > 0.0 {
                    remote_duration_seconds
                } else {
                    updated
                        .playback
                        .as_ref()
                        .map(|p| p.duration_seconds)
                        .unwrap_or(0.0)
                };
                let existing_pb = updated.playback.take();
                updated.active_surface = Some("video".to_string());
                updated.percent_complete = if dur > 0.0 {
                    (remote_position_seconds / dur).clamp(0.0, 1.0)
                } else {
                    updated.percent_complete
                };
                let now = Utc::now().timestamp_millis();
                updated.updated_at = now;
                updated.last_opened_at = Some(remote_last_played_ms.unwrap_or(now));
                updated.playback = Some(MediaPlaybackProgress {
                    position_seconds: remote_position_seconds,
                    duration_seconds: dur,
                    playback_rate: existing_pb.as_ref().map(|p| p.playback_rate).unwrap_or(1.0),
                    subtitle_track: existing_pb.as_ref().and_then(|p| p.subtitle_track.clone()),
                    audio_track: existing_pb.as_ref().and_then(|p| p.audio_track.clone()),
                    subtitle_offset_seconds: existing_pb
                        .as_ref()
                        .and_then(|p| p.subtitle_offset_seconds),
                    subtitle_asset_uri: existing_pb
                        .as_ref()
                        .and_then(|p| p.subtitle_asset_uri.clone()),
                });
                if let Ok(json) = serde_json::to_string(&updated) {
                    let uid_w = unit_uid.to_string();
                    let dev = self.db.device_id().to_string();
                    let _ = self
                        .db
                        .write_internal(DbPriority::Normal, move |conn| {
                            conn.execute(
                                "UPDATE units
                                 SET reader_progress_json = ?1, updated_at = ?2, updated_by_device_id = ?3
                                 WHERE uid = ?4",
                                params![json, now, dev, uid_w],
                            )?;
                            Ok(())
                        })
                        .await;
                }
            }
        }

        Ok(MediaServerPlaybackContext {
            unit_uid: unit_uid.to_string(),
            server_uid: record.uid,
            server_kind: record.kind,
            item_id,
            sync_progress_two_way: record.sync_progress_two_way,
            remote_position_seconds,
            remote_duration_seconds,
            remote_watched,
            remote_last_played_ms,
            subtitle_tracks,
            auto_fetched_subtitles,
            subtitle_notice,
        })
    }

    pub async fn fetch_and_attach_subtitle_track(
        &self,
        input: FetchMediaServerSubtitleInput,
    ) -> Result<VideoSubtitleTrack, DbError> {
        let uid = input.unit_uid.clone();
        let unit = self
            .db
            .read(move |conn| get_unit_by_uid(conn, &uid))
            .await?;
        let uri = unit.media_asset_uri.unwrap_or_default();
        let (server_uid, item_id) = parse_media_server_uri(&uri).ok_or_else(|| {
            DbError::Validation("Unit is not bound to a media server episode".into())
        })?;
        let srv_lookup = server_uid.clone();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &srv_lookup))
            .await?;
        let client_id = self.client_id().await?;

        let (bytes, ext, label) = match record.kind {
            MediaServerKind::Jellyfin => {
                let info = jellyfin::get_episode_playback_info(&record, &client_id, &item_id).await?;
                let track = info
                    .subtitle_tracks
                    .into_iter()
                    .find(|t| t.track_id == input.track_id)
                    .ok_or_else(|| DbError::NotFound("Subtitle track not found on server".into()))?;
                if !track.is_text {
                    return Err(DbError::Validation(
                        "Image-based subtitles (PGS/VobSub) cannot be downloaded as text".into(),
                    ));
                }
                let (b, e) = jellyfin::fetch_subtitle_bytes(
                    &record,
                    &client_id,
                    &item_id,
                    &info.media_source_id,
                    track.stream_index,
                    &track.codec,
                )
                .await?;
                let lbl = track
                    .title
                    .or(track.language)
                    .unwrap_or_else(|| format!("Track {}", track.stream_index));
                (b, e, lbl)
            }
            MediaServerKind::Plex => {
                let info = plex::get_episode_playback_info(&record, &client_id, &item_id).await?;
                let (track, stream_key) = info
                    .subtitle_tracks
                    .into_iter()
                    .find(|(t, _)| t.track_id == input.track_id)
                    .ok_or_else(|| DbError::NotFound("Subtitle track not found on server".into()))?;
                let key = stream_key.ok_or_else(|| {
                    DbError::Validation(
                        "This Plex subtitle track is embedded in the video stream and plays live in the native player."
                            .into(),
                    )
                })?;
                let (b, e) =
                    plex::fetch_subtitle_bytes(&record, &client_id, &key, &track.codec).await?;
                let lbl = track
                    .title
                    .or(track.language)
                    .unwrap_or_else(|| format!("Track {}", track.stream_index));
                (b, e, lbl)
            }
        };

        let file_name = format!("{label}.{ext}");
        self.attach_fetched_subtitles(&input.unit_uid, &file_name, bytes)
            .await
    }

    async fn attach_fetched_subtitles(
        &self,
        unit_uid: &str,
        file_name: &str,
        bytes: Vec<u8>,
    ) -> Result<VideoSubtitleTrack, DbError> {
        let uid = unit_uid.to_string();
        let name = file_name.to_string();
        let store = self.media_assets.clone();
        let dev = self.db.device_id().to_string();
        self.db
            .write(DbPriority::High, move |conn| {
                let mut track = attach_unit_subtitle_bytes(conn, &store, &dev, &uid, &name, &bytes)?;
                track.source = Some("media_server".to_string());
                Ok(track)
            })
            .await
    }

    pub async fn report_playback_progress(
        &self,
        input: ReportMediaServerProgressInput,
    ) -> Result<(), DbError> {
        let uid = input.unit_uid.clone();
        let unit = self
            .db
            .read(move |conn| get_unit_by_uid(conn, &uid))
            .await?;
        let uri = unit.media_asset_uri.unwrap_or_default();
        let Some((server_uid, item_id)) = parse_media_server_uri(&uri) else {
            return Ok(());
        };
        let srv_lookup = server_uid.clone();
        let record = self
            .db
            .read(move |conn| find_server_by_uid(conn, &srv_lookup))
            .await?;
        if !record.sync_progress_two_way {
            return Ok(());
        }
        let client_id = self.client_id().await?;
        match record.kind {
            MediaServerKind::Jellyfin => {
                let media_source_id = item_id.clone();
                jellyfin::report_progress(
                    &record,
                    &client_id,
                    &item_id,
                    &media_source_id,
                    &input.state,
                    input.position_seconds,
                    input.duration_seconds,
                )
                .await
            }
            MediaServerKind::Plex => {
                plex::report_progress(
                    &record,
                    &client_id,
                    &item_id,
                    &input.state,
                    input.position_seconds,
                    input.duration_seconds,
                )
                .await
            }
        }
    }
}

fn pick_best_japanese_downloadable_track(
    tracks: &[MediaServerSubtitleTrackInfo],
) -> Option<&MediaServerSubtitleTrackInfo> {
    tracks
        .iter()
        .filter(|t| t.is_japanese && t.is_text && t.downloadable)
        .min_by_key(|t| {
            let ext_rank = if t.is_external { 0 } else { 1 };
            let codec_rank = match t.codec.as_str() {
                "ass" | "ssa" => 0,
                "srt" | "subrip" => 1,
                _ => 2,
            };
            (ext_rank, codec_rank, t.stream_index)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::list_watch_shelf;

    #[tokio::test]
    async fn imported_media_server_series_and_watch_shelf_read_work_extra_data() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("media_server_test.db")).unwrap();
        let covers = CoverStore::new(dir.path().join("covers")).unwrap();
        let media_assets = MediaAssetStore::new(dir.path().join("media")).unwrap();
        let controller = MediaServerController::new(db.clone(), covers, media_assets);
        let dev_id = db.device_id().to_string();

        let work_uid = db
            .write(DbPriority::High, move |conn| {
                let mut extra_data = BTreeMap::new();
                extra_data.insert("media_server_uid".to_string(), "srv-1".to_string());
                extra_data.insert("media_server_kind".to_string(), "jellyfin".to_string());
                extra_data.insert("media_server_series_id".to_string(), "series-42".to_string());

                let work = create_work(
                    conn,
                    &dev_id,
                    CreateWorkInput {
                        title: "ぼっち・ざ・ろっく！".to_string(),
                        variant: String::new(),
                        category: MediaCategory::Watching,
                        subcategory: "Anime".to_string(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".to_string(),
                        description: String::new(),
                        cover_blob_sha256: None,
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data,
                        tag_uids: Vec::new(),
                    },
                )?;

                let unit = upsert_unit(
                    conn,
                    &dev_id,
                    UpsertUnitInput {
                        uid: None,
                        work_uid: work.work.uid.clone(),
                        unit_kind: UnitKind::Episode,
                        sort_index: 0,
                        number_label: "Ep. 1".to_string(),
                        title: "転がるぼっち".to_string(),
                        character_count: 0,
                        page_count: 0,
                        duration_seconds: 1440,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;

                let now = Utc::now().timestamp_millis();
                conn.execute(
                    "UPDATE units SET media_asset_uri = ?1, updated_at = ?2, updated_by_device_id = ?3 WHERE uid = ?4",
                    params![format_media_server_uri("srv-1", "ep-100"), now, dev_id, unit.uid],
                )?;

                Ok(work.work.uid)
            })
            .await
            .unwrap();

        let imported = controller.find_imported_series_map("srv-1").await.unwrap();
        assert_eq!(imported.get("series-42"), Some(&work_uid));

        let shelf = db.read(|conn| list_watch_shelf(conn, false)).await.unwrap();
        assert_eq!(shelf.len(), 1);
        assert_eq!(shelf[0].uid, work_uid);
        assert_eq!(shelf[0].media_server_uid.as_deref(), Some("srv-1"));
        assert_eq!(shelf[0].media_server_kind.as_deref(), Some("jellyfin"));
        assert!(shelf[0].units[0].is_media_server_stream);
    }
}

