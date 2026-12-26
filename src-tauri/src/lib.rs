pub mod anki;
pub mod backup;
pub mod commands;
pub mod connect;
pub mod covers;
pub mod csv_import;
pub mod db;
pub mod dictionary;
pub mod goals;
pub mod hachidori;
pub mod hoshi_android;
pub mod http_server;
pub mod jimaku;
pub mod epub;
pub mod manga;
pub mod mokuro_catalog;
pub mod kechimochi_api;
pub mod media_assets;
pub mod media_server;
pub mod media_stream_server;
pub mod nlp;
pub mod remote_fetch;
pub mod sync;
pub mod telemetry;
pub mod theme;
pub mod mpv;
pub mod torrent;
pub mod video;
pub mod watch_mining;
pub mod web_api;
pub mod webnovel;

use tauri::http::{header, Method, Request, Response, StatusCode};
use tauri::{Emitter, Manager, UriSchemeContext, UriSchemeResponder};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::covers::CoverStore;
use crate::db::library::get_unit_by_uid;
use crate::db::DbHandle;
use crate::http_server::HttpServerController;
use crate::media_assets::{
    infer_mime_fallback, parse_single_byte_range, resolve_unit_backing_file, ByteRangeError,
    MediaAssetStore,
};
use crate::telemetry::config::load_telemetry_config;
use crate::telemetry::rollups::rebuild_stale_rollups;
use crate::telemetry::TelemetryRuntime;

const MAX_PROTOCOL_RANGE_CHUNK: u64 = 4 * 1024 * 1024;
const MAX_PROTOCOL_FULL_BYTES: u64 = 256 * 1024 * 1024;

fn build_protocol_response(
    status: StatusCode,
    content_type: &str,
    extra_headers: &[(&str, String)],
    body: Vec<u8>,
) -> Response<Vec<u8>> {
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    for (k, v) in extra_headers {
        builder = builder.header(*k, v.as_str());
    }
    builder
        .body(body)
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

fn strip_protocol_section<'a>(
    raw_path: &'a str,
    host: Option<&str>,
    section: &str,
) -> Option<&'a str> {
    if let Some(after_slash) = raw_path.strip_prefix('/') {
        if let Some(after_sec) = after_slash.strip_prefix(section) {
            if let Some(rest) = after_sec
                .strip_prefix('/')
                .or_else(|| after_sec.strip_prefix("%2F"))
                .or_else(|| after_sec.strip_prefix("%2f"))
            {
                return Some(rest);
            }
        }
    }
    if host == Some(section) {
        return Some(raw_path.trim_start_matches('/'));
    }
    None
}

fn split_protocol_first_segment(input: &str) -> Option<(&str, &str)> {
    let trimmed = input.trim_start_matches('/');
    let mut best: Option<(usize, usize)> = None;
    for sep in ["/", "%2F", "%2f"] {
        if let Some(idx) = trimmed.find(sep) {
            let is_earlier = match best {
                None => true,
                Some((cur, _)) => idx < cur,
            };
            if is_earlier {
                best = Some((idx, sep.len()));
            }
        }
    }
    let (idx, sep_len) = best?;
    Some((&trimmed[..idx], &trimmed[idx + sep_len..]))
}

fn extract_protocol_unit_uid(request: &Request<Vec<u8>>) -> Option<String> {
    let uri = request.uri();
    let rest = strip_protocol_section(uri.path(), uri.host(), "unit")?;
    let uid = crate::epub::percent_decode_utf8(rest);
    let clean = uid.trim_matches('/');
    if clean.is_empty() || clean.contains('/') || clean.contains('\\') || clean.contains("..") {
        return None;
    }
    Some(clean.to_string())
}

fn extract_protocol_epub_asset(request: &Request<Vec<u8>>) -> Option<(String, String)> {
    let uri = request.uri();
    let rest = strip_protocol_section(uri.path(), uri.host(), "epub")?;
    let (raw_uid, raw_asset) = split_protocol_first_segment(rest)?;
    let uid = crate::epub::percent_decode_utf8(raw_uid);
    let uid_clean = uid.trim_matches('/');
    if uid_clean.is_empty()
        || uid_clean.contains('/')
        || uid_clean.contains('\\')
        || uid_clean.contains("..")
    {
        return None;
    }
    let asset = crate::epub::normalize_epub_path(raw_asset).ok()?;
    Some((uid_clean.to_string(), asset))
}

