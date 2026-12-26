use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::Path;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::oneshot;

use crate::db::library::get_unit_by_uid;
use crate::db::DbHandle;
use crate::media_assets::{
    infer_mime_fallback, parse_single_byte_range, resolve_unit_backing_file, ByteRangeError,
    MediaAssetStore,
};
use crate::mpv::mkv::{extract_mkv_subtitle_path, list_mkv_subtitle_tracks_path};
use crate::video::{get_unit_subtitles, list_watch_shelf, VideoSubtitleTrack, WatchShelfWork};

use super::config::{detect_ffmpeg_available, ConnectVideoQuality};

const STREAM_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VideoStreamMode {
    #[default]
    Direct,
    Remux,
    Transcode,
}

impl VideoStreamMode {
    pub fn from_query_str(raw: Option<&str>, quality: ConnectVideoQuality) -> Self {
        if quality != ConnectVideoQuality::Original {
            return Self::Transcode;
        }
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("remux") => Self::Remux,
            Some("transcode") => Self::Transcode,
            _ => Self::Direct,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectWatchShelfPayload {
    pub host_id: String,
    pub host_name: String,
    pub ffmpeg_available: bool,
    pub works: Vec<WatchShelfWork>,
}

type ActiveStreamMap = HashMap<(String, String), (u64, oneshot::Sender<()>)>;

/// Registry of active `ffmpeg` transcode/remux streams keyed by `(peer_device_id, unit_uid)`.
/// Starting a new stream for the same peer+unit (e.g., seeking) immediately cancels and kills
/// the previous `ffmpeg` process (`BUG-4461` mitigation).
#[derive(Clone, Default)]
pub struct ActiveTranscodeRegistry {
    active: Arc<Mutex<ActiveStreamMap>>,
    next_id: Arc<std::sync::atomic::AtomicU64>,
}

impl ActiveTranscodeRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, peer_id: &str, unit_uid: &str) -> (u64, oneshot::Receiver<()>) {
        let stream_id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .wrapping_add(1);
        let (tx, rx) = oneshot::channel();
        let key = (peer_id.to_string(), unit_uid.to_string());
        let old = {
            let mut map = self.active.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(key, (stream_id, tx))
        };
        if let Some((_, prev_tx)) = old {
            let _ = prev_tx.send(());
        }
        (stream_id, rx)
    }

    pub fn unregister(&self, peer_id: &str, unit_uid: &str, stream_id: u64) {
        let key = (peer_id.to_string(), unit_uid.to_string());
        if let Ok(mut map) = self.active.lock() {
            if map.get(&key).is_some_and(|(id, _)| *id == stream_id) {
                map.remove(&key);
            }
        }
    }

    pub fn cancel_all(&self) {
        if let Ok(mut map) = self.active.lock() {
            for (_, (_, tx)) in map.drain() {
                let _ = tx.send(());
            }
        }
    }
}

/// RAII stream wrapper around a spawned `ffmpeg` (or test) child process stdout.
/// Guarantees immediate `start_kill()` when the HTTP client disconnects, seeks, or drops the stream.
pub struct ChildStdoutStream {
    child: Option<Child>,
    stdout: Option<ChildStdout>,
    cancel_rx: oneshot::Receiver<()>,
    buf: Vec<u8>,
    registry: Option<(ActiveTranscodeRegistry, String, String, u64)>,
}

impl ChildStdoutStream {
    pub fn new(
        child: Child,
        stdout: ChildStdout,
        cancel_rx: oneshot::Receiver<()>,
        registry: Option<(ActiveTranscodeRegistry, String, String, u64)>,
    ) -> Self {
        Self {
            child: Some(child),
            stdout: Some(stdout),
            cancel_rx,
            buf: vec![0u8; STREAM_CHUNK_BYTES],
            registry,
        }
    }

    fn terminate_child(&mut self) {
        self.stdout = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
        }
        if let Some((reg, peer, unit, id)) = self.registry.take() {
            reg.unregister(&peer, &unit, id);
        }
    }
}

impl Drop for ChildStdoutStream {
    fn drop(&mut self) {
        self.terminate_child();
    }
}

