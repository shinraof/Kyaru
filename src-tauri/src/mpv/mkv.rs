//! Pure-Rust Matroska embedded subtitle extractor powered by `matroska-demuxer`.
//!
//! Extracts text-based subtitle tracks (`S_TEXT/ASS`, `S_TEXT/SSA`,
//! `S_TEXT/UTF8`, `S_TEXT/WEBVTT`) into Kyaru's unified `SubtitleCue` format
//! (`source: "embedded"`), and clearly flags bitmap codecs (`PGS`, `VobSub`,
//! `DVBSUB`) as non-text.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use matroska_demuxer::{Frame, MatroskaFile, TrackType};
use serde::{Deserialize, Serialize};

use crate::db::error::DbError;
use crate::video::{parse_subtitle_content, SubtitleCue};

const MAX_EXTRACTED_CACHE_ENTRIES: usize = 16;

type ExtractionCacheKey = (PathBuf, u64, u128, usize);

fn extraction_cache() -> &'static Mutex<HashMap<ExtractionCacheKey, ExtractedMkvSubtitle>> {
    static CACHE: OnceLock<Mutex<HashMap<ExtractionCacheKey, ExtractedMkvSubtitle>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MkvSubtitleCodecKind {
    Ass,
    Ssa,
    Utf8,
    WebVtt,
    Bitmap,
    Unsupported,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MkvSubtitleTrackInfo {
    /// 0-based index among subtitle tracks in the container (also usable as `trackIndex`).
    pub track_index: usize,
    /// Matroska track number (1-based).
    pub track_number: u64,
    pub codec_id: String,
    pub codec_kind: MkvSubtitleCodecKind,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_text: bool,
    pub is_bitmap: bool,
}

pub fn classify_mkv_subtitle_codec(codec_id: &str) -> MkvSubtitleCodecKind {
    match codec_id.trim().to_ascii_uppercase().as_str() {
        "S_TEXT/ASS" => MkvSubtitleCodecKind::Ass,
        "S_TEXT/SSA" => MkvSubtitleCodecKind::Ssa,
        "S_TEXT/UTF8" | "S_TEXT/ASCII" => MkvSubtitleCodecKind::Utf8,
        "S_TEXT/WEBVTT" => MkvSubtitleCodecKind::WebVtt,
        "S_HDMV/PGS" | "S_VOBSUB" | "S_DVBSUB" | "S_HDMV/TEXTST" => MkvSubtitleCodecKind::Bitmap,
        _ => MkvSubtitleCodecKind::Unsupported,
    }
}

pub fn format_hint_for_codec(kind: MkvSubtitleCodecKind) -> &'static str {
    match kind {
        MkvSubtitleCodecKind::Ass => "ass",
        MkvSubtitleCodecKind::Ssa => "ssa",
        MkvSubtitleCodecKind::WebVtt => "vtt",
        MkvSubtitleCodecKind::Utf8 => "srt",
        MkvSubtitleCodecKind::Bitmap | MkvSubtitleCodecKind::Unsupported => "txt",
    }
}

