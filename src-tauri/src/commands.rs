use std::collections::HashMap;

use serde::Serialize;
use tauri::State;

use crate::covers::CoverStore;
use crate::db::library;
use crate::db::models::{
    ApplyMetadataImportInput, CreateTagInput, CreateWorkInput, LibrarySnapshot,
    LibrarySnapshotRequest, LibraryUiPreferences, MergeWorksInput, MergeWorksResult, Tag, Unit,
    UpdateWorkInput, UpsertUnitInput, WorkDetail,
};
use crate::db::{DbError, DbHandle, DbPriority};
use crate::http_server::{HttpServerController, HttpServerStatus};
use crate::remote_fetch::{self, FetchError, FetchMethod, MAX_BINARY_BYTES};
use crate::telemetry::config::{load_telemetry_config, save_telemetry_config, TelemetryConfig};
use crate::telemetry::queries::{
    delete_session, get_dashboard_range, get_dashboard_snapshot, get_work_telemetry,
    list_work_sessions, log_manual_session, DashboardFilterRequest, DashboardRangeRequest,
    DashboardRangeResponse, DashboardSnapshot, ManualSessionInput, SessionSummary,
    WorkTelemetrySummary,
};
use crate::telemetry::rollups::rebuild_stale_rollups;
use crate::telemetry::runtime::{LiveStatsSnapshot, TelemetryRuntime};

#[tauri::command]
pub async fn get_library_snapshot(
    db: State<'_, DbHandle>,
    req: Option<LibrarySnapshotRequest>,
) -> Result<LibrarySnapshot, DbError> {
    let req = req.unwrap_or_default();
    db.read(move |conn| library::get_library_snapshot(conn, &req))
        .await
}

#[tauri::command]
pub async fn get_work_detail(
    db: State<'_, DbHandle>,
    work_uid: String,
) -> Result<WorkDetail, DbError> {
    db.read(move |conn| library::get_work_detail(conn, &work_uid))
        .await
}

#[tauri::command]
pub async fn create_work(
    db: State<'_, DbHandle>,
    input: CreateWorkInput,
) -> Result<WorkDetail, DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::High, move |conn| {
        library::create_work(conn, &device_id, input)
    })
    .await
}

#[tauri::command]
pub async fn update_work(
    db: State<'_, DbHandle>,
    input: UpdateWorkInput,
) -> Result<WorkDetail, DbError> {
    let device_id = db.device_id().to_string();
    let updated = db
        .write(DbPriority::High, move |conn| {
            library::update_work(conn, &device_id, input)
        })
        .await?;
    let db_bg = db.inner().clone();
    tokio::spawn(async move {
        let _ = crate::telemetry::rollups::rebuild_stale_rollups(&db_bg).await;
    });
    Ok(updated)
}

#[tauri::command]
pub async fn apply_metadata_import(
    db: State<'_, DbHandle>,
    input: ApplyMetadataImportInput,
) -> Result<WorkDetail, DbError> {
    let device_id = db.device_id().to_string();
    let detail = db
        .write(DbPriority::Normal, move |conn| {
            library::apply_metadata_import(conn, &device_id, input)
        })
        .await?;
    let db_bg = db.inner().clone();
    tokio::spawn(async move {
        let _ = crate::telemetry::rollups::rebuild_stale_rollups(&db_bg).await;
    });
    Ok(detail)
}

#[tauri::command]
pub async fn delete_work(
    db: State<'_, DbHandle>,
    telemetry: State<'_, TelemetryRuntime>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    work_uid: String,
) -> Result<(), DbError> {
    let uid_for_db = work_uid.clone();
    let store = media_assets.inner().clone();
    db.write(DbPriority::High, move |conn| {
        library::delete_work(conn, &uid_for_db)?;
        let _ = store.prune_unreferenced_managed_from_db(conn);
        Ok(())
    })
    .await?;
    telemetry.notify_work_deleted(&work_uid);
    let db_bg = db.inner().clone();
    tokio::spawn(async move {
        let _ = crate::telemetry::rollups::rebuild_stale_rollups(&db_bg).await;
    });
    Ok(())
}

#[tauri::command]
pub async fn merge_works(
    db: State<'_, DbHandle>,
    telemetry: State<'_, TelemetryRuntime>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    input: MergeWorksInput,
) -> Result<MergeWorksResult, DbError> {
    let device_id = db.device_id().to_string();
    let store = media_assets.inner().clone();
    let result = db
        .write(DbPriority::High, move |conn| {
            let merged = library::merge_works(conn, &device_id, input)?;
            let _ = store.prune_unreferenced_managed_from_db(conn);
            Ok(merged)
        })
        .await?;
    telemetry.notify_work_deleted(&result.merged_source_work_uid);
    let db_bg = db.inner().clone();
    tokio::spawn(async move {
        let _ = crate::telemetry::rollups::rebuild_stale_rollups(&db_bg).await;
    });
    Ok(result)
}

#[tauri::command]
pub async fn upsert_unit(
    db: State<'_, DbHandle>,
    input: UpsertUnitInput,
) -> Result<Unit, DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::High, move |conn| {
        library::upsert_unit(conn, &device_id, input)
    })
    .await
}

#[tauri::command]
pub async fn delete_unit(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    unit_uid: String,
) -> Result<(), DbError> {
    let store = media_assets.inner().clone();
    db.write(DbPriority::High, move |conn| {
        library::delete_unit(conn, &unit_uid)?;
        let _ = store.prune_unreferenced_managed_from_db(conn);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn list_tags(db: State<'_, DbHandle>) -> Result<Vec<Tag>, DbError> {
    db.read(library::list_tags).await
}

#[tauri::command]
pub async fn create_tag(db: State<'_, DbHandle>, input: CreateTagInput) -> Result<Tag, DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::High, move |conn| {
        library::create_tag(conn, &device_id, input)
    })
    .await
}

#[tauri::command]
pub async fn delete_tag(db: State<'_, DbHandle>, tag_uid: String) -> Result<(), DbError> {
    db.write(DbPriority::High, move |conn| {
        library::delete_tag(conn, &tag_uid)
    })
    .await?;
    let db_bg = db.inner().clone();
    tokio::spawn(async move {
        let _ = crate::telemetry::rollups::rebuild_stale_rollups(&db_bg).await;
    });
    Ok(())
}

#[tauri::command]
pub async fn set_work_tags(
    db: State<'_, DbHandle>,
    work_uid: String,
    tag_uids: Vec<String>,
) -> Result<(), DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::High, move |conn| {
        library::set_work_tags(conn, &device_id, &work_uid, &tag_uids)
    })
    .await?;
    let db_bg = db.inner().clone();
    tokio::spawn(async move {
        let _ = crate::telemetry::rollups::rebuild_stale_rollups(&db_bg).await;
    });
    Ok(())
}

#[tauri::command]
pub async fn fetch_external_text(
    url: String,
    method: FetchMethod,
    body: Option<String>,
    headers: Option<HashMap<String, String>>,
) -> Result<String, FetchError> {
    remote_fetch::fetch_public_text(&url, method, body, headers).await
}

#[tauri::command]
pub async fn download_and_store_cover(
    covers: State<'_, CoverStore>,
    url: String,
    headers: Option<HashMap<String, String>>,
) -> Result<String, FetchError> {
    let bytes =
        remote_fetch::fetch_public_bytes(&url, FetchMethod::Get, None, headers, MAX_BINARY_BYTES)
            .await?;
    let store = covers.inner().clone();
    tokio::task::spawn_blocking(move || store.store_bytes(&bytes))
        .await
        .map_err(|e| FetchError::Network(e.to_string()))?
}

#[tauri::command]
pub async fn preview_cover(
    url: String,
    headers: Option<HashMap<String, String>>,
) -> Result<String, FetchError> {
    let bytes =
        remote_fetch::fetch_public_bytes(&url, FetchMethod::Get, None, headers, MAX_BINARY_BYTES)
            .await?;
    tokio::task::spawn_blocking(move || CoverStore::bytes_to_preview_data_url(&bytes))
        .await
        .map_err(|e| FetchError::Network(e.to_string()))?
}

#[tauri::command]
pub async fn load_cover_url(
    covers: State<'_, CoverStore>,
    sha256: String,
) -> Result<Option<String>, FetchError> {
    let store = covers.inner().clone();
    tokio::task::spawn_blocking(move || store.read_cover_data_url(&sha256))
        .await
        .map_err(|e| FetchError::Network(e.to_string()))?
}

#[tauri::command]
pub async fn get_dashboard_snapshot_cmd(
    db: State<'_, DbHandle>,
    filter: Option<DashboardFilterRequest>,
) -> Result<DashboardSnapshot, DbError> {
    let now = chrono::Utc::now().timestamp_millis();
    let f = filter.unwrap_or_default();
    db.read(move |conn| get_dashboard_snapshot(conn, now, &f)).await
}

#[tauri::command]
pub async fn get_dashboard_range_cmd(
    db: State<'_, DbHandle>,
    req: DashboardRangeRequest,
) -> Result<DashboardRangeResponse, DbError> {
    db.read(move |conn| get_dashboard_range(conn, &req)).await
}

#[tauri::command]
pub async fn get_library_ui_prefs_cmd(
    db: State<'_, DbHandle>,
) -> Result<LibraryUiPreferences, DbError> {
    db.read(library::load_library_ui_prefs).await
}

#[tauri::command]
pub async fn save_library_ui_prefs_cmd(
    db: State<'_, DbHandle>,
    prefs: LibraryUiPreferences,
) -> Result<LibraryUiPreferences, DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::Normal, move |conn| {
        library::save_library_ui_prefs(conn, &device_id, &prefs)
    })
    .await
}

#[tauri::command]
pub async fn get_portable_ui_prefs(
    db: State<'_, DbHandle>,
) -> Result<std::collections::BTreeMap<String, serde_json::Value>, DbError> {
    db.read(library::load_portable_ui_prefs).await
}

#[tauri::command]
pub async fn save_portable_ui_prefs(
    db: State<'_, DbHandle>,
    prefs: std::collections::BTreeMap<String, serde_json::Value>,
) -> Result<std::collections::BTreeMap<String, serde_json::Value>, DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::Normal, move |conn| {
        library::save_portable_ui_prefs(conn, &device_id, &prefs)
    })
    .await
}

#[tauri::command]
pub async fn upload_cover_bytes_cmd(
    covers: State<'_, CoverStore>,
    request: tauri::ipc::Request<'_>,
) -> Result<String, FetchError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(FetchError::InvalidImage(
            "Expected raw binary image payload".to_string(),
        ));
    };
    let bytes_owned = bytes.clone();
    let store = covers.inner().clone();
    tokio::task::spawn_blocking(move || store.store_bytes(&bytes_owned))
        .await
        .map_err(|e| FetchError::Network(e.to_string()))?
}

#[tauri::command]
pub async fn get_work_telemetry_cmd(
    db: State<'_, DbHandle>,
    work_uid: String,
) -> Result<WorkTelemetrySummary, DbError> {
    db.read(move |conn| get_work_telemetry(conn, &work_uid)).await
}

#[tauri::command]
pub async fn list_work_sessions_cmd(
    db: State<'_, DbHandle>,
    work_uid: String,
    limit: Option<usize>,
) -> Result<Vec<SessionSummary>, DbError> {
    let lim = limit.unwrap_or(50);
    db.read(move |conn| list_work_sessions(conn, &work_uid, lim))
        .await
}

#[tauri::command]
pub async fn get_live_stats_cmd(
    telemetry: State<'_, TelemetryRuntime>,
) -> Result<LiveStatsSnapshot, DbError> {
    telemetry.get_live_stats().await
}

#[tauri::command]
pub async fn log_manual_session_cmd(
    db: State<'_, DbHandle>,
    input: ManualSessionInput,
) -> Result<SessionSummary, DbError> {
    let device_id = db.device_id().to_string();
    let (summary, stale_date) = db
        .write(DbPriority::High, move |conn| {
            log_manual_session(conn, &device_id, input)
        })
        .await?;
    if stale_date.is_some() {
        let db_bg = db.inner().clone();
        tokio::spawn(async move {
            let _ = rebuild_stale_rollups(&db_bg).await;
        });
    }
    Ok(summary)
}