impl Stream for ChildStdoutStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if Pin::new(&mut self.cancel_rx).poll(cx).is_ready() {
            self.terminate_child();
            return Poll::Ready(None);
        }

        let this = self.get_mut();
        let Some(stdout) = this.stdout.as_mut() else {
            return Poll::Ready(None);
        };
        let mut read_buf = tokio::io::ReadBuf::new(&mut this.buf);
        match Pin::new(stdout).poll_read(cx, &mut read_buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(())) => {
                let n = read_buf.filled().len();
                if n == 0 {
                    this.terminate_child();
                    Poll::Ready(None)
                } else {
                    Poll::Ready(Some(Ok(Bytes::copy_from_slice(&this.buf[..n]))))
                }
            }
            Poll::Ready(Err(e)) => {
                this.terminate_child();
                Poll::Ready(Some(Err(e)))
            }
        }
    }
}

use std::future::Future;

/// Builds safe, non-shell-interpolated `ffmpeg` arguments for fragmented MP4 remux or transcode.
pub fn build_ffmpeg_stream_args(
    input_path: &Path,
    mode: VideoStreamMode,
    quality: ConnectVideoQuality,
    start_seconds: f64,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
    ];

    if start_seconds.is_finite() && start_seconds > 0.05 {
        args.push("-ss".to_string());
        args.push(format!("{:.3}", start_seconds));
    }

    args.push("-i".to_string());
    args.push(input_path.to_string_lossy().into_owned());
    args.push("-map".to_string());
    args.push("0:v:0".to_string());
    args.push("-map".to_string());
    args.push("0:a:0?".to_string());

    match (mode, quality) {
        (VideoStreamMode::Remux, ConnectVideoQuality::Original) => {
            args.extend([
                "-c:v".to_string(),
                "copy".to_string(),
                "-c:a".to_string(),
                "aac".to_string(),
                "-ac".to_string(),
                "2".to_string(),
                "-b:a".to_string(),
                "192k".to_string(),
            ]);
        }
        (_, ConnectVideoQuality::P720) | (VideoStreamMode::Transcode, ConnectVideoQuality::Original) => {
            args.extend([
                "-vf".to_string(),
                "scale=-2:min(720\\,ih)".to_string(),
                "-c:v".to_string(),
                "libx264".to_string(),
                "-preset".to_string(),
                "veryfast".to_string(),
                "-crf".to_string(),
                "23".to_string(),
                "-maxrate".to_string(),
                "2500k".to_string(),
                "-bufsize".to_string(),
                "5000k".to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
                "-c:a".to_string(),
                "aac".to_string(),
                "-ac".to_string(),
                "2".to_string(),
                "-b:a".to_string(),
                "128k".to_string(),
            ]);
        }
        (_, ConnectVideoQuality::P480) => {
            args.extend([
                "-vf".to_string(),
                "scale=-2:min(480\\,ih)".to_string(),
                "-c:v".to_string(),
                "libx264".to_string(),
                "-preset".to_string(),
                "veryfast".to_string(),
                "-crf".to_string(),
                "25".to_string(),
                "-maxrate".to_string(),
                "1000k".to_string(),
                "-bufsize".to_string(),
                "2000k".to_string(),
                "-pix_fmt".to_string(),
                "yuv420p".to_string(),
                "-c:a".to_string(),
                "aac".to_string(),
                "-ac".to_string(),
                "2".to_string(),
                "-b:a".to_string(),
                "96k".to_string(),
            ]);
        }
        (VideoStreamMode::Direct, ConnectVideoQuality::Original) => {
            // Direct mode doesn't invoke ffmpeg; fallback remux args if caller requested anyway.
            args.extend(["-c:v".to_string(), "copy".to_string(), "-c:a".to_string(), "copy".to_string()]);
        }
    }

    args.extend([
        "-f".to_string(),
        "mp4".to_string(),
        "-movflags".to_string(),
        "frag_keyframe+empty_moov+default_base_moof".to_string(),
        "pipe:1".to_string(),
    ]);

    args
}

