use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::video::VideoSubtitleTrack;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaServerKind {
    Jellyfin,
    Plex,
}

impl MediaServerKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Jellyfin => "jellyfin",
            Self::Plex => "plex",
        }
    }
}

/// Internal stored record persisted in local-only SQLite `settings`
/// (excluded from M5 sync snapshots; never serialized directly to frontend).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerConfigRecord {
    pub uid: String,
    pub kind: MediaServerKind,
    pub name: String,
    pub base_url: String,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_identifier: Option<String>,
    #[serde(default = "default_sync_two_way")]
    pub sync_progress_two_way: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

fn default_sync_two_way() -> bool {
    true
}

impl MediaServerConfigRecord {
    pub fn to_summary(&self) -> MediaServerSummary {
        MediaServerSummary {
            uid: self.uid.clone(),
            kind: self.kind,
            name: self.name.clone(),
            base_url: self.base_url.clone(),
            user_id: self.user_id.clone(),
            username: self.username.clone(),
            machine_identifier: self.machine_identifier.clone(),
            has_token: !self.token.trim().is_empty(),
            sync_progress_two_way: self.sync_progress_two_way,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

/// Safe DTO exposed to frontend UI — never includes raw auth tokens.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerSummary {
    pub uid: String,
    pub kind: MediaServerKind,
    pub name: String,
    pub base_url: String,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub machine_identifier: Option<String>,
    pub has_token: bool,
    pub sync_progress_two_way: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMediaServerInput {
    #[serde(default)]
    pub uid: Option<String>,
    pub kind: MediaServerKind,
    pub name: String,
    pub base_url: String,
    /// Optional on edit: when `None` or blank for an existing server, preserves stored token.
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub machine_identifier: Option<String>,
    #[serde(default = "default_sync_two_way")]
    pub sync_progress_two_way: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JellyfinSignInInput {
    #[serde(default)]
    pub existing_uid: Option<String>,
    pub name: String,
    pub base_url: String,
    pub username: String,
    pub password: String,
    #[serde(default = "default_sync_two_way")]
    pub sync_progress_two_way: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JellyfinUserOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListJellyfinUsersInput {
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub server_uid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlexPinStartResult {
    pub pin_id: u64,
    pub code: String,
    pub auth_url: String,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlexDiscoveredConnection {
    pub uri: String,
    pub local: bool,
    pub relay: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlexDiscoveredServer {
    pub name: String,
    pub machine_identifier: String,
    pub owned: bool,
    pub connections: Vec<PlexDiscoveredConnection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlexPinPollResult {
    pub completed: bool,
    pub expired: bool,
    pub username: Option<String>,
    pub discovered_servers: Vec<PlexDiscoveredServer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletePlexPinServerInput {
    pub pin_id: u64,
    #[serde(default)]
    pub existing_uid: Option<String>,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub machine_identifier: Option<String>,
    #[serde(default = "default_sync_two_way")]
    pub sync_progress_two_way: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerTestResult {
    pub connected: bool,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub user_name: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerLibrary {
    pub id: String,
    pub name: String,
    pub collection_type: String,
    pub item_count: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerSeries {
    pub id: String,
    pub server_uid: String,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub overview: String,
    pub episode_count: Option<usize>,
    pub has_poster: bool,
    pub provider_ids: BTreeMap<String, String>,
    pub already_imported_work_uid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerSeason {
    pub id: String,
    pub season_number: i32,
    pub title: String,
    pub episode_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerEpisode {
    pub id: String,
    pub server_uid: String,
    pub series_id: String,
    pub season_number: i32,
    pub episode_number: i32,
    pub number_label: String,
    pub title: String,
    pub overview: String,
    pub duration_seconds: f64,
    pub watched: bool,
    pub resume_position_seconds: f64,
    pub has_japanese_text_subs: bool,
    pub already_imported_unit_uid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerSeriesDetail {
    pub series: MediaServerSeries,
    pub seasons: Vec<MediaServerSeason>,
    pub episodes: Vec<MediaServerEpisode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportMediaServerSeriesInput {
    pub server_uid: String,
    pub series_id: String,
    #[serde(default)]
    pub episode_ids: Vec<String>,
    #[serde(default)]
    pub target_work_uid: Option<String>,
    #[serde(default)]
    pub subcategory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportMediaServerSeriesResult {
    pub work_uid: String,
    pub title: String,
    pub imported_count: usize,
    pub updated_count: usize,
    pub first_unit_uid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshMediaServerWorkResult {
    pub work_uid: String,
    pub added_count: usize,
    pub updated_count: usize,
    pub total_episodes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerSubtitleTrackInfo {
    pub track_id: String,
    pub stream_index: i32,
    pub language: Option<String>,
    pub title: Option<String>,
    pub codec: String,
    pub is_text: bool,
    pub is_external: bool,
    pub is_japanese: bool,
    pub downloadable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaServerPlaybackContext {
    pub unit_uid: String,
    pub server_uid: String,
    pub server_kind: MediaServerKind,
    pub item_id: String,
    pub sync_progress_two_way: bool,
    pub remote_position_seconds: f64,
    pub remote_duration_seconds: f64,
    pub remote_watched: bool,
    pub remote_last_played_ms: Option<i64>,
    pub subtitle_tracks: Vec<MediaServerSubtitleTrackInfo>,
    pub auto_fetched_subtitles: Option<VideoSubtitleTrack>,
    pub subtitle_notice: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportMediaServerProgressInput {
    pub unit_uid: String,
    /// `"playing"` | `"paused"` | `"stopped"`
    pub state: String,
    pub position_seconds: f64,
    pub duration_seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchMediaServerSubtitleInput {
    pub unit_uid: String,
    pub track_id: String,
}