#[tauri::command]
pub async fn delete_session_cmd(
    db: State<'_, DbHandle>,
    telemetry: State<'_, TelemetryRuntime>,
    session_uid: String,
) -> Result<(), DbError> {
    let uid_for_db = session_uid.clone();
    let stale_date = db
        .write(DbPriority::High, move |conn| delete_session(conn, &uid_for_db))
        .await?;
    telemetry.notify_session_deleted(&session_uid);
    if stale_date.is_some() {
        let db_bg = db.inner().clone();
        tokio::spawn(async move {
            let _ = rebuild_stale_rollups(&db_bg).await;
        });
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryConfigResponse {
    pub config: TelemetryConfig,
    pub http_server_status: HttpServerStatus,
}

#[tauri::command]
pub async fn get_telemetry_config_cmd(
    db: State<'_, DbHandle>,
    http_server: State<'_, HttpServerController>,
) -> Result<TelemetryConfigResponse, DbError> {
    let config = db.read(load_telemetry_config).await?;
    Ok(TelemetryConfigResponse {
        config,
        http_server_status: http_server.status(),
    })
}

#[tauri::command]
pub async fn update_telemetry_config_cmd(
    db: State<'_, DbHandle>,
    telemetry: State<'_, TelemetryRuntime>,
    http_server: State<'_, HttpServerController>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    input: TelemetryConfig,
) -> Result<TelemetryConfigResponse, DbError> {
    let device_id = db.device_id().to_string();
    let config = db
        .write(DbPriority::Normal, move |conn| {
            save_telemetry_config(conn, &device_id, &input)
        })
        .await?;
    telemetry.reset_cache();
    epub_cache.clear();
    manga_cache.clear();
    http_server.apply_config(&config).await;
    let db_bg = db.inner().clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(TelemetryConfigResponse {
        config,
        http_server_status: http_server.status(),
    })
}

#[tauri::command]
pub async fn get_linguistics_snapshot_cmd(
    db: State<'_, DbHandle>,
    req: Option<crate::nlp::LinguisticsQueryRequest>,
) -> Result<crate::nlp::LinguisticsSnapshot, DbError> {
    let query = req.unwrap_or_default();
    db.get_linguistics_snapshot_cached(query).await
}

#[tauri::command]
pub async fn get_kanji_detail_cmd(
    db: State<'_, DbHandle>,
    character: String,
    work_uid: Option<String>,
    limit: Option<usize>,
) -> Result<crate::nlp::KanjiDetailResponse, DbError> {
    let lim = limit.unwrap_or(20).clamp(1, 100);
    db.read(move |conn| crate::nlp::get_kanji_detail(conn, &character, work_uid.as_deref(), lim))
        .await
}

#[tauri::command]
pub async fn run_nlp_backfill_cmd(
    db: State<'_, DbHandle>,
    telemetry: State<'_, TelemetryRuntime>,
    max_events: Option<usize>,
) -> Result<crate::nlp::NlpBackfillResult, DbError> {
    let limit = max_events.unwrap_or(1000);
    if let Some(worker) = telemetry.nlp_worker() {
        worker.backfill_untokenized(limit).await
    } else {
        crate::nlp::NlpWorker::spawn(db.inner().clone())
            .backfill_untokenized(limit)
            .await
    }
}

#[tauri::command]
pub async fn get_anki_config_cmd(
    db: State<'_, DbHandle>,
) -> Result<crate::anki::AnkiSyncConfig, DbError> {
    db.read(crate::anki::AnkiSyncConfig::load).await
}

#[tauri::command]
pub async fn update_anki_config_cmd(
    db: State<'_, DbHandle>,
    input: crate::anki::AnkiSyncConfig,
) -> Result<crate::anki::AnkiSyncConfig, DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::Normal, move |conn| {
        input.save_preserving_sync_time(conn, &device_id)?;
        crate::anki::AnkiSyncConfig::load(conn)
    })
    .await
}

#[tauri::command]
pub async fn sync_anki_mirror_cmd(
    db: State<'_, DbHandle>,
) -> Result<crate::anki::AnkiSyncResult, DbError> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .unwrap_or_default();
    crate::anki::sync_anki_mirror(db.inner(), &client).await
}

#[tauri::command]
pub async fn list_goals_cmd(
    db: State<'_, DbHandle>,
) -> Result<Vec<crate::goals::GoalWithProgress>, DbError> {
    let now = chrono::Utc::now().timestamp_millis();
    db.read(move |conn| crate::goals::list_goals_with_progress(conn, now))
        .await
}

#[tauri::command]
pub async fn create_goal_cmd(
    db: State<'_, DbHandle>,
    input: crate::goals::GoalInput,
) -> Result<Vec<crate::goals::GoalWithProgress>, DbError> {
    let device_id = db.device_id().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    db.write(DbPriority::High, move |conn| {
        crate::goals::create_goal(conn, &device_id, &input)?;
        crate::goals::list_goals_with_progress(conn, now)
    })
    .await
}

#[tauri::command]
pub async fn update_goal_cmd(
    db: State<'_, DbHandle>,
    uid: String,
    input: crate::goals::GoalInput,
) -> Result<Vec<crate::goals::GoalWithProgress>, DbError> {
    let device_id = db.device_id().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    db.write(DbPriority::High, move |conn| {
        crate::goals::update_goal(conn, &device_id, &uid, &input)?;
        crate::goals::list_goals_with_progress(conn, now)
    })
    .await
}

#[tauri::command]
pub async fn delete_goal_cmd(
    db: State<'_, DbHandle>,
    uid: String,
) -> Result<(), DbError> {
    db.write(DbPriority::High, move |conn| crate::goals::delete_goal(conn, &uid))
        .await
}

#[tauri::command]
pub async fn get_system_theme_palette_cmd() -> Result<crate::theme::SystemThemePalette, String> {
    Ok(crate::theme::load_system_theme_palette())
}

#[tauri::command]
pub async fn search_sentences_cmd(
    db: State<'_, DbHandle>,
    req: Option<crate::nlp::SentenceSearchRequest>,
) -> Result<crate::nlp::SentenceSearchResponse, DbError> {
    let query = req.unwrap_or_default();
    db.read(move |conn| crate::nlp::search_sentences(conn, &query))
        .await
}

#[tauri::command]
pub async fn get_sentence_context_cmd(
    db: State<'_, DbHandle>,
    uid: String,
    radius: Option<usize>,
    familiarity_min_occurrences: Option<i64>,
) -> Result<crate::nlp::SentenceContextResponse, DbError> {
    let rad = radius.unwrap_or(2);
    db.read(move |conn| {
        crate::nlp::get_sentence_context(conn, &uid, rad, familiarity_min_occurrences)
    })
    .await
}

#[tauri::command]
pub async fn get_comprehension_summary_cmd(
    db: State<'_, DbHandle>,
    req: Option<crate::nlp::ComprehensionQueryRequest>,
) -> Result<crate::nlp::ComprehensionSummary, DbError> {
    let query = req.unwrap_or_default();
    db.get_comprehension_summary_cached(query).await
}

#[tauri::command]
pub async fn preview_sentence_cleanup_cmd(
    db: State<'_, DbHandle>,
    req: crate::nlp::SentenceCleanupPreviewRequest,
) -> Result<crate::nlp::SentenceCleanupPreviewResponse, DbError> {
    db.read(move |conn| crate::nlp::preview_sentence_cleanup(conn, &req))
        .await
}

#[tauri::command]
pub async fn bulk_modify_sentences_cmd(
    db: State<'_, DbHandle>,
    telemetry: State<'_, TelemetryRuntime>,
    req: crate::nlp::BulkSentenceActionRequest,
) -> Result<crate::nlp::BulkSentenceActionResult, DbError> {
    let db_path = db.path().to_path_buf();
    let device_id = db.device_id().to_string();
    let res = db
        .write(DbPriority::High, move |conn| {
            // WAL-safe snapshot before destructive bulk deletes (must run outside transaction).
            if req.action.trim() == "delete" && !req.sentence_uids.is_empty() {
                crate::db::priority_writer::create_pre_cleanup_backup(conn, &db_path);
            }
            crate::nlp::bulk_modify_sentences_conn(conn, &device_id, &req)
        })
        .await?;
    telemetry.reset_cache();
    let db_bg = db.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(res)
}

#[tauri::command]
pub async fn export_sentences_cmd(
    db: State<'_, DbHandle>,
    req: crate::nlp::SentenceExportRequest,
) -> Result<crate::nlp::SentenceExportResponse, DbError> {
    db.read(move |conn| crate::nlp::export_sentences(conn, &req))
        .await
}

#[tauri::command]
pub async fn preview_gsm_import_cmd(
    db: State<'_, DbHandle>,
    db_path: Option<String>,
    db_base64: Option<String>,
) -> Result<crate::nlp::GsmImportPreview, DbError> {
    let lines = tokio::task::spawn_blocking(move || {
        crate::nlp::gsm_import::load_gsm_raw_lines(db_path.as_deref(), db_base64.as_deref())
    })
    .await
    .map_err(|e| DbError::Validation(format!("GSM reader task failed: {e}")))??;

    db.read(move |conn| crate::nlp::gsm_import::preview_gsm_import_lines(conn, &lines))
        .await
}

#[tauri::command]
pub async fn apply_gsm_import_cmd(
    db: State<'_, DbHandle>,
    telemetry: State<'_, TelemetryRuntime>,
    req: crate::nlp::GsmImportApplyRequest,
) -> Result<crate::nlp::GsmImportResult, DbError> {
    let db_path = req.db_path.clone();
    let db_base64 = req.db_base64.clone();
    let lines = tokio::task::spawn_blocking(move || {
        crate::nlp::gsm_import::load_gsm_raw_lines(db_path.as_deref(), db_base64.as_deref())
    })
    .await
    .map_err(|e| DbError::Validation(format!("GSM reader task failed: {e}")))??;

    let device_id = db.device_id().to_string();
    let mappings = req.mappings;
    let (res, to_tokenize) = db
        .write(DbPriority::High, move |conn| {
            crate::nlp::gsm_import::apply_gsm_import_lines_conn(conn, &device_id, &mappings, &lines)
        })
        .await?;

    if !to_tokenize.is_empty() {
        if let Some(worker) = telemetry.nlp_worker() {
            worker.spawn_drain_untokenized();
        }
    }
    let db_bg = db.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    Ok(res)
}

// ============================================================================
// Milestone 5: Atomic ZIP Backup, Two-Phase OCC CSV & Multi-Device 3-Way Sync
// ============================================================================

