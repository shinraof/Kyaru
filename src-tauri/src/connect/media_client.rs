use std::collections::HashMap;
use std::time::Duration;

use futures_util::stream::StreamExt;
use reqwest::header::AUTHORIZATION;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::db::error::DbError;
use crate::db::models::{MediaCategory, TrackingStatus, UnitKind, WorkStatus};
use crate::db::{DbHandle, DbPriority};
use crate::media_assets::{MediaAssetSourceKind, MediaAssetStore};
use crate::sync::SyncTransferProgress;
use crate::video::{
    attach_unit_subtitle_bytes, SubtitleCue, VideoSubtitleTrack, WatchShelfUnit, WatchShelfWork,
};

use super::config::{
    DownloadConnectVideoResult, CONNECT_WATCH_CATALOG_SETTING_KEY,
};
use super::media_host::ConnectWatchShelfPayload;
use super::tls::{build_pinned_http_client, build_pinned_streaming_client};

pub fn load_cached_watch_catalog_conn(conn: &Connection) -> Option<ConnectWatchShelfPayload> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![CONNECT_WATCH_CATALOG_SETTING_KEY],
            |r| r.get(0),
        )
        .ok();
    raw.and_then(|s| serde_json::from_str::<ConnectWatchShelfPayload>(&s).ok())
}

pub fn save_cached_watch_catalog_conn(
    conn: &Connection,
    catalog: Option<&ConnectWatchShelfPayload>,
) -> Result<(), DbError> {
    if let Some(cat) = catalog {
        let json = serde_json::to_string(cat)
            .map_err(|e| DbError::Validation(format!("Serialize Connect watch catalog: {e}")))?;
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
             VALUES (?1, ?2, ?3, 'connect')
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               updated_at = excluded.updated_at,
               updated_by_device_id = excluded.updated_by_device_id",
            params![CONNECT_WATCH_CATALOG_SETTING_KEY, json, now],
        )?;
    } else {
        conn.execute(
            "DELETE FROM settings WHERE key = ?1",
            params![CONNECT_WATCH_CATALOG_SETTING_KEY],
        )?;
    }
    Ok(())
}

pub fn is_connect_host_unit_in_catalog(
    conn: &Connection,
    active_host_id: &str,
    unit_uid: &str,
) -> Option<(WatchShelfWork, WatchShelfUnit)> {
    let cat = load_cached_watch_catalog_conn(conn)?;
    if cat.host_id != active_host_id {
        return None;
    }
    for work in cat.works {
        if let Some(unit) = work.units.iter().find(|u| u.uid == unit_uid).cloned() {
            return Some((work, unit));
        }
    }
    None
}

