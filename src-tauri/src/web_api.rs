use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path as FsPath;

use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use futures_util::stream;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::covers::CoverStore;
use crate::db::library;
use crate::db::models::{
    ApplyMetadataImportInput, CreateTagInput, CreateWorkInput, LibrarySnapshotRequest,
    LibraryUiPreferences, MergeWorksInput, UpdateWorkInput, UpsertUnitInput,
};
use crate::db::{DbError, DbHandle, DbPriority};
use crate::http_server::HttpServerStatus;
use crate::kechimochi_api;
use crate::media_assets::{
    self, ByteRangeError, MediaAssetStore, SaveUnitReaderProgressInput, UnitReaderProgress,
};
use crate::remote_fetch::{self, FetchError, FetchMethod, MAX_BINARY_BYTES};
use crate::telemetry::config::{load_telemetry_config, save_telemetry_config, TelemetryConfig};
use crate::telemetry::queries::{
    delete_session, get_dashboard_range, get_dashboard_snapshot, get_work_telemetry,
    list_work_sessions, log_manual_session, DashboardFilterRequest, DashboardRangeRequest,
    ManualSessionInput,
};
use crate::telemetry::rollups::rebuild_stale_rollups;
use crate::telemetry::runtime::{
    BreakEventInput, HeartbeatEventInput, LookupEventInput, MiningEventInput, ReadingEventInput,
    TelemetryRuntime,
};

const MAX_JSON_BODY_BYTES: usize = 2 * 1024 * 1024;
const HTTP_STREAM_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ApiScope {
    #[default]
    Full,
    Automation,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WebApiOptions {
    pub allow_lan: bool,
    pub scope: ApiScope,
}

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) db: DbHandle,
    pub(crate) covers: CoverStore,
    pub(crate) media_assets: MediaAssetStore,
    pub(crate) epub_cache: crate::epub::EpubCache,
    pub(crate) manga_cache: crate::manga::MangaCache,
    pub(crate) webnovels: crate::webnovel::WebnovelController,
    pub(crate) media_servers: crate::media_server::MediaServerController,
    pub(crate) connect: crate::connect::ConnectController,
    pub(crate) local_media_server: crate::media_stream_server::LocalMediaStreamServer,
    pub(crate) telemetry: TelemetryRuntime,
    pub(crate) sync: crate::sync::SyncController,
    pub(crate) hachidori_root: std::path::PathBuf,
    pub(crate) hachidori_token: String,
    pub(crate) http_client: reqwest::Client,
    pub(crate) scope: ApiScope,
    pub(crate) allow_lan: bool,
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

pub(crate) struct ApiError(DbError);

impl From<DbError> for ApiError {
    fn from(value: DbError) -> Self {
        Self(value)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            DbError::NotFound(_) => StatusCode::NOT_FOUND,
            DbError::DuplicateIdentity(_) | DbError::Conflict(_) => StatusCode::CONFLICT,
            DbError::Validation(_) => StatusCode::BAD_REQUEST,
            DbError::SchemaVersionTooNew { .. }
            | DbError::Sqlite(_)
            | DbError::ChannelClosed
            | DbError::WriterPanicked
            | DbError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(ErrorBody {
                error: self.0.to_string(),
            }),
        )
            .into_response()
    }
}

pub(crate) struct SyncApiError(crate::sync::SyncError);

impl From<crate::sync::SyncError> for SyncApiError {
    fn from(value: crate::sync::SyncError) -> Self {
        Self(value)
    }
}

impl IntoResponse for SyncApiError {
    fn into_response(self) -> Response {
        match self.0 {
            crate::sync::SyncError::Db(db_err) => ApiError(db_err).into_response(),
            other => {
                let status = match &other {
                    crate::sync::SyncError::Validation(_) => StatusCode::BAD_REQUEST,
                    crate::sync::SyncError::LostRace
                    | crate::sync::SyncError::IncompatibleVersion { .. }
                    | crate::sync::SyncError::IncompatibleDbSchema { .. } => StatusCode::CONFLICT,
                    crate::sync::SyncError::CorruptPayload(_)
                    | crate::sync::SyncError::Transport(_) => StatusCode::BAD_GATEWAY,
                    crate::sync::SyncError::Db(_) => StatusCode::INTERNAL_SERVER_ERROR,
                };
                (
                    status,
                    Json(ErrorBody {
                        error: other.to_string(),
                    }),
                )
                    .into_response()
            }
        }
    }
}

struct ProxyApiError(FetchError);

impl From<FetchError> for ProxyApiError {
    fn from(value: FetchError) -> Self {
        Self(value)
    }
}

impl IntoResponse for ProxyApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            FetchError::InvalidUrl(_) | FetchError::InvalidImage(_) => StatusCode::BAD_REQUEST,
            FetchError::BlockedAddress(_) => StatusCode::FORBIDDEN,
            FetchError::PayloadTooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            FetchError::HttpStatus { .. }
            | FetchError::DnsFailure(_)
            | FetchError::TooManyRedirects
            | FetchError::Network(_) => StatusCode::BAD_GATEWAY,
            FetchError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(ErrorBody {
                error: self.0.to_string(),
            }),
        )
            .into_response()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetTagsBody {
    tag_uids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProxyFetchBody {
    url: String,
    method: FetchMethod,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadCoverBody {
    url: String,
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
}

pub fn build_router(db: DbHandle) -> Router {
    build_router_with_options(db, WebApiOptions::default())
}

pub fn build_router_with_options(db: DbHandle, opts: WebApiOptions) -> Router {
    let covers_dir = db
        .path()
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| FsPath::new("."))
        .join("covers");
    let covers = CoverStore::new(covers_dir).expect("initialize covers directory");
    build_router_with_state(db, covers, opts)
}

pub fn build_router_with_state(
    db: DbHandle,
    covers: CoverStore,
    opts: WebApiOptions,
) -> Router {
    let telemetry = TelemetryRuntime::new(db.clone());
    build_router_with_runtime(db, covers, telemetry, opts)
}

pub fn build_router_with_runtime(
    db: DbHandle,
    covers: CoverStore,
    telemetry: TelemetryRuntime,
    opts: WebApiOptions,
) -> Router {
    let app_data_dir = covers
        .dir()
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| FsPath::new("."))
        .to_path_buf();
    let media_assets =
        MediaAssetStore::new(app_data_dir.join("media")).expect("initialize media directory");
    let sync = crate::sync::SyncController::new(
        app_data_dir,
        db.clone(),
        covers.clone(),
        telemetry.clone(),
    )
    .with_media_assets(media_assets.clone());
    build_router_with_services(db, covers, media_assets, telemetry, sync, opts)
}

pub fn build_router_with_services(
    db: DbHandle,
    covers: CoverStore,
    media_assets: MediaAssetStore,
    telemetry: TelemetryRuntime,
    sync: crate::sync::SyncController,
    opts: WebApiOptions,
) -> Router {
    let app_data_root = db
        .path()
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| FsPath::new("."))
        .to_path_buf();
    let connect = crate::connect::ConnectController::new(
        app_data_root,
        db.clone(),
        covers.clone(),
        media_assets.clone(),
        telemetry.clone(),
        sync.clone(),
    );
    build_router_with_connect(db, covers, media_assets, telemetry, sync, connect, opts)
}

pub fn build_router_with_connect(
    db: DbHandle,
    covers: CoverStore,
    media_assets: MediaAssetStore,
    telemetry: TelemetryRuntime,
    sync: crate::sync::SyncController,
    connect: crate::connect::ConnectController,
    opts: WebApiOptions,
) -> Router {
    let http_client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .unwrap_or_default();
    let app_data_root = db
        .path()
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| FsPath::new("."))
        .to_path_buf();
    let hachidori_root = app_data_root.join("hachidori");
    let hachidori_token = crate::hachidori::new_session_token();
    let epub_cache = crate::epub::EpubCache::new();
    let webnovels = crate::webnovel::WebnovelController::new(
        app_data_root.clone(),
        db.clone(),
        media_assets.clone(),
        covers.clone(),
        epub_cache.clone(),
    );
    let media_servers = crate::media_server::MediaServerController::new(
        db.clone(),
        covers.clone(),
        media_assets.clone(),
    );
    let torrents = crate::torrent::TorrentController::new(
        app_data_root.join("torrents"),
        db.clone(),
        media_assets.clone(),
    );
    let local_media_server =
        crate::media_stream_server::LocalMediaStreamServer::with_media_servers(
            db.clone(),
            media_assets.clone(),
            torrents,
            media_servers.clone(),
        )
        .with_connect(connect.clone());
    let state = AppState {
        db,
        covers,
        media_assets,
        epub_cache,
        manga_cache: crate::manga::MangaCache::new(),
        webnovels,
        media_servers,
        connect,
        local_media_server,
        telemetry,
        sync,
        hachidori_root: hachidori_root.clone(),
        hachidori_token: hachidori_token.clone(),
        http_client,
        scope: opts.scope,
        allow_lan: opts.allow_lan,
    };
    let telemetry_config_route = if opts.scope == ApiScope::Full {
        get(get_telemetry_config_handler).put(update_telemetry_config_handler)
    } else {
        get(get_telemetry_config_handler)
    };
    let anki_config_route = if opts.scope == ApiScope::Full {
        get(get_anki_config_handler).put(update_anki_config_handler)
    } else {
        get(get_anki_config_handler)
    };
    let goals_route = if opts.scope == ApiScope::Full {
        get(list_goals_handler).post(create_goal_handler)
    } else {
        get(list_goals_handler)
    };
    let library_prefs_route = if opts.scope == ApiScope::Full {
        get(get_library_ui_prefs_handler).put(save_library_ui_prefs_handler)
    } else {
        get(get_library_ui_prefs_handler)
    };
    let portable_ui_prefs_route = if opts.scope == ApiScope::Full {
        get(get_portable_ui_prefs_handler).put(save_portable_ui_prefs_handler)
    } else {
        get(get_portable_ui_prefs_handler)
    };

    let mut router = Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/theme/system", get(get_system_theme_palette_handler))
        .route("/api/v1/library/snapshot", get(get_library_snapshot))
        .route("/api/v1/library/preferences", library_prefs_route)
        .route("/api/v1/settings/portable-ui", portable_ui_prefs_route)
        .route("/api/v1/works", post(create_work))
        .route("/api/v1/works/import", post(apply_metadata_import))
        .route("/api/v1/works/merge", post(merge_works))
        .route(
            "/api/v1/works/{uid}",
            get(get_work_detail).put(update_work).delete(delete_work),
        )
        .route("/api/v1/works/{uid}/telemetry", get(get_work_telemetry_handler))
        .route("/api/v1/works/{uid}/sessions", get(list_work_sessions_handler))
        .route("/api/v1/works/{uid}/units", post(upsert_unit))
        .route("/api/v1/units/{uid}", delete(delete_unit))
        .route("/api/v1/tags", get(list_tags).post(create_tag))
        .route("/api/v1/tags/{uid}", delete(delete_tag))
        .route("/api/v1/works/{uid}/tags", put(set_work_tags))
        .route("/api/v1/covers/{sha256}", get(get_cover))
        .route("/api/v1/events/reading", post(ingest_reading))
        .route("/api/v1/events/reading/batch", post(ingest_reading_batch))
        .route("/api/v1/events/heartbeat", post(ingest_heartbeat))
        .route("/api/v1/events/break", post(ingest_break))
        .route("/api/v1/events/lookup", post(ingest_lookup))
        .route("/api/v1/events/mining", post(ingest_mining))
        .route("/api/v1/anki-proxy", post(anki_proxy))
        .route("/api/v1/stats/live", get(get_live_stats))
        .route("/api/v1/ws/live", get(ws_live_stats))
        .route("/api/v1/dashboard/snapshot", get(dashboard_snapshot))
        .route("/api/v1/dashboard/range", post(dashboard_range))
        .route("/api/v1/sessions", post(create_manual_session))
        .route("/api/v1/sessions/{uid}", delete(delete_session_handler))
        .route("/api/v1/telemetry/config", telemetry_config_route)
        .route("/api/v1/linguistics/snapshot", post(get_linguistics_snapshot_handler))
        .route("/api/v1/linguistics/kanji/{character}", get(get_kanji_detail_handler))
        .route("/api/v1/sentences/search", post(search_sentences_handler))
        .route("/api/v1/sentences/{uid}/context", get(get_sentence_context_handler))
        .route("/api/v1/sentences/comprehension", post(get_comprehension_summary_handler))
        .route("/api/v1/anki/config", anki_config_route)
        .route("/api/v1/goals", goals_route)
        .merge(kechimochi_api::router(opts.scope));

    if opts.scope == ApiScope::Full {
        router = router
            .route("/api/v1/proxy/fetch", post(proxy_fetch))
            .route("/api/v1/covers/download", post(download_cover))
            .route(
                "/api/v1/covers/upload",
                post(upload_cover).layer(DefaultBodyLimit::max(MAX_BINARY_BYTES)),
            )
            .route("/api/v1/covers/preview", post(preview_cover))
            .route("/api/v1/nlp/backfill", post(run_nlp_backfill_handler))
            .route("/api/v1/anki/sync", post(sync_anki_mirror_handler))
            .route("/api/v1/sentences/cleanup/preview", post(preview_sentence_cleanup_handler))
            .route("/api/v1/sentences/bulk", post(bulk_modify_sentences_handler))
            .route("/api/v1/sentences/export", post(export_sentences_handler))
            .route(
                "/api/v1/sentences/gsm/preview",
                post(preview_gsm_import_handler).layer(DefaultBodyLimit::max(360 * 1024 * 1024)),
            )
            .route(
                "/api/v1/sentences/gsm/import",
                post(apply_gsm_import_handler).layer(DefaultBodyLimit::max(360 * 1024 * 1024)),
            )
            .route(
                "/api/v1/goals/{uid}",
                put(update_goal_handler).delete(delete_goal_handler),
            )
            .route("/api/v1/backup/export", post(export_full_backup_handler))
            .route(
                "/api/v1/backup/import",
                post(import_full_backup_handler).layer(DefaultBodyLimit::max(360 * 1024 * 1024)),
            )
            .route("/api/v1/csv/media/export", get(export_media_csv_handler))
            .route("/api/v1/csv/media/analyze", post(analyze_media_csv_handler))
            .route("/api/v1/csv/media/apply", post(apply_media_csv_handler))
            .route(
                "/api/v1/csv/activity/analyze",
                post(analyze_activity_csv_handler),
            )
            .route("/api/v1/csv/activity/apply", post(apply_activity_csv_handler))
            .route("/api/v1/sync/status", get(get_sync_status_handler))
            .route("/api/v1/sync/config", put(update_sync_config_handler))
            .route("/api/v1/sync/test", post(test_sync_connection_handler))
            .route("/api/v1/sync/run", post(run_sync_handler))
            .route(
                "/api/v1/sync/units/{unit_uid}/download-media",
                post(download_synced_unit_media_handler),
            )
            .route(
                "/api/v1/sync/recover/replace-local",
                post(replace_local_from_remote_handler),
            )
            .route(
                "/api/v1/sync/recover/force-publish",
                post(force_publish_local_handler),
            )
            .route(
                "/api/v1/sync/gdrive/oauth-config",
                post(update_gdrive_oauth_config_handler),
            )
            .route(
                "/api/v1/sync/gdrive/auth/start",
                post(start_gdrive_auth_handler),
            )
            .route(
                "/api/v1/sync/gdrive/auth/cancel",
                post(cancel_gdrive_auth_handler),
            )
            .route(
                "/api/v1/sync/gdrive/disconnect",
                post(disconnect_gdrive_handler),
            )
            .route("/api/v1/reader/continue", get(list_continue_immersion_handler))
            .route("/api/v1/bookshelf", get(get_reading_bookshelf_handler))
            .route(
                "/api/v1/works/{uid}/media/relink-folder",
                post(relink_work_media_folder_handler),
            )
            .route(
                "/api/v1/units/{uid}/media",
                get(stream_or_head_unit_media_handler).delete(unbind_unit_media_handler),
            )
            .route(
                "/api/v1/units/{uid}/media/info",
                get(inspect_unit_media_handler),
            )
            .route(
                "/api/v1/units/{uid}/media/bind-path",
                post(bind_unit_local_media_handler),
            )
            .route(
                "/api/v1/units/{uid}/media/bind-url",
                post(bind_unit_stream_media_handler),
            )
            .route(
                "/api/v1/units/{uid}/media/upload",
                post(upload_unit_media_handler)
                    .layer(DefaultBodyLimit::max(crate::media_assets::MAX_MANAGED_UPLOAD_BYTES)),
            )
            .route(
                "/api/v1/units/{uid}/progress",
                put(save_unit_reader_progress_handler),
            )
            .route("/api/v1/units/{uid}/epub", get(open_unit_epub_handler))
            .route(
                "/api/v1/units/{uid}/epub/chapters/{chapter_index}",
                get(load_unit_epub_chapter_handler),
            )
            .route("/api/v1/webnovel/inspect", post(inspect_webnovel_url_handler))
            .route("/api/v1/webnovel/download", post(download_webnovel_handler))
            .route(
                "/api/v1/webnovel/check-updates",
                post(check_webnovel_updates_handler),
            )
            .route("/api/v1/webnovel/update", post(update_webnovel_handler))
            .route("/api/v1/webnovel/cancel", post(cancel_webnovel_job_handler))
            .route("/api/v1/ws/webnovel", get(ws_webnovel_progress_handler))
            .route(
                "/api/v1/media-servers",
                get(list_media_servers_handler).post(save_media_server_handler),
            )
            .route(
                "/api/v1/media-servers/{server_uid}",
                delete(delete_media_server_handler),
            )
            .route(
                "/api/v1/media-servers/{server_uid}/test",
                post(test_media_server_handler),
            )
            .route(
                "/api/v1/media-servers/jellyfin/sign-in",
                post(sign_in_jellyfin_server_handler),
            )
            .route(
                "/api/v1/media-servers/jellyfin/users",
                post(list_jellyfin_users_handler),
            )
            .route(
                "/api/v1/media-servers/plex/pin",
                post(start_plex_pin_auth_handler),
            )
            .route(
                "/api/v1/media-servers/plex/pin/{pin_id}",
                get(poll_plex_pin_auth_handler),
            )
            .route(
                "/api/v1/media-servers/plex/complete",
                post(complete_plex_pin_server_handler),
            )
            .route(
                "/api/v1/media-servers/{server_uid}/libraries",
                get(list_media_server_libraries_handler),
            )
            .route(
                "/api/v1/media-servers/{server_uid}/libraries/{library_id}/series",
                get(list_media_server_series_handler),
            )
            .route(
                "/api/v1/media-servers/{server_uid}/series/{series_id}",
                get(get_media_server_series_detail_handler),
            )
            .route(
                "/api/v1/media-servers/{server_uid}/poster/{item_id}",
                get(get_media_server_poster_handler),
            )
            .route(
                "/api/v1/media-servers/import",
                post(import_media_server_series_handler),
            )
            .route(
                "/api/v1/media-servers/works/{work_uid}/refresh",
                post(refresh_media_server_work_handler),
            )
            .route(
                "/api/v1/media-servers/units/{unit_uid}/playback",
                post(prepare_media_server_playback_handler),
            )
            .route(
                "/api/v1/media-servers/units/{unit_uid}/subtitles/fetch",
                post(fetch_media_server_subtitle_handler),
            )
            .route(
                "/api/v1/media-servers/units/{unit_uid}/progress",
                post(report_media_server_progress_handler),
            )
            .route(
                "/api/v1/jimaku/config",
                get(get_jimaku_config_handler).put(save_jimaku_config_handler),
            )
            .route(
                "/api/v1/jimaku/test",
                post(test_jimaku_connection_handler),
            )
            .route(
                "/api/v1/jimaku/search",
                post(search_jimaku_entries_handler),
            )
            .route(
                "/api/v1/jimaku/entries/{entry_id}/files",
                get(list_jimaku_entry_files_handler),
            )
            .route(
                "/api/v1/jimaku/inspect-archive",
                post(inspect_jimaku_archive_handler),
            )
            .route(
                "/api/v1/jimaku/download",
                post(download_jimaku_subtitle_handler),
            )
            .route(
                "/api/v1/mpv/plugins",
                get(get_mpv_plugins_overview_handler),
            )
            .route(
                "/api/v1/mpv/plugins/config",
                put(update_mpv_plugins_config_handler),
            )
            .route(
                "/api/v1/mpv/plugins/install",
                post(install_mpv_plugin_handler),
            )
            .route(
                "/api/v1/mpv/plugins/{plugin_id}/enabled",
                put(set_mpv_plugin_enabled_handler),
            )
            .route(
                "/api/v1/mpv/plugins/{plugin_id}",
                delete(uninstall_mpv_plugin_handler),
            )
            .route(
                "/api/v1/mpv/script-opts/{name}",
                get(get_mpv_script_opt_handler).put(save_mpv_script_opt_handler),
            )
            .route(
                "/api/v1/units/{uid}/epub/resource",
                get(read_unit_epub_resource_query_handler),
            )
            .route(
                "/api/v1/units/{uid}/epub/assets/{*asset_path}",
                get(read_unit_epub_asset_path_handler),
            )
            .route(
                "/api/v1/units/{uid}/epub/search",
                get(search_unit_epub_handler),
            )
            .route(
                "/api/v1/epub/import/inspect-upload",
                post(inspect_uploaded_epub_handler)
                    .layer(DefaultBodyLimit::max(crate::media_assets::MAX_MANAGED_UPLOAD_BYTES)),
            )
            .route(
                "/api/v1/epub/import/inspect-path",
                post(inspect_local_epub_handler),
            )
            .route(
                "/api/v1/epub/import/upload",
                post(import_uploaded_epub_handler)
                    .layer(DefaultBodyLimit::max(crate::media_assets::MAX_MANAGED_UPLOAD_BYTES)),
            )
            .route("/api/v1/epub/import/path", post(import_local_epub_handler))
            .route("/api/v1/units/{uid}/manga", get(open_unit_manga_handler))
            .route(
                "/api/v1/units/{uid}/manga/pages/{page_index}",
                get(read_unit_manga_page_handler),
            )
            .route(
                "/api/v1/units/{uid}/manga/search",
                get(search_unit_manga_handler),
            )
            .route(
                "/api/v1/units/{uid}/manga/mokuro/upload",
                post(attach_unit_uploaded_mokuro_handler)
                    .layer(DefaultBodyLimit::max(crate::manga::MAX_MANGA_MOKURO_BYTES)),
            )
            .route(
                "/api/v1/units/{uid}/manga/mokuro/path",
                post(attach_unit_local_mokuro_handler),
            )
            .route(
                "/api/v1/units/{uid}/manga/mokuro",
                axum::routing::delete(detach_unit_mokuro_handler),
            )
            .route(
                "/api/v1/manga/import/inspect-upload",
                post(inspect_uploaded_manga_handler)
                    .layer(DefaultBodyLimit::max(crate::media_assets::MAX_MANAGED_UPLOAD_BYTES)),
            )
            .route(
                "/api/v1/manga/import/inspect-path",
                post(inspect_local_manga_handler),
            )
            .route(
                "/api/v1/manga/import/upload",
                post(import_uploaded_manga_handler)
                    .layer(DefaultBodyLimit::max(crate::media_assets::MAX_MANAGED_UPLOAD_BYTES)),
            )
            .route("/api/v1/manga/import/path", post(import_local_manga_handler))
            .route("/api/v1/manga/catalog", get(fetch_mokuro_catalog_handler))
            .route(
                "/api/v1/manga/catalog/series",
                get(fetch_mokuro_series_detail_handler),
            )
            .route(
                "/api/v1/manga/catalog/resolve-url",
                post(resolve_mokuro_catalog_url_handler),
            )
            .route(
                "/api/v1/manga/catalog/import-volume",
                post(import_mokuro_catalog_volume_handler),
            )
            .route(
                "/api/v1/dictionary/config",
                get(get_dictionary_config_handler).put(update_dictionary_config_handler),
            )
            .route(
                "/api/v1/dictionary/test",
                post(test_dictionary_connection_handler),
            )
            .route(
                "/api/v1/dictionary/lookup",
                post(lookup_dictionary_terms_handler),
            )
            .route(
                "/api/v1/dictionary/mine",
                post(mine_dictionary_entry_handler)
                    .layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
            )
            .route(
                "/api/v1/dictionary/update-last-card",
                post(update_last_anki_card_handler)
                    .layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
            )
            .route("/api/v1/watch/shelf", get(list_watch_shelf_handler))
            .route(
                "/api/v1/watch/annotate-cues",
                post(annotate_subtitle_cues_handler),
            )
            .route(
                "/api/v1/watch/mining-settings",
                get(get_watch_mining_settings_handler).put(update_watch_mining_settings_handler),
            )
            .route(
                "/api/v1/watch/cue-audio",
                post(extract_cue_audio_handler),
            )
            .route(
                "/api/v1/watch/cue-avif",
                post(capture_cue_avif_handler),
            )
            .route(
                "/api/v1/units/{uid}/subtitles",
                get(get_unit_subtitles_handler).post(attach_unit_subtitle_handler),
            )
            .route(
                "/api/v1/units/{uid}/subtitles/embedded",
                post(extract_embedded_unit_subtitle_handler),
            )
            .route(
                "/api/v1/video/capabilities",
                get(get_video_backend_capabilities_handler),
            )
            .route(
                "/api/v1/units/{uid}/video-stream",
                get(resolve_unit_video_stream_handler),
            )
            .route(
                "/api/v1/video/units/{uid}/stream",
                get(resolve_unit_video_stream_handler),
            )
            .route(
                "/api/v1/video/import/local",
                post(import_local_video_handler),
            )
            .route(
                "/api/v1/video/folder/scan",
                post(scan_local_video_folder_handler),
            )
            .route(
                "/api/v1/video/folder/import",
                post(import_scanned_video_shows_handler),
            )
            .route(
                "/api/v1/video/ytdlp/status",
                get(check_ytdlp_status_handler),
            )
            .route(
                "/api/v1/video/youtube/inspect",
                post(inspect_youtube_url_handler),
            )
            .route(
                "/api/v1/video/youtube/import",
                post(import_youtube_video_handler),
            )
            .route(
                "/api/v1/dictionary/embedded/status",
                get(get_embedded_hachidori_status_handler),
            )
            .route(
                "/api/v1/dictionary/embedded/install",
                post(install_embedded_hachidori_handler),
            )
            .route(
                "/api/v1/dictionary/embedded/import-zip",
                post(import_embedded_hachidori_zip_handler)
                    .layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
            )
            .route(
                "/api/v1/dictionary/embedded",
                delete(uninstall_embedded_hachidori_handler),
            )
            .nest_service(
                "/hachidori",
                crate::hachidori::build_hachidori_router(
                    crate::hachidori::ext_dir_for(&state.hachidori_root),
                    state.db.clone(),
                    state.telemetry.clone(),
                    state.hachidori_token.clone(),
                    "/hachidori".to_string(),
                ),
            )
            .route(
                "/api/v1/hoshi-android/config",
                get(get_hoshi_android_config_handler).put(update_hoshi_android_config_handler),
            )
            .route(
                "/api/v1/hoshi-android/preview",
                post(preview_hoshi_android_sync_handler),
            )
            .route(
                "/api/v1/hoshi-android/sync",
                post(run_hoshi_android_sync_handler),
            )
            .route(
                "/api/v1/hoshi-android/import-archive",
                post(import_hoshi_android_archive_handler)
                    .layer(DefaultBodyLimit::max(96 * 1024 * 1024)),
            )
            .route(
                "/api/v1/hoshi-android/export-archive",
                post(export_hoshi_android_archive_handler),
            )
            // Kyaru Connect routes
            .route("/api/v1/connect/status", get(get_connect_status_handler))
            .route("/api/v1/connect/config", put(update_connect_config_handler))
            .route(
                "/api/v1/connect/host/ticket",
                post(create_connect_pairing_ticket_handler),
            )
            .route(
                "/api/v1/connect/host/approve",
                post(respond_connect_pairing_request_handler),
            )
            .route(
                "/api/v1/connect/host/clients/{device_id}",
                delete(revoke_connect_client_handler),
            )
            .route(
                "/api/v1/connect/host/regenerate-cert",
                post(regenerate_connect_host_cert_handler),
            )
            .route(
                "/api/v1/connect/client/discover",
                get(discover_connect_lan_hosts_handler),
            )
            .route(
                "/api/v1/connect/client/pair-uri",
                post(pair_connect_with_uri_handler),
            )
            .route(
                "/api/v1/connect/client/pair-request",
                post(request_connect_pairing_handler),
            )
            .route(
                "/api/v1/connect/client/pair-poll",
                post(poll_connect_pairing_handler),
            )
            .route(
                "/api/v1/connect/client/pair-pin",
                post(complete_connect_pin_pairing_handler),
            )
            .route(
                "/api/v1/connect/client/select-host",
                post(switch_connect_host_handler),
            )
            .route(
                "/api/v1/connect/client/hosts/{host_id}",
                delete(remove_connect_host_handler),
            )
            .route(
                "/api/v1/connect/client/sync-now",
                post(run_connect_sync_now_handler),
            )
            .route(
                "/api/v1/connect/client/refresh-watch",
                post(refresh_connect_watch_shelf_handler),
            )
            .route(
                "/api/v1/connect/client/video/{unit_uid}/download",
                post(download_connect_video_handler),
            )
            .route(
                "/api/v1/connect/client/dictionary/lookup",
                post(lookup_connect_host_dictionary_handler),
            )
            .route(
                "/api/v1/connect/host/dictionary/respond",
                post(respond_connect_dictionary_lookup_handler),
            );
    }

    router
        .layer(DefaultBodyLimit::max(MAX_JSON_BODY_BYTES))
        .layer(middleware::from_fn_with_state(opts, guard_http_request))
        .with_state(state)
}