#[tauri::command]
pub async fn export_full_backup_cmd(
    db: State<'_, DbHandle>,
    covers: State<'_, CoverStore>,
    sync: State<'_, crate::sync::SyncController>,
) -> Result<crate::backup::FullBackupExportResponse, String> {
    crate::backup::export_full_backup(db.inner(), covers.inner(), sync.app_data_dir())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn import_full_backup_cmd(
    sync: State<'_, crate::sync::SyncController>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    zip_base64: String,
) -> Result<crate::backup::FullBackupRestoreResult, String> {
    let res = sync
        .restore_full_backup_base64(&zip_base64)
        .await
        .map_err(|e| e.to_string())?;
    epub_cache.clear();
    manga_cache.clear();
    Ok(res)
}

#[tauri::command]
pub async fn export_media_csv_cmd(
    db: State<'_, DbHandle>,
) -> Result<crate::csv_import::CsvExportResponse, String> {
    db.read(crate::csv_import::export_media_csv)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn analyze_media_csv_cmd(
    db: State<'_, DbHandle>,
    csv_content: String,
) -> Result<crate::csv_import::MediaCsvAnalysis, String> {
    db.read(move |conn| crate::csv_import::analyze_media_csv(conn, &csv_content))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn apply_media_csv_cmd(
    db: State<'_, DbHandle>,
    req: crate::csv_import::MediaCsvApplyRequest,
) -> Result<crate::csv_import::MediaCsvApplyResult, String> {
    let device_id = db.device_id().to_string();
    let res = db
        .write(DbPriority::High, move |conn| {
            crate::csv_import::apply_media_csv(conn, &device_id, &req)
        })
        .await
        .map_err(|e| e.to_string())?;
    let db_bg = db.inner().clone();
    tokio::spawn(async move {
        let _ = crate::telemetry::rollups::rebuild_stale_rollups(&db_bg).await;
    });
    Ok(res)
}

#[tauri::command]
pub async fn analyze_activity_csv_cmd(
    db: State<'_, DbHandle>,
    csv_content: String,
) -> Result<crate::csv_import::ActivityCsvAnalysis, String> {
    db.read(move |conn| crate::csv_import::analyze_activity_csv(conn, &csv_content))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn apply_activity_csv_cmd(
    db: State<'_, DbHandle>,
    req: crate::csv_import::ActivityCsvApplyRequest,
) -> Result<crate::csv_import::ActivityCsvApplyResult, String> {
    let device_id = db.device_id().to_string();
    let res = db
        .write(DbPriority::High, move |conn| {
            crate::csv_import::apply_activity_csv(conn, &device_id, &req)
        })
        .await
        .map_err(|e| e.to_string())?;
    let db_bg = db.inner().clone();
    tokio::spawn(async move {
        let _ = crate::telemetry::rollups::rebuild_stale_rollups(&db_bg).await;
    });
    Ok(res)
}

#[tauri::command]
pub async fn get_sync_status_cmd(
    sync: State<'_, crate::sync::SyncController>,
) -> Result<crate::sync::SyncStatus, String> {
    sync.get_status().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_sync_config_cmd(
    sync: State<'_, crate::sync::SyncController>,
    config: crate::sync::SyncConfigUpdate,
) -> Result<crate::sync::SyncStatus, String> {
    sync.update_config(config).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn test_sync_connection_cmd(
    sync: State<'_, crate::sync::SyncController>,
    config: Option<crate::sync::SyncConfigUpdate>,
) -> Result<crate::sync::SyncConnectionTestResult, String> {
    sync.test_connection(config).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn run_sync_cmd(
    sync: State<'_, crate::sync::SyncController>,
) -> Result<crate::sync::SyncRunResult, String> {
    sync.run_sync().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn download_synced_unit_media_cmd(
    sync: State<'_, crate::sync::SyncController>,
    connect: State<'_, crate::connect::ConnectController>,
    unit_uid: String,
) -> Result<crate::sync::DownloadSyncedMediaResult, String> {
    if let Some(Ok(res)) = connect.try_download_synced_unit_media(&unit_uid).await {
        return Ok(res);
    }
    sync.download_synced_unit_media(&unit_uid)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn replace_local_from_remote_cmd(
    sync: State<'_, crate::sync::SyncController>,
) -> Result<crate::sync::SyncRunResult, String> {
    sync.replace_local_from_remote()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn force_publish_local_cmd(
    sync: State<'_, crate::sync::SyncController>,
) -> Result<crate::sync::SyncRunResult, String> {
    sync.force_publish_local().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_google_drive_oauth_config_cmd(
    sync: State<'_, crate::sync::SyncController>,
    config: crate::sync::GoogleDriveOAuthConfigUpdate,
) -> Result<crate::sync::SyncStatus, String> {
    sync.update_google_drive_oauth_config(config)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn start_google_drive_auth_cmd(
    sync: State<'_, crate::sync::SyncController>,
) -> Result<crate::sync::GoogleDriveAuthStartResult, String> {
    sync.start_google_drive_auth(true)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cancel_google_drive_auth_cmd(
    sync: State<'_, crate::sync::SyncController>,
) -> Result<crate::sync::SyncStatus, String> {
    sync.cancel_google_drive_auth()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn disconnect_google_drive_cmd(
    sync: State<'_, crate::sync::SyncController>,
) -> Result<crate::sync::SyncStatus, String> {
    sync.disconnect_google_drive()
        .await
        .map_err(|e| e.to_string())
}

fn decode_percent_utf8(input: &str) -> String {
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

#[tauri::command]
pub async fn inspect_unit_media_asset_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    connect: State<'_, crate::connect::ConnectController>,
    unit_uid: String,
) -> Result<crate::media_assets::MediaAssetInfo, DbError> {
    let store = media_assets.inner().clone();
    let uid_c = unit_uid.clone();
    let local_res = db
        .read(move |conn| crate::media_assets::inspect_unit_asset(conn, &store, &uid_c))
        .await;
    match local_res {
        Ok(info) if info.exists && info.media_asset_uri.is_some() => Ok(info),
        Ok(info) => {
            if let Some(remote_info) = connect.inspect_remote_video_asset(&unit_uid).await? {
                return Ok(remote_info);
            }
            Ok(info)
        }
        Err(DbError::NotFound(_)) => {
            if let Some(remote_info) = connect.inspect_remote_video_asset(&unit_uid).await? {
                return Ok(remote_info);
            }
            Err(DbError::NotFound(format!("Unit '{unit_uid}' not found")))
        }
        Err(err) => Err(err),
    }
}

#[tauri::command]
pub async fn bind_unit_local_media_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    unit_uid: String,
    local_path: String,
) -> Result<crate::media_assets::MediaAssetInfo, DbError> {
    let info = crate::media_assets::bind_unit_local_path(
        db.inner(),
        media_assets.inner(),
        &unit_uid,
        &local_path,
    )
    .await?;
    epub_cache.invalidate_unit(&unit_uid);
    manga_cache.invalidate_unit(&unit_uid);
    Ok(info)
}

#[tauri::command]
pub async fn bind_unit_stream_media_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    unit_uid: String,
    stream_url: String,
) -> Result<crate::media_assets::MediaAssetInfo, DbError> {
    let info = crate::media_assets::bind_unit_stream_url(
        db.inner(),
        media_assets.inner(),
        &unit_uid,
        &stream_url,
    )
    .await?;
    epub_cache.invalidate_unit(&unit_uid);
    manga_cache.invalidate_unit(&unit_uid);
    Ok(info)
}

#[tauri::command]
pub async fn upload_unit_media_bytes_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    request: tauri::ipc::Request<'_>,
) -> Result<crate::media_assets::MediaAssetInfo, DbError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(DbError::Validation(
            "Expected raw binary payload for media upload".to_string(),
        ));
    };
    let unit_uid = request
        .headers()
        .get("x-unit-uid")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Missing x-unit-uid header".to_string()))?
        .to_string();
    let raw_file_name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Missing x-file-name header".to_string()))?;
    let file_name = decode_percent_utf8(raw_file_name);
    let bytes_owned = bytes.clone();
    epub_cache.invalidate_unit(&unit_uid);
    manga_cache.invalidate_unit(&unit_uid);

    crate::media_assets::bind_unit_uploaded_bytes(
        db.inner(),
        media_assets.inner(),
        &unit_uid,
        &file_name,
        bytes_owned,
    )
    .await
}

#[tauri::command]
pub async fn unbind_unit_media_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    unit_uid: String,
) -> Result<Unit, DbError> {
    let unit = crate::media_assets::unbind_unit_media_asset(db.inner(), media_assets.inner(), &unit_uid).await?;
    epub_cache.invalidate_unit(&unit_uid);
    manga_cache.invalidate_unit(&unit_uid);
    Ok(unit)
}

#[tauri::command]
pub async fn relink_work_media_folder_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    work_uid: String,
    folder_path: String,
) -> Result<crate::media_assets::RelinkWorkAssetsResult, DbError> {
    let res = crate::media_assets::relink_work_assets_in_folder(
        db.inner(),
        media_assets.inner(),
        &work_uid,
        &folder_path,
    )
    .await?;
    for m in &res.matches {
        epub_cache.invalidate_unit(&m.unit_uid);
        manga_cache.invalidate_unit(&m.unit_uid);
    }
    Ok(res)
}

#[tauri::command]
pub async fn save_unit_reader_progress_cmd(
    db: State<'_, DbHandle>,
    input: crate::media_assets::SaveUnitReaderProgressInput,
) -> Result<Unit, DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::High, move |conn| {
        crate::media_assets::save_unit_reader_progress_conn(conn, &device_id, input)
    })
    .await
}

#[tauri::command]
pub async fn list_continue_immersion_cmd(
    db: State<'_, DbHandle>,
    limit: Option<usize>,
) -> Result<Vec<crate::media_assets::ContinueImmersionEntry>, DbError> {
    let lim = limit.unwrap_or(8);
    db.read(move |conn| crate::media_assets::list_continue_immersion(conn, lim))
        .await
}

#[tauri::command]
pub async fn get_reading_bookshelf_cmd(
    db: State<'_, DbHandle>,
    connect: State<'_, crate::connect::ConnectController>,
) -> Result<Vec<crate::media_assets::BookshelfWork>, DbError> {
    let mut works = db.read(crate::media_assets::list_reading_bookshelf).await?;
    let host_name = connect.active_paired_host().map(|h| h.device_name);
    crate::media_assets::annotate_bookshelf_with_connect_host(&mut works, host_name.as_deref());
    Ok(works)
}

#[tauri::command]
pub async fn ingest_reading_events_cmd(
    telemetry: State<'_, TelemetryRuntime>,
    events: Vec<crate::telemetry::runtime::ReadingEventInput>,
) -> Result<LiveStatsSnapshot, DbError> {
    telemetry.ingest_reading_events(events).await
}

#[tauri::command]
pub async fn ingest_heartbeat_cmd(
    telemetry: State<'_, TelemetryRuntime>,
    heartbeat: crate::telemetry::runtime::HeartbeatEventInput,
) -> Result<LiveStatsSnapshot, DbError> {
    telemetry.ingest_heartbeat(heartbeat).await
}

#[tauri::command]
pub async fn ingest_break_event_cmd(
    telemetry: State<'_, TelemetryRuntime>,
    event: crate::telemetry::runtime::BreakEventInput,
) -> Result<LiveStatsSnapshot, DbError> {
    telemetry.ingest_break(event).await
}

#[tauri::command]
pub async fn ingest_lookup_event_cmd(
    telemetry: State<'_, TelemetryRuntime>,
    event: crate::telemetry::runtime::LookupEventInput,
) -> Result<LiveStatsSnapshot, DbError> {
    telemetry.ingest_lookup(event).await
}

#[tauri::command]
pub async fn ingest_mining_event_cmd(
    telemetry: State<'_, TelemetryRuntime>,
    event: crate::telemetry::runtime::MiningEventInput,
) -> Result<LiveStatsSnapshot, DbError> {
    telemetry.ingest_mining(event).await
}

async fn resolve_local_epub_for_unit(
    db: &DbHandle,
    media_assets: &crate::media_assets::MediaAssetStore,
    unit_uid: &str,
) -> Result<std::path::PathBuf, DbError> {
    let uid = unit_uid.trim().to_string();
    let unit = db
        .read(move |conn| crate::db::library::get_unit_by_uid(conn, &uid))
        .await?;
    let Some(path) = crate::media_assets::resolve_unit_backing_file(&unit, media_assets)? else {
        return Err(DbError::NotFound(format!(
            "Unit '{unit_uid}' has no local or managed EPUB file bound"
        )));
    };
    if !path.is_file() {
        return Err(DbError::NotFound(format!(
            "EPUB file for unit '{unit_uid}' does not exist on disk"
        )));
    }
    Ok(path)
}

fn sanitize_tauri_asset_base(raw: Option<&str>, unit_uid: &str) -> String {
    if let Some(candidate) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        if (candidate.starts_with("kyaru-media://")
            || candidate.starts_with("http://kyaru-media.localhost")
            || candidate.starts_with("https://kyaru-media.localhost"))
            && !candidate.contains('"')
            && !candidate.contains('\'')
        {
            return candidate
                .trim_end_matches('/')
                .replace("/epub%2F", "/epub/")
                .replace("/epub%2f", "/epub/");
        }
    }
    format!(
        "kyaru-media://localhost/epub/{}",
        crate::epub::percent_encode_path(unit_uid)
    )
}

#[tauri::command]
pub async fn open_unit_epub_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    unit_uid: String,
    asset_base: Option<String>,
) -> Result<crate::epub::EpubBookManifest, DbError> {
    let file_path = resolve_local_epub_for_unit(&db, &media_assets, &unit_uid).await?;
    let base = sanitize_tauri_asset_base(asset_base.as_deref(), &unit_uid);
    let strip_opts = db
        .read(|conn| Ok(crate::epub::epub_strip_options_from_conn(conn)))
        .await?;
    crate::epub::open_unit_epub(&epub_cache, &unit_uid, &file_path, &base, &strip_opts).await
}

#[tauri::command]
pub async fn load_unit_epub_chapter_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    unit_uid: String,
    chapter_index: u32,
    asset_base: Option<String>,
) -> Result<crate::epub::EpubChapterContent, DbError> {
    let file_path = resolve_local_epub_for_unit(&db, &media_assets, &unit_uid).await?;
    let base = sanitize_tauri_asset_base(asset_base.as_deref(), &unit_uid);
    crate::epub::load_unit_epub_chapter(
        &epub_cache,
        &unit_uid,
        &file_path,
        chapter_index,
        &base,
        ".kyaru-epub-content",
    )
    .await
}

#[tauri::command]
pub async fn search_unit_epub_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    unit_uid: String,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<crate::epub::EpubSearchMatch>, DbError> {
    let file_path = resolve_local_epub_for_unit(&db, &media_assets, &unit_uid).await?;
    crate::epub::search_unit_epub(&epub_cache, &unit_uid, &file_path, &query, limit).await
}

#[tauri::command]
pub async fn inspect_uploaded_epub_cmd(
    db: State<'_, DbHandle>,
    request: tauri::ipc::Request<'_>,
) -> Result<crate::epub::EpubImportPreview, DbError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(DbError::Validation(
            "Expected raw binary payload for EPUB inspection".to_string(),
        ));
    };
    let raw_file_name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Missing x-file-name header".to_string()))?;
    let file_name = decode_percent_utf8(raw_file_name);
    crate::epub::inspect_uploaded_epub(db.inner(), &file_name, bytes.clone()).await
}

#[tauri::command]
pub async fn inspect_local_epub_cmd(
    db: State<'_, DbHandle>,
    local_path: String,
) -> Result<crate::epub::EpubImportPreview, DbError> {
    crate::epub::inspect_local_epub(db.inner(), &local_path).await
}