fn format_srt_timestamp(seconds: f64) -> String {
    let total_ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let m = (total_s / 60) % 60;
    let h = total_s / 3600;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

fn format_ass_timestamp(seconds: f64) -> String {
    let total_cs = (seconds.max(0.0) * 100.0).round() as u64;
    let cs = total_cs % 100;
    let total_s = total_cs / 100;
    let s = total_s % 60;
    let m = (total_s / 60) % 60;
    let h = total_s / 3600;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

/// Converts a Matroska ASS/SSA block payload (`ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text`)
/// into a standard ASS `Dialogue:` event line, with a resilient fallback for shorter legacy SSA blocks.
fn mkv_ass_block_to_dialogue(raw: &str, start_s: f64, end_s: f64) -> Option<String> {
    let start_ts = format_ass_timestamp(start_s);
    let end_ts = format_ass_timestamp(end_s);
    if let Some((_read_order, rest)) = raw.split_once(',') {
        let mut parts = rest.splitn(8, ',');
        if let (
            Some(layer),
            Some(style),
            Some(name),
            Some(margin_l),
            Some(margin_r),
            Some(margin_v),
            Some(effect),
            Some(text),
        ) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) {
            return Some(format!(
                "Dialogue: {},{start_ts},{end_ts},{},{},{},{},{},{},{text}",
                layer.trim(),
                style.trim(),
                name.trim(),
                margin_l.trim(),
                margin_r.trim(),
                margin_v.trim(),
                effect.trim(),
            ));
        }
        // Fallback for non-standard/legacy SSA blocks with fewer comma fields:
        // preserve the final text payload instead of silently dropping the cue.
        let fallback_text = rest.rsplit_once(',').map(|(_, t)| t).unwrap_or(rest).trim();
        if !fallback_text.is_empty() {
            return Some(format!(
                "Dialogue: 0,{start_ts},{end_ts},Default,,0,0,0,,{fallback_text}"
            ));
        }
    }
    let plain = raw.trim();
    if plain.is_empty() {
        return None;
    }
    Some(format!("Dialogue: 0,{start_ts},{end_ts},Default,,0,0,0,,{plain}"))
}

/// Lists subtitle tracks in a Matroska file on disk.
pub fn list_mkv_subtitle_tracks_path(path: &Path) -> Result<Vec<MkvSubtitleTrackInfo>, DbError> {
    let file = File::open(path)?;
    list_mkv_subtitle_tracks(BufReader::new(file))
}

pub fn list_mkv_subtitle_tracks<R: Read + Seek>(
    reader: R,
) -> Result<Vec<MkvSubtitleTrackInfo>, DbError> {
    let mkv = MatroskaFile::open(reader)
        .map_err(|e| DbError::Validation(format!("Failed to parse Matroska container: {e}")))?;
    let mut out = Vec::new();
    for track in mkv.tracks() {
        if track.track_type() != TrackType::Subtitle {
            continue;
        }
        let codec_id = track.codec_id().to_string();
        let codec_kind = classify_mkv_subtitle_codec(&codec_id);
        let is_bitmap = codec_kind == MkvSubtitleCodecKind::Bitmap;
        let is_text = matches!(
            codec_kind,
            MkvSubtitleCodecKind::Ass
                | MkvSubtitleCodecKind::Ssa
                | MkvSubtitleCodecKind::Utf8
                | MkvSubtitleCodecKind::WebVtt
        );
        let language = track
            .language_bcp47()
            .or_else(|| track.language())
            .map(ToString::to_string);
        out.push(MkvSubtitleTrackInfo {
            track_index: out.len(),
            track_number: track.track_number().get(),
            codec_id,
            codec_kind,
            language,
            title: track.name().map(ToString::to_string),
            is_text,
            is_bitmap,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct ExtractedMkvSubtitle {
    pub info: MkvSubtitleTrackInfo,
    pub format: String,
    pub cues: Vec<SubtitleCue>,
}

/// Extracts an embedded text subtitle track from a Matroska file on disk,
/// caching results by `(canonical_path, size, mtime, track_selector)` to avoid
/// repeatedly scanning multi-GB files.
/// `track_selector` accepts either the 0-based subtitle track index or the
/// 1-based Matroska track number if no subtitle track matched by index.
pub fn extract_mkv_subtitle_path(
    path: &Path,
    track_selector: usize,
) -> Result<ExtractedMkvSubtitle, DbError> {
    let meta = std::fs::metadata(path)?;
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let cache_key: ExtractionCacheKey = (canonical, meta.len(), mtime_ms, track_selector);

    if let Ok(cache) = extraction_cache().lock() {
        if let Some(hit) = cache.get(&cache_key) {
            return Ok(hit.clone());
        }
    }

    let file = File::open(path)?;
    let extracted = extract_mkv_subtitle(BufReader::new(file), track_selector)?;

    if let Ok(mut cache) = extraction_cache().lock() {
        if cache.len() >= MAX_EXTRACTED_CACHE_ENTRIES {
            cache.clear();
        }
        cache.insert(cache_key, extracted.clone());
    }
    Ok(extracted)
}

pub fn extract_mkv_subtitle<R: Read + Seek>(
    reader: R,
    track_selector: usize,
) -> Result<ExtractedMkvSubtitle, DbError> {
    let mut mkv = MatroskaFile::open(reader)
        .map_err(|e| DbError::Validation(format!("Failed to parse Matroska container: {e}")))?;
    let timestamp_scale_ns = mkv.info().timestamp_scale().get() as f64;

    let mut sub_tracks: Vec<(MkvSubtitleTrackInfo, Vec<u8>)> = Vec::new();
    for track in mkv.tracks() {
        if track.track_type() != TrackType::Subtitle {
            continue;
        }
        let codec_id = track.codec_id().to_string();
        let codec_kind = classify_mkv_subtitle_codec(&codec_id);
        let is_bitmap = codec_kind == MkvSubtitleCodecKind::Bitmap;
        let is_text = matches!(
            codec_kind,
            MkvSubtitleCodecKind::Ass
                | MkvSubtitleCodecKind::Ssa
                | MkvSubtitleCodecKind::Utf8
                | MkvSubtitleCodecKind::WebVtt
        );
        let language = track
            .language_bcp47()
            .or_else(|| track.language())
            .map(ToString::to_string);
        let info = MkvSubtitleTrackInfo {
            track_index: sub_tracks.len(),
            track_number: track.track_number().get(),
            codec_id,
            codec_kind,
            language,
            title: track.name().map(ToString::to_string),
            is_text,
            is_bitmap,
        };
        let private = track.codec_private().map(|b| b.to_vec()).unwrap_or_default();
        sub_tracks.push((info, private));
    }

    if sub_tracks.is_empty() {
        return Err(DbError::NotFound(
            "No embedded subtitle tracks found in this container".into(),
        ));
    }

    let (info, codec_private) = sub_tracks
        .iter()
        .find(|(t, _)| t.track_index == track_selector)
        .or_else(|| {
            sub_tracks
                .iter()
                .find(|(t, _)| t.track_number == track_selector as u64)
        })
        .cloned()
        .ok_or_else(|| {
            DbError::NotFound(format!("Embedded subtitle track {track_selector} not found"))
        })?;

    if info.is_bitmap {
        return Err(DbError::Validation(format!(
            "Subtitle track '{}' ({}) is a bitmap track (PGS/VobSub) and cannot be extracted as text",
            info.title.as_deref().unwrap_or("Subtitle"),
            info.codec_id
        )));
    }
    if !info.is_text {
        return Err(DbError::Validation(format!(
            "Subtitle codec '{}' is not supported for text extraction",
            info.codec_id
        )));
    }

    let target_num = info.track_number;
    let format = format_hint_for_codec(info.codec_kind).to_string();
    let mut raw_output = String::new();
    if matches!(
        info.codec_kind,
        MkvSubtitleCodecKind::Ass | MkvSubtitleCodecKind::Ssa
    ) {
        if !codec_private.is_empty() {
            raw_output.push_str(&String::from_utf8_lossy(&codec_private));
            if !raw_output.ends_with('\n') {
                raw_output.push('\n');
            }
        }
        if !raw_output.contains("[Events]") {
            raw_output.push_str("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n");
        }
    }

    let mut srt_seq = 1usize;
    let mut frame = Frame::default();
    while mkv
        .next_frame(&mut frame)
        .map_err(|e| DbError::Validation(format!("Error reading Matroska frames: {e}")))?
    {
        if frame.track != target_num {
            continue;
        }
        let start_s = (frame.timestamp as f64) * timestamp_scale_ns / 1_000_000_000.0;
        let end_s = frame
            .duration
            .map(|d| start_s + (d as f64) * timestamp_scale_ns / 1_000_000_000.0)
            .unwrap_or(start_s + 2.5);
        let text = String::from_utf8_lossy(&frame.data);
        let trimmed = text.trim_matches(|c| c == '\0' || c == '\r' || c == '\n');
        if trimmed.is_empty() {
            continue;
        }

        match info.codec_kind {
            MkvSubtitleCodecKind::Ass | MkvSubtitleCodecKind::Ssa => {
                if let Some(line) = mkv_ass_block_to_dialogue(trimmed, start_s, end_s) {
                    raw_output.push_str(&line);
                    raw_output.push('\n');
                }
            }
            MkvSubtitleCodecKind::Utf8 | MkvSubtitleCodecKind::WebVtt => {
                raw_output.push_str(&format!(
                    "{srt_seq}\n{} --> {}\n{trimmed}\n\n",
                    format_srt_timestamp(start_s),
                    format_srt_timestamp(end_s)
                ));
                srt_seq += 1;
            }
            _ => {}
        }
    }

    let parse_hint = if format == "vtt" { "srt" } else { format.as_str() };
    let cues = parse_subtitle_content(&raw_output, parse_hint);

    Ok(ExtractedMkvSubtitle { info, format, cues })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn ebml_vint_size(len: usize) -> Vec<u8> {
        assert!(len < 0x7f);
        vec![0x80 | (len as u8)]
    }

    fn elem(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(id.len() + 1 + body.len());
        out.extend_from_slice(id);
        out.extend_from_slice(&ebml_vint_size(body.len()));
        out.extend_from_slice(body);
        out
    }

    fn elem_unknown(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(id);
        out.push(0x01);
        out.extend_from_slice(&[0xff; 7]);
        out.extend_from_slice(body);
        out
    }

    fn elem_u8(id: &[u8], val: u8) -> Vec<u8> {
        elem(id, &[val])
    }

    fn build_synthetic_mkv(codec_id: &str, payload: &[u8], codec_private: &[u8]) -> Vec<u8> {
        let mut ebml_body = Vec::new();
        ebml_body.extend_from_slice(&elem(&[0x42, 0x82], b"matroska")); // DocType
        ebml_body.extend_from_slice(&elem_u8(&[0x42, 0x87], 4)); // DocTypeVersion
        ebml_body.extend_from_slice(&elem_u8(&[0x42, 0x85], 2)); // DocTypeReadVersion
        let header = elem(&[0x1a, 0x45, 0xdf, 0xa3], &ebml_body);

        // Info: TimestampScale = 1_000_000 ns (1 ms), MuxingApp, WritingApp
        let mut info_body = Vec::new();
        info_body.extend_from_slice(&elem(&[0x2a, 0xd7, 0xb1], &1_000_000u32.to_be_bytes()));
        info_body.extend_from_slice(&elem(&[0x4d, 0x80], b"kyaru-test"));
        info_body.extend_from_slice(&elem(&[0x57, 0x41], b"kyaru-test"));
        let info = elem(&[0x15, 0x49, 0xa9, 0x66], &info_body);

        // TrackEntry: TrackNumber=1, TrackUID=1, TrackType=0x11 (Subtitle), CodecID, Language=jpn
        let mut te_body = Vec::new();
        te_body.extend_from_slice(&elem_u8(&[0xd7], 1)); // TrackNumber
        te_body.extend_from_slice(&elem_u8(&[0x73, 0xc5], 1)); // TrackUID
        te_body.extend_from_slice(&elem_u8(&[0x83], 0x11)); // TrackType = Subtitle
        te_body.extend_from_slice(&elem(&[0x86], codec_id.as_bytes())); // CodecID
        te_body.extend_from_slice(&elem(&[0x22, 0xb5, 0x9c], b"jpn")); // Language
        te_body.extend_from_slice(&elem(&[0x53, 0x6e], b"Japanese")); // Name
        if !codec_private.is_empty() {
            te_body.extend_from_slice(&elem(&[0x63, 0xa2], codec_private));
        }
        let tracks = elem(&[0x16, 0x54, 0xae, 0x6b], &elem(&[0xae], &te_body));

        // Cluster at t=1000ms with one BlockGroup (duration=2500ms)
        let mut block = Vec::new();
        block.push(0x81); // track number 1 (vint)
        block.extend_from_slice(&500i16.to_be_bytes()); // relative timestamp = +500ms
        block.push(0x00); // flags
        block.extend_from_slice(payload);

        let mut bg_body = Vec::new();
        bg_body.extend_from_slice(&elem(&[0xa1], &block)); // Block
        bg_body.extend_from_slice(&elem(&[0x9b], &2500u16.to_be_bytes())); // BlockDuration
        let block_group = elem(&[0xa0], &bg_body);

        let mut cluster_body = Vec::new();
        cluster_body.extend_from_slice(&elem(&[0xe7], &1000u16.to_be_bytes())); // Timestamp
        cluster_body.extend_from_slice(&block_group);
        let cluster = elem(&[0x1f, 0x43, 0xb6, 0x75], &cluster_body);

        let mut seg_body = Vec::new();
        seg_body.extend_from_slice(&info);
        seg_body.extend_from_slice(&tracks);
        seg_body.extend_from_slice(&cluster);
        let segment = elem_unknown(&[0x18, 0x53, 0x80, 0x67], &seg_body);

        let mut out = Vec::new();
        out.extend_from_slice(&header);
        out.extend_from_slice(&segment);
        out
    }

    #[test]
    fn classifies_text_and_bitmap_codecs() {
        assert_eq!(classify_mkv_subtitle_codec("S_TEXT/ASS"), MkvSubtitleCodecKind::Ass);
        assert_eq!(classify_mkv_subtitle_codec("S_TEXT/SSA"), MkvSubtitleCodecKind::Ssa);
        assert_eq!(classify_mkv_subtitle_codec("S_TEXT/UTF8"), MkvSubtitleCodecKind::Utf8);
        assert_eq!(classify_mkv_subtitle_codec("S_TEXT/WEBVTT"), MkvSubtitleCodecKind::WebVtt);
        assert_eq!(classify_mkv_subtitle_codec("S_HDMV/PGS"), MkvSubtitleCodecKind::Bitmap);
        assert_eq!(classify_mkv_subtitle_codec("S_VOBSUB"), MkvSubtitleCodecKind::Bitmap);
    }

    #[test]
    fn extracts_utf8_subtitle_track_from_mkv() {
        let mkv = build_synthetic_mkv("S_TEXT/UTF8", "こんにちは世界".as_bytes(), &[]);
        let extracted = extract_mkv_subtitle(Cursor::new(mkv), 0).unwrap();
        assert_eq!(extracted.format, "srt");
        assert_eq!(extracted.info.language.as_deref(), Some("jpn"));
        assert_eq!(extracted.cues.len(), 1);
        assert_eq!(extracted.cues[0].text, "こんにちは世界");
        assert!((extracted.cues[0].start_seconds - 1.5).abs() < 0.01);
        assert!((extracted.cues[0].end_seconds - 4.0).abs() < 0.01);
    }

    #[test]
    fn extracts_ass_subtitle_track_from_mkv() {
        let payload = "1,0,Default,,0,0,0,,冒険の終わり";
        let mkv = build_synthetic_mkv("S_TEXT/ASS", payload.as_bytes(), b"[Script Info]\n");
        let extracted = extract_mkv_subtitle(Cursor::new(mkv), 0).unwrap();
        assert_eq!(extracted.format, "ass");
        assert_eq!(extracted.cues.len(), 1);
        assert_eq!(extracted.cues[0].text, "冒険の終わり");
        assert!((extracted.cues[0].start_seconds - 1.5).abs() < 0.01);
        assert!((extracted.cues[0].end_seconds - 4.0).abs() < 0.01);
    }

    #[test]
    fn rejects_bitmap_pgs_track_extraction() {
        let mkv = build_synthetic_mkv("S_HDMV/PGS", &[0x01, 0x02], &[]);
        let tracks = list_mkv_subtitle_tracks(Cursor::new(mkv.clone())).unwrap();
        assert_eq!(tracks.len(), 1);
        assert!(tracks[0].is_bitmap);
        assert!(!tracks[0].is_text);
        let err = extract_mkv_subtitle(Cursor::new(mkv), 0).unwrap_err();
        assert!(err.to_string().contains("bitmap"));
    }

    #[test]
    fn extracts_legacy_short_ssa_block_without_dropping_cue() {
        let payload = "1,0,Default,古い字幕テスト";
        let mkv = build_synthetic_mkv("S_TEXT/SSA", payload.as_bytes(), b"[Script Info]\n");
        let extracted = extract_mkv_subtitle(Cursor::new(mkv), 0).unwrap();
        assert_eq!(extracted.cues.len(), 1);
        assert_eq!(extracted.cues[0].text, "古い字幕テスト");
    }
}