fn is_lan_or_loopback_ip(ip: IpAddr) -> bool {
    if ip.is_loopback() {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private()
                || v4.is_link_local()
                // 100.64.0.0/10 (CGNAT / Tailscale)
                || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            // fc00::/7 (ULA) or fe80::/10 (link-local)
            (seg[0] & 0xfe00) == 0xfc00 || (seg[0] & 0xffc0) == 0xfe80
        }
    }
}

fn is_valid_host(raw_host: &str, allow_lan: bool) -> bool {
    let host_only = if let Some(rest) = raw_host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        raw_host.split(':').next().unwrap_or("")
    };

    if host_only.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Ok(ip) = host_only.parse::<IpAddr>() {
        return if allow_lan {
            is_lan_or_loopback_ip(ip)
        } else {
            ip.is_loopback()
        };
    }
    false
}

fn has_csrf_proof(req: &Request) -> bool {
    let headers = req.headers();
    for name in ["x-kyaru-api", "x-kechimochi-api"] {
        if let Some(val) = headers.get(name).and_then(|v| v.to_str().ok()) {
            if !val.trim().is_empty() {
                return true;
            }
        }
    }
    if let Some(ct) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    {
        let media_type = ct.split(';').next().unwrap_or("").trim();
        if media_type.eq_ignore_ascii_case("application/json") {
            return true;
        }
    }
    false
}

async fn guard_http_request(
    State(opts): State<WebApiOptions>,
    req: Request,
    next: Next,
) -> Response {
    if let Some(host_val) = req.headers().get(header::HOST) {
        let Ok(host_str) = host_val.to_str() else {
            return (
                StatusCode::FORBIDDEN,
                Json(ErrorBody {
                    error: "Invalid Host header".to_string(),
                }),
            )
                .into_response();
        };
        if !is_valid_host(host_str.trim(), opts.allow_lan) {
            return (
                StatusCode::FORBIDDEN,
                Json(ErrorBody {
                    error: "Forbidden Host header".to_string(),
                }),
            )
                .into_response();
        }
    }

    let is_mutation = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    if is_mutation && !has_csrf_proof(&req) {
        return (
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Mutating requests require Content-Type: application/json or X-Kyaru-API: 1"
                    .to_string(),
            }),
        )
            .into_response();
    }

    next.run(req).await
}

async fn health() -> impl IntoResponse {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn get_system_theme_palette_handler() -> impl IntoResponse {
    Json(crate::theme::load_system_theme_palette())
}

async fn get_library_snapshot(
    State(state): State<AppState>,
    Query(req): Query<LibrarySnapshotRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let snap = state
        .db
        .read(move |conn| library::get_library_snapshot(conn, &req))
        .await?;
    Ok(Json(snap))
}

async fn get_work_detail(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let mut detail = state
        .db
        .read(move |conn| library::get_work_detail(conn, &uid))
        .await?;
    if state.allow_lan {
        media_assets::sanitize_work_detail_for_lan(&mut detail);
    }
    Ok(Json(detail))
}

async fn create_work(
    State(state): State<AppState>,
    Json(input): Json<CreateWorkInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let created = state
        .db
        .write(DbPriority::High, move |conn| {
            library::create_work(conn, &device_id, input)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn update_work(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(mut input): Json<UpdateWorkInput>,
) -> Result<impl IntoResponse, ApiError> {
    input.uid = uid;
    let device_id = state.db.device_id().to_string();
    let mut updated = state
        .db
        .write(DbPriority::High, move |conn| {
            library::update_work(conn, &device_id, input)
        })
        .await?;
    if state.allow_lan {
        media_assets::sanitize_work_detail_for_lan(&mut updated);
    }
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(Json(updated))
}

async fn apply_metadata_import(
    State(state): State<AppState>,
    Json(input): Json<ApplyMetadataImportInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let mut detail = state
        .db
        .write(DbPriority::Normal, move |conn| {
            library::apply_metadata_import(conn, &device_id, input)
        })
        .await?;
    if state.allow_lan {
        media_assets::sanitize_work_detail_for_lan(&mut detail);
    }
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(Json(detail))
}

async fn delete_work(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let uid_for_db = uid.clone();
    let store = state.media_assets.clone();
    state
        .db
        .write(DbPriority::High, move |conn| {
            library::delete_work(conn, &uid_for_db)?;
            let _ = store.prune_unreferenced_managed_from_db(conn);
            Ok(())
        })
        .await?;
    state.telemetry.notify_work_deleted(&uid);
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(StatusCode::NO_CONTENT)
}

async fn merge_works(
    State(state): State<AppState>,
    Json(input): Json<MergeWorksInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let store = state.media_assets.clone();
    let mut result = state
        .db
        .write(DbPriority::High, move |conn| {
            let merged = library::merge_works(conn, &device_id, input)?;
            let _ = store.prune_unreferenced_managed_from_db(conn);
            Ok(merged)
        })
        .await?;
    state
        .telemetry
        .notify_work_deleted(&result.merged_source_work_uid);
    if state.allow_lan {
        for unit in &mut result.target_work.units {
            media_assets::sanitize_unit_for_lan(unit);
        }
    }
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(Json(result))
}

async fn upsert_unit(
    State(state): State<AppState>,
    Path(work_uid): Path<String>,
    Json(mut input): Json<UpsertUnitInput>,
) -> Result<impl IntoResponse, ApiError> {
    input.work_uid = work_uid;
    let device_id = state.db.device_id().to_string();
    let mut unit = state
        .db
        .write(DbPriority::High, move |conn| {
            library::upsert_unit(conn, &device_id, input)
        })
        .await?;
    if state.allow_lan {
        media_assets::sanitize_unit_for_lan(&mut unit);
    }
    Ok(Json(unit))
}

async fn delete_unit(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let store = state.media_assets.clone();
    state
        .db
        .write(DbPriority::High, move |conn| {
            library::delete_unit(conn, &uid)?;
            let _ = store.prune_unreferenced_managed_from_db(conn);
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_tags(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let tags = state.db.read(library::list_tags).await?;
    Ok(Json(tags))
}

async fn create_tag(
    State(state): State<AppState>,
    Json(input): Json<CreateTagInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let tag = state
        .db
        .write(DbPriority::High, move |conn| {
            library::create_tag(conn, &device_id, input)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(tag)))
}

async fn delete_tag(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    state
        .db
        .write(DbPriority::High, move |conn| {
            library::delete_tag(conn, &uid)
        })
        .await?;
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(StatusCode::NO_CONTENT)
}

async fn set_work_tags(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(body): Json<SetTagsBody>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    state
        .db
        .write(DbPriority::High, move |conn| {
            library::set_work_tags(conn, &device_id, &uid, &body.tag_uids)
        })
        .await?;
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(StatusCode::NO_CONTENT)
}

async fn proxy_fetch(
    Json(body): Json<ProxyFetchBody>,
) -> Result<impl IntoResponse, ProxyApiError> {
    let text =
        remote_fetch::fetch_public_text(&body.url, body.method, body.body, body.headers).await?;
    Ok(Json(serde_json::json!({ "text": text })))
}

async fn download_cover(
    State(state): State<AppState>,
    Json(body): Json<DownloadCoverBody>,
) -> Result<impl IntoResponse, ProxyApiError> {
    let bytes = remote_fetch::fetch_public_bytes(
        &body.url,
        FetchMethod::Get,
        None,
        body.headers,
        MAX_BINARY_BYTES,
    )
    .await?;
    let covers = state.covers.clone();
    let sha256 = tokio::task::spawn_blocking(move || covers.store_bytes(&bytes))
        .await
        .map_err(|e| FetchError::Network(e.to_string()))??;
    Ok(Json(serde_json::json!({ "sha256": sha256 })))
}

async fn upload_cover(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<impl IntoResponse, ProxyApiError> {
    let covers = state.covers.clone();
    let sha256 = tokio::task::spawn_blocking(move || covers.store_bytes(&body))
        .await
        .map_err(|e| FetchError::Network(e.to_string()))??;
    Ok(Json(serde_json::json!({ "sha256": sha256 })))
}

#[derive(Deserialize)]
struct WorkSessionsQuery {
    limit: Option<usize>,
}

async fn list_work_sessions_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Query(query): Query<WorkSessionsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let limit = query.limit.unwrap_or(50);
    let rows = state
        .db
        .read(move |conn| list_work_sessions(conn, &uid, limit))
        .await?;
    Ok(Json(rows))
}

async fn get_library_ui_prefs_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let prefs = state.db.read(library::load_library_ui_prefs).await?;
    Ok(Json(prefs))
}

async fn save_library_ui_prefs_handler(
    State(state): State<AppState>,
    Json(prefs): Json<LibraryUiPreferences>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let saved = state
        .db
        .write(DbPriority::Normal, move |conn| {
            library::save_library_ui_prefs(conn, &device_id, &prefs)
        })
        .await?;
    Ok(Json(saved))
}

async fn get_portable_ui_prefs_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let prefs = state.db.read(library::load_portable_ui_prefs).await?;
    Ok(Json(prefs))
}

async fn save_portable_ui_prefs_handler(
    State(state): State<AppState>,
    Json(prefs): Json<std::collections::BTreeMap<String, serde_json::Value>>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let saved = state
        .db
        .write(DbPriority::Normal, move |conn| {
            library::save_portable_ui_prefs(conn, &device_id, &prefs)
        })
        .await?;
    Ok(Json(saved))
}

async fn preview_cover(
    Json(body): Json<DownloadCoverBody>,
) -> Result<impl IntoResponse, ProxyApiError> {
    let bytes = remote_fetch::fetch_public_bytes(
        &body.url,
        FetchMethod::Get,
        None,
        body.headers,
        MAX_BINARY_BYTES,
    )
    .await?;
    let data_url = tokio::task::spawn_blocking(move || CoverStore::bytes_to_preview_data_url(&bytes))
        .await
        .map_err(|e| FetchError::Network(e.to_string()))??;
    Ok(Json(serde_json::json!({ "dataUrl": data_url })))
}

async fn get_cover(
    State(state): State<AppState>,
    Path(sha256): Path<String>,
) -> Result<Response, ProxyApiError> {
    let covers = state.covers.clone();
    let found = tokio::task::spawn_blocking(move || covers.read_cover(&sha256))
        .await
        .map_err(|e| FetchError::Network(e.to_string()))??;

    match found {
        Some((bytes, mime)) => Ok((
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            ],
            bytes,
        )
            .into_response()),
        None => Ok((StatusCode::NOT_FOUND, "Cover not found").into_response()),
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ReadingEventPayload {
    Batch { events: Vec<ReadingEventInput> },
    Single(Box<ReadingEventInput>),
}

async fn ingest_reading(
    State(state): State<AppState>,
    Json(payload): Json<ReadingEventPayload>,
) -> Result<impl IntoResponse, ApiError> {
    let events = match payload {
        ReadingEventPayload::Batch { events } => events,
        ReadingEventPayload::Single(ev) => vec![*ev],
    };
    let snap = state.telemetry.ingest_reading_events(events).await?;
    Ok(Json(snap))
}

async fn ingest_heartbeat(
    State(state): State<AppState>,
    Json(hb): Json<HeartbeatEventInput>,
) -> Result<impl IntoResponse, ApiError> {
    let snap = state.telemetry.ingest_heartbeat(hb).await?;
    Ok(Json(snap))
}

async fn ingest_break(
    State(state): State<AppState>,
    Json(br): Json<BreakEventInput>,
) -> Result<impl IntoResponse, ApiError> {
    let snap = state.telemetry.ingest_break(br).await?;
    Ok(Json(snap))
}

async fn ingest_lookup(
    State(state): State<AppState>,
    Json(lk): Json<LookupEventInput>,
) -> Result<impl IntoResponse, ApiError> {
    let snap = state.telemetry.ingest_lookup(lk).await?;
    Ok(Json(snap))
}

async fn ingest_mining(
    State(state): State<AppState>,
    Json(mn): Json<MiningEventInput>,
) -> Result<impl IntoResponse, ApiError> {
    let snap = state.telemetry.ingest_mining(mn).await?;
    Ok(Json(snap))
}

const SAFE_ANKI_ACTIONS: &[&str] = &[
    "version",
    "deckNames",
    "modelNames",
    "modelFieldNames",
    "findNotes",
    "notesInfo",
    "canAddNotes",
    "canAddNotesWithErrorDetail",
    "addNote",
    "storeMediaFile",
    "updateNoteFields",
    "guiBrowse",
];

async fn anki_proxy(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> Result<Response, ApiError> {
    let action = body.get("action").and_then(|v| v.as_str()).unwrap_or("");
    if state.scope == ApiScope::Automation
        && !SAFE_ANKI_ACTIONS.contains(&action)
        && !crate::hachidori::is_safe_anki_action_payload(&body)
    {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: format!("AnkiConnect action '{action}' is not permitted in automation scope"),
            }),
        )
            .into_response());
    }
    let anki_cfg = state.db.read(crate::anki::AnkiSyncConfig::load).await?;
    let endpoint = crate::anki::validate_anki_endpoint(&anki_cfg.endpoint)?;
    let payload_str = serde_json::to_string(&body)
        .map_err(|e| DbError::Validation(format!("Invalid JSON payload: {e}")))?;
    let resp = state
        .http_client
        .post(&endpoint)
        .header(header::CONTENT_TYPE, "application/json")
        .body(payload_str)
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("AnkiConnect unreachable: {e}")))?;

    let status = resp.status();
    let resp_bytes = resp
        .bytes()
        .await
        .map_err(|e| DbError::Validation(format!("Invalid AnkiConnect response: {e}")))?;
    let json_val: serde_json::Value = serde_json::from_slice(&resp_bytes)
        .map_err(|e| DbError::Validation(format!("Invalid AnkiConnect JSON: {e}")))?;

    if status.is_success() && action == "addNote" {
        if let Some(note_id) = json_val.get("result").and_then(|v| v.as_i64()) {
            let raw_headword = body
                .pointer("/params/note/fields")
                .and_then(|f| f.as_object())
                .and_then(|m| {
                    m.get("Word")
                        .or_else(|| m.get("Expression"))
                        .or_else(|| m.get("TargetWord"))
                        .or_else(|| m.values().next())
                })
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let headword = crate::anki::strip_anki_html_headword(raw_headword);
            let has_audio = body
                .pointer("/params/note/audio")
                .and_then(|v| v.as_array())
                .is_some_and(|a| !a.is_empty());
            let has_screenshot = body
                .pointer("/params/note/picture")
                .and_then(|v| v.as_array())
                .is_some_and(|a| !a.is_empty());

            let _ = state
                .telemetry
                .ingest_mining(MiningEventInput {
                    event_uid: None,
                    work_uid: None,
                    title: None,
                    variant: None,
                    category: None,
                    unit_uid: None,
                    unit_number_label: None,
                    reading_event_uid: None,
                    lookup_event_uid: None,
                    anki_note_id: Some(note_id),
                    headword,
                    reading: None,
                    has_audio,
                    has_screenshot,
                    timestamp_ms: None,
                })
                .await;
        }
    }

    Ok((status, Json(json_val)).into_response())
}

async fn get_live_stats(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let snap = state.telemetry.get_live_stats().await?;
    Ok(Json(snap))
}

async fn ws_live_stats(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_live_ws(socket, state))
}

async fn handle_live_ws(mut socket: WebSocket, state: AppState) {
    if let Ok(initial) = state.telemetry.get_live_stats().await {
        if let Ok(txt) = serde_json::to_string(&initial) {
            if socket.send(Message::Text(txt.into())).await.is_err() {
                return;
            }
        }
    }
    let mut rx = state.telemetry.subscribe();
    while let Ok(snap) = rx.recv().await {
        if let Ok(txt) = serde_json::to_string(&snap) {
            if socket.send(Message::Text(txt.into())).await.is_err() {
                break;
            }
        }
    }
}

async fn dashboard_snapshot(
    State(state): State<AppState>,
    Query(filter): Query<DashboardFilterRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let now = chrono::Utc::now().timestamp_millis();
    let snap = state
        .db
        .read(move |conn| get_dashboard_snapshot(conn, now, &filter))
        .await?;
    Ok(Json(snap))
}

async fn dashboard_range(
    State(state): State<AppState>,
    Json(req): Json<DashboardRangeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state
        .db
        .read(move |conn| get_dashboard_range(conn, &req))
        .await?;
    Ok(Json(res))
}

async fn get_work_telemetry_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state
        .db
        .read(move |conn| get_work_telemetry(conn, &uid))
        .await?;
    Ok(Json(res))
}

async fn create_manual_session(
    State(state): State<AppState>,
    Json(input): Json<ManualSessionInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let (summary, stale_date) = state
        .db
        .write(DbPriority::High, move |conn| {
            log_manual_session(conn, &device_id, input)
        })
        .await?;
    if stale_date.is_some() {
        let db_bg = state.db.clone();
        tokio::spawn(async move {
            let _ = rebuild_stale_rollups(&db_bg).await;
        });
    }
    Ok((StatusCode::CREATED, Json(summary)))
}

async fn delete_session_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let uid_for_db = uid.clone();
    let stale_date = state
        .db
        .write(DbPriority::High, move |conn| delete_session(conn, &uid_for_db))
        .await?;
    state.telemetry.notify_session_deleted(&uid);
    if stale_date.is_some() {
        let db_bg = state.db.clone();
        tokio::spawn(async move {
            let _ = rebuild_stale_rollups(&db_bg).await;
        });
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TelemetryConfigResponse {
    config: TelemetryConfig,
    http_server_status: HttpServerStatus,
}

async fn get_telemetry_config_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let config = state.db.read(load_telemetry_config).await?;
    Ok(Json(TelemetryConfigResponse {
        http_server_status: HttpServerStatus {
            running: true,
            bind_addr: None,
            scope: config.http_api_scope.clone(),
            last_error: None,
        },
        config,
    }))
}

async fn get_linguistics_snapshot_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::nlp::LinguisticsQueryRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let snap = state.db.get_linguistics_snapshot_cached(req).await?;
    Ok(Json(snap))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KanjiDetailQuery {
    #[serde(default)]
    work_uid: Option<String>,
}

async fn get_kanji_detail_handler(
    State(state): State<AppState>,
    Path(character): Path<String>,
    Query(query): Query<KanjiDetailQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let detail = state
        .db
        .read(move |conn| {
            crate::nlp::get_kanji_detail(conn, &character, query.work_uid.as_deref(), 20)
        })
        .await?;
    Ok(Json(detail))
}

async fn run_nlp_backfill_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let res = if let Some(worker) = state.telemetry.nlp_worker() {
        worker.backfill_untokenized(1000).await?
    } else {
        crate::nlp::NlpWorker::spawn(state.db.clone())
            .backfill_untokenized(1000)
            .await?
    };
    Ok(Json(res))
}

async fn get_anki_config_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let cfg = state.db.read(crate::anki::AnkiSyncConfig::load).await?;
    Ok(Json(cfg))
}

async fn update_anki_config_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::anki::AnkiSyncConfig>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let cfg = state
        .db
        .write(DbPriority::Normal, move |conn| {
            input.save_preserving_sync_time(conn, &device_id)?;
            crate::anki::AnkiSyncConfig::load(conn)
        })
        .await?;
    Ok(Json(cfg))
}

async fn sync_anki_mirror_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let res = crate::anki::sync_anki_mirror(&state.db, &state.http_client).await?;
    Ok(Json(res))
}

async fn list_goals_handler(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let now = chrono::Utc::now().timestamp_millis();
    let list = state
        .db
        .read(move |conn| crate::goals::list_goals_with_progress(conn, now))
        .await?;
    Ok(Json(list))
}

async fn create_goal_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::goals::GoalInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    let list = state
        .db
        .write(DbPriority::High, move |conn| {
            crate::goals::create_goal(conn, &device_id, &input)?;
            crate::goals::list_goals_with_progress(conn, now)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(list)))
}

async fn update_goal_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(input): Json<crate::goals::GoalInput>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    let list = state
        .db
        .write(DbPriority::High, move |conn| {
            crate::goals::update_goal(conn, &device_id, &uid, &input)?;
            crate::goals::list_goals_with_progress(conn, now)
        })
        .await?;
    Ok(Json(list))
}

async fn delete_goal_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    state
        .db
        .write(DbPriority::High, move |conn| crate::goals::delete_goal(conn, &uid))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportBackupBody {
    zip_base64: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnalyzeCsvBody {
    csv_content: String,
}

async fn export_full_backup_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let res = crate::backup::export_full_backup(
        &state.db,
        &state.covers,
        state.sync.app_data_dir(),
    )
    .await?;
    Ok(Json(res))
}

async fn import_full_backup_handler(
    State(state): State<AppState>,
    Json(body): Json<ImportBackupBody>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Full database restore over HTTP is disabled when LAN access is enabled"
                    .to_string(),
            }),
        )
            .into_response());
    }
    let res = state
        .sync
        .restore_full_backup_base64(&body.zip_base64)
        .await?;
    state.epub_cache.clear();
    state.manga_cache.clear();
    Ok(Json(res).into_response())
}