#[tauri::command]
pub async fn import_uploaded_epub_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    covers: State<'_, CoverStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    request: tauri::ipc::Request<'_>,
) -> Result<crate::epub::ImportedEpubResult, DbError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(DbError::Validation(
            "Expected raw binary payload for EPUB import".to_string(),
        ));
    };
    let raw_file_name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Missing x-file-name header".to_string()))?;
    let file_name = decode_percent_utf8(raw_file_name);
    let target = request
        .headers()
        .get("x-import-target")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            let decoded = decode_percent_utf8(raw);
            serde_json::from_str::<crate::epub::ImportEpubTargetInput>(&decoded).map_err(|e| {
                DbError::Validation(format!("Invalid x-import-target JSON: {e}"))
            })
        })
        .transpose()?
        .unwrap_or_default();

    crate::epub::import_uploaded_epub(
        db.inner(),
        media_assets.inner(),
        covers.inner(),
        epub_cache.inner(),
        &file_name,
        bytes.clone(),
        target,
    )
    .await
}

#[tauri::command]
pub async fn import_local_epub_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    covers: State<'_, CoverStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    local_path: String,
    target: Option<crate::epub::ImportEpubTargetInput>,
) -> Result<crate::epub::ImportedEpubResult, DbError> {
    crate::epub::import_local_epub(
        db.inner(),
        media_assets.inner(),
        covers.inner(),
        epub_cache.inner(),
        &local_path,
        target.unwrap_or_default(),
    )
    .await
}

async fn resolve_local_manga_for_unit(
    db: &DbHandle,
    store: &crate::media_assets::MediaAssetStore,
    unit_uid: &str,
) -> Result<(std::path::PathBuf, Option<std::path::PathBuf>), DbError> {
    let uid_owned = unit_uid.to_string();
    let store_clone = store.clone();
    db.read(move |conn| {
        let unit = crate::db::library::get_unit_by_uid(conn, &uid_owned)?;
        let path = crate::media_assets::resolve_unit_backing_file(&unit, &store_clone)?
            .ok_or_else(|| {
                DbError::NotFound(format!(
                    "Unit '{uid_owned}' does not have a local or managed manga file bound"
                ))
            })?;
        let mokuro =
            crate::media_assets::resolve_unit_mokuro_backing_file(&unit, &store_clone)?;
        Ok((path, mokuro))
    })
    .await
}

fn default_manga_page_base(unit_uid: &str) -> String {
    format!(
        "kyaru-media://localhost/manga/{}",
        crate::epub::percent_encode_path(unit_uid)
    )
}

#[tauri::command]
pub async fn open_unit_manga_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    unit_uid: String,
    page_base: Option<String>,
) -> Result<crate::manga::MangaVolumeManifest, DbError> {
    let (file_path, mokuro_path) =
        resolve_local_manga_for_unit(&db, &media_assets, &unit_uid).await?;
    let base = page_base.unwrap_or_else(|| default_manga_page_base(&unit_uid));
    let strip_opts = db
        .read(|conn| Ok(crate::epub::epub_strip_options_from_conn(conn)))
        .await?;
    crate::manga::open_unit_manga(
        &manga_cache,
        &unit_uid,
        &file_path,
        mokuro_path.as_deref(),
        Some(media_assets.dir()),
        &base,
        &strip_opts,
    )
    .await
}

#[tauri::command]
pub async fn search_unit_manga_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    unit_uid: String,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<crate::manga::MangaSearchMatch>, DbError> {
    let (file_path, mokuro_path) =
        resolve_local_manga_for_unit(&db, &media_assets, &unit_uid).await?;
    crate::manga::search_unit_manga(
        &manga_cache,
        &unit_uid,
        &file_path,
        mokuro_path.as_deref(),
        Some(media_assets.dir()),
        &query,
        limit,
    )
    .await
}

#[tauri::command]
pub async fn attach_unit_uploaded_mokuro_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    request: tauri::ipc::Request<'_>,
) -> Result<crate::manga::MangaVolumeManifest, DbError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(DbError::Validation(
            "Expected raw binary payload for Mokuro sidecar upload".to_string(),
        ));
    };
    let unit_uid = request
        .headers()
        .get("x-unit-uid")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Missing x-unit-uid header".to_string()))?
        .to_string();
    let raw_file_name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Missing x-file-name header".to_string()))?;
    let file_name = decode_percent_utf8(raw_file_name);
    let page_base = request
        .headers()
        .get("x-page-base")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(decode_percent_utf8)
        .unwrap_or_else(|| default_manga_page_base(&unit_uid));
    crate::manga::attach_unit_uploaded_mokuro(
        db.inner(),
        media_assets.inner(),
        manga_cache.inner(),
        &unit_uid,
        &file_name,
        bytes.clone(),
        &page_base,
    )
    .await
}

#[tauri::command]
pub async fn attach_unit_local_mokuro_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    unit_uid: String,
    local_path: String,
    page_base: Option<String>,
) -> Result<crate::manga::MangaVolumeManifest, DbError> {
    let base = page_base.unwrap_or_else(|| default_manga_page_base(&unit_uid));
    crate::manga::attach_unit_local_mokuro(
        db.inner(),
        media_assets.inner(),
        manga_cache.inner(),
        &unit_uid,
        &local_path,
        &base,
    )
    .await
}

#[tauri::command]
pub async fn detach_unit_mokuro_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    unit_uid: String,
    page_base: Option<String>,
) -> Result<crate::manga::MangaVolumeManifest, DbError> {
    let base = page_base.unwrap_or_else(|| default_manga_page_base(&unit_uid));
    crate::manga::detach_unit_mokuro(
        db.inner(),
        media_assets.inner(),
        manga_cache.inner(),
        &unit_uid,
        &base,
    )
    .await
}

#[tauri::command]
pub async fn inspect_uploaded_manga_cmd(
    db: State<'_, DbHandle>,
    request: tauri::ipc::Request<'_>,
) -> Result<crate::manga::MangaImportPreview, DbError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(DbError::Validation(
            "Expected raw binary payload for manga inspection".to_string(),
        ));
    };
    let raw_file_name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Missing x-file-name header".to_string()))?;
    let file_name = decode_percent_utf8(raw_file_name);
    crate::manga::inspect_uploaded_manga(db.inner(), &file_name, bytes.clone()).await
}

#[tauri::command]
pub async fn inspect_local_manga_cmd(
    db: State<'_, DbHandle>,
    local_path: String,
) -> Result<crate::manga::MangaImportPreview, DbError> {
    crate::manga::inspect_local_manga(db.inner(), &local_path).await
}

#[tauri::command]
pub async fn import_uploaded_manga_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    covers: State<'_, CoverStore>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    request: tauri::ipc::Request<'_>,
) -> Result<crate::manga::ImportedMangaResult, DbError> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(DbError::Validation(
            "Expected raw binary payload for manga import".to_string(),
        ));
    };
    let raw_file_name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Missing x-file-name header".to_string()))?;
    let file_name = decode_percent_utf8(raw_file_name);
    let target = request
        .headers()
        .get("x-import-target")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            let decoded = decode_percent_utf8(raw);
            serde_json::from_str::<crate::manga::ImportMangaTargetInput>(&decoded).map_err(|e| {
                DbError::Validation(format!("Invalid x-import-target JSON: {e}"))
            })
        })
        .transpose()?
        .unwrap_or_default();

    crate::manga::import_uploaded_manga(
        db.inner(),
        media_assets.inner(),
        covers.inner(),
        manga_cache.inner(),
        &file_name,
        bytes.clone(),
        target,
    )
    .await
}

#[tauri::command]
pub async fn import_local_manga_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    covers: State<'_, CoverStore>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    local_path: String,
    target: Option<crate::manga::ImportMangaTargetInput>,
) -> Result<crate::manga::ImportedMangaResult, DbError> {
    crate::manga::import_local_manga(
        db.inner(),
        media_assets.inner(),
        covers.inner(),
        manga_cache.inner(),
        &local_path,
        target.unwrap_or_default(),
    )
    .await
}

#[tauri::command]
pub async fn fetch_mokuro_catalog_cmd(
    base_url: Option<String>,
) -> Result<crate::mokuro_catalog::MokuroCatalogIndex, DbError> {
    crate::mokuro_catalog::fetch_mokuro_catalog(base_url.as_deref()).await
}

#[tauri::command]
pub async fn fetch_mokuro_series_detail_cmd(
    series_title: String,
    base_url: Option<String>,
) -> Result<crate::mokuro_catalog::MokuroCatalogSeriesDetail, DbError> {
    crate::mokuro_catalog::fetch_mokuro_series_detail(base_url.as_deref(), &series_title).await
}

#[tauri::command]
pub fn resolve_mokuro_catalog_url_cmd(
    url: String,
    base_url: Option<String>,
) -> Result<crate::mokuro_catalog::MokuroCatalogUrlResolution, DbError> {
    crate::mokuro_catalog::resolve_mokuro_catalog_url(&url, base_url.as_deref())
}

#[tauri::command]
pub async fn import_mokuro_catalog_volume_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    covers: State<'_, CoverStore>,
    manga_cache: State<'_, crate::manga::MangaCache>,
    input: crate::mokuro_catalog::ImportMokuroCatalogVolumeInput,
) -> Result<crate::manga::ImportedMangaResult, DbError> {
    crate::mokuro_catalog::import_mokuro_catalog_volume(
        db.inner(),
        media_assets.inner(),
        covers.inner(),
        manga_cache.inner(),
        input,
    )
    .await
}

#[tauri::command]
pub async fn get_dictionary_config_cmd(
    db: State<'_, DbHandle>,
) -> Result<crate::dictionary::DictionaryConfig, DbError> {
    db.read(crate::dictionary::DictionaryConfig::load).await
}

#[tauri::command]
pub async fn update_dictionary_config_cmd(
    db: State<'_, DbHandle>,
    hachidori: State<'_, crate::hachidori::HachidoriHostController>,
    config: crate::dictionary::DictionaryConfig,
) -> Result<crate::dictionary::DictionaryConfig, DbError> {
    let device_id = db.device_id().to_string();
    let saved = db
        .write(DbPriority::High, move |conn| config.save(conn, &device_id))
        .await?;
    if crate::hachidori::installed_extension_version(hachidori.root_dir()).is_some() {
        hachidori.start_or_restart(saved.embedded_port).await;
    }
    Ok(saved)
}

#[tauri::command]
pub async fn test_dictionary_connection_cmd(
    db: State<'_, DbHandle>,
    endpoint: Option<String>,
) -> Result<crate::dictionary::DictionaryStatus, DbError> {
    let target = match endpoint.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(ep) => ep.to_string(),
        None => db.read(crate::dictionary::DictionaryConfig::load).await?.endpoint,
    };
    crate::dictionary::test_dictionary_connection(&target).await
}

#[tauri::command]
pub async fn lookup_dictionary_terms_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    req: crate::dictionary::DictionaryLookupRequest,
) -> Result<crate::dictionary::DictionaryLookupResponse, DbError> {
    connect.lookup_dictionary_with_policy(&req).await
}

#[tauri::command]
pub async fn mine_dictionary_entry_cmd(
    db: State<'_, DbHandle>,
    telemetry: State<'_, TelemetryRuntime>,
    input: crate::dictionary::DictionaryMineInput,
) -> Result<crate::dictionary::DictionaryMineResult, DbError> {
    crate::dictionary::mine_dictionary_entry(db.inner(), telemetry.inner(), input).await
}

#[tauri::command]
pub async fn list_watch_shelf_cmd(
    connect: State<'_, crate::connect::ConnectController>,
) -> Result<Vec<crate::video::WatchShelfWork>, DbError> {
    connect.list_merged_watch_shelf(false).await
}

#[tauri::command]
pub async fn get_unit_subtitles_cmd(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    connect: State<'_, crate::connect::ConnectController>,
    unit_uid: String,
) -> Result<crate::video::VideoSubtitleTrack, DbError> {
    let store = media_store.inner().clone();
    let uid_c = unit_uid.clone();
    let local_res = db
        .read(move |conn| crate::video::get_unit_subtitles(conn, &store, &uid_c, false))
        .await;
    match local_res {
        Ok(track) if !track.cues.is_empty() => Ok(track),
        Ok(empty_track) => {
            if let Ok(Some(remote)) = connect.fetch_unit_subtitles_fallback(&unit_uid).await {
                return Ok(remote);
            }
            Ok(empty_track)
        }
        Err(err) => {
            if let Ok(Some(remote)) = connect.fetch_unit_subtitles_fallback(&unit_uid).await {
                return Ok(remote);
            }
            Err(err)
        }
    }
}

#[tauri::command]
pub async fn attach_unit_subtitle_bytes_cmd(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    unit_uid: String,
    file_name: String,
    bytes: Vec<u8>,
) -> Result<crate::video::VideoSubtitleTrack, DbError> {
    let store = media_store.inner().clone();
    let device_id = db.device_id().to_string();
    db.write(DbPriority::High, move |conn| {
        crate::video::attach_unit_subtitle_bytes(
            conn,
            &store,
            &device_id,
            &unit_uid,
            &file_name,
            &bytes,
        )
    })
    .await
}

