pub mod client;
pub mod config;
pub mod jellyfin;
pub mod plex;
pub mod service;
pub mod types;

pub use service::{MediaServerController, UpstreamStreamTarget};
pub use types::*;

pub const MEDIA_SERVER_URI_PREFIX: &str = "kyaru-mediaserver://";

pub fn format_media_server_uri(server_uid: &str, item_id: &str) -> String {
    format!("{MEDIA_SERVER_URI_PREFIX}{server_uid}/{item_id}")
}

pub fn is_media_server_uri(uri: &str) -> bool {
    uri.trim().starts_with(MEDIA_SERVER_URI_PREFIX)
}

/// Parses `kyaru-mediaserver://<server_uid>/<item_id>` into `(server_uid, item_id)`
/// while rejecting traversal or malformed identifiers.
pub fn parse_media_server_uri(uri: &str) -> Option<(String, String)> {
    let trimmed = uri.trim();
    let rest = trimmed.strip_prefix(MEDIA_SERVER_URI_PREFIX)?;
    let (server_uid, item_id) = rest.split_once('/')?;
    if server_uid.is_empty() || item_id.is_empty() {
        return None;
    }
    if !server_uid
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    if item_id.contains('/')
        || item_id.contains('\\')
        || item_id.contains("..")
        || item_id.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some((server_uid.to_string(), item_id.to_string()))
}

/// Checks whether a subtitle track's language code or title indicates Japanese.
pub fn is_japanese_language(lang: Option<&str>, title: Option<&str>) -> bool {
    if let Some(code) = lang {
        let lower = code.trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "ja" | "jpn" | "jap" | "jp" | "japanese" | "ja-jp" | "ja_jp"
        ) {
            return true;
        }
    }
    if let Some(t) = title {
        let lower = t.to_ascii_lowercase();
        if t.contains("日本語")
            || t.contains("日本")
            || lower.contains("japanese")
            || lower.contains("[jpn]")
            || lower.contains("(jpn)")
        {
            return true;
        }
    }
    false
}

/// Returns true if a subtitle codec is a text format Kyaru can parse into cues.
pub fn is_text_subtitle_codec(codec: &str) -> bool {
    matches!(
        codec.trim().to_ascii_lowercase().as_str(),
        "srt"
            | "subrip"
            | "ass"
            | "ssa"
            | "vtt"
            | "webvtt"
            | "mov_text"
            | "tx3g"
            | "ttml"
            | "text"
            | "utf8"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_media_server_uris() {
        let uri = format_media_server_uri("srv-abc_123", "item9988");
        assert!(is_media_server_uri(&uri));
        assert_eq!(
            parse_media_server_uri(&uri),
            Some(("srv-abc_123".to_string(), "item9988".to_string()))
        );
        assert_eq!(parse_media_server_uri("kyaru-mediaserver://srv/"), None);
        assert_eq!(parse_media_server_uri("kyaru-mediaserver:///item"), None);
        assert_eq!(
            parse_media_server_uri("kyaru-mediaserver://srv/../secret"),
            None
        );
        assert_eq!(
            parse_media_server_uri("kyaru-mediaserver://srv/a/b"),
            None
        );
        assert_eq!(parse_media_server_uri("https://example.com/v.mp4"), None);
    }

    #[test]
    fn detects_japanese_subtitles_and_text_codecs() {
        assert!(is_japanese_language(Some("jpn"), None));
        assert!(is_japanese_language(Some("ja-JP"), None));
        assert!(is_japanese_language(None, Some("日本語字幕")));
        assert!(!is_japanese_language(Some("eng"), Some("English (Signs)")));

        assert!(is_text_subtitle_codec("subrip"));
        assert!(is_text_subtitle_codec("ASS"));
        assert!(!is_text_subtitle_codec("pgssub"));
        assert!(!is_text_subtitle_codec("hdmv_pgs_subtitle"));
        assert!(!is_text_subtitle_codec("dvd_subtitle"));
    }
}
