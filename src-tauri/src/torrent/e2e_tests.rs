use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use axum::routing::get;
use axum::Router;
use base64::Engine;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tokio_util::sync::CancellationToken;

use super::{
    ImportTorrentInput, InspectTorrentInput, TorrentController, TorrentJobState, TorrentMode,
    TorrentSettings,
};
use crate::db::library::get_unit_by_uid;
use crate::db::priority_writer::DbHandle;
use crate::media_assets::MediaAssetStore;
use crate::mpv::ffi::{
    mpv_event_property, mpv_handle, mpv_node, LibMpv, MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED,
    MPV_EVENT_NONE, MPV_EVENT_PROPERTY_CHANGE, MPV_FORMAT_DOUBLE, MPV_FORMAT_NODE,
    MPV_FORMAT_NODE_ARRAY, MPV_FORMAT_NODE_MAP, MPV_FORMAT_STRING,
};
use crate::mpv::stream_cb::{open_ro_cb, StreamHandle, TorrentStreamRegistry};
use crate::serve_unit_media_protocol_request;

// Minimal FIPS 180-4 SHA-1 helper for building real BitTorrent v1 metainfo without extra deps.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn bencode_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(bytes.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(bytes);
}

fn bencode_int(out: &mut Vec<u8>, v: u64) {
    out.push(b'i');
    out.extend_from_slice(v.to_string().as_bytes());
    out.push(b'e');
}

struct LoopbackTorrent {
    torrent_bytes: Vec<u8>,
    info_hash_hex: String,
    gate_open: Arc<AtomicBool>,
    gate_notify: Arc<Notify>,
    uploaded_from_client: Arc<AtomicUsize>,
    shutdown: CancellationToken,
}

impl LoopbackTorrent {
    fn open_gate(&self) {
        self.gate_open.store(true, Ordering::Release);
        self.gate_notify.notify_waiters();
    }
}