#[tauri::command]
pub async fn import_local_video_cmd(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    req: crate::video::LocalVideoImportRequest,
) -> Result<crate::video::YoutubeImportResult, DbError> {
    crate::video::import_local_video(db.inner(), media_store.inner(), req).await
}

#[tauri::command]
pub async fn pick_local_folder(
    app: tauri::AppHandle,
    title: Option<String>,
) -> Result<Option<String>, DbError> {
    let dialog_title = title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Select Folder")
        .to_string();

    #[cfg(target_os = "linux")]
    {
        use std::cell::RefCell;
        use std::rc::Rc;

        use gtk::prelude::{FileChooserExt, NativeDialogExt};
        use tauri::Manager;

        let (tx, rx) = tokio::sync::oneshot::channel::<Option<String>>();
        let app_for_main = app.clone();
        app.run_on_main_thread(move || {
            let parent = app_for_main
                .get_webview_window("main")
                .and_then(|w| w.gtk_window().ok());
            let chooser = gtk::FileChooserNative::new(
                Some(&dialog_title),
                parent.as_ref(),
                gtk::FileChooserAction::SelectFolder,
                Some("Select"),
                Some("Cancel"),
            );
            chooser.set_modal(true);
            chooser.set_select_multiple(false);

            let tx_cell = RefCell::new(Some(tx));
            let holder: Rc<RefCell<Option<gtk::FileChooserNative>>> =
                Rc::new(RefCell::new(Some(chooser.clone())));
            let holder_cb = Rc::clone(&holder);

            chooser.connect_response(move |dlg, resp| {
                let picked = if resp == gtk::ResponseType::Accept {
                    dlg.filename().map(|p| p.to_string_lossy().to_string())
                } else {
                    None
                };
                if let Some(sender) = tx_cell.borrow_mut().take() {
                    let _ = sender.send(picked);
                }
                dlg.destroy();
                holder_cb.borrow_mut().take();
            });
            chooser.show();
        })
        .map_err(|e| DbError::Validation(format!("Failed to open folder picker: {e}")))?;

        rx.await
            .map_err(|_| DbError::Validation("Folder picker channel closed".into()))
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let _ = app;
        let handle = rfd::AsyncFileDialog::new()
            .set_title(&dialog_title)
            .pick_folder()
            .await;
        Ok(handle.map(|h| h.path().to_string_lossy().to_string()))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (app, dialog_title);
        Ok(None)
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalFileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickLocalFileOptions {
    pub title: Option<String>,
    #[serde(default)]
    pub filters: Vec<LocalFileFilter>,
}

#[tauri::command]
pub async fn pick_local_file(
    app: tauri::AppHandle,
    options: Option<PickLocalFileOptions>,
) -> Result<Option<String>, DbError> {
    let opts = options.unwrap_or_default();
    let dialog_title = opts
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Select File")
        .to_string();
    let filters = opts.filters;

    #[cfg(target_os = "linux")]
    {
        use std::cell::RefCell;
        use std::rc::Rc;

        use gtk::prelude::{FileChooserExt, NativeDialogExt};
        use tauri::Manager;

        let (tx, rx) = tokio::sync::oneshot::channel::<Option<String>>();
        let app_for_main = app.clone();
        app.run_on_main_thread(move || {
            let parent = app_for_main
                .get_webview_window("main")
                .and_then(|w| w.gtk_window().ok());
            let chooser = gtk::FileChooserNative::new(
                Some(&dialog_title),
                parent.as_ref(),
                gtk::FileChooserAction::Open,
                Some("Open"),
                Some("Cancel"),
            );
            chooser.set_modal(true);
            chooser.set_select_multiple(false);

            let mut added_any_filter = false;
            for f in &filters {
                let mut patterns = Vec::new();
                for ext in &f.extensions {
                    let cleaned = ext.trim().trim_start_matches('.');
                    if cleaned.is_empty() {
                        continue;
                    }
                    if cleaned == "*" {
                        patterns.push("*".to_string());
                    } else {
                        let lower = cleaned.to_lowercase();
                        let upper = cleaned.to_uppercase();
                        patterns.push(format!("*.{lower}"));
                        if upper != lower {
                            patterns.push(format!("*.{upper}"));
                        }
                        if cleaned != lower && cleaned != upper {
                            patterns.push(format!("*.{cleaned}"));
                        }
                    }
                }
                if patterns.is_empty() {
                    continue;
                }
                let gtk_filter = gtk::FileFilter::new();
                let name = f.name.trim();
                if !name.is_empty() {
                    gtk_filter.set_name(Some(name));
                }
                for pattern in patterns {
                    gtk_filter.add_pattern(&pattern);
                }
                chooser.add_filter(gtk_filter);
                added_any_filter = true;
            }
            if added_any_filter {
                let all_filter = gtk::FileFilter::new();
                all_filter.set_name(Some("All Files"));
                all_filter.add_pattern("*");
                chooser.add_filter(all_filter);
            }

            let tx_cell = RefCell::new(Some(tx));
            let holder: Rc<RefCell<Option<gtk::FileChooserNative>>> =
                Rc::new(RefCell::new(Some(chooser.clone())));
            let holder_cb = Rc::clone(&holder);

            chooser.connect_response(move |dlg, resp| {
                let picked = if resp == gtk::ResponseType::Accept {
                    dlg.filename().map(|p| p.to_string_lossy().to_string())
                } else {
                    None
                };
                if let Some(sender) = tx_cell.borrow_mut().take() {
                    let _ = sender.send(picked);
                }
                dlg.destroy();
                holder_cb.borrow_mut().take();
            });
            chooser.show();
        })
        .map_err(|e| DbError::Validation(format!("Failed to open file picker: {e}")))?;

        rx.await
            .map_err(|_| DbError::Validation("File picker channel closed".into()))
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let _ = app;
        let mut dialog = rfd::AsyncFileDialog::new().set_title(&dialog_title);
        for f in &filters {
            let ext_refs: Vec<&str> = f
                .extensions
                .iter()
                .map(|e| e.trim().trim_start_matches('.'))
                .filter(|e| !e.is_empty())
                .collect();
            if !ext_refs.is_empty() {
                dialog = dialog.add_filter(&f.name, &ext_refs);
            }
        }
        let handle = dialog.pick_file().await;
        Ok(handle.map(|h| h.path().to_string_lossy().to_string()))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (app, dialog_title, filters);
        Ok(None)
    }
}

#[tauri::command]
pub async fn scan_local_video_folder(
    db: State<'_, DbHandle>,
    input: crate::video::ScanLocalVideoFolderInput,
) -> Result<crate::video::ScannedVideoFolderResult, DbError> {
    crate::video::scan_local_video_folder(db.inner(), input).await
}

#[tauri::command]
pub async fn import_scanned_video_shows(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    input: crate::video::ImportScannedVideoShowsInput,
) -> Result<crate::video::ImportScannedVideoShowsResult, DbError> {
    crate::video::import_scanned_video_shows(db.inner(), media_store.inner(), input).await
}

#[tauri::command]
pub async fn check_ytdlp_status_cmd() -> crate::video::YtdlpStatus {
    crate::video::check_ytdlp_status().await
}

#[tauri::command]
pub async fn inspect_youtube_url_cmd(
    url: String,
) -> Result<crate::video::YoutubeInspectResult, DbError> {
    crate::video::inspect_youtube_url(&url).await
}

#[tauri::command]
pub async fn import_youtube_video_cmd(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    req: crate::video::YoutubeImportRequest,
) -> Result<crate::video::YoutubeImportResult, DbError> {
    crate::video::import_youtube_video(db.inner(), media_store.inner(), req).await
}

#[tauri::command]
pub async fn resolve_unit_video_stream_cmd(
    db: State<'_, DbHandle>,
    media_server: State<'_, crate::media_stream_server::LocalMediaStreamServer>,
    connect: State<'_, crate::connect::ConnectController>,
    unit_uid: String,
    quality: Option<crate::connect::ConnectVideoQuality>,
    start_seconds: Option<f64>,
) -> Result<crate::video::ResolvedVideoStream, DbError> {
    let unit_opt = db
        .read({
            let uid = unit_uid.clone();
            move |conn| Ok(crate::db::library::get_unit_by_uid(conn, &uid).ok())
        })
        .await?;

    let uri = unit_opt
        .as_ref()
        .and_then(|u| u.media_asset_uri.as_deref())
        .unwrap_or("")
        .trim()
        .to_string();

    let is_explicit_connect_uri = uri.starts_with("kyaru-connect://");
    let has_local_uri = !uri.is_empty() && !is_explicit_connect_uri;

    if !has_local_uri {
        if let Some(host) = connect.active_paired_host() {
            let eff_quality = quality.unwrap_or(connect.current_config().video_quality);
            let stream_url = media_server
                .connect_video_stream_url(&unit_uid, Some(eff_quality), start_seconds)
                .await?;
            return Ok(crate::video::ResolvedVideoStream {
                unit_uid,
                stream_url,
                is_external: false,
                is_connect_host_stream: true,
                connect_video_quality: Some(eff_quality),
                supports_transcode: host.ffmpeg_available,
            });
        }
        return Err(DbError::Validation("Unit has no bound video asset".into()));
    }

    if crate::video::is_youtube_url(&uri) {
        let resolved = crate::video::resolve_youtube_stream_url(&uri).await?;
        return Ok(crate::video::ResolvedVideoStream {
            unit_uid,
            stream_url: resolved,
            is_external: true,
            is_connect_host_stream: false,
            connect_video_quality: None,
            supports_transcode: false,
        });
    }
    if uri.starts_with("http://") || uri.starts_with("https://") {
        return Ok(crate::video::ResolvedVideoStream {
            unit_uid,
            stream_url: uri,
            is_external: true,
            is_connect_host_stream: false,
            connect_video_quality: None,
            supports_transcode: false,
        });
    }
    let stream_url = media_server.unit_stream_url(&unit_uid).await?;
    Ok(crate::video::ResolvedVideoStream {
        unit_uid,
        stream_url,
        is_external: false,
        is_connect_host_stream: false,
        connect_video_quality: None,
        supports_transcode: false,
    })
}




// ---------------------------------------------------------------------------
// BitTorrent downloads (desktop only, device-local jobs; seeding disabled)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn search_nyaa_cmd(
    input: crate::torrent::nyaa::NyaaSearchInput,
) -> Result<Vec<crate::torrent::nyaa::NyaaSearchResult>, DbError> {
    crate::torrent::nyaa::search_nyaa(input).await
}

#[tauri::command]
pub async fn inspect_torrent_cmd(
    torrents: State<'_, crate::torrent::TorrentController>,
    input: crate::torrent::InspectTorrentInput,
) -> Result<crate::torrent::TorrentInspectResult, DbError> {
    torrents.inspect(input).await
}

#[tauri::command]
pub async fn import_torrent_cmd(
    torrents: State<'_, crate::torrent::TorrentController>,
    input: crate::torrent::ImportTorrentInput,
) -> Result<crate::torrent::ImportTorrentResult, DbError> {
    torrents.import(input).await
}

#[tauri::command]
pub async fn list_torrents_cmd(
    torrents: State<'_, crate::torrent::TorrentController>,
) -> Result<Vec<crate::torrent::TorrentJobSnapshot>, DbError> {
    Ok(torrents.list().await)
}

#[tauri::command]
pub async fn pause_torrent_cmd(
    torrents: State<'_, crate::torrent::TorrentController>,
    info_hash: String,
) -> Result<(), DbError> {
    torrents.pause(&info_hash).await
}

#[tauri::command]
pub async fn resume_torrent_cmd(
    torrents: State<'_, crate::torrent::TorrentController>,
    info_hash: String,
) -> Result<(), DbError> {
    torrents.resume(&info_hash).await
}

#[tauri::command]
pub async fn remove_torrent_cmd(
    torrents: State<'_, crate::torrent::TorrentController>,
    info_hash: String,
    delete_files: bool,
) -> Result<(), DbError> {
    torrents.remove(&info_hash, delete_files).await
}

#[tauri::command]
pub async fn get_torrent_settings_cmd(
    torrents: State<'_, crate::torrent::TorrentController>,
) -> Result<crate::torrent::TorrentSettings, DbError> {
    Ok(torrents.settings())
}

#[tauri::command]
pub async fn update_torrent_settings_cmd(
    torrents: State<'_, crate::torrent::TorrentController>,
    settings: crate::torrent::TorrentSettings,
) -> Result<crate::torrent::TorrentSettings, DbError> {
    torrents.update_settings(settings).await
}

// ---------------------------------------------------------------------------
// Single-window native libmpv GPU underlay & MKV subtitle extraction
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn get_video_backend_capabilities_cmd(
    native_video: State<'_, crate::mpv::NativeVideoController>,
) -> crate::mpv::VideoBackendCapabilities {
    native_video.capabilities()
}

#[tauri::command]
pub fn native_video_mount_cmd(
    window: tauri::WebviewWindow,
    native_video: State<'_, crate::mpv::NativeVideoController>,
    rect: crate::mpv::surface::SurfaceRect,
) -> Result<crate::mpv::NativeVideoState, DbError> {
    native_video.mount(&window, rect)
}

#[tauri::command]
pub fn native_video_set_rect_cmd(
    window: tauri::WebviewWindow,
    native_video: State<'_, crate::mpv::NativeVideoController>,
    rect: crate::mpv::surface::SurfaceRect,
) -> Result<(), DbError> {
    native_video.set_rect(&window, rect)
}

#[tauri::command]
pub async fn native_video_load_cmd(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    media_server: State<'_, crate::media_stream_server::LocalMediaStreamServer>,
    torrents: State<'_, crate::torrent::TorrentController>,
    native_video: State<'_, crate::mpv::NativeVideoController>,
    unit_uid: String,
) -> Result<crate::mpv::NativeVideoLoadResult, DbError> {
    let mount_gen = native_video.current_mount_generation();
    let uid_lookup = unit_uid.clone();
    let unit = db
        .read(move |conn| crate::db::library::get_unit_by_uid(conn, &uid_lookup))
        .await?;
    let uri = unit.media_asset_uri.clone().unwrap_or_default();
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation("Unit has no bound video asset".into()));
    }
    if crate::media_server::is_media_server_uri(trimmed) {
        let stream_url = media_server.unit_stream_url(&unit_uid).await?;
        return native_video.load_source(&unit_uid, &stream_url, false, Some(mount_gen));
    }
    if crate::video::is_youtube_url(trimmed) {
        let resolved = crate::video::resolve_youtube_stream_url(trimmed).await?;
        let referer = crate::mpv::plugins::extract_youtube_video_id(trimmed)
            .map(|id| format!("https://www.youtube.com/watch?v={id}"));
        return native_video.load_source_with_referer(
            &unit_uid,
            &resolved,
            false,
            Some(mount_gen),
            referer.as_deref(),
        );
    }
    if let Ok(Some(path)) =
        crate::media_assets::resolve_unit_backing_file(&unit, media_store.inner())
    {
        if let Some((info_hash, file_index, _size)) = torrents.incomplete_stream_target(&path) {
            let torrent_uri = format!("kyaru-torrent://{info_hash}/{file_index}");
            return native_video.load_source(&unit_uid, &torrent_uri, true, Some(mount_gen));
        }
        return native_video.load_source(
            &unit_uid,
            &path.to_string_lossy(),
            false,
            Some(mount_gen),
        );
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return native_video.load_source(&unit_uid, trimmed, false, Some(mount_gen));
    }
    Err(DbError::Validation("Video file is not available locally".into()))
}

