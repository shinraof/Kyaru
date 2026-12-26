use std::collections::BTreeMap;

use chrono::DateTime;
use serde_json::Value;

use crate::db::error::DbError;

use super::client::{
    build_origin_locked_client, join_server_url, read_capped_bytes, MAX_API_JSON_BYTES,
    MAX_POSTER_DOWNLOAD_BYTES, MAX_SUBTITLE_DOWNLOAD_BYTES,
};
use super::types::{
    JellyfinUserOption, MediaServerConfigRecord, MediaServerEpisode, MediaServerLibrary,
    MediaServerSeason, MediaServerSeries, MediaServerSeriesDetail, MediaServerSubtitleTrackInfo,
    MediaServerTestResult,
};
use super::{is_japanese_language, is_text_subtitle_codec};

const TICKS_PER_SECOND: f64 = 10_000_000.0;

fn sanitize_header_value(raw: &str) -> String {
    raw.replace(['"', '\r', '\n'], "")
}

pub fn build_auth_header(client_id: &str, token: Option<&str>) -> String {
    let safe_id = sanitize_header_value(client_id);
    match token.map(str::trim).filter(|t| !t.is_empty()) {
        Some(tok) => {
            let safe_tok = sanitize_header_value(tok);
            format!(
                "MediaBrowser Client=\"Kyaru\", Device=\"Kyaru\", DeviceId=\"{safe_id}\", Version=\"0.1.0\", Token=\"{safe_tok}\""
            )
        }
        None => format!(
            "MediaBrowser Client=\"Kyaru\", Device=\"Kyaru\", DeviceId=\"{safe_id}\", Version=\"0.1.0\""
        ),
    }
}

pub struct JellyfinAuthResponse {
    pub access_token: String,
    pub user_id: String,
    pub username: String,
    pub server_name: Option<String>,
}

pub async fn authenticate_by_name(
    base_url: &str,
    client_id: &str,
    username: &str,
    password: &str,
) -> Result<JellyfinAuthResponse, DbError> {
    let client = build_origin_locked_client(base_url, 20)?;
    let url = join_server_url(base_url, "/Users/AuthenticateByName")?;
    let body = serde_json::json!({
        "Username": username,
        "Pw": password,
    });
    let resp = client
        .post(url)
        .header("Authorization", build_auth_header(client_id, None))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to reach Jellyfin server: {e}")))?;

    if !resp.status().is_success() {
        let code = resp.status();
        return Err(DbError::Validation(format!(
            "Jellyfin sign-in failed (HTTP {code}). Check username and password."
        )));
    }
    let bytes = read_capped_bytes(resp, MAX_API_JSON_BYTES).await?;
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|e| DbError::Validation(format!("Invalid Jellyfin auth response: {e}")))?;

    let access_token = val
        .get("AccessToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Jellyfin response missing AccessToken".into()))?
        .to_string();
    let user_id = val
        .pointer("/User/Id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::Validation("Jellyfin response missing User.Id".into()))?
        .to_string();
    let resolved_name = val
        .pointer("/User/Name")
        .and_then(Value::as_str)
        .unwrap_or(username)
        .to_string();

    let server_name = fetch_public_server_info(&client, base_url)
        .await
        .ok()
        .and_then(|(name, _)| name);

    Ok(JellyfinAuthResponse {
        access_token,
        user_id,
        username: resolved_name,
        server_name,
    })
}

async fn fetch_public_server_info(
    client: &reqwest::Client,
    base_url: &str,
) -> Result<(Option<String>, Option<String>), DbError> {
    let url = join_server_url(base_url, "/System/Info/Public")?;
    let resp = client
        .get(url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to query Jellyfin info: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Jellyfin info returned HTTP {}",
            resp.status()
        )));
    }
    let bytes = read_capped_bytes(resp, MAX_API_JSON_BYTES).await?;
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|e| DbError::Validation(format!("Invalid Jellyfin info JSON: {e}")))?;
    Ok((
        val.get("ServerName").and_then(Value::as_str).map(String::from),
        val.get("Version").and_then(Value::as_str).map(String::from),
    ))
}