impl Drop for LoopbackTorrent {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

async fn start_loopback_seeder(
    torrent_name: &str,
    files: Vec<(&str, Vec<u8>)>,
    piece_len: usize,
    gated_from_piece: Option<usize>,
) -> LoopbackTorrent {
    let mut all_bytes = Vec::new();
    for (_, data) in &files {
        all_bytes.extend_from_slice(data);
    }
    let num_pieces = all_bytes.len().div_ceil(piece_len);
    let mut pieces = Vec::with_capacity(num_pieces * 20);
    for chunk in all_bytes.chunks(piece_len) {
        pieces.extend_from_slice(&sha1(chunk));
    }

    // Build canonical sorted-key info dict.
    let mut info = Vec::new();
    info.push(b'd');
    bencode_bytes(&mut info, b"files");
    info.push(b'l');
    for (name, data) in &files {
        info.push(b'd');
        bencode_bytes(&mut info, b"length");
        bencode_int(&mut info, data.len() as u64);
        bencode_bytes(&mut info, b"path");
        info.push(b'l');
        for seg in name.split('/') {
            bencode_bytes(&mut info, seg.as_bytes());
        }
        info.push(b'e');
        info.push(b'e');
    }
    info.push(b'e');
    bencode_bytes(&mut info, b"name");
    bencode_bytes(&mut info, torrent_name.as_bytes());
    bencode_bytes(&mut info, b"piece length");
    bencode_int(&mut info, piece_len as u64);
    bencode_bytes(&mut info, b"pieces");
    bencode_bytes(&mut info, &pieces);
    info.push(b'e');

    let info_hash = sha1(&info);
    let info_hash_hex = hex::encode(info_hash);

    let peer_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let peer_port = peer_listener.local_addr().unwrap().port();
    let tracker_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tracker_port = tracker_listener.local_addr().unwrap().port();

    let announce_url = format!("http://127.0.0.1:{tracker_port}/announce");
    let mut torrent_bytes = Vec::new();
    torrent_bytes.push(b'd');
    bencode_bytes(&mut torrent_bytes, b"announce");
    bencode_bytes(&mut torrent_bytes, announce_url.as_bytes());
    bencode_bytes(&mut torrent_bytes, b"info");
    torrent_bytes.extend_from_slice(&info);
    torrent_bytes.push(b'e');

    let mut compact_peer = Vec::with_capacity(6);
    compact_peer.extend_from_slice(&[127, 0, 0, 1]);
    compact_peer.extend_from_slice(&peer_port.to_be_bytes());
    let mut tracker_body = Vec::new();
    tracker_body.push(b'd');
    bencode_bytes(&mut tracker_body, b"interval");
    bencode_int(&mut tracker_body, 60);
    bencode_bytes(&mut tracker_body, b"peers");
    bencode_bytes(&mut tracker_body, &compact_peer);
    tracker_body.push(b'e');

    let tracker_app = Router::new().route(
        "/announce",
        get(move || {
            let body = tracker_body.clone();
            async move { (StatusCode::OK, body) }
        }),
    );

    let shutdown = CancellationToken::new();
    let tracker_shutdown = shutdown.clone();
    tokio::spawn(async move {
        let _ = axum::serve(tracker_listener, tracker_app)
            .with_graceful_shutdown(tracker_shutdown.cancelled_owned())
            .await;
    });

    let gate_open = Arc::new(AtomicBool::new(gated_from_piece.is_none()));
    let gate_notify = Arc::new(Notify::new());
    let uploaded_from_client = Arc::new(AtomicUsize::new(0));
    let payload = Arc::new(all_bytes);

    let seeder_shutdown = shutdown.clone();
    let seeder_gate_open = Arc::clone(&gate_open);
    let seeder_gate_notify = Arc::clone(&gate_notify);
    let seeder_uploaded = Arc::clone(&uploaded_from_client);
    tokio::spawn(async move {
        loop {
            let accept_res = tokio::select! {
                _ = seeder_shutdown.cancelled() => break,
                r = peer_listener.accept() => r,
            };
            let Ok((stream, _addr)) = accept_res else {
                break;
            };
            let data = Arc::clone(&payload);
            let gate_open = Arc::clone(&seeder_gate_open);
            let gate_notify = Arc::clone(&seeder_gate_notify);
            let uploaded = Arc::clone(&seeder_uploaded);
            let conn_shutdown = seeder_shutdown.clone();
            tokio::spawn(async move {
                handle_peer_conn(
                    stream,
                    info_hash,
                    data,
                    piece_len,
                    num_pieces,
                    gated_from_piece,
                    gate_open,
                    gate_notify,
                    uploaded,
                    conn_shutdown,
                )
                .await;
            });
        }
    });

    LoopbackTorrent {
        torrent_bytes,
        info_hash_hex,
        gate_open,
        gate_notify,
        uploaded_from_client,
        shutdown,
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_peer_conn(
    stream: TcpStream,
    info_hash: [u8; 20],
    payload: Arc<Vec<u8>>,
    piece_len: usize,
    num_pieces: usize,
    gated_from_piece: Option<usize>,
    gate_open: Arc<AtomicBool>,
    gate_notify: Arc<Notify>,
    uploaded_from_client: Arc<AtomicUsize>,
    shutdown: CancellationToken,
) {
    let (mut reader, writer) = stream.into_split();
    let mut hs = [0u8; 68];
    if reader.read_exact(&mut hs).await.is_err() {
        return;
    }
    if &hs[1..20] != b"BitTorrent protocol" || hs[28..48] != info_hash {
        return;
    }

    let mut reply = [0u8; 68];
    reply[0] = 19;
    reply[1..20].copy_from_slice(b"BitTorrent protocol");
    reply[28..48].copy_from_slice(&info_hash);
    reply[48..68].copy_from_slice(b"-KY0001-LOOPBACKSEED");

    let writer = Arc::new(AsyncMutex::new(writer));
    {
        let mut w = writer.lock().await;
        if w.write_all(&reply).await.is_err() {
            return;
        }
        // Send full bitfield (unused trailing bits zeroed).
        let bf_len = num_pieces.div_ceil(8);
        let mut bf = vec![0u8; bf_len];
        for i in 0..num_pieces {
            bf[i / 8] |= 1 << (7 - (i % 8));
        }
        let msg_len = (1 + bf_len) as u32;
        if w.write_all(&msg_len.to_be_bytes()).await.is_err()
            || w.write_all(&[5u8]).await.is_err()
            || w.write_all(&bf).await.is_err()
        {
            return;
        }
        // Send Unchoke (id = 1).
        if w.write_all(&1u32.to_be_bytes()).await.is_err() || w.write_all(&[1u8]).await.is_err() {
            return;
        }
        let _ = w.flush().await;
    }

    loop {
        let mut len_buf = [0u8; 4];
        let read_res = tokio::select! {
            _ = shutdown.cancelled() => break,
            r = reader.read_exact(&mut len_buf) => r,
        };
        if read_res.is_err() {
            break;
        }
        let msg_len = u32::from_be_bytes(len_buf) as usize;
        if msg_len == 0 {
            continue;
        }
        if msg_len > 2 * 1024 * 1024 {
            break;
        }
        let mut body = vec![0u8; msg_len];
        if reader.read_exact(&mut body).await.is_err() {
            break;
        }
        match body[0] {
            6 if body.len() == 13 => {
                let piece_idx = u32::from_be_bytes(body[1..5].try_into().unwrap()) as usize;
                let begin = u32::from_be_bytes(body[5..9].try_into().unwrap()) as usize;
                let req_len = u32::from_be_bytes(body[9..13].try_into().unwrap()) as usize;
                let gated = gated_from_piece.is_some_and(|g| piece_idx >= g);
                let data = Arc::clone(&payload);
                let w_arc = Arc::clone(&writer);
                let go = Arc::clone(&gate_open);
                let gn = Arc::clone(&gate_notify);
                let sd = shutdown.clone();
                tokio::spawn(async move {
                    if gated {
                        while !go.load(Ordering::Acquire) {
                            tokio::select! {
                                _ = sd.cancelled() => return,
                                _ = gn.notified() => {}
                            }
                        }
                    }
                    let abs_start = piece_idx.saturating_mul(piece_len).saturating_add(begin);
                    let abs_end = abs_start.saturating_add(req_len).min(data.len());
                    if abs_start >= abs_end {
                        return;
                    }
                    let slice = &data[abs_start..abs_end];
                    let frame_len = (9 + slice.len()) as u32;
                    let mut w = w_arc.lock().await;
                    let _ = w.write_all(&frame_len.to_be_bytes()).await;
                    let _ = w.write_all(&[7u8]).await;
                    let _ = w.write_all(&(piece_idx as u32).to_be_bytes()).await;
                    let _ = w.write_all(&(begin as u32).to_be_bytes()).await;
                    let _ = w.write_all(slice).await;
                    let _ = w.flush().await;
                });
            }
            7 => {
                uploaded_from_client.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn live_librqbit_stream_kyaru_media_finalize_and_zero_seeding() {
    let tmp = tempfile::tempdir().unwrap();
    let db = DbHandle::open(tmp.path().join("kyaru.db")).unwrap();
    let media = MediaAssetStore::new(tmp.path().join("media")).unwrap();
    let torrents = TorrentController::new(tmp.path().join("torrents"), db.clone(), media.clone());
    torrents
        .update_settings(TorrentSettings {
            dht_enabled: false,
            listen_port: 0,
            ..Default::default()
        })
        .await
        .unwrap();

    // 270 KiB deterministic video payload (17 pieces of 16 KiB with non-aligned tail)
    // plus a real Japanese ASS subtitle file.
    let video_len = 270_000usize;
    let video_bytes: Vec<u8> = (0..video_len).map(|i| ((i * 31 + 7) % 251) as u8).collect();
    let expected_sha256 = hex::encode(Sha256::digest(&video_bytes));
    let ass_bytes = r#"[Script Info]
Title: Live E2E
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.50,0:00:03.00,Default,,0,0,0,,こんにちは世界
Dialogue: 0,0:00:03.50,0:00:05.50,Default,,0,0,0,,ライブストリーミングテスト
"#
    .as_bytes()
    .to_vec();

    // Piece 15 covers video bytes 245_760..262_144; piece 16 covers 262_144..270_000 + ASS.
    // Holding back pieces >= 15 keeps file 0 genuinely incomplete while streaming offsets 0..131072.
    let seeder = start_loopback_seeder(
        "[TestGrp] LiveShow - 01",
        vec![
            ("[TestGrp] LiveShow - 01.mkv", video_bytes.clone()),
            ("[TestGrp] LiveShow - 01.ja.ass", ass_bytes),
        ],
        16 * 1024,
        Some(15),
    )
    .await;

    let b64 = base64::engine::general_purpose::STANDARD.encode(&seeder.torrent_bytes);
    let inspect = torrents
        .inspect(InspectTorrentInput {
            torrent_base64: Some(b64),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(inspect.info_hash, seeder.info_hash_hex);
    assert_eq!(inspect.files.len(), 2);
    assert_eq!(inspect.files[0].paired_subtitle_index, Some(1));

    let imported = torrents
        .import(ImportTorrentInput {
            info_hash: inspect.info_hash.clone(),
            mode: TorrentMode::Stream,
            work_title: Some("LiveShow".into()),
            work_uid: None,
            selected_file_indices: vec![0],
        })
        .await
        .unwrap();
    let unit_uid = imported.first_unit_uid.unwrap();
    let uid_for_read = unit_uid.clone();
    let unit = db
        .read(move |conn| get_unit_by_uid(conn, &uid_for_read))
        .await
        .unwrap();
    let bound_path = std::path::PathBuf::from(unit.media_asset_uri.unwrap());

    // Incomplete live streaming phase: final video pieces are gated.
    assert_eq!(
        torrents.incomplete_stream_target(&bound_path),
        Some((seeder.info_hash_hex.clone(), 0, video_len as u64))
    );

    let r0 = serve_unit_media_protocol_request(
        &db,
        &media,
        Some(&torrents),
        &unit_uid,
        Some("bytes=0-32767"),
        &Method::GET,
    )
    .await;
    assert_eq!(r0.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        r0.headers().get("content-range").unwrap().to_str().unwrap(),
        format!("bytes 0-32767/{video_len}")
    );
    assert_eq!(
        r0.headers().get("cache-control").unwrap().to_str().unwrap(),
        "no-store"
    );
    assert_eq!(r0.body().as_slice(), &video_bytes[0..32_768]);

    // Mid-file Range seek across piece boundaries.
    let r_mid = serve_unit_media_protocol_request(
        &db,
        &media,
        Some(&torrents),
        &unit_uid,
        Some("bytes=98304-131071"),
        &Method::GET,
    )
    .await;
    assert_eq!(r_mid.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r_mid.body().as_slice(), &video_bytes[98_304..131_072]);

    // Desktop HTML5 fallback loopback HTTP server also serves the incomplete torrent.
    let stream_server = crate::media_stream_server::LocalMediaStreamServer::new(
        db.clone(),
        media.clone(),
        torrents.clone(),
    );
    let loopback_url = stream_server.unit_stream_url(&unit_uid).await.unwrap();
    let http_resp = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(&loopback_url)
        .header("Range", "bytes=0-32767")
        .send()
        .await
        .unwrap();
    assert_eq!(http_resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        http_resp.headers().get("content-range").unwrap().to_str().unwrap(),
        format!("bytes 0-32767/{video_len}")
    );
    assert_eq!(http_resp.bytes().await.unwrap().as_ref(), &video_bytes[0..32_768]);

    // Un-ranged small torrent GET returns 200 OK header semantics (check HEAD to avoid hitting gated tail).
    let r_head_full = serve_unit_media_protocol_request(
        &db,
        &media,
        Some(&torrents),
        &unit_uid,
        None,
        &Method::HEAD,
    )
    .await;
    assert_eq!(r_head_full.status(), StatusCode::OK);
    assert_eq!(
        r_head_full.headers().get("content-length").unwrap().to_str().unwrap(),
        video_len.to_string()
    );

    let r_head = serve_unit_media_protocol_request(
        &db,
        &media,
        Some(&torrents),
        &unit_uid,
        Some("bytes=0-1023"),
        &Method::HEAD,
    )
    .await;
    assert_eq!(r_head.status(), StatusCode::PARTIAL_CONTENT);
    assert!(r_head.body().is_empty());

    let r_416 = serve_unit_media_protocol_request(
        &db,
        &media,
        Some(&torrents),
        &unit_uid,
        Some("bytes=99999999-"),
        &Method::GET,
    )
    .await;
    assert_eq!(r_416.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    // Direct StreamHandle (used by mpv_stream_cb) read, seek, cancel & recover.
    let (raw_stream, stream_size) = torrents
        .open_file_stream(&seeder.info_hash_hex, 0)
        .await
        .unwrap();
    assert_eq!(stream_size, video_len as u64);
    let rt_handle = tokio::runtime::Handle::current();
    let stream_handle = StreamHandle::new(rt_handle, raw_stream, stream_size, CancellationToken::new());
    let (b0, b1) = tokio::task::spawn_blocking(move || {
        let mut buf0 = [0u8; 4096];
        let n0 = stream_handle.read_into(&mut buf0);
        assert_eq!(n0, 4096);
        stream_handle.cancel();
        let mut blocked = [0u8; 16];
        assert_eq!(stream_handle.read_into(&mut blocked), -1);
        assert_eq!(stream_handle.seek_to(65_536), 65_536);
        let mut buf1 = [0u8; 4096];
        let n1 = stream_handle.read_into(&mut buf1);
        assert_eq!(n1, 4096);
        (buf0.to_vec(), buf1.to_vec())
    })
    .await
    .unwrap();
    assert_eq!(b0.as_slice(), &video_bytes[0..4096]);
    assert_eq!(b1.as_slice(), &video_bytes[65_536..69_632]);

    // Still incomplete before gate release.
    assert!(torrents.incomplete_stream_target(&bound_path).is_some());

    // Release final pieces and wait for completion + auto-pause + finalization.
    seeder.open_gate();
    let mut completed = false;
    for _ in 0..80 {
        let jobs = torrents.list().await;
        if let Some(j) = jobs.first() {
            if j.state == TorrentJobState::Completed
                && j.completed_at.is_some()
                && j.files.iter().all(|f| f.complete)
            {
                completed = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(completed, "torrent did not reach Completed state in time");
    assert_eq!(seeder.uploaded_from_client.load(Ordering::SeqCst), 0);

    // Finalized unit has exact SHA-256 and auto-attached Japanese ASS cues.
    let uid_final = unit_uid.clone();
    let media_final = media.clone();
    let (sha_after, subs) = db
        .read(move |conn| {
            let u = get_unit_by_uid(conn, &uid_final)?;
            let s = crate::video::get_unit_subtitles(conn, &media_final, &uid_final, false)?;
            Ok((u.media_asset_sha256, s))
        })
        .await
        .unwrap();
    assert_eq!(sha_after.as_deref(), Some(expected_sha256.as_str()));
    assert_eq!(subs.cues.len(), 2);
    assert!(subs.cues[0].text.contains("こんにちは世界"));

    // No longer an incomplete stream target; kyaru-media:// serves finalized disk file.
    assert_eq!(torrents.incomplete_stream_target(&bound_path), None);
    let r_disk = serve_unit_media_protocol_request(
        &db,
        &media,
        Some(&torrents),
        &unit_uid,
        Some("bytes=262144-269999"),
        &Method::GET,
    )
    .await;
    assert_eq!(r_disk.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(r_disk.body().as_slice(), &video_bytes[262_144..video_len]);
}

#[tokio::test]
async fn live_libmpv_plays_playable_mkv_over_kyaru_torrent_stream_cb() {
    let Ok(lib) = LibMpv::load_with_dirs(&[]) else {
        eprintln!("libmpv not available on host; skipping live libmpv stream_cb smoke test");
        return;
    };
    let ffmpeg_ok = std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ffmpeg_ok {
        eprintln!("ffmpeg not available on host; skipping live libmpv MKV generation smoke test");
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let ass_path = tmp.path().join("ep01.ja.ass");
    let mkv_path = tmp.path().join("ep01.mkv");
    std::fs::write(
        &ass_path,
        "[Script Info]\nScriptType: v4.00+\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,テスト再生\n",
    )
    .unwrap();
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=320x180:d=2:r=15",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-i",
            ass_path.to_str().unwrap(),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-c:s",
            "ass",
            mkv_path.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg failed generating smoke MKV");

    let mkv_bytes = std::fs::read(&mkv_path).unwrap();
    let seeder = start_loopback_seeder(
        "SmokeShow",
        vec![("SmokeShow - 01.mkv", mkv_bytes)],
        16 * 1024,
        None,
    )
    .await;

    let db = DbHandle::open(tmp.path().join("kyaru.db")).unwrap();
    let media = MediaAssetStore::new(tmp.path().join("media")).unwrap();
    let torrents = TorrentController::new(tmp.path().join("torrents"), db, media);
    torrents
        .update_settings(TorrentSettings {
            dht_enabled: false,
            listen_port: 0,
            ..Default::default()
        })
        .await
        .unwrap();

    let inspect = torrents
        .inspect(InspectTorrentInput {
            torrent_base64: Some(
                base64::engine::general_purpose::STANDARD.encode(&seeder.torrent_bytes),
            ),
            ..Default::default()
        })
        .await
        .unwrap();
    torrents
        .import(ImportTorrentInput {
            info_hash: inspect.info_hash.clone(),
            mode: TorrentMode::Stream,
            work_title: Some("SmokeShow".into()),
            work_uid: None,
            selected_file_indices: vec![0],
        })
        .await
        .unwrap();

    let uri = format!("kyaru-torrent://{}/0", inspect.info_hash);
    let rt = tokio::runtime::Handle::current();
    let reg = TorrentStreamRegistry::new(rt, torrents.clone());

    let (file_loaded, duration_seen, track_count) = tokio::task::spawn_blocking(move || unsafe {
        #[cfg(target_os = "linux")]
        libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
        let handle: *mut mpv_handle = (lib.create)();
        assert!(!handle.is_null(), "mpv_create returned null");
        for (k, v) in [
            (c"vo", c"null"),
            (c"ao", c"null"),
            (c"sub-visibility", c"no"),
            (c"osc", c"no"),
            (c"osd-level", c"0"),
            (c"idle", c"yes"),
        ] {
            let rc = (lib.set_option_string)(handle, k.as_ptr(), v.as_ptr());
            assert_eq!(rc, 0, "set_option_string failed");
        }
        assert_eq!((lib.initialize)(handle), 0, "mpv_initialize failed");
        let reg_ptr = Arc::as_ptr(&reg) as *mut std::ffi::c_void;
        assert_eq!(
            (lib.stream_cb_add_ro)(handle, c"kyaru-torrent".as_ptr(), reg_ptr, Some(open_ro_cb)),
            0,
            "mpv_stream_cb_add_ro failed"
        );
        assert_eq!(
            (lib.observe_property)(handle, 0, c"duration".as_ptr(), MPV_FORMAT_DOUBLE),
            0
        );
        assert_eq!(
            (lib.observe_property)(handle, 0, c"track-list".as_ptr(), MPV_FORMAT_NODE),
            0
        );
        let c_uri = std::ffi::CString::new(uri).unwrap();
        let mut args = [c"loadfile".as_ptr(), c_uri.as_ptr(), c"replace".as_ptr(), std::ptr::null()];
        assert_eq!((lib.command)(handle, args.as_mut_ptr()), 0);

        let mut loaded = false;
        let mut duration = 0.0f64;
        let mut tracks = 0usize;
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while std::time::Instant::now() < deadline && !(loaded && duration > 0.5 && tracks >= 3) {
            let ev_ptr = (lib.wait_event)(handle, 0.2);
            if ev_ptr.is_null() {
                continue;
            }
            let ev = &*ev_ptr;
            match ev.event_id {
                MPV_EVENT_NONE => continue,
                MPV_EVENT_FILE_LOADED => {
                    loaded = true;
                    let mut seek_args = [
                        c"seek".as_ptr(),
                        c"0.8".as_ptr(),
                        c"absolute".as_ptr(),
                        std::ptr::null(),
                    ];
                    let _ = (lib.command)(handle, seek_args.as_mut_ptr());
                }
                MPV_EVENT_END_FILE => break,
                MPV_EVENT_PROPERTY_CHANGE if !ev.data.is_null() => {
                    let prop = &*(ev.data as *const mpv_event_property);
                    let name = std::ffi::CStr::from_ptr(prop.name).to_string_lossy();
                    if name == "duration" && prop.format == MPV_FORMAT_DOUBLE && !prop.data.is_null()
                    {
                        duration = *(prop.data as *const f64);
                    } else if name == "track-list"
                        && prop.format == MPV_FORMAT_NODE
                        && !prop.data.is_null()
                    {
                        let node = &*(prop.data as *const mpv_node);
                        if node.format == MPV_FORMAT_NODE_ARRAY && !node.u.list.is_null() {
                            let list = &*node.u.list;
                            tracks = list.num.max(0) as usize;
                            for i in 0..tracks {
                                let item = &*list.values.add(i);
                                if item.format == MPV_FORMAT_NODE_MAP && !item.u.list.is_null() {
                                    let _ = MPV_FORMAT_STRING;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        reg.cancel_all();
        (lib.terminate_destroy)(handle);
        (loaded, duration, tracks)
    })
    .await
    .unwrap();

    assert!(file_loaded, "libmpv did not fire MPV_EVENT_FILE_LOADED over kyaru-torrent://");
    assert!(duration_seen > 1.0, "expected duration > 1s, got {duration_seen}");
    assert!(track_count >= 3, "expected video+audio+sub tracks (>=3), got {track_count}");
}