#[tauri::command]
pub fn native_video_command_cmd(
    native_video: State<'_, crate::mpv::NativeVideoController>,
    command: crate::mpv::NativeVideoCommand,
) -> Result<crate::mpv::NativeVideoState, DbError> {
    native_video.command(command)
}

#[tauri::command]
pub fn native_video_unmount_cmd(
    window: tauri::WebviewWindow,
    native_video: State<'_, crate::mpv::NativeVideoController>,
) -> Result<(), DbError> {
    native_video.unmount(&window)
}

#[tauri::command]
pub async fn extract_embedded_unit_subtitle_cmd(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    torrents: State<'_, crate::torrent::TorrentController>,
    unit_uid: String,
    track_index: usize,
) -> Result<crate::video::VideoSubtitleTrack, DbError> {
    let uid_lookup = unit_uid.clone();
    let unit = db
        .read(move |conn| crate::db::library::get_unit_by_uid(conn, &uid_lookup))
        .await?;
    let path = crate::media_assets::resolve_unit_backing_file(&unit, media_store.inner())?
        .ok_or_else(|| DbError::NotFound("No local video file bound for this unit".into()))?;
    if torrents.incomplete_stream_target(&path).is_some() {
        return Err(DbError::Validation(
            "Embedded subtitle extraction is deferred while the torrent is still downloading; live subtitle text is active until complete".into(),
        ));
    }
    let extracted = tokio::task::spawn_blocking(move || {
        crate::mpv::mkv::extract_mkv_subtitle_path(&path, track_index)
    })
    .await
    .map_err(|e| DbError::Validation(format!("Subtitle extraction task failed: {e}")))??;

    let label = extracted
        .info
        .title
        .clone()
        .or_else(|| extracted.info.language.clone())
        .unwrap_or_else(|| format!("Track {}", extracted.info.track_index + 1));

    Ok(crate::video::VideoSubtitleTrack {
        unit_uid,
        subtitle_asset_uri: None,
        file_name: Some(format!("{label}.{}", extracted.format)),
        format: Some(extracted.format),
        source: Some("embedded".into()),
        cues: extracted.cues,
    })
}

#[tauri::command]
pub fn capture_native_video_frame_cmd(
    native_video: State<'_, crate::mpv::NativeVideoController>,
    max_width: Option<u32>,
) -> Result<String, DbError> {
    native_video.capture_frame_webp(max_width)
}

// ---------------------------------------------------------------------------
// Watch subtitle annotations, cue media slicing & Update Last Card
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn annotate_subtitle_cues_cmd(
    db: State<'_, DbHandle>,
    req: crate::watch_mining::AnnotateSubtitleCuesRequest,
) -> Result<crate::watch_mining::AnnotateSubtitleCuesResponse, DbError> {
    crate::watch_mining::annotate_subtitle_cues(db.inner(), req).await
}

#[tauri::command]
pub async fn get_watch_mining_settings_cmd(
    db: State<'_, DbHandle>,
) -> Result<crate::watch_mining::WatchMiningSettings, DbError> {
    db.read(crate::watch_mining::WatchMiningSettings::load).await
}

#[tauri::command]
pub async fn update_watch_mining_settings_cmd(
    db: State<'_, DbHandle>,
    settings: crate::watch_mining::WatchMiningSettings,
) -> Result<crate::watch_mining::WatchMiningSettings, DbError> {
    let device_id = db.device_id().to_string();
    db.write(DbPriority::High, move |conn| settings.save(conn, &device_id))
        .await
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractCueAudioRequest {
    pub unit_uid: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub audio_stream_index: Option<usize>,
    pub format: Option<crate::watch_mining::CueAudioFormat>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureCueAvifRequest {
    pub unit_uid: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
}

#[tauri::command]
pub async fn extract_cue_audio_cmd(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    media_server: State<'_, crate::media_stream_server::LocalMediaStreamServer>,
    torrents: State<'_, crate::torrent::TorrentController>,
    req: ExtractCueAudioRequest,
) -> Result<crate::watch_mining::ExtractedCueMedia, DbError> {
    let uid_lookup = req.unit_uid.clone();
    let (unit, cfg) = db
        .read(move |conn| {
            Ok((
                crate::db::library::get_unit_by_uid(conn, &uid_lookup)?,
                crate::watch_mining::WatchMiningSettings::load(conn)?,
            ))
        })
        .await?;
    let fmt = req.format.unwrap_or(cfg.audio_format);
    let idx = req.audio_stream_index.unwrap_or(0);
    let start_seconds = req.start_seconds;
    let end_seconds = req.end_seconds;

    if let Some(uri) = unit.media_asset_uri.as_deref() {
        if crate::media_server::is_media_server_uri(uri) {
            let stream_url = media_server.unit_stream_url(&req.unit_uid).await?;
            return tokio::task::spawn_blocking(move || {
                crate::watch_mining::extract_cue_audio_clip_from_source(
                    &stream_url,
                    start_seconds,
                    end_seconds,
                    idx,
                    fmt,
                )
            })
            .await
            .map_err(|e| DbError::Validation(format!("Audio clip task failed: {e}")))?;
        }
    }

    let path = crate::media_assets::resolve_unit_backing_file(&unit, media_store.inner())?
        .ok_or_else(|| DbError::NotFound("No local video file bound for this unit".into()))?;
    if torrents.incomplete_stream_target(&path).is_some() {
        return Err(DbError::Validation(
            "Audio slicing is unavailable while the torrent is still downloading".into(),
        ));
    }
    tokio::task::spawn_blocking(move || {
        crate::watch_mining::extract_cue_audio_clip(&path, start_seconds, end_seconds, idx, fmt)
    })
    .await
    .map_err(|e| DbError::Validation(format!("Audio clip task failed: {e}")))?
}

#[tauri::command]
pub async fn capture_cue_avif_cmd(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    media_server: State<'_, crate::media_stream_server::LocalMediaStreamServer>,
    torrents: State<'_, crate::torrent::TorrentController>,
    req: CaptureCueAvifRequest,
) -> Result<crate::watch_mining::ExtractedCueMedia, DbError> {
    let uid_lookup = req.unit_uid.clone();
    let (unit, cfg) = db
        .read(move |conn| {
            Ok((
                crate::db::library::get_unit_by_uid(conn, &uid_lookup)?,
                crate::watch_mining::WatchMiningSettings::load(conn)?,
            ))
        })
        .await?;
    let start_seconds = req.start_seconds;
    let end_seconds = req.end_seconds;

    if let Some(uri) = unit.media_asset_uri.as_deref() {
        if crate::media_server::is_media_server_uri(uri) {
            let stream_url = media_server.unit_stream_url(&req.unit_uid).await?;
            return tokio::task::spawn_blocking(move || {
                crate::watch_mining::extract_animated_avif_clip_from_source(
                    &stream_url,
                    start_seconds,
                    end_seconds,
                    &cfg,
                )
            })
            .await
            .map_err(|e| DbError::Validation(format!("Animated AVIF task failed: {e}")))?;
        }
    }

    let path = crate::media_assets::resolve_unit_backing_file(&unit, media_store.inner())?
        .ok_or_else(|| DbError::NotFound("No local video file bound for this unit".into()))?;
    if torrents.incomplete_stream_target(&path).is_some() {
        return Err(DbError::Validation(
            "Animated AVIF capture is unavailable while the torrent is still downloading".into(),
        ));
    }
    tokio::task::spawn_blocking(move || {
        crate::watch_mining::extract_animated_avif_clip(&path, start_seconds, end_seconds, &cfg)
    })
    .await
    .map_err(|e| DbError::Validation(format!("Animated AVIF task failed: {e}")))?
}

#[tauri::command]
pub async fn update_last_anki_card_cmd(
    db: State<'_, DbHandle>,
    telemetry: State<'_, TelemetryRuntime>,
    input: crate::dictionary::UpdateLastAnkiCardInput,
) -> Result<crate::dictionary::UpdateLastAnkiCardResult, DbError> {
    crate::dictionary::update_last_anki_card(db.inner(), telemetry.inner(), input).await
}

#[tauri::command]
pub async fn browse_anki_note_cmd(
    db: State<'_, DbHandle>,
    note_id: i64,
) -> Result<(), DbError> {
    crate::dictionary::browse_anki_note(db.inner(), note_id).await
}

#[tauri::command]
pub async fn get_embedded_hachidori_status_cmd(
    db: State<'_, DbHandle>,
    hachidori: State<'_, crate::hachidori::HachidoriHostController>,
) -> Result<crate::hachidori::EmbeddedHachidoriStatus, DbError> {
    let port = db
        .read(crate::dictionary::DictionaryConfig::load)
        .await?
        .embedded_port;
    Ok(hachidori.status(port, false))
}

#[tauri::command]
pub async fn install_embedded_hachidori_cmd(
    db: State<'_, DbHandle>,
    hachidori: State<'_, crate::hachidori::HachidoriHostController>,
) -> Result<crate::hachidori::EmbeddedHachidoriStatus, DbError> {
    crate::hachidori::install_from_official_release(hachidori.root_dir()).await?;
    let port = db
        .read(crate::dictionary::DictionaryConfig::load)
        .await?
        .embedded_port;
    hachidori.start_or_restart(port).await;
    Ok(hachidori.status(port, false))
}

#[tauri::command]
pub async fn import_embedded_hachidori_zip_cmd(
    db: State<'_, DbHandle>,
    hachidori: State<'_, crate::hachidori::HachidoriHostController>,
    file_name: String,
    bytes: Vec<u8>,
) -> Result<crate::hachidori::EmbeddedHachidoriStatus, DbError> {
    let _ = file_name;
    crate::hachidori::install_from_zip_bytes(hachidori.root_dir(), &bytes).await?;
    let port = db
        .read(crate::dictionary::DictionaryConfig::load)
        .await?
        .embedded_port;
    hachidori.start_or_restart(port).await;
    Ok(hachidori.status(port, false))
}

#[tauri::command]
pub async fn uninstall_embedded_hachidori_cmd(
    db: State<'_, DbHandle>,
    hachidori: State<'_, crate::hachidori::HachidoriHostController>,
) -> Result<crate::hachidori::EmbeddedHachidoriStatus, DbError> {
    hachidori.stop().await;
    crate::hachidori::uninstall_extension(hachidori.root_dir())?;
    let port = db
        .read(crate::dictionary::DictionaryConfig::load)
        .await?
        .embedded_port;
    Ok(hachidori.status(port, false))
}

#[tauri::command]
pub async fn get_hoshi_android_config_cmd(
    db: State<'_, DbHandle>,
) -> Result<crate::hoshi_android::HoshiAndroidConfig, DbError> {
    crate::hoshi_android::get_config(db.inner()).await
}

#[tauri::command]
pub async fn update_hoshi_android_config_cmd(
    db: State<'_, DbHandle>,
    update: crate::hoshi_android::HoshiAndroidConfigUpdate,
) -> Result<crate::hoshi_android::HoshiAndroidConfig, DbError> {
    crate::hoshi_android::update_config(db.inner(), update).await
}

#[tauri::command]
pub async fn preview_hoshi_android_sync_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    sync: State<'_, crate::sync::SyncController>,
    mut request: crate::hoshi_android::HoshiAndroidRunRequest,
) -> Result<crate::hoshi_android::HoshiAndroidSyncReport, DbError> {
    request.dry_run = true;
    crate::hoshi_android::run_configured_sync(
        db.inner(),
        media_assets.inner(),
        epub_cache.inner(),
        sync.inner(),
        request,
    )
    .await
}

#[tauri::command]
pub async fn run_hoshi_android_sync_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    sync: State<'_, crate::sync::SyncController>,
    mut request: crate::hoshi_android::HoshiAndroidRunRequest,
) -> Result<crate::hoshi_android::HoshiAndroidSyncReport, DbError> {
    request.dry_run = false;
    crate::hoshi_android::run_configured_sync(
        db.inner(),
        media_assets.inner(),
        epub_cache.inner(),
        sync.inner(),
        request,
    )
    .await
}