pub async fn build_host_watch_shelf(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    host_id: &str,
    host_name: &str,
) -> Result<ConnectWatchShelfPayload, crate::db::DbError> {
    let mut works = db.read(|conn| list_watch_shelf(conn, true)).await?;
    let unit_uids: Vec<String> = works
        .iter()
        .flat_map(|w| w.units.iter().map(|u| u.uid.clone()))
        .collect();

    // Resolve backing file sizes and embedded MKV subtitle hints for each unit.
    let mut size_map: HashMap<String, (Option<u64>, bool)> = HashMap::new();
    for uid in unit_uids {
        let uid_c = uid.clone();
        if let Ok(unit) = db.read(move |conn| get_unit_by_uid(conn, &uid_c)).await {
            if let Ok(Some(path)) = resolve_unit_backing_file(&unit, media_assets) {
                let sz = std::fs::metadata(&path).ok().map(|m| m.len());
                let is_mkv = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("mkv"));
                size_map.insert(uid, (sz, is_mkv));
            }
        }
    }

    for work in &mut works {
        work.connect_host_id = Some(host_id.to_string());
        work.connect_host_name = Some(host_name.to_string());
        for unit in &mut work.units {
            unit.connect_host_id = Some(host_id.to_string());
            unit.connect_host_name = Some(host_name.to_string());
            if let Some((sz, is_mkv)) = size_map.get(&unit.uid) {
                unit.remote_file_size_bytes = *sz;
                if *is_mkv && !unit.has_subtitles {
                    // Hint that embedded MKV subtitles may be extractable on demand.
                    unit.has_subtitles = true;
                }
            }
        }
        work.subtitled_count = work.units.iter().filter(|u| u.has_subtitles).count();
    }

    Ok(ConnectWatchShelfPayload {
        host_id: host_id.to_string(),
        host_name: host_name.to_string(),
        ffmpeg_available: detect_ffmpeg_available(),
        works,
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn serve_host_video_stream(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    transcodes: &ActiveTranscodeRegistry,
    peer_id: &str,
    unit_uid: &str,
    mode: VideoStreamMode,
    quality: ConnectVideoQuality,
    start_seconds: f64,
    method: Method,
    headers: &HeaderMap,
) -> Response {
    let uid_lookup = unit_uid.to_string();
    let unit = match db.read(move |conn| get_unit_by_uid(conn, &uid_lookup)).await {
        Ok(u) => u,
        Err(_) => return (StatusCode::NOT_FOUND, "Unit not found").into_response(),
    };

    let Ok(Some(path)) = resolve_unit_backing_file(&unit, media_assets) else {
        return (StatusCode::NOT_FOUND, "No local video file bound on Host").into_response();
    };
    if !path.is_file() {
        return (StatusCode::NOT_FOUND, "Video file missing on Host disk").into_response();
    }

    if mode != VideoStreamMode::Direct || quality != ConnectVideoQuality::Original {
        if !detect_ffmpeg_available() {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "ffmpeg is not available on Host for remux/transcode",
            )
                .into_response();
        }
        if method == Method::HEAD {
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "video/mp4")
                .header(header::CACHE_CONTROL, "no-store")
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
        let args = build_ffmpeg_stream_args(&path, mode, quality, start_seconds);
        let mut cmd = Command::new("ffmpeg");
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Failed spawning ffmpeg: {e}"),
                )
                    .into_response();
            }
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.start_kill();
            return (StatusCode::INTERNAL_SERVER_ERROR, "ffmpeg stdout unavailable").into_response();
        };
        let (stream_id, cancel_rx) = transcodes.register(peer_id, unit_uid);
        let stream = ChildStdoutStream::new(
            child,
            stdout,
            cancel_rx,
            Some((
                transcodes.clone(),
                peer_id.to_string(),
                unit_uid.to_string(),
                stream_id,
            )),
        );
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "video/mp4")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::from_stream(stream))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    // Direct zero-copy byte-range streaming (RFC 7233 206 Partial Content).
    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(_) => return (StatusCode::NOT_FOUND, "Video file missing on Host").into_response(),
    };
    let Ok(meta) = file.metadata().await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Failed stating video file").into_response();
    };
    let total_len = meta.len();
    let mime = infer_mime_fallback(&path.to_string_lossy());
    let range_header = headers.get(header::RANGE).and_then(|v| v.to_str().ok());

    let (status, start, content_len, content_range) = if let Some(raw) = range_header {
        match parse_single_byte_range(raw, total_len) {
            Ok(spec) => {
                let len = spec
                    .end_inclusive
                    .saturating_sub(spec.start)
                    .saturating_add(1);
                (
                    StatusCode::PARTIAL_CONTENT,
                    spec.start,
                    len,
                    Some(format!(
                        "bytes {}-{}/{total_len}",
                        spec.start, spec.end_inclusive
                    )),
                )
            }
            Err(ByteRangeError::Malformed) | Err(ByteRangeError::Unsatisfiable) => {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
                    .body(Body::empty())
                    .unwrap_or_else(|_| StatusCode::RANGE_NOT_SATISFIABLE.into_response());
            }
        }
    } else {
        (StatusCode::OK, 0, total_len, None)
    };

    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, content_len.to_string());
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    if method == Method::HEAD || content_len == 0 {
        return builder
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    if let Err(e) = file.seek(SeekFrom::Start(start)).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Seek failed: {e}"),
        )
            .into_response();
    }
    let body_stream = stream::try_unfold(file.take(content_len), |mut r| async move {
        let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
        let n = r.read(&mut buf).await?;
        if n == 0 {
            Ok::<_, std::io::Error>(None)
        } else {
            buf.truncate(n);
            Ok(Some((Bytes::from(buf), r)))
        }
    });
    builder
        .body(Body::from_stream(body_stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Returns sidecar subtitles for `unit_uid` if bound, or extracts the best embedded Japanese
/// text subtitle track from an `.mkv` container via `matroska-demuxer`.
pub async fn get_host_unit_subtitles(
    db: &DbHandle,
    media_assets: &MediaAssetStore,
    unit_uid: &str,
) -> Result<VideoSubtitleTrack, crate::db::DbError> {
    let uid_c = unit_uid.to_string();
    let store_c = media_assets.clone();
    let track = db
        .read(move |conn| get_unit_subtitles(conn, &store_c, &uid_c, true))
        .await?;
    if !track.cues.is_empty() {
        return Ok(track);
    }

    // Fallback: extract embedded Japanese (or first text) subtitle track from MKV on Host.
    let uid_c2 = unit_uid.to_string();
    let unit = db.read(move |conn| get_unit_by_uid(conn, &uid_c2)).await?;
    let Some(path) = resolve_unit_backing_file(&unit, media_assets)? else {
        return Ok(track);
    };
    let is_mkv = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mkv") || e.eq_ignore_ascii_case("webm"));
    if !is_mkv || !path.is_file() {
        return Ok(track);
    }

    let uid_owned = unit_uid.to_string();
    let path_clone = path.clone();
    tokio::task::spawn_blocking(move || {
        let tracks = match list_mkv_subtitle_tracks_path(&path_clone) {
            Ok(t) => t,
            Err(_) => return Ok(track),
        };
        let text_tracks: Vec<_> = tracks.into_iter().filter(|t| t.is_text).collect();
        let chosen = text_tracks
            .iter()
            .find(|t| {
                let lang = t
                    .language
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let title = t.title.as_deref().unwrap_or("").to_ascii_lowercase();
                lang.starts_with("ja")
                    || lang == "jpn"
                    || title.contains("japan")
                    || title.contains("日本")
            })
            .or_else(|| text_tracks.first());
        let Some(chosen) = chosen else {
            return Ok(track);
        };
        let extracted = extract_mkv_subtitle_path(&path_clone, chosen.track_index)?;
        let label = chosen
            .title
            .clone()
            .or_else(|| chosen.language.clone())
            .map(|l| format!("{l}.{}", extracted.format))
            .unwrap_or_else(|| format!("embedded.{}", extracted.format));
        Ok(VideoSubtitleTrack {
            unit_uid: uid_owned,
            subtitle_asset_uri: None,
            file_name: Some(label),
            format: Some(extracted.format),
            source: Some("embedded".to_string()),
            cues: extracted.cues,
        })
    })
    .await
    .map_err(|e| crate::db::DbError::Validation(format!("MKV subtitle extraction task failed: {e}")))?
}
