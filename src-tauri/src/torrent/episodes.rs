//! Pure filename heuristics for torrent imports: episode-number detection,
//! video/subtitle classification, Japanese subtitle pairing and work-title
//! cleanup. No I/O — everything here is unit-tested in isolation.

use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TorrentFileKind {
    Video,
    Subtitle,
    Other,
}

const VIDEO_EXTS: &[&str] = &["mkv", "mp4", "webm", "m4v", "mov", "avi", "ts", "m2ts"];
const SUBTITLE_EXTS: &[&str] = &["ass", "ssa", "srt", "vtt"];

pub fn file_extension(path: &str) -> String {
    let base = path.rsplit(['/', '\\']).next().unwrap_or(path);
    base.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn classify_file(path: &str) -> TorrentFileKind {
    let ext = file_extension(path);
    if VIDEO_EXTS.contains(&ext.as_str()) {
        TorrentFileKind::Video
    } else if SUBTITLE_EXTS.contains(&ext.as_str()) {
        TorrentFileKind::Subtitle
    } else {
        TorrentFileKind::Other
    }
}

fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn file_stem(path: &str) -> &str {
    let base = base_name(path);
    base.rsplit_once('.').map(|(s, _)| s).unwrap_or(base)
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid regex"))
}

/// Detects an episode number from a release filename. Returns `None` when no
/// confident number is present (e.g. movies, OVAs without numbers).
pub fn detect_episode_number(path: &str) -> Option<f64> {
    static SXXEYY: OnceLock<Regex> = OnceLock::new();
    static JP: OnceLock<Regex> = OnceLock::new();
    static EP: OnceLock<Regex> = OnceLock::new();
    static DASH: OnceLock<Regex> = OnceLock::new();
    static BRACKETS: OnceLock<Regex> = OnceLock::new();
    static BARE: OnceLock<Regex> = OnceLock::new();

    let stem = file_stem(path);

    if let Some(c) = re(&SXXEYY, r"(?i)\bS\d{1,2}\s*E(\d{1,4})\b").captures(stem) {
        return c[1].parse().ok();
    }
    if let Some(c) = re(&JP, r"第\s*(\d{1,4})\s*[話话回]").captures(stem) {
        return c[1].parse().ok();
    }
    if let Some(c) = re(&EP, r"(?i)(?:\bEP?|\bEpisode|#)\s*\.?\s*(\d{1,4}(?:\.\d)?)(?:v\d)?\b").captures(stem) {
        return c[1].parse().ok();
    }
    if let Some(c) = re(&DASH, r"\s-\s(\d{1,4}(?:\.\d)?)(?:v\d)?(?:\s|$|\[|\()").captures(stem) {
        return c[1].parse().ok();
    }

    // Fallback: strip bracketed tags ([Group], [1080p], (BD)) and take the last
    // standalone 1-3 digit number that is not a resolution/codec/year.
    let stripped = re(&BRACKETS, r"\[[^\]]*\]|\([^)]*\)|【[^】]*】").replace_all(stem, " ");
    let mut last: Option<f64> = None;
    for c in re(&BARE, r"(?:^|[\s_.\-])(\d{1,3})(?:v\d)?(?:$|[\s_.\-])").captures_iter(&stripped) {
        if let Ok(n) = c[1].parse::<f64>() {
            last = Some(n);
        }
    }
    last
}

/// Language hint embedded in a subtitle filename.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleLang {
    Japanese,
    Other,
    Unknown,
}

pub fn subtitle_language(path: &str) -> SubtitleLang {
    let lower = base_name(path).to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let has = |t: &str| tokens.contains(&t);
    if lower.contains("日本語")
        || lower.contains("japanese")
        || has("ja")
        || has("jp")
        || has("jpn")
        || has("jpsc")
        || has("jptc")
    {
        return SubtitleLang::Japanese;
    }
    if lower.contains("english")
        || lower.contains("简")
        || lower.contains("繁")
        || lower.contains("chinese")
        || ["en", "eng", "chs", "cht", "sc", "tc", "zh", "gb", "big5", "ko", "kor", "es", "spa", "pt", "por", "fr", "fre", "de", "ger", "ru", "rus"]
            .iter()
            .any(|t| has(t))
    {
        return SubtitleLang::Other;
    }
    SubtitleLang::Unknown
}