#[tauri::command]
pub async fn import_hoshi_android_archive_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    epub_cache: State<'_, crate::epub::EpubCache>,
    input: crate::hoshi_android::ImportHoshiArchiveInput,
) -> Result<crate::hoshi_android::HoshiAndroidSyncReport, DbError> {
    crate::hoshi_android::import_hoshi_android_archive(
        db.inner(),
        media_assets.inner(),
        epub_cache.inner(),
        input,
    )
    .await
}

#[tauri::command]
pub async fn export_hoshi_android_archive_cmd(
    db: State<'_, DbHandle>,
    input: crate::hoshi_android::ExportHoshiArchiveInput,
) -> Result<crate::hoshi_android::ExportHoshiArchiveResult, DbError> {
    crate::hoshi_android::export_hoshi_android_archive(db.inner(), input).await
}

#[tauri::command]
pub async fn inspect_webnovel_url_cmd(
    webnovels: State<'_, crate::webnovel::WebnovelController>,
    url: String,
) -> Result<crate::webnovel::WebnovelInspectResult, DbError> {
    webnovels.inspect_url(&url).await
}

#[tauri::command]
pub async fn download_webnovel_cmd(
    webnovels: State<'_, crate::webnovel::WebnovelController>,
    request: crate::webnovel::WebnovelDownloadRequest,
) -> Result<crate::webnovel::WebnovelDownloadResult, DbError> {
    webnovels.download_and_import(request).await
}

#[tauri::command]
pub async fn check_webnovel_updates_cmd(
    webnovels: State<'_, crate::webnovel::WebnovelController>,
    work_uid: String,
) -> Result<crate::webnovel::WebnovelCheckUpdateResult, DbError> {
    webnovels.check_for_updates(&work_uid).await
}

#[tauri::command]
pub async fn update_webnovel_cmd(
    webnovels: State<'_, crate::webnovel::WebnovelController>,
    request: crate::webnovel::WebnovelUpdateRequest,
) -> Result<crate::webnovel::WebnovelDownloadResult, DbError> {
    webnovels.update_work(request).await
}

#[tauri::command]
pub fn cancel_webnovel_job_cmd(
    webnovels: State<'_, crate::webnovel::WebnovelController>,
    job_id: String,
) -> bool {
    webnovels.cancel_job(&job_id)
}

// ---------------------------------------------------------------------------
// Self-Hosted Media Servers (Jellyfin & Plex)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn list_media_servers_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
) -> Result<Vec<crate::media_server::MediaServerSummary>, DbError> {
    media_servers.list_servers().await
}

#[tauri::command]
pub async fn save_media_server_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    sync: State<'_, crate::sync::SyncController>,
    input: crate::media_server::SaveMediaServerInput,
) -> Result<crate::media_server::MediaServerSummary, DbError> {
    let res = media_servers.save_server(input).await?;
    sync.mark_dirty_if_opt_in(true, false).await;
    Ok(res)
}

#[tauri::command]
pub async fn delete_media_server_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    sync: State<'_, crate::sync::SyncController>,
    server_uid: String,
) -> Result<(), DbError> {
    media_servers.delete_server(&server_uid).await?;
    sync.mark_dirty_if_opt_in(true, false).await;
    Ok(())
}

#[tauri::command]
pub async fn test_media_server_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    server_uid: String,
) -> Result<crate::media_server::MediaServerTestResult, DbError> {
    media_servers.test_server(&server_uid).await
}

#[tauri::command]
pub async fn sign_in_jellyfin_server_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    sync: State<'_, crate::sync::SyncController>,
    input: crate::media_server::JellyfinSignInInput,
) -> Result<crate::media_server::MediaServerSummary, DbError> {
    let res = media_servers.sign_in_jellyfin(input).await?;
    sync.mark_dirty_if_opt_in(true, false).await;
    Ok(res)
}

#[tauri::command]
pub async fn list_jellyfin_users_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    input: crate::media_server::ListJellyfinUsersInput,
) -> Result<Vec<crate::media_server::JellyfinUserOption>, DbError> {
    media_servers.list_jellyfin_users(input).await
}

#[tauri::command]
pub async fn start_plex_pin_auth_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
) -> Result<crate::media_server::PlexPinStartResult, DbError> {
    media_servers.start_plex_pin().await
}

#[tauri::command]
pub async fn poll_plex_pin_auth_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    pin_id: u64,
) -> Result<crate::media_server::PlexPinPollResult, DbError> {
    media_servers.poll_plex_pin(pin_id).await
}

#[tauri::command]
pub async fn complete_plex_pin_server_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    sync: State<'_, crate::sync::SyncController>,
    input: crate::media_server::CompletePlexPinServerInput,
) -> Result<crate::media_server::MediaServerSummary, DbError> {
    let res = media_servers.complete_plex_pin_server(input).await?;
    sync.mark_dirty_if_opt_in(true, false).await;
    Ok(res)
}

#[tauri::command]
pub async fn list_media_server_libraries_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    server_uid: String,
) -> Result<Vec<crate::media_server::MediaServerLibrary>, DbError> {
    media_servers.list_libraries(&server_uid).await
}

#[tauri::command]
pub async fn list_media_server_series_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    server_uid: String,
    library_id: String,
    search_query: Option<String>,
) -> Result<Vec<crate::media_server::MediaServerSeries>, DbError> {
    media_servers
        .list_series(&server_uid, &library_id, search_query.as_deref())
        .await
}

#[tauri::command]
pub async fn get_media_server_series_detail_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    server_uid: String,
    series_id: String,
) -> Result<crate::media_server::MediaServerSeriesDetail, DbError> {
    media_servers.get_series_detail(&server_uid, &series_id).await
}

#[tauri::command]
pub async fn get_media_server_poster_url_cmd(
    media_server: State<'_, crate::media_stream_server::LocalMediaStreamServer>,
    server_uid: String,
    item_id: String,
) -> Result<String, DbError> {
    media_server.poster_url(&server_uid, &item_id).await
}

#[tauri::command]
pub async fn import_media_server_series_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    input: crate::media_server::ImportMediaServerSeriesInput,
) -> Result<crate::media_server::ImportMediaServerSeriesResult, DbError> {
    media_servers.import_series(input).await
}

#[tauri::command]
pub async fn refresh_media_server_work_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    work_uid: String,
) -> Result<crate::media_server::RefreshMediaServerWorkResult, DbError> {
    media_servers.refresh_work_episodes(&work_uid).await
}

#[tauri::command]
pub async fn prepare_media_server_playback_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    unit_uid: String,
) -> Result<crate::media_server::MediaServerPlaybackContext, DbError> {
    media_servers.prepare_episode_playback(&unit_uid).await
}

#[tauri::command]
pub async fn fetch_media_server_subtitle_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    input: crate::media_server::FetchMediaServerSubtitleInput,
) -> Result<crate::video::VideoSubtitleTrack, DbError> {
    media_servers.fetch_and_attach_subtitle_track(input).await
}

#[tauri::command]
pub async fn report_media_server_progress_cmd(
    media_servers: State<'_, crate::media_server::MediaServerController>,
    input: crate::media_server::ReportMediaServerProgressInput,
) -> Result<(), DbError> {
    media_servers.report_playback_progress(input).await
}

// ---------------------------------------------------------------------------
// Jimaku Japanese Subtitle Search & User API Key Config
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_jimaku_config_cmd(
    db: State<'_, DbHandle>,
) -> Result<crate::jimaku::JimakuConfigSummary, DbError> {
    crate::jimaku::get_config(db.inner()).await
}

#[tauri::command]
pub async fn save_jimaku_config_cmd(
    db: State<'_, DbHandle>,
    sync: State<'_, crate::sync::SyncController>,
    input: crate::jimaku::SaveJimakuConfigInput,
) -> Result<crate::jimaku::JimakuConfigSummary, DbError> {
    let res = crate::jimaku::save_config(db.inner(), input).await?;
    sync.mark_dirty_if_opt_in(false, true).await;
    Ok(res)
}

#[tauri::command]
pub async fn test_jimaku_connection_cmd(
    db: State<'_, DbHandle>,
    input: Option<crate::jimaku::TestJimakuConnectionInput>,
) -> Result<crate::jimaku::JimakuTestResult, DbError> {
    let override_key = input.and_then(|i| i.api_key);
    crate::jimaku::test_connection(db.inner(), override_key).await
}

#[tauri::command]
pub async fn search_jimaku_entries_cmd(
    db: State<'_, DbHandle>,
    input: crate::jimaku::JimakuSearchInput,
) -> Result<Vec<crate::jimaku::JimakuEntry>, DbError> {
    crate::jimaku::search_entries(db.inner(), input).await
}

#[tauri::command]
pub async fn list_jimaku_entry_files_cmd(
    db: State<'_, DbHandle>,
    entry_id: u64,
    episode: Option<u32>,
    name_filter: Option<String>,
) -> Result<Vec<crate::jimaku::JimakuFile>, DbError> {
    crate::jimaku::list_entry_files(db.inner(), entry_id, episode, name_filter.as_deref()).await
}

#[tauri::command]
pub async fn inspect_jimaku_archive_cmd(
    input: crate::jimaku::JimakuInspectArchiveInput,
) -> Result<crate::jimaku::JimakuArchivePreview, DbError> {
    crate::jimaku::inspect_archive_file(input).await
}

#[tauri::command]
pub async fn download_jimaku_subtitle_cmd(
    db: State<'_, DbHandle>,
    media_store: State<'_, crate::media_assets::MediaAssetStore>,
    input: crate::jimaku::JimakuDownloadSubtitleInput,
) -> Result<crate::video::VideoSubtitleTrack, DbError> {
    crate::jimaku::download_and_attach_subtitle(db.inner(), media_store.inner(), input).await
}

// ---------------------------------------------------------------------------
// Embedded libmpv Plugins, Scripts & script-opts
// ---------------------------------------------------------------------------

async fn sync_mpv_plugin_plan(
    db: &DbHandle,
    sync: &crate::sync::SyncController,
    native_video: &crate::mpv::NativeVideoController,
) {
    if let Ok(cfg) = crate::mpv::plugins::get_config(db).await {
        let plan = crate::mpv::plugins::build_runtime_plan_from_config(sync.app_data_dir(), &cfg);
        native_video.set_plugin_plan(plan);
    }
}

#[tauri::command]
pub async fn get_mpv_plugins_overview_cmd(
    db: State<'_, DbHandle>,
    sync: State<'_, crate::sync::SyncController>,
) -> Result<crate::mpv::plugins::MpvPluginsOverview, DbError> {
    crate::mpv::plugins::get_overview(db.inner(), sync.app_data_dir()).await
}

#[tauri::command]
pub async fn update_mpv_plugins_config_cmd(
    db: State<'_, DbHandle>,
    sync: State<'_, crate::sync::SyncController>,
    native_video: State<'_, crate::mpv::NativeVideoController>,
    input: crate::mpv::plugins::UpdateMpvPluginsConfigInput,
) -> Result<crate::mpv::plugins::MpvPluginsOverview, DbError> {
    let _ = crate::mpv::plugins::update_config(db.inner(), input).await?;
    sync_mpv_plugin_plan(db.inner(), sync.inner(), native_video.inner()).await;
    crate::mpv::plugins::get_overview(db.inner(), sync.app_data_dir()).await
}