async fn export_media_csv_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state
        .db
        .read(crate::csv_import::export_media_csv)
        .await?;
    Ok(Json(res))
}

async fn analyze_media_csv_handler(
    State(state): State<AppState>,
    Json(body): Json<AnalyzeCsvBody>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state
        .db
        .read(move |conn| crate::csv_import::analyze_media_csv(conn, &body.csv_content))
        .await?;
    Ok(Json(res))
}

async fn apply_media_csv_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::csv_import::MediaCsvApplyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let res = state
        .db
        .write(DbPriority::High, move |conn| {
            crate::csv_import::apply_media_csv(conn, &device_id, &req)
        })
        .await?;
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(Json(res))
}

async fn analyze_activity_csv_handler(
    State(state): State<AppState>,
    Json(body): Json<AnalyzeCsvBody>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state
        .db
        .read(move |conn| crate::csv_import::analyze_activity_csv(conn, &body.csv_content))
        .await?;
    Ok(Json(res))
}

async fn apply_activity_csv_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::csv_import::ActivityCsvApplyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let res = state
        .db
        .write(DbPriority::High, move |conn| {
            crate::csv_import::apply_activity_csv(conn, &device_id, &req)
        })
        .await?;
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(Json(res))
}

async fn reject_local_folder_over_lan(state: &AppState) -> Result<Option<Response>, SyncApiError> {
    if state.allow_lan
        && state.sync.get_status().await?.config.transport_kind
            == crate::sync::SyncTransportKind::LocalFolder
    {
        return Ok(Some(
            (
                StatusCode::FORBIDDEN,
                Json(ErrorBody {
                    error: "Local folder sync operations over HTTP are disabled when LAN access is enabled"
                        .to_string(),
                }),
            )
                .into_response(),
        ));
    }
    Ok(None)
}

async fn get_sync_status_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, SyncApiError> {
    let mut status = state.sync.get_status().await?;
    if state.allow_lan {
        status.config.local_folder_path.clear();
        status.google_drive.custom_client_id.clear();
    }
    Ok(Json(status))
}

async fn update_sync_config_handler(
    State(state): State<AppState>,
    Json(cfg): Json<crate::sync::SyncConfigUpdate>,
) -> Result<Response, SyncApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Modifying sync configuration over HTTP is disabled when LAN access is enabled"
                    .to_string(),
            }),
        )
            .into_response());
    }
    let status = state.sync.update_config(cfg).await?;
    Ok(Json(status).into_response())
}

async fn test_sync_connection_handler(
    State(state): State<AppState>,
    Json(draft): Json<Option<crate::sync::SyncConfigUpdate>>,
) -> Result<Response, SyncApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Testing sync connections over HTTP is disabled when LAN access is enabled"
                    .to_string(),
            }),
        )
            .into_response());
    }
    let res = state.sync.test_connection(draft).await?;
    Ok(Json(res).into_response())
}

async fn run_sync_handler(
    State(state): State<AppState>,
) -> Result<Response, SyncApiError> {
    if let Some(resp) = reject_local_folder_over_lan(&state).await? {
        return Ok(resp);
    }
    let res = state.sync.run_sync().await?;
    Ok(Json(res).into_response())
}

async fn download_synced_unit_media_handler(
    State(state): State<AppState>,
    Path(unit_uid): Path<String>,
) -> Result<Response, SyncApiError> {
    if let Some(Ok(res)) = state.connect.try_download_synced_unit_media(&unit_uid).await {
        return Ok(Json(res).into_response());
    }
    if let Some(resp) = reject_local_folder_over_lan(&state).await? {
        return Ok(resp);
    }
    let res = state.sync.download_synced_unit_media(&unit_uid).await?;
    Ok(Json(res).into_response())
}

async fn replace_local_from_remote_handler(
    State(state): State<AppState>,
) -> Result<Response, SyncApiError> {
    if let Some(resp) = reject_local_folder_over_lan(&state).await? {
        return Ok(resp);
    }
    let res = state.sync.replace_local_from_remote().await?;
    Ok(Json(res).into_response())
}

async fn force_publish_local_handler(
    State(state): State<AppState>,
) -> Result<Response, SyncApiError> {
    if let Some(resp) = reject_local_folder_over_lan(&state).await? {
        return Ok(resp);
    }
    let res = state.sync.force_publish_local().await?;
    Ok(Json(res).into_response())
}

fn reject_gdrive_auth_over_lan(state: &AppState) -> Option<Response> {
    if state.allow_lan {
        return Some(
            (
                StatusCode::FORBIDDEN,
                Json(ErrorBody {
                    error: "Google Drive OAuth actions over HTTP are disabled when LAN access is enabled"
                        .to_string(),
                }),
            )
                .into_response(),
        );
    }
    None
}

async fn update_gdrive_oauth_config_handler(
    State(state): State<AppState>,
    Json(config): Json<crate::sync::GoogleDriveOAuthConfigUpdate>,
) -> Result<Response, SyncApiError> {
    if let Some(resp) = reject_gdrive_auth_over_lan(&state) {
        return Ok(resp);
    }
    let status = state.sync.update_google_drive_oauth_config(config).await?;
    Ok(Json(status).into_response())
}

async fn start_gdrive_auth_handler(
    State(state): State<AppState>,
) -> Result<Response, SyncApiError> {
    if let Some(resp) = reject_gdrive_auth_over_lan(&state) {
        return Ok(resp);
    }
    let started = state.sync.start_google_drive_auth(false).await?;
    Ok(Json(started).into_response())
}

async fn cancel_gdrive_auth_handler(
    State(state): State<AppState>,
) -> Result<Response, SyncApiError> {
    if let Some(resp) = reject_gdrive_auth_over_lan(&state) {
        return Ok(resp);
    }
    let status = state.sync.cancel_google_drive_auth().await?;
    Ok(Json(status).into_response())
}

async fn disconnect_gdrive_handler(
    State(state): State<AppState>,
) -> Result<Response, SyncApiError> {
    if let Some(resp) = reject_gdrive_auth_over_lan(&state) {
        return Ok(resp);
    }
    let status = state.sync.disconnect_google_drive().await?;
    Ok(Json(status).into_response())
}

async fn update_telemetry_config_handler(
    State(state): State<AppState>,
    Json(input): Json<TelemetryConfig>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let config = state
        .db
        .write(DbPriority::Normal, move |conn| {
            save_telemetry_config(conn, &device_id, &input)
        })
        .await?;
    state.telemetry.reset_cache();
    state.epub_cache.clear();
    state.manga_cache.clear();
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(Json(TelemetryConfigResponse {
        http_server_status: HttpServerStatus {
            running: true,
            bind_addr: None,
            scope: config.http_api_scope.clone(),
            last_error: None,
        },
        config,
    }))
}

#[derive(Deserialize)]
#[serde(untagged)]
enum BatchReadingBody {
    Array(Vec<ReadingEventInput>),
    Wrapped { events: Vec<ReadingEventInput> },
}

async fn ingest_reading_batch(
    State(state): State<AppState>,
    Json(body): Json<BatchReadingBody>,
) -> Result<impl IntoResponse, ApiError> {
    let events = match body {
        BatchReadingBody::Array(v) => v,
        BatchReadingBody::Wrapped { events } => events,
    };
    let snap = state.telemetry.ingest_reading_events(events).await?;
    Ok(Json(snap))
}

async fn search_sentences_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::nlp::SentenceSearchRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state
        .db
        .read(move |conn| crate::nlp::search_sentences(conn, &req))
        .await?;
    Ok(Json(res))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentenceContextQuery {
    #[serde(default)]
    radius: Option<usize>,
    #[serde(default)]
    familiarity_min_occurrences: Option<i64>,
}

async fn get_sentence_context_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Query(q): Query<SentenceContextQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let rad = q.radius.unwrap_or(2);
    let fam = q.familiarity_min_occurrences;
    let res = state
        .db
        .read(move |conn| crate::nlp::get_sentence_context(conn, &uid, rad, fam))
        .await?;
    Ok(Json(res))
}

async fn get_comprehension_summary_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::nlp::ComprehensionQueryRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state.db.get_comprehension_summary_cached(req).await?;
    Ok(Json(res))
}

async fn preview_sentence_cleanup_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::nlp::SentenceCleanupPreviewRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state
        .db
        .read(move |conn| crate::nlp::preview_sentence_cleanup(conn, &req))
        .await?;
    Ok(Json(res))
}

async fn bulk_modify_sentences_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::nlp::BulkSentenceActionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let db_path = state.db.path().to_path_buf();
    let device_id = state.db.device_id().to_string();
    let res = state
        .db
        .write(DbPriority::High, move |conn| {
            if req.action.trim() == "delete" && !req.sentence_uids.is_empty() {
                crate::db::priority_writer::create_pre_cleanup_backup(conn, &db_path);
            }
            crate::nlp::bulk_modify_sentences_conn(conn, &device_id, &req)
        })
        .await?;
    state.telemetry.reset_cache();
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(Json(res))
}

async fn export_sentences_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::nlp::SentenceExportRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let res = state
        .db
        .read(move |conn| crate::nlp::export_sentences(conn, &req))
        .await?;
    Ok(Json(res))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GsmPreviewBody {
    #[serde(default)]
    db_path: Option<String>,
    #[serde(default)]
    db_base64: Option<String>,
}

async fn preview_gsm_import_handler(
    State(state): State<AppState>,
    Json(body): Json<GsmPreviewBody>,
) -> Result<Response, ApiError> {
    if state.allow_lan && body.db_path.as_deref().is_some_and(|p| !p.trim().is_empty()) {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem dbPath is disabled when LAN access is enabled; upload the gsm.db file instead".to_string(),
            }),
        )
            .into_response());
    }
    let db_path = body.db_path;
    let db_base64 = body.db_base64;
    let lines = tokio::task::spawn_blocking(move || {
        crate::nlp::gsm_import::load_gsm_raw_lines(db_path.as_deref(), db_base64.as_deref())
    })
    .await
    .map_err(|e| DbError::Validation(format!("GSM reader task failed: {e}")))??;

    let res = state
        .db
        .read(move |conn| crate::nlp::gsm_import::preview_gsm_import_lines(conn, &lines))
        .await?;
    Ok(Json(res).into_response())
}

async fn apply_gsm_import_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::nlp::GsmImportApplyRequest>,
) -> Result<Response, ApiError> {
    if state.allow_lan && req.db_path.as_deref().is_some_and(|p| !p.trim().is_empty()) {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem dbPath is disabled when LAN access is enabled; upload the gsm.db file instead".to_string(),
            }),
        )
            .into_response());
    }
    let db_path = req.db_path;
    let db_base64 = req.db_base64;
    let lines = tokio::task::spawn_blocking(move || {
        crate::nlp::gsm_import::load_gsm_raw_lines(db_path.as_deref(), db_base64.as_deref())
    })
    .await
    .map_err(|e| DbError::Validation(format!("GSM reader task failed: {e}")))??;

    let device_id = state.db.device_id().to_string();
    let mappings = req.mappings;
    let (res, to_tokenize) = state
        .db
        .write(DbPriority::High, move |conn| {
            crate::nlp::gsm_import::apply_gsm_import_lines_conn(
                conn,
                &device_id,
                &mappings,
                &lines,
            )
        })
        .await?;
    if !to_tokenize.is_empty() {
        if let Some(worker) = state.telemetry.nlp_worker() {
            worker.spawn_drain_untokenized();
        }
    }
    let db_bg = state.db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(Json(res).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BindLocalMediaBody {
    local_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BindStreamMediaBody {
    stream_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelinkMediaFolderBody {
    folder_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadMediaQuery {
    #[serde(default)]
    file_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContinueImmersionQuery {
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveUnitProgressHttpBody {
    progress: UnitReaderProgress,
    #[serde(default)]
    mark_opened: bool,
    #[serde(default)]
    auto_set_ongoing: bool,
}

fn decode_percent_utf8_http(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn stream_file_range_response(
    status: StatusCode,
    mime: &'static str,
    file: tokio::fs::File,
    content_len: u64,
    content_range: Option<String>,
) -> Response {
    let reader = file.take(content_len);
    let body_stream = stream::try_unfold(reader, |mut r| async move {
        let mut buf = vec![0u8; HTTP_STREAM_CHUNK_BYTES];
        let n = r.read(&mut buf).await?;
        if n == 0 {
            Ok::<_, std::io::Error>(None)
        } else {
            buf.truncate(n);
            Ok(Some((Bytes::from(buf), r)))
        }
    });

    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, content_len.to_string());
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    builder
        .body(Body::from_stream(body_stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn stream_or_head_unit_media_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let unit = state
        .db
        .read(move |conn| crate::db::library::get_unit_by_uid(conn, &uid))
        .await?;

    let uid_for_ms = unit.uid.clone();
    if let Some(raw_uri) = unit.media_asset_uri.as_deref() {
        if crate::media_server::is_media_server_uri(raw_uri) {
            return Ok(proxy_web_media_server_unit(&state, &uid_for_ms, method, &headers).await);
        }
        if media_assets::is_remote_stream_uri(raw_uri) {
            return Ok(Response::builder()
                .status(StatusCode::TEMPORARY_REDIRECT)
                .header(header::LOCATION, raw_uri.trim())
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::TEMPORARY_REDIRECT.into_response()));
        }
    }

    let Some(path) = media_assets::resolve_unit_backing_file(&unit, &state.media_assets)? else {
        return Ok((StatusCode::NOT_FOUND, "No media asset bound to this unit").into_response());
    };

    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(_) => {
            return Ok((StatusCode::NOT_FOUND, "Bound media file not found on disk").into_response())
        }
    };
    let meta = file.metadata().await.map_err(DbError::Io)?;
    if !meta.is_file() {
        return Ok((StatusCode::NOT_FOUND, "Bound media path is not a file").into_response());
    }

    let total_len = meta.len();
    let mime = media_assets::infer_mime_fallback(&path.to_string_lossy());

    if let Some(raw_range) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        let spec = match media_assets::parse_single_byte_range(raw_range, total_len) {
            Ok(s) => s,
            Err(ByteRangeError::Malformed) | Err(ByteRangeError::Unsatisfiable) => {
                return Ok(Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
                    .header(header::ACCEPT_RANGES, "bytes")
                    .body(Body::empty())
                    .unwrap_or_else(|_| StatusCode::RANGE_NOT_SATISFIABLE.into_response()));
            }
        };

        let len = spec.end_inclusive.saturating_sub(spec.start).saturating_add(1);
        let content_range = format!("bytes {}-{}/{total_len}", spec.start, spec.end_inclusive);

        if method == Method::HEAD {
            return Ok(Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_RANGE, content_range)
                .header(header::CONTENT_LENGTH, len.to_string())
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::PARTIAL_CONTENT.into_response()));
        }

        file.seek(std::io::SeekFrom::Start(spec.start))
            .await
            .map_err(DbError::Io)?;
        return Ok(stream_file_range_response(
            StatusCode::PARTIAL_CONTENT,
            mime,
            file,
            len,
            Some(content_range),
        )
        .await);
    }

    if method == Method::HEAD {
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, total_len.to_string())
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::OK.into_response()));
    }

    Ok(stream_file_range_response(StatusCode::OK, mime, file, total_len, None).await)
}

async fn inspect_unit_media_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let store = state.media_assets.clone();
    let uid_c = uid.clone();
    let local_res = state
        .db
        .read(move |conn| media_assets::inspect_unit_asset(conn, &store, &uid_c))
        .await;
    let mut info = match local_res {
        Ok(info) if info.exists && info.media_asset_uri.is_some() => info,
        Ok(info) => match state.connect.inspect_remote_video_asset(&uid).await? {
            Some(remote) => remote,
            None => info,
        },
        Err(DbError::NotFound(_)) => match state.connect.inspect_remote_video_asset(&uid).await? {
            Some(remote) => remote,
            None => return Err(ApiError(DbError::NotFound(format!("Unit '{uid}' not found")))),
        },
        Err(err) => return Err(ApiError(err)),
    };
    if state.allow_lan {
        media_assets::sanitize_media_asset_info_for_lan(&mut info);
    }
    Ok(Json(info))
}

async fn bind_unit_local_media_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(body): Json<BindLocalMediaBody>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem media binding is disabled when LAN access is enabled; upload the file instead".to_string(),
            }),
        )
            .into_response());
    }
    let info = media_assets::bind_unit_local_path(
        &state.db,
        &state.media_assets,
        &uid,
        &body.local_path,
    )
    .await?;
    state.epub_cache.invalidate_unit(&uid);
    state.manga_cache.invalidate_unit(&uid);
    Ok(Json(info).into_response())
}

async fn bind_unit_stream_media_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(body): Json<BindStreamMediaBody>,
) -> Result<impl IntoResponse, ApiError> {
    let mut info = media_assets::bind_unit_stream_url(
        &state.db,
        &state.media_assets,
        &uid,
        &body.stream_url,
    )
    .await?;
    state.epub_cache.invalidate_unit(&uid);
    state.manga_cache.invalidate_unit(&uid);
    if state.allow_lan {
        media_assets::sanitize_media_asset_info_for_lan(&mut info);
    }
    Ok(Json(info))
}

async fn upload_unit_media_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Query(query): Query<UploadMediaQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let raw_name = query
        .file_name
        .or_else(|| {
            headers
                .get("x-file-name")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        })
        .map(|s| decode_percent_utf8_http(s.trim()))
        .unwrap_or_default();
    if raw_name.trim().is_empty() {
        return Err(DbError::Validation(
            "Missing fileName query parameter or x-file-name header".to_string(),
        )
        .into());
    }
    state.epub_cache.invalidate_unit(&uid);
    state.manga_cache.invalidate_unit(&uid);
    let mut info = media_assets::bind_unit_uploaded_bytes(
        &state.db,
        &state.media_assets,
        &uid,
        &raw_name,
        body.to_vec(),
    )
    .await?;
    if state.allow_lan {
        media_assets::sanitize_media_asset_info_for_lan(&mut info);
    }
    Ok(Json(info))
}

async fn unbind_unit_media_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let mut unit =
        media_assets::unbind_unit_media_asset(&state.db, &state.media_assets, &uid).await?;
    state.epub_cache.invalidate_unit(&uid);
    state.manga_cache.invalidate_unit(&uid);
    if state.allow_lan {
        media_assets::sanitize_unit_for_lan(&mut unit);
    }
    Ok(Json(unit))
}

async fn relink_work_media_folder_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(body): Json<RelinkMediaFolderBody>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local folder relinking is disabled when LAN access is enabled".to_string(),
            }),
        )
            .into_response());
    }
    let res = media_assets::relink_work_assets_in_folder(
        &state.db,
        &state.media_assets,
        &uid,
        &body.folder_path,
    )
    .await?;
    for m in &res.matches {
        state.epub_cache.invalidate_unit(&m.unit_uid);
        state.manga_cache.invalidate_unit(&m.unit_uid);
    }
    Ok(Json(res).into_response())
}

async fn save_unit_reader_progress_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(body): Json<SaveUnitProgressHttpBody>,
) -> Result<impl IntoResponse, ApiError> {
    let device_id = state.db.device_id().to_string();
    let input = SaveUnitReaderProgressInput {
        unit_uid: uid,
        progress: body.progress,
        mark_opened: body.mark_opened,
        auto_set_ongoing: body.auto_set_ongoing,
    };
    let mut unit = state
        .db
        .write(DbPriority::High, move |conn| {
            media_assets::save_unit_reader_progress_conn(conn, &device_id, input)
        })
        .await?;
    if state.allow_lan {
        media_assets::sanitize_unit_for_lan(&mut unit);
    }
    Ok(Json(unit))
}

async fn list_continue_immersion_handler(
    State(state): State<AppState>,
    Query(query): Query<ContinueImmersionQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let limit = query.limit.unwrap_or(8);
    let mut entries = state
        .db
        .read(move |conn| media_assets::list_continue_immersion(conn, limit))
        .await?;
    if state.allow_lan {
        for entry in &mut entries {
            media_assets::sanitize_unit_for_lan(&mut entry.unit);
        }
    }
    Ok(Json(entries))
}

async fn get_reading_bookshelf_handler(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    let mut works = state
        .db
        .read(media_assets::list_reading_bookshelf)
        .await?;
    let host_name = state.connect.active_paired_host().map(|h| h.device_name);
    media_assets::annotate_bookshelf_with_connect_host(&mut works, host_name.as_deref());
    if state.allow_lan {
        media_assets::sanitize_bookshelf_for_lan(&mut works);
    }
    Ok(Json(works))
}

#[derive(Deserialize)]
struct EpubResourceQuery {
    path: String,
}

#[derive(Deserialize)]
struct EpubSearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

async fn resolve_web_unit_epub_path(
    state: &AppState,
    unit_uid: &str,
) -> Result<std::path::PathBuf, ApiError> {
    let uid = unit_uid.trim().to_string();
    let unit = state
        .db
        .read(move |conn| crate::db::library::get_unit_by_uid(conn, &uid))
        .await?;
    let Some(path) = media_assets::resolve_unit_backing_file(&unit, &state.media_assets)? else {
        return Err(DbError::NotFound(format!(
            "Unit '{unit_uid}' has no local or managed EPUB file bound"
        ))
        .into());
    };
    if !path.is_file() {
        return Err(DbError::NotFound(format!(
            "EPUB file for unit '{unit_uid}' is missing on disk"
        ))
        .into());
    }
    Ok(path)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectLocalEpubBody {
    local_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportLocalEpubBody {
    local_path: String,
    #[serde(default)]
    target: Option<crate::epub::ImportEpubTargetInput>,
}

async fn inspect_uploaded_epub_handler(
    State(state): State<AppState>,
    Query(query): Query<UploadMediaQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let raw_name = query
        .file_name
        .or_else(|| {
            headers
                .get("x-file-name")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        })
        .map(|s| decode_percent_utf8_http(s.trim()))
        .unwrap_or_default();
    if raw_name.trim().is_empty() {
        return Err(DbError::Validation(
            "Missing fileName query parameter or x-file-name header".to_string(),
        )
        .into());
    }
    let preview =
        crate::epub::inspect_uploaded_epub(&state.db, &raw_name, body.to_vec()).await?;
    Ok(Json(preview))
}

async fn inspect_local_epub_handler(
    State(state): State<AppState>,
    Json(body): Json<InspectLocalEpubBody>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem EPUB inspection is disabled when LAN access is enabled; upload the file instead".to_string(),
            }),
        )
            .into_response());
    }
    let preview = crate::epub::inspect_local_epub(&state.db, &body.local_path).await?;
    Ok(Json(preview).into_response())
}

async fn import_uploaded_epub_handler(
    State(state): State<AppState>,
    Query(query): Query<UploadMediaQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let raw_name = query
        .file_name
        .or_else(|| {
            headers
                .get("x-file-name")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        })
        .map(|s| decode_percent_utf8_http(s.trim()))
        .unwrap_or_default();
    if raw_name.trim().is_empty() {
        return Err(DbError::Validation(
            "Missing fileName query parameter or x-file-name header".to_string(),
        )
        .into());
    }
    let target = headers
        .get("x-import-target")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            let decoded = decode_percent_utf8_http(raw);
            serde_json::from_str::<crate::epub::ImportEpubTargetInput>(&decoded).map_err(|e| {
                DbError::Validation(format!("Invalid x-import-target JSON: {e}"))
            })
        })
        .transpose()?
        .unwrap_or_default();

    let mut res = crate::epub::import_uploaded_epub(
        &state.db,
        &state.media_assets,
        &state.covers,
        &state.epub_cache,
        &raw_name,
        body.to_vec(),
        target,
    )
    .await?;
    if state.allow_lan {
        media_assets::sanitize_work_detail_for_lan(&mut res.work);
        media_assets::sanitize_unit_for_lan(&mut res.unit);
        media_assets::sanitize_media_asset_info_for_lan(&mut res.media_asset);
    }
    Ok(Json(res))
}

async fn import_local_epub_handler(
    State(state): State<AppState>,
    Json(body): Json<ImportLocalEpubBody>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem EPUB import is disabled when LAN access is enabled; upload the file instead".to_string(),
            }),
        )
            .into_response());
    }
    let res = crate::epub::import_local_epub(
        &state.db,
        &state.media_assets,
        &state.covers,
        &state.epub_cache,
        &body.local_path,
        body.target.unwrap_or_default(),
    )
    .await?;
    Ok(Json(res).into_response())
}

async fn open_unit_epub_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let file_path = resolve_web_unit_epub_path(&state, &uid).await?;
    let asset_base = format!(
        "/api/v1/units/{}/epub/assets",
        crate::epub::percent_encode_path(&uid)
    );
    let strip_opts = state
        .db
        .read(|conn| Ok(crate::epub::epub_strip_options_from_conn(conn)))
        .await?;
    let manifest = crate::epub::open_unit_epub(
        &state.epub_cache,
        &uid,
        &file_path,
        &asset_base,
        &strip_opts,
    )
    .await?;
    Ok(Json(manifest))
}

async fn load_unit_epub_chapter_handler(
    State(state): State<AppState>,
    Path((uid, chapter_index)): Path<(String, u32)>,
) -> Result<impl IntoResponse, ApiError> {
    let file_path = resolve_web_unit_epub_path(&state, &uid).await?;
    let asset_base = format!(
        "/api/v1/units/{}/epub/assets",
        crate::epub::percent_encode_path(&uid)
    );
    let chapter = crate::epub::load_unit_epub_chapter(
        &state.epub_cache,
        &uid,
        &file_path,
        chapter_index,
        &asset_base,
        ".kyaru-epub-content",
    )
    .await?;
    Ok(Json(chapter))
}