pub async fn list_users(
    base_url: &str,
    client_id: &str,
    api_key: &str,
) -> Result<Vec<JellyfinUserOption>, DbError> {
    let client = build_origin_locked_client(base_url, 20)?;
    let url = join_server_url(base_url, "/Users")?;
    let resp = client
        .get(url)
        .header("Authorization", build_auth_header(client_id, Some(api_key)))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to fetch Jellyfin users: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Jellyfin returned HTTP {} when listing users",
            resp.status()
        )));
    }
    let bytes = read_capped_bytes(resp, MAX_API_JSON_BYTES).await?;
    let arr: Vec<Value> = serde_json::from_slice(&bytes)
        .map_err(|e| DbError::Validation(format!("Invalid Jellyfin users JSON: {e}")))?;
    let mut users = Vec::new();
    for item in arr {
        if let (Some(id), Some(name)) = (
            item.get("Id").and_then(Value::as_str),
            item.get("Name").and_then(Value::as_str),
        ) {
            users.push(JellyfinUserOption {
                id: id.to_string(),
                name: name.to_string(),
            });
        }
    }
    Ok(users)
}

pub async fn test_connection(
    record: &MediaServerConfigRecord,
    client_id: &str,
) -> MediaServerTestResult {
    let client = match build_origin_locked_client(&record.base_url, 15) {
        Ok(c) => c,
        Err(e) => {
            return MediaServerTestResult {
                connected: false,
                server_name: None,
                server_version: None,
                user_name: None,
                error: Some(e.to_string()),
            };
        }
    };
    let (server_name, server_version) = match fetch_public_server_info(&client, &record.base_url).await {
        Ok(info) => info,
        Err(e) => {
            return MediaServerTestResult {
                connected: false,
                server_name: None,
                server_version: None,
                user_name: None,
                error: Some(e.to_string()),
            };
        }
    };

    let user_path = match record.user_id.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(uid) => format!("/Users/{uid}"),
        None => "/Users/Me".to_string(),
    };
    let url = match join_server_url(&record.base_url, &user_path) {
        Ok(u) => u,
        Err(e) => {
            return MediaServerTestResult {
                connected: false,
                server_name,
                server_version,
                user_name: None,
                error: Some(e.to_string()),
            };
        }
    };
    let resp = match client
        .get(url)
        .header(
            "Authorization",
            build_auth_header(client_id, Some(&record.token)),
        )
        .header("Accept", "application/json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return MediaServerTestResult {
                connected: false,
                server_name,
                server_version,
                user_name: None,
                error: Some(format!("Connection error: {e}")),
            };
        }
    };
    if !resp.status().is_success() {
        return MediaServerTestResult {
            connected: false,
            server_name,
            server_version,
            user_name: None,
            error: Some(format!(
                "Authentication check failed (HTTP {}). Verify API token and user ID.",
                resp.status()
            )),
        };
    }
    let user_name = match read_capped_bytes(resp, MAX_API_JSON_BYTES).await {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v.get("Name").and_then(Value::as_str).map(String::from)),
        Err(_) => None,
    };

    MediaServerTestResult {
        connected: true,
        server_name,
        server_version,
        user_name: user_name.or_else(|| record.username.clone()),
        error: None,
    }
}

async fn resolve_user_id(
    client: &reqwest::Client,
    record: &MediaServerConfigRecord,
    client_id: &str,
) -> Result<String, DbError> {
    if let Some(uid) = record.user_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(uid.to_string());
    }
    let url = join_server_url(&record.base_url, "/Users/Me")?;
    let resp = client
        .get(url)
        .header(
            "Authorization",
            build_auth_header(client_id, Some(&record.token)),
        )
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to resolve Jellyfin user: {e}")))?;
    if resp.status().is_success() {
        let bytes = read_capped_bytes(resp, MAX_API_JSON_BYTES).await?;
        let val: Value = serde_json::from_slice(&bytes)
            .map_err(|e| DbError::Validation(format!("Invalid Jellyfin user JSON: {e}")))?;
        if let Some(id) = val.get("Id").and_then(Value::as_str) {
            return Ok(id.to_string());
        }
    }
    let users = list_users(&record.base_url, client_id, &record.token).await?;
    users
        .into_iter()
        .next()
        .map(|u| u.id)
        .ok_or_else(|| DbError::Validation("No Jellyfin user found for this API key".into()))
}