/// Merges local Watch works with cached remote Host Watch works by `work.uid` or
/// `(title, variant)` case-insensitively. Local bound episodes always take precedence
/// over remote Host episodes with the same `unit.uid`.
pub fn merge_watch_shelf_with_connect(
    mut local_works: Vec<WatchShelfWork>,
    catalog: Option<ConnectWatchShelfPayload>,
    active_host_id: Option<&str>,
) -> Vec<WatchShelfWork> {
    let Some(host_id) = active_host_id else {
        return local_works;
    };
    let Some(cat) = catalog else {
        return local_works;
    };
    if cat.host_id != host_id {
        return local_works;
    }

    let mut idx_by_uid: HashMap<String, usize> = HashMap::new();
    let mut idx_by_identity: HashMap<(String, String), usize> = HashMap::new();
    for (i, w) in local_works.iter().enumerate() {
        idx_by_uid.insert(w.uid.clone(), i);
        idx_by_identity.insert(
            (w.title.to_lowercase(), w.variant.to_lowercase()),
            i,
        );
    }

    for mut remote_work in cat.works {
        let host_name = cat.host_name.clone();
        let target_idx = idx_by_uid.get(&remote_work.uid).copied().or_else(|| {
            idx_by_identity
                .get(&(
                    remote_work.title.to_lowercase(),
                    remote_work.variant.to_lowercase(),
                ))
                .copied()
        });

        let mark_remote_unit = |mut u: WatchShelfUnit, work_uid: &str| -> WatchShelfUnit {
            u.work_uid = work_uid.to_string();
            u.is_connect_host_stream = true;
            u.connect_host_id = Some(cat.host_id.clone());
            u.connect_host_name = Some(host_name.clone());
            u.source_kind = MediaAssetSourceKind::RemoteStream;
            u.media_asset_uri = Some(format!("kyaru-connect://{}/unit/{}", cat.host_id, u.uid));
            u
        };

        if let Some(i) = target_idx {
            let local_work = &mut local_works[i];
            let local_work_uid = local_work.uid.clone();
            let existing_unit_uids: std::collections::HashSet<String> =
                local_work.units.iter().map(|u| u.uid.clone()).collect();
            let mut added_any = false;
            for ru in remote_work.units {
                if !existing_unit_uids.contains(&ru.uid) {
                    local_work
                        .units
                        .push(mark_remote_unit(ru, &local_work_uid));
                    added_any = true;
                }
            }
            if added_any {
                local_work.units.sort_by_key(|u| u.sort_index);
                local_work.episode_count = local_work.units.len();
                local_work.subtitled_count =
                    local_work.units.iter().filter(|u| u.has_subtitles).count();
                if local_work.connect_host_id.is_none() {
                    local_work.connect_host_id = Some(cat.host_id.clone());
                    local_work.connect_host_name = Some(host_name);
                }
            }
        } else {
            let w_uid = remote_work.uid.clone();
            remote_work.connect_host_id = Some(cat.host_id.clone());
            remote_work.connect_host_name = Some(host_name.clone());
            remote_work.units = remote_work
                .units
                .into_iter()
                .map(|u| mark_remote_unit(u, &w_uid))
                .collect();
            remote_work.episode_count = remote_work.units.len();
            remote_work.subtitled_count = remote_work
                .units
                .iter()
                .filter(|u| u.has_subtitles)
                .count();
            let new_idx = local_works.len();
            idx_by_uid.insert(remote_work.uid.clone(), new_idx);
            idx_by_identity.insert(
                (
                    remote_work.title.to_lowercase(),
                    remote_work.variant.to_lowercase(),
                ),
                new_idx,
            );
            local_works.push(remote_work);
        }
    }

    local_works
}

pub async fn fetch_remote_watch_shelf(
    base_url: &str,
    cert_fingerprint: &str,
    bearer_token: &str,
) -> Result<ConnectWatchShelfPayload, String> {
    let client = build_pinned_http_client(cert_fingerprint, Duration::from_secs(15))?;
    let url = format!("{}/connect/v1/watch/shelf", base_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .header(AUTHORIZATION, format!("Bearer {bearer_token}"))
        .send()
        .await
        .map_err(|e| format!("Failed fetching Host watch shelf: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Host watch shelf returned HTTP {}",
            resp.status()
        ));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading Host watch shelf body: {e}"))?;
    serde_json::from_slice::<ConnectWatchShelfPayload>(&bytes)
        .map_err(|e| format!("Invalid Host watch shelf JSON: {e}"))
}

pub async fn fetch_remote_unit_subtitles(
    base_url: &str,
    cert_fingerprint: &str,
    bearer_token: &str,
    unit_uid: &str,
) -> Result<VideoSubtitleTrack, String> {
    let client = build_pinned_http_client(cert_fingerprint, Duration::from_secs(30))?;
    let url = format!(
        "{}/connect/v1/video/{unit_uid}/subtitles",
        base_url.trim_end_matches('/')
    );
    let resp = client
        .get(&url)
        .header(AUTHORIZATION, format!("Bearer {bearer_token}"))
        .send()
        .await
        .map_err(|e| format!("Failed fetching Host subtitles: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Host subtitles returned HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading Host subtitles body: {e}"))?;
    serde_json::from_slice::<VideoSubtitleTrack>(&bytes)
        .map_err(|e| format!("Invalid Host subtitles JSON: {e}"))
}

fn format_srt_ts(seconds: f64) -> String {
    let total_ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let m = (total_s / 60) % 60;
    let h = total_s / 3600;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

fn cues_to_srt_bytes(cues: &[SubtitleCue]) -> Vec<u8> {
    let mut out = String::new();
    for (idx, cue) in cues.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            idx + 1,
            format_srt_ts(cue.start_seconds),
            format_srt_ts(cue.end_seconds),
            cue.text.trim()
        ));
    }
    out.into_bytes()
}