/// Removes a trailing language/track suffix (`.ja`, `.jpn.forced`) from a stem.
fn strip_language_suffix(stem: &str) -> String {
    let mut out = stem.to_string();
    for _ in 0..3 {
        let Some((head, tail)) = out.rsplit_once('.') else { break };
        let t = tail.to_lowercase();
        let is_tag = t.len() <= 8
            && (matches!(t.as_str(), "ja" | "jp" | "jpn" | "japanese" | "forced" | "default" | "sdh" | "full" | "signs")
                || t.chars().all(|c| c.is_ascii_digit()));
        if is_tag {
            out = head.to_string();
        } else {
            break;
        }
    }
    out
}

/// Score how well `subtitle` matches `video`; `None` = not a candidate.
fn pairing_score(video: &str, subtitle: &str) -> Option<i32> {
    let lang = subtitle_language(subtitle);
    if lang == SubtitleLang::Other {
        return None;
    }
    let lang_bonus = if lang == SubtitleLang::Japanese { 50 } else { 0 };
    let v_stem = file_stem(video).to_lowercase();
    let s_stem = strip_language_suffix(file_stem(subtitle)).to_lowercase();
    if s_stem == v_stem {
        return Some(300 + lang_bonus);
    }
    if s_stem.starts_with(&v_stem) || v_stem.starts_with(&s_stem) {
        return Some(200 + lang_bonus);
    }
    match (detect_episode_number(video), detect_episode_number(subtitle)) {
        (Some(a), Some(b)) if (a - b).abs() < f64::EPSILON => Some(100 + lang_bonus),
        _ => None,
    }
}