pub async fn list_libraries(
    record: &MediaServerConfigRecord,
    client_id: &str,
) -> Result<Vec<MediaServerLibrary>, DbError> {
    let client = build_origin_locked_client(&record.base_url, 20)?;
    let user_id = resolve_user_id(&client, record, client_id).await?;
    let url = join_server_url(&record.base_url, &format!("/Users/{user_id}/Views"))?;
    let resp = client
        .get(url)
        .header(
            "Authorization",
            build_auth_header(client_id, Some(&record.token)),
        )
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to list Jellyfin libraries: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Jellyfin libraries request failed (HTTP {})",
            resp.status()
        )));
    }
    let bytes = read_capped_bytes(resp, MAX_API_JSON_BYTES).await?;
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|e| DbError::Validation(format!("Invalid Jellyfin Views JSON: {e}")))?;
    let items = val
        .get("Items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut libs = Vec::new();
    for item in items {
        let Some(id) = item.get("Id").and_then(Value::as_str) else {
            continue;
        };
        let name = item
            .get("Name")
            .and_then(Value::as_str)
            .unwrap_or("Library")
            .to_string();
        let collection_type = item
            .get("CollectionType")
            .and_then(Value::as_str)
            .unwrap_or("mixed")
            .to_ascii_lowercase();
        if matches!(
            collection_type.as_str(),
            "music" | "books" | "photos" | "playlists" | "livetv"
        ) {
            continue;
        }
        let item_count = item
            .get("ChildCount")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        libs.push(MediaServerLibrary {
            id: id.to_string(),
            name,
            collection_type,
            item_count,
        });
    }
    libs.sort_by_key(|l| if l.collection_type == "tvshows" { 0 } else { 1 });
    Ok(libs)
}

fn extract_provider_ids(item: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(map) = item.get("ProviderIds").and_then(Value::as_object) {
        for (k, v) in map {
            if let Some(val) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                out.insert(k.to_ascii_lowercase(), val.to_string());
            }
        }
    }
    out
}

pub async fn list_series(
    record: &MediaServerConfigRecord,
    client_id: &str,
    library_id: &str,
    search_query: Option<&str>,
) -> Result<Vec<MediaServerSeries>, DbError> {
    let client = build_origin_locked_client(&record.base_url, 25)?;
    let user_id = resolve_user_id(&client, record, client_id).await?;
    let mut url = join_server_url(&record.base_url, &format!("/Users/{user_id}/Items"))?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("ParentId", library_id);
        qp.append_pair("IncludeItemTypes", "Series");
        qp.append_pair("Recursive", "true");
        qp.append_pair("SortBy", "SortName");
        qp.append_pair("SortOrder", "Ascending");
        qp.append_pair(
            "Fields",
            "Overview,ProviderIds,ChildCount,RecursiveItemCount,ProductionYear,OriginalTitle",
        );
        qp.append_pair("Limit", "250");
        if let Some(q) = search_query.map(str::trim).filter(|s| !s.is_empty()) {
            qp.append_pair("SearchTerm", q);
        }
    }

    let resp = client
        .get(url)
        .header(
            "Authorization",
            build_auth_header(client_id, Some(&record.token)),
        )
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to list Jellyfin series: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Jellyfin series request failed (HTTP {})",
            resp.status()
        )));
    }
    let bytes = read_capped_bytes(resp, MAX_API_JSON_BYTES).await?;
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|e| DbError::Validation(format!("Invalid Jellyfin series JSON: {e}")))?;
    let items = val
        .get("Items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.get("Id").and_then(Value::as_str) else {
            continue;
        };
        let title = item
            .get("Name")
            .and_then(Value::as_str)
            .unwrap_or("Untitled Series")
            .to_string();
        let original_title = item
            .get("OriginalTitle")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != title)
            .map(String::from);
        let year = item
            .get("ProductionYear")
            .and_then(Value::as_i64)
            .map(|y| y as i32);
        let overview = item
            .get("Overview")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let episode_count = item
            .get("RecursiveItemCount")
            .and_then(Value::as_u64)
            .or_else(|| item.get("ChildCount").and_then(Value::as_u64))
            .map(|n| n as usize);
        let has_poster = item
            .pointer("/ImageTags/Primary")
            .and_then(Value::as_str)
            .is_some();

        out.push(MediaServerSeries {
            id: id.to_string(),
            server_uid: record.uid.clone(),
            title,
            original_title,
            year,
            overview,
            episode_count,
            has_poster,
            provider_ids: extract_provider_ids(&item),
            already_imported_work_uid: None,
        });
    }
    Ok(out)
}