fn extract_protocol_manga_page(request: &Request<Vec<u8>>) -> Option<(String, usize)> {
    let uri = request.uri();
    let rest = strip_protocol_section(uri.path(), uri.host(), "manga")?;
    let (raw_uid, raw_page) = split_protocol_first_segment(rest)?;
    let uid = crate::epub::percent_decode_utf8(raw_uid);
    let uid_clean = uid.trim_matches('/');
    if uid_clean.is_empty()
        || uid_clean.contains('/')
        || uid_clean.contains('\\')
        || uid_clean.contains("..")
    {
        return None;
    }
    let page_idx = crate::epub::percent_decode_utf8(raw_page)
        .trim_matches('/')
        .parse::<usize>()
        .ok()?;
    Some((uid_clean.to_string(), page_idx))
}

fn handle_kyaru_media_protocol<R: tauri::Runtime>(
    ctx: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    if request.method() == Method::OPTIONS {
        let resp = build_protocol_response(
            StatusCode::NO_CONTENT,
            "text/plain",
            &[
                ("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS".to_string()),
                ("Access-Control-Allow-Headers", "Range".to_string()),
                (
                    "Access-Control-Expose-Headers",
                    "Accept-Ranges, Content-Range, Content-Length, Content-Type".to_string(),
                ),
            ],
            Vec::new(),
        );
        responder.respond(resp);
        return;
    }

    let method = request.method().clone();
    if method != Method::GET && method != Method::HEAD {
        responder.respond(build_protocol_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "text/plain",
            &[],
            b"Method not allowed".to_vec(),
        ));
        return;
    }

    if let Some((unit_uid, asset_path)) = extract_protocol_epub_asset(&request) {
        let app_handle = ctx.app_handle().clone();
        tauri::async_runtime::spawn(async move {
            let db = app_handle.state::<DbHandle>().inner().clone();
            let store = app_handle.state::<MediaAssetStore>().inner().clone();
            let epub_cache = app_handle.state::<crate::epub::EpubCache>().inner().clone();

            let uid_lookup = unit_uid.clone();
            let unit = match db.read(move |conn| get_unit_by_uid(conn, &uid_lookup)).await {
                Ok(u) => u,
                Err(_) => {
                    responder.respond(build_protocol_response(
                        StatusCode::NOT_FOUND,
                        "text/plain",
                        &[],
                        b"Unit not found".to_vec(),
                    ));
                    return;
                }
            };

            let Ok(Some(path)) = resolve_unit_backing_file(&unit, &store) else {
                responder.respond(build_protocol_response(
                    StatusCode::NOT_FOUND,
                    "text/plain",
                    &[],
                    b"Local EPUB file not bound".to_vec(),
                ));
                return;
            };

            match crate::epub::read_unit_epub_resource(&epub_cache, &unit_uid, &path, &asset_path)
                .await
            {
                Ok(payload) => {
                    let body = if method == Method::HEAD {
                        Vec::new()
                    } else {
                        payload.bytes
                    };
                    responder.respond(build_protocol_response(
                        StatusCode::OK,
                        &payload.mime_type,
                        &[
                            ("Cache-Control", "private, max-age=3600".to_string()),
                            ("X-Content-Type-Options", "nosniff".to_string()),
                        ],
                        body,
                    ));
                }
                Err(crate::db::DbError::NotFound(msg)) => {
                    responder.respond(build_protocol_response(
                        StatusCode::NOT_FOUND,
                        "text/plain",
                        &[],
                        msg.into_bytes(),
                    ));
                }
                Err(crate::db::DbError::Validation(msg)) => {
                    responder.respond(build_protocol_response(
                        StatusCode::BAD_REQUEST,
                        "text/plain",
                        &[],
                        msg.into_bytes(),
                    ));
                }
                Err(err) => {
                    responder.respond(build_protocol_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "text/plain",
                        &[],
                        err.to_string().into_bytes(),
                    ));
                }
            }
        });
        return;
    }

    if let Some((unit_uid, page_index)) = extract_protocol_manga_page(&request) {
        let app_handle = ctx.app_handle().clone();
        tauri::async_runtime::spawn(async move {
            let db = app_handle.state::<DbHandle>().inner().clone();
            let store = app_handle.state::<MediaAssetStore>().inner().clone();
            let manga_cache = app_handle.state::<crate::manga::MangaCache>().inner().clone();

            let uid_lookup = unit_uid.clone();
            let unit = match db.read(move |conn| get_unit_by_uid(conn, &uid_lookup)).await {
                Ok(u) => u,
                Err(_) => {
                    responder.respond(build_protocol_response(
                        StatusCode::NOT_FOUND,
                        "text/plain",
                        &[],
                        b"Unit not found".to_vec(),
                    ));
                    return;
                }
            };

            let Ok(Some(path)) = resolve_unit_backing_file(&unit, &store) else {
                responder.respond(build_protocol_response(
                    StatusCode::NOT_FOUND,
                    "text/plain",
                    &[],
                    b"Local manga file not bound".to_vec(),
                ));
                return;
            };
            let mokuro_path = crate::media_assets::resolve_unit_mokuro_backing_file(&unit, &store)
                .ok()
                .flatten();

            match crate::manga::read_unit_manga_page(
                &manga_cache,
                &unit_uid,
                &path,
                mokuro_path.as_deref(),
                Some(store.dir()),
                page_index,
            )
            .await
            {
                Ok(payload) => {
                    let body = if method == Method::HEAD {
                        Vec::new()
                    } else {
                        payload.bytes
                    };
                    responder.respond(build_protocol_response(
                        StatusCode::OK,
                        &payload.mime_type,
                        &[
                            ("Cache-Control", "private, max-age=3600".to_string()),
                            ("X-Content-Type-Options", "nosniff".to_string()),
                        ],
                        body,
                    ));
                }
                Err(crate::db::DbError::NotFound(msg)) => {
                    responder.respond(build_protocol_response(
                        StatusCode::NOT_FOUND,
                        "text/plain",
                        &[],
                        msg.into_bytes(),
                    ));
                }
                Err(crate::db::DbError::Validation(msg)) => {
                    responder.respond(build_protocol_response(
                        StatusCode::BAD_REQUEST,
                        "text/plain",
                        &[],
                        msg.into_bytes(),
                    ));
                }
                Err(err) => {
                    responder.respond(build_protocol_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "text/plain",
                        &[],
                        err.to_string().into_bytes(),
                    ));
                }
            }
        });
        return;
    }

    let Some(unit_uid) = extract_protocol_unit_uid(&request) else {
        responder.respond(build_protocol_response(
            StatusCode::BAD_REQUEST,
            "text/plain",
            &[],
            b"Invalid kyaru-media asset path".to_vec(),
        ));
        return;
    };

    let range_header = request
        .headers()
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let app_handle = ctx.app_handle().clone();
    tauri::async_runtime::spawn(async move {
        let db = app_handle.state::<DbHandle>().inner().clone();
        let store = app_handle.state::<MediaAssetStore>().inner().clone();
        let torrents = app_handle
            .try_state::<crate::torrent::TorrentController>()
            .map(|t| t.inner().clone());
        let resp = serve_unit_media_protocol_request(
            &db,
            &store,
            torrents.as_ref(),
            &unit_uid,
            range_header.as_deref(),
            &method,
        )
        .await;
        responder.respond(resp);
    });
}

