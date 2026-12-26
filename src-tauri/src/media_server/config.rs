use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::db::error::DbError;

use super::types::MediaServerConfigRecord;

/// Local-only SQLite `settings` keys — intentionally NOT in `WHITELISTED_SYNC_SETTINGS`,
/// so credentials and LAN URLs are never exported into M5 cloud sync snapshots.
pub const MEDIA_SERVERS_SETTING_KEY: &str = "media_servers_config_v1";
pub const MEDIA_SERVER_CLIENT_ID_KEY: &str = "media_server_client_id_v1";

pub fn load_all_servers(conn: &Connection) -> Result<Vec<MediaServerConfigRecord>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![MEDIA_SERVERS_SETTING_KEY],
            |r| r.get(0),
        )
        .optional()?;
    let Some(json) = raw else {
        return Ok(Vec::new());
    };
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    let records: Vec<MediaServerConfigRecord> = serde_json::from_str(&json)
        .map_err(|e| DbError::Validation(format!("Corrupt media server config: {e}")))?;
    Ok(records)
}

pub fn save_all_servers(
    conn: &Connection,
    device_id: &str,
    servers: &[MediaServerConfigRecord],
) -> Result<(), DbError> {
    let json = serde_json::to_string(servers)
        .map_err(|e| DbError::Validation(format!("Failed to serialize media servers: {e}")))?;
    let now = Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at,
           updated_by_device_id = excluded.updated_by_device_id",
        params![MEDIA_SERVERS_SETTING_KEY, json, now, device_id],
    )?;
    Ok(())
}

pub fn find_server_by_uid(
    conn: &Connection,
    server_uid: &str,
) -> Result<MediaServerConfigRecord, DbError> {
    load_all_servers(conn)?
        .into_iter()
        .find(|s| s.uid == server_uid)
        .ok_or_else(|| DbError::NotFound(format!("Media server '{server_uid}' not found")))
}

pub fn load_or_create_client_id(conn: &Connection, device_id: &str) -> Result<String, DbError> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![MEDIA_SERVER_CLIENT_ID_KEY],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(val) = existing {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let generated = format!("kyaru-{}", Uuid::new_v4().simple());
    let now = Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at,
           updated_by_device_id = excluded.updated_by_device_id",
        params![MEDIA_SERVER_CLIENT_ID_KEY, generated, now, device_id],
    )?;
    Ok(generated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{DbHandle, DbPriority};
    use crate::media_server::types::MediaServerKind;
    use crate::sync::snapshot::WHITELISTED_SYNC_SETTINGS;

    #[test]
    fn media_server_settings_key_is_excluded_from_cloud_sync() {
        assert!(!WHITELISTED_SYNC_SETTINGS.contains(&MEDIA_SERVERS_SETTING_KEY));
        assert!(!WHITELISTED_SYNC_SETTINGS.contains(&MEDIA_SERVER_CLIENT_ID_KEY));
    }

    #[tokio::test]
    async fn round_trips_server_config_and_masks_tokens_in_summary() {
        let tmp = tempfile::tempdir().unwrap();
        let db = DbHandle::open(tmp.path().join("kyaru.db")).unwrap();

        let record = MediaServerConfigRecord {
            uid: "srv-1".into(),
            kind: MediaServerKind::Jellyfin,
            name: "Home Jellyfin".into(),
            base_url: "http://192.168.1.10:8096".into(),
            token: "secret-access-token".into(),
            user_id: Some("user-42".into()),
            username: Some("alex".into()),
            machine_identifier: None,
            sync_progress_two_way: true,
            created_at: 1000,
            updated_at: 1000,
        };
        let rec_clone = record.clone();
        db.write_internal(DbPriority::High, move |conn| {
            save_all_servers(conn, "dev-1", &[rec_clone])
        })
        .await
        .unwrap();

        let loaded = db.read(load_all_servers).await.unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].token, "secret-access-token");

        let summary_json = serde_json::to_string(&loaded[0].to_summary()).unwrap();
        assert!(!summary_json.contains("secret-access-token"));
        assert!(summary_json.contains("\"hasToken\":true"));
    }
}