fn parse_jellyfin_subtitle_tracks(item: &Value) -> Vec<MediaServerSubtitleTrackInfo> {
    let mut tracks = Vec::new();
    let streams = item
        .pointer("/MediaSources/0/MediaStreams")
        .and_then(Value::as_array)
        .or_else(|| item.get("MediaStreams").and_then(Value::as_array));
    let Some(streams) = streams else {
        return tracks;
    };
    for st in streams {
        if st.get("Type").and_then(Value::as_str) != Some("Subtitle") {
            continue;
        }
        let Some(index) = st.get("Index").and_then(Value::as_i64) else {
            continue;
        };
        let codec = st
            .get("Codec")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_text = st
            .get("IsTextSubtitleStream")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| is_text_subtitle_codec(&codec));
        let is_external = st
            .get("IsExternal")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let language = st
            .get("Language")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let title = st
            .get("DisplayTitle")
            .or_else(|| st.get("Title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let is_japanese = is_japanese_language(language.as_deref(), title.as_deref());
        tracks.push(MediaServerSubtitleTrackInfo {
            track_id: index.to_string(),
            stream_index: index as i32,
            language,
            title,
            codec,
            is_text,
            is_external,
            is_japanese,
            downloadable: is_text,
        });
    }
    tracks
}

pub async fn get_series_detail(
    record: &MediaServerConfigRecord,
    client_id: &str,
    series_id: &str,
) -> Result<MediaServerSeriesDetail, DbError> {
    let client = build_origin_locked_client(&record.base_url, 25)?;
    let user_id = resolve_user_id(&client, record, client_id).await?;
    let auth = build_auth_header(client_id, Some(&record.token));

    let series_url = join_server_url(&record.base_url, &format!("/Users/{user_id}/Items/{series_id}"))?;
    let series_resp = client
        .get(series_url)
        .header("Authorization", &auth)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to load Jellyfin series: {e}")))?;
    if !series_resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Jellyfin series detail failed (HTTP {})",
            series_resp.status()
        )));
    }
    let series_val: Value =
        serde_json::from_slice(&read_capped_bytes(series_resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid series JSON: {e}")))?;

    let mut ep_url = join_server_url(&record.base_url, &format!("/Shows/{series_id}/Episodes"))?;
    {
        let mut qp = ep_url.query_pairs_mut();
        qp.append_pair("UserId", &user_id);
        qp.append_pair(
            "Fields",
            "Overview,MediaSources,MediaStreams,UserData,RunTimeTicks",
        );
    }
    let ep_resp = client
        .get(ep_url)
        .header("Authorization", &auth)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to load Jellyfin episodes: {e}")))?;
    if !ep_resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Jellyfin episodes request failed (HTTP {})",
            ep_resp.status()
        )));
    }
    let ep_val: Value =
        serde_json::from_slice(&read_capped_bytes(ep_resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid episodes JSON: {e}")))?;

    let ep_items = ep_val
        .get("Items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut season_counts: BTreeMap<i32, (String, String, usize)> = BTreeMap::new();
    let mut episodes = Vec::with_capacity(ep_items.len());

    for (idx, item) in ep_items.iter().enumerate() {
        let Some(id) = item.get("Id").and_then(Value::as_str) else {
            continue;
        };
        let season_num = item
            .get("ParentIndexNumber")
            .and_then(Value::as_i64)
            .unwrap_or(1) as i32;
        let ep_num = item
            .get("IndexNumber")
            .and_then(Value::as_i64)
            .unwrap_or((idx + 1) as i64) as i32;
        let season_id = item
            .get("SeasonId")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| format!("season-{season_num}"));
        let season_name = item
            .get("SeasonName")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| {
                if season_num == 0 {
                    "Specials".to_string()
                } else {
                    format!("Season {season_num}")
                }
            });
        let entry = season_counts
            .entry(season_num)
            .or_insert_with(|| (season_id, season_name, 0));
        entry.2 += 1;

        let number_label = if season_num > 0 {
            format!("S{season_num:02}E{ep_num:02}")
        } else {
            format!("SP{ep_num:02}")
        };
        let title = item
            .get("Name")
            .and_then(Value::as_str)
            .unwrap_or(&number_label)
            .to_string();
        let overview = item
            .get("Overview")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let duration_seconds = item
            .get("RunTimeTicks")
            .and_then(Value::as_f64)
            .map(|t| (t / TICKS_PER_SECOND).max(0.0))
            .unwrap_or(0.0);
        let watched = item
            .pointer("/UserData/Played")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let resume_position_seconds = item
            .pointer("/UserData/PlaybackPositionTicks")
            .and_then(Value::as_f64)
            .map(|t| (t / TICKS_PER_SECOND).max(0.0))
            .unwrap_or(0.0);
        let sub_tracks = parse_jellyfin_subtitle_tracks(item);
        let has_japanese_text_subs = sub_tracks.iter().any(|t| t.is_japanese && t.is_text);

        episodes.push(MediaServerEpisode {
            id: id.to_string(),
            server_uid: record.uid.clone(),
            series_id: series_id.to_string(),
            season_number: season_num,
            episode_number: ep_num,
            number_label,
            title,
            overview,
            duration_seconds,
            watched,
            resume_position_seconds,
            has_japanese_text_subs,
            already_imported_unit_uid: None,
        });
    }

    episodes.sort_by_key(|e| (if e.season_number == 0 { 9999 } else { e.season_number }, e.episode_number));

    let seasons = season_counts
        .into_iter()
        .map(|(season_number, (id, title, episode_count))| MediaServerSeason {
            id,
            season_number,
            title,
            episode_count,
        })
        .collect();

    let title = series_val
        .get("Name")
        .and_then(Value::as_str)
        .unwrap_or("Untitled Series")
        .to_string();
    let original_title = series_val
        .get("OriginalTitle")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != title)
        .map(String::from);

    let series = MediaServerSeries {
        id: series_id.to_string(),
        server_uid: record.uid.clone(),
        title,
        original_title,
        year: series_val
            .get("ProductionYear")
            .and_then(Value::as_i64)
            .map(|y| y as i32),
        overview: series_val
            .get("Overview")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        episode_count: Some(episodes.len()),
        has_poster: series_val
            .pointer("/ImageTags/Primary")
            .and_then(Value::as_str)
            .is_some(),
        provider_ids: extract_provider_ids(&series_val),
        already_imported_work_uid: None,
    };

    Ok(MediaServerSeriesDetail {
        series,
        seasons,
        episodes,
    })
}

