use std::collections::BTreeMap;

use serde_json::Value;
use url::Url;

use crate::db::error::DbError;

use super::client::{
    build_origin_locked_client, build_plex_tv_client, join_server_url, read_capped_bytes,
    MAX_API_JSON_BYTES, MAX_POSTER_DOWNLOAD_BYTES, MAX_SUBTITLE_DOWNLOAD_BYTES,
};
use super::types::{
    MediaServerConfigRecord, MediaServerEpisode, MediaServerLibrary, MediaServerSeason,
    MediaServerSeries, MediaServerSeriesDetail, MediaServerSubtitleTrackInfo,
    MediaServerTestResult, PlexDiscoveredConnection, PlexDiscoveredServer, PlexPinStartResult,
};
use super::{is_japanese_language, is_text_subtitle_codec};

pub fn apply_plex_headers(
    req: reqwest::RequestBuilder,
    client_id: &str,
    token: Option<&str>,
) -> reqwest::RequestBuilder {
    let mut r = req
        .header("Accept", "application/json")
        .header("X-Plex-Client-Identifier", client_id)
        .header("X-Plex-Product", "Kyaru")
        .header("X-Plex-Version", "0.1.0")
        .header("X-Plex-Device", "Kyaru")
        .header("X-Plex-Platform", "Desktop");
    if let Some(tok) = token.map(str::trim).filter(|t| !t.is_empty()) {
        r = r.header("X-Plex-Token", tok);
    }
    r
}

pub async fn start_pin_auth(client_id: &str) -> Result<PlexPinStartResult, DbError> {
    let client = build_plex_tv_client()?;
    let resp = apply_plex_headers(
        client.post("https://plex.tv/api/v2/pins?strong=true"),
        client_id,
        None,
    )
    .send()
    .await
    .map_err(|e| DbError::Validation(format!("Failed to start Plex sign-in: {e}")))?;

    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Plex PIN request failed (HTTP {})",
            resp.status()
        )));
    }
    let val: Value =
        serde_json::from_slice(&read_capped_bytes(resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid Plex PIN response: {e}")))?;
    let pin_id = val
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| DbError::Validation("Plex PIN response missing id".into()))?;
    let code = val
        .get("code")
        .and_then(Value::as_str)
        .ok_or_else(|| DbError::Validation("Plex PIN response missing code".into()))?
        .to_string();
    let expires_at = val
        .get("expiresAt")
        .and_then(Value::as_str)
        .map(String::from);

    let mut auth_url = Url::parse("https://app.plex.tv/auth").expect("static plex auth url");
    let frag = format!(
        "?clientID={}&code={}&context%5Bdevice%5D%5Bproduct%5D=Kyaru",
        url::form_urlencoded::byte_serialize(client_id.as_bytes()).collect::<String>(),
        url::form_urlencoded::byte_serialize(code.as_bytes()).collect::<String>()
    );
    auth_url.set_fragment(Some(&frag));

    Ok(PlexPinStartResult {
        pin_id,
        code,
        auth_url: auth_url.to_string(),
        expires_at,
    })
}

pub enum PlexPinCheckOutcome {
    Pending,
    Expired,
    Completed(String),
}