async fn read_unit_epub_resource_inner(
    state: &AppState,
    uid: &str,
    asset_path: &str,
) -> Result<Response, ApiError> {
    let file_path = resolve_web_unit_epub_path(state, uid).await?;
    let payload =
        crate::epub::read_unit_epub_resource(&state.epub_cache, uid, &file_path, asset_path)
            .await?;
    let ct = header::HeaderValue::try_from(payload.mime_type.as_str())
        .unwrap_or_else(|_| header::HeaderValue::from_static("application/octet-stream"));
    let mut resp = Response::new(Body::from(payload.bytes));
    *resp.status_mut() = StatusCode::OK;
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, ct);
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, max-age=3600"),
    );
    headers.insert(
        header::HeaderName::from_static("x-content-type-options"),
        header::HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}

async fn read_unit_epub_resource_query_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Query(query): Query<EpubResourceQuery>,
) -> Result<Response, ApiError> {
    read_unit_epub_resource_inner(&state, &uid, &query.path).await
}

async fn read_unit_epub_asset_path_handler(
    State(state): State<AppState>,
    Path((uid, asset_path)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    read_unit_epub_resource_inner(&state, &uid, &asset_path).await
}

async fn search_unit_epub_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Query(query): Query<EpubSearchQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let file_path = resolve_web_unit_epub_path(&state, &uid).await?;
    let matches = crate::epub::search_unit_epub(
        &state.epub_cache,
        &uid,
        &file_path,
        query.q.as_deref().unwrap_or(""),
        query.limit,
    )
    .await?;
    Ok(Json(matches))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectLocalMangaBody {
    local_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportLocalMangaBody {
    local_path: String,
    #[serde(default)]
    target: Option<crate::manga::ImportMangaTargetInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttachLocalMokuroBody {
    local_path: String,
}

#[derive(Deserialize)]
struct MangaSearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

async fn resolve_web_unit_manga_paths(
    state: &AppState,
    uid: &str,
) -> Result<(std::path::PathBuf, Option<std::path::PathBuf>), ApiError> {
    let uid_owned = uid.to_string();
    let store = state.media_assets.clone();
    let paths = state
        .db
        .read(move |conn| {
            let unit = crate::db::library::get_unit_by_uid(conn, &uid_owned)?;
            let path = media_assets::resolve_unit_backing_file(&unit, &store)?.ok_or_else(|| {
                DbError::NotFound(format!(
                    "Unit '{uid_owned}' does not have a local or managed manga file bound"
                ))
            })?;
            let mokuro = media_assets::resolve_unit_mokuro_backing_file(&unit, &store)?;
            Ok((path, mokuro))
        })
        .await?;
    Ok(paths)
}

fn web_manga_page_base(uid: &str) -> String {
    format!(
        "/api/v1/units/{}/manga/pages",
        crate::epub::percent_encode_path(uid)
    )
}

async fn open_unit_manga_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let (file_path, mokuro_path) = resolve_web_unit_manga_paths(&state, &uid).await?;
    let page_base = web_manga_page_base(&uid);
    let strip_opts = state
        .db
        .read(|conn| Ok(crate::epub::epub_strip_options_from_conn(conn)))
        .await?;
    let manifest = crate::manga::open_unit_manga(
        &state.manga_cache,
        &uid,
        &file_path,
        mokuro_path.as_deref(),
        Some(state.media_assets.dir()),
        &page_base,
        &strip_opts,
    )
    .await?;
    Ok(Json(manifest))
}

async fn read_unit_manga_page_handler(
    State(state): State<AppState>,
    Path((uid, page_index)): Path<(String, usize)>,
) -> Result<Response, ApiError> {
    let (file_path, mokuro_path) = resolve_web_unit_manga_paths(&state, &uid).await?;
    let payload = crate::manga::read_unit_manga_page(
        &state.manga_cache,
        &uid,
        &file_path,
        mokuro_path.as_deref(),
        Some(state.media_assets.dir()),
        page_index,
    )
    .await?;
    let ct = header::HeaderValue::try_from(payload.mime_type.as_str())
        .unwrap_or_else(|_| header::HeaderValue::from_static("application/octet-stream"));
    let mut resp = Response::new(Body::from(payload.bytes));
    *resp.status_mut() = StatusCode::OK;
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, ct);
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, max-age=3600"),
    );
    headers.insert(
        header::HeaderName::from_static("x-content-type-options"),
        header::HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}

async fn search_unit_manga_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Query(query): Query<MangaSearchQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let (file_path, mokuro_path) = resolve_web_unit_manga_paths(&state, &uid).await?;
    let matches = crate::manga::search_unit_manga(
        &state.manga_cache,
        &uid,
        &file_path,
        mokuro_path.as_deref(),
        Some(state.media_assets.dir()),
        query.q.as_deref().unwrap_or(""),
        query.limit,
    )
    .await?;
    Ok(Json(matches))
}

async fn attach_unit_uploaded_mokuro_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Query(query): Query<UploadMediaQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let raw_name = query
        .file_name
        .or_else(|| {
            headers
                .get("x-file-name")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        })
        .map(|s| decode_percent_utf8_http(s.trim()))
        .unwrap_or_default();
    if raw_name.trim().is_empty() {
        return Err(DbError::Validation(
            "Missing fileName query parameter or x-file-name header".to_string(),
        )
        .into());
    }
    let page_base = web_manga_page_base(&uid);
    let manifest = crate::manga::attach_unit_uploaded_mokuro(
        &state.db,
        &state.media_assets,
        &state.manga_cache,
        &uid,
        &raw_name,
        body.to_vec(),
        &page_base,
    )
    .await?;
    Ok(Json(manifest))
}

async fn attach_unit_local_mokuro_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(body): Json<AttachLocalMokuroBody>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem Mokuro attachment is disabled when LAN access is enabled; upload the file instead".to_string(),
            }),
        )
            .into_response());
    }
    let page_base = web_manga_page_base(&uid);
    let manifest = crate::manga::attach_unit_local_mokuro(
        &state.db,
        &state.media_assets,
        &state.manga_cache,
        &uid,
        &body.local_path,
        &page_base,
    )
    .await?;
    Ok(Json(manifest).into_response())
}

async fn detach_unit_mokuro_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let page_base = web_manga_page_base(&uid);
    let manifest = crate::manga::detach_unit_mokuro(
        &state.db,
        &state.media_assets,
        &state.manga_cache,
        &uid,
        &page_base,
    )
    .await?;
    Ok(Json(manifest))
}

async fn inspect_uploaded_manga_handler(
    State(state): State<AppState>,
    Query(query): Query<UploadMediaQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let raw_name = query
        .file_name
        .or_else(|| {
            headers
                .get("x-file-name")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        })
        .map(|s| decode_percent_utf8_http(s.trim()))
        .unwrap_or_default();
    if raw_name.trim().is_empty() {
        return Err(DbError::Validation(
            "Missing fileName query parameter or x-file-name header".to_string(),
        )
        .into());
    }
    let preview =
        crate::manga::inspect_uploaded_manga(&state.db, &raw_name, body.to_vec()).await?;
    Ok(Json(preview))
}

async fn inspect_local_manga_handler(
    State(state): State<AppState>,
    Json(body): Json<InspectLocalMangaBody>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem manga inspection is disabled when LAN access is enabled; upload the file instead".to_string(),
            }),
        )
            .into_response());
    }
    let preview = crate::manga::inspect_local_manga(&state.db, &body.local_path).await?;
    Ok(Json(preview).into_response())
}

async fn import_uploaded_manga_handler(
    State(state): State<AppState>,
    Query(query): Query<UploadMediaQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let raw_name = query
        .file_name
        .or_else(|| {
            headers
                .get("x-file-name")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        })
        .map(|s| decode_percent_utf8_http(s.trim()))
        .unwrap_or_default();
    if raw_name.trim().is_empty() {
        return Err(DbError::Validation(
            "Missing fileName query parameter or x-file-name header".to_string(),
        )
        .into());
    }
    let target = headers
        .get("x-import-target")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            let decoded = decode_percent_utf8_http(raw);
            serde_json::from_str::<crate::manga::ImportMangaTargetInput>(&decoded).map_err(|e| {
                DbError::Validation(format!("Invalid x-import-target JSON: {e}"))
            })
        })
        .transpose()?
        .unwrap_or_default();

    let mut res = crate::manga::import_uploaded_manga(
        &state.db,
        &state.media_assets,
        &state.covers,
        &state.manga_cache,
        &raw_name,
        body.to_vec(),
        target,
    )
    .await?;
    if state.allow_lan {
        media_assets::sanitize_work_detail_for_lan(&mut res.work);
        media_assets::sanitize_unit_for_lan(&mut res.unit);
        media_assets::sanitize_media_asset_info_for_lan(&mut res.media_asset);
    }
    Ok(Json(res))
}

async fn import_local_manga_handler(
    State(state): State<AppState>,
    Json(body): Json<ImportLocalMangaBody>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem manga import is disabled when LAN access is enabled; upload the file instead".to_string(),
            }),
        )
            .into_response());
    }
    let res = crate::manga::import_local_manga(
        &state.db,
        &state.media_assets,
        &state.covers,
        &state.manga_cache,
        &body.local_path,
        body.target.unwrap_or_default(),
    )
    .await?;
    Ok(Json(res).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MokuroCatalogQuery {
    #[serde(default)]
    base_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MokuroSeriesQuery {
    series_title: String,
    #[serde(default)]
    base_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResolveMokuroUrlBody {
    url: String,
    #[serde(default)]
    base_url: Option<String>,
}

async fn fetch_mokuro_catalog_handler(
    Query(q): Query<MokuroCatalogQuery>,
) -> Result<Json<crate::mokuro_catalog::MokuroCatalogIndex>, ApiError> {
    let index = crate::mokuro_catalog::fetch_mokuro_catalog(q.base_url.as_deref()).await?;
    Ok(Json(index))
}

async fn fetch_mokuro_series_detail_handler(
    Query(q): Query<MokuroSeriesQuery>,
) -> Result<Json<crate::mokuro_catalog::MokuroCatalogSeriesDetail>, ApiError> {
    let detail =
        crate::mokuro_catalog::fetch_mokuro_series_detail(q.base_url.as_deref(), &q.series_title)
            .await?;
    Ok(Json(detail))
}

async fn resolve_mokuro_catalog_url_handler(
    Json(body): Json<ResolveMokuroUrlBody>,
) -> Result<Json<crate::mokuro_catalog::MokuroCatalogUrlResolution>, ApiError> {
    let res =
        crate::mokuro_catalog::resolve_mokuro_catalog_url(&body.url, body.base_url.as_deref())?;
    Ok(Json(res))
}

async fn import_mokuro_catalog_volume_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::mokuro_catalog::ImportMokuroCatalogVolumeInput>,
) -> Result<Json<crate::manga::ImportedMangaResult>, ApiError> {
    let mut res = crate::mokuro_catalog::import_mokuro_catalog_volume(
        &state.db,
        &state.media_assets,
        &state.covers,
        &state.manga_cache,
        input,
    )
    .await?;
    if state.allow_lan {
        media_assets::sanitize_work_detail_for_lan(&mut res.work);
        media_assets::sanitize_unit_for_lan(&mut res.unit);
        media_assets::sanitize_media_asset_info_for_lan(&mut res.media_asset);
    }
    Ok(Json(res))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DictionaryTestBody {
    #[serde(default)]
    endpoint: Option<String>,
}

async fn get_dictionary_config_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::dictionary::DictionaryConfig>, ApiError> {
    let cfg = state.db.read(crate::dictionary::DictionaryConfig::load).await?;
    Ok(Json(cfg))
}

async fn update_dictionary_config_handler(
    State(state): State<AppState>,
    Json(config): Json<crate::dictionary::DictionaryConfig>,
) -> Result<Json<crate::dictionary::DictionaryConfig>, ApiError> {
    let device_id = state.db.device_id().to_string();
    let saved = state
        .db
        .write(DbPriority::High, move |conn| config.save(conn, &device_id))
        .await?;
    Ok(Json(saved))
}

fn web_embedded_hachidori_status(
    state: &AppState,
    port: u16,
) -> crate::hachidori::EmbeddedHachidoriStatus {
    let version = crate::hachidori::installed_extension_version(&state.hachidori_root);
    let installed = version.is_some();
    let ext_dir = if state.allow_lan || !installed {
        None
    } else {
        Some(
            crate::hachidori::ext_dir_for(&state.hachidori_root)
                .to_string_lossy()
                .to_string(),
        )
    };
    crate::hachidori::EmbeddedHachidoriStatus {
        installed,
        version,
        pinned_version: crate::hachidori::HACHIDORI_VERSION.to_string(),
        running: installed,
        origin: None,
        host_url: installed.then(|| "/hachidori/__kyaru_host.html".to_string()),
        settings_url: installed.then(|| "/hachidori/settings.html".to_string()),
        port,
        ext_dir,
        last_error: None,
    }
}

async fn get_embedded_hachidori_status_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::hachidori::EmbeddedHachidoriStatus>, ApiError> {
    let port = state
        .db
        .read(crate::dictionary::DictionaryConfig::load)
        .await?
        .embedded_port;
    Ok(Json(web_embedded_hachidori_status(&state, port)))
}

async fn install_embedded_hachidori_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::hachidori::EmbeddedHachidoriStatus>, ApiError> {
    crate::hachidori::install_from_official_release(&state.hachidori_root).await?;
    let port = state
        .db
        .read(crate::dictionary::DictionaryConfig::load)
        .await?
        .embedded_port;
    Ok(Json(web_embedded_hachidori_status(&state, port)))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportEmbeddedHachidoriZipPayload {
    #[allow(dead_code)]
    file_name: String,
    bytes: Vec<u8>,
}

async fn import_embedded_hachidori_zip_handler(
    State(state): State<AppState>,
    Json(payload): Json<ImportEmbeddedHachidoriZipPayload>,
) -> Result<Json<crate::hachidori::EmbeddedHachidoriStatus>, ApiError> {
    crate::hachidori::install_from_zip_bytes(&state.hachidori_root, &payload.bytes).await?;
    let port = state
        .db
        .read(crate::dictionary::DictionaryConfig::load)
        .await?
        .embedded_port;
    Ok(Json(web_embedded_hachidori_status(&state, port)))
}

async fn uninstall_embedded_hachidori_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::hachidori::EmbeddedHachidoriStatus>, ApiError> {
    crate::hachidori::uninstall_extension(&state.hachidori_root)?;
    let port = state
        .db
        .read(crate::dictionary::DictionaryConfig::load)
        .await?
        .embedded_port;
    Ok(Json(web_embedded_hachidori_status(&state, port)))
}

async fn get_hoshi_android_config_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::hoshi_android::HoshiAndroidConfig>, ApiError> {
    let mut cfg = crate::hoshi_android::get_config(&state.db).await?;
    if state.allow_lan && !cfg.local_folder_path.is_empty() {
        cfg.local_folder_path = "[local folder path hidden on LAN]".to_string();
    }
    Ok(Json(cfg))
}

async fn update_hoshi_android_config_handler(
    State(state): State<AppState>,
    Json(update): Json<crate::hoshi_android::HoshiAndroidConfigUpdate>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        let wants_local_target = update.target_kind
            == Some(crate::hoshi_android::HoshiAndroidTargetKind::LocalFolder);
        let wants_local_path = update
            .local_folder_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty());
        if wants_local_target || wants_local_path {
            return Ok((
                StatusCode::FORBIDDEN,
                Json(ErrorBody {
                    error: "Local folder Hoshi sync configuration is disabled in LAN mode"
                        .to_string(),
                }),
            )
                .into_response());
        }
    }
    let cfg = crate::hoshi_android::update_config(&state.db, update).await?;
    Ok(Json(cfg).into_response())
}

async fn preview_hoshi_android_sync_handler(
    State(state): State<AppState>,
    Json(mut req): Json<crate::hoshi_android::HoshiAndroidRunRequest>,
) -> Result<Response, ApiError> {
    let stored = crate::hoshi_android::get_config(&state.db).await?;
    let effective_target = req.target_kind.unwrap_or(stored.target_kind);
    if state.allow_lan
        && effective_target == crate::hoshi_android::HoshiAndroidTargetKind::LocalFolder
    {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local folder Hoshi sync is disabled in LAN mode".to_string(),
            }),
        )
            .into_response());
    }
    req.dry_run = true;
    let report = crate::hoshi_android::run_configured_sync(
        &state.db,
        &state.media_assets,
        &state.epub_cache,
        &state.sync,
        req,
    )
    .await?;
    Ok(Json(report).into_response())
}

async fn run_hoshi_android_sync_handler(
    State(state): State<AppState>,
    Json(mut req): Json<crate::hoshi_android::HoshiAndroidRunRequest>,
) -> Result<Response, ApiError> {
    let stored = crate::hoshi_android::get_config(&state.db).await?;
    let effective_target = req.target_kind.unwrap_or(stored.target_kind);
    if state.allow_lan
        && effective_target == crate::hoshi_android::HoshiAndroidTargetKind::LocalFolder
    {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local folder Hoshi sync is disabled in LAN mode".to_string(),
            }),
        )
            .into_response());
    }
    req.dry_run = false;
    let report = crate::hoshi_android::run_configured_sync(
        &state.db,
        &state.media_assets,
        &state.epub_cache,
        &state.sync,
        req,
    )
    .await?;
    Ok(Json(report).into_response())
}

async fn import_hoshi_android_archive_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::hoshi_android::ImportHoshiArchiveInput>,
) -> Result<Json<crate::hoshi_android::HoshiAndroidSyncReport>, ApiError> {
    let report = crate::hoshi_android::import_hoshi_android_archive(
        &state.db,
        &state.media_assets,
        &state.epub_cache,
        input,
    )
    .await?;
    Ok(Json(report))
}

async fn export_hoshi_android_archive_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::hoshi_android::ExportHoshiArchiveInput>,
) -> Result<Json<crate::hoshi_android::ExportHoshiArchiveResult>, ApiError> {
    let res = crate::hoshi_android::export_hoshi_android_archive(&state.db, input).await?;
    Ok(Json(res))
}

async fn test_dictionary_connection_handler(
    State(state): State<AppState>,
    Json(body): Json<DictionaryTestBody>,
) -> Result<Json<crate::dictionary::DictionaryStatus>, ApiError> {
    let target = match body.endpoint.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(ep) => ep.to_string(),
        None => state.db.read(crate::dictionary::DictionaryConfig::load).await?.endpoint,
    };
    let status = crate::dictionary::test_dictionary_connection(&target).await?;
    Ok(Json(status))
}

async fn lookup_dictionary_terms_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::dictionary::DictionaryLookupRequest>,
) -> Result<Json<crate::dictionary::DictionaryLookupResponse>, ApiError> {
    let res = state.connect.lookup_dictionary_with_policy(&req).await?;
    Ok(Json(res))
}

async fn mine_dictionary_entry_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::dictionary::DictionaryMineInput>,
) -> Result<Json<crate::dictionary::DictionaryMineResult>, ApiError> {
    let res = crate::dictionary::mine_dictionary_entry(&state.db, &state.telemetry, input).await?;
    Ok(Json(res))
}

async fn list_watch_shelf_handler(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::video::WatchShelfWork>>, ApiError> {
    let items = state.connect.list_merged_watch_shelf(state.allow_lan).await?;
    Ok(Json(items))
}

async fn get_unit_subtitles_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
) -> Result<Json<crate::video::VideoSubtitleTrack>, ApiError> {
    let store = state.media_assets.clone();
    let redact_lan = state.allow_lan;
    let uid_c = uid.clone();
    let local_res = state
        .db
        .read(move |conn| crate::video::get_unit_subtitles(conn, &store, &uid_c, redact_lan))
        .await;
    match local_res {
        Ok(track) if !track.cues.is_empty() => Ok(Json(track)),
        Ok(empty_track) => {
            if let Ok(Some(remote)) = state.connect.fetch_unit_subtitles_fallback(&uid).await {
                return Ok(Json(remote));
            }
            Ok(Json(empty_track))
        }
        Err(err) => {
            if let Ok(Some(remote)) = state.connect.fetch_unit_subtitles_fallback(&uid).await {
                return Ok(Json(remote));
            }
            Err(ApiError(err))
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttachSubtitlePayload {
    file_name: String,
    bytes: Vec<u8>,
}

async fn attach_unit_subtitle_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(payload): Json<AttachSubtitlePayload>,
) -> Result<Json<crate::video::VideoSubtitleTrack>, ApiError> {
    let store = state.media_assets.clone();
    let device_id = state.db.device_id().to_string();
    let track = state
        .db
        .write(DbPriority::High, move |conn| {
            crate::video::attach_unit_subtitle_bytes(
                conn,
                &store,
                &device_id,
                &uid,
                &payload.file_name,
                &payload.bytes,
            )
        })
        .await?;
    Ok(Json(track))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResolveVideoStreamQuery {
    #[serde(default)]
    quality: Option<String>,
    #[serde(default)]
    start: Option<f64>,
}

async fn resolve_unit_video_stream_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Query(query): Query<ResolveVideoStreamQuery>,
) -> Result<Json<crate::video::ResolvedVideoStream>, ApiError> {
    let unit_opt = state
        .db
        .read({
            let u = uid.clone();
            move |conn| Ok(crate::db::library::get_unit_by_uid(conn, &u).ok())
        })
        .await?;
    let uri = unit_opt
        .as_ref()
        .and_then(|u| u.media_asset_uri.as_deref())
        .unwrap_or("")
        .trim()
        .to_string();

    let is_explicit_connect = uri.starts_with("kyaru-connect://");
    let has_local = !uri.is_empty() && !is_explicit_connect;
    if !has_local {
        if let Some(host) = state.connect.active_paired_host() {
            let eff_quality = query
                .quality
                .as_deref()
                .map(crate::connect::ConnectVideoQuality::from_query_str)
                .unwrap_or_else(|| state.connect.current_config().video_quality);
            let stream_url = state
                .local_media_server
                .connect_video_stream_url(&uid, Some(eff_quality), query.start)
                .await?;
            return Ok(Json(crate::video::ResolvedVideoStream {
                unit_uid: uid,
                stream_url,
                is_external: false,
                is_connect_host_stream: true,
                connect_video_quality: Some(eff_quality),
                supports_transcode: host.ffmpeg_available,
            }));
        }
        return Err(ApiError(DbError::Validation(
            "Unit has no bound video asset".into(),
        )));
    }
    if crate::video::is_youtube_url(&uri) {
        let resolved = crate::video::resolve_youtube_stream_url(&uri).await?;
        return Ok(Json(crate::video::ResolvedVideoStream {
            unit_uid: uid,
            stream_url: resolved,
            is_external: true,
            is_connect_host_stream: false,
            connect_video_quality: None,
            supports_transcode: false,
        }));
    }
    if uri.starts_with("http://") || uri.starts_with("https://") {
        return Ok(Json(crate::video::ResolvedVideoStream {
            unit_uid: uid,
            stream_url: uri,
            is_external: true,
            is_connect_host_stream: false,
            connect_video_quality: None,
            supports_transcode: false,
        }));
    }
    Ok(Json(crate::video::ResolvedVideoStream {
        unit_uid: uid.clone(),
        stream_url: format!("/api/v1/units/{uid}/media"),
        is_external: false,
        is_connect_host_stream: false,
        connect_video_quality: None,
        supports_transcode: false,
    }))
}

async fn get_video_backend_capabilities_handler() -> Json<crate::mpv::VideoBackendCapabilities> {
    Json(crate::mpv::VideoBackendCapabilities {
        active_backend: "html5".into(),
        libmpv_available: false,
        libmpv_version: None,
        loaded_path: None,
        surface_backend: "html5".into(),
        fallback_reason: Some("Native libmpv underlay is only available in the desktop app".into()),
    })
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExtractEmbeddedSubtitlePayload {
    track_index: usize,
}

fn mkv_extract_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| tokio::sync::Semaphore::new(2))
}

async fn extract_embedded_unit_subtitle_handler(
    State(state): State<AppState>,
    Path(uid): Path<String>,
    Json(payload): Json<ExtractEmbeddedSubtitlePayload>,
) -> Result<Json<crate::video::VideoSubtitleTrack>, ApiError> {
    let unit = state
        .db
        .read({
            let u = uid.clone();
            move |conn| crate::db::library::get_unit_by_uid(conn, &u)
        })
        .await?;
    let path = crate::media_assets::resolve_unit_backing_file(&unit, &state.media_assets)?
        .ok_or_else(|| {
            ApiError(DbError::NotFound(
                "No local video file bound for this unit".into(),
            ))
        })?;
    let _permit = mkv_extract_semaphore()
        .acquire()
        .await
        .map_err(|_| ApiError(DbError::Validation("Subtitle extractor unavailable".into())))?;
    let track_index = payload.track_index;
    let extracted = tokio::task::spawn_blocking(move || {
        crate::mpv::mkv::extract_mkv_subtitle_path(&path, track_index)
    })
    .await
    .map_err(|e| {
        ApiError(DbError::Validation(format!(
            "Subtitle extraction task failed: {e}"
        )))
    })??;

    let label = extracted
        .info
        .title
        .clone()
        .or_else(|| extracted.info.language.clone())
        .unwrap_or_else(|| format!("Track {}", extracted.info.track_index + 1));

    Ok(Json(crate::video::VideoSubtitleTrack {
        unit_uid: uid,
        subtitle_asset_uri: None,
        file_name: Some(format!("{label}.{}", extracted.format)),
        format: Some(extracted.format),
        source: Some("embedded".into()),
        cues: extracted.cues,
    }))
}

async fn annotate_subtitle_cues_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::watch_mining::AnnotateSubtitleCuesRequest>,
) -> Result<Json<crate::watch_mining::AnnotateSubtitleCuesResponse>, ApiError> {
    let resp = crate::watch_mining::annotate_subtitle_cues(&state.db, req).await?;
    Ok(Json(resp))
}