#[tauri::command]
pub async fn install_mpv_plugin_cmd(
    db: State<'_, DbHandle>,
    sync: State<'_, crate::sync::SyncController>,
    native_video: State<'_, crate::mpv::NativeVideoController>,
    plugin_id: String,
) -> Result<crate::mpv::plugins::MpvPluginsOverview, DbError> {
    let overview =
        crate::mpv::plugins::install_curated_plugin(db.inner(), sync.app_data_dir(), &plugin_id)
            .await?;
    sync_mpv_plugin_plan(db.inner(), sync.inner(), native_video.inner()).await;
    Ok(overview)
}

#[tauri::command]
pub async fn set_mpv_plugin_enabled_cmd(
    db: State<'_, DbHandle>,
    sync: State<'_, crate::sync::SyncController>,
    native_video: State<'_, crate::mpv::NativeVideoController>,
    plugin_id: String,
    enabled: bool,
) -> Result<crate::mpv::plugins::MpvPluginsOverview, DbError> {
    let _ = crate::mpv::plugins::set_plugin_enabled(db.inner(), &plugin_id, enabled).await?;
    sync_mpv_plugin_plan(db.inner(), sync.inner(), native_video.inner()).await;
    crate::mpv::plugins::get_overview(db.inner(), sync.app_data_dir()).await
}

#[tauri::command]
pub async fn uninstall_mpv_plugin_cmd(
    db: State<'_, DbHandle>,
    sync: State<'_, crate::sync::SyncController>,
    native_video: State<'_, crate::mpv::NativeVideoController>,
    plugin_id: String,
) -> Result<crate::mpv::plugins::MpvPluginsOverview, DbError> {
    let overview =
        crate::mpv::plugins::uninstall_plugin(db.inner(), sync.app_data_dir(), &plugin_id).await?;
    sync_mpv_plugin_plan(db.inner(), sync.inner(), native_video.inner()).await;
    Ok(overview)
}

#[tauri::command]
pub async fn get_mpv_script_opt_cmd(
    sync: State<'_, crate::sync::SyncController>,
    name: String,
) -> Result<crate::mpv::plugins::MpvScriptOptFile, DbError> {
    crate::mpv::plugins::read_script_opt(sync.app_data_dir(), &name)
}

#[tauri::command]
pub async fn save_mpv_script_opt_cmd(
    db: State<'_, DbHandle>,
    sync: State<'_, crate::sync::SyncController>,
    native_video: State<'_, crate::mpv::NativeVideoController>,
    input: crate::mpv::plugins::SaveMpvScriptOptInput,
) -> Result<crate::mpv::plugins::MpvScriptOptFile, DbError> {
    let saved = crate::mpv::plugins::save_script_opt(sync.app_data_dir(), input)?;
    sync_mpv_plugin_plan(db.inner(), sync.inner(), native_video.inner()).await;
    Ok(saved)
}

pub(crate) fn validate_external_browser_url(raw: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation("URL cannot be empty".to_string()));
    }
    if trimmed.len() > 4096 {
        return Err(DbError::Validation("URL is too long".to_string()));
    }
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(DbError::Validation(
            "URL contains invalid control characters".to_string(),
        ));
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|e| DbError::Validation(format!("Invalid URL: {e}")))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(DbError::Validation(format!(
                "Unsupported URL scheme '{other}'; only http and https are allowed"
            )));
        }
    }
    if parsed.host_str().is_none() {
        return Err(DbError::Validation(
            "URL must include a valid host".to_string(),
        ));
    }
    Ok(parsed.to_string())
}

#[cfg(target_os = "linux")]
fn configure_linux_browser_env(cmd: &mut std::process::Command) {
    // When running inside an AppImage, strip AppImage-injected library/GTK paths so
    // the user's system browser (Firefox, Brave, Chromium, Zen, etc.) launches cleanly.
    if std::env::var_os("APPIMAGE").is_some() {
        if let Some(orig) = std::env::var_os("APPIMAGE_ORIG_LD_LIBRARY_PATH") {
            cmd.env("LD_LIBRARY_PATH", orig);
        } else {
            cmd.env_remove("LD_LIBRARY_PATH");
        }
        cmd.env_remove("LD_PRELOAD");
        cmd.env_remove("GTK_PATH");
    }
}

#[cfg(target_os = "linux")]
fn try_spawn_launcher(program: &str, args: &[&str]) -> bool {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_linux_browser_env(&mut cmd);

    let Ok(mut child) = cmd.spawn() else {
        return false;
    };

    // Wait briefly for immediate launcher failures (e.g. xdg-open exiting with code 3/4)
    // without blocking if the launcher keeps the browser process attached.
    let deadline = Instant::now() + Duration::from_millis(200);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return true,
        }
    }
}

pub(crate) fn open_external_url_in_os_browser(raw_url: &str) -> Result<(), DbError> {
    let url = validate_external_browser_url(raw_url)?;

    #[cfg(target_os = "linux")]
    {
        if try_spawn_launcher("xdg-open", &[&url])
            || try_spawn_launcher("gio", &["open", &url])
            || try_spawn_launcher("kde-open5", &[&url])
            || try_spawn_launcher("kde-open", &[&url])
        {
            return Ok(());
        }
        if let Ok(browser_env) = std::env::var("BROWSER") {
            for candidate in browser_env.split(':').map(str::trim).filter(|s| !s.is_empty()) {
                let mut parts = candidate.split_whitespace();
                if let Some(bin) = parts.next() {
                    let mut args: Vec<&str> = parts.collect();
                    args.push(&url);
                    if try_spawn_launcher(bin, &args) {
                        return Ok(());
                    }
                }
            }
        }
        Err(DbError::Io(std::io::Error::other(
            "Could not launch the system browser (tried xdg-open, gio open, kde-open, and $BROWSER).",
        )))
    }

    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};
        Command::new("open")
            .arg(&url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| DbError::Io(std::io::Error::other(format!("Failed to launch browser via open: {e}"))))?;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        use std::process::{Command, Stdio};
        // Use rundll32 url.dll,FileProtocolHandler so '&' query parameters in OAuth URLs
        // are never interpreted as cmd.exe command separators.
        Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", &url])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| DbError::Io(std::io::Error::other(format!("Failed to launch system browser: {e}"))))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = url;
        Err(DbError::Io(std::io::Error::other(
            "Opening external URLs is not supported on this platform",
        )))
    }
}

pub(crate) fn open_external_url_with_app(
    app: Option<&tauri::AppHandle>,
    raw_url: &str,
) -> Result<(), DbError> {
    let url = validate_external_browser_url(raw_url)?;

    #[cfg(target_os = "android")]
    {
        let handle = app.ok_or_else(|| {
            DbError::Io(std::io::Error::other(
                "AppHandle is unavailable to launch external browser on Android",
            ))
        })?;
        tauri_plugin_opener::OpenerExt::opener(handle)
            .open_url(url, None::<&str>)
            .map_err(|e| {
                DbError::Io(std::io::Error::other(format!(
                    "Failed to launch Android browser via opener: {e}"
                )))
            })?;
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        open_external_url_in_os_browser(&url)
    }
}

#[tauri::command]
pub async fn open_external_url(app: tauri::AppHandle, url: String) -> Result<(), DbError> {
    #[cfg(target_os = "android")]
    {
        open_external_url_with_app(Some(&app), &url)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        tokio::task::spawn_blocking(move || open_external_url_in_os_browser(&url))
            .await
            .map_err(|e| {
                DbError::Io(std::io::Error::other(format!(
                    "Browser launch task failed: {e}"
                )))
            })?
    }
}

// ---------------------------------------------------------------------------
// Kyaru Connect (Direct TLS Peer-to-Peer Sync, Streaming & Remote Dictionary)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_connect_status_cmd(
    connect: State<'_, crate::connect::ConnectController>,
) -> Result<crate::connect::ConnectStatus, DbError> {
    Ok(connect.get_status().await)
}

#[tauri::command]
pub async fn update_connect_config_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    input: crate::connect::ConnectConfigUpdate,
) -> Result<crate::connect::ConnectStatus, DbError> {
    connect.update_config(input).await
}

#[tauri::command]
pub async fn create_connect_pairing_ticket_cmd(
    connect: State<'_, crate::connect::ConnectController>,
) -> Result<crate::connect::PairingTicketInfo, DbError> {
    connect.create_pairing_ticket().await
}

#[tauri::command]
pub async fn respond_connect_pairing_request_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    input: crate::connect::ConnectApprovePairingInput,
) -> Result<crate::connect::PendingPairingRequest, DbError> {
    connect.respond_pairing_request(input).await
}

#[tauri::command]
pub async fn revoke_connect_client_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    device_id: String,
) -> Result<crate::connect::ConnectStatus, DbError> {
    connect.revoke_client(&device_id).await
}

#[tauri::command]
pub async fn regenerate_connect_host_cert_cmd(
    connect: State<'_, crate::connect::ConnectController>,
) -> Result<crate::connect::ConnectStatus, DbError> {
    connect.regenerate_host_cert().await
}

#[tauri::command]
pub async fn discover_connect_lan_hosts_cmd(
    connect: State<'_, crate::connect::ConnectController>,
) -> Result<Vec<crate::connect::DiscoveredLanHost>, DbError> {
    connect.discover_lan_hosts().await
}

#[tauri::command]
pub async fn pair_connect_with_uri_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    input: crate::connect::ConnectPairingUriInput,
) -> Result<crate::connect::PairedHostSummary, DbError> {
    connect.pair_with_uri(input).await
}

#[tauri::command]
pub async fn request_connect_pairing_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    input: crate::connect::ConnectPairRequestInput,
) -> Result<crate::connect::ConnectPairRequestResult, DbError> {
    connect.request_pairing(input).await
}

#[tauri::command]
pub async fn poll_connect_pairing_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    host_url: String,
    request_id: String,
) -> Result<crate::connect::ConnectPairRequestResult, DbError> {
    connect.poll_pairing(&host_url, &request_id).await
}

#[tauri::command]
pub async fn complete_connect_pin_pairing_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    input: crate::connect::ConnectCompletePinInput,
) -> Result<crate::connect::PairedHostSummary, DbError> {
    connect.complete_pin_pairing(input).await
}

#[tauri::command]
pub async fn switch_connect_host_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    host_id: Option<String>,
) -> Result<crate::connect::ConnectStatus, DbError> {
    connect.switch_host(host_id).await
}

#[tauri::command]
pub async fn remove_connect_host_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    host_id: String,
) -> Result<crate::connect::ConnectStatus, DbError> {
    connect.remove_host(&host_id).await
}

#[tauri::command]
pub async fn run_connect_sync_now_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    reason: Option<String>,
) -> Result<crate::sync::SyncRunResult, String> {
    connect
        .run_sync_now(reason)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn refresh_connect_watch_shelf_cmd(
    connect: State<'_, crate::connect::ConnectController>,
) -> Result<Vec<crate::video::WatchShelfWork>, DbError> {
    connect.refresh_watch_shelf(false).await
}

#[tauri::command]
pub async fn download_connect_video_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    unit_uid: String,
) -> Result<crate::connect::DownloadConnectVideoResult, DbError> {
    connect.download_connect_video(&unit_uid).await
}

#[tauri::command]
pub async fn lookup_connect_host_dictionary_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    text: String,
    scan_length: Option<usize>,
) -> Result<crate::dictionary::DictionaryLookupResponse, DbError> {
    connect.lookup_host_dictionary(&text, scan_length).await
}

#[tauri::command]
pub async fn respond_connect_dictionary_lookup_cmd(
    connect: State<'_, crate::connect::ConnectController>,
    input: crate::connect::ConnectDictLookupResponseInput,
) -> Result<crate::connect::ConnectAck, DbError> {
    connect.respond_dictionary_lookup(input)?;
    Ok(crate::connect::ConnectAck { ok: true })
}

#[cfg(test)]
mod external_url_tests {
    use super::validate_external_browser_url;

    #[test]
    fn validates_http_and_https_external_urls_and_rejects_unsafe_schemes() {
        assert_eq!(
            validate_external_browser_url("https://jimaku.cc/account").unwrap(),
            "https://jimaku.cc/account"
        );
        assert_eq!(
            validate_external_browser_url("  https://app.plex.tv/auth#?clientID=1&code=KYRU  ")
                .unwrap(),
            "https://app.plex.tv/auth#?clientID=1&code=KYRU"
        );
        assert!(validate_external_browser_url("http://127.0.0.1:8096").is_ok());

        assert!(validate_external_browser_url("").is_err());
        assert!(validate_external_browser_url("file:///etc/passwd").is_err());
        assert!(validate_external_browser_url("javascript:alert(1)").is_err());
        assert!(validate_external_browser_url("data:text/html,hi").is_err());
        assert!(validate_external_browser_url("https://jimaku.cc/\nfoo").is_err());
        assert!(validate_external_browser_url("--exec=bad").is_err());
    }
}