pub async fn check_pin_auth(client_id: &str, pin_id: u64) -> Result<PlexPinCheckOutcome, DbError> {
    let client = build_plex_tv_client()?;
    let url = format!("https://plex.tv/api/v2/pins/{pin_id}");
    let resp = apply_plex_headers(client.get(&url), client_id, None)
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to poll Plex sign-in: {e}")))?;

    if resp.status().as_u16() == 404 {
        return Ok(PlexPinCheckOutcome::Expired);
    }
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Plex PIN check failed (HTTP {})",
            resp.status()
        )));
    }
    let val: Value =
        serde_json::from_slice(&read_capped_bytes(resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid Plex PIN check JSON: {e}")))?;
    if let Some(tok) = val
        .get("authToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(PlexPinCheckOutcome::Completed(tok.to_string()));
    }
    Ok(PlexPinCheckOutcome::Pending)
}

pub struct PlexResourceWithToken {
    pub public_info: PlexDiscoveredServer,
    pub access_token: Option<String>,
}

pub async fn discover_user_and_servers(
    client_id: &str,
    auth_token: &str,
) -> Result<(Option<String>, Vec<PlexResourceWithToken>), DbError> {
    let client = build_plex_tv_client()?;

    let username = match apply_plex_headers(
        client.get("https://plex.tv/api/v2/user"),
        client_id,
        Some(auth_token),
    )
    .send()
    .await
    {
        Ok(resp) if resp.status().is_success() => read_capped_bytes(resp, MAX_API_JSON_BYTES)
            .await
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| {
                v.get("username")
                    .or_else(|| v.get("title"))
                    .and_then(Value::as_str)
                    .map(String::from)
            }),
        _ => None,
    };

    let res_resp = apply_plex_headers(
        client.get("https://plex.tv/api/v2/resources?includeHttps=1&includeRelay=1"),
        client_id,
        Some(auth_token),
    )
    .send()
    .await
    .map_err(|e| DbError::Validation(format!("Failed to discover Plex servers: {e}")))?;

    let mut servers = Vec::new();
    if res_resp.status().is_success() {
        let bytes = read_capped_bytes(res_resp, MAX_API_JSON_BYTES).await?;
        if let Ok(arr) = serde_json::from_slice::<Vec<Value>>(&bytes) {
            for item in arr {
                let provides = item.get("provides").and_then(Value::as_str).unwrap_or("");
                if !provides.split(',').any(|p| p.trim() == "server") {
                    continue;
                }
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Plex Server")
                    .to_string();
                let machine_id = item
                    .get("clientIdentifier")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let owned = item
                    .get("owned")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let access_token = item
                    .get("accessToken")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);

                let mut connections = Vec::new();
                if let Some(conns) = item.get("connections").and_then(Value::as_array) {
                    for c in conns {
                        if let Some(uri) = c.get("uri").and_then(Value::as_str) {
                            connections.push(PlexDiscoveredConnection {
                                uri: uri.to_string(),
                                local: c.get("local").and_then(Value::as_bool).unwrap_or(false),
                                relay: c.get("relay").and_then(Value::as_bool).unwrap_or(false),
                            });
                        }
                    }
                }
                connections.sort_by_key(|c| (c.relay, !c.local));
                servers.push(PlexResourceWithToken {
                    public_info: PlexDiscoveredServer {
                        name,
                        machine_identifier: machine_id,
                        owned,
                        connections,
                    },
                    access_token,
                });
            }
        }
    }

    Ok((username, servers))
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
    let url = match join_server_url(&record.base_url, "/") {
        Ok(u) => u,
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
    let resp = match apply_plex_headers(client.get(url), client_id, Some(&record.token))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return MediaServerTestResult {
                connected: false,
                server_name: None,
                server_version: None,
                user_name: None,
                error: Some(format!("Connection error: {e}")),
            };
        }
    };
    if !resp.status().is_success() {
        return MediaServerTestResult {
            connected: false,
            server_name: None,
            server_version: None,
            user_name: None,
            error: Some(format!(
                "Plex authentication failed (HTTP {}). Verify server URL and X-Plex-Token.",
                resp.status()
            )),
        };
    }
    let val: Value = match read_capped_bytes(resp, MAX_API_JSON_BYTES).await {
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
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
    let mc = val.get("MediaContainer").unwrap_or(&val);
    MediaServerTestResult {
        connected: true,
        server_name: mc
            .get("friendlyName")
            .and_then(Value::as_str)
            .map(String::from),
        server_version: mc.get("version").and_then(Value::as_str).map(String::from),
        user_name: record.username.clone(),
        error: None,
    }
}

