pub mod anki;
pub mod backup;
pub mod commands;
pub mod covers;
pub mod csv_import;
pub mod db;
pub mod goals;
pub mod http_server;
pub mod kechimochi_api;
pub mod nlp;
pub mod remote_fetch;
pub mod sync;
pub mod telemetry;
pub mod theme;
pub mod web_api;

use tauri::{Emitter, Manager};

use crate::covers::CoverStore;
use crate::db::DbHandle;
use crate::http_server::HttpServerController;
use crate::telemetry::config::load_telemetry_config;
use crate::telemetry::rollups::rebuild_stale_rollups;
use crate::telemetry::TelemetryRuntime;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            let db_path = app_data_dir.join("kyaru.db");
            let db = DbHandle::open(&db_path).map_err(|e| std::io::Error::other(e.to_string()))?;
            let covers = CoverStore::new(app_data_dir.join("covers"))
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            let telemetry = TelemetryRuntime::new(db.clone());
            let sync = crate::sync::SyncController::new(
                app_data_dir.clone(),
                db.clone(),
                covers.clone(),
                telemetry.clone(),
            );
            let _ = tauri::async_runtime::block_on(sync.recover_on_startup());
            let http_server = HttpServerController::new(
                db.clone(),
                covers.clone(),
                telemetry.clone(),
                sync.clone(),
            );

            let app_handle = app.handle().clone();
            let mut rx = telemetry.subscribe();
            tauri::async_runtime::spawn(async move {
                while let Ok(snap) = rx.recv().await {
                    let _ = app_handle.emit("kyaru://live-stats", &snap);
                }
            });

            let db_boot = db.clone();
            let http_boot = http_server.clone();
            let sync_boot = sync.clone();
            let nlp_boot = telemetry.nlp_worker().cloned();
            tauri::async_runtime::spawn(async move {
                crate::anki::spawn_anki_background_sync(db_boot.clone());
                sync_boot.spawn_auto_sync();
                let _ = rebuild_stale_rollups(&db_boot).await;
                if let Some(worker) = nlp_boot {
                    let _ = worker.backfill_untokenized(500).await;
                }
                if let Ok(cfg) = db_boot.read(load_telemetry_config).await {
                    if cfg.http_api_enabled {
                        http_boot.apply_config(&cfg).await;
                    }
                }
            });

            app.manage(db);
            app.manage(covers);
            app.manage(telemetry);
            app.manage(sync);
            app.manage(http_server);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_library_snapshot,
            commands::get_work_detail,
            commands::create_work,
            commands::update_work,
            commands::apply_metadata_import,
            commands::delete_work,
            commands::upsert_unit,
            commands::delete_unit,
            commands::list_tags,
            commands::create_tag,
            commands::delete_tag,
            commands::set_work_tags,
            commands::fetch_external_text,
            commands::download_and_store_cover,
            commands::preview_cover,
            commands::load_cover_url,
            commands::get_dashboard_snapshot_cmd,
            commands::get_dashboard_range_cmd,
            commands::get_work_telemetry_cmd,
            commands::get_live_stats_cmd,
            commands::log_manual_session_cmd,
            commands::delete_session_cmd,
            commands::get_telemetry_config_cmd,
            commands::update_telemetry_config_cmd,
            commands::get_linguistics_snapshot_cmd,
            commands::get_kanji_detail_cmd,
            commands::run_nlp_backfill_cmd,
            commands::get_anki_config_cmd,
            commands::update_anki_config_cmd,
            commands::sync_anki_mirror_cmd,
            commands::list_goals_cmd,
            commands::create_goal_cmd,
            commands::update_goal_cmd,
            commands::delete_goal_cmd,
            commands::get_system_theme_palette_cmd,
            commands::search_sentences_cmd,
            commands::get_sentence_context_cmd,
            commands::get_comprehension_summary_cmd,
            commands::preview_sentence_cleanup_cmd,
            commands::bulk_modify_sentences_cmd,
            commands::export_sentences_cmd,
            commands::preview_gsm_import_cmd,
            commands::apply_gsm_import_cmd,
            commands::export_full_backup_cmd,
            commands::import_full_backup_cmd,
            commands::export_media_csv_cmd,
            commands::analyze_media_csv_cmd,
            commands::apply_media_csv_cmd,
            commands::get_sync_status_cmd,
            commands::update_sync_config_cmd,
            commands::test_sync_connection_cmd,
            commands::run_sync_cmd,
            commands::get_sync_conflicts_cmd,
            commands::resolve_sync_conflict_cmd,
            commands::replace_local_from_remote_cmd,
            commands::force_publish_local_cmd,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Kyaru");
}