async fn get_watch_mining_settings_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::watch_mining::WatchMiningSettings>, ApiError> {
    let cfg = state
        .db
        .read(crate::watch_mining::WatchMiningSettings::load)
        .await?;
    Ok(Json(cfg))
}

async fn update_watch_mining_settings_handler(
    State(state): State<AppState>,
    Json(settings): Json<crate::watch_mining::WatchMiningSettings>,
) -> Result<Json<crate::watch_mining::WatchMiningSettings>, ApiError> {
    let device_id = state.db.device_id().to_string();
    let saved = state
        .db
        .write(DbPriority::High, move |conn| settings.save(conn, &device_id))
        .await?;
    Ok(Json(saved))
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CueAudioPayload {
    unit_uid: String,
    start_seconds: f64,
    end_seconds: f64,
    #[serde(default)]
    audio_stream_index: Option<usize>,
    #[serde(default)]
    format: Option<crate::watch_mining::CueAudioFormat>,
}

async fn extract_cue_audio_handler(
    State(state): State<AppState>,
    Json(payload): Json<CueAudioPayload>,
) -> Result<Json<crate::watch_mining::ExtractedCueMedia>, ApiError> {
    let uid = payload.unit_uid.clone();
    let (unit, cfg) = state
        .db
        .read(move |conn| {
            Ok((
                crate::db::library::get_unit_by_uid(conn, &uid)?,
                crate::watch_mining::WatchMiningSettings::load(conn)?,
            ))
        })
        .await?;
    let path = crate::media_assets::resolve_unit_backing_file(&unit, &state.media_assets)?
        .ok_or_else(|| ApiError(DbError::NotFound("No local video file bound".into())))?;
    let fmt = payload.format.unwrap_or(cfg.audio_format);
    let idx = payload.audio_stream_index.unwrap_or(0);
    let media = tokio::task::spawn_blocking(move || {
        crate::watch_mining::extract_cue_audio_clip(
            &path,
            payload.start_seconds,
            payload.end_seconds,
            idx,
            fmt,
        )
    })
    .await
    .map_err(|e| ApiError(DbError::Validation(format!("Audio clip task failed: {e}"))))??;
    Ok(Json(media))
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CueAvifPayload {
    unit_uid: String,
    start_seconds: f64,
    end_seconds: f64,
}

async fn capture_cue_avif_handler(
    State(state): State<AppState>,
    Json(payload): Json<CueAvifPayload>,
) -> Result<Json<crate::watch_mining::ExtractedCueMedia>, ApiError> {
    let uid = payload.unit_uid.clone();
    let (unit, cfg) = state
        .db
        .read(move |conn| {
            Ok((
                crate::db::library::get_unit_by_uid(conn, &uid)?,
                crate::watch_mining::WatchMiningSettings::load(conn)?,
            ))
        })
        .await?;
    let path = crate::media_assets::resolve_unit_backing_file(&unit, &state.media_assets)?
        .ok_or_else(|| ApiError(DbError::NotFound("No local video file bound".into())))?;
    let media = tokio::task::spawn_blocking(move || {
        crate::watch_mining::extract_animated_avif_clip(
            &path,
            payload.start_seconds,
            payload.end_seconds,
            &cfg,
        )
    })
    .await
    .map_err(|e| ApiError(DbError::Validation(format!("AVIF clip task failed: {e}"))))??;
    Ok(Json(media))
}

async fn update_last_anki_card_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::dictionary::UpdateLastAnkiCardInput>,
) -> Result<Json<crate::dictionary::UpdateLastAnkiCardResult>, ApiError> {
    let res =
        crate::dictionary::update_last_anki_card(&state.db, &state.telemetry, input).await?;
    Ok(Json(res))
}

async fn import_local_video_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::video::LocalVideoImportRequest>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem video import is disabled when allow_lan = true"
                    .to_string(),
            }),
        )
            .into_response());
    }
    let res = crate::video::import_local_video(&state.db, &state.media_assets, req).await?;
    Ok(Json(res).into_response())
}

async fn scan_local_video_folder_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::video::ScanLocalVideoFolderInput>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem video folder scanning is disabled when allow_lan = true"
                    .to_string(),
            }),
        )
            .into_response());
    }
    let res = crate::video::scan_local_video_folder(&state.db, input).await?;
    Ok(Json(res).into_response())
}

async fn import_scanned_video_shows_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::video::ImportScannedVideoShowsInput>,
) -> Result<Response, ApiError> {
    if state.allow_lan {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "Local filesystem video folder import is disabled when allow_lan = true"
                    .to_string(),
            }),
        )
            .into_response());
    }
    let res =
        crate::video::import_scanned_video_shows(&state.db, &state.media_assets, input).await?;
    Ok(Json(res).into_response())
}