pub async fn list_libraries(
    record: &MediaServerConfigRecord,
    client_id: &str,
) -> Result<Vec<MediaServerLibrary>, DbError> {
    let client = build_origin_locked_client(&record.base_url, 20)?;
    let url = join_server_url(&record.base_url, "/library/sections")?;
    let resp = apply_plex_headers(client.get(url), client_id, Some(&record.token))
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to list Plex libraries: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Plex library sections failed (HTTP {})",
            resp.status()
        )));
    }
    let val: Value =
        serde_json::from_slice(&read_capped_bytes(resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid Plex sections JSON: {e}")))?;
    let dirs = val
        .pointer("/MediaContainer/Directory")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut libs = Vec::new();
    for dir in dirs {
        let Some(key) = dir.get("key").and_then(Value::as_str) else {
            continue;
        };
        let kind = dir
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if kind != "show" && kind != "movie" {
            continue;
        }
        let name = dir
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Library")
            .to_string();
        libs.push(MediaServerLibrary {
            id: key.to_string(),
            name,
            collection_type: kind,
            item_count: None,
        });
    }
    libs.sort_by_key(|l| if l.collection_type == "show" { 0 } else { 1 });
    Ok(libs)
}

fn extract_plex_provider_ids(meta: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(guids) = meta.get("Guid").and_then(Value::as_array) {
        for g in guids {
            if let Some(raw) = g.get("id").and_then(Value::as_str) {
                if let Some((provider, id)) = raw.split_once("://") {
                    if !provider.is_empty() && !id.is_empty() {
                        out.insert(provider.to_ascii_lowercase(), id.to_string());
                    }
                }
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
    let url = join_server_url(&record.base_url, &format!("/library/sections/{library_id}/all"))?;
    let resp = apply_plex_headers(client.get(url), client_id, Some(&record.token))
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to list Plex shows: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Plex library browse failed (HTTP {})",
            resp.status()
        )));
    }
    let val: Value =
        serde_json::from_slice(&read_capped_bytes(resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid Plex shows JSON: {e}")))?;
    let items = val
        .pointer("/MediaContainer/Metadata")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let needle = search_query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let mut out = Vec::new();
    for item in items {
        let Some(rating_key) = item.get("ratingKey").and_then(Value::as_str) else {
            continue;
        };
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Untitled")
            .to_string();
        let original_title = item
            .get("originalTitle")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != title)
            .map(String::from);

        if let Some(ref q) = needle {
            let matches_title = title.to_lowercase().contains(q);
            let matches_orig = original_title
                .as_deref()
                .map(|o| o.to_lowercase().contains(q))
                .unwrap_or(false);
            if !matches_title && !matches_orig {
                continue;
            }
        }

        let year = item.get("year").and_then(Value::as_i64).map(|y| y as i32);
        let overview = item
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let episode_count = item
            .get("leafCount")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        let has_poster = item
            .get("thumb")
            .and_then(Value::as_str)
            .map(|s| !s.is_empty())
            .unwrap_or(false);

        out.push(MediaServerSeries {
            id: rating_key.to_string(),
            server_uid: record.uid.clone(),
            title,
            original_title,
            year,
            overview,
            episode_count,
            has_poster,
            provider_ids: extract_plex_provider_ids(&item),
            already_imported_work_uid: None,
        });
    }
    Ok(out)
}

fn parse_plex_subtitle_tracks(meta: &Value) -> Vec<(MediaServerSubtitleTrackInfo, Option<String>)> {
    let mut tracks = Vec::new();
    let Some(streams) = meta
        .pointer("/Media/0/Part/0/Stream")
        .and_then(Value::as_array)
    else {
        return tracks;
    };

    for st in streams {
        if st.get("streamType").and_then(Value::as_i64) != Some(3) {
            continue;
        }
        let id = st
            .get("id")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "0".to_string());
        let stream_index = st.get("index").and_then(Value::as_i64).unwrap_or(0) as i32;
        let codec = st
            .get("codec")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let stream_key = st
            .get("key")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let is_text = is_text_subtitle_codec(&codec);
        let is_external = stream_key.is_some();
        let language = st
            .get("languageCode")
            .or_else(|| st.get("languageTag"))
            .or_else(|| st.get("language"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let title = st
            .get("displayTitle")
            .or_else(|| st.get("extendedDisplayTitle"))
            .or_else(|| st.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let is_japanese = is_japanese_language(language.as_deref(), title.as_deref());

        tracks.push((
            MediaServerSubtitleTrackInfo {
                track_id: id,
                stream_index,
                language,
                title,
                codec,
                is_text,
                is_external,
                is_japanese,
                downloadable: is_text && stream_key.is_some(),
            },
            stream_key,
        ));
    }
    tracks
}

pub async fn get_series_detail(
    record: &MediaServerConfigRecord,
    client_id: &str,
    series_rating_key: &str,
) -> Result<MediaServerSeriesDetail, DbError> {
    let client = build_origin_locked_client(&record.base_url, 25)?;
    let meta_url = join_server_url(
        &record.base_url,
        &format!("/library/metadata/{series_rating_key}"),
    )?;
    let meta_resp = apply_plex_headers(client.get(meta_url), client_id, Some(&record.token))
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to fetch Plex show details: {e}")))?;
    if !meta_resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Plex show metadata failed (HTTP {})",
            meta_resp.status()
        )));
    }
    let meta_val: Value =
        serde_json::from_slice(&read_capped_bytes(meta_resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid Plex metadata JSON: {e}")))?;
    let series_meta = meta_val
        .pointer("/MediaContainer/Metadata/0")
        .cloned()
        .unwrap_or(Value::Null);

    let item_type = series_meta
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("show");

    let ep_items: Vec<Value> = if item_type == "movie" {
        vec![series_meta.clone()]
    } else {
        let leaves_url = join_server_url(
            &record.base_url,
            &format!("/library/metadata/{series_rating_key}/allLeaves"),
        )?;
        let leaves_resp =
            apply_plex_headers(client.get(leaves_url), client_id, Some(&record.token))
                .send()
                .await
                .map_err(|e| DbError::Validation(format!("Failed to load Plex episodes: {e}")))?;
        if !leaves_resp.status().is_success() {
            return Err(DbError::Validation(format!(
                "Plex episodes lookup failed (HTTP {})",
                leaves_resp.status()
            )));
        }
        let leaves_val: Value =
            serde_json::from_slice(&read_capped_bytes(leaves_resp, MAX_API_JSON_BYTES).await?)
                .map_err(|e| DbError::Validation(format!("Invalid Plex episodes JSON: {e}")))?;
        leaves_val
            .pointer("/MediaContainer/Metadata")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };

    let mut season_counts: BTreeMap<i32, (String, String, usize)> = BTreeMap::new();
    let mut episodes = Vec::with_capacity(ep_items.len());

    for (idx, item) in ep_items.iter().enumerate() {
        let Some(rating_key) = item.get("ratingKey").and_then(Value::as_str) else {
            continue;
        };
        let season_num = if item_type == "movie" {
            1
        } else {
            item.get("parentIndex").and_then(Value::as_i64).unwrap_or(1) as i32
        };
        let ep_num = if item_type == "movie" {
            1
        } else {
            item.get("index")
                .and_then(Value::as_i64)
                .unwrap_or((idx + 1) as i64) as i32
        };
        let season_id = item
            .get("parentRatingKey")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| format!("season-{season_num}"));
        let season_title = item
            .get("parentTitle")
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
            .or_insert_with(|| (season_id, season_title, 0));
        entry.2 += 1;

        let number_label = if item_type == "movie" {
            "Movie".to_string()
        } else if season_num > 0 {
            format!("S{season_num:02}E{ep_num:02}")
        } else {
            format!("SP{ep_num:02}")
        };
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(&number_label)
            .to_string();
        let overview = item
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let duration_seconds = item
            .get("duration")
            .and_then(Value::as_f64)
            .map(|ms| (ms / 1000.0).max(0.0))
            .unwrap_or(0.0);
        let resume_position_seconds = item
            .get("viewOffset")
            .and_then(Value::as_f64)
            .map(|ms| (ms / 1000.0).max(0.0))
            .unwrap_or(0.0);
        let watched = item
            .get("viewCount")
            .and_then(Value::as_u64)
            .map(|c| c > 0)
            .unwrap_or(false);
        let subs = parse_plex_subtitle_tracks(item);
        let has_japanese_text_subs = subs.iter().any(|(t, _)| t.is_japanese && t.is_text);

        episodes.push(MediaServerEpisode {
            id: rating_key.to_string(),
            server_uid: record.uid.clone(),
            series_id: series_rating_key.to_string(),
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

    let title = series_meta
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Untitled")
        .to_string();
    let original_title = series_meta
        .get("originalTitle")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != title)
        .map(String::from);

    let series = MediaServerSeries {
        id: series_rating_key.to_string(),
        server_uid: record.uid.clone(),
        title,
        original_title,
        year: series_meta
            .get("year")
            .and_then(Value::as_i64)
            .map(|y| y as i32),
        overview: series_meta
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        episode_count: Some(episodes.len()),
        has_poster: series_meta
            .get("thumb")
            .and_then(Value::as_str)
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        provider_ids: extract_plex_provider_ids(&series_meta),
        already_imported_work_uid: None,
    };

    Ok(MediaServerSeriesDetail {
        series,
        seasons,
        episodes,
    })
}

pub struct PlexEpisodePlaybackInfo {
    pub part_key: String,
    pub container: String,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    pub watched: bool,
    pub last_played_ms: Option<i64>,
    pub subtitle_tracks: Vec<(MediaServerSubtitleTrackInfo, Option<String>)>,
}

pub async fn get_episode_playback_info(
    record: &MediaServerConfigRecord,
    client_id: &str,
    rating_key: &str,
) -> Result<PlexEpisodePlaybackInfo, DbError> {
    let client = build_origin_locked_client(&record.base_url, 20)?;
    let url = join_server_url(&record.base_url, &format!("/library/metadata/{rating_key}"))?;
    let resp = apply_plex_headers(client.get(url), client_id, Some(&record.token))
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to load Plex episode info: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Plex episode metadata failed (HTTP {})",
            resp.status()
        )));
    }
    let val: Value =
        serde_json::from_slice(&read_capped_bytes(resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid Plex episode JSON: {e}")))?;
    let meta = val
        .pointer("/MediaContainer/Metadata/0")
        .ok_or_else(|| DbError::NotFound("Plex episode metadata missing".into()))?;

    let part_key = meta
        .pointer("/Media/0/Part/0/key")
        .and_then(Value::as_str)
        .ok_or_else(|| DbError::NotFound("Plex episode has no playable media part".into()))?
        .to_string();
    let container = meta
        .pointer("/Media/0/container")
        .or_else(|| meta.pointer("/Media/0/Part/0/container"))
        .and_then(Value::as_str)
        .unwrap_or("mkv")
        .to_ascii_lowercase();
    let duration_seconds = meta
        .get("duration")
        .and_then(Value::as_f64)
        .map(|ms| (ms / 1000.0).max(0.0))
        .unwrap_or(0.0);
    let position_seconds = meta
        .get("viewOffset")
        .and_then(Value::as_f64)
        .map(|ms| (ms / 1000.0).max(0.0))
        .unwrap_or(0.0);
    let watched = meta
        .get("viewCount")
        .and_then(Value::as_u64)
        .map(|c| c > 0)
        .unwrap_or(false);
    let last_played_ms = meta
        .get("lastViewedAt")
        .and_then(Value::as_i64)
        .map(|s| s * 1000);
    let subtitle_tracks = parse_plex_subtitle_tracks(meta);

    Ok(PlexEpisodePlaybackInfo {
        part_key,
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
    part_key: &str,
) -> Result<String, DbError> {
    let url = join_server_url(&record.base_url, part_key)?;
    Ok(url.to_string())
}

pub async fn fetch_subtitle_bytes(
    record: &MediaServerConfigRecord,
    client_id: &str,
    stream_key: &str,
    codec: &str,
) -> Result<(Vec<u8>, String), DbError> {
    let ext = match codec.trim().to_ascii_lowercase().as_str() {
        "ass" => "ass",
        "ssa" => "ssa",
        "vtt" | "webvtt" => "vtt",
        _ => "srt",
    };
    let client = build_origin_locked_client(&record.base_url, 25)?;
    let url = join_server_url(&record.base_url, stream_key)?;
    let resp = apply_plex_headers(client.get(url), client_id, Some(&record.token))
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to download Plex subtitle: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Plex subtitle download failed (HTTP {})",
            resp.status()
        )));
    }
    let bytes = read_capped_bytes(resp, MAX_SUBTITLE_DOWNLOAD_BYTES).await?;
    Ok((bytes, ext.to_string()))
}

