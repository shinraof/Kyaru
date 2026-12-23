use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::time::Duration;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::{Host, Url};

use crate::anki::{validate_anki_endpoint, AnkiSyncConfig};
use crate::db::error::DbError;
use crate::db::priority_writer::DbHandle;
use crate::telemetry::runtime::{MiningEventInput, TelemetryRuntime};

pub const DEFAULT_DICTIONARY_ENDPOINT: &str = "http://127.0.0.1:19633";
pub const DEFAULT_EMBEDDED_HACHIDORI_PORT: u16 = 19638;
const DICTIONARY_CONFIG_SETTING_KEY: &str = "dictionary_config_v1";

fn loopback_client() -> Result<&'static reqwest::Client, DbError> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    let res = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|e| e.to_string())
    });
    match res {
        Ok(c) => Ok(c),
        Err(msg) => Err(DbError::Validation(format!(
            "Failed to initialize dictionary HTTP client: {msg}"
        ))),
    }
}

pub fn validate_dictionary_endpoint(raw: &str) -> Result<String, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DbError::Validation(
            "Dictionary API endpoint cannot be empty".into(),
        ));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| DbError::Validation(format!("Invalid dictionary endpoint URL: {e}")))?;
    if parsed.scheme() != "http" {
        return Err(DbError::Validation(
            "Dictionary API endpoint must use http:// on loopback".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(DbError::Validation(
            "Dictionary API endpoint must not contain credentials".into(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(DbError::Validation(
            "Dictionary API endpoint must not contain a query or fragment".into(),
        ));
    }
    let is_loopback = match parsed.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if !is_loopback {
        return Err(DbError::Validation(
            "Dictionary API endpoint must point to localhost / 127.0.0.1 / ::1".into(),
        ));
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

fn default_dictionary_mode() -> String {
    "relay".to_string()
}

fn default_embedded_port() -> u16 {
    DEFAULT_EMBEDDED_HACHIDORI_PORT
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryConfig {
    pub enabled: bool,
    #[serde(default = "default_dictionary_mode")]
    pub mode: String,
    #[serde(default = "default_embedded_port")]
    pub embedded_port: u16,
    pub endpoint: String,
    pub scan_length: usize,
    pub trigger_mode: String,
    #[serde(default)]
    pub anki_deck: String,
    #[serde(default)]
    pub anki_model: String,
}

impl Default for DictionaryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: default_dictionary_mode(),
            embedded_port: default_embedded_port(),
            endpoint: DEFAULT_DICTIONARY_ENDPOINT.to_string(),
            scan_length: 16,
            trigger_mode: "shift_hover".to_string(),
            anki_deck: String::new(),
            anki_model: String::new(),
        }
    }
}

fn normalize_dictionary_mode(mode: &str) -> String {
    match mode.trim() {
        "embedded" => "embedded".to_string(),
        _ => "relay".to_string(),
    }
}

fn normalize_embedded_port(port: u16) -> u16 {
    if port == 0 {
        DEFAULT_EMBEDDED_HACHIDORI_PORT
    } else {
        port.clamp(1024, 65535)
    }
}

fn normalize_trigger_mode(mode: &str) -> String {
    match mode.trim() {
        "shift_hover" | "alt_hover" | "ctrl_hover" | "hover" | "click" => mode.trim().to_string(),
        _ => "shift_hover".to_string(),
    }
}

impl DictionaryConfig {
    pub fn load(conn: &Connection) -> Result<Self, DbError> {
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![DICTIONARY_CONFIG_SETTING_KEY],
                |r| r.get(0),
            )
            .ok();
        let mut cfg = raw
            .and_then(|s| serde_json::from_str::<DictionaryConfig>(&s).ok())
            .unwrap_or_default();
        cfg.mode = normalize_dictionary_mode(&cfg.mode);
        cfg.embedded_port = normalize_embedded_port(cfg.embedded_port);
        cfg.scan_length = cfg.scan_length.clamp(4, 64);
        cfg.trigger_mode = normalize_trigger_mode(&cfg.trigger_mode);
        Ok(cfg)
    }

    pub fn save(&self, conn: &Connection, device_id: &str) -> Result<Self, DbError> {
        let mode = normalize_dictionary_mode(&self.mode);
        let embedded_port = normalize_embedded_port(self.embedded_port);
        let endpoint = if mode == "embedded" && self.endpoint.trim().is_empty() {
            DEFAULT_DICTIONARY_ENDPOINT.to_string()
        } else {
            validate_dictionary_endpoint(&self.endpoint)?
        };
        let trigger_mode = normalize_trigger_mode(&self.trigger_mode);
        let sanitized = Self {
            enabled: self.enabled,
            mode,
            embedded_port,
            endpoint,
            scan_length: self.scan_length.clamp(4, 64),
            trigger_mode,
            anki_deck: self.anki_deck.trim().to_string(),
            anki_model: self.anki_model.trim().to_string(),
        };
        let json = serde_json::to_string(&sanitized)
            .map_err(|e| DbError::Validation(format!("Failed to serialize dictionary config: {e}")))?;
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               updated_at = excluded.updated_at,
               updated_by_device_id = excluded.updated_by_device_id",
            params![DICTIONARY_CONFIG_SETTING_KEY, json, now, device_id],
        )?;
        Ok(sanitized)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryPackageInfo {
    pub id: String,
    pub title: String,
    pub revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryStatus {
    pub connected: bool,
    pub endpoint: String,
    pub version: Option<String>,
    pub dictionaries: Vec<DictionaryPackageInfo>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryPitchAccent {
    pub dictionary: String,
    pub positions: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryFrequency {
    pub dictionary: String,
    pub display_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryDefinitionGroup {
    pub dictionary: String,
    pub tags: Vec<String>,
    pub glosses: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryEntry {
    pub headword: String,
    pub reading: String,
    pub deinflection_trace: Vec<String>,
    pub tags: Vec<String>,
    pub pitch_accents: Vec<DictionaryPitchAccent>,
    pub frequencies: Vec<DictionaryFrequency>,
    pub definitions: Vec<DictionaryDefinitionGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryLookupResponse {
    pub query: String,
    pub matched_length: usize,
    pub entries: Vec<DictionaryEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryLookupRequest {
    pub text: String,
    #[serde(default)]
    pub scan_length: Option<usize>,
    #[serde(default)]
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryMineInput {
    pub headword: String,
    #[serde(default)]
    pub reading: Option<String>,
    #[serde(default)]
    pub glossary: Option<String>,
    #[serde(default)]
    pub sentence: Option<String>,
    #[serde(default)]
    pub pitch_accent: Option<String>,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub unit_uid: Option<String>,
    #[serde(default)]
    pub source_title: Option<String>,
    #[serde(default)]
    pub screenshot_data_url: Option<String>,
    #[serde(default)]
    pub screenshot_filename: Option<String>,
    #[serde(default)]
    pub audio_data_url: Option<String>,
    #[serde(default)]
    pub audio_filename: Option<String>,
    #[serde(default)]
    pub picture_field: Option<String>,
    #[serde(default)]
    pub sentence_audio_field: Option<String>,
    #[serde(default)]
    pub sentence_field: Option<String>,
    #[serde(default)]
    pub deck_name: Option<String>,
    #[serde(default)]
    pub model_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryMineResult {
    pub anki_note_id: i64,
    pub deck_name: String,
    pub model_name: String,
    pub headword: String,
    pub has_audio: bool,
    pub has_screenshot: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLastAnkiCardInput {
    #[serde(default)]
    pub sentence: Option<String>,
    #[serde(default)]
    pub screenshot_data_url: Option<String>,
    #[serde(default)]
    pub screenshot_filename: Option<String>,
    #[serde(default)]
    pub audio_data_url: Option<String>,
    #[serde(default)]
    pub audio_filename: Option<String>,
    #[serde(default)]
    pub overwrite: Option<bool>,
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub unit_uid: Option<String>,
    #[serde(default)]
    pub source_title: Option<String>,
    #[serde(default)]
    pub picture_field: Option<String>,
    #[serde(default)]
    pub sentence_audio_field: Option<String>,
    #[serde(default)]
    pub sentence_field: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLastAnkiCardResult {
    pub anki_note_id: i64,
    pub headword: String,
    pub updated_fields: Vec<String>,
    pub has_audio: bool,
    pub has_screenshot: bool,
}

// =========================================================================
// Structured-content flattening (Yomitan / Hachidori glossary JSON)
// =========================================================================

fn collect_structured_text(val: &Value, out: &mut String) {
    match val {
        Value::String(s) => out.push_str(s),
        Value::Array(arr) => {
            for (i, item) in arr.iter().enumerate() {
                let before = out.len();
                collect_structured_text(item, out);
                if i + 1 < arr.len() && out.len() > before && !out.ends_with('\n') && !out.ends_with(' ') {
                    // Add gentle separator between sibling blocks when appropriate
                    if item.is_object() {
                        let tag = item.get("tag").and_then(|t| t.as_str()).unwrap_or("");
                        if matches!(tag, "li" | "div" | "p" | "tr") {
                            out.push('\n');
                        }
                    }
                }
            }
        }
        Value::Object(map) => {
            if let Some(tag) = map.get("tag").and_then(|v| v.as_str()) {
                if tag == "br" {
                    out.push('\n');
                    return;
                }
                if tag == "rt" || tag == "rp" {
                    // Skip ruby reading annotations when flattening definition glosses
                    return;
                }
            }
            if let Some(kind) = map.get("type").and_then(|v| v.as_str()) {
                if kind == "structured-content" {
                    if let Some(content) = map.get("content") {
                        collect_structured_text(content, out);
                    }
                    return;
                }
                if kind == "text" {
                    if let Some(text) = map.get("text").and_then(|v| v.as_str()) {
                        out.push_str(text);
                    }
                    return;
                }
            }
            if let Some(content) = map.get("content") {
                collect_structured_text(content, out);
            }
        }
        _ => {}
    }
}

fn flatten_glossary_entries(entries: &[Value]) -> Vec<String> {
    let mut glosses = Vec::new();
    for entry in entries {
        let mut buf = String::new();
        collect_structured_text(entry, &mut buf);
        for line in buf.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !glosses.iter().any(|g| g == trimmed) {
                glosses.push(trimmed.to_string());
            }
        }
    }
    glosses
}

fn parse_term_entries_response(query: &str, payload: &Value) -> DictionaryLookupResponse {
    let Some(results) = payload.get("results").and_then(|v| v.as_array()) else {
        return DictionaryLookupResponse {
            query: query.to_string(),
            matched_length: 0,
            entries: Vec::new(),
        };
    };
    let Some(first_result) = results.first() else {
        return DictionaryLookupResponse {
            query: query.to_string(),
            matched_length: 0,
            entries: Vec::new(),
        };
    };

    let matched_length = first_result
        .get("originalTextLength")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;

    let raw_entries = first_result
        .get("dictionaryEntries")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut entries = Vec::new();
    for raw in raw_entries.into_iter().take(12) {
        let headword_obj = raw
            .get("headwords")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first());
        let headword = headword_obj
            .and_then(|h| h.get("term"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if headword.is_empty() {
            continue;
        }
        let reading = headword_obj
            .and_then(|h| h.get("reading"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        let mut tags_set = BTreeSet::new();
        if let Some(hw_tags) = headword_obj
            .and_then(|h| h.get("tags"))
            .and_then(|v| v.as_array())
        {
            for t in hw_tags {
                if let Some(name) = t.get("name").and_then(|v| v.as_str()) {
                    let clean = name.trim();
                    if !clean.is_empty() {
                        tags_set.insert(clean.to_string());
                    }
                }
            }
        }

        let mut deinflection_trace = Vec::new();
        if let Some(chains) = raw
            .get("inflectionRuleChainCandidates")
            .and_then(|v| v.as_array())
        {
            if let Some(first_chain) = chains.first() {
                if let Some(rules) = first_chain.get("inflectionRules").and_then(|v| v.as_array()) {
                    for rule in rules {
                        if let Some(name) = rule.get("name").and_then(|v| v.as_str()) {
                            let clean = name.trim();
                            if !clean.is_empty() {
                                deinflection_trace.push(clean.to_string());
                            }
                        }
                    }
                }
            }
        }

        let mut pitch_accents = Vec::new();
        if let Some(prons) = raw.get("pronunciations").and_then(|v| v.as_array()) {
            for group in prons {
                let dict_name = group
                    .get("dictionary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Pitch")
                    .to_string();
                let mut positions = Vec::new();
                if let Some(items) = group.get("pronunciations").and_then(|v| v.as_array()) {
                    for p in items {
                        if p.get("type").and_then(|v| v.as_str()) == Some("pitch-accent") {
                            if let Some(pos) = p.get("positions").and_then(|v| v.as_i64()) {
                                if !positions.contains(&pos) {
                                    positions.push(pos);
                                }
                            }
                        }
                    }
                }
                if !positions.is_empty() {
                    pitch_accents.push(DictionaryPitchAccent {
                        dictionary: dict_name,
                        positions,
                    });
                }
            }
        }

        let mut frequencies = Vec::new();
        if let Some(freqs) = raw.get("frequencies").and_then(|v| v.as_array()) {
            for f in freqs {
                let dict_name = f
                    .get("dictionary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Freq")
                    .to_string();
                let disp = f
                    .get("displayValue")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(ToString::to_string)
                    .or_else(|| {
                        f.get("frequency")
                            .and_then(|v| v.as_i64())
                            .map(|n| format!("#{n}"))
                    });
                if let Some(display_value) = disp {
                    frequencies.push(DictionaryFrequency {
                        dictionary: dict_name,
                        display_value,
                    });
                }
            }
        }

        let mut definitions = Vec::new();
        if let Some(defs) = raw.get("definitions").and_then(|v| v.as_array()) {
            for d in defs {
                let dict_name = d
                    .get("dictionary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Dictionary")
                    .to_string();
                let def_tags: Vec<String> = d
                    .get("tags")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|t| t.get("name").and_then(|v| v.as_str()))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let raw_gloss_list = d
                    .get("entries")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let glosses = flatten_glossary_entries(&raw_gloss_list);
                if !glosses.is_empty() {
                    definitions.push(DictionaryDefinitionGroup {
                        dictionary: dict_name,
                        tags: def_tags,
                        glosses,
                    });
                }
            }
        }

        entries.push(DictionaryEntry {
            headword,
            reading,
            deinflection_trace,
            tags: tags_set.into_iter().collect(),
            pitch_accents,
            frequencies,
            definitions,
        });
    }

    DictionaryLookupResponse {
        query: query.to_string(),
        matched_length,
        entries,
    }
}

// =========================================================================
// Async Relay Client Calls
// =========================================================================

async fn post_json(
    client: &reqwest::Client,
    url: &str,
    payload: &Value,
) -> Result<reqwest::Response, reqwest::Error> {
    let body = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
}

async fn read_json(resp: reqwest::Response) -> Result<Value, String> {
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string())
}

pub async fn test_dictionary_connection(endpoint_raw: &str) -> Result<DictionaryStatus, DbError> {
    let endpoint = validate_dictionary_endpoint(endpoint_raw)?;
    let client = loopback_client()?;

    let ver_url = format!("{endpoint}/yomitanVersion");
    let resp = match post_json(client, &ver_url, &json!({})).await {
        Ok(r) => r,
        Err(e) => {
            return Ok(DictionaryStatus {
                connected: false,
                endpoint,
                version: None,
                dictionaries: Vec::new(),
                error: Some(format!(
                    "Could not reach Hachidori Relay / Yomitan API: {e}"
                )),
            });
        }
    };

    if !resp.status().is_success() {
        return Ok(DictionaryStatus {
            connected: false,
            endpoint,
            version: None,
            dictionaries: Vec::new(),
            error: Some(format!("HTTP {} from dictionary API", resp.status())),
        });
    }

    let ver_json: Value = read_json(resp).await.unwrap_or_else(|_| json!({}));
    let version = ver_json
        .get("version")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    // Best-effort list installed dictionaries (supported by Hachidori Relay v0.0.6+)
    let mut dictionaries = Vec::new();
    let dicts_url = format!("{endpoint}/dictionaries");
    if let Ok(dr) = client.get(&dicts_url).send().await {
        if dr.status().is_success() {
            if let Ok(dj) = read_json(dr).await {
                if let Some(arr) = dj.get("dictionaries").and_then(|v| v.as_array()) {
                    for d in arr {
                        let title = d
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if title.is_empty() {
                            continue;
                        }
                        let id = d
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&title)
                            .to_string();
                        let revision = d
                            .get("revision")
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string);
                        dictionaries.push(DictionaryPackageInfo {
                            id,
                            title,
                            revision,
                        });
                    }
                }
            }
        }
    }

    Ok(DictionaryStatus {
        connected: true,
        endpoint,
        version,
        dictionaries,
        error: None,
    })
}

pub async fn lookup_dictionary_terms(
    endpoint_raw: &str,
    text: &str,
    scan_length: usize,
) -> Result<DictionaryLookupResponse, DbError> {
    let endpoint = validate_dictionary_endpoint(endpoint_raw)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(DictionaryLookupResponse {
            query: String::new(),
            matched_length: 0,
            entries: Vec::new(),
        });
    }
    let cap = scan_length.clamp(4, 64);
    let clipped: String = trimmed.chars().take(cap).collect();

    let client = loopback_client()?;
    let url = format!("{endpoint}/termEntries");
    let resp = post_json(client, &url, &json!({ "terms": [clipped] }))
        .await
        .map_err(|e| {
            DbError::Validation(format!(
                "Hachidori Relay / Yomitan API unreachable at {endpoint}: {e}"
            ))
        })?;

    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Dictionary API returned HTTP {}",
            resp.status()
        )));
    }

    let payload: Value = read_json(resp)
        .await
        .map_err(|e| DbError::Validation(format!("Invalid JSON from dictionary API: {e}")))?;

    Ok(parse_term_entries_response(&clipped, &payload))
}

async fn anki_invoke(endpoint: &str, action: &str, params: Value) -> Result<Value, DbError> {
    let client = loopback_client()?;
    let resp = post_json(
        client,
        endpoint,
        &json!({
            "action": action,
            "version": 6,
            "params": params,
        }),
    )
    .await
    .map_err(|e| DbError::Validation(format!("AnkiConnect unreachable at {endpoint}: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "AnkiConnect returned HTTP {}",
            resp.status()
        )));
    }
    let val: Value = read_json(resp)
        .await
        .map_err(|e| DbError::Validation(format!("Invalid AnkiConnect JSON: {e}")))?;
    if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
        return Err(DbError::Validation(format!("AnkiConnect error: {err}")));
    }
    Ok(val.get("result").cloned().unwrap_or(Value::Null))
}

pub async fn mine_dictionary_entry(
    db: &DbHandle,
    telemetry: &TelemetryRuntime,
    input: DictionaryMineInput,
) -> Result<DictionaryMineResult, DbError> {
    let headword = input.headword.trim().to_string();
    if headword.is_empty() {
        return Err(DbError::Validation("Headword cannot be empty".into()));
    }

    let (anki_cfg, dict_cfg) = db
        .read(|conn| {
            let a = AnkiSyncConfig::load(conn)?;
            let d = DictionaryConfig::load(conn)?;
            Ok((a, d))
        })
        .await?;

    let anki_endpoint = validate_anki_endpoint(&anki_cfg.endpoint)?;

    // Resolve deck & note model: explicit input > DictionaryConfig > Hachidori /ankiCardFormats > AnkiConnect first deck/model
    let mut deck_name = input
        .deck_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let s = dict_cfg.anki_deck.trim();
            (!s.is_empty()).then_some(s)
        })
        .map(ToString::to_string);
    let mut model_name = input
        .model_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let s = dict_cfg.anki_model.trim();
            (!s.is_empty()).then_some(s)
        })
        .map(ToString::to_string);

    if deck_name.is_none() || model_name.is_none() {
        if let Ok(dict_ep) = validate_dictionary_endpoint(&dict_cfg.endpoint) {
            if let Ok(client) = loopback_client() {
                if let Ok(r) =
                    post_json(client, &format!("{dict_ep}/ankiCardFormats"), &json!({})).await
                {
                    if r.status().is_success() {
                        if let Ok(v) = read_json(r).await {
                            if let Some(first_fmt) = v
                                .get("cardFormats")
                                .and_then(|c| c.as_array())
                                .and_then(|a| a.first())
                            {
                                if deck_name.is_none() {
                                    deck_name = first_fmt
                                        .get("deck")
                                        .and_then(|d| d.as_str())
                                        .filter(|s| !s.trim().is_empty())
                                        .map(ToString::to_string);
                                }
                                if model_name.is_none() {
                                    model_name = first_fmt
                                        .get("model")
                                        .and_then(|m| m.as_str())
                                        .filter(|s| !s.trim().is_empty())
                                        .map(ToString::to_string);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let final_deck = match deck_name {
        Some(d) => d,
        None => {
            let decks = anki_invoke(&anki_endpoint, "deckNames", json!({})).await?;
            decks
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_str())
                .map(ToString::to_string)
                .ok_or_else(|| {
                    DbError::Validation(
                        "No Anki deck configured. Set an Anki Deck in Settings → Reader & Import."
                            .into(),
                    )
                })?
        }
    };

    let final_model = match model_name {
        Some(m) => m,
        None => {
            let models = anki_invoke(&anki_endpoint, "modelNames", json!({})).await?;
            models
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_str())
                .map(ToString::to_string)
                .ok_or_else(|| {
                    DbError::Validation(
                        "No Anki note type configured. Set an Anki Note Type in Settings → Reader & Import."
                            .into(),
                    )
                })?
        }
    };

    // Inspect model fields so we populate matching field names cleanly.
    let field_names: Vec<String> = anki_invoke(
        &anki_endpoint,
        "modelFieldNames",
        json!({ "modelName": final_model }),
    )
    .await?
    .as_array()
    .map(|arr| {
        arr.iter()
            .filter_map(|v| v.as_str().map(ToString::to_string))
            .collect()
    })
    .unwrap_or_default();

    let reading = input.reading.as_deref().unwrap_or("").trim().to_string();
    let glossary = input.glossary.as_deref().unwrap_or("").trim().to_string();
    let sentence = input.sentence.as_deref().unwrap_or("").trim().to_string();
    let pitch = input.pitch_accent.as_deref().unwrap_or("").trim().to_string();

    let mut fields = serde_json::Map::new();
    let mut placed_word = false;
    let mut placed_glossary = false;
    for fname in &field_names {
        let lower = fname.to_ascii_lowercase();
        if !placed_word
            && (lower == "word"
                || lower == "expression"
                || lower == "front"
                || lower == "targetword"
                || lower == "vocab")
        {
            fields.insert(fname.clone(), Value::String(headword.clone()));
            placed_word = true;
        } else if lower == "reading" || lower == "kana" || lower == "furigana" {
            fields.insert(
                fname.clone(),
                Value::String(if reading.is_empty() {
                    headword.clone()
                } else {
                    reading.clone()
                }),
            );
        } else if !placed_glossary
            && (lower == "glossary"
                || lower == "meaning"
                || lower == "definition"
                || lower == "back"
                || lower == "selectiontext")
        {
            fields.insert(fname.clone(), Value::String(glossary.clone()));
            placed_glossary = true;
        } else if lower == "sentence" || lower == "context" || lower == "example" {
            fields.insert(fname.clone(), Value::String(sentence.clone()));
        } else if lower.contains("pitch") && !pitch.is_empty() {
            fields.insert(fname.clone(), Value::String(pitch.clone()));
        } else if (lower == "source" || lower == "notes")
            && input
                .source_title
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
        {
            fields.insert(
                fname.clone(),
                Value::String(input.source_title.as_deref().unwrap_or("").trim().to_string()),
            );
        }
    }
    if !placed_word {
        if let Some(first_field) = field_names.first() {
            fields.insert(first_field.clone(), Value::String(headword.clone()));
        } else {
            fields.insert("Front".to_string(), Value::String(headword.clone()));
        }
    }
    if !placed_glossary && !glossary.is_empty() {
        if let Some(second_field) = field_names.get(1) {
            fields
                .entry(second_field.clone())
                .or_insert_with(|| Value::String(glossary.clone()));
        } else {
            fields.insert("Back".to_string(), Value::String(glossary.clone()));
        }
    }

    let mut note = json!({
        "deckName": final_deck,
        "modelName": final_model,
        "fields": Value::Object(fields),
        "options": { "allowDuplicate": false },
        "tags": ["kyaru", "hachidori"],
    });

    let mut has_screenshot = false;
    let mut has_audio = false;
    let ts = chrono::Utc::now().timestamp_millis();

    let mining_cfg = db.read(crate::watch_mining::WatchMiningSettings::load).await.unwrap_or_default();
    let img_field = input
        .picture_field
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(mining_cfg.picture_field.as_deref())
        .and_then(|wanted| field_names.iter().find(|f| f.eq_ignore_ascii_case(wanted)))
        .or_else(|| {
            field_names.iter().find(|f| {
                let l = f.to_ascii_lowercase();
                l.contains("picture") || l.contains("image") || l.contains("screenshot")
            })
        })
        .cloned();

    if let Some((raw_data_url, target_field)) = input
        .screenshot_data_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .zip(img_field)
    {
        if let Some((meta, b64)) = raw_data_url.split_once("base64,") {
            let ext = if meta.contains("avif") { "avif" } else { "webp" };
            let filename = input
                .screenshot_filename
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("kyaru_{ts}.{ext}"));
            if let Ok(stored) = anki_invoke(
                &anki_endpoint,
                "storeMediaFile",
                json!({ "filename": filename, "data": b64 }),
            )
            .await
            {
                let final_name = stored
                    .as_str()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| filename.clone());
                if let Some(fields_obj) = note.get_mut("fields").and_then(|v| v.as_object_mut()) {
                    fields_obj.insert(
                        target_field,
                        Value::String(format!(r#"<img src="{final_name}">"#)),
                    );
                    has_screenshot = true;
                }
            }
        }
    }

    let audio_field = input
        .sentence_audio_field
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(mining_cfg.sentence_audio_field.as_deref())
        .and_then(|wanted| field_names.iter().find(|f| f.eq_ignore_ascii_case(wanted)))
        .or_else(|| {
            field_names.iter().find(|f| {
                let l = f.to_ascii_lowercase();
                l == "sentenceaudio" || l == "audio" || l.contains("sentenceaudio") || l.contains("sound")
            })
        })
        .cloned();

    if let Some((raw_audio_url, target_field)) = input
        .audio_data_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .zip(audio_field)
    {
        if let Some((meta, b64)) = raw_audio_url.split_once("base64,") {
            let ext = if meta.contains("opus") || meta.contains("ogg") {
                "opus"
            } else {
                "mp3"
            };
            let filename = input
                .audio_filename
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("kyaru_audio_{ts}.{ext}"));
            if let Ok(stored) = anki_invoke(
                &anki_endpoint,
                "storeMediaFile",
                json!({ "filename": filename, "data": b64 }),
            )
            .await
            {
                let final_name = stored
                    .as_str()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| filename.clone());
                if let Some(fields_obj) = note.get_mut("fields").and_then(|v| v.as_object_mut()) {
                    fields_obj.insert(target_field, Value::String(format!("[sound:{final_name}]")));
                    has_audio = true;
                }
            }
        }
    }

    if let Some(override_sent) = input
        .sentence_field
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(mining_cfg.sentence_field.as_deref())
    {
        if let Some(target_field) = field_names.iter().find(|f| f.eq_ignore_ascii_case(override_sent)) {
            if !sentence.is_empty() {
                if let Some(fields_obj) = note.get_mut("fields").and_then(|v| v.as_object_mut()) {
                    fields_obj.insert(target_field.clone(), Value::String(sentence.clone()));
                }
            }
        }
    }

    let added = anki_invoke(&anki_endpoint, "addNote", json!({ "note": note })).await?;
    let note_id = added.as_i64().ok_or_else(|| {
        DbError::Validation("AnkiConnect addNote did not return a note ID".into())
    })?;

    let _ = telemetry
        .ingest_mining(MiningEventInput {
            event_uid: None,
            work_uid: input.work_uid,
            title: input.source_title,
            variant: None,
            category: None,
            unit_uid: input.unit_uid,
            unit_number_label: None,
            reading_event_uid: None,
            lookup_event_uid: None,
            anki_note_id: Some(note_id),
            headword: headword.clone(),
            reading: (!reading.is_empty()).then_some(reading),
            has_audio,
            has_screenshot,
            timestamp_ms: None,
        })
        .await;

    Ok(DictionaryMineResult {
        anki_note_id: note_id,
        deck_name: final_deck,
        model_name: final_model,
        headword,
        has_audio,
        has_screenshot,
    })
}

/// GSM-style "Update Last Card": locates the most recently added Anki note,
/// stores cue audio + screenshot/animated AVIF via `storeMediaFile`, updates
/// matching note fields via `updateNoteFields` respecting overwrite mode, and
/// records a `MiningEvent`.
pub async fn update_last_anki_card(
    db: &DbHandle,
    telemetry: &TelemetryRuntime,
    input: UpdateLastAnkiCardInput,
) -> Result<UpdateLastAnkiCardResult, DbError> {
    let (anki_cfg, mining_cfg) = db
        .read(|conn| {
            Ok((
                AnkiSyncConfig::load(conn)?,
                crate::watch_mining::WatchMiningSettings::load(conn)?,
            ))
        })
        .await?;
    let anki_endpoint = validate_anki_endpoint(&anki_cfg.endpoint)?;

    // Prefer notes added today, fallback to all notes; pick highest note ID (most recent).
    let mut note_ids: Vec<i64> = anki_invoke(
        &anki_endpoint,
        "findNotes",
        json!({ "query": "added:1" }),
    )
    .await?
    .as_array()
    .map(|a| a.iter().filter_map(Value::as_i64).collect())
    .unwrap_or_default();

    if note_ids.is_empty() {
        note_ids = anki_invoke(
            &anki_endpoint,
            "findNotes",
            json!({ "query": "deck:*" }),
        )
        .await?
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    }

    let last_note_id = note_ids
        .into_iter()
        .max()
        .ok_or_else(|| DbError::NotFound("No Anki notes found to update".into()))?;

    let info_val = anki_invoke(
        &anki_endpoint,
        "notesInfo",
        json!({ "notes": [last_note_id] }),
    )
    .await?;
    let note_info = info_val
        .as_array()
        .and_then(|a| a.first())
        .ok_or_else(|| DbError::NotFound("AnkiConnect notesInfo returned empty result".into()))?;
    let fields_map = note_info
        .get("fields")
        .and_then(|v| v.as_object())
        .ok_or_else(|| DbError::Validation("Anki note is missing fields map".into()))?;
    let field_names: Vec<String> = fields_map.keys().cloned().collect();
    let existing_val = |name: &str| -> String {
        fields_map
            .get(name)
            .and_then(|v| v.get("value"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };

    let raw_headword = fields_map
        .get("Word")
        .or_else(|| fields_map.get("Expression"))
        .or_else(|| fields_map.get("TargetWord"))
        .or_else(|| fields_map.get("Front"))
        .or_else(|| fields_map.values().next())
        .and_then(|v| v.get("value"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let headword = crate::anki::strip_anki_html_headword(raw_headword);

    let overwrite = input
        .overwrite
        .unwrap_or(mining_cfg.update_last_card_overwrite);
    let ts = chrono::Utc::now().timestamp_millis();
    let mut updates = serde_json::Map::new();
    let mut has_audio = false;
    let mut has_screenshot = false;

    let sentence_target = input
        .sentence_field
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(mining_cfg.sentence_field.as_deref())
        .and_then(|wanted| field_names.iter().find(|f| f.eq_ignore_ascii_case(wanted)))
        .or_else(|| {
            field_names.iter().find(|f| {
                let l = f.to_ascii_lowercase();
                l == "sentence" || l == "context" || l == "example"
            })
        })
        .cloned();
    if let Some((sent, target)) = input
        .sentence
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .zip(sentence_target)
    {
        if overwrite || existing_val(&target).is_empty() {
            updates.insert(target, Value::String(sent.to_string()));
        }
    }

    let img_target = input
        .picture_field
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(mining_cfg.picture_field.as_deref())
        .and_then(|wanted| field_names.iter().find(|f| f.eq_ignore_ascii_case(wanted)))
        .or_else(|| {
            field_names.iter().find(|f| {
                let l = f.to_ascii_lowercase();
                l.contains("picture") || l.contains("image") || l.contains("screenshot")
            })
        })
        .cloned();
    if let Some((raw_url, target)) = input
        .screenshot_data_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .zip(img_target)
    {
        if overwrite || existing_val(&target).is_empty() {
            if let Some((meta, b64)) = raw_url.split_once("base64,") {
                let ext = if meta.contains("avif") { "avif" } else { "webp" };
                let filename = input
                    .screenshot_filename
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("kyaru_{ts}.{ext}"));
                let stored = anki_invoke(
                    &anki_endpoint,
                    "storeMediaFile",
                    json!({ "filename": filename, "data": b64 }),
                )
                .await?;
                let final_name = stored.as_str().unwrap_or(&filename).to_string();
                updates.insert(target, Value::String(format!(r#"<img src="{final_name}">"#)));
                has_screenshot = true;
            }
        }
    }

    let audio_target = input
        .sentence_audio_field
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(mining_cfg.sentence_audio_field.as_deref())
        .and_then(|wanted| field_names.iter().find(|f| f.eq_ignore_ascii_case(wanted)))
        .or_else(|| {
            field_names.iter().find(|f| {
                let l = f.to_ascii_lowercase();
                l == "sentenceaudio" || l == "audio" || l.contains("sentenceaudio") || l.contains("sound")
            })
        })
        .cloned();
    if let Some((raw_url, target)) = input
        .audio_data_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .zip(audio_target)
    {
        if overwrite || existing_val(&target).is_empty() {
            if let Some((meta, b64)) = raw_url.split_once("base64,") {
                let ext = if meta.contains("opus") || meta.contains("ogg") {
                    "opus"
                } else {
                    "mp3"
                };
                let filename = input
                    .audio_filename
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("kyaru_audio_{ts}.{ext}"));
                let stored = anki_invoke(
                    &anki_endpoint,
                    "storeMediaFile",
                    json!({ "filename": filename, "data": b64 }),
                )
                .await?;
                let final_name = stored.as_str().unwrap_or(&filename).to_string();
                updates.insert(target, Value::String(format!("[sound:{final_name}]")));
                has_audio = true;
            }
        }
    }

    let updated_fields: Vec<String> = updates.keys().cloned().collect();
    if !updates.is_empty() {
        let _ = anki_invoke(
            &anki_endpoint,
            "updateNoteFields",
            json!({
                "note": {
                    "id": last_note_id,
                    "fields": Value::Object(updates),
                }
            }),
        )
        .await?;
    }

    if !updated_fields.is_empty() {
        let _ = telemetry
            .ingest_mining(MiningEventInput {
                event_uid: None,
                work_uid: input.work_uid,
                title: input.source_title,
                variant: None,
                category: None,
                unit_uid: input.unit_uid,
                unit_number_label: None,
                reading_event_uid: None,
                lookup_event_uid: None,
                anki_note_id: Some(last_note_id),
                headword: headword.clone(),
                reading: None,
                has_audio,
                has_screenshot,
                timestamp_ms: None,
            })
            .await;
    }

    Ok(UpdateLastAnkiCardResult {
        anki_note_id: last_note_id,
        headword,
        updated_fields,
        has_audio,
        has_screenshot,
    })
}

/// Opens the specified Anki note in Anki's card browser via AnkiConnect `guiBrowse`.
pub async fn browse_anki_note(db: &DbHandle, note_id: i64) -> Result<(), DbError> {
    let anki_cfg = db.read(AnkiSyncConfig::load).await?;
    let anki_endpoint = validate_anki_endpoint(&anki_cfg.endpoint)?;
    let _ = anki_invoke(
        &anki_endpoint,
        "guiBrowse",
        json!({ "query": format!("nid:{note_id}") }),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use axum::{Json, Router};

    #[test]
    fn validate_dictionary_endpoint_allows_only_loopback_http() {
        assert_eq!(
            validate_dictionary_endpoint("http://127.0.0.1:19633/").unwrap(),
            "http://127.0.0.1:19633"
        );
        assert_eq!(
            validate_dictionary_endpoint("http://localhost:19633").unwrap(),
            "http://localhost:19633"
        );
        assert!(validate_dictionary_endpoint("https://127.0.0.1:19633").is_err());
        assert!(validate_dictionary_endpoint("http://example.com:19633").is_err());
        assert!(validate_dictionary_endpoint("http://user:pass@127.0.0.1:19633").is_err());
    }

    #[tokio::test]
    async fn test_connection_and_term_lookup_against_mock_hachidori_relay() {
        let app = Router::new()
            .route(
                "/yomitanVersion",
                post(|| async { Json(json!({ "version": "0.6.0-hachidori" })) }),
            )
            .route(
                "/dictionaries",
                get(|| async {
                    Json(json!({
                        "dictionaries": [
                            { "id": "jitendex", "title": "Jitendex.org", "revision": "2026-12" }
                        ]
                    }))
                }),
            )
            .route(
                "/termEntries",
                post(|| async {
                    Json(json!({
                        "results": [{
                            "index": 0,
                            "originalTextLength": 2,
                            "dictionaryEntries": [{
                                "headwords": [{
                                    "term": "製紙",
                                    "reading": "せいし",
                                    "tags": [{ "name": "n" }]
                                }],
                                "inflectionRuleChainCandidates": [{
                                    "inflectionRules": []
                                }],
                                "pronunciations": [{
                                    "dictionary": "Kanjium",
                                    "pronunciations": [{
                                        "type": "pitch-accent",
                                        "positions": 0
                                    }]
                                }],
                                "frequencies": [{
                                    "dictionary": "JPDB",
                                    "displayValue": "4,210"
                                }],
                                "definitions": [{
                                    "dictionary": "Jitendex.org",
                                    "tags": [{ "name": "noun" }],
                                    "entries": [{
                                        "type": "structured-content",
                                        "content": [
                                            { "tag": "li", "content": "papermaking; paper manufacturing" }
                                        ]
                                    }]
                                }]
                            }]
                        }]
                    }))
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base = format!("http://{addr}");
        let status = test_dictionary_connection(&base).await.unwrap();
        assert!(status.connected);
        assert_eq!(status.version.as_deref(), Some("0.6.0-hachidori"));
        assert_eq!(status.dictionaries.len(), 1);
        assert_eq!(status.dictionaries[0].title, "Jitendex.org");

        let lookup = lookup_dictionary_terms(&base, "製紙工場", 16).await.unwrap();
        assert_eq!(lookup.matched_length, 2);
        assert_eq!(lookup.entries.len(), 1);
        let e = &lookup.entries[0];
        assert_eq!(e.headword, "製紙");
        assert_eq!(e.reading, "せいし");
        assert_eq!(e.pitch_accents[0].positions, vec![0]);
        assert_eq!(e.frequencies[0].display_value, "4,210");
        assert_eq!(e.definitions[0].glosses, vec!["papermaking; paper manufacturing"]);

        server.abort();
    }

    #[tokio::test]
    async fn update_last_anki_card_stores_media_and_respects_overwrite() {
        use std::sync::{Arc, Mutex};
        let calls: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let calls_clone = Arc::clone(&calls);

        let app = Router::new().route(
            "/",
            post(move |Json(body): Json<Value>| {
                let calls = Arc::clone(&calls_clone);
                async move {
                    let action = body
                        .get("action")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let params = body.get("params").cloned().unwrap_or(Value::Null);
                    calls.lock().unwrap().push((action.clone(), params));
                    let result = match action.as_str() {
                        "findNotes" => json!([1001, 1002]),
                        "notesInfo" => json!([{
                            "noteId": 1002,
                            "fields": {
                                "Word": { "value": "冒険" },
                                "Sentence": { "value": "Existing sentence" },
                                "Picture": { "value": "" },
                                "SentenceAudio": { "value": "" }
                            }
                        }]),
                        "storeMediaFile" => json!("stored_media_file"),
                        "updateNoteFields" => Value::Null,
                        _ => Value::Null,
                    };
                    Json(json!({ "result": result, "error": Value::Null }))
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let endpoint = format!("http://{addr}");
        let device_id = db.device_id().to_string();
        db.write(crate::db::DbPriority::High, move |conn| {
            let mut cfg = AnkiSyncConfig::load(conn)?;
            cfg.endpoint = endpoint;
            cfg.save(conn, &device_id)?;
            Ok(())
        })
        .await
        .unwrap();
        let telemetry = TelemetryRuntime::new(db.clone());

        let res = update_last_anki_card(
            &db,
            &telemetry,
            UpdateLastAnkiCardInput {
                sentence: Some("New sentence".into()),
                screenshot_data_url: Some("data:image/webp;base64,UklGRh4=".into()),
                screenshot_filename: Some("frame.webp".into()),
                audio_data_url: Some("data:audio/mpeg;base64,SUQz".into()),
                audio_filename: Some("clip.mp3".into()),
                overwrite: Some(false),
                work_uid: None,
                unit_uid: None,
                source_title: None,
                picture_field: None,
                sentence_audio_field: None,
                sentence_field: None,
            },
        )
        .await
        .unwrap();

        assert_eq!(res.anki_note_id, 1002);
        assert_eq!(res.headword, "冒険");
        assert!(res.has_audio);
        assert!(res.has_screenshot);
        assert!(res.updated_fields.contains(&"Picture".to_string()));
        assert!(res.updated_fields.contains(&"SentenceAudio".to_string()));
        assert!(
            !res.updated_fields.contains(&"Sentence".to_string()),
            "overwrite=false must preserve existing sentence"
        );

        let recorded = calls.lock().unwrap();
        assert!(recorded.iter().any(|(a, _)| a == "storeMediaFile"));
        assert!(recorded.iter().any(|(a, _)| a == "updateNoteFields"));
        server.abort();
    }

    #[test]
    fn dictionary_config_persists_mode_and_embedded_port() {
        let dir = tempfile::tempdir().unwrap();
        let db = DbHandle::open(dir.path().join("kyaru.db")).unwrap();
        let dev = db.device_id().to_string();

        // Legacy JSON missing mode/embeddedPort should deserialize cleanly with defaults.
        let legacy_json = json!({
            "enabled": true,
            "endpoint": "http://127.0.0.1:19633",
            "scanLength": 18,
            "triggerMode": "alt_hover",
            "ankiDeck": "Mining",
            "ankiModel": "Lapis"
        })
        .to_string();
        let loaded_legacy = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(async {
                db.write(crate::db::DbPriority::High, move |conn| {
                    conn.execute(
                        "INSERT INTO settings (key, value, updated_at, updated_by_device_id)
                         VALUES (?1, ?2, 1, ?3)",
                        params![DICTIONARY_CONFIG_SETTING_KEY, legacy_json, dev],
                    )?;
                    DictionaryConfig::load(conn)
                })
                .await
            })
            .unwrap();
        assert_eq!(loaded_legacy.mode, "relay");
        assert_eq!(loaded_legacy.embedded_port, DEFAULT_EMBEDDED_HACHIDORI_PORT);
        assert_eq!(loaded_legacy.scan_length, 18);
        assert_eq!(loaded_legacy.trigger_mode, "alt_hover");

        // Saving embedded mode with empty endpoint and out-of-range port sanitizes cleanly.
        let dev2 = db.device_id().to_string();
        let saved = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(async {
                db.write(crate::db::DbPriority::High, move |conn| {
                    let cfg = DictionaryConfig {
                        enabled: true,
                        mode: "embedded".to_string(),
                        embedded_port: 80,
                        endpoint: "   ".to_string(),
                        scan_length: 20,
                        trigger_mode: "hover".to_string(),
                        anki_deck: "Deck".to_string(),
                        anki_model: "Model".to_string(),
                    };
                    cfg.save(conn, &dev2)?;
                    DictionaryConfig::load(conn)
                })
                .await
            })
            .unwrap();
        assert_eq!(saved.mode, "embedded");
        assert_eq!(saved.embedded_port, 1024);
        assert_eq!(saved.endpoint, DEFAULT_DICTIONARY_ENDPOINT);
        assert_eq!(saved.scan_length, 20);
        assert_eq!(saved.trigger_mode, "hover");
    }
}
