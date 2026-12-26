use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaCategory {
    Watching,
    Listening,
    Reading,
    Playing,
}

impl MediaCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Watching => "Watching",
            Self::Listening => "Listening",
            Self::Reading => "Reading",
            Self::Playing => "Playing",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "watching" => Ok(Self::Watching),
            "listening" => Ok(Self::Listening),
            "reading" => Ok(Self::Reading),
            "playing" => Ok(Self::Playing),
            other => Err(format!("Unknown category: {other}")),
        }
    }

    pub fn is_clock_paced(self) -> bool {
        matches!(self, Self::Watching | Self::Listening)
    }

    pub fn infer_default_from_subcategory(subcategory: &str) -> Option<Self> {
        let lower = subcategory.trim().to_ascii_lowercase();
        if lower.is_empty() || lower == "unknown" {
            return None;
        }

        if contains_any_substring(
            &lower,
            &[
                "podcast",
                "audiobook",
                "drama cd",
                "audio",
                "radio",
                "asmr",
                "music",
                "song",
            ],
        ) {
            return Some(Self::Listening);
        }

        if contains_any_substring(
            &lower,
            &[
                "visual novel",
                "video game",
                "videogame",
                "jrpg",
                "rpg",
                "eroge",
                "galge",
                "otome",
                "nakige",
                "game",
            ],
        ) || contains_any_ascii_word(&lower, &["vn", "adv"])
        {
            return Some(Self::Playing);
        }

        if contains_any_substring(
            &lower,
            &[
                "anime",
                "movie",
                "film",
                "drama",
                "youtube",
                "livestream",
                "stream",
                "tv",
                "documentary",
                "live action",
                "live-action",
                "video",
            ],
        ) || contains_any_ascii_word(&lower, &["ova", "ona", "show"])
        {
            return Some(Self::Watching);
        }

        if contains_any_substring(
            &lower,
            &[
                "book",
                "light novel",
                "web novel",
                "webnovel",
                "novel",
                "manga",
                "comic",
                "manhwa",
                "manhua",
                "webtoon",
                "doujin",
                "article",
                "essay",
                "news",
                "non-fiction",
                "nonfiction",
                "magazine",
                "textbook",
                "reader",
                "graded reader",
            ],
        ) || contains_any_ascii_word(&lower, &["ln", "wn"])
        {
            return Some(Self::Reading);
        }

        None
    }

    pub fn infer_from_subcategory(subcategory: &str) -> Self {
        Self::infer_default_from_subcategory(subcategory).unwrap_or(Self::Reading)
    }
}

fn contains_any_substring(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn contains_any_ascii_word(haystack: &str, words: &[&str]) -> bool {
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| !tok.is_empty() && words.contains(&tok))
}

