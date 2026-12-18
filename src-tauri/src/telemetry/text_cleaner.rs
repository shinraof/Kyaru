use std::sync::OnceLock;

use regex::Regex;
use sha2::{Digest, Sha256};

fn strip_punct_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[\p{P}\p{S}\p{Z}\p{C}]+").expect("valid unicode strip regex"))
}

fn clamp_consecutive_repeats(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    if n <= 3 {
        return s.to_string();
    }

    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < n {
        let mut matched_unit_len = 0;
        let mut matched_repeats = 0;
        for unit_len in 1..=8 {
            if i + unit_len * 4 > n {
                continue;
            }
            let unit = &chars[i..i + unit_len];
            let mut count = 1;
            while i + (count + 1) * unit_len <= n
                && &chars[i + count * unit_len..i + (count + 1) * unit_len] == unit
            {
                count += 1;
            }
            if count > 3 {
                matched_unit_len = unit_len;
                matched_repeats = count;
                break;
            }
        }

        if matched_unit_len > 0 {
            for _ in 0..3 {
                for &ch in &chars[i..i + matched_unit_len] {
                    out.push(ch);
                }
            }
            i += matched_unit_len * matched_repeats;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

pub fn clean_text_for_stats(
    raw: &str,
    clamp_repetitions: bool,
    extra_regex: Option<&Regex>,
) -> (String, usize) {
    let after_extra = if let Some(re) = extra_regex {
        re.replace_all(raw, "")
    } else {
        std::borrow::Cow::Borrowed(raw)
    };
    let stripped = strip_punct_regex().replace_all(&after_extra, "");
    let cleaned = if clamp_repetitions {
        clamp_consecutive_repeats(&stripped)
    } else {
        stripped.into_owned()
    };
    let count = cleaned.chars().count();
    (cleaned, count)
}

pub fn audiovisual_cue_key(media_position_ms: Option<i64>, cleaned: &str) -> Option<(i64, u64)> {
    let pos = media_position_ms?;
    if pos < 0 || cleaned.is_empty() {
        return None;
    }
    let digest = Sha256::digest(cleaned.as_bytes());
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    Some((pos / 500, u64::from_le_bytes(bytes)))
}

pub fn sentence_normalized_hash(raw: &str) -> String {
    let normalized: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    if normalized.is_empty() {
        return String::new();
    }
    let digest = Sha256::digest(normalized.as_bytes());
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cleaner_strips_punctuation_and_clamps_stutters() {
        let (cleaned, count) = clean_text_for_stats("「あああああ！　待って待って待って待って。」", true, None);
        assert_eq!(cleaned, "あああ待って待って待って");
        assert_eq!(count, cleaned.chars().count());

        let extra = Regex::new(r"\[[^\]]+\]").unwrap();
        let (with_extra, _) = clean_text_for_stats("[SFX] 静かだ…", true, Some(&extra));
        assert_eq!(with_extra, "静かだ");
    }

    #[test]
    fn sentence_normalized_hash_collapses_whitespace() {
        let h1 = sentence_normalized_hash("  猫が  走る。\n");
        let h2 = sentence_normalized_hash("猫が 走る。");
        assert!(!h1.is_empty());
        assert_eq!(h1, h2);
        assert_eq!(sentence_normalized_hash("   \t\n "), "");
    }
}
