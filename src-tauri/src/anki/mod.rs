pub mod sync;

pub use sync::{
    apply_anki_mirror_batch_conn, spawn_anki_background_sync, sync_anki_mirror,
    validate_anki_endpoint, AnkiCardInput, AnkiNoteInput, AnkiReviewInput, AnkiSyncConfig,
    AnkiSyncResult,
};

/// Strips `<rt>...</rt>`, `<rp>...</rp>`, and HTML tags from an Anki field value,
/// returning a clean headword string suitable for matching against `words.headword`.
pub fn strip_anki_html_headword(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    let mut skip_depth = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel_end) = raw[i..].find('>') {
                let tag = &raw[i + 1..i + rel_end];
                let trimmed = tag.trim().to_ascii_lowercase();
                if trimmed == "rt"
                    || trimmed.starts_with("rt ")
                    || trimmed == "rp"
                    || trimmed.starts_with("rp ")
                {
                    skip_depth += 1;
                } else if trimmed == "/rt" || trimmed == "/rp" {
                    skip_depth = skip_depth.saturating_sub(1);
                }
                i += rel_end + 1;
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        if skip_depth == 0 {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .trim()
        .to_string()
}