pub struct JellyfinEpisodePlaybackInfo {
    pub media_source_id: String,
    pub container: String,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    pub watched: bool,
    pub last_played_ms: Option<i64>,
    pub subtitle_tracks: Vec<MediaServerSubtitleTrackInfo>,
}

pub async fn get_episode_playback_info(
    record: &MediaServerConfigRecord,
    client_id: &str,
    item_id: &str,
) -> Result<JellyfinEpisodePlaybackInfo, DbError> {
    let client = build_origin_locked_client(&record.base_url, 20)?;
    let user_id = resolve_user_id(&client, record, client_id).await?;
    let auth = build_auth_header(client_id, Some(&record.token));

    let item_url = join_server_url(&record.base_url, &format!("/Users/{user_id}/Items/{item_id}"))?;
    let resp = client
        .get(item_url)
        .header("Authorization", &auth)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to load Jellyfin episode info: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Jellyfin episode lookup failed (HTTP {})",
            resp.status()
        )));
    }
    let val: Value =
        serde_json::from_slice(&read_capped_bytes(resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid Jellyfin episode JSON: {e}")))?;

    let media_source_id = val
        .pointer("/MediaSources/0/Id")
        .and_then(Value::as_str)
        .unwrap_or(item_id)
        .to_string();
    let container = val
        .pointer("/MediaSources/0/Container")
        .and_then(Value::as_str)
        .unwrap_or("mkv")
        .to_ascii_lowercase();
    let duration_seconds = val
        .get("RunTimeTicks")
        .and_then(Value::as_f64)
        .map(|t| (t / TICKS_PER_SECOND).max(0.0))
        .unwrap_or(0.0);
    let position_seconds = val
        .pointer("/UserData/PlaybackPositionTicks")
        .and_then(Value::as_f64)
        .map(|t| (t / TICKS_PER_SECOND).max(0.0))
        .unwrap_or(0.0);
    let watched = val
        .pointer("/UserData/Played")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let last_played_ms = val
        .pointer("/UserData/LastPlayedDate")
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp_millis());
    let subtitle_tracks = parse_jellyfin_subtitle_tracks(&val);

    Ok(JellyfinEpisodePlaybackInfo {
        media_source_id,
        container,
        position_seconds,
        duration_seconds,
        watched,
        last_played_ms,
        subtitle_tracks,
    })
}