fn infer_video_ext_from_content_type(ct: &str) -> &'static str {
    let lower = ct.to_ascii_lowercase();
    if lower.contains("matroska") {
        "mkv"
    } else if lower.contains("webm") {
        "webm"
    } else if lower.contains("quicktime") {
        "mov"
    } else {
        "mp4"
    }
}

/// Streams a video + its Japanese subtitles from the paired Host into local `MediaAssetStore`
/// and binds them on the local unit for full offline playback.
#[allow(clippy::too_many_arguments)]
pub async fn download_connect_video_offline<F>(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    base_url: &str,
    cert_fingerprint: &str,
    bearer_token: &str,
    host_id: &str,
    unit_uid: &str,
    mut on_progress: F,
) -> Result<DownloadConnectVideoResult, DbError>
where
    F: FnMut(SyncTransferProgress),
{
    let client = build_pinned_streaming_client(cert_fingerprint)
        .map_err(DbError::Validation)?;
    let url = format!(
        "{}/connect/v1/video/{unit_uid}/stream?mode=direct&quality=original",
        base_url.trim_end_matches('/')
    );
    let resp = client
        .get(&url)
        .header(AUTHORIZATION, format!("Bearer {bearer_token}"))
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed downloading video from Host: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Host video download returned HTTP {}",
            resp.status()
        )));
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("video/mp4")
        .to_string();
    let ext = infer_video_ext_from_content_type(&content_type);
    let total_bytes = resp.content_length().unwrap_or(0);

    let tmp_path = media_assets.temp_staging_path(ext);
    let mut out = tokio::fs::File::create(&tmp_path).await?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    let mut stream = resp.bytes_stream();
    let mut last_reported = 0u64;

    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(DbError::Validation(format!(
                    "Video download stream interrupted: {e}"
                )));
            }
        };
        hasher.update(&chunk);
        if let Err(e) = out.write_all(&chunk).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(DbError::Io(e));
        }
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded.saturating_sub(last_reported) >= 256 * 1024 || downloaded == total_bytes {
            last_reported = downloaded;
            on_progress(SyncTransferProgress {
                unit_uid: Some(unit_uid.to_string()),
                sha256: String::new(),
                bytes_transferred: downloaded,
                total_bytes: total_bytes.max(downloaded),
            });
        }
    }
    out.flush().await?;
    drop(out);

    let sha_hex = hex::encode(hasher.finalize());
    on_progress(SyncTransferProgress {
        unit_uid: Some(unit_uid.to_string()),
        sha256: sha_hex.clone(),
        bytes_transferred: downloaded,
        total_bytes: total_bytes.max(downloaded),
    });

    // Commit directly to media_assets dir (videos can exceed MAX_MANAGED_UPLOAD_BYTES = 512 MiB).
    let file_name = format!("{sha_hex}.{ext}");
    let target = media_assets.dir().join(&file_name);
    if !target.exists() {
        tokio::fs::rename(&tmp_path, &target).await?;
    } else {
        let _ = tokio::fs::remove_file(&tmp_path).await;
    }
    let managed_uri = format!("{}{file_name}", crate::media_assets::MANAGED_URI_PREFIX);

    // Fetch subtitles best-effort.
    let remote_subs =
        fetch_remote_unit_subtitles(base_url, cert_fingerprint, bearer_token, unit_uid)
            .await
            .ok()
            .filter(|t| !t.cues.is_empty());

    // Ensure local work + unit exist (creating from cached Watch catalog if not yet synced) and bind.
    let uid_owned = unit_uid.to_string();
    let host_id_owned = host_id.to_string();
    let uri_for_db = managed_uri.clone();
    let sha_for_db = sha_hex.clone();
    let store_clone = media_assets.clone();
    let device_id = db.device_id().to_string();

    let subtitle_asset_uri = db
        .write(DbPriority::High, move |conn| {
            let exists: bool = conn
                .query_row(
                    "SELECT 1 FROM units WHERE uid = ?1",
                    params![uid_owned],
                    |_| Ok(true),
                )
                .unwrap_or(false);

            if !exists {
                if let Some((cat_work, cat_unit)) =
                    is_connect_host_unit_in_catalog(conn, &host_id_owned, &uid_owned)
                {
                    let now_ts = chrono::Utc::now().timestamp_millis();
                    let existing_work: Option<(i64, String)> = conn
                        .query_row(
                            "SELECT id, uid FROM works WHERE uid = ?1",
                            params![cat_work.uid],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .ok()
                        .or_else(|| {
                            conn.query_row(
                                "SELECT id, uid FROM works WHERE LOWER(title) = LOWER(?1) AND LOWER(variant) = LOWER(?2)",
                                params![cat_work.title, cat_work.variant],
                                |r| Ok((r.get(0)?, r.get(1)?)),
                            )
                            .ok()
                        });
                    let (target_work_id, target_work_uid) = if let Some(pair) = existing_work {
                        pair
                    } else {
                        conn.execute(
                            "INSERT INTO works (
                                uid, title, variant, category, subcategory, status, tracking_status,
                                language, description, cover_blob_sha256, character_count_target,
                                unit_count_target, extra_data, created_at, updated_at, updated_by_device_id
                             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, 0, '{}', ?11, ?12, ?13)",
                            params![
                                cat_work.uid,
                                cat_work.title,
                                cat_work.variant,
                                MediaCategory::Watching.as_str(),
                                cat_work.subcategory,
                                WorkStatus::Active.as_str(),
                                TrackingStatus::Ongoing.as_str(),
                                "ja",
                                cat_work.description,
                                cat_work.cover_blob_sha256,
                                now_ts,
                                now_ts,
                                device_id,
                            ],
                        )?;
                        let wid = conn.last_insert_rowid();
                        (wid, cat_work.uid)
                    };
                    conn.execute(
                        "INSERT INTO units (
                            uid, work_id, work_uid, unit_kind, sort_index, number_label, title,
                            character_count, page_count, duration_seconds, cover_blob_sha256,
                            tracking_status, created_at, updated_at, updated_by_device_id
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0, ?8, NULL, ?9, ?10, ?11, ?12)",
                        params![
                            uid_owned,
                            target_work_id,
                            target_work_uid,
                            UnitKind::Episode.as_str(),
                            cat_unit.sort_index,
                            cat_unit.number_label,
                            cat_unit.title,
                            cat_unit.duration_seconds.round() as i64,
                            TrackingStatus::Ongoing.as_str(),
                            now_ts,
                            now_ts,
                            device_id,
                        ],
                    )?;
                }
            }

            let now = chrono::Utc::now().timestamp_millis();
            conn.execute(
                "UPDATE units
                 SET media_asset_uri = ?1, media_asset_sha256 = ?2, updated_at = ?3, updated_by_device_id = ?4
                 WHERE uid = ?5",
                params![uri_for_db, sha_for_db, now, device_id, uid_owned],
            )?;

            let mut sub_uri = None;
            if let Some(track) = remote_subs {
                let srt_bytes = cues_to_srt_bytes(&track.cues);
                let sub_name = track
                    .file_name
                    .unwrap_or_else(|| "subtitles.srt".to_string());
                let safe_sub_name = if sub_name.ends_with(".srt") {
                    sub_name
                } else {
                    format!("{sub_name}.srt")
                };
                if let Ok(saved) = attach_unit_subtitle_bytes(
                    conn,
                    &store_clone,
                    &device_id,
                    &uid_owned,
                    &safe_sub_name,
                    &srt_bytes,
                ) {
                    sub_uri = saved.subtitle_asset_uri;
                }
            }
            Ok(sub_uri)
        })
        .await?;

    Ok(DownloadConnectVideoResult {
        unit_uid: unit_uid.to_string(),
        media_asset_uri: managed_uri,
        subtitle_asset_uri,
        bytes_downloaded: downloaded,
    })
}
