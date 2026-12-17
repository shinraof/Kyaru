use std::collections::{BTreeMap, HashSet};
use std::net::IpAddr;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::db::{DbError, DbHandle, DbPriority};

use super::strip_anki_html_headword;

const ANKI_CONFIG_KEY: &str = "anki_sync_config";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnkiSyncConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub deck_filter: String,
    pub word_fields: Vec<String>,
    pub sentence_fields: Vec<String>,
    #[serde(default)]
    pub last_synced_at_ms: Option<i64>,
}

impl Default for AnkiSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "http://127.0.0.1:8765".to_string(),
            deck_filter: String::new(),
            word_fields: vec![
                "Word".to_string(),
                "Expression".to_string(),
                "TargetWord".to_string(),
                "Vocab".to_string(),
            ],
            sentence_fields: vec!["Sentence".to_string(), "Context".to_string()],
            last_synced_at_ms: None,
        }
    }
}

pub fn validate_anki_endpoint(raw: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation("AnkiConnect endpoint cannot be empty".into()));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| DbError::Validation(format!("Invalid AnkiConnect endpoint URL: {e}")))?;
    if parsed.scheme() != "http" {
        return Err(DbError::Validation(
            "AnkiConnect endpoint must use http://".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(DbError::Validation(
            "AnkiConnect endpoint must not contain credentials".into(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(DbError::Validation(
            "AnkiConnect endpoint must not contain a query or fragment".into(),
        ));
    }
    if !parsed.path().is_empty() && parsed.path() != "/" {
        return Err(DbError::Validation(
            "AnkiConnect endpoint must not contain a path".into(),
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| DbError::Validation("AnkiConnect endpoint must include a host".into()))?;
    let host_unbracketed = host.trim_start_matches('[').trim_end_matches(']');
    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host_unbracketed
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !is_loopback {
        return Err(DbError::Validation(format!(
            "AnkiConnect endpoint host '{host}' must be a loopback address (localhost, 127.0.0.1, or [::1])"
        )));
    }
    let port = parsed.port_or_known_default().unwrap_or(8765);
    let formatted_host = if host_unbracketed.contains(':') {
        format!("[{host_unbracketed}]")
    } else {
        host_unbracketed.to_string()
    };
    Ok(format!("http://{formatted_host}:{port}"))
}

impl AnkiSyncConfig {
    pub fn load(conn: &Connection) -> Result<Self, DbError> {
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![ANKI_CONFIG_KEY],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(json_str) => serde_json::from_str::<Self>(&json_str)
                .map_err(|e| DbError::Validation(format!("Invalid anki_sync_config: {e}"))),
            None => Ok(Self::default()),
        }
    }

    pub fn save(&self, conn: &Connection, device_id: &str) -> Result<(), DbError> {
        let mut normalized = self.clone();
        normalized.endpoint = validate_anki_endpoint(&self.endpoint)?;
        let json_str = serde_json::to_string(&normalized)
            .map_err(|e| DbError::Validation(format!("Failed to serialize anki_sync_config: {e}")))?;
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               updated_at = excluded.updated_at,
               updated_by_device_id = excluded.updated_by_device_id",
            params![ANKI_CONFIG_KEY, json_str, now, device_id],
        )?;
        Ok(())
    }

    pub fn save_preserving_sync_time(
        &self,
        conn: &Connection,
        device_id: &str,
    ) -> Result<(), DbError> {
        let existing = Self::load(conn)?;
        let mut next = self.clone();
        next.last_synced_at_ms = existing.last_synced_at_ms;
        next.save(conn, device_id)
    }
}

#[derive(Debug, Clone)]
pub struct AnkiNoteInput {
    pub note_id: i64,
    pub model_name: String,
    pub fields: BTreeMap<String, String>,
    pub tags: Vec<String>,
    pub mod_time: i64,
}

#[derive(Debug, Clone)]
pub struct AnkiCardInput {
    pub card_id: i64,
    pub note_id: i64,
    pub deck_name: String,
    pub queue: i64,
    pub card_type: i64,
    pub interval_days: i64,
    pub factor: i64,
    pub reps: i64,
    pub lapses: i64,
}

#[derive(Debug, Clone)]
pub struct AnkiReviewInput {
    pub review_id: String,
    pub card_id: i64,
    pub note_id: i64,
    pub review_time_ms: i64,
    pub ease: i64,
    pub interval_days: i64,
    pub last_interval_days: i64,
    pub time_taken_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnkiSyncResult {
    pub notes_synced: usize,
    pub cards_synced: usize,
    pub reviews_synced: usize,
    pub words_linked: usize,
    pub synced_at_ms: i64,
}

pub fn apply_anki_mirror_batch_conn(
    conn: &mut Connection,
    notes: &[AnkiNoteInput],
    cards: &[AnkiCardInput],
    reviews: &[AnkiReviewInput],
    cfg: &AnkiSyncConfig,
    now_ms: i64,
    prune_missing: bool,
) -> Result<AnkiSyncResult, DbError> {
    let allowlist: HashSet<String> = cfg
        .word_fields
        .iter()
        .chain(cfg.sentence_fields.iter())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let word_fields_lower: Vec<String> = cfg
        .word_fields
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let tx = conn.transaction()?;

    let mut note_stmt = tx.prepare(
        "INSERT INTO anki_notes (note_id, model_name, fields_json, tags_json, mod_time, synced_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(note_id) DO UPDATE SET
           model_name = excluded.model_name,
           fields_json = excluded.fields_json,
           tags_json = excluded.tags_json,
           mod_time = excluded.mod_time,
           synced_at = excluded.synced_at",
    )?;
    let mut clear_links_stmt = tx.prepare("DELETE FROM word_anki_links WHERE note_id = ?1")?;
    let mut find_word_stmt = tx.prepare("SELECT id FROM words WHERE headword = ?1")?;
    let mut link_stmt = tx.prepare(
        "INSERT OR IGNORE INTO word_anki_links (word_id, note_id) VALUES (?1, ?2)",
    )?;

    let mut words_linked = 0usize;
    for note in notes {
        let mut filtered = BTreeMap::new();
        for (k, v) in &note.fields {
            if allowlist.is_empty() || allowlist.contains(&k.to_ascii_lowercase()) {
                filtered.insert(k.clone(), v.clone());
            }
        }
        let fields_json = serde_json::to_string(&filtered).unwrap_or_else(|_| "{}".to_string());
        let tags_json = serde_json::to_string(&note.tags).unwrap_or_else(|_| "[]".to_string());

        note_stmt.execute(params![
            note.note_id,
            note.model_name,
            fields_json,
            tags_json,
            note.mod_time,
            now_ms,
        ])?;

        clear_links_stmt.execute(params![note.note_id])?;

        // Resolve headword from configured word_fields in priority order.
        let mut headword = String::new();
        for wf in &word_fields_lower {
            if let Some((_, val)) = note
                .fields
                .iter()
                .find(|(k, _)| k.to_ascii_lowercase() == *wf)
            {
                let cleaned = strip_anki_html_headword(val);
                if !cleaned.is_empty() {
                    headword = cleaned;
                    break;
                }
            }
        }

        if !headword.is_empty() {
            let word_ids: Vec<i64> = find_word_stmt
                .query_map(params![headword], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for wid in word_ids {
                words_linked += link_stmt.execute(params![wid, note.note_id])?;
            }
        }
    }
    drop(link_stmt);
    drop(find_word_stmt);
    drop(clear_links_stmt);
    drop(note_stmt);

    let mut card_stmt = tx.prepare(
        "INSERT INTO anki_cards (card_id, note_id, deck_name, queue, card_type, interval_days, factor, reps, lapses, synced_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(card_id) DO UPDATE SET
           note_id = excluded.note_id,
           deck_name = excluded.deck_name,
           queue = excluded.queue,
           card_type = excluded.card_type,
           interval_days = excluded.interval_days,
           factor = excluded.factor,
           reps = excluded.reps,
           lapses = excluded.lapses,
           synced_at = excluded.synced_at",
    )?;
    for card in cards {
        card_stmt.execute(params![
            card.card_id,
            card.note_id,
            card.deck_name,
            card.queue,
            card.card_type,
            card.interval_days,
            card.factor,
            card.reps,
            card.lapses,
            now_ms,
        ])?;
    }
    drop(card_stmt);

    let mut rev_stmt = tx.prepare(
        "INSERT OR IGNORE INTO anki_reviews (
            review_id, card_id, note_id, review_time_ms, ease, interval_days, last_interval_days, time_taken_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for rev in reviews {
        rev_stmt.execute(params![
            rev.review_id,
            rev.card_id,
            rev.note_id,
            rev.review_time_ms,
            rev.ease,
            rev.interval_days,
            rev.last_interval_days,
            rev.time_taken_ms,
        ])?;
    }
    drop(rev_stmt);

    if prune_missing {
        let kept_notes: HashSet<i64> = notes.iter().map(|n| n.note_id).collect();
        let existing_notes: Vec<i64> = tx
            .prepare("SELECT note_id FROM anki_notes")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut del_note = tx.prepare("DELETE FROM anki_notes WHERE note_id = ?1")?;
        for nid in existing_notes {
            if !kept_notes.contains(&nid) {
                del_note.execute(params![nid])?;
            }
        }

        let kept_cards: HashSet<i64> = cards.iter().map(|c| c.card_id).collect();
        let existing_cards: Vec<i64> = tx
            .prepare("SELECT card_id FROM anki_cards")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut del_card = tx.prepare("DELETE FROM anki_cards WHERE card_id = ?1")?;
        for cid in existing_cards {
            if !kept_cards.contains(&cid) {
                del_card.execute(params![cid])?;
            }
        }
    }

    // Preserve in_anki = 1 for locally mined words even if an Anki note link was removed.
    tx.execute(
        "UPDATE words SET in_anki = 1
         WHERE in_anki = 0 AND EXISTS (SELECT 1 FROM mining_events me WHERE me.word_id = words.id)",
        [],
    )?;

    tx.commit()?;

    Ok(AnkiSyncResult {
        notes_synced: notes.len(),
        cards_synced: cards.len(),
        reviews_synced: reviews.len(),
        words_linked,
        synced_at_ms: now_ms,
    })
}

async fn anki_rpc(
    client: &reqwest::Client,
    endpoint: &str,
    action: &str,
    params_val: Value,
) -> Result<Value, DbError> {
    let payload = json!({
        "action": action,
        "version": 6,
        "params": params_val,
    });
    let body_str = serde_json::to_string(&payload)
        .map_err(|e| DbError::Validation(format!("Failed to serialize AnkiConnect payload: {e}")))?;
    let resp = client
        .post(endpoint)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body_str)
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("AnkiConnect request '{action}' failed: {e}")))?;

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| DbError::Validation(format!("AnkiConnect response read failed for '{action}': {e}")))?;
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|e| DbError::Validation(format!("AnkiConnect invalid JSON for '{action}': {e}")))?;

    if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
        return Err(DbError::Validation(format!(
            "AnkiConnect '{action}' error: {err}"
        )));
    }
    Ok(val.get("result").cloned().unwrap_or(Value::Null))
}

pub async fn sync_anki_mirror(
    db: &DbHandle,
    client: &reqwest::Client,
) -> Result<AnkiSyncResult, DbError> {
    let mut cfg = db.read(AnkiSyncConfig::load).await?;
    cfg.endpoint = validate_anki_endpoint(&cfg.endpoint)?;
    let query = if cfg.deck_filter.trim().is_empty() {
        "deck:*".to_string()
    } else {
        format!("deck:\"{}\"", cfg.deck_filter.trim())
    };

    let note_ids_val = anki_rpc(client, &cfg.endpoint, "findNotes", json!({ "query": query })).await?;
    let note_ids: Vec<i64> = note_ids_val
        .as_array()
        .map(|arr| arr.iter().filter_map(|v| v.as_i64()).collect())
        .unwrap_or_default();

    let mut notes = Vec::with_capacity(note_ids.len());
    for chunk in note_ids.chunks(500) {
        let info = anki_rpc(client, &cfg.endpoint, "notesInfo", json!({ "notes": chunk })).await?;
        if let Some(arr) = info.as_array() {
            for item in arr {
                let Some(note_id) = item.get("noteId").and_then(|v| v.as_i64()) else {
                    continue;
                };
                let model_name = item
                    .get("modelName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let mod_time = item.get("mod").and_then(|v| v.as_i64()).unwrap_or(0);
                let tags = item
                    .get("tags")
                    .and_then(|v| v.as_array())
                    .map(|t| {
                        t.iter()
                            .filter_map(|s| s.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut fields = BTreeMap::new();
                if let Some(f_obj) = item.get("fields").and_then(|v| v.as_object()) {
                    for (k, v) in f_obj {
                        if let Some(val_str) = v.get("value").and_then(|s| s.as_str()) {
                            fields.insert(k.clone(), val_str.to_string());
                        }
                    }
                }
                notes.push(AnkiNoteInput {
                    note_id,
                    model_name,
                    fields,
                    tags,
                    mod_time,
                });
            }
        }
    }

    let card_ids_val = anki_rpc(client, &cfg.endpoint, "findCards", json!({ "query": query })).await?;
    let card_ids: Vec<i64> = card_ids_val
        .as_array()
        .map(|arr| arr.iter().filter_map(|v| v.as_i64()).collect())
        .unwrap_or_default();

    let mut cards = Vec::with_capacity(card_ids.len());
    let mut card_to_note = std::collections::HashMap::with_capacity(card_ids.len());
    for chunk in card_ids.chunks(500) {
        let info = anki_rpc(client, &cfg.endpoint, "cardsInfo", json!({ "cards": chunk })).await?;
        if let Some(arr) = info.as_array() {
            for item in arr {
                let Some(card_id) = item.get("cardId").and_then(|v| v.as_i64()) else {
                    continue;
                };
                let Some(note_id) = item.get("note").and_then(|v| v.as_i64()) else {
                    continue;
                };
                card_to_note.insert(card_id, note_id);
                cards.push(AnkiCardInput {
                    card_id,
                    note_id,
                    deck_name: item
                        .get("deckName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    queue: item.get("queue").and_then(|v| v.as_i64()).unwrap_or(0),
                    card_type: item.get("type").and_then(|v| v.as_i64()).unwrap_or(0),
                    interval_days: item.get("interval").and_then(|v| v.as_i64()).unwrap_or(0),
                    factor: item.get("factor").and_then(|v| v.as_i64()).unwrap_or(0),
                    reps: item.get("reps").and_then(|v| v.as_i64()).unwrap_or(0),
                    lapses: item.get("lapses").and_then(|v| v.as_i64()).unwrap_or(0),
                });
            }
        }
    }

    let mut reviews = Vec::new();
    for chunk in card_ids.chunks(100) {
        let rev_res = anki_rpc(
            client,
            &cfg.endpoint,
            "getReviewsOfCards",
            json!({ "cards": chunk }),
        )
        .await?;
        if let Value::Object(map) = rev_res {
            for (card_id_str, arr_val) in map {
                let Ok(card_id) = card_id_str.parse::<i64>() else {
                    continue;
                };
                let note_id = card_to_note.get(&card_id).copied().unwrap_or(0);
                if let Some(arr) = arr_val.as_array() {
                    for r in arr {
                        let rev_time = r.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                        if rev_time <= 0 {
                            continue;
                        }
                        reviews.push(AnkiReviewInput {
                            review_id: format!("{card_id}:{rev_time}"),
                            card_id,
                            note_id,
                            review_time_ms: rev_time,
                            ease: r.get("ease").and_then(|v| v.as_i64()).unwrap_or(0),
                            interval_days: r.get("ivl").and_then(|v| v.as_i64()).unwrap_or(0),
                            last_interval_days: r.get("lastIvl").and_then(|v| v.as_i64()).unwrap_or(0),
                            time_taken_ms: r.get("time").and_then(|v| v.as_i64()).unwrap_or(0),
                        });
                    }
                }
            }
        }
    }

    let now_ms = chrono::Utc::now().timestamp_millis();
    let device_id = db.device_id().to_string();
    cfg.last_synced_at_ms = Some(now_ms);
    let cfg_clone = cfg.clone();

    db.write_internal(DbPriority::Low, move |conn| {
        let res = apply_anki_mirror_batch_conn(conn, &notes, &cards, &reviews, &cfg_clone, now_ms, true)?;
        cfg_clone.save(conn, &device_id)?;
        Ok(res)
    })
    .await
}

pub fn spawn_anki_background_sync(db: DbHandle) {
    tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
        loop {
            interval.tick().await;
            let Ok(cfg) = db.read(AnkiSyncConfig::load).await else {
                continue;
            };
            if !cfg.enabled {
                continue;
            }
            let now = chrono::Utc::now().timestamp_millis();
            let last = cfg.last_synced_at_ms.unwrap_or(0);
            if now - last >= 86_400_000 {
                let _ = sync_anki_mirror(&db, &client).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn anki_mirror_filters_allowlisted_fields_and_triggers_in_anki() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        db.write_internal(DbPriority::Low, |conn| {
            conn.execute(
                "INSERT INTO words (headword, reading, pos) VALUES ('図書館', 'としょかん', '名詞')",
                [],
            )?;

            let mut fields = BTreeMap::new();
            fields.insert(
                "Word".to_string(),
                "<ruby>図<rt>と</rt>書<rt>しょ</rt>館<rt>かん</rt></ruby>".to_string(),
            );
            fields.insert("Sentence".to_string(), "図書館へ行く。".to_string());
            fields.insert("HugeAudioBlob".to_string(), "ignored-field".to_string());

            let cfg = AnkiSyncConfig::default();
            let res = apply_anki_mirror_batch_conn(
                conn,
                &[AnkiNoteInput {
                    note_id: 101,
                    model_name: "Lapis".into(),
                    fields,
                    tags: vec!["anime".into()],
                    mod_time: 100,
                }],
                &[AnkiCardInput {
                    card_id: 201,
                    note_id: 101,
                    deck_name: "Japanese::Mining".into(),
                    queue: 2,
                    card_type: 2,
                    interval_days: 30,
                    factor: 2500,
                    reps: 5,
                    lapses: 0,
                }],
                &[AnkiReviewInput {
                    review_id: "201:1000".into(),
                    card_id: 201,
                    note_id: 101,
                    review_time_ms: 1000,
                    ease: 3,
                    interval_days: 30,
                    last_interval_days: 10,
                    time_taken_ms: 4000,
                }],
                &cfg,
                5000,
                false,
            )?;

            assert_eq!(res.words_linked, 1);
            let in_anki: i64 = conn.query_row(
                "SELECT in_anki FROM words WHERE headword = '図書館'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(in_anki, 1);

            let stored_fields: String = conn.query_row(
                "SELECT fields_json FROM anki_notes WHERE note_id = 101",
                [],
                |r| r.get(0),
            )?;
            assert!(stored_fields.contains("Word"));
            assert!(stored_fields.contains("Sentence"));
            assert!(!stored_fields.contains("HugeAudioBlob"));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[test]
    fn validate_anki_endpoint_allows_loopback_http_only() {
        assert_eq!(
            validate_anki_endpoint("http://localhost:8765/").unwrap(),
            "http://localhost:8765"
        );
        assert_eq!(
            validate_anki_endpoint("http://127.0.0.1:8765").unwrap(),
            "http://127.0.0.1:8765"
        );
        assert_eq!(
            validate_anki_endpoint("http://[::1]:8765").unwrap(),
            "http://[::1]:8765"
        );
        assert!(validate_anki_endpoint("https://127.0.0.1:8765").is_err());
        assert!(validate_anki_endpoint("http://169.254.169.254/latest").is_err());
        assert!(validate_anki_endpoint("http://example.com:8765").is_err());
        assert!(validate_anki_endpoint("http://user:pass@127.0.0.1:8765").is_err());
        assert!(validate_anki_endpoint("http://127.0.0.1:8765/api").is_err());
    }

    #[tokio::test]
    async fn anki_mirror_prunes_deleted_notes_and_preserves_sync_timestamp() {
        let dir = tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();

        db.write_internal(DbPriority::Low, |conn| {
            conn.execute(
                "INSERT INTO words (headword, reading, pos) VALUES ('山', 'やま', '名詞')",
                [],
            )?;
            let mut cfg = AnkiSyncConfig {
                last_synced_at_ms: Some(123_456),
                ..AnkiSyncConfig::default()
            };
            cfg.save(conn, "dev")?;

            // Saving config from UI must preserve last_synced_at_ms
            cfg.last_synced_at_ms = None;
            cfg.enabled = true;
            cfg.save_preserving_sync_time(conn, "dev")?;
            let loaded = AnkiSyncConfig::load(conn)?;
            assert_eq!(loaded.last_synced_at_ms, Some(123_456));
            assert!(loaded.enabled);

            // Sync note 1 for 山 -> in_anki becomes 1
            let mut fields = BTreeMap::new();
            fields.insert("Word".into(), "山".into());
            apply_anki_mirror_batch_conn(
                conn,
                &[AnkiNoteInput {
                    note_id: 1,
                    model_name: "Lapis".into(),
                    fields,
                    tags: vec![],
                    mod_time: 10,
                }],
                &[],
                &[],
                &loaded,
                1000,
                true,
            )?;
            let in_anki: i64 = conn.query_row(
                "SELECT in_anki FROM words WHERE headword = '山'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(in_anki, 1);

            // Prune sync with empty note list -> note 1 removed, trg_word_anki_del resets in_anki = 0
            apply_anki_mirror_batch_conn(conn, &[], &[], &[], &loaded, 2000, true)?;
            let in_anki_after: i64 = conn.query_row(
                "SELECT in_anki FROM words WHERE headword = '山'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(in_anki_after, 0);
            Ok(())
        })
        .await
        .unwrap();
    }
}
