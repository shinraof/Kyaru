use std::collections::HashMap;

use serde::Serialize;
use tauri::State;

use crate::covers::CoverStore;
use crate::db::library;
use crate::db::models::{
    ApplyMetadataImportInput, CreateTagInput, CreateWorkInput, LibrarySnapshot,
    LibrarySnapshotRequest, Tag, Unit, UpdateWorkInput, UpsertUnitInput, WorkDetail,
};
use crate::db::{DbError, DbHandle, DbPriority};
use crate::http_server::{HttpServerController, HttpServerStatus};
use crate::remote_fetch::{self, FetchError, FetchMethod, MAX_BINARY_BYTES};
use crate::telemetry::config::{load_telemetry_config, save_telemetry_config, TelemetryConfig};
use crate::telemetry::queries::{
    delete_session, get_dashboard_range, get_dashboard_snapshot, get_work_telemetry,
    log_manual_session, DashboardFilterRequest, DashboardRangeRequest, DashboardRangeResponse,
    DashboardSnapshot, ManualSessionInput, SessionSummary, WorkTelemetrySummary,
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
pub async fn get_work_telemetry_cmd(
    db: State<'_, DbHandle>,
    work_uid: String,
) -> Result<WorkTelemetrySummary, DbError> {
    db.read(move |conn| get_work_telemetry(conn, &work_uid)).await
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
    input: TelemetryConfig,
) -> Result<TelemetryConfigResponse, DbError> {
    let device_id = db.device_id().to_string();
    let config = db
        .write(DbPriority::Normal, move |conn| {
            save_telemetry_config(conn, &device_id, &input)
        })
        .await?;
    telemetry.reset_cache();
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
    db.read(move |conn| crate::nlp::get_linguistics_snapshot(conn, &query))
        .await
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
    db.read(move |conn| crate::nlp::get_comprehension_summary(conn, &query))
        .await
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
    zip_base64: String,
) -> Result<crate::backup::FullBackupRestoreResult, String> {
    sync.restore_full_backup_base64(&zip_base64)
        .await
        .map_err(|e| e.to_string())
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
pub async fn get_sync_conflicts_cmd(
    sync: State<'_, crate::sync::SyncController>,
) -> Result<Vec<crate::sync::SyncConflict>, String> {
    sync.get_conflicts().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn resolve_sync_conflict_cmd(
    sync: State<'_, crate::sync::SyncController>,
    req: crate::sync::SyncConflictResolveRequest,
) -> Result<crate::sync::SyncRunResult, String> {
    sync.resolve_conflict(req).await.map_err(|e| e.to_string())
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
    unit_uid: String,
) -> Result<crate::media_assets::MediaAssetInfo, DbError> {
    let store = media_assets.inner().clone();
    db.read(move |conn| crate::media_assets::inspect_unit_asset(conn, &store, &unit_uid))
        .await
}

#[tauri::command]
pub async fn bind_unit_local_media_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    unit_uid: String,
    local_path: String,
) -> Result<crate::media_assets::MediaAssetInfo, DbError> {
    crate::media_assets::bind_unit_local_path(db.inner(), media_assets.inner(), &unit_uid, &local_path)
        .await
}

#[tauri::command]
pub async fn bind_unit_stream_media_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    unit_uid: String,
    stream_url: String,
) -> Result<crate::media_assets::MediaAssetInfo, DbError> {
    crate::media_assets::bind_unit_stream_url(
        db.inner(),
        media_assets.inner(),
        &unit_uid,
        &stream_url,
    )
    .await
}

#[tauri::command]
pub async fn upload_unit_media_bytes_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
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
    unit_uid: String,
) -> Result<Unit, DbError> {
    crate::media_assets::unbind_unit_media_asset(db.inner(), media_assets.inner(), &unit_uid).await
}

#[tauri::command]
pub async fn relink_work_media_folder_cmd(
    db: State<'_, DbHandle>,
    media_assets: State<'_, crate::media_assets::MediaAssetStore>,
    work_uid: String,
    folder_path: String,
) -> Result<crate::media_assets::RelinkWorkAssetsResult, DbError> {
    crate::media_assets::relink_work_assets_in_folder(
        db.inner(),
        media_assets.inner(),
        &work_uid,
        &folder_path,
    )
    .await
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