/// For every video index returns the best paired subtitle index (each subtitle
/// is used at most once, best matches first).
pub fn pair_subtitles(paths: &[String]) -> Vec<(usize, usize)> {
    let videos: Vec<usize> = (0..paths.len())
        .filter(|&i| classify_file(&paths[i]) == TorrentFileKind::Video)
        .collect();
    let subs: Vec<usize> = (0..paths.len())
        .filter(|&i| classify_file(&paths[i]) == TorrentFileKind::Subtitle)
        .collect();
    let mut candidates: Vec<(i32, usize, usize)> = Vec::new();
    for &v in &videos {
        for &s in &subs {
            if let Some(score) = pairing_score(&paths[v], &paths[s]) {
                candidates.push((score, v, s));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut used_v = std::collections::HashSet::new();
    let mut used_s = std::collections::HashSet::new();
    let mut pairs = Vec::new();
    for (_, v, s) in candidates {
        if used_v.contains(&v) || used_s.contains(&s) {
            continue;
        }
        used_v.insert(v);
        used_s.insert(s);
        pairs.push((v, s));
    }
    pairs.sort();
    pairs
}

/// Turns a release name into a human work title:
/// `[SubsPlease] Sousou no Frieren - 05 (1080p) [ABCD1234].mkv` → `Sousou no Frieren`.
pub fn clean_release_title(raw: &str) -> String {
    static BRACKETS: OnceLock<Regex> = OnceLock::new();
    static TAIL: OnceLock<Regex> = OnceLock::new();
    static NOISE: OnceLock<Regex> = OnceLock::new();
    static SPACES: OnceLock<Regex> = OnceLock::new();

    let mut s = base_name(raw).to_string();
    let ext = file_extension(&s);
    if classify_file(&s) != TorrentFileKind::Other || ext == "torrent" {
        s = file_stem(&s).to_string();
    }
    s = s.replace(['_', '.'], " ");
    s = re(&BRACKETS, r"\[[^\]]*\]|\([^)]*\)|【[^】]*】|「[^」]*」").replace_all(&s, " ").into_owned();
    s = re(
        &TAIL,
        r"(?i)(\s-\s\d{1,4}(?:\s*[-~]\s*\d{1,4})?(?:v\d)?\b.*$)|(\bS\d{1,2}(?:E\d{1,4})?\b.*$)|(第\s*\d+\s*[話话回].*$)|(\bE(?:p|pisode)?\s*\d{1,4}\b.*$)",
    )
    .replace_all(&s, " ")
    .into_owned();
    s = re(
        &NOISE,
        r"(?i)\b(batch|complete|1080p|720p|480p|2160p|4k|bdrip|bd|web-?dl|webrip|hevc|x26[45]|h\.?26[45]|aac|flac|10bit|8bit|multi-?subs?|dual audio)\b",
    )
    .replace_all(&s, " ")
    .into_owned();
    let collapsed = re(&SPACES, r"\s+").replace_all(&s, " ");
    let trimmed = collapsed.trim().trim_matches(|c: char| c == '-' || c == '~' || c.is_whitespace());
    if trimmed.is_empty() {
        file_stem(raw).trim().to_string()
    } else {
        trimmed.to_string()
    }
}

/// Formats a detected episode number as a unit number label.
pub fn episode_label(ep: Option<f64>, fallback_index: usize) -> String {
    match ep {
        Some(n) if n.fract() == 0.0 => format!("Ep. {}", n as i64),
        Some(n) => format!("Ep. {n}"),
        None => format!("Ep. {}", fallback_index + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_episode_patterns() {
        let cases: &[(&str, Option<f64>)] = &[
            ("[SubsPlease] Sousou no Frieren - 05 (1080p) [ABCD1234].mkv", Some(5.0)),
            ("[Erai-raws] Show - 12v2 [1080p][Multiple Subtitle].mkv", Some(12.0)),
            ("Show.S01E07.1080p.WEB-DL.mkv", Some(7.0)),
            ("ぼっち・ざ・ろっく！ 第03話「馳せサンズ」.mp4", Some(3.0)),
            ("Show EP 09 [BD 1080p].mkv", Some(9.0)),
            ("Show - 06.5 [720p].mkv", Some(6.5)),
            ("[Group] Show 11 [1080p HEVC].mkv", Some(11.0)),
            ("Show_-_04_[BD_1080p].mkv", Some(4.0)),
            ("[Group] Movie Title (2019) [1080p].mkv", None),
        ];
        for (name, want) in cases {
            assert_eq!(detect_episode_number(name), *want, "{name}");
        }
    }

    #[test]
    fn classifies_files() {
        assert_eq!(classify_file("a/b/Ep01.MKV"), TorrentFileKind::Video);
        assert_eq!(classify_file("Ep01.ja.ass"), TorrentFileKind::Subtitle);
        assert_eq!(classify_file("NCOP.txt"), TorrentFileKind::Other);
    }

    #[test]
    fn detects_subtitle_language() {
        assert_eq!(subtitle_language("Show - 01.ja.ass"), SubtitleLang::Japanese);
        assert_eq!(subtitle_language("Show - 01 [jpn].srt"), SubtitleLang::Japanese);
        assert_eq!(subtitle_language("Show - 01.日本語.srt"), SubtitleLang::Japanese);
        assert_eq!(subtitle_language("Show - 01.en.ass"), SubtitleLang::Other);
        assert_eq!(subtitle_language("Show - 01.chs.ass"), SubtitleLang::Other);
        assert_eq!(subtitle_language("Show - 01.ass"), SubtitleLang::Unknown);
    }

    #[test]
    fn pairs_japanese_subtitles_by_stem_and_episode() {
        let paths: Vec<String> = [
            "Show/Show - 01 [1080p].mkv",
            "Show/Show - 02 [1080p].mkv",
            "Show/Subs/Show - 01 [1080p].en.ass",
            "Show/Subs/Show - 01 [1080p].ja.ass",
            "Show/Subs/[JP] Show 第02話.srt",
            "Show/NCOP.mkv",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let pairs = pair_subtitles(&paths);
        assert!(pairs.contains(&(0, 3)), "{pairs:?}");
        assert!(pairs.contains(&(1, 4)), "{pairs:?}");
        assert!(!pairs.iter().any(|&(_, s)| s == 2), "english must not pair");
    }

    #[test]
    fn cleans_release_titles() {
        assert_eq!(
            clean_release_title("[SubsPlease] Sousou no Frieren - 05 (1080p) [ABCD1234].mkv"),
            "Sousou no Frieren"
        );
        assert_eq!(
            clean_release_title("[Judas] Bocchi the Rock! (Season 1) [1080p][HEVC x265 10bit][Multi-Subs] (Batch)"),
            "Bocchi the Rock!"
        );
        assert_eq!(clean_release_title("Show.S01E07.1080p.WEB-DL.mkv"), "Show");
        assert_eq!(clean_release_title("[Group] Show - 01 ~ 12 [BD]"), "Show");
    }

    #[test]
    fn formats_episode_labels() {
        assert_eq!(episode_label(Some(5.0), 0), "Ep. 5");
        assert_eq!(episode_label(Some(6.5), 0), "Ep. 6.5");
        assert_eq!(episode_label(None, 2), "Ep. 3");
    }
}