pub async fn fetch_poster_bytes(
    record: &MediaServerConfigRecord,
    client_id: &str,
    rating_key: &str,
) -> Result<Vec<u8>, DbError> {
    let client = build_origin_locked_client(&record.base_url, 15)?;
    let meta_url = join_server_url(&record.base_url, &format!("/library/metadata/{rating_key}"))?;
    let meta_resp = apply_plex_headers(client.get(meta_url), client_id, Some(&record.token))
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to query Plex poster metadata: {e}")))?;
    if !meta_resp.status().is_success() {
        return Err(DbError::NotFound("Plex item not found".into()));
    }
    let val: Value =
        serde_json::from_slice(&read_capped_bytes(meta_resp, MAX_API_JSON_BYTES).await?)
            .map_err(|e| DbError::Validation(format!("Invalid Plex metadata JSON: {e}")))?;
    let thumb = val
        .pointer("/MediaContainer/Metadata/0/thumb")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| DbError::NotFound("Plex item has no poster image".into()))?;

    let poster_url = join_server_url(&record.base_url, thumb)?;
    let resp = apply_plex_headers(client.get(poster_url), client_id, Some(&record.token))
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Failed to fetch Plex poster: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::NotFound(format!(
            "Plex poster download failed (HTTP {})",
            resp.status()
        )));
    }
    read_capped_bytes(resp, MAX_POSTER_DOWNLOAD_BYTES).await
}