pub fn is_manga_subcategory(subcategory: &str) -> bool {
    let lower = subcategory.trim().to_ascii_lowercase();
    lower.contains("manga")
        || lower.contains("comic")
        || lower.contains("manhwa")
        || lower.contains("webtoon")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkStatus {
    Active,
    Archived,
}

impl WorkStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Archived => "Archived",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, String> {
        match s {
            "Active" => Ok(Self::Active),
            "Archived" => Ok(Self::Archived),
            other => Err(format!("Unknown work status: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackingStatus {
    Ongoing,
    Complete,
    Paused,
    Dropped,
    #[serde(rename = "Not Started")]
    NotStarted,
    Untracked,
}

impl TrackingStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ongoing => "Ongoing",
            Self::Complete => "Complete",
            Self::Paused => "Paused",
            Self::Dropped => "Dropped",
            Self::NotStarted => "Not Started",
            Self::Untracked => "Untracked",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, String> {
        match s {
            "Ongoing" => Ok(Self::Ongoing),
            "Complete" => Ok(Self::Complete),
            "Paused" => Ok(Self::Paused),
            "Dropped" => Ok(Self::Dropped),
            "Not Started" => Ok(Self::NotStarted),
            "Untracked" => Ok(Self::Untracked),
            other => Err(format!("Unknown tracking status: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UnitKind {
    Volume,
    Chapter,
    Episode,
    Route,
    Part,
}

impl UnitKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Chapter => "chapter",
            Self::Episode => "episode",
            Self::Route => "route",
            Self::Part => "part",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, String> {
        match s {
            "volume" => Ok(Self::Volume),
            "chapter" => Ok(Self::Chapter),
            "episode" => Ok(Self::Episode),
            "route" => Ok(Self::Route),
            "part" => Ok(Self::Part),
            other => Err(format!("Unknown unit kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagNamespace {
    Genre,
    Tag,
    Custom,
}

impl TagNamespace {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Genre => "genre",
            Self::Tag => "tag",
            Self::Custom => "custom",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, String> {
        match s {
            "genre" => Ok(Self::Genre),
            "tag" => Ok(Self::Tag),
            "custom" => Ok(Self::Custom),
            other => Err(format!("Unknown tag namespace: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Work {
    #[serde(skip)]
    pub(crate) id: i64,
    pub uid: String,
    pub title: String,
    pub variant: String,
    pub category: MediaCategory,
    pub subcategory: String,
    pub status: WorkStatus,
    pub tracking_status: TrackingStatus,
    pub language: String,
    pub description: String,
    pub cover_blob_sha256: Option<String>,
    pub character_count_target: i64,
    pub unit_count_target: i64,
    pub extra_data: BTreeMap<String, String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

/// Lean collection summary (omits potentially multi-KB `description` text).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkSummary {
    pub uid: String,
    pub title: String,
    pub variant: String,
    pub category: MediaCategory,
    pub subcategory: String,
    pub status: WorkStatus,
    pub tracking_status: TrackingStatus,
    pub language: String,
    pub cover_blob_sha256: Option<String>,
    pub character_count_target: i64,
    pub unit_count_target: i64,
    pub extra_data: BTreeMap<String, String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub updated_by_device_id: String,
    pub tag_uids: Vec<String>,
    pub unit_count: i64,
    pub completed_unit_count: i64,
    pub total_unit_chars: i64,
    pub first_activity_date: Option<String>,
    pub last_activity_date: Option<String>,
    pub logged_seconds: f64,
    pub logged_characters: i64,
    pub session_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorkInput {
    pub title: String,
    #[serde(default)]
    pub variant: String,
    pub category: MediaCategory,
    #[serde(default = "default_subcategory")]
    pub subcategory: String,
    #[serde(default = "default_work_status")]
    pub status: WorkStatus,
    #[serde(default = "default_tracking_status")]
    pub tracking_status: TrackingStatus,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub cover_blob_sha256: Option<String>,
    #[serde(default)]
    pub character_count_target: i64,
    #[serde(default)]
    pub unit_count_target: i64,
    #[serde(default)]
    pub extra_data: BTreeMap<String, String>,
    #[serde(default)]
    pub tag_uids: Vec<String>,
}

fn default_subcategory() -> String {
    "Unknown".to_string()
}

fn default_work_status() -> WorkStatus {
    WorkStatus::Active
}

fn default_tracking_status() -> TrackingStatus {
    TrackingStatus::Ongoing
}

fn default_language() -> String {
    "Japanese".to_string()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateWorkInput {
    pub uid: String,
    pub title: String,
    #[serde(default)]
    pub variant: String,
    pub category: MediaCategory,
    pub subcategory: String,
    pub status: WorkStatus,
    pub tracking_status: TrackingStatus,
    pub language: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub cover_blob_sha256: Option<String>,
    #[serde(default)]
    pub character_count_target: i64,
    #[serde(default)]
    pub unit_count_target: i64,
    #[serde(default)]
    pub extra_data: BTreeMap<String, String>,
    #[serde(default)]
    pub tag_uids: Option<Vec<String>>,
    #[serde(default)]
    pub expected_updated_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unit {
    #[serde(skip)]
    #[allow(dead_code)]
    pub(crate) id: i64,
    pub uid: String,
    #[serde(skip)]
    #[allow(dead_code)]
    pub(crate) work_id: i64,
    pub work_uid: String,
    pub unit_kind: UnitKind,
    pub sort_index: i64,
    pub number_label: String,
    pub title: String,
    pub character_count: i64,
    pub page_count: i64,
    pub duration_seconds: i64,
    pub cover_blob_sha256: Option<String>,
    pub tracking_status: TrackingStatus,
    pub media_asset_uri: Option<String>,
    pub media_asset_sha256: Option<String>,
    pub reader_progress_json: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertUnitInput {
    pub uid: Option<String>,
    pub work_uid: String,
    #[serde(default = "default_unit_kind")]
    pub unit_kind: UnitKind,
    #[serde(default)]
    pub sort_index: i64,
    #[serde(default)]
    pub number_label: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub character_count: i64,
    #[serde(default)]
    pub page_count: i64,
    #[serde(default)]
    pub duration_seconds: i64,
    #[serde(default)]
    pub cover_blob_sha256: Option<String>,
    #[serde(default = "default_unit_tracking")]
    pub tracking_status: TrackingStatus,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScaffoldUnitInput {
    #[serde(default = "default_unit_kind")]
    pub unit_kind: UnitKind,
    #[serde(default)]
    pub sort_index: i64,
    #[serde(default)]
    pub number_label: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub character_count: i64,
    #[serde(default)]
    pub page_count: i64,
    #[serde(default)]
    pub duration_seconds: i64,
    #[serde(default)]
    pub cover_blob_sha256: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyMetadataImportInput {
    #[serde(default)]
    pub work_uid: Option<String>,
    #[serde(default)]
    pub expected_updated_at: Option<i64>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub category: Option<MediaCategory>,
    #[serde(default)]
    pub subcategory: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cover_blob_sha256: Option<String>,
    #[serde(default)]
    pub character_count_target: Option<i64>,
    #[serde(default)]
    pub unit_count_target: Option<i64>,
    #[serde(default)]
    pub extra_data_patch: BTreeMap<String, String>,
    #[serde(default)]
    pub add_tags: Vec<CreateTagInput>,
    #[serde(default)]
    pub scaffold_units: Vec<ScaffoldUnitInput>,
}

fn default_unit_kind() -> UnitKind {
    UnitKind::Volume
}

fn default_unit_tracking() -> TrackingStatus {
    TrackingStatus::NotStarted
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    #[serde(skip)]
    #[allow(dead_code)]
    pub(crate) id: i64,
    pub uid: String,
    pub namespace: TagNamespace,
    pub name: String,
    pub color: String,
    pub updated_at: i64,
    pub updated_by_device_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTagInput {
    #[serde(default = "default_tag_ns")]
    pub namespace: TagNamespace,
    pub name: String,
    #[serde(default)]
    pub color: String,
}

fn default_tag_ns() -> TagNamespace {
    TagNamespace::Tag
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySnapshotRequest {
    #[serde(default)]
    pub include_archived: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySnapshot {
    pub works: Vec<WorkSummary>,
    pub tags: Vec<Tag>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkDetail {
    pub work: Work,
    pub tags: Vec<Tag>,
    pub units: Vec<Unit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeWorksInput {
    pub source_work_uid: String,
    pub target_work_uid: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeWorksResult {
    pub target_work: WorkDetail,
    pub merged_source_work_uid: String,
    pub moved_units: usize,
    pub merged_units: usize,
    pub moved_sessions: usize,
    pub moved_milestones: usize,
    pub moved_events: usize,
    pub added_tags: usize,
}

fn default_library_view_mode() -> String {
    "grid".to_string()
}

fn default_library_grid_zoom() -> u16 {
    100
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryUiPreferences {
    #[serde(default = "default_library_view_mode")]
    pub view_mode: String,
    #[serde(default = "default_library_grid_zoom")]
    pub grid_zoom: u16,
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default)]
    pub group_by_category: bool,
    #[serde(default)]
    pub sort_config: Option<serde_json::Value>,
}

impl Default for LibraryUiPreferences {
    fn default() -> Self {
        Self {
            view_mode: default_library_view_mode(),
            grid_zoom: default_library_grid_zoom(),
            include_archived: false,
            group_by_category: false,
            sort_config: None,
        }
    }
}

impl LibraryUiPreferences {
    pub fn normalized(&self) -> Self {
        let view_mode = match self.view_mode.as_str() {
            "poster" | "grid" | "list" => self.view_mode.clone(),
            _ => default_library_view_mode(),
        };
        Self {
            view_mode,
            grid_zoom: self.grid_zoom.clamp(75, 150),
            include_archived: self.include_archived,
            group_by_category: self.group_by_category,
            sort_config: self.sort_config.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MediaCategory;

    #[test]
    fn infer_default_from_subcategory_respects_priority_and_word_boundaries() {
        // Listening checked first (beats Reading "book" and Watching "drama")
        for label in [
            "Podcast",
            "Audiobook",
            "Audio Book",
            "Drama CD",
            "Audio Drama",
            "Radio",
            "ASMR",
            "Music",
            "Anime Song",
        ] {
            assert_eq!(
                MediaCategory::infer_default_from_subcategory(label),
                Some(MediaCategory::Listening),
                "expected Listening for {label:?}"
            );
        }

        // Playing checked second (beats Watching "video" and Reading "novel")
        for label in [
            "Video Game",
            "Videogame",
            "Visual Novel",
            "JRPG",
            "RPG",
            "Eroge",
            "Galge",
            "Otome",
            "Nakige",
            "Game",
            "VN",
            "JP-VN",
            "ADV",
            "VN/ADV",
        ] {
            assert_eq!(
                MediaCategory::infer_default_from_subcategory(label),
                Some(MediaCategory::Playing),
                "expected Playing for {label:?}"
            );
        }

        // Watching checked third
        for label in [
            "Anime",
            "Movie",
            "Film",
            "Drama",
            "J-Drama",
            "YouTube",
            "Livestream",
            "Stream",
            "TV",
            "Documentary",
            "Live Action",
            "Live-Action",
            "Video",
            "OVA",
            "Anime (OVA)",
            "ONA",
            "TV Show",
            "Show",
        ] {
            assert_eq!(
                MediaCategory::infer_default_from_subcategory(label),
                Some(MediaCategory::Watching),
                "expected Watching for {label:?}"
            );
        }

        // Reading checked fourth
        for label in [
            "Book",
            "Light Novel",
            "Web Novel",
            "Webnovel",
            "Novel",
            "Manga",
            "Comic",
            "Manhwa",
            "Manhua",
            "Webtoon",
            "Doujin",
            "Article",
            "Essay",
            "News",
            "Non-Fiction",
            "Nonfiction",
            "Magazine",
            "Textbook",
            "Reader",
            "Graded Reader",
            "LN",
            "JP-LN",
            "WN",
        ] {
            assert_eq!(
                MediaCategory::infer_default_from_subcategory(label),
                Some(MediaCategory::Reading),
                "expected Reading for {label:?}"
            );
        }

        // Word-boundary false positives & empty/unknown/custom labels return None
        for label in [
            "",
            "   ",
            "Unknown",
            "unknown",
            "Nova",
            "Oval",
            "Persona",
            "Shower",
            "Showcase",
            "Adventure",
            "Online",
            "Crown",
            "Event",
            "Custom Format",
        ] {
            assert_eq!(
                MediaCategory::infer_default_from_subcategory(label),
                None,
                "expected None for {label:?}"
            );
            assert_eq!(
                MediaCategory::infer_from_subcategory(label),
                MediaCategory::Reading,
                "expected backwards-compatible Reading fallback for {label:?}"
            );
        }
    }
}
