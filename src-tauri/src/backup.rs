use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::covers::CoverStore;
use crate::db::library::referenced_cover_hashes;
use crate::db::priority_writer::vacuum_backup_conn;
use crate::db::schema::{
    initialize_or_migrate, inspect_user_version_readonly, CURRENT_SCHEMA_VERSION,
};
use crate::db::{DbError, DbHandle, DbPriority};
use crate::telemetry::rollups::rebuild_stale_rollups;
use crate::telemetry::TelemetryRuntime;

pub const BACKUP_FORMAT_VERSION: u32 = 1;
pub const MAX_BACKUP_ZIP_BYTES: usize = 256 * 1024 * 1024;
const MAX_BACKUP_UNCOMPRESSED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_BACKUP_ENTRIES: usize = 10_000;
const MAX_EMERGENCY_BACKUPS: usize = 5;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupCoverEntry {
    pub sha256: String,
    pub filename: String,
    pub byte_length: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub backup_format_version: u32,
    pub app_version: String,
    pub db_schema_version: u32,
    pub created_at_ms: i64,
    pub source_device_id: String,
    pub db_sha256: String,
    pub db_bytes: u64,
    pub covers: Vec<BackupCoverEntry>,
    pub works_count: i64,
    pub sessions_count: i64,
    pub reading_events_count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullBackupExportResponse {
    pub filename: String,
    pub mime_type: String,
    pub zip_base64: String,
    pub byte_length: usize,
    pub works_count: i64,
    pub sessions_count: i64,
    pub covers_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullBackupRestoreResult {
    pub works_count: i64,
    pub units_count: i64,
    pub sessions_count: i64,
    pub reading_events_count: i64,
    pub covers_restored: usize,
    pub emergency_backup_filename: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub async fn build_full_backup_zip(
    db: &DbHandle,
    covers: &CoverStore,
    app_data_dir: &Path,
) -> Result<(BackupManifest, Vec<u8>), DbError> {
    std::fs::create_dir_all(app_data_dir)?;
    let stage_dir = tempfile::tempdir_in(app_data_dir)?;
    let snap_db_path = stage_dir.path().join("kyaru.db");
    let snap_db_for_writer = snap_db_path.clone();

    let (db_schema_version, works_count, sessions_count, reading_events_count) = db
        .write_internal(DbPriority::Normal, move |conn| {
            vacuum_backup_conn(conn, &snap_db_for_writer)?;
            let schema_ver: u32 = conn.query_row("PRAGMA user_version;", [], |r| r.get(0))?;
            let works_cnt: i64 =
                conn.query_row("SELECT COUNT(*) FROM works", [], |r| r.get(0))?;
            let sessions_cnt: i64 =
                conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
            let events_cnt: i64 =
                conn.query_row("SELECT COUNT(*) FROM reading_events", [], |r| r.get(0))?;
            Ok((schema_ver, works_cnt, sessions_cnt, events_cnt))
        })
        .await?;

    let covers_clone = covers.clone();
    let source_device_id = db.device_id().to_string();
    tokio::task::spawn_blocking(move || {
        let _keep_stage = stage_dir;
        let db_bytes = std::fs::read(&snap_db_path)?;
        let db_sha256 = sha256_hex(&db_bytes);
        let cover_items = covers_clone
            .list_all_covers()
            .map_err(|e| DbError::Validation(format!("Failed to list covers: {e}")))?;

        let cover_entries: Vec<BackupCoverEntry> = cover_items
            .iter()
            .map(|(sha, filename, bytes)| BackupCoverEntry {
                sha256: sha.clone(),
                filename: filename.clone(),
                byte_length: bytes.len() as u64,
            })
            .collect();

        let manifest = BackupManifest {
            backup_format_version: BACKUP_FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            db_schema_version,
            created_at_ms: chrono::Utc::now().timestamp_millis(),
            source_device_id,
            db_sha256,
            db_bytes: db_bytes.len() as u64,
            covers: cover_entries,
            works_count,
            sessions_count,
            reading_events_count,
        };

        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| DbError::Validation(format!("Failed to serialize backup manifest: {e}")))?;

        let cursor = Cursor::new(Vec::new());
        let mut zip = ZipWriter::new(cursor);
        let deflate_opts =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let stored_opts =
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        zip.start_file("manifest.json", deflate_opts)
            .map_err(|e| DbError::Validation(format!("ZIP write error: {e}")))?;
        zip.write_all(&manifest_bytes)?;

        zip.start_file("kyaru.db", deflate_opts)
            .map_err(|e| DbError::Validation(format!("ZIP write error: {e}")))?;
        zip.write_all(&db_bytes)?;

        for (_, filename, bytes) in &cover_items {
            zip.start_file(format!("covers/{filename}"), stored_opts)
                .map_err(|e| DbError::Validation(format!("ZIP write error: {e}")))?;
            zip.write_all(bytes)?;
        }

        let finished = zip
            .finish()
            .map_err(|e| DbError::Validation(format!("ZIP finish error: {e}")))?;
        Ok((manifest, finished.into_inner()))
    })
    .await
    .map_err(|e| DbError::Validation(format!("Backup build task failed: {e}")))?
}

fn sanitize_reason(reason: &str) -> String {
    let cleaned: String = reason
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "snapshot".to_string()
    } else {
        trimmed.to_string()
    }
}

pub async fn create_emergency_zip_backup(
    db: &DbHandle,
    covers: &CoverStore,
    app_data_dir: &Path,
    reason: &str,
) -> Result<String, DbError> {
    let (_, zip_bytes) = build_full_backup_zip(db, covers, app_data_dir).await?;
    let backups_dir = app_data_dir.join("backups");
    let safe_reason = sanitize_reason(reason);
    let ts = chrono::Utc::now().timestamp_millis();
    let filename = format!("kyaru-emergency-{safe_reason}-{ts}.zip");
    let final_filename = filename.clone();

    tokio::task::spawn_blocking(move || -> Result<String, DbError> {
        std::fs::create_dir_all(&backups_dir)?;
        let tmp_path = backups_dir.join(format!(".tmp-emergency-{}.zip", Uuid::new_v4()));
        {
            let mut file = std::fs::File::create(&tmp_path)?;
            file.write_all(&zip_bytes)?;
            file.sync_all()?;
        }
        let target_path = backups_dir.join(&final_filename);
        std::fs::rename(&tmp_path, &target_path)?;
        if let Ok(dir_handle) = std::fs::File::open(&backups_dir) {
            let _ = dir_handle.sync_all();
        }

        // Keep only the 5 newest emergency ZIP backups.
        let mut existing: Vec<(SystemTime, String, PathBuf)> = std::fs::read_dir(&backups_dir)?
            .filter_map(|e| e.ok())
            .filter_map(|entry| {
                let path = entry.path();
                if !path.is_file() {
                    return None;
                }
                let name = path.file_name()?.to_str()?.to_string();
                if !name.starts_with("kyaru-emergency-") || !name.ends_with(".zip") {
                    return None;
                }
                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                Some((modified, name, path))
            })
            .collect();

        existing.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        if existing.len() > MAX_EMERGENCY_BACKUPS {
            let prune_count = existing.len() - MAX_EMERGENCY_BACKUPS;
            for (_, _, old_path) in existing.into_iter().take(prune_count) {
                let _ = std::fs::remove_file(old_path);
            }
        }

        Ok(final_filename)
    })
    .await
    .map_err(|e| DbError::Validation(format!("Emergency backup write task failed: {e}")))?
}

pub async fn export_full_backup(
    db: &DbHandle,
    covers: &CoverStore,
    app_data_dir: &Path,
) -> Result<FullBackupExportResponse, DbError> {
    let (manifest, zip_bytes) = build_full_backup_zip(db, covers, app_data_dir).await?;
    let byte_length = zip_bytes.len();
    let covers_count = manifest.covers.len();
    let works_count = manifest.works_count;
    let sessions_count = manifest.sessions_count;

    let zip_base64 = tokio::task::spawn_blocking(move || BASE64_STANDARD.encode(&zip_bytes))
        .await
        .map_err(|e| DbError::Validation(format!("Base64 encode task failed: {e}")))?;

    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    Ok(FullBackupExportResponse {
        filename: format!("kyaru-backup-{stamp}.zip"),
        mime_type: "application/zip".to_string(),
        zip_base64,
        byte_length,
        works_count,
        sessions_count,
        covers_count,
    })
}

pub async fn import_full_backup_base64(
    db: &DbHandle,
    covers: &CoverStore,
    telemetry: &TelemetryRuntime,
    app_data_dir: &Path,
    zip_base64: &str,
) -> Result<FullBackupRestoreResult, DbError> {
    let trimmed = zip_base64.trim();
    let payload = if let Some(rest) = trimmed.strip_prefix("data:") {
        rest.split_once(";base64,")
            .map(|(_, b64)| b64)
            .unwrap_or(trimmed)
    } else {
        trimmed
    };
    if payload.is_empty() {
        return Err(DbError::Validation("Backup ZIP payload is empty".into()));
    }
    if payload.len() > MAX_BACKUP_ZIP_BYTES.saturating_mul(2) {
        return Err(DbError::Validation(format!(
            "Backup archive exceeds maximum size of {} MiB",
            MAX_BACKUP_ZIP_BYTES / (1024 * 1024)
        )));
    }
    let owned_payload = payload.to_string();
    let zip_bytes = tokio::task::spawn_blocking(move || {
        let compact: String = owned_payload.chars().filter(|c| !c.is_whitespace()).collect();
        BASE64_STANDARD
            .decode(compact)
            .map_err(|e| DbError::Validation(format!("Invalid base64 backup payload: {e}")))
    })
    .await
    .map_err(|e| DbError::Validation(format!("Backup decode task failed: {e}")))??;

    import_full_backup_bytes(db, covers, telemetry, app_data_dir, zip_bytes).await
}

struct ValidatedBackupStage {
    stage_dir: tempfile::TempDir,
    staged_db_path: PathBuf,
    validated_covers: Vec<(String, Vec<u8>)>,
    referenced_covers: HashSet<String>,
    works_count: i64,
    units_count: i64,
    sessions_count: i64,
    reading_events_count: i64,
}

fn validate_and_stage_backup_zip(
    app_data_dir: &Path,
    zip_bytes: &[u8],
) -> Result<ValidatedBackupStage, DbError> {
    if zip_bytes.is_empty() {
        return Err(DbError::Validation("Backup ZIP is empty".into()));
    }
    if zip_bytes.len() > MAX_BACKUP_ZIP_BYTES {
        return Err(DbError::Validation(format!(
            "Backup ZIP exceeds maximum size of {} MiB",
            MAX_BACKUP_ZIP_BYTES / (1024 * 1024)
        )));
    }

    std::fs::create_dir_all(app_data_dir)?;
    let stage_dir = tempfile::tempdir_in(app_data_dir)?;

    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| DbError::Validation(format!("Invalid backup ZIP archive: {e}")))?;

    if archive.len() > MAX_BACKUP_ENTRIES {
        return Err(DbError::Validation(format!(
            "Backup ZIP has too many entries ({})",
            archive.len()
        )));
    }

    let mut total_uncompressed: u64 = 0;
    let mut manifest_bytes: Option<Vec<u8>> = None;
    let mut db_found = false;
    let mut staged_cover_files: HashMap<String, Vec<u8>> = HashMap::new();
    let staged_db_path = stage_dir.path().join("kyaru.db");

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| DbError::Validation(format!("Corrupt ZIP entry #{i}: {e}")))?;

        if entry.is_symlink() {
            return Err(DbError::Validation(
                "Backup ZIP must not contain symbolic links".into(),
            ));
        }

        let Some(rel_path) = entry.enclosed_name() else {
            return Err(DbError::Validation(format!(
                "Unsafe path in backup ZIP entry '{}'",
                String::from_utf8_lossy(entry.name_raw())
            )));
        };

        if entry.is_dir() {
            continue;
        }

        let rel_str = rel_path.to_string_lossy().replace('\\', "/");
        let remaining = MAX_BACKUP_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed);
        let mut buf = Vec::new();
        let bytes_read = (&mut entry)
            .take(remaining.saturating_add(1))
            .read_to_end(&mut buf)?;
        total_uncompressed = total_uncompressed.saturating_add(bytes_read as u64);
        if total_uncompressed > MAX_BACKUP_UNCOMPRESSED_BYTES {
            return Err(DbError::Validation(
                "Backup ZIP uncompressed size exceeds safety limit".into(),
            ));
        }

        if rel_str == "manifest.json" {
            manifest_bytes = Some(buf);
        } else if rel_str == "kyaru.db" {
            std::fs::write(&staged_db_path, &buf)?;
            db_found = true;
        } else if let Some(cover_name) = rel_str.strip_prefix("covers/") {
            if cover_name.is_empty() || cover_name.contains('/') || cover_name.starts_with('.') {
                return Err(DbError::Validation(format!(
                    "Invalid cover entry path '{rel_str}' in backup ZIP"
                )));
            }
            staged_cover_files.insert(cover_name.to_string(), buf);
        } else {
            return Err(DbError::Validation(format!(
                "Unexpected entry '{rel_str}' in backup ZIP"
            )));
        }
    }

    let manifest_raw = manifest_bytes
        .ok_or_else(|| DbError::Validation("Backup ZIP is missing manifest.json".into()))?;
    if !db_found {
        return Err(DbError::Validation(
            "Backup ZIP is missing kyaru.db".into(),
        ));
    }

    let manifest: BackupManifest = serde_json::from_slice(&manifest_raw)
        .map_err(|e| DbError::Validation(format!("Invalid manifest.json: {e}")))?;
    if manifest.backup_format_version != BACKUP_FORMAT_VERSION {
        return Err(DbError::Validation(format!(
            "Unsupported backup format version {}",
            manifest.backup_format_version
        )));
    }

    let staged_db_bytes = std::fs::read(&staged_db_path)?;
    let actual_db_sha = sha256_hex(&staged_db_bytes);
    if !actual_db_sha.eq_ignore_ascii_case(&manifest.db_sha256) {
        return Err(DbError::Validation(
            "Backup kyaru.db SHA-256 mismatch against manifest.json".into(),
        ));
    }

    let found_version = inspect_user_version_readonly(&staged_db_path)?;
    match found_version {
        None | Some(0) => {
            return Err(DbError::Validation(
                "Backup kyaru.db is uninitialized or empty".into(),
            ));
        }
        Some(v) if v > CURRENT_SCHEMA_VERSION => {
            return Err(DbError::SchemaVersionTooNew {
                found: v,
                supported: CURRENT_SCHEMA_VERSION,
            });
        }
        Some(_) => {}
    }

    let mut staged_conn = Connection::open_with_flags(
        &staged_db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let quick_check: String = staged_conn.query_row("PRAGMA quick_check;", [], |r| r.get(0))?;
    if !quick_check.eq_ignore_ascii_case("ok") {
        return Err(DbError::Validation(format!(
            "Backup kyaru.db failed integrity check: {quick_check}"
        )));
    }
    staged_conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    initialize_or_migrate(&mut staged_conn)?;

    let fk_violations: i64 = {
        let mut stmt = staged_conn.prepare("PRAGMA foreign_key_check;")?;
        let rows = stmt.query_map([], |_| Ok(()))?;
        rows.count() as i64
    };
    if fk_violations > 0 {
        return Err(DbError::Validation(format!(
            "Backup kyaru.db failed foreign_key_check with {fk_violations} violation(s)"
        )));
    }

    let works_count: i64 = staged_conn.query_row("SELECT COUNT(*) FROM works", [], |r| r.get(0))?;
    let units_count: i64 = staged_conn.query_row("SELECT COUNT(*) FROM units", [], |r| r.get(0))?;
    let sessions_count: i64 =
        staged_conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
    let reading_events_count: i64 =
        staged_conn.query_row("SELECT COUNT(*) FROM reading_events", [], |r| r.get(0))?;
    let referenced_covers = referenced_cover_hashes(&staged_conn)?;
    drop(staged_conn);

    // Validate all cover payloads listed in manifest and staged inside covers/.
    let mut validated_covers = Vec::with_capacity(staged_cover_files.len());
    let mut seen_manifest_files = HashSet::with_capacity(manifest.covers.len());
    for entry in &manifest.covers {
        if !is_valid_sha256_hex(&entry.sha256) {
            return Err(DbError::Validation(format!(
                "Invalid cover sha256 '{}' in backup manifest",
                entry.sha256
            )));
        }
        let Some(bytes) = staged_cover_files.get(&entry.filename) else {
            return Err(DbError::Validation(format!(
                "Backup ZIP is missing cover '{}' declared in manifest",
                entry.filename
            )));
        };
        let actual = sha256_hex(bytes);
        if actual != entry.sha256 {
            return Err(DbError::Validation(format!(
                "Cover '{}' SHA-256 mismatch against backup manifest",
                entry.filename
            )));
        }
        seen_manifest_files.insert(entry.filename.clone());
    }

    for (filename, bytes) in staged_cover_files {
        let stem = Path::new(&filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !is_valid_sha256_hex(stem) {
            return Err(DbError::Validation(format!(
                "Invalid cover filename '{filename}' in backup ZIP"
            )));
        }
        CoverStore::validate_image_bytes(&bytes)
            .map_err(|e| DbError::Validation(format!("Invalid cover image '{filename}': {e}")))?;
        let actual = sha256_hex(&bytes);
        if actual != stem {
            return Err(DbError::Validation(format!(
                "Cover '{filename}' content hash mismatch"
            )));
        }
        validated_covers.push((actual, bytes));
    }

    Ok(ValidatedBackupStage {
        stage_dir,
        staged_db_path,
        validated_covers,
        referenced_covers,
        works_count,
        units_count,
        sessions_count,
        reading_events_count,
    })
}

pub async fn import_full_backup_bytes(
    db: &DbHandle,
    covers: &CoverStore,
    telemetry: &TelemetryRuntime,
    app_data_dir: &Path,
    zip_bytes: Vec<u8>,
) -> Result<FullBackupRestoreResult, DbError> {
    let app_dir = app_data_dir.to_path_buf();
    let staged = tokio::task::spawn_blocking(move || validate_and_stage_backup_zip(&app_dir, &zip_bytes))
        .await
        .map_err(|e| DbError::Validation(format!("Backup validation task failed: {e}")))??;

    // Create an atomic emergency ZIP backup before replacing live database or covers.
    let emergency_backup_filename =
        create_emergency_zip_backup(db, covers, app_data_dir, "pre-restore").await?;

    let covers_for_store = covers.clone();
    let validated_covers = staged.validated_covers;
    let covers_restored = tokio::task::spawn_blocking(move || -> Result<usize, DbError> {
        let mut count = 0usize;
        for (_, bytes) in validated_covers {
            covers_for_store
                .store_bytes(&bytes)
                .map_err(|e| DbError::Validation(format!("Failed to store restored cover: {e}")))?;
            count += 1;
        }
        Ok(count)
    })
    .await
    .map_err(|e| DbError::Validation(format!("Cover restore task failed: {e}")))??;

    db.replace_database_from(&staged.staged_db_path).await?;
    drop(staged.stage_dir);

    let covers_for_prune = covers.clone();
    let referenced = staged.referenced_covers;
    let _ = tokio::task::spawn_blocking(move || covers_for_prune.prune_unreferenced(&referenced)).await;

    let pending_sync_path = app_data_dir.join("sync").join("pending_sync_state.json.gz");
    if pending_sync_path.exists() {
        let _ = std::fs::remove_file(pending_sync_path);
    }

    telemetry.reset_cache();
    let db_bg = db.clone();
    tokio::spawn(async move {
        let _ = rebuild_stale_rollups(&db_bg).await;
    });
    if let Some(worker) = telemetry.nlp_worker() {
        worker.spawn_drain_untokenized();
    }

    Ok(FullBackupRestoreResult {
        works_count: staged.works_count,
        units_count: staged.units_count,
        sessions_count: staged.sessions_count,
        reading_events_count: staged.reading_events_count,
        covers_restored,
        emergency_backup_filename,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use crate::db::library::{create_work, get_library_snapshot, upsert_unit};
    use crate::db::models::{
        CreateWorkInput, LibrarySnapshotRequest, MediaCategory, TrackingStatus, UnitKind,
        UpsertUnitInput, WorkStatus,
    };
    use image::{ImageBuffer, ImageFormat, Rgba};
    use tempfile::tempdir;

    fn make_png(rgba: [u8; 4]) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_pixel(4, 4, Rgba(rgba));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    #[tokio::test]
    async fn full_backup_round_trip_preserves_device_id_covers_and_creates_emergency_zip() {
        let dir = tempdir().unwrap();
        let app_dir = dir.path().join("app");
        let db = DbHandle::open(app_dir.join("kyaru.db")).unwrap();
        let covers = CoverStore::new(app_dir.join("covers")).unwrap();
        let telemetry = TelemetryRuntime::new(db.clone());
        let orig_device_id = db.device_id().to_string();

        let cover_sha = covers.store_bytes(&make_png([10, 20, 200, 255])).unwrap();
        let created = db
            .write(DbPriority::High, {
                let dev = orig_device_id.clone();
                let cover_sha = cover_sha.clone();
                move |conn| {
                    let detail = create_work(
                        conn,
                        &dev,
                        CreateWorkInput {
                            title: "Backup Novel".into(),
                            variant: "Vol".into(),
                            category: MediaCategory::Reading,
                            subcategory: "Light Novel".into(),
                            status: WorkStatus::Active,
                            tracking_status: TrackingStatus::Ongoing,
                            language: "Japanese".into(),
                            description: "Full backup verification".into(),
                            cover_blob_sha256: Some(cover_sha.clone()),
                            character_count_target: 100_000,
                            unit_count_target: 1,
                            extra_data: BTreeMap::from([("Author".into(), "A".into())]),
                            tag_uids: vec![],
                        },
                    )?;
                    upsert_unit(
                        conn,
                        &dev,
                        UpsertUnitInput {
                            uid: None,
                            work_uid: detail.work.uid.clone(),
                            unit_kind: UnitKind::Volume,
                            sort_index: 1,
                            number_label: "1".into(),
                            title: "Unit 1".into(),
                            character_count: 50_000,
                            page_count: 0,
                            duration_seconds: 0,
                            cover_blob_sha256: None,
                            tracking_status: TrackingStatus::Complete,
                        },
                    )?;
                    Ok(detail)
                }
            })
            .await
            .unwrap();

        let exported = export_full_backup(&db, &covers, &app_dir).await.unwrap();
        assert_eq!(exported.works_count, 1);
        assert_eq!(exported.covers_count, 1);

        // Mutate live DB (delete work + delete cover) and restore into a second DbHandle with distinct device_id.
        let dir2 = tempdir().unwrap();
        let app_dir2 = dir2.path().join("app2");
        let db2 = DbHandle::open(app_dir2.join("kyaru.db")).unwrap();
        let covers2 = CoverStore::new(app_dir2.join("covers")).unwrap();
        let telemetry2 = TelemetryRuntime::new(db2.clone());
        let target_device_id = db2.device_id().to_string();
        assert_ne!(orig_device_id, target_device_id);

        // Seed a dummy work on db2 so emergency backup captures pre-restore state.
        db2.write(DbPriority::High, {
            let dev = target_device_id.clone();
            move |conn| {
                create_work(
                    conn,
                    &dev,
                    CreateWorkInput {
                        title: "Pre-Restore Work".into(),
                        variant: "".into(),
                        category: MediaCategory::Watching,
                        subcategory: "Anime".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        cover_blob_sha256: None,
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )
            }
        })
        .await
        .unwrap();

        let res = import_full_backup_base64(&db2, &covers2, &telemetry2, &app_dir2, &exported.zip_base64)
            .await
            .unwrap();
        assert_eq!(res.works_count, 1);
        assert_eq!(res.units_count, 1);
        assert_eq!(res.covers_restored, 1);
        assert!(app_dir2
            .join("backups")
            .join(&res.emergency_backup_filename)
            .is_file());

        // Restored work + cover exist and local device_id was preserved.
        let snap = db2
            .read(|conn| get_library_snapshot(conn, &LibrarySnapshotRequest::default()))
            .await
            .unwrap();
        assert_eq!(snap.works.len(), 1);
        assert_eq!(snap.works[0].uid, created.work.uid);
        assert!(covers2.read_cover(&cover_sha).unwrap().is_some());

        let persisted_device_id: String = db2
            .read(|conn| {
                conn.query_row(
                    "SELECT value FROM settings WHERE key = 'device_id'",
                    [],
                    |r| r.get(0),
                )
                .map_err(DbError::Sqlite)
            })
            .await
            .unwrap();
        assert_eq!(persisted_device_id, target_device_id);
        let _ = telemetry;
    }

    #[tokio::test]
    async fn backup_restore_rejects_tampered_archives_without_modifying_live_db() {
        let dir = tempdir().unwrap();
        let app_dir = dir.path().join("app");
        let db = DbHandle::open(app_dir.join("kyaru.db")).unwrap();
        let covers = CoverStore::new(app_dir.join("covers")).unwrap();
        let telemetry = TelemetryRuntime::new(db.clone());

        db.write(DbPriority::High, {
            let dev = db.device_id().to_string();
            move |conn| {
                create_work(
                    conn,
                    &dev,
                    CreateWorkInput {
                        title: "Live Safe Work".into(),
                        variant: "".into(),
                        category: MediaCategory::Reading,
                        subcategory: "Novel".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "Japanese".into(),
                        description: "".into(),
                        cover_blob_sha256: None,
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data: BTreeMap::new(),
                        tag_uids: vec![],
                    },
                )
            }
        })
        .await
        .unwrap();

        // 1. Tampered db_sha256
        let (mut manifest, _) = build_full_backup_zip(&db, &covers, &app_dir).await.unwrap();
        manifest.db_sha256 = "0".repeat(64);
        let bad_sha_zip = {
            let mut zw = ZipWriter::new(Cursor::new(Vec::new()));
            let opts = SimpleFileOptions::default();
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(&serde_json::to_vec(&manifest).unwrap()).unwrap();
            zw.start_file("kyaru.db", opts).unwrap();
            zw.write_all(b"not-valid-db").unwrap();
            zw.finish().unwrap().into_inner()
        };
        assert!(import_full_backup_bytes(&db, &covers, &telemetry, &app_dir, bad_sha_zip)
            .await
            .is_err());

        // 2. Corrupt cover payload
        let good = export_full_backup(&db, &covers, &app_dir).await.unwrap();
        let good_bytes = BASE64_STANDARD.decode(&good.zip_base64).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(&good_bytes)).unwrap();
        let manifest_json: Vec<u8> = {
            let mut f = archive.by_name("manifest.json").unwrap();
            let mut out = Vec::new();
            f.read_to_end(&mut out).unwrap();
            out
        };
        let db_raw: Vec<u8> = {
            let mut f = archive.by_name("kyaru.db").unwrap();
            let mut out = Vec::new();
            f.read_to_end(&mut out).unwrap();
            out
        };
        let bad_cover_bytes = b"<html>not an image</html>";
        let bad_cover_sha = sha256_hex(bad_cover_bytes);
        let bad_cover_zip = {
            let mut zw = ZipWriter::new(Cursor::new(Vec::new()));
            let opts = SimpleFileOptions::default();
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(&manifest_json).unwrap();
            zw.start_file("kyaru.db", opts).unwrap();
            zw.write_all(&db_raw).unwrap();
            zw.start_file(format!("covers/{bad_cover_sha}.png"), opts).unwrap();
            zw.write_all(bad_cover_bytes).unwrap();
            zw.finish().unwrap().into_inner()
        };
        assert!(import_full_backup_bytes(&db, &covers, &telemetry, &app_dir, bad_cover_zip)
            .await
            .is_err());

        // 3. Schema version too new
        let future_dir = tempdir().unwrap();
        let future_db_path = future_dir.path().join("future.db");
        {
            let conn = Connection::open(&future_db_path).unwrap();
            conn.pragma_update(None, "user_version", 99_u32).unwrap();
            conn.execute("CREATE TABLE x (id INTEGER PRIMARY KEY)", []).unwrap();
        }
        let future_bytes = std::fs::read(&future_db_path).unwrap();
        let mut fut_manifest = manifest;
        fut_manifest.db_sha256 = sha256_hex(&future_bytes);
        fut_manifest.db_bytes = future_bytes.len() as u64;
        let fut_zip = {
            let mut zw = ZipWriter::new(Cursor::new(Vec::new()));
            let opts = SimpleFileOptions::default();
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(&serde_json::to_vec(&fut_manifest).unwrap()).unwrap();
            zw.start_file("kyaru.db", opts).unwrap();
            zw.write_all(&future_bytes).unwrap();
            zw.finish().unwrap().into_inner()
        };
        assert!(matches!(
            import_full_backup_bytes(&db, &covers, &telemetry, &app_dir, fut_zip).await,
            Err(DbError::SchemaVersionTooNew { found: 99, .. })
        ));

        // Live database still intact.
        let snap = db
            .read(|conn| get_library_snapshot(conn, &LibrarySnapshotRequest::default()))
            .await
            .unwrap();
        assert_eq!(snap.works.len(), 1);
        assert_eq!(snap.works[0].title, "Live Safe Work");
    }
}