pub async fn report_progress(
    record: &MediaServerConfigRecord,
    client_id: &str,
    rating_key: &str,
    state: &str,
    position_seconds: f64,
    duration_seconds: f64,
) -> Result<(), DbError> {
    let client = build_origin_locked_client(&record.base_url, 12)?;
    let plex_state = match state {
        "playing" | "paused" | "stopped" => state,
        _ => "paused",
    };
    let time_ms = (position_seconds.max(0.0) * 1000.0).round() as i64;
    let dur_ms = (duration_seconds.max(0.0) * 1000.0).round() as i64;

    let mut url = join_server_url(&record.base_url, "/:/timeline")?;
    {
        let mut qp = url.query_pairs_mut();
        qp.append_pair("ratingKey", rating_key);
        qp.append_pair("key", &format!("/library/metadata/{rating_key}"));
        qp.append_pair("state", plex_state);
        qp.append_pair("time", &time_ms.to_string());
        if dur_ms > 0 {
            qp.append_pair("duration", &dur_ms.to_string());
        }
    }
    let resp = apply_plex_headers(client.get(url), client_id, Some(&record.token))
        .send()
        .await
        .map_err(|e| DbError::Validation(format!("Plex progress sync failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(DbError::Validation(format!(
            "Plex timeline update returned HTTP {}",
            resp.status()
        )));
    }

    if plex_state == "stopped" && duration_seconds > 0.0 && (position_seconds / duration_seconds) >= 0.90 {
        let mut scrobble_url = join_server_url(&record.base_url, "/:/scrobble")?;
        {
            let mut qp = scrobble_url.query_pairs_mut();
            qp.append_pair("identifier", "com.plexapp.plugins.library");
            qp.append_pair("key", rating_key);
        }
        let _ = apply_plex_headers(client.get(scrobble_url), client_id, Some(&record.token))
            .send()
            .await;
    }

    Ok(())
}