pub fn build_direct_stream_url(
    record: &MediaServerConfigRecord,
    item_id: &str,
    media_source_id: &str,
) -> Result<String, DbError> {
    let mut url = join_server_url(&record.base_url, &format!("/Videos/{item_id}/stream"))?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("static", "true");
        if !media_source_id.trim().is_empty() {
            qp.append_pair("MediaSourceId", media_source_id);
        }
    }
    Ok(url.to_string())
}

pub async fn fetch_subtitle_bytes(
    record: &MediaServerConfigRecord,
    client_id: &str,
    item_id: &str,
    media_source_id: &str,
    stream_index: i32,
    codec: &str,
) -> Result<(Vec<u8>, String), DbError> {
    let ext = match codec.trim().to_ascii_lowercase().as_str() {
        "ass" => "ass",
        "ssa" => "ssa",
        "vtt" | "webvtt" => "vtt",
        _ => "srt",
    };
    let client = build_origin_locked_client(&record.base_url, 30)?;
    let path = format!("/Videos/{item_id}/{media_source_id}/Subtitles/{stream_index}/Stream.{ext}");
    let url = join_server_url(&record.base_url, &path)?;
    let resp = client
        .get(url)
        .header(
            "Authorization",
            build_auth_header(client_id, Some(&record.token)),
        )
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to download Jellyfin subtitles: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Jellyfin subtitle extraction failed (HTTP {})",
            resp.status()
        )));
    }
    let bytes = read_capped_bytes(resp, MAX_SUBTITLE_DOWNLOAD_BYTES).await?;
    Ok((bytes, ext.to_string()))
}

pub async fn fetch_poster_bytes(
    record: &MediaServerConfigRecord,
    client_id: &str,
    item_id: &str,
) -> Result<Vec<u8>, DbError> {
    let client = build_origin_locked_client(&record.base_url, 15)?;
    let url = join_server_url(
        &record.base_url,
        &format!("/Items/{item_id}/Images/Primary?maxWidth=480&quality=85"),
    )?;
    let resp = client
        .get(url)
        .header(
            "Authorization",
            build_auth_header(client_id, Some(&record.token)),
        )
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to fetch Jellyfin poster: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::NotFound(format!(
            "Jellyfin poster not found (HTTP {})",
            resp.status()
        )));
    }
    read_capped_bytes(resp, MAX_POSTER_DOWNLOAD_BYTES).await
}

pub async fn report_progress(
    record: &MediaServerConfigRecord,
    client_id: &str,
    item_id: &str,
    media_source_id: &str,
    state: &str,
    position_seconds: f64,
    duration_seconds: f64,
) -> Result<(), DbError> {
    let client = build_origin_locked_client(&record.base_url, 12)?;
    let auth = build_auth_header(client_id, Some(&record.token));
    let ticks = (position_seconds.max(0.0) * TICKS_PER_SECOND).round() as i64;

    if state == "stopped" {
        let stop_url = join_server_url(&record.base_url, "/Sessions/Playing/Stopped")?;
        let body = serde_json::json!({
            "ItemId": item_id,
            "MediaSourceId": media_source_id,
            "PositionTicks": ticks,
        });
        let _ = client
            .post(stop_url)
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await;

        if duration_seconds > 0.0 && (position_seconds / duration_seconds) >= 0.90 {
            if let Ok(user_id) = resolve_user_id(&client, record, client_id).await {
                if let Ok(played_url) = join_server_url(
                    &record.base_url,
                    &format!("/Users/{user_id}/PlayedItems/{item_id}"),
                ) {
                    let _ = client
                        .post(played_url)
                        .header("Authorization", &auth)
                        .send()
                        .await;
                }
            }
        }
        return Ok(());
    }

    let is_paused = state == "paused";
    let prog_url = join_server_url(&record.base_url, "/Sessions/Playing/Progress")?;
    let body = serde_json::json!({
        "ItemId": item_id,
        "MediaSourceId": media_source_id,
        "PositionTicks": ticks,
        "IsPaused": is_paused,
        "PlayMethod": "DirectStream",
        "EventName": if is_paused { "Pause" } else { "TimeUpdate" },
    });
    let resp = client
        .post(prog_url)
        .header("Authorization", &auth)
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Jellyfin progress sync failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Jellyfin progress sync returned HTTP {}",
            resp.status()
        )));
    }
    Ok(())
}