async fn check_ytdlp_status_handler() -> Json<crate::video::YtdlpStatus> {
    Json(crate::video::check_ytdlp_status().await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct YoutubeInspectPayload {
    url: String,
}

async fn inspect_youtube_url_handler(
    Json(payload): Json<YoutubeInspectPayload>,
) -> Result<Json<crate::video::YoutubeInspectResult>, ApiError> {
    let res = crate::video::inspect_youtube_url(&payload.url).await?;
    Ok(Json(res))
}

async fn import_youtube_video_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::video::YoutubeImportRequest>,
) -> Result<Json<crate::video::YoutubeImportResult>, ApiError> {
    let res = crate::video::import_youtube_video(&state.db, &state.media_assets, req).await?;
    Ok(Json(res))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebnovelInspectPayload {
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebnovelWorkPayload {
    work_uid: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebnovelCancelPayload {
    job_id: String,
}

async fn inspect_webnovel_url_handler(
    State(state): State<AppState>,
    Json(payload): Json<WebnovelInspectPayload>,
) -> Result<Json<crate::webnovel::WebnovelInspectResult>, ApiError> {
    let res = state.webnovels.inspect_url(&payload.url).await?;
    Ok(Json(res))
}

async fn download_webnovel_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::webnovel::WebnovelDownloadRequest>,
) -> Result<Json<crate::webnovel::WebnovelDownloadResult>, ApiError> {
    let res = state.webnovels.download_and_import(req).await?;
    Ok(Json(res))
}

async fn check_webnovel_updates_handler(
    State(state): State<AppState>,
    Json(payload): Json<WebnovelWorkPayload>,
) -> Result<Json<crate::webnovel::WebnovelCheckUpdateResult>, ApiError> {
    let res = state.webnovels.check_for_updates(&payload.work_uid).await?;
    Ok(Json(res))
}

async fn update_webnovel_handler(
    State(state): State<AppState>,
    Json(req): Json<crate::webnovel::WebnovelUpdateRequest>,
) -> Result<Json<crate::webnovel::WebnovelDownloadResult>, ApiError> {
    let res = state.webnovels.update_work(req).await?;
    Ok(Json(res))
}

async fn cancel_webnovel_job_handler(
    State(state): State<AppState>,
    Json(payload): Json<WebnovelCancelPayload>,
) -> Json<serde_json::Value> {
    let cancelled = state.webnovels.cancel_job(&payload.job_id);
    Json(serde_json::json!({ "cancelled": cancelled }))
}

async fn ws_webnovel_progress_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> Response {
    ws.on_upgrade(move |mut socket: WebSocket| async move {
        let mut rx = state.webnovels.subscribe_progress();
        loop {
            tokio::select! {
                ev = rx.recv() => {
                    match ev {
                        Ok(progress) => {
                            if let Ok(text) = serde_json::to_string(&progress) {
                                if socket.send(Message::Text(text.into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
                msg = socket.recv() => {
                    match msg {
                        Some(Ok(Message::Close(_))) | None => break,
                        _ => {}
                    }
                }
            }
        }
    })
}

async fn proxy_web_media_server_unit(
    state: &AppState,
    unit_uid: &str,
    method: Method,
    headers: &HeaderMap,
) -> Response {
    let target = match state
        .media_servers
        .resolve_upstream_stream_target(unit_uid)
        .await
    {
        Ok(t) => t,
        Err(err) => {
            return (StatusCode::BAD_GATEWAY, err.to_string()).into_response();
        }
    };
    let client = match crate::media_server::client::build_origin_locked_stream_client(&target.base_url) {
        Ok(c) => c,
        Err(err) => {
            return (StatusCode::BAD_GATEWAY, err.to_string()).into_response();
        }
    };
    let req_method = if method == Method::HEAD {
        reqwest::Method::HEAD
    } else {
        reqwest::Method::GET
    };
    let mut req = client.request(req_method, &target.stream_url);
    for (k, v) in &target.headers {
        req = req.header(k.as_str(), v.as_str());
    }
    if let Some(range) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        req = req.header(header::RANGE, range);
    }
    let upstream = match req.send().await {
        Ok(r) => r,
        Err(err) => {
            return (
                StatusCode::BAD_GATEWAY,
                format!("Failed to connect to media server stream: {err}"),
            )
                .into_response();
        }
    };
    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let content_type = upstream
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .unwrap_or_else(|| target.mime_type.clone());
    let content_length = upstream
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let content_range = upstream
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(String::from);

    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store");
    if let Some(len) = content_length {
        builder = builder.header(header::CONTENT_LENGTH, len);
    }
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    if method == Method::HEAD {
        return builder
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    builder
        .body(Body::from_stream(upstream.bytes_stream()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn list_media_servers_handler(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::media_server::MediaServerSummary>>, ApiError> {
    Ok(Json(state.media_servers.list_servers().await?))
}

async fn save_media_server_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::media_server::SaveMediaServerInput>,
) -> Result<Json<crate::media_server::MediaServerSummary>, ApiError> {
    let res = state.media_servers.save_server(input).await?;
    state.sync.mark_dirty_if_opt_in(true, false).await;
    Ok(Json(res))
}

async fn delete_media_server_handler(
    State(state): State<AppState>,
    Path(server_uid): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.media_servers.delete_server(&server_uid).await?;
    state.sync.mark_dirty_if_opt_in(true, false).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_media_server_handler(
    State(state): State<AppState>,
    Path(server_uid): Path<String>,
) -> Result<Json<crate::media_server::MediaServerTestResult>, ApiError> {
    Ok(Json(state.media_servers.test_server(&server_uid).await?))
}

async fn sign_in_jellyfin_server_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::media_server::JellyfinSignInInput>,
) -> Result<Json<crate::media_server::MediaServerSummary>, ApiError> {
    let res = state.media_servers.sign_in_jellyfin(input).await?;
    state.sync.mark_dirty_if_opt_in(true, false).await;
    Ok(Json(res))
}

async fn list_jellyfin_users_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::media_server::ListJellyfinUsersInput>,
) -> Result<Json<Vec<crate::media_server::JellyfinUserOption>>, ApiError> {
    Ok(Json(state.media_servers.list_jellyfin_users(input).await?))
}

async fn start_plex_pin_auth_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::media_server::PlexPinStartResult>, ApiError> {
    Ok(Json(state.media_servers.start_plex_pin().await?))
}

async fn poll_plex_pin_auth_handler(
    State(state): State<AppState>,
    Path(pin_id): Path<u64>,
) -> Result<Json<crate::media_server::PlexPinPollResult>, ApiError> {
    Ok(Json(state.media_servers.poll_plex_pin(pin_id).await?))
}

async fn complete_plex_pin_server_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::media_server::CompletePlexPinServerInput>,
) -> Result<Json<crate::media_server::MediaServerSummary>, ApiError> {
    let res = state.media_servers.complete_plex_pin_server(input).await?;
    state.sync.mark_dirty_if_opt_in(true, false).await;
    Ok(Json(res))
}

async fn list_media_server_libraries_handler(
    State(state): State<AppState>,
    Path(server_uid): Path<String>,
) -> Result<Json<Vec<crate::media_server::MediaServerLibrary>>, ApiError> {
    Ok(Json(state.media_servers.list_libraries(&server_uid).await?))
}

#[derive(Deserialize)]
struct SeriesSearchQuery {
    #[serde(default)]
    q: Option<String>,
}

async fn list_media_server_series_handler(
    State(state): State<AppState>,
    Path((server_uid, library_id)): Path<(String, String)>,
    Query(query): Query<SeriesSearchQuery>,
) -> Result<Json<Vec<crate::media_server::MediaServerSeries>>, ApiError> {
    Ok(Json(
        state
            .media_servers
            .list_series(&server_uid, &library_id, query.q.as_deref())
            .await?,
    ))
}

async fn get_media_server_series_detail_handler(
    State(state): State<AppState>,
    Path((server_uid, series_id)): Path<(String, String)>,
) -> Result<Json<crate::media_server::MediaServerSeriesDetail>, ApiError> {
    Ok(Json(
        state
            .media_servers
            .get_series_detail(&server_uid, &series_id)
            .await?,
    ))
}

async fn get_media_server_poster_handler(
    State(state): State<AppState>,
    Path((server_uid, item_id)): Path<(String, String)>,
) -> Response {
    match state
        .media_servers
        .fetch_poster_bytes(&server_uid, &item_id)
        .await
    {
        Ok((bytes, mime)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime)
            .header(header::CACHE_CONTROL, "private, max-age=3600")
            .header("X-Content-Type-Options", "nosniff")
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn import_media_server_series_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::media_server::ImportMediaServerSeriesInput>,
) -> Result<Json<crate::media_server::ImportMediaServerSeriesResult>, ApiError> {
    Ok(Json(state.media_servers.import_series(input).await?))
}

async fn refresh_media_server_work_handler(
    State(state): State<AppState>,
    Path(work_uid): Path<String>,
) -> Result<Json<crate::media_server::RefreshMediaServerWorkResult>, ApiError> {
    Ok(Json(
        state.media_servers.refresh_work_episodes(&work_uid).await?,
    ))
}

async fn prepare_media_server_playback_handler(
    State(state): State<AppState>,
    Path(unit_uid): Path<String>,
) -> Result<Json<crate::media_server::MediaServerPlaybackContext>, ApiError> {
    Ok(Json(
        state.media_servers.prepare_episode_playback(&unit_uid).await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FetchMediaServerSubtitlePayload {
    track_id: String,
}

async fn fetch_media_server_subtitle_handler(
    State(state): State<AppState>,
    Path(unit_uid): Path<String>,
    Json(payload): Json<FetchMediaServerSubtitlePayload>,
) -> Result<Json<crate::video::VideoSubtitleTrack>, ApiError> {
    Ok(Json(
        state
            .media_servers
            .fetch_and_attach_subtitle_track(crate::media_server::FetchMediaServerSubtitleInput {
                unit_uid,
                track_id: payload.track_id,
            })
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportMediaServerProgressPayload {
    state: String,
    position_seconds: f64,
    duration_seconds: f64,
}

async fn report_media_server_progress_handler(
    State(state): State<AppState>,
    Path(unit_uid): Path<String>,
    Json(payload): Json<ReportMediaServerProgressPayload>,
) -> Result<StatusCode, ApiError> {
    state
        .media_servers
        .report_playback_progress(crate::media_server::ReportMediaServerProgressInput {
            unit_uid,
            state: payload.state,
            position_seconds: payload.position_seconds,
            duration_seconds: payload.duration_seconds,
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_jimaku_config_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::jimaku::JimakuConfigSummary>, ApiError> {
    Ok(Json(crate::jimaku::get_config(&state.db).await?))
}

async fn save_jimaku_config_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::jimaku::SaveJimakuConfigInput>,
) -> Result<Json<crate::jimaku::JimakuConfigSummary>, ApiError> {
    let res = crate::jimaku::save_config(&state.db, input).await?;
    state.sync.mark_dirty_if_opt_in(false, true).await;
    Ok(Json(res))
}

async fn test_jimaku_connection_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::jimaku::TestJimakuConnectionInput>,
) -> Result<Json<crate::jimaku::JimakuTestResult>, ApiError> {
    Ok(Json(
        crate::jimaku::test_connection(&state.db, input.api_key).await?,
    ))
}

async fn search_jimaku_entries_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::jimaku::JimakuSearchInput>,
) -> Result<Json<Vec<crate::jimaku::JimakuEntry>>, ApiError> {
    Ok(Json(crate::jimaku::search_entries(&state.db, input).await?))
}

#[derive(Deserialize)]
struct JimakuFilesQuery {
    #[serde(default)]
    episode: Option<u32>,
    #[serde(default)]
    name: Option<String>,
}

async fn list_jimaku_entry_files_handler(
    State(state): State<AppState>,
    Path(entry_id): Path<u64>,
    Query(query): Query<JimakuFilesQuery>,
) -> Result<Json<Vec<crate::jimaku::JimakuFile>>, ApiError> {
    Ok(Json(
        crate::jimaku::list_entry_files(
            &state.db,
            entry_id,
            query.episode,
            query.name.as_deref(),
        )
        .await?,
    ))
}

async fn inspect_jimaku_archive_handler(
    Json(input): Json<crate::jimaku::JimakuInspectArchiveInput>,
) -> Result<Json<crate::jimaku::JimakuArchivePreview>, ApiError> {
    Ok(Json(crate::jimaku::inspect_archive_file(input).await?))
}

async fn download_jimaku_subtitle_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::jimaku::JimakuDownloadSubtitleInput>,
) -> Result<Json<crate::video::VideoSubtitleTrack>, ApiError> {
    Ok(Json(
        crate::jimaku::download_and_attach_subtitle(&state.db, &state.media_assets, input).await?,
    ))
}

async fn get_mpv_plugins_overview_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::mpv::plugins::MpvPluginsOverview>, ApiError> {
    Ok(Json(
        crate::mpv::plugins::get_overview(&state.db, state.sync.app_data_dir()).await?,
    ))
}

async fn update_mpv_plugins_config_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::mpv::plugins::UpdateMpvPluginsConfigInput>,
) -> Result<Json<crate::mpv::plugins::MpvPluginsOverview>, ApiError> {
    let _ = crate::mpv::plugins::update_config(&state.db, input).await?;
    Ok(Json(
        crate::mpv::plugins::get_overview(&state.db, state.sync.app_data_dir()).await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallMpvPluginBody {
    plugin_id: String,
}

async fn install_mpv_plugin_handler(
    State(state): State<AppState>,
    Json(body): Json<InstallMpvPluginBody>,
) -> Result<Json<crate::mpv::plugins::MpvPluginsOverview>, ApiError> {
    Ok(Json(
        crate::mpv::plugins::install_curated_plugin(
            &state.db,
            state.sync.app_data_dir(),
            &body.plugin_id,
        )
        .await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetMpvPluginEnabledBody {
    enabled: bool,
}

async fn set_mpv_plugin_enabled_handler(
    State(state): State<AppState>,
    Path(plugin_id): Path<String>,
    Json(body): Json<SetMpvPluginEnabledBody>,
) -> Result<Json<crate::mpv::plugins::MpvPluginsOverview>, ApiError> {
    let _ =
        crate::mpv::plugins::set_plugin_enabled(&state.db, &plugin_id, body.enabled).await?;
    Ok(Json(
        crate::mpv::plugins::get_overview(&state.db, state.sync.app_data_dir()).await?,
    ))
}

async fn uninstall_mpv_plugin_handler(
    State(state): State<AppState>,
    Path(plugin_id): Path<String>,
) -> Result<Json<crate::mpv::plugins::MpvPluginsOverview>, ApiError> {
    Ok(Json(
        crate::mpv::plugins::uninstall_plugin(&state.db, state.sync.app_data_dir(), &plugin_id)
            .await?,
    ))
}

async fn get_mpv_script_opt_handler(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<crate::mpv::plugins::MpvScriptOptFile>, ApiError> {
    Ok(Json(crate::mpv::plugins::read_script_opt(
        state.sync.app_data_dir(),
        &name,
    )?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveMpvScriptOptBody {
    content: String,
}

async fn save_mpv_script_opt_handler(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<SaveMpvScriptOptBody>,
) -> Result<Json<crate::mpv::plugins::MpvScriptOptFile>, ApiError> {
    Ok(Json(crate::mpv::plugins::save_script_opt(
        state.sync.app_data_dir(),
        crate::mpv::plugins::SaveMpvScriptOptInput {
            name,
            content: body.content,
        },
    )?))
}

// ---------------------------------------------------------------------------
// Kyaru Connect HTTP Parity Handlers
// ---------------------------------------------------------------------------

async fn get_connect_status_handler(
    State(state): State<AppState>,
) -> Json<crate::connect::ConnectStatus> {
    Json(state.connect.get_status().await)
}

async fn update_connect_config_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::connect::ConnectConfigUpdate>,
) -> Result<Json<crate::connect::ConnectStatus>, ApiError> {
    let status = state.connect.update_config(input).await?;
    Ok(Json(status))
}

async fn create_connect_pairing_ticket_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::connect::PairingTicketInfo>, ApiError> {
    let ticket = state.connect.create_pairing_ticket().await?;
    Ok(Json(ticket))
}

async fn respond_connect_pairing_request_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::connect::ConnectApprovePairingInput>,
) -> Result<Json<crate::connect::PendingPairingRequest>, ApiError> {
    let req = state.connect.respond_pairing_request(input).await?;
    Ok(Json(req))
}

async fn revoke_connect_client_handler(
    State(state): State<AppState>,
    Path(device_id): Path<String>,
) -> Result<Json<crate::connect::ConnectStatus>, ApiError> {
    let status = state.connect.revoke_client(&device_id).await?;
    Ok(Json(status))
}

async fn regenerate_connect_host_cert_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::connect::ConnectStatus>, ApiError> {
    let status = state.connect.regenerate_host_cert().await?;
    Ok(Json(status))
}

async fn discover_connect_lan_hosts_handler(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::connect::DiscoveredLanHost>>, ApiError> {
    let hosts = state.connect.discover_lan_hosts().await?;
    Ok(Json(hosts))
}

async fn pair_connect_with_uri_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::connect::ConnectPairingUriInput>,
) -> Result<Json<crate::connect::PairedHostSummary>, ApiError> {
    let host = state.connect.pair_with_uri(input).await?;
    Ok(Json(host))
}

async fn request_connect_pairing_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::connect::ConnectPairRequestInput>,
) -> Result<Json<crate::connect::ConnectPairRequestResult>, ApiError> {
    let res = state.connect.request_pairing(input).await?;
    Ok(Json(res))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectPollBody {
    host_url: String,
    request_id: String,
}

async fn poll_connect_pairing_handler(
    State(state): State<AppState>,
    Json(body): Json<ConnectPollBody>,
) -> Result<Json<crate::connect::ConnectPairRequestResult>, ApiError> {
    let res = state
        .connect
        .poll_pairing(&body.host_url, &body.request_id)
        .await?;
    Ok(Json(res))
}

async fn complete_connect_pin_pairing_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::connect::ConnectCompletePinInput>,
) -> Result<Json<crate::connect::PairedHostSummary>, ApiError> {
    let host = state.connect.complete_pin_pairing(input).await?;
    Ok(Json(host))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectSelectHostBody {
    #[serde(default)]
    host_id: Option<String>,
}

async fn switch_connect_host_handler(
    State(state): State<AppState>,
    Json(body): Json<ConnectSelectHostBody>,
) -> Result<Json<crate::connect::ConnectStatus>, ApiError> {
    let status = state.connect.switch_host(body.host_id).await?;
    Ok(Json(status))
}

async fn remove_connect_host_handler(
    State(state): State<AppState>,
    Path(host_id): Path<String>,
) -> Result<Json<crate::connect::ConnectStatus>, ApiError> {
    let status = state.connect.remove_host(&host_id).await?;
    Ok(Json(status))
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectSyncNowBody {
    #[serde(default)]
    reason: Option<String>,
}

async fn run_connect_sync_now_handler(
    State(state): State<AppState>,
    body: Option<Json<ConnectSyncNowBody>>,
) -> Result<Json<crate::sync::SyncRunResult>, SyncApiError> {
    let reason = body.and_then(|Json(b)| b.reason);
    let res = state.connect.run_sync_now(reason).await?;
    Ok(Json(res))
}

async fn refresh_connect_watch_shelf_handler(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::video::WatchShelfWork>>, ApiError> {
    let works = state
        .connect
        .refresh_watch_shelf(state.allow_lan)
        .await?;
    Ok(Json(works))
}

async fn download_connect_video_handler(
    State(state): State<AppState>,
    Path(unit_uid): Path<String>,
) -> Result<Json<crate::connect::DownloadConnectVideoResult>, ApiError> {
    let res = state.connect.download_connect_video(&unit_uid).await?;
    Ok(Json(res))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectHostDictLookupBody {
    text: String,
    #[serde(default)]
    scan_length: Option<usize>,
}

async fn lookup_connect_host_dictionary_handler(
    State(state): State<AppState>,
    Json(body): Json<ConnectHostDictLookupBody>,
) -> Result<Json<crate::dictionary::DictionaryLookupResponse>, ApiError> {
    let res = state
        .connect
        .lookup_host_dictionary(&body.text, body.scan_length)
        .await?;
    Ok(Json(res))
}

async fn respond_connect_dictionary_lookup_handler(
    State(state): State<AppState>,
    Json(input): Json<crate::connect::ConnectDictLookupResponseInput>,
) -> Result<Json<crate::connect::ConnectAck>, ApiError> {
    state.connect.respond_dictionary_lookup(input)?;
    Ok(Json(crate::connect::ConnectAck { ok: true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use image::{ImageBuffer, ImageFormat, Rgba};
    use std::io::{Cursor, Write};
    use tempfile::tempdir;
    use tower::ServiceExt;

    #[tokio::test]
    async fn epub_open_chapter_resource_and_search_roundtrip() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("web_epub.db")).expect("open db");
        let app = build_router(db);

        let create_work = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works")
                    .header("host", "127.0.0.1:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"title":"本好きの下剋上","category":"Reading","subcategory":"Light Novel"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_work.status(), StatusCode::CREATED);
        let work_json: serde_json::Value =
            serde_json::from_slice(&create_work.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let work_uid = work_json["work"]["uid"].as_str().unwrap().to_string();

        let create_unit = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/works/{work_uid}/units"))
                    .header("host", "127.0.0.1:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"workUid":"","unitKind":"volume","numberLabel":"1","title":"第一部"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_unit.status(), StatusCode::OK);
        let unit_json: serde_json::Value =
            serde_json::from_slice(&create_unit.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let unit_uid = unit_json["uid"].as_str().unwrap().to_string();

        // Build minimal EPUB 3 archive in memory
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            ).unwrap();
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(
                r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">book-web-1</dc:identifier>
    <dc:title>本好きの下剋上</dc:title>
    <dc:language>ja</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="cover" href="Images/cover.png" media-type="image/png" properties="cover-image"/>
    <item id="ch1" href="Text/ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine page-progression-direction="rtl"><itemref idref="ch1"/></spine>
</package>"#
                    .as_bytes(),
            )
            .unwrap();
            zw.start_file("OEBPS/Images/cover.png", opts).unwrap();
            zw.write_all(b"\x89PNG\r\n\x1a\nWEBTEST").unwrap();
            zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
            zw.write_all(
                r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="Text/ch1.xhtml">第一章</a></li></ol></nav></body></html>"#
                    .as_bytes(),
            )
            .unwrap();
            zw.start_file("OEBPS/Text/ch1.xhtml", opts).unwrap();
            zw.write_all(
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>美味しいパンを焼いた。</p><img src="../Images/cover.png"/></body></html>"#
                    .as_bytes(),
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let epub_bytes = cursor.into_inner();

        let upload = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/units/{unit_uid}/media/upload?fileName=vol1.epub"))
                    .header("host", "127.0.0.1:3031")
                    .header("x-kyaru-api", "1")
                    .body(Body::from(epub_bytes))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upload.status(), StatusCode::OK);

        let manifest_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/epub"))
                    .header("host", "127.0.0.1:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(manifest_resp.status(), StatusCode::OK);
        let manifest: serde_json::Value =
            serde_json::from_slice(&manifest_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(manifest["title"], "本好きの下剋上");
        assert_eq!(manifest["totalChars"], 11);
        assert_eq!(
            manifest["coverHref"],
            format!("/api/v1/units/{unit_uid}/epub/assets/OEBPS/Images/cover.png")
        );

        let chapter_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/epub/chapters/0"))
                    .header("host", "127.0.0.1:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(chapter_resp.status(), StatusCode::OK);
        let chapter: serde_json::Value =
            serde_json::from_slice(&chapter_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert!(chapter["bodyHtml"]
            .as_str()
            .unwrap()
            .contains(&format!("/api/v1/units/{unit_uid}/epub/assets/OEBPS/Images/cover.png")));

        let asset_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/units/{unit_uid}/epub/assets/OEBPS/Images/cover.png"
                    ))
                    .header("host", "127.0.0.1:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(asset_resp.status(), StatusCode::OK);
        assert_eq!(
            asset_resp.headers().get("x-content-type-options").unwrap(),
            "nosniff"
        );
        let asset_bytes = asset_resp.into_body().collect().await.unwrap().to_bytes();
        assert!(asset_bytes.starts_with(b"\x89PNG"));

        let bad_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/units/{unit_uid}/epub/resource?path=../../etc/passwd"
                    ))
                    .header("host", "127.0.0.1:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

        let search_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/units/{unit_uid}/epub/search?q=%E7%BE%8E%E5%91%B3"
                    ))
                    .header("host", "127.0.0.1:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(search_resp.status(), StatusCode::OK);
        let hits: serde_json::Value =
            serde_json::from_slice(&search_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["chapterIndex"], 0);
        assert_eq!(hits[0]["charOffset"], 0);
    }

    #[tokio::test]
    async fn manga_http_endpoints_enforce_lan_guards_and_preserve_mokuro_uri_on_progress_save() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("web_manga.db")).expect("open db");
        let app = build_router(db.clone());

        // Build minimal 4x6 PNG and CBZ archive
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(4, 6, Rgba([240, 240, 250, 255]));
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .expect("encode png");
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("001.png", opts).unwrap();
            zw.write_all(&png_bytes).unwrap();
            zw.start_file("002.png", opts).unwrap();
            zw.write_all(&png_bytes).unwrap();
            zw.finish().unwrap();
        }
        let cbz_bytes = cursor.into_inner();

        // Import CBZ via HTTP upload
        let import_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/manga/import/upload?fileName=yotsuba_01.cbz")
                    .header("host", "127.0.0.1:3031")
                    .header("x-kyaru-api", "1")
                    .body(Body::from(cbz_bytes))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(import_resp.status(), StatusCode::OK);
        let imported: serde_json::Value = serde_json::from_slice(
            &import_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        let unit_uid = imported["unit"]["uid"].as_str().unwrap().to_string();
        assert_eq!(imported["manifest"]["pageCount"], 2);
        assert_eq!(imported["manifest"]["hasMokuro"], false);

        // Fetch manifest
        let manifest_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/manga"))
                    .header("host", "127.0.0.1:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(manifest_resp.status(), StatusCode::OK);
        let manifest: serde_json::Value = serde_json::from_slice(
            &manifest_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(manifest["pageCount"], 2);
        assert_eq!(
            manifest["pages"][0]["imageUrl"],
            format!("/api/v1/units/{unit_uid}/manga/pages/0")
        );

        // Fetch page image with MIME & nosniff header
        let page_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/manga/pages/0"))
                    .header("host", "127.0.0.1:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(page_resp.status(), StatusCode::OK);
        assert_eq!(
            page_resp.headers().get("content-type").unwrap(),
            "image/png"
        );
        assert_eq!(
            page_resp.headers().get("x-content-type-options").unwrap(),
            "nosniff"
        );
        let page_bytes = page_resp.into_body().collect().await.unwrap().to_bytes();
        assert!(page_bytes.starts_with(b"\x89PNG"));

        // Attach .mokuro sidecar via upload
        let mokuro_json = serde_json::json!({
            "title": "よつばと!",
            "volume": "vol1",
            "pages": [{
                "img_path": "001.png",
                "img_width": 4,
                "img_height": 6,
                "blocks": [{
                    "box": [0, 0, 4, 6],
                    "vertical": true,
                    "lines": ["アイスたべる！"]
                }]
            }]
        })
        .to_string();

        let attach_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/api/v1/units/{unit_uid}/manga/mokuro/upload?fileName=yotsuba_01.mokuro"
                    ))
                    .header("host", "127.0.0.1:3031")
                    .header("x-kyaru-api", "1")
                    .body(Body::from(mokuro_json))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(attach_resp.status(), StatusCode::OK);
        let attached: serde_json::Value = serde_json::from_slice(
            &attach_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(attached["hasMokuro"], true);
        assert_eq!(attached["mokuroSource"], "attached");

        // Verify OCR search hits attached sidecar
        let search_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/units/{unit_uid}/manga/search?q=%E3%82%A2%E3%82%A4%E3%82%B9"
                    ))
                    .header("host", "127.0.0.1:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(search_resp.status(), StatusCode::OK);
        let hits: serde_json::Value = serde_json::from_slice(
            &search_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["pageIndex"], 0);

        // Read persisted mokuro_asset_uri before progress PUT attempt
        let uid_for_read = unit_uid.clone();
        let before_uri = db
            .read(move |conn| {
                let u = crate::db::library::get_unit_by_uid(conn, &uid_for_read)?;
                let p: crate::media_assets::UnitReaderProgress =
                    serde_json::from_str(&u.reader_progress_json).unwrap();
                Ok(p.manga.and_then(|m| m.mokuro_asset_uri))
            })
            .await
            .expect("read uri");
        assert!(before_uri
            .as_deref()
            .is_some_and(|u| u.starts_with("managed://")));

        // Attempt to overwrite mokuroAssetUri via PUT /api/v1/units/{uid}/progress -> must preserve existing URI
        let put_progress = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/units/{unit_uid}/progress"))
                    .header("host", "127.0.0.1:3031")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "progress": {
                                "schemaVersion": 1,
                                "activeSurface": "manga",
                                "percentComplete": 50.0,
                                "manga": {
                                    "currentPage": 2,
                                    "totalPages": 2,
                                    "mokuroAssetUri": "/etc/passwd"
                                }
                            },
                            "markOpened": false,
                            "autoSetOngoing": false
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_progress.status(), StatusCode::OK);

        let uid_for_check = unit_uid.clone();
        let after_uri = db
            .read(move |conn| {
                let u = crate::db::library::get_unit_by_uid(conn, &uid_for_check)?;
                let p: crate::media_assets::UnitReaderProgress =
                    serde_json::from_str(&u.reader_progress_json).unwrap();
                Ok(p.manga.and_then(|m| m.mokuro_asset_uri))
            })
            .await
            .expect("check uri");
        assert_eq!(after_uri, before_uri);

        // Detach sidecar
        let detach_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/units/{unit_uid}/manga/mokuro"))
                    .header("host", "127.0.0.1:3031")
                    .header("x-kyaru-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(detach_resp.status(), StatusCode::OK);
        let detached: serde_json::Value = serde_json::from_slice(
            &detach_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(detached["hasMokuro"], false);
        assert_eq!(detached["mokuroSource"], "none");

        // All local-path manga endpoints must return 403 FORBIDDEN when allow_lan = true
        let lan_app = build_router_with_options(
            db,
            WebApiOptions {
                allow_lan: true,
                scope: ApiScope::Full,
            },
        );
        for uri in [
            "/api/v1/manga/import/inspect-path".to_string(),
            "/api/v1/manga/import/path".to_string(),
            format!("/api/v1/units/{unit_uid}/manga/mokuro/path"),
        ] {
            let resp = lan_app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header("host", "192.168.1.20:3031")
                        .header("x-kyaru-api", "1")
                        .header("content-type", "application/json")
                        .body(Body::from(r#"{"localPath":"/tmp/secret.cbz"}"#))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        }
    }

    #[tokio::test]
    async fn web_api_round_trip_marks_sync_dirty_and_uses_tag_uids() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("web_api.db")).expect("open db");
        let app = build_router(db.clone());

        let tag_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/tags")
                    .header("host", "127.0.0.1:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"namespace":"genre","name":"Economy"}"#))
                    .expect("build tag req"),
            )
            .await
            .expect("tag resp");
        assert_eq!(tag_resp.status(), StatusCode::CREATED);
        let tag_json: serde_json::Value = serde_json::from_slice(
            &tag_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert!(tag_json.get("id").is_none(), "internal rowid must not leak");
        let tag_uid = tag_json["uid"].as_str().expect("tag uid");

        let create_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works")
                    .header("host", "localhost:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{
                            "title":"Spice and Wolf",
                            "variant":"LN",
                            "category":"Reading",
                            "subcategory":"Light Novel",
                            "description":"Long synopsis omitted from snapshot",
                            "tagUids":["{tag_uid}"]
                        }}"#
                    )))
                    .expect("build request"),
            )
            .await
            .expect("create response");
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        assert!(db.is_sync_dirty());

        let work_bytes = create_resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let created_detail: serde_json::Value =
            serde_json::from_slice(&work_bytes).expect("parse work detail json");
        let work_uid = created_detail["work"]["uid"].as_str().expect("work uid");

        let unit_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/works/{work_uid}/units"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{
                            "workUid":"",
                            "unitKind":"volume",
                            "sortIndex":1,
                            "numberLabel":"1",
                            "title":"Volume 1",
                            "characterCount":95000,
                            "trackingStatus":"Complete"
                        }"#,
                    ))
                    .expect("build unit req"),
            )
            .await
            .expect("unit response");
        assert_eq!(unit_resp.status(), StatusCode::OK);

        let snap_resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/library/snapshot")
                    .body(Body::empty())
                    .expect("build snap req"),
            )
            .await
            .expect("snap response");
        assert_eq!(snap_resp.status(), StatusCode::OK);
        let snap_bytes = snap_resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let snap: serde_json::Value =
            serde_json::from_slice(&snap_bytes).expect("parse snapshot");
        let summary = &snap["works"][0];
        assert!(summary.get("description").is_none());
        assert_eq!(summary["tagUids"], serde_json::json!([tag_uid]));
        assert_eq!(summary["unitCount"], 1);
        assert_eq!(summary["completedUnitCount"], 1);
        assert_eq!(summary["totalUnitChars"], 95000);
    }

    #[tokio::test]
    async fn web_api_rejects_dns_rebinding_host_and_missing_csrf_proof() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("guard.db")).expect("open db");
        let app = build_router(db);

        let bad_host = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/health")
                    .header("host", "evil.attacker.invalid:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_host.status(), StatusCode::FORBIDDEN);

        let missing_csrf = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/tags")
                    .header("host", "127.0.0.1:3031")
                    .header("content-type", "text/plain")
                    .body(Body::from(r#"{"name":"x"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing_csrf.status(), StatusCode::FORBIDDEN);

        let with_api_header = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/works/nonexistent")
                    .header("host", "127.0.0.1:3031")
                    .header("x-kyaru-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(with_api_header.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn web_api_serves_stored_cover_with_immutable_headers() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("covers_test.db")).expect("open db");
        let covers = CoverStore::new(dir.path().join("covers")).expect("cover store");

        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(2, 2, Rgba([10, 20, 30, 255]));
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, ImageFormat::Png).unwrap();
        let png_bytes = png.into_inner();
        let sha = covers.store_bytes(&png_bytes).unwrap();

        let app = build_router_with_state(db, covers, WebApiOptions::default());

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/covers/{sha}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers().get(header::CONTENT_TYPE).unwrap(), "image/png");
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body.as_ref(), png_bytes.as_slice());
    }

    #[tokio::test]
    async fn automation_scope_omits_proxy_routes_and_allow_lan_restricts_to_private_ips() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("scope_test.db")).expect("open db");
        let covers = CoverStore::new(dir.path().join("covers")).expect("cover store");
        let app = build_router_with_state(
            db,
            covers,
            WebApiOptions {
                allow_lan: true,
                scope: ApiScope::Automation,
            },
        );

        let proxy_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/proxy/fetch")
                    .header("host", "192.168.1.25:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"url":"https://example.com","method":"GET"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(proxy_resp.status(), StatusCode::NOT_FOUND);

        let cover_dl_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/covers/download")
                    .header("host", "100.64.0.5:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"url":"https://example.com/a.png"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            matches!(
                cover_dl_resp.status(),
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "unexpected status for omitted cover download route: {}",
            cover_dl_resp.status()
        );

        let public_ip_host = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/health")
                    .header("host", "8.8.8.8:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(public_ip_host.status(), StatusCode::FORBIDDEN);

        let lan_ok = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/health")
                    .header("host", "192.168.1.25:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_ok.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn reading_events_auto_resolve_unit_number_and_kechimochi_shim_preserves_gsm_markers() {
        let dir = tempdir().expect("tempdir");
        let db = DbHandle::open(dir.path().join("m3_http.db")).expect("open db");
        let app = build_router(db.clone());

        // 1. Kechimochi /api/version & /api/media upsert preserving gsm_sync
        let ver = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/version")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ver.status(), StatusCode::OK);
        let ver_json: serde_json::Value =
            serde_json::from_slice(&ver.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(ver_json, serde_json::json!("http-0.3.2"));

        let media_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/media")
                    .header("x-kechimochi-api", "my-token")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{
                            "title":"Frieren",
                            "content_type":"Anime",
                            "extra_data":{"gsm_sync":"obs-frieren"}
                        }"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(media_resp.status(), StatusCode::CREATED);
        let media_id_json: serde_json::Value =
            serde_json::from_slice(&media_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let media_id = media_id_json.as_i64().expect("POST /api/media returns bare integer id");
        assert!(media_id > 0);

        let get_media_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/media/{media_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_media_resp.status(), StatusCode::OK);
        let media_json: serde_json::Value =
            serde_json::from_slice(&get_media_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let work_uid = media_json["uid"].as_str().unwrap().to_string();

        // PUT /api/media/:id without gsm_sync must preserve existing gsm_sync
        let put_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/media/{media_id}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{
                            "title":"Frieren",
                            "content_type":"Anime",
                            "extra_data":{"Score":"9.1"}
                        }"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_resp.status(), StatusCode::OK);
        let put_json: serde_json::Value =
            serde_json::from_slice(&put_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let put_extra_str = put_json["extra_data"]
            .as_str()
            .expect("extra_data must be a JSON string");
        let put_extra_obj: serde_json::Value = serde_json::from_str(put_extra_str).unwrap();
        assert_eq!(put_extra_obj["gsm_sync"], "obs-frieren");

        // Scaffold Episode 04 unit
        let unit_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/works/{work_uid}/units"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{
                            "workUid":"",
                            "unitKind":"episode",
                            "sortIndex":4,
                            "numberLabel":"4",
                            "title":"Episode 4"
                        }"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unit_resp.status(), StatusCode::OK);
        let unit_json: serde_json::Value =
            serde_json::from_slice(&unit_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let unit_uid = unit_json["uid"].as_str().unwrap().to_string();

        // 2. Post reading event by (title, unitNumberLabel: "04") + heartbeat -> auto-resolves unitUid
        let ev_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/events/reading")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{
                            "title":"Frieren",
                            "category":"Watching",
                            "subcategory":"Anime",
                            "unitNumberLabel":"04",
                            "rawText":"旅の終わりだ。",
                            "mediaPositionMs":15000
                        }"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ev_resp.status(), StatusCode::OK);
        let ev_json: serde_json::Value =
            serde_json::from_slice(&ev_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(ev_json["activeUnitUid"], unit_uid);

        // 3. Post Kechimochi log with [GSM sync:abc] marker
        let log_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/logs")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{
                            "media_id":{media_id},
                            "activity_type":"Watching",
                            "duration_minutes":24.0,
                            "characters":1200,
                            "date":"2026-12-10",
                            "notes":"Ep 4 [GSM sync:abc-123]"
                        }}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(log_resp.status(), StatusCode::CREATED);
        let log_id_json: serde_json::Value =
            serde_json::from_slice(&log_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let log_id = log_id_json.as_i64().expect("POST /api/logs returns bare integer id");
        assert!(log_id > 0);

        let dash_resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/dashboard/snapshot")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(dash_resp.status(), StatusCode::OK);
        let dash_json: serde_json::Value =
            serde_json::from_slice(&dash_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert!(dash_json["allTimeCharacters"].as_i64().unwrap() >= 1200);
        assert!(dash_json["recentSessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["notes"] == "Ep 4 [GSM sync:abc-123]"));
    }

    #[tokio::test]
    async fn kechimochi_duplicate_gsm_sync_upserts_and_reinfer_category() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let app = build_router(db);

        // Create as Unknown, then update with content_type: "Anime" -> category must update to Watching
        let create_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/media")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Bocchi","content_type":"Unknown"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let created_id: serde_json::Value =
            serde_json::from_slice(&create_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let media_id = created_id.as_i64().expect("POST /api/media returns bare integer id");

        let get_created = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/media/{media_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let created: serde_json::Value =
            serde_json::from_slice(&get_created.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let work_uid = created["uid"].as_str().unwrap().to_string();

        let check_mod = |expected: &str| {
            let app = app.clone();
            let uid = work_uid.clone();
            let expected = expected.to_string();
            async move {
                let r = app
                    .oneshot(
                        Request::builder()
                            .method("GET")
                            .uri(format!("/api/v1/works/{uid}"))
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let j: serde_json::Value =
                    serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes())
                        .unwrap();
                assert_eq!(j["work"]["category"], expected);
            }
        };
        check_mod("Reading").await;

        let upd_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/media")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Bocchi","content_type":"Anime"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upd_resp.status(), StatusCode::CREATED);
        check_mod("Watching").await;

        // Duplicate POST /api/logs with same [GSM sync:...] marker must upsert instead of duplicating
        for chars in [500, 1100] {
            let log_resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/logs")
                        .header("content-type", "application/json")
                        .body(Body::from(format!(
                            r#"{{
                                "media_id":{media_id},
                                "activity_type":"Watching",
                                "duration_minutes":24.0,
                                "characters":{chars},
                                "date":"2026-12-10",
                                "notes":"Ep 1 [GSM sync:dup-99]"
                            }}"#
                        )))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(log_resp.status(), StatusCode::CREATED);
        }

        let list_resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/logs")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let logs: Vec<serde_json::Value> =
            serde_json::from_slice(&list_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let matching: Vec<_> = logs
            .iter()
            .filter(|l| l["notes"] == "Ep 1 [GSM sync:dup-99]")
            .collect();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0]["characters"], 1100);
    }

    #[tokio::test]
    async fn kechimochi_full_gsm_sync_protocol_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("gsm_roundtrip.db")).unwrap();
        let covers = CoverStore::new(dir.path().join("covers")).unwrap();

        let auto_app = build_router_with_state(
            db.clone(),
            covers.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Automation,
            },
        );
        let full_app = build_router_with_state(
            db.clone(),
            covers,
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );

        // 1. GET /api/version returns JSON string "http-0.3.2"
        let ver_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/version")
                    .header("x-kechimochi-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ver_resp.status(), StatusCode::OK);
        let ver_val: serde_json::Value =
            serde_json::from_slice(&ver_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(ver_val.as_str(), Some("http-0.3.2"));

        // 2. POST /api/media with GSM payload returns bare u64 ID
        let gsm_extra = r#"{"VNDB ID": "v1234", "gsm_sync": "{\"key\": \"abc\", \"source\": \"src1\"}"}"#;
        let create_body = serde_json::json!({
            "id": serde_json::Value::Null,
            "uid": "11111111-2222-5333-8444-555555555555",
            "title": "Steins;Gate",
            "variant": "",
            "default_activity_type": "Playing",
            "content_type": "Visual Novel",
            "status": "Planned",
            "tracking_status": "Not Started",
            "language": "Japanese",
            "description": "El Psy Kongroo",
            "cover_image": "",
            "extra_data": gsm_extra,
        });
        let create_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/media")
                    .header("x-kechimochi-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&create_body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let created_val: serde_json::Value =
            serde_json::from_slice(&create_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let media_id = created_val
            .as_u64()
            .filter(|&id| id > 0)
            .expect("POST /api/media must return bare positive integer ID");

        // 3. GET /api/media returns spaced JSON extra_data and mapped fields
        let list_media_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/media")
                    .header("x-kechimochi-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_media_resp.status(), StatusCode::OK);
        let media_rows: Vec<serde_json::Value> = serde_json::from_slice(
            &list_media_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(media_rows.len(), 1);
        let row = &media_rows[0];
        assert_eq!(row["id"].as_u64(), Some(media_id));
        assert_eq!(row["uid"], "11111111-2222-5333-8444-555555555555");
        assert_eq!(row["status"], "Planned");
        assert_eq!(row["tracking_status"], "Not Started");
        assert_eq!(row["default_activity_type"], "Playing");
        assert_eq!(row["cover_image"], "");
        assert_eq!(row["extra_data"].as_str(), Some(gsm_extra));

        // 4. POST /api/covers/{id} under Automation scope returns 403 (not 405)
        let mut png_bytes = Vec::new();
        image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_pixel(
            1,
            1,
            image::Rgba([255, 0, 0, 255]),
        )
        .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .unwrap();
        let boundary = "gsmtestboundary";
        let mut mp_body = Vec::new();
        mp_body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"gsm-cover.png\"\r\nContent-Type: image/png\r\n\r\n"
            )
            .as_bytes(),
        );
        mp_body.extend_from_slice(&png_bytes);
        mp_body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mp_ct = format!("multipart/form-data; boundary={boundary}");

        let auto_cover_resp = auto_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/covers/{media_id}"))
                    .header("x-kechimochi-api", "1")
                    .header("content-type", &mp_ct)
                    .body(Body::from(mp_body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auto_cover_resp.status(), StatusCode::FORBIDDEN);

        // 5. POST /api/covers/{id} under Full scope accepts multipart "file" part & returns { path }
        let full_cover_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/covers/{media_id}"))
                    .header("x-kechimochi-api", "1")
                    .header("content-type", &mp_ct)
                    .body(Body::from(mp_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(full_cover_resp.status(), StatusCode::OK);
        let cover_json: serde_json::Value = serde_json::from_slice(
            &full_cover_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        let cover_path = cover_json["path"]
            .as_str()
            .expect("cover upload must return path string")
            .to_string();
        assert!(cover_path.starts_with("/api/v1/covers/"));

        let media_after_cover = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/media/{media_id}"))
                    .header("x-kechimochi-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let media_after_json: serde_json::Value = serde_json::from_slice(
            &media_after_cover
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(media_after_json["cover_image"].as_str(), Some(cover_path.as_str()));

        // 6. POST /api/logs returns bare u64 ID; GET /api/logs returns integer duration_minutes
        let marker = format!("[GSM sync:{}:{}]", "a".repeat(32), "b".repeat(64));
        let log_create_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/logs")
                    .header("x-kechimochi-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&serde_json::json!({
                            "id": serde_json::Value::Null,
                            "media_id": media_id,
                            "activity_type": "Playing",
                            "duration_minutes": 45,
                            "characters": 3200,
                            "date": "2026-12-20",
                            "notes": marker,
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(log_create_resp.status(), StatusCode::CREATED);
        let log_id_val: serde_json::Value = serde_json::from_slice(
            &log_create_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        let log_id = log_id_val
            .as_u64()
            .filter(|&id| id > 0)
            .expect("POST /api/logs must return bare positive integer ID");

        let logs_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/logs")
                    .header("x-kechimochi-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let logs: Vec<serde_json::Value> =
            serde_json::from_slice(&logs_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0]["id"].as_u64(), Some(log_id));
        assert_eq!(logs[0]["duration_minutes"].as_i64(), Some(45));
        assert_eq!(logs[0]["characters"].as_i64(), Some(3200));

        // 7. PUT /api/logs/{id} updates and returns valid JSON; DELETE returns 200 JSON null
        let log_put_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/logs/{log_id}"))
                    .header("x-kechimochi-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&serde_json::json!({
                            "id": log_id,
                            "media_id": media_id,
                            "duration_minutes": 60,
                            "characters": 4500,
                            "date": "2026-12-20",
                            "notes": marker,
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(log_put_resp.status(), StatusCode::OK);
        let log_put_json: serde_json::Value =
            serde_json::from_slice(&log_put_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(log_put_json["duration_minutes"].as_i64(), Some(60));
        assert_eq!(log_put_json["activity_type"], "Playing");
        assert_eq!(log_put_json["characters"].as_i64(), Some(4500));

        let log_del_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/logs/{log_id}"))
                    .header("x-kechimochi-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(log_del_resp.status(), StatusCode::OK);
        let del_json: serde_json::Value =
            serde_json::from_slice(&log_del_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(del_json, serde_json::Value::Null);

        let logs_after_del = full_app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/logs")
                    .header("x-kechimochi-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let remaining: Vec<serde_json::Value> = serde_json::from_slice(
            &logs_after_del.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert!(remaining.is_empty());
    }

    #[tokio::test]
    async fn deleting_active_session_clears_runtime_cache_and_anki_proxy_guards_scope() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let covers = CoverStore::new(dir.path().join("covers")).unwrap();
        let auto_app = build_router_with_state(
            db.clone(),
            covers,
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Automation,
            },
        );

        // Forbidden Anki action in automation scope -> 403
        let anki_resp = auto_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/anki-proxy")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"action":"deleteNotes","version":6,"params":{"notes":[1]}}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(anki_resp.status(), StatusCode::FORBIDDEN);
        assert!(SAFE_ANKI_ACTIONS.contains(&"storeMediaFile"));
        assert!(SAFE_ANKI_ACTIONS.contains(&"updateNoteFields"));
        assert!(!SAFE_ANKI_ACTIONS.contains(&"deleteNotes"));
        assert_eq!(
            crate::anki::strip_anki_html_headword("<ruby>漢<rt>かん</rt>字<rt>じ</rt></ruby>&nbsp;"),
            "漢字"
        );

        let app = build_router(db);

        // Create work & post reading event -> active session created
        let _ = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Test Novel","category":"Reading"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        let ev1 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/events/reading")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Test Novel","rawText":"こんにちは"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ev1.status(), StatusCode::OK);
        let snap1: serde_json::Value =
            serde_json::from_slice(&ev1.into_body().collect().await.unwrap().to_bytes()).unwrap();
        let sess1 = snap1["activeSessionUid"].as_str().unwrap().to_string();

        // Delete active session -> subsequent event must create a new session (not fail FK)
        let del_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/sessions/{sess1}"))
                    .header("x-kyaru-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);

        let ev2 = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/events/reading")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Test Novel","rawText":"こんばんは"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ev2.status(), StatusCode::OK);
        let snap2: serde_json::Value =
            serde_json::from_slice(&ev2.into_body().collect().await.unwrap().to_bytes()).unwrap();
        let sess2 = snap2["activeSessionUid"].as_str().unwrap().to_string();
        assert_ne!(sess1, sess2);
    }

    #[tokio::test]
    async fn automation_scope_blocks_anki_config_sync_nlp_backfill_and_goal_mutations() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let covers = CoverStore::new(dir.path().join("covers")).unwrap();
        let auto_app = build_router_with_state(
            db.clone(),
            covers,
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Automation,
            },
        );

        for (method, uri, body) in [
            ("PUT", "/api/v1/anki/config", r#"{"enabled":true,"endpoint":"http://127.0.0.1:8765","deckFilter":"","wordFields":["Word"],"sentenceFields":["Sentence"]}"#),
            ("POST", "/api/v1/anki/sync", "{}"),
            ("POST", "/api/v1/nlp/backfill", "{}"),
            ("POST", "/api/v1/goals", r#"{"name":"g","metricType":"characters","targetValue":1000,"startDate":"2026-12-01"}"#),
        ] {
            let resp = auto_app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert!(
                matches!(resp.status(), StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED),
                "expected 404/405 for {method} {uri} in automation scope, got {}",
                resp.status()
            );
        }

        // Headword-only mining resolves existing looked-up word row with reading & sets in_anki = 1
        let app = build_router(db.clone());
        let _ = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Mine Novel","category":"Reading"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let _ = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/events/lookup")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Mine Novel","headword":"読む","reading":"よむ"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let mine_resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/events/mining")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Mine Novel","headword":"読む","ankiNoteId":777}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(mine_resp.status(), StatusCode::OK);

        let count_words: i64 = db
            .read(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM words WHERE headword = '読む' AND in_anki = 1",
                    [],
                    |r| r.get(0),
                )
                .map_err(DbError::Sqlite)
            })
            .await
            .unwrap();
        assert_eq!(count_words, 1);
    }

    #[tokio::test]
    async fn allow_lan_rejects_local_gsm_db_path() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let app = build_router_with_options(
            db,
            WebApiOptions {
                allow_lan: true,
                scope: ApiScope::Full,
            },
        );
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/sentences/gsm/preview")
                    .header("host", "192.168.1.50:48721")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"dbPath":"/etc/passwd"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn automation_scope_blocks_m5_sync_backup_and_csv_endpoints() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("auto_m5.db")).unwrap();
        let app = build_router_with_options(
            db,
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Automation,
            },
        );

        let blocked = [
            ("POST", "/api/v1/backup/export", "{}"),
            ("POST", "/api/v1/backup/import", r#"{"zipBase64":"AA=="}"#),
            ("GET", "/api/v1/csv/media/export", ""),
            ("POST", "/api/v1/csv/media/analyze", r#"{"csvContent":""}"#),
            ("GET", "/api/v1/sync/status", ""),
            ("PUT", "/api/v1/sync/config", "{}"),
            ("POST", "/api/v1/sync/run", "{}"),
            ("POST", "/api/v1/sync/units/u1/download-media", "{}"),
            ("POST", "/api/v1/sync/gdrive/oauth-config", r#"{"clientId":""}"#),
            ("POST", "/api/v1/sync/gdrive/auth/start", "{}"),
            ("POST", "/api/v1/sync/gdrive/auth/cancel", "{}"),
            ("POST", "/api/v1/sync/gdrive/disconnect", "{}"),
        ];
        for (method, uri, body) in blocked {
            let mut builder = Request::builder().method(method).uri(uri);
            if method != "GET" {
                builder = builder.header("content-type", "application/json");
            }
            let resp = app
                .clone()
                .oneshot(builder.body(Body::from(body)).unwrap())
                .await
                .unwrap();
            assert!(
                matches!(resp.status(), StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED),
                "expected 404/405 for {method} {uri} in Automation scope, got {}",
                resp.status()
            );
        }
    }

    #[tokio::test]
    async fn allow_lan_rejects_local_folder_sync_config_and_test() {
        let dir = tempdir().unwrap();
        let folder = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("lan_sync.db")).unwrap();
        let covers = CoverStore::new(dir.path().join("covers")).unwrap();
        let media_assets = MediaAssetStore::new(dir.path().join("media")).unwrap();
        let telemetry = TelemetryRuntime::new(db.clone());
        let sync = crate::sync::SyncController::new(
            dir.path().to_path_buf(),
            db.clone(),
            covers.clone(),
            telemetry.clone(),
        )
        .with_media_assets(media_assets.clone());
        let lan_app = build_router_with_services(
            db.clone(),
            covers.clone(),
            media_assets.clone(),
            telemetry.clone(),
            sync.clone(),
            WebApiOptions {
                allow_lan: true,
                scope: ApiScope::Full,
            },
        );
        let local_payload = serde_json::json!({
            "enabled": true,
            "transportKind": "local_folder",
            "profileId": "default",
            "localFolderPath": folder.path().to_string_lossy().to_string(),
        })
        .to_string();
        let put_resp = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/sync/config")
                    .header("host", "192.168.1.50:48721")
                    .header("content-type", "application/json")
                    .body(Body::from(local_payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_resp.status(), StatusCode::FORBIDDEN);

        let test_resp = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/sync/test")
                    .header("host", "192.168.1.50:48721")
                    .header("content-type", "application/json")
                    .body(Body::from(local_payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(test_resp.status(), StatusCode::FORBIDDEN);

        let backup_import_resp = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/backup/import")
                    .header("host", "192.168.1.50:48721")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"zipBase64":"AA=="}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(backup_import_resp.status(), StatusCode::FORBIDDEN);

        let local_app = build_router_with_services(
            db,
            covers,
            media_assets,
            telemetry,
            sync,
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );
        let ok_resp = local_app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/sync/config")
                    .header("host", "127.0.0.1:48721")
                    .header("content-type", "application/json")
                    .body(Body::from(local_payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);

        let status_resp = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/sync/status")
                    .header("host", "192.168.1.50:48721")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);
        let status_json: serde_json::Value =
            serde_json::from_slice(&status_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(status_json["config"]["localFolderPath"], "");

        for (uri, body) in [
            ("/api/v1/sync/gdrive/oauth-config", r#"{"clientId":"abc"}"#),
            ("/api/v1/sync/gdrive/auth/start", "{}"),
            ("/api/v1/sync/gdrive/auth/cancel", "{}"),
            ("/api/v1/sync/gdrive/disconnect", "{}"),
        ] {
            let resp = lan_app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header("host", "192.168.1.50:48721")
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "expected 403 for {uri}");
        }

        let lan_run_resp = lan_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/sync/run")
                    .header("host", "192.168.1.50:48721")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_run_resp.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn http_csv_export_analyze_apply_and_stale_token_rejection() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("csv_http.db")).unwrap();
        let app = build_router(db);

        let created_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"title":"HTTP CSV Book","category":"Reading","subcategory":"Novel","description":"Initial"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(created_resp.status(), StatusCode::CREATED);
        let created_bytes = created_resp.into_body().collect().await.unwrap().to_bytes();
        let created_json: serde_json::Value = serde_json::from_slice(&created_bytes).unwrap();
        let work_uid = created_json["work"]["uid"].as_str().unwrap().to_string();

        let export_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/csv/media/export")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(export_resp.status(), StatusCode::OK);
        let export_bytes = export_resp.into_body().collect().await.unwrap().to_bytes();
        let export_json: serde_json::Value = serde_json::from_slice(&export_bytes).unwrap();
        let orig_csv = export_json["content"].as_str().unwrap().to_string();
        assert!(!orig_csv.contains(&work_uid));

        let edited_csv = orig_csv.replace(",Initial,", ",Updated From HTTP CSV,");
        let analyze_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/csv/media/analyze")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::json!({ "csvContent": edited_csv }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(analyze_resp.status(), StatusCode::OK);
        let analyze_bytes = analyze_resp.into_body().collect().await.unwrap().to_bytes();
        let analyze_json: serde_json::Value = serde_json::from_slice(&analyze_bytes).unwrap();
        let stale_token = analyze_json["conflicts"][0]["reviewToken"]
            .as_str()
            .unwrap()
            .to_string();

        // Concurrent UI/HTTP edit invalidates reviewToken
        let mut updated_work = created_json["work"].clone();
        updated_work["description"] = serde_json::Value::String("Concurrent edit".to_string());
        let upd_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/works/{work_uid}"))
                    .header("content-type", "application/json")
                    .body(Body::from(updated_work.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upd_resp.status(), StatusCode::OK);

        let stale_apply = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/csv/media/apply")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "csvContent": edited_csv,
                            "selections": [{
                                "title": "HTTP CSV Book",
                                "variant": "",
                                "reviewToken": stale_token,
                                "action": "overwrite"
                            }]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(stale_apply.status(), StatusCode::CONFLICT);

        // Re-analyze and apply succeeds with fresh reviewToken
        let analyze2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/csv/media/analyze")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::json!({ "csvContent": edited_csv }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let a2_json: serde_json::Value =
            serde_json::from_slice(&analyze2.into_body().collect().await.unwrap().to_bytes()).unwrap();
        let fresh_token = a2_json["conflicts"][0]["reviewToken"]
            .as_str()
            .unwrap()
            .to_string();

        let fresh_apply = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/csv/media/apply")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "csvContent": edited_csv,
                            "selections": [{
                                "title": "HTTP CSV Book",
                                "variant": "",
                                "reviewToken": fresh_token,
                                "action": "overwrite"
                            }]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(fresh_apply.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn media_upload_streaming_ranges_and_hoshi_progress_roundtrip() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("m6_media.db")).unwrap();
        let app = build_router_with_options(
            db,
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );

        let create_work_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "title": "狼と香辛料",
                            "category": "Reading",
                            "subcategory": "Light Novel"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_work_resp.status(), StatusCode::CREATED);
        let work_json: serde_json::Value = serde_json::from_slice(
            &create_work_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        let work_uid = work_json["work"]["uid"].as_str().unwrap().to_string();

        let unit_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/works/{work_uid}/units"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "workUid": work_uid,
                            "unitKind": "volume",
                            "sortIndex": 1,
                            "numberLabel": "1",
                            "title": "狼と香辛料 I",
                            "trackingStatus": "Not Started"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unit_resp.status(), StatusCode::OK);
        let unit_json: serde_json::Value =
            serde_json::from_slice(&unit_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let unit_uid = unit_json["uid"].as_str().unwrap().to_string();

        // CSRF guard applies to non-JSON mutation: must include x-kyaru-api: 1
        let epub_bytes = b"0123456789abcdefghijklmnopqrstuvwxyz".to_vec();
        let upload_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/units/{unit_uid}/media/upload?fileName=vol1.epub"))
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/octet-stream")
                    .body(Body::from(epub_bytes.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upload_resp.status(), StatusCode::OK);

        let info_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/media/info"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(info_resp.status(), StatusCode::OK);
        let info_json: serde_json::Value =
            serde_json::from_slice(&info_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(info_json["sourceKind"], "managed");
        assert_eq!(info_json["assetKind"], "epub");
        assert_eq!(info_json["mediaAssetSha256"].as_str().unwrap().len(), 64);

        // HEAD & GET full response
        let head_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!("/api/v1/units/{unit_uid}/media"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(head_resp.status(), StatusCode::OK);
        assert_eq!(
            head_resp.headers().get(header::ACCEPT_RANGES).unwrap(),
            "bytes"
        );
        assert_eq!(
            head_resp.headers().get(header::CONTENT_LENGTH).unwrap(),
            &epub_bytes.len().to_string()
        );

        let full_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/media"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(full_resp.status(), StatusCode::OK);
        let full_body = full_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(full_body.as_ref(), epub_bytes.as_slice());

        // Range: bytes=2-9
        let range_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/media"))
                    .header(header::RANGE, "bytes=2-9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            range_resp.headers().get(header::CONTENT_RANGE).unwrap(),
            &format!("bytes 2-9/{}", epub_bytes.len())
        );
        let range_body = range_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(range_body.as_ref(), &epub_bytes[2..=9]);

        // Unsatisfiable range -> 416
        let bad_range_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/media"))
                    .header(header::RANGE, "bytes=999999-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_range_resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);

        // Save Hoshi progress -> unit becomes Ongoing and shows up in Continue Immersion
        let save_progress_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/units/{unit_uid}/progress"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "progress": {
                                "schemaVersion": 1,
                                "activeSurface": "epub",
                                "percentComplete": 0.0,
                                "epub": {
                                    "bookmark": {
                                        "chapterIndex": 2,
                                        "progress": 0.35,
                                        "characterCount": 14200
                                    },
                                    "highlights": [{
                                        "id": "hl-1",
                                        "character": 100,
                                        "offset": 4,
                                        "text": "銀貨",
                                        "textFurigana": "ぎんか",
                                        "color": "yellow",
                                        "createdAt": 1700000000000_i64
                                    }],
                                    "sasayaki": {
                                        "lastPosition": 12.5,
                                        "delay": 0.0,
                                        "rate": 1.0,
                                        "volume": 1.0
                                    }
                                }
                            },
                            "markOpened": true,
                            "autoSetOngoing": true
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(save_progress_resp.status(), StatusCode::OK);
        let saved_unit_json: serde_json::Value = serde_json::from_slice(
            &save_progress_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(saved_unit_json["trackingStatus"], "Ongoing");

        let continue_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/reader/continue?limit=5")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(continue_resp.status(), StatusCode::OK);
        let continue_json: serde_json::Value = serde_json::from_slice(
            &continue_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(continue_json.as_array().unwrap().len(), 1);
        assert_eq!(continue_json[0]["unit"]["uid"], unit_uid);
        assert_eq!(
            continue_json[0]["progress"]["epub"]["bookmark"]["chapterIndex"],
            2
        );

        // Unbind clears mediaAssetUri while preserving readerProgressJson
        let del_resp = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/units/{unit_uid}/media"))
                    .header("x-kyaru-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);
        let after_del_json: serde_json::Value =
            serde_json::from_slice(&del_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert!(after_del_json["mediaAssetUri"].is_null());
        let saved_prog: UnitReaderProgress = serde_json::from_str(
            after_del_json["readerProgressJson"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(saved_prog.epub.unwrap().highlights.len(), 1);
    }

    #[tokio::test]
    async fn allow_lan_blocks_local_media_bind_and_redacts_local_paths() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("lan_media.db")).unwrap();
        let epub_file = dir.path().join("secret_folder_book.epub");
        let epub_payload = b"PK\x03\x04local epub bytes";
        std::fs::write(&epub_file, epub_payload).unwrap();

        let local_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );

        let create_resp = local_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "title": "LAN Test Work",
                            "category": "Reading",
                            "subcategory": "Light Novel"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let work_json: serde_json::Value =
            serde_json::from_slice(&create_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let work_uid = work_json["work"]["uid"].as_str().unwrap().to_string();

        let unit_resp = local_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/works/{work_uid}/units"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "workUid": work_uid,
                            "unitKind": "volume",
                            "sortIndex": 1,
                            "numberLabel": "1",
                            "title": "Vol 1"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let unit_json: serde_json::Value =
            serde_json::from_slice(&unit_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let unit_uid = unit_json["uid"].as_str().unwrap().to_string();

        let bind_local_resp = local_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/units/{unit_uid}/media/bind-path"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "localPath": epub_file.to_string_lossy().to_string()
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bind_local_resp.status(), StatusCode::OK);

        let lan_app = build_router_with_options(
            db,
            WebApiOptions {
                allow_lan: true,
                scope: ApiScope::Full,
            },
        );

        let lan_bind = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/units/{unit_uid}/media/bind-path"))
                    .header("host", "192.168.1.50:48721")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "localPath": epub_file.to_string_lossy().to_string()
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_bind.status(), StatusCode::FORBIDDEN);

        let lan_relink = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/works/{work_uid}/media/relink-folder"))
                    .header("host", "192.168.1.50:48721")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "folderPath": dir.path().to_string_lossy().to_string()
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_relink.status(), StatusCode::FORBIDDEN);

        let detail_resp = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/works/{work_uid}"))
                    .header("host", "192.168.1.50:48721")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let detail_json: serde_json::Value =
            serde_json::from_slice(&detail_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(
            detail_json["units"][0]["mediaAssetUri"],
            "local:///secret_folder_book.epub"
        );

        let info_resp = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/media/info"))
                    .header("host", "192.168.1.50:48721")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let info_json: serde_json::Value =
            serde_json::from_slice(&info_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(
            info_json["mediaAssetUri"],
            "local:///secret_folder_book.epub"
        );

        let continue_resp = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/reader/continue")
                    .header("host", "192.168.1.50:48721")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let continue_json: serde_json::Value = serde_json::from_slice(
            &continue_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(
            continue_json[0]["unit"]["mediaAssetUri"],
            "local:///secret_folder_book.epub"
        );

        // Stream still serves bytes without exposing host path
        let stream_resp = lan_app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/units/{unit_uid}/media"))
                    .header("host", "192.168.1.50:48721")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(stream_resp.status(), StatusCode::OK);
        let stream_body = stream_resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(stream_body.as_ref(), epub_payload);
    }

    #[tokio::test]
    async fn epub_import_http_strips_tags_and_enforces_allow_lan_guard() {
        use std::io::{Cursor, Write};
        use zip::write::SimpleFileOptions;
        use zip::ZipWriter;

        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("epub_import_http.db")).unwrap();
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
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
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>
<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"b\">
  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">
    <dc:title>転生したらスライムだった件 第1巻【電子特典付き】</dc:title>
    <dc:language>ja</dc:language>
    <dc:identifier id=\"b\">slime-1</dc:identifier>
  </metadata>
  <manifest>
    <item id=\"ch1\" href=\"ch1.xhtml\" media-type=\"application/xhtml+xml\"/>
  </manifest>
  <spine><itemref idref=\"ch1\"/></spine>
</package>"
                    .as_bytes(),
            )
            .unwrap();
            zw.start_file("ch1.xhtml", opts).unwrap();
            zw.write_all(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>
<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>リムルはスライムになった。</p></body></html>"
                    .as_bytes(),
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let epub_bytes = cursor.into_inner();

        let local_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );

        let inspect_resp = local_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/epub/import/inspect-upload?fileName=slime1.epub")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/octet-stream")
                    .body(Body::from(epub_bytes.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(inspect_resp.status(), StatusCode::OK);
        let inspect_json: serde_json::Value = serde_json::from_slice(
            &inspect_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(
            inspect_json["rawTitle"],
            "転生したらスライムだった件 第1巻【電子特典付き】"
        );
        assert_eq!(
            inspect_json["cleanedTitle"],
            "転生したらスライムだった件 第1巻"
        );
        assert_eq!(
            inspect_json["strippedTags"],
            serde_json::json!(["【電子特典付き】"])
        );
        assert_eq!(
            inspect_json["suggestedWorkTitle"],
            "転生したらスライムだった件"
        );

        let import_resp = local_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/epub/import/upload?fileName=slime1.epub")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/octet-stream")
                    .body(Body::from(epub_bytes))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(import_resp.status(), StatusCode::OK);
        let import_json: serde_json::Value = serde_json::from_slice(
            &import_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(
            import_json["work"]["work"]["title"],
            "転生したらスライムだった件"
        );
        assert_eq!(
            import_json["unit"]["title"],
            "転生したらスライムだった件 第1巻"
        );
        assert_eq!(import_json["unit"]["characterCount"], 13);

        let lan_app = build_router_with_options(
            db,
            WebApiOptions {
                allow_lan: true,
                scope: ApiScope::Full,
            },
        );
        let lan_inspect = lan_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/epub/import/inspect-path")
                    .header("host", "192.168.1.50:48721")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "localPath": "/tmp/nope.epub" }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_inspect.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn cover_upload_work_sessions_and_library_prefs_http_and_scope_guards() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let full_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );
        let auto_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Automation,
            },
        );

        let img: image::ImageBuffer<image::Rgba<u8>, Vec<u8>> =
            image::ImageBuffer::from_pixel(2, 2, image::Rgba([20, 120, 220, 255]));
        let mut png_buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png_buf, image::ImageFormat::Png).unwrap();
        let png_bytes = png_buf.into_inner();

        let upload_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/covers/upload")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/octet-stream")
                    .body(Body::from(png_bytes))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upload_resp.status(), StatusCode::OK);
        let upload_json: serde_json::Value = serde_json::from_slice(
            &upload_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        let sha = upload_json["sha256"].as_str().unwrap();
        assert_eq!(sha.len(), 64);

        let bad_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/covers/upload")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/octet-stream")
                    .body(Body::from("<html>nope</html>"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(bad_resp.status().is_client_error());

        let auto_upload = auto_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/covers/upload")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/octet-stream")
                    .body(Body::from(vec![0u8; 8]))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            auto_upload.status() == StatusCode::NOT_FOUND
                || auto_upload.status() == StatusCode::METHOD_NOT_ALLOWED
        );

        let (w1_uid, w2_uid) = db
            .write(DbPriority::High, |conn| {
                let w1 = library::create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Session Work 1".into(),
                        variant: "".into(),
                        category: crate::db::models::MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: crate::db::models::WorkStatus::Active,
                        tracking_status: crate::db::models::TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: std::collections::BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )?;
                let w2 = library::create_work(
                    conn,
                    "dev",
                    CreateWorkInput {
                        title: "Session Work 2".into(),
                        variant: "".into(),
                        category: crate::db::models::MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: crate::db::models::WorkStatus::Active,
                        tracking_status: crate::db::models::TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        character_count_target: 0,
                        unit_count_target: 0,
                        cover_blob_sha256: None,
                        extra_data: std::collections::BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )?;
                conn.execute(
                    "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, active_reading_seconds, characters_read, updated_at, updated_by_device_id)
                     VALUES ('sw1', ?1, ?2, 'manual', 'Reading', '2026-12-01', 'day', 600.0, 1200, 1000, 'dev'),
                            ('sw2', ?3, ?4, 'manual', 'Reading', '2026-12-02', 'day', 900.0, 2000, 2000, 'dev')",
                    rusqlite::params![w1.work.id, w1.work.uid, w2.work.id, w2.work.uid],
                )?;
                Ok((w1.work.uid, w2.work.uid))
            })
            .await
            .unwrap();
        let _ = w2_uid;

        let sess_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/works/{w1_uid}/sessions?limit=10"))
                    .header("x-kyaru-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sess_resp.status(), StatusCode::OK);
        let sess_json: serde_json::Value = serde_json::from_slice(
            &sess_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(sess_json.as_array().unwrap().len(), 1);
        assert_eq!(sess_json[0]["uid"], "sw1");

        let put_prefs = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/library/preferences")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "viewMode": "list",
                            "gridZoom": 130,
                            "includeArchived": true,
                            "groupByCategory": true,
                            "sortConfig": null
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_prefs.status(), StatusCode::OK);

        let get_prefs = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/library/preferences")
                    .header("x-kyaru-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_prefs.status(), StatusCode::OK);
        let prefs_json: serde_json::Value = serde_json::from_slice(
            &get_prefs.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(prefs_json["viewMode"], "list");
        assert_eq!(prefs_json["gridZoom"], 130);
        assert_eq!(prefs_json["groupByCategory"], true);

        let auto_put = auto_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/library/preferences")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "viewMode": "grid", "gridZoom": 100 }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auto_put.status(), StatusCode::METHOD_NOT_ALLOWED);

        let put_portable_1 = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/settings/portable-ui")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "themeMode": "dark",
                            "bookshelfPrefs": { "zoom": 120 }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_portable_1.status(), StatusCode::OK);

        let put_portable_2 = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/settings/portable-ui")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "mokuroCatalogUrl": "https://catalog.mokuro.moe/"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_portable_2.status(), StatusCode::OK);

        let get_portable = full_app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/settings/portable-ui")
                    .header("x-kyaru-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_portable.status(), StatusCode::OK);
        let portable_json: serde_json::Value = serde_json::from_slice(
            &get_portable.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(portable_json["themeMode"], "dark");
        assert_eq!(portable_json["bookshelfPrefs"]["zoom"], 120);
        assert_eq!(
            portable_json["mokuroCatalogUrl"],
            "https://catalog.mokuro.moe/"
        );

        let auto_portable_put = auto_app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/settings/portable-ui")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "themeMode": "light" }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auto_portable_put.status(), StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn embedded_hachidori_routes_enforce_scope_and_import_zip() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;
        use zip::ZipWriter;

        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        let full_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );
        let auto_app = build_router_with_options(
            db,
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Automation,
            },
        );

        // Automation scope must not expose embedded Hachidori management routes
        let auto_status = auto_app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/dictionary/embedded/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auto_status.status(), StatusCode::NOT_FOUND);

        let auto_install = auto_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/dictionary/embedded/install")
                    .header("x-kyaru-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auto_install.status(), StatusCode::NOT_FOUND);

        // Full scope initially reports uninstalled
        let status_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/dictionary/embedded/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status_resp.status(), StatusCode::OK);
        let status_json: serde_json::Value = serde_json::from_slice(
            &status_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(status_json["installed"], false);

        // Import synthetic Hachidori ZIP
        let mut cursor = std::io::Cursor::new(Vec::<u8>::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, data) in [
                ("manifest.json", br#"{"name":"Hachidori","version":"0.6.0"}"#.as_slice()),
                ("background.js", b"// bg".as_slice()),
                ("offscreen.html", b"<html><head></head><body></body></html>".as_slice()),
                ("vendor/hoshidicts.wasm", b"\0asm\x01\0\0\0".as_slice()),
                ("vendor/hoshidicts.mjs", b"export default {};".as_slice()),
            ] {
                zw.start_file(name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        let zip_bytes = cursor.into_inner();
        let import_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/dictionary/embedded/import-zip")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "fileName": "hachidori.zip",
                            "bytes": zip_bytes,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(import_resp.status(), StatusCode::OK);
        let imported_json: serde_json::Value = serde_json::from_slice(
            &import_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(imported_json["installed"], true);
        assert_eq!(imported_json["version"], "0.6.0");
        assert_eq!(imported_json["hostUrl"], "/hachidori/__kyaru_host.html");

        // Nested /hachidori route serves injected HTML shim
        let host_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/hachidori/offscreen.html")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(host_resp.status(), StatusCode::OK);
        let host_html = String::from_utf8(
            host_resp.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(host_html.contains("/hachidori/__kyaru_shim.js"));

        // Uninstall cleans up
        let del_resp = full_app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/dictionary/embedded")
                    .header("x-kyaru-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);
        let del_json: serde_json::Value = serde_json::from_slice(
            &del_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(del_json["installed"], false);
    }

    #[tokio::test]
    async fn hoshi_android_routes_enforce_scope_and_lan_guards() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        let auto_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Automation,
            },
        );
        let full_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );
        let lan_app = build_router_with_options(
            db,
            WebApiOptions {
                allow_lan: true,
                scope: ApiScope::Full,
            },
        );

        // Automation scope hides all /api/v1/hoshi-android/* routes
        let auto_resp = auto_app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/hoshi-android/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auto_resp.status(), StatusCode::NOT_FOUND);

        // Full loopback saves local_folder path
        let save_resp = full_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/hoshi-android/config")
                    .header("host", "127.0.0.1:3031")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "targetKind": "local_folder",
                            "localFolderPath": "/home/secret/Hoshi"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(save_resp.status(), StatusCode::OK);

        // LAN mode redacts localFolderPath on GET and blocks local_folder PUT/preview/sync with 403
        let lan_get = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/hoshi-android/config")
                    .header("host", "192.168.1.20:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_get.status(), StatusCode::OK);
        let lan_cfg: serde_json::Value =
            serde_json::from_slice(&lan_get.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(
            lan_cfg["localFolderPath"],
            "[local folder path hidden on LAN]"
        );

        for (method, uri, body) in [
            (
                "PUT",
                "/api/v1/hoshi-android/config",
                r#"{"targetKind":"local_folder","localFolderPath":"/etc"}"#,
            ),
            (
                "POST",
                "/api/v1/hoshi-android/preview",
                r#"{"targetKind":"local_folder"}"#,
            ),
            (
                "POST",
                "/api/v1/hoshi-android/sync",
                r#"{"targetKind":"local_folder"}"#,
            ),
        ] {
            let resp = lan_app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .header("host", "192.168.1.20:3031")
                        .header("x-kyaru-api", "1")
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        }

        // Export archive succeeds on Full scope (including empty library)
        let exp_resp = full_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/hoshi-android/export-archive")
                    .header("host", "127.0.0.1:3031")
                    .header("x-kyaru-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"includeSessions":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(exp_resp.status(), StatusCode::OK);
        let exp_json: serde_json::Value =
            serde_json::from_slice(&exp_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(exp_json["bookCount"], 0);
        assert!(exp_json["base64Zip"].as_str().is_some_and(|s| !s.is_empty()));
    }

    #[tokio::test]
    async fn merge_works_http_roundtrip_lan_sanitization_and_csrf_guards() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        let (src_uid, tgt_uid, auto_src_uid, auto_tgt_uid) = db
            .write(DbPriority::High, |conn| {
                let make_work = |title: &str| CreateWorkInput {
                    title: title.into(),
                    variant: "".into(),
                    category: crate::db::models::MediaCategory::Reading,
                    subcategory: "Novel".into(),
                    status: crate::db::models::WorkStatus::Active,
                    tracking_status: crate::db::models::TrackingStatus::Ongoing,
                    language: "Japanese".into(),
                    description: "".into(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 0,
                    extra_data: std::collections::BTreeMap::new(),
                    tag_uids: vec![],
                };
                let src = library::create_work(conn, "dev", make_work("Merge Source"))?;
                let tgt = library::create_work(conn, "dev", make_work("Merge Target"))?;
                let u = library::upsert_unit(
                    conn,
                    "dev",
                    UpsertUnitInput {
                        uid: None,
                        work_uid: src.work.uid.clone(),
                        unit_kind: crate::db::models::UnitKind::Volume,
                        sort_index: 0,
                        number_label: "1".into(),
                        title: "Volume 1".into(),
                        character_count: 50_000,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: crate::db::models::TrackingStatus::Ongoing,
                    },
                )?;
                conn.execute(
                    "UPDATE units SET media_asset_uri = '/home/secret/books/vol1.epub' WHERE id = ?1",
                    rusqlite::params![u.id],
                )?;
                conn.execute(
                    "INSERT INTO sessions (uid, work_id, work_uid, unit_id, unit_uid, source, category, anchor_date, date_precision, active_reading_seconds, characters_read, updated_at, updated_by_device_id)
                     VALUES ('sess-http-merge', ?1, ?2, ?3, ?4, 'manual', 'Reading', '2026-12-10', 'day', 600.0, 2000, 1000, 'dev')",
                    rusqlite::params![src.work.id, src.work.uid, u.id, u.uid],
                )?;

                let auto_src = library::create_work(conn, "dev", make_work("Auto Merge Src"))?;
                let auto_tgt = library::create_work(conn, "dev", make_work("Auto Merge Tgt"))?;
                Ok((
                    src.work.uid,
                    tgt.work.uid,
                    auto_src.work.uid,
                    auto_tgt.work.uid,
                ))
            })
            .await
            .unwrap();

        let lan_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: true,
                scope: ApiScope::Full,
            },
        );
        let auto_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Automation,
            },
        );

        // Mutating endpoint enforces CSRF proof just like other /api/v1/works mutations.
        let no_csrf = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works/merge")
                    .header("host", "192.168.1.25:3031")
                    .body(Body::from(
                        serde_json::json!({
                            "sourceWorkUid": src_uid,
                            "targetWorkUid": tgt_uid,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);

        // Self-merge returns 400 Bad Request.
        let self_merge = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works/merge")
                    .header("host", "192.168.1.25:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "sourceWorkUid": tgt_uid,
                            "targetWorkUid": tgt_uid,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(self_merge.status(), StatusCode::BAD_REQUEST);

        // Roundtrip merge on LAN redacts local filesystem unit media paths.
        let merge_resp = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works/merge")
                    .header("host", "192.168.1.25:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "sourceWorkUid": src_uid,
                            "targetWorkUid": tgt_uid,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(merge_resp.status(), StatusCode::OK);
        let merge_json: serde_json::Value = serde_json::from_slice(
            &merge_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(merge_json["mergedSourceWorkUid"], src_uid);
        assert_eq!(merge_json["targetWork"]["work"]["uid"], tgt_uid);
        assert_eq!(merge_json["movedUnits"], 1);
        assert_eq!(merge_json["mergedUnits"], 0);
        assert_eq!(merge_json["movedSessions"], 1);
        let unit_uri = merge_json["targetWork"]["units"][0]["mediaAssetUri"]
            .as_str()
            .unwrap();
        assert!(
            !unit_uri.contains("/home/secret"),
            "LAN merge response must sanitize local filesystem path, got: {unit_uri}"
        );

        // Source work is gone and target work owns the moved session.
        let gone_resp = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/works/{src_uid}"))
                    .header("host", "192.168.1.25:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(gone_resp.status(), StatusCode::NOT_FOUND);

        let sess_resp = lan_app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/works/{tgt_uid}/sessions"))
                    .header("host", "192.168.1.25:3031")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sess_resp.status(), StatusCode::OK);
        let sess_json: serde_json::Value = serde_json::from_slice(
            &sess_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(sess_json.as_array().unwrap().len(), 1);
        assert_eq!(sess_json[0]["uid"], "sess-http-merge");

        // Automation scope matches other /api/v1/works mutations (allowed with CSRF proof).
        let auto_resp = auto_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works/merge")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "sourceWorkUid": auto_src_uid,
                            "targetWorkUid": auto_tgt_uid,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auto_resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn kechimochi_merge_works_preserves_gsm_sync_aliases_and_prevents_recreation() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("gsm_merge_alias.db")).unwrap();
        let app = build_router(db);

        let gsm_1 = r#"{"key":"k1","source":"s1"}"#;
        let gsm_2 = r#"{"key":"k2","source":"s2"}"#;
        let gsm_2_reordered = r#" { "source" : "s2" , "key" : "k2" } "#;
        let gsm_3 = r#"{"key":"k3","source":"s3"}"#;

        // 1. Create two distinct GSM-synced works via POST /api/media.
        let create_1 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/media")
                    .header("x-kechimochi-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "title": "White Album 2",
                            "content_type": "Visual Novel",
                            "extra_data": { "gsm_sync": gsm_1 }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_1.status(), StatusCode::CREATED);
        let work1_id: i64 =
            serde_json::from_slice(&create_1.into_body().collect().await.unwrap().to_bytes())
                .unwrap();

        let create_2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/media")
                    .header("x-kechimochi-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "title": "WHITE ALBUM2 (OBS Window)",
                            "content_type": "Visual Novel",
                            "extra_data": { "gsm_sync": gsm_2 }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_2.status(), StatusCode::CREATED);
        let work2_id: i64 =
            serde_json::from_slice(&create_2.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_ne!(work1_id, work2_id);

        let fetch_uid = |id: i64| {
            let app = app.clone();
            async move {
                let r = app
                    .oneshot(
                        Request::builder()
                            .method("GET")
                            .uri(format!("/api/media/{id}"))
                            .header("x-kechimochi-api", "1")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::OK);
                let v: serde_json::Value =
                    serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes())
                        .unwrap();
                v["uid"].as_str().unwrap().to_string()
            }
        };
        let work1_uid = fetch_uid(work1_id).await;
        let work2_uid = fetch_uid(work2_id).await;

        // 2. Merge work 2 into work 1 via POST /api/v1/works/merge.
        let merge_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/works/merge")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "sourceWorkUid": work2_uid,
                            "targetWorkUid": work1_uid,
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(merge_resp.status(), StatusCode::OK);

        // 3. Re-upsert work 2's title with canonically equivalent gsm_sync (reordered keys + whitespace).
        //    Must match work 1 via gsm_sync_aliases, return work 1's ID, and create zero new works.
        let alias_upsert = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/media")
                    .header("x-kechimochi-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "title": "WHITE ALBUM2 (OBS Window)",
                            "content_type": "Visual Novel",
                            "extra_data": {
                                "gsm_sync": gsm_2_reordered,
                                "VNDB ID": "v7771"
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(alias_upsert.status(), StatusCode::CREATED);
        let returned_id: i64 =
            serde_json::from_slice(&alias_upsert.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(returned_id, work1_id);

        // Confirm zero duplicate works were created and work 1 retains primary gsm_sync + alias.
        let list_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/media")
                    .header("x-kechimochi-api", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let works: Vec<serde_json::Value> =
            serde_json::from_slice(&list_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(works.len(), 1);
        assert_eq!(works[0]["id"].as_i64(), Some(work1_id));
        assert_eq!(works[0]["title"], "White Album 2");
        let extra_after_post: serde_json::Value =
            serde_json::from_str(works[0]["extra_data"].as_str().unwrap()).unwrap();
        assert_eq!(extra_after_post["gsm_sync"], gsm_1);
        assert_eq!(extra_after_post["VNDB ID"], "v7771");
        let aliases_after_post: Vec<String> =
            serde_json::from_str(extra_after_post["gsm_sync_aliases"].as_str().unwrap()).unwrap();
        assert_eq!(aliases_after_post, vec![gsm_2]);

        // 4. PUT /api/media/{work1_id} without gsm_sync or gsm_sync_aliases must preserve both.
        let put_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/media/{work1_id}"))
                    .header("x-kechimochi-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "title": "White Album 2",
                            "content_type": "Visual Novel",
                            "extra_data": { "Score": "9.5" }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_resp.status(), StatusCode::OK);
        let put_dto: serde_json::Value =
            serde_json::from_slice(&put_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let extra_after_put: serde_json::Value =
            serde_json::from_str(put_dto["extra_data"].as_str().unwrap()).unwrap();
        assert_eq!(extra_after_put["Score"], "9.5");
        assert_eq!(extra_after_put["gsm_sync"], gsm_1);
        let aliases_after_put: Vec<String> =
            serde_json::from_str(extra_after_put["gsm_sync_aliases"].as_str().unwrap()).unwrap();
        assert_eq!(aliases_after_put, vec![gsm_2]);

        // 5. PUT /api/media/{work1_id} with a different incoming gsm_sync keeps primary and appends alias.
        let put_new_gsm = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/media/{work1_id}"))
                    .header("x-kechimochi-api", "1")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "title": "White Album 2",
                            "content_type": "Visual Novel",
                            "extra_data": { "gsm_sync": gsm_3 }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_new_gsm.status(), StatusCode::OK);
        let put_new_dto: serde_json::Value =
            serde_json::from_slice(&put_new_gsm.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        let extra_after_put2: serde_json::Value =
            serde_json::from_str(put_new_dto["extra_data"].as_str().unwrap()).unwrap();
        assert_eq!(extra_after_put2["gsm_sync"], gsm_1);
        let aliases_after_put2: Vec<String> =
            serde_json::from_str(extra_after_put2["gsm_sync_aliases"].as_str().unwrap()).unwrap();
        assert_eq!(aliases_after_put2, vec![gsm_2, gsm_3]);
    }

    #[tokio::test]
    async fn video_folder_scan_and_import_http_roundtrip_and_lan_guard() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("video_folder_http.db")).unwrap();
        let root = dir.path().join("WatchLib");
        std::fs::create_dir_all(root.join("Show Alpha")).unwrap();
        std::fs::create_dir_all(root.join("Show Beta/Season 1")).unwrap();
        std::fs::write(root.join("Show Alpha/ep01.mkv"), b"alpha-1").unwrap();
        std::fs::write(
            root.join("Show Alpha/ep01.ja.srt"),
            "1\n00:00:01,000 --> 00:00:03,000\nテスト字幕\n",
        )
        .unwrap();
        std::fs::write(root.join("Show Beta/Season 1/beta_01.mp4"), b"beta-1").unwrap();
        std::fs::write(
            root.join("Show Beta/Season 1/beta_01.ass"),
            "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,こんにちは\n",
        )
        .unwrap();

        let local_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );
        let lan_app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: true,
                scope: ApiScope::Full,
            },
        );

        let scan_payload = serde_json::json!({
            "folderPath": root.to_string_lossy().to_string()
        })
        .to_string();

        // LAN mode must forbid scanning local filesystem
        let lan_scan = lan_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/video/folder/scan")
                    .header("host", "192.168.1.25:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(scan_payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_scan.status(), StatusCode::FORBIDDEN);

        // Local mode scans both shows and pairs subtitles
        let scan_resp = local_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/video/folder/scan")
                    .header("content-type", "application/json")
                    .body(Body::from(scan_payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(scan_resp.status(), StatusCode::OK);
        let scanned: crate::video::ScannedVideoFolderResult = serde_json::from_slice(
            &scan_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(scanned.shows.len(), 2);
        assert_eq!(scanned.total_video_count, 2);
        assert_eq!(scanned.matched_subtitle_count, 2);

        let import_body = serde_json::to_string(&crate::video::ImportScannedVideoShowsInput {
            shows: scanned
                .shows
                .iter()
                .map(|s| crate::video::ImportScannedShowSpec {
                    work_uid: s.matched_work_uid.clone(),
                    title: s.suggested_title.clone(),
                    subcategory: s.subcategory.clone(),
                    episodes: s
                        .episodes
                        .iter()
                        .map(|e| crate::video::ImportScannedEpisodeSpec {
                            video_path: e.video_path.clone(),
                            number_label: e.number_label.clone(),
                            title: e.title.clone(),
                            sort_index: e.sort_index,
                            subtitle_path: e.subtitle_path.clone(),
                        })
                        .collect(),
                })
                .collect(),
        })
        .unwrap();

        // LAN mode must forbid importing local filesystem folders
        let lan_import = lan_app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/video/folder/import")
                    .header("host", "192.168.1.25:3031")
                    .header("content-type", "application/json")
                    .body(Body::from(import_body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lan_import.status(), StatusCode::FORBIDDEN);

        // Local mode imports both shows and Watch shelf exposes them
        let import_resp = local_app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/video/folder/import")
                    .header("content-type", "application/json")
                    .body(Body::from(import_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(import_resp.status(), StatusCode::OK);
        let imported: crate::video::ImportScannedVideoShowsResult = serde_json::from_slice(
            &import_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(imported.shows.len(), 2);
        assert_eq!(imported.total_imported_episodes, 2);
        assert_eq!(imported.total_paired_subtitles, 2);

        let shelf_resp = local_app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/watch/shelf")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(shelf_resp.status(), StatusCode::OK);
        let shelf: Vec<crate::video::WatchShelfWork> = serde_json::from_slice(
            &shelf_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(shelf.len(), 2);
        assert!(shelf.iter().all(|w| w.episode_count == 1 && w.subtitled_count == 1));
    }

    #[tokio::test]
    async fn linguistics_and_sentences_http_endpoints_support_section_flags_summary_skip_and_caching()
    {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        db.write_internal(DbPriority::Low, |conn| {
            conn.execute(
                "INSERT INTO works (uid, title, variant, category, subcategory, status, tracking_status, language, description, created_at, updated_at, updated_by_device_id)
                 VALUES ('w-http', 'HTTP Novel', '', 'Reading', 'Novel', 'Active', 'Ongoing', 'Japanese', '', 1, 1, 'dev')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (uid, work_id, work_uid, source, category, anchor_date, date_precision, is_event_backed, characters_read, active_reading_seconds, updated_at, updated_by_device_id)
                 VALUES ('s-http', 1, 'w-http', 'live', 'Reading', '2026-12-12', 'day', 1, 100, 60.0, 1, 'dev')",
                [],
            )?;
            conn.execute(
                "INSERT INTO reading_events (uid, session_uid, work_id, timestamp_ms, logical_date, raw_text, cleaned_char_count, tokenized, source)
                 VALUES ('ev-http-1', 's-http', 1, 1000, '2026-12-12', '猫が走る。', 5, 0, 'live')",
                [],
            )?;
            crate::nlp::tokenize_reading_event_conn(conn, "ev-http-1")?;
            Ok(())
        })
        .await
        .unwrap();

        let app = build_router_with_options(
            db.clone(),
            WebApiOptions {
                allow_lan: false,
                scope: ApiScope::Full,
            },
        );

        let hits_before = db.analytics_cache_hits();
        let req_body = serde_json::json!({
            "includeKanji": false,
            "includeNovelty": false,
            "includeMining": false,
            "includeAnki": false,
            "includeLookupDensity": false
        })
        .to_string();

        // First call populates cache; second identical call hits cache
        for i in 0..2 {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/linguistics/snapshot")
                        .header("content-type", "application/json")
                        .body(Body::from(req_body.clone()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let body: serde_json::Value = serde_json::from_slice(
                &resp.into_body().collect().await.unwrap().to_bytes(),
            )
            .unwrap();
            assert!(body["totalUniqueWords"].as_i64().unwrap() > 0);
            assert_eq!(body["kanjiGrid"].as_array().unwrap().len(), 0);
            assert_eq!(body["noveltyCurve"].as_array().unwrap().len(), 0);
            assert_eq!(body["miningCandidates"].as_array().unwrap().len(), 0);
            assert_eq!(body["lookupDensity"].as_array().unwrap().len(), 0);
            if i == 1 {
                assert_eq!(db.analytics_cache_hits(), hits_before + 1);
            }
        }

        // Sentences search with includeSummary: false returns items with zeroed summary fields
        let search_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/sentences/search")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "includeSummary": false, "limit": 10 }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(search_resp.status(), StatusCode::OK);
        let search_json: serde_json::Value = serde_json::from_slice(
            &search_resp.into_body().collect().await.unwrap().to_bytes(),
        )
        .unwrap();
        assert_eq!(search_json["totalCount"].as_i64().unwrap(), 0);
        assert_eq!(search_json["items"].as_array().unwrap().len(), 1);

        // Comprehension summary caches on same epoch and invalidates on write
        let comp_hits_before = db.analytics_cache_hits();
        for _ in 0..2 {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/sentences/comprehension")
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let body: serde_json::Value = serde_json::from_slice(
                &resp.into_body().collect().await.unwrap().to_bytes(),
            )
            .unwrap();
            assert_eq!(body["tokenizedSentences"].as_i64().unwrap(), 1);
        }
        assert_eq!(db.analytics_cache_hits(), comp_hits_before + 1);
    }
}