pub(crate) async fn serve_unit_media_protocol_request(
    db: &DbHandle,
    store: &MediaAssetStore,
    torrents: Option<&crate::torrent::TorrentController>,
    unit_uid: &str,
    range_header: Option<&str>,
    method: &Method,
) -> Response<Vec<u8>> {
    let uid_lookup = unit_uid.to_string();
    let unit = match db.read(move |conn| get_unit_by_uid(conn, &uid_lookup)).await {
        Ok(u) => u,
        Err(_) => {
            return build_protocol_response(
                StatusCode::NOT_FOUND,
                "text/plain",
                &[],
                b"Unit not found".to_vec(),
            );
        }
    };

    let Ok(Some(path)) = resolve_unit_backing_file(&unit, store) else {
        return build_protocol_response(
            StatusCode::NOT_FOUND,
            "text/plain",
            &[],
            b"No local or managed media asset bound".to_vec(),
        );
    };

    // Still-downloading torrent files are served through the engine's
    // piece-prioritising stream instead of the (sparse) file on disk.
    if let Some(torrents) = torrents {
        if let Some((info_hash, file_index, total_len)) = torrents.incomplete_stream_target(&path) {
            return serve_torrent_stream_range(
                torrents,
                &info_hash,
                file_index,
                total_len,
                &path,
                range_header,
                method,
            )
            .await;
        }
    }

    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(_) => {
            return build_protocol_response(
                StatusCode::NOT_FOUND,
                "text/plain",
                &[],
                b"Media file missing on disk".to_vec(),
            );
        }
    };

    let Ok(meta) = file.metadata().await else {
        return build_protocol_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "text/plain",
            &[],
            b"Failed to stat media file".to_vec(),
        );
    };
    if !meta.is_file() {
        return build_protocol_response(
            StatusCode::NOT_FOUND,
            "text/plain",
            &[],
            b"Media asset is not a regular file".to_vec(),
        );
    }

    let total_len = meta.len();
    let mime = infer_mime_fallback(&path.to_string_lossy());

    if let Some(raw_range) = range_header {
        let spec = match parse_single_byte_range(raw_range, total_len) {
            Ok(s) => s,
            Err(ByteRangeError::Malformed) | Err(ByteRangeError::Unsatisfiable) => {
                return build_protocol_response(
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    "text/plain",
                    &[("Content-Range", format!("bytes */{total_len}"))],
                    Vec::new(),
                );
            }
        };

        let end_inclusive = spec
            .end_inclusive
            .min(spec.start.saturating_add(MAX_PROTOCOL_RANGE_CHUNK - 1))
            .min(total_len.saturating_sub(1));
        let chunk_len = end_inclusive.saturating_sub(spec.start).saturating_add(1);
        let headers = [
            (
                "Content-Range",
                format!("bytes {}-{end_inclusive}/{total_len}", spec.start),
            ),
            ("Content-Length", chunk_len.to_string()),
        ];

        if *method == Method::HEAD {
            return build_protocol_response(
                StatusCode::PARTIAL_CONTENT,
                mime,
                &headers,
                Vec::new(),
            );
        }

        if file.seek(std::io::SeekFrom::Start(spec.start)).await.is_err() {
            return build_protocol_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "text/plain",
                &[],
                b"Seek failure".to_vec(),
            );
        }

        let mut buf = vec![0u8; chunk_len as usize];
        if file.read_exact(&mut buf).await.is_err() {
            return build_protocol_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "text/plain",
                &[],
                b"Read failure".to_vec(),
            );
        }

        return build_protocol_response(StatusCode::PARTIAL_CONTENT, mime, &headers, buf);
    }

    if *method == Method::HEAD {
        return build_protocol_response(
            StatusCode::OK,
            mime,
            &[("Content-Length", total_len.to_string())],
            Vec::new(),
        );
    }

    if total_len > MAX_PROTOCOL_FULL_BYTES {
        return build_protocol_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            "text/plain",
            &[],
            b"Full-file protocol response exceeds 256 MiB; use Range requests".to_vec(),
        );
    }

    let mut buf = Vec::with_capacity(total_len as usize);
    if file.read_to_end(&mut buf).await.is_err() {
        return build_protocol_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "text/plain",
            &[],
            b"Failed to read media file".to_vec(),
        );
    }

    build_protocol_response(
        StatusCode::OK,
        mime,
        &[("Content-Length", buf.len().to_string())],
        buf,
    )
}

const MAX_TORRENT_STREAM_CHUNK: u64 = 2 * 1024 * 1024;

async fn serve_torrent_stream_range(
    torrents: &crate::torrent::TorrentController,
    info_hash: &str,
    file_index: usize,
    total_len: u64,
    path: &std::path::Path,
    range_header: Option<&str>,
    method: &Method,
) -> Response<Vec<u8>> {
    let mime = infer_mime_fallback(&path.to_string_lossy());
    if total_len == 0 {
        return build_protocol_response(
            StatusCode::OK,
            mime,
            &[
                ("Content-Length", "0".to_string()),
                ("Cache-Control", "no-store".to_string()),
            ],
            Vec::new(),
        );
    }
    if range_header.is_none() && total_len <= MAX_TORRENT_STREAM_CHUNK {
        let headers = [
            ("Content-Length", total_len.to_string()),
            ("Cache-Control", "no-store".to_string()),
        ];
        if *method == Method::HEAD {
            return build_protocol_response(StatusCode::OK, mime, &headers, Vec::new());
        }
        return match torrents
            .read_stream_range(info_hash, file_index, 0, total_len as usize)
            .await
        {
            Ok(buf) => build_protocol_response(StatusCode::OK, mime, &headers, buf),
            Err(err) => build_protocol_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "text/plain",
                &[],
                err.to_string().into_bytes(),
            ),
        };
    }
    let spec = match parse_single_byte_range(range_header.unwrap_or("bytes=0-"), total_len) {
        Ok(s) => s,
        Err(ByteRangeError::Malformed) | Err(ByteRangeError::Unsatisfiable) => {
            return build_protocol_response(
                StatusCode::RANGE_NOT_SATISFIABLE,
                "text/plain",
                &[("Content-Range", format!("bytes */{total_len}"))],
                Vec::new(),
            );
        }
    };
    let end_inclusive = spec
        .end_inclusive
        .min(spec.start.saturating_add(MAX_TORRENT_STREAM_CHUNK - 1))
        .min(total_len.saturating_sub(1));
    let chunk_len = end_inclusive.saturating_sub(spec.start).saturating_add(1);
    let headers = [
        (
            "Content-Range",
            format!("bytes {}-{end_inclusive}/{total_len}", spec.start),
        ),
        ("Content-Length", chunk_len.to_string()),
        ("Cache-Control", "no-store".to_string()),
    ];
    if *method == Method::HEAD {
        return build_protocol_response(StatusCode::PARTIAL_CONTENT, mime, &headers, Vec::new());
    }
    match torrents
        .read_stream_range(info_hash, file_index, spec.start, chunk_len as usize)
        .await
    {
        Ok(buf) => build_protocol_response(StatusCode::PARTIAL_CONTENT, mime, &headers, buf),
        Err(err) => build_protocol_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "text/plain",
            &[],
            err.to_string().into_bytes(),
        ),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .register_asynchronous_uri_scheme_protocol("kyaru-media", |ctx, request, responder| {
            handle_kyaru_media_protocol(ctx, request, responder);
        })
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            let db_path = app_data_dir.join("kyaru.db");
            let db = DbHandle::open(&db_path).map_err(|e| std::io::Error::other(e.to_string()))?;
            let covers = CoverStore::new(app_data_dir.join("covers"))
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            let media_assets = MediaAssetStore::new(app_data_dir.join("media"))
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            let telemetry = TelemetryRuntime::new_with_handle(
                db.clone(),
                tauri::async_runtime::handle().inner().clone(),
            );
            if let Some(worker) = telemetry.nlp_worker() {
                worker.set_app_handle(app.handle().clone());
            }
            let sync = crate::sync::SyncController::new(
                app_data_dir.clone(),
                db.clone(),
                covers.clone(),
                telemetry.clone(),
            )
            .with_media_assets(media_assets.clone());
            sync.set_app_handle(app.handle().clone());
            let _ = tauri::async_runtime::block_on(sync.recover_on_startup());
            let connect = crate::connect::ConnectController::new(
                app_data_dir.clone(),
                db.clone(),
                covers.clone(),
                media_assets.clone(),
                telemetry.clone(),
                sync.clone(),
            );
            connect.set_app_handle(app.handle().clone());
            let connect_boot = connect.clone();
            tauri::async_runtime::spawn(async move {
                connect_boot.start_on_boot().await;
            });
            let http_server = HttpServerController::new(
                db.clone(),
                covers.clone(),
                media_assets.clone(),
                telemetry.clone(),
                sync.clone(),
                connect.clone(),
            );

            let app_handle = app.handle().clone();
            let mut rx = telemetry.subscribe();
            tauri::async_runtime::spawn(async move {
                while let Ok(snap) = rx.recv().await {
                    let _ = app_handle.emit("kyaru://live-stats", &snap);
                }
            });

            let db_boot = db.clone();
            let http_boot = http_server.clone();
            let sync_boot = sync.clone();
            let nlp_boot = telemetry.nlp_worker().cloned();
            tauri::async_runtime::spawn(async move {
                crate::anki::spawn_anki_background_sync(db_boot.clone());
                sync_boot.spawn_auto_sync();
                let _ = rebuild_stale_rollups(&db_boot).await;
                if let Some(worker) = nlp_boot {
                    let _ = worker.backfill_untokenized(500).await;
                }
                if let Ok(cfg) = db_boot.read(load_telemetry_config).await {
                    if cfg.http_api_enabled {
                        http_boot.apply_config(&cfg).await;
                    }
                }
            });

            let epub_cache = crate::epub::EpubCache::new();
            let manga_cache = crate::manga::MangaCache::new();

            let torrents = crate::torrent::TorrentController::new(
                app_data_dir.join("torrents"),
                db.clone(),
                media_assets.clone(),
            );
            let torrent_events = app.handle().clone();
            let mut torrent_rx = torrents.subscribe();
            tauri::async_runtime::spawn(async move {
                loop {
                    match torrent_rx.recv().await {
                        Ok(jobs) => {
                            let _ = torrent_events.emit("kyaru://torrents", &jobs);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
            });
            let torrents_boot = torrents.clone();
            tauri::async_runtime::spawn(async move {
                torrents_boot.resume_on_startup().await;
            });

            let media_servers = crate::media_server::MediaServerController::new(
                db.clone(),
                covers.clone(),
                media_assets.clone(),
            );
            let local_media_server =
                crate::media_stream_server::LocalMediaStreamServer::with_media_servers(
                    db.clone(),
                    media_assets.clone(),
                    torrents.clone(),
                    media_servers.clone(),
                )
                .with_connect(connect.clone());
            let webnovels = crate::webnovel::WebnovelController::new(
                app_data_dir.clone(),
                db.clone(),
                media_assets.clone(),
                covers.clone(),
                epub_cache.clone(),
            );
            #[cfg(desktop)]
            webnovels.set_app_handle(app.handle().clone());
            let wn_events = app.handle().clone();
            let mut wn_rx = webnovels.subscribe_progress();
            tauri::async_runtime::spawn(async move {
                loop {
                    match wn_rx.recv().await {
                        Ok(progress) => {
                            let _ = wn_events.emit("kyaru://webnovel-progress", &progress);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
            });

            app.manage(db.clone());
            app.manage(covers);
            app.manage(media_assets);
            app.manage(media_servers);
            app.manage(connect);
            app.manage(local_media_server);
            app.manage(epub_cache);
            app.manage(manga_cache);
            app.manage(webnovels);
            app.manage(telemetry.clone());
            app.manage(sync);
            let mut mpv_resource_dirs = Vec::new();
            if let Ok(res_dir) = app.path().resource_dir() {
                mpv_resource_dirs.push(res_dir);
            }
            mpv_resource_dirs.push(app_data_dir.join("mpv"));
            let native_video = crate::mpv::NativeVideoController::new(
                mpv_resource_dirs,
                torrents.clone(),
                tauri::async_runtime::handle().inner().clone(),
            );
            let nv_plugins_boot = native_video.clone();
            let db_plugins_boot = db.clone();
            let app_data_plugins_boot = app_data_dir.clone();
            tauri::async_runtime::spawn(async move {
                if let Ok(cfg) = crate::mpv::plugins::get_config(&db_plugins_boot).await {
                    let plan = crate::mpv::plugins::build_runtime_plan_from_config(
                        &app_data_plugins_boot,
                        &cfg,
                    );
                    nv_plugins_boot.set_plugin_plan(plan);
                }
            });
            let nv_events = app.handle().clone();
            let mut nv_rx = native_video.subscribe();
            tauri::async_runtime::spawn(async move {
                loop {
                    match nv_rx.recv().await {
                        Ok(state) => {
                            let _ = nv_events.emit("kyaru://native-video-state", &state);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
            });

            let hachidori = crate::hachidori::HachidoriHostController::new(
                app_data_dir.join("hachidori"),
                db.clone(),
                telemetry.clone(),
            );
            let hachidori_boot = hachidori.clone();
            let db_hachidori_boot = db.clone();
            tauri::async_runtime::spawn(async move {
                if crate::hachidori::installed_extension_version(hachidori_boot.root_dir())
                    .is_some()
                {
                    let port = db_hachidori_boot
                        .read(crate::dictionary::DictionaryConfig::load)
                        .await
                        .map(|c| c.embedded_port)
                        .unwrap_or(crate::dictionary::DEFAULT_EMBEDDED_HACHIDORI_PORT);
                    hachidori_boot.start_or_restart(port).await;
                }
            });

            app.manage(http_server);
            app.manage(torrents);
            app.manage(native_video);
            app.manage(hachidori);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_library_snapshot,
            commands::get_library_ui_prefs_cmd,
            commands::save_library_ui_prefs_cmd,
            commands::get_portable_ui_prefs,
            commands::save_portable_ui_prefs,
            commands::get_work_detail,
            commands::create_work,
            commands::update_work,
            commands::apply_metadata_import,
            commands::delete_work,
            commands::merge_works,
            commands::upsert_unit,
            commands::delete_unit,
            commands::list_tags,
            commands::create_tag,
            commands::delete_tag,
            commands::set_work_tags,
            commands::fetch_external_text,
            commands::download_and_store_cover,
            commands::upload_cover_bytes_cmd,
            commands::preview_cover,
            commands::load_cover_url,
            commands::get_dashboard_snapshot_cmd,
            commands::get_dashboard_range_cmd,
            commands::get_work_telemetry_cmd,
            commands::list_work_sessions_cmd,
            commands::get_live_stats_cmd,
            commands::log_manual_session_cmd,
            commands::delete_session_cmd,
            commands::get_telemetry_config_cmd,
            commands::update_telemetry_config_cmd,
            commands::get_linguistics_snapshot_cmd,
            commands::get_kanji_detail_cmd,
            commands::run_nlp_backfill_cmd,
            commands::get_anki_config_cmd,
            commands::update_anki_config_cmd,
            commands::sync_anki_mirror_cmd,
            commands::list_goals_cmd,
            commands::create_goal_cmd,
            commands::update_goal_cmd,
            commands::delete_goal_cmd,
            commands::get_system_theme_palette_cmd,
            commands::search_sentences_cmd,
            commands::get_sentence_context_cmd,
            commands::get_comprehension_summary_cmd,
            commands::preview_sentence_cleanup_cmd,
            commands::bulk_modify_sentences_cmd,
            commands::export_sentences_cmd,
            commands::preview_gsm_import_cmd,
            commands::apply_gsm_import_cmd,
            commands::export_full_backup_cmd,
            commands::import_full_backup_cmd,
            commands::export_media_csv_cmd,
            commands::analyze_media_csv_cmd,
            commands::apply_media_csv_cmd,
            commands::analyze_activity_csv_cmd,
            commands::apply_activity_csv_cmd,
            commands::get_sync_status_cmd,
            commands::update_sync_config_cmd,
            commands::test_sync_connection_cmd,
            commands::run_sync_cmd,
            commands::download_synced_unit_media_cmd,
            commands::replace_local_from_remote_cmd,
            commands::force_publish_local_cmd,
            commands::update_google_drive_oauth_config_cmd,
            commands::start_google_drive_auth_cmd,
            commands::cancel_google_drive_auth_cmd,
            commands::disconnect_google_drive_cmd,
            commands::inspect_unit_media_asset_cmd,
            commands::bind_unit_local_media_cmd,
            commands::bind_unit_stream_media_cmd,
            commands::upload_unit_media_bytes_cmd,
            commands::unbind_unit_media_cmd,
            commands::relink_work_media_folder_cmd,
            commands::save_unit_reader_progress_cmd,
            commands::list_continue_immersion_cmd,
            commands::get_reading_bookshelf_cmd,
            commands::ingest_reading_events_cmd,
            commands::ingest_heartbeat_cmd,
            commands::ingest_break_event_cmd,
            commands::ingest_lookup_event_cmd,
            commands::ingest_mining_event_cmd,
            commands::open_unit_epub_cmd,
            commands::load_unit_epub_chapter_cmd,
            commands::search_unit_epub_cmd,
            commands::inspect_uploaded_epub_cmd,
            commands::inspect_local_epub_cmd,
            commands::import_uploaded_epub_cmd,
            commands::import_local_epub_cmd,
            commands::open_unit_manga_cmd,
            commands::search_unit_manga_cmd,
            commands::attach_unit_uploaded_mokuro_cmd,
            commands::attach_unit_local_mokuro_cmd,
            commands::detach_unit_mokuro_cmd,
            commands::inspect_uploaded_manga_cmd,
            commands::inspect_local_manga_cmd,
            commands::import_uploaded_manga_cmd,
            commands::import_local_manga_cmd,
            commands::fetch_mokuro_catalog_cmd,
            commands::fetch_mokuro_series_detail_cmd,
            commands::resolve_mokuro_catalog_url_cmd,
            commands::import_mokuro_catalog_volume_cmd,
            commands::get_dictionary_config_cmd,
            commands::update_dictionary_config_cmd,
            commands::test_dictionary_connection_cmd,
            commands::lookup_dictionary_terms_cmd,
            commands::mine_dictionary_entry_cmd,
            commands::list_watch_shelf_cmd,
            commands::get_unit_subtitles_cmd,
            commands::attach_unit_subtitle_bytes_cmd,
            commands::import_local_video_cmd,
            commands::pick_local_folder,
            commands::pick_local_file,
            commands::scan_local_video_folder,
            commands::import_scanned_video_shows,
            commands::check_ytdlp_status_cmd,
            commands::inspect_youtube_url_cmd,
            commands::import_youtube_video_cmd,
            commands::resolve_unit_video_stream_cmd,
            commands::search_nyaa_cmd,
            commands::inspect_torrent_cmd,
            commands::import_torrent_cmd,
            commands::list_torrents_cmd,
            commands::pause_torrent_cmd,
            commands::resume_torrent_cmd,
            commands::remove_torrent_cmd,
            commands::get_torrent_settings_cmd,
            commands::update_torrent_settings_cmd,
            commands::get_video_backend_capabilities_cmd,
            commands::native_video_mount_cmd,
            commands::native_video_set_rect_cmd,
            commands::native_video_load_cmd,
            commands::native_video_command_cmd,
            commands::native_video_unmount_cmd,
            commands::extract_embedded_unit_subtitle_cmd,
            commands::capture_native_video_frame_cmd,
            commands::annotate_subtitle_cues_cmd,
            commands::get_watch_mining_settings_cmd,
            commands::update_watch_mining_settings_cmd,
            commands::extract_cue_audio_cmd,
            commands::capture_cue_avif_cmd,
            commands::update_last_anki_card_cmd,
            commands::browse_anki_note_cmd,
            commands::get_embedded_hachidori_status_cmd,
            commands::install_embedded_hachidori_cmd,
            commands::import_embedded_hachidori_zip_cmd,
            commands::uninstall_embedded_hachidori_cmd,
            commands::get_hoshi_android_config_cmd,
            commands::update_hoshi_android_config_cmd,
            commands::preview_hoshi_android_sync_cmd,
            commands::run_hoshi_android_sync_cmd,
            commands::import_hoshi_android_archive_cmd,
            commands::export_hoshi_android_archive_cmd,
            commands::inspect_webnovel_url_cmd,
            commands::download_webnovel_cmd,
            commands::check_webnovel_updates_cmd,
            commands::update_webnovel_cmd,
            commands::cancel_webnovel_job_cmd,
            commands::list_media_servers_cmd,
            commands::save_media_server_cmd,
            commands::delete_media_server_cmd,
            commands::test_media_server_cmd,
            commands::sign_in_jellyfin_server_cmd,
            commands::list_jellyfin_users_cmd,
            commands::start_plex_pin_auth_cmd,
            commands::poll_plex_pin_auth_cmd,
            commands::complete_plex_pin_server_cmd,
            commands::list_media_server_libraries_cmd,
            commands::list_media_server_series_cmd,
            commands::get_media_server_series_detail_cmd,
            commands::get_media_server_poster_url_cmd,
            commands::import_media_server_series_cmd,
            commands::refresh_media_server_work_cmd,
            commands::prepare_media_server_playback_cmd,
            commands::fetch_media_server_subtitle_cmd,
            commands::report_media_server_progress_cmd,
            commands::get_jimaku_config_cmd,
            commands::save_jimaku_config_cmd,
            commands::test_jimaku_connection_cmd,
            commands::search_jimaku_entries_cmd,
            commands::list_jimaku_entry_files_cmd,
            commands::inspect_jimaku_archive_cmd,
            commands::download_jimaku_subtitle_cmd,
            commands::get_mpv_plugins_overview_cmd,
            commands::update_mpv_plugins_config_cmd,
            commands::install_mpv_plugin_cmd,
            commands::set_mpv_plugin_enabled_cmd,
            commands::uninstall_mpv_plugin_cmd,
            commands::get_mpv_script_opt_cmd,
            commands::save_mpv_script_opt_cmd,
            commands::get_connect_status_cmd,
            commands::update_connect_config_cmd,
            commands::create_connect_pairing_ticket_cmd,
            commands::respond_connect_pairing_request_cmd,
            commands::revoke_connect_client_cmd,
            commands::regenerate_connect_host_cert_cmd,
            commands::discover_connect_lan_hosts_cmd,
            commands::pair_connect_with_uri_cmd,
            commands::request_connect_pairing_cmd,
            commands::poll_connect_pairing_cmd,
            commands::complete_connect_pin_pairing_cmd,
            commands::switch_connect_host_cmd,
            commands::remove_connect_host_cmd,
            commands::run_connect_sync_now_cmd,
            commands::refresh_connect_watch_shelf_cmd,
            commands::download_connect_video_cmd,
            commands::lookup_connect_host_dictionary_cmd,
            commands::respond_connect_dictionary_lookup_cmd,
            commands::open_external_url,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Kyaru")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(nv) = app_handle.try_state::<crate::mpv::NativeVideoController>() {
                    let win = app_handle.get_webview_window("main");
                    nv.shutdown(win.as_ref());
                }
                if let Some(connect) = app_handle.try_state::<crate::connect::ConnectController>() {
                    let c = connect.inner().clone();
                    tauri::async_runtime::block_on(c.shutdown());
                }
            }
        });
}

#[cfg(test)]
mod protocol_tests {
    use super::*;

    fn req(uri: &str) -> Request<Vec<u8>> {
        Request::builder()
            .uri(uri)
            .body(Vec::new())
            .expect("valid request")
    }

    #[test]
    fn extracts_epub_asset_from_plain_and_encoded_convert_file_src_urls() {
        assert_eq!(
            extract_protocol_epub_asset(&req(
                "kyaru-media://localhost/epub/unit-1/OEBPS/Images/cover.png"
            )),
            Some(("unit-1".to_string(), "OEBPS/Images/cover.png".to_string()))
        );
        assert_eq!(
            extract_protocol_epub_asset(&req(
                "kyaru-media://localhost/epub%2Funit-1/OEBPS/Images/cover.png"
            )),
            Some(("unit-1".to_string(), "OEBPS/Images/cover.png".to_string()))
        );
        assert_eq!(
            extract_protocol_epub_asset(&req(
                "http://kyaru-media.localhost/epub%2funit-1%2FOEBPS%2FImages%2F%E6%8C%BF%E7%B5%B5.jpg"
            )),
            Some(("unit-1".to_string(), "OEBPS/Images/挿絵.jpg".to_string()))
        );
        assert_eq!(
            extract_protocol_epub_asset(&req(
                "kyaru-media://localhost/epub/unit-1/../../etc/passwd"
            )),
            None
        );
        assert_eq!(
            extract_protocol_epub_asset(&req(
                "kyaru-media://localhost/epub/..%2Fevil/OEBPS/cover.png"
            )),
            None
        );
    }

    #[test]
    fn extracts_manga_and_unit_ids_from_plain_and_encoded_urls() {
        assert_eq!(
            extract_protocol_manga_page(&req("kyaru-media://localhost/manga%2Funit-9/12")),
            Some(("unit-9".to_string(), 12))
        );
        assert_eq!(
            extract_protocol_unit_uid(&req("kyaru-media://localhost/unit%2Funit-7")),
            Some("unit-7".to_string())
        );
    }
}
