//! Lazy loopback-only HTTP media stream server for Desktop HTML5 `<video>` fallback.
//!
//! WebKitGTK's GStreamer media backend (`MediaPlayerPrivateGStreamer`) rejects custom
//! URI schemes like `kyaru-media://` with `FormatError`. When Desktop falls back to
//! HTML5 `<video>` (e.g., `libmpv` unavailable or `KYARU_DISABLE_LIBMPV=1`),
//! `resolve_unit_video_stream_cmd` hands out a token-guarded loopback URL served here
//! with full RFC 7233 byte-range streaming for both finalized files and incomplete
//! `librqbit` torrent streams.

use std::io::SeekFrom;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::Router;
use futures_util::stream;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::connect::{ConnectController, ConnectVideoQuality};
use crate::db::error::DbError;
use crate::db::library::get_unit_by_uid;
use crate::db::DbHandle;
use crate::media_assets::{
    infer_mime_fallback, parse_single_byte_range, resolve_unit_backing_file, ByteRangeError,
    MediaAssetStore,
};
use crate::media_server::client::build_origin_locked_stream_client;
use crate::media_server::{is_media_server_uri, MediaServerController};
use crate::torrent::TorrentController;

const STREAM_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub struct LocalMediaStreamServer {
    inner: Arc<Inner>,
}

struct Inner {
    db: DbHandle,
    store: MediaAssetStore,
    torrents: TorrentController,
    media_servers: Option<MediaServerController>,
    connect: Option<ConnectController>,
    token: String,
    port: OnceCell<u16>,
}

impl LocalMediaStreamServer {
    pub fn new(db: DbHandle, store: MediaAssetStore, torrents: TorrentController) -> Self {
        Self {
            inner: Arc::new(Inner {
                db,
                store,
                torrents,
                media_servers: None,
                connect: None,
                token: Uuid::new_v4().simple().to_string(),
                port: OnceCell::new(),
            }),
        }
    }

    pub fn with_media_servers(
        db: DbHandle,
        store: MediaAssetStore,
        torrents: TorrentController,
        media_servers: MediaServerController,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                db,
                store,
                torrents,
                media_servers: Some(media_servers),
                connect: None,
                token: Uuid::new_v4().simple().to_string(),
                port: OnceCell::new(),
            }),
        }
    }

    pub fn with_connect(self, connect: ConnectController) -> Self {
        Self {
            inner: Arc::new(Inner {
                db: self.inner.db.clone(),
                store: self.inner.store.clone(),
                torrents: self.inner.torrents.clone(),
                media_servers: self.inner.media_servers.clone(),
                connect: Some(connect),
                token: self.inner.token.clone(),
                port: OnceCell::new(),
            }),
        }
    }

    async fn ensure_port(&self) -> Result<u16, DbError> {
        let port = self
            .inner
            .port
            .get_or_try_init(|| async {
                let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| {
                    DbError::Validation(format!("Failed to bind local media stream server: {e}"))
                })?;
                let port = listener.local_addr().map_err(DbError::Io)?.port();
                let app = build_router(self.clone());
                tokio::spawn(async move {
                    let _ = axum::serve(listener, app).await;
                });
                Ok::<u16, DbError>(port)
            })
            .await?;
        Ok(*port)
    }

    pub async fn unit_stream_url(&self, unit_uid: &str) -> Result<String, DbError> {
        let port = self.ensure_port().await?;
        Ok(format!(
            "http://127.0.0.1:{port}/stream/{}/unit/{unit_uid}",
            self.inner.token
        ))
    }

    pub async fn connect_video_stream_url(
        &self,
        unit_uid: &str,
        quality: Option<ConnectVideoQuality>,
        start_seconds: Option<f64>,
    ) -> Result<String, DbError> {
        let port = self.ensure_port().await?;
        let mut url = format!(
            "http://127.0.0.1:{port}/stream/{}/connect-video/{unit_uid}",
            self.inner.token
        );
        let mut params = Vec::new();
        if let Some(q) = quality {
            params.push(format!("quality={}", q.as_query_str()));
        }
        if let Some(s) = start_seconds.filter(|v| v.is_finite() && *v > 0.05) {
            params.push(format!("start={s:.3}"));
        }
        if !params.is_empty() {
            url.push('?');
            url.push_str(&params.join("&"));
        }
        Ok(url)
    }

    pub async fn poster_url(&self, server_uid: &str, item_id: &str) -> Result<String, DbError> {
        let port = self.ensure_port().await?;
        Ok(format!(
            "http://127.0.0.1:{port}/stream/{}/poster/{server_uid}/{item_id}",
            self.inner.token
        ))
    }
}

fn build_router(server: LocalMediaStreamServer) -> Router {
    Router::new()
        .route("/stream/{token}/unit/{unit_uid}", any(stream_unit_handler))
        .route(
            "/stream/{token}/connect-video/{unit_uid}",
            any(stream_connect_video_handler),
        )
        .route(
            "/stream/{token}/poster/{server_uid}/{item_id}",
            any(stream_poster_handler),
        )
        .with_state(server)
}

fn with_cors(mut builder: axum::http::response::Builder) -> axum::http::response::Builder {
    builder = builder
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            "GET, HEAD, OPTIONS",
        )
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Accept-Ranges, Content-Range, Content-Length, Content-Type",
        )
        .header(header::ACCEPT_RANGES, "bytes");
    builder
}

fn text_response(status: StatusCode, msg: &str) -> Response {
    with_cors(Response::builder().status(status).header(header::CONTENT_TYPE, "text/plain"))
        .body(Body::from(msg.to_string()))
        .unwrap_or_else(|_| status.into_response())
}

fn is_allowed_loopback_host(host: &str) -> bool {
    let bare = host.trim();
    if bare.is_empty() {
        return false;
    }
    let host_only = if let Some(rest) = bare.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        bare.split(':').next().unwrap_or("")
    };
    host_only.eq_ignore_ascii_case("127.0.0.1") || host_only.eq_ignore_ascii_case("localhost")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn stream_unit_handler(
    State(server): State<LocalMediaStreamServer>,
    AxumPath((token, unit_uid)): AxumPath<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if method == Method::OPTIONS {
        return with_cors(Response::builder().status(StatusCode::NO_CONTENT))
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::NO_CONTENT.into_response());
    }

    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !is_allowed_loopback_host(host) {
        return text_response(StatusCode::FORBIDDEN, "Forbidden host header");
    }
    if !constant_time_eq(token.as_bytes(), server.inner.token.as_bytes()) {
        return text_response(StatusCode::FORBIDDEN, "Invalid media stream token");
    }
    if method != Method::GET && method != Method::HEAD {
        return text_response(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed");
    }

    let uid_lookup = unit_uid.clone();
    let unit = match server
        .inner
        .db
        .read(move |conn| get_unit_by_uid(conn, &uid_lookup))
        .await
    {
        Ok(u) => u,
        Err(_) => return text_response(StatusCode::NOT_FOUND, "Unit not found"),
    };

    if let Some(uri) = unit.media_asset_uri.as_deref() {
        if is_media_server_uri(uri) {
            return proxy_media_server_unit(&server, &unit_uid, method, &headers).await;
        }
    }

    let Ok(Some(path)) = resolve_unit_backing_file(&unit, &server.inner.store) else {
        return text_response(StatusCode::NOT_FOUND, "No local or managed media asset bound");
    };

    let mime = infer_mime_fallback(&path.to_string_lossy());
    let range_header = headers.get(header::RANGE).and_then(|v| v.to_str().ok());

    if let Some((info_hash, file_index, total_len)) =
        server.inner.torrents.incomplete_stream_target(&path)
    {
        let (status, start, content_len, content_range) =
            match resolve_range_plan(range_header, total_len) {
                Ok(plan) => plan,
                Err(resp) => return resp,
            };
        let mut builder = with_cors(
            Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, mime)
                .header(header::CONTENT_LENGTH, content_len.to_string())
                .header(header::CACHE_CONTROL, "no-store"),
        );
        if let Some(cr) = content_range {
            builder = builder.header(header::CONTENT_RANGE, cr);
        }
        if method == Method::HEAD || content_len == 0 {
            return builder
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
        let (mut stream, _) = match server
            .inner
            .torrents
            .open_file_stream(&info_hash, file_index)
            .await
        {
            Ok(res) => res,
            Err(err) => {
                return text_response(StatusCode::SERVICE_UNAVAILABLE, &err.to_string());
            }
        };
        if let Err(err) = stream.seek(SeekFrom::Start(start)).await {
            return text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Torrent seek failed: {err}"),
            );
        }
        let body_stream = stream::try_unfold(
            stream.take(content_len),
            |mut r| async move {
                let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
                let n = r.read(&mut buf).await?;
                if n == 0 {
                    Ok::<_, std::io::Error>(None)
                } else {
                    buf.truncate(n);
                    Ok(Some((Bytes::from(buf), r)))
                }
            },
        );
        return builder
            .body(Body::from_stream(body_stream))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(_) => return text_response(StatusCode::NOT_FOUND, "Media file missing on disk"),
    };
    let Ok(meta) = file.metadata().await else {
        return text_response(StatusCode::INTERNAL_SERVER_ERROR, "Failed to stat media file");
    };
    if !meta.is_file() {
        return text_response(StatusCode::NOT_FOUND, "Media asset is not a regular file");
    }

    let total_len = meta.len();
    let (status, start, content_len, content_range) =
        match resolve_range_plan(range_header, total_len) {
            Ok(plan) => plan,
            Err(resp) => return resp,
        };
    let mut builder = with_cors(
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, mime)
            .header(header::CONTENT_LENGTH, content_len.to_string()),
    );
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    if method == Method::HEAD || content_len == 0 {
        return builder
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    if let Err(err) = file.seek(SeekFrom::Start(start)).await {
        return text_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Seek failure: {err}"),
        );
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

async fn proxy_media_server_unit(
    server: &LocalMediaStreamServer,
    unit_uid: &str,
    method: Method,
    headers: &HeaderMap,
) -> Response {
    let Some(ms) = server.inner.media_servers.as_ref() else {
        return text_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "Media server controller unavailable",
        );
    };
    let target = match ms.resolve_upstream_stream_target(unit_uid).await {
        Ok(t) => t,
        Err(err) => {
            return text_response(StatusCode::BAD_GATEWAY, &err.to_string());
        }
    };
    let client = match build_origin_locked_stream_client(&target.base_url) {
        Ok(c) => c,
        Err(err) => {
            return text_response(StatusCode::BAD_GATEWAY, &err.to_string());
        }
    };

    let req_method = if method == Method::HEAD {
        reqwest::Method::HEAD
    } else {
        reqwest::Method::GET
    };
    let mut upstream_req = client.request(req_method, &target.stream_url);
    for (k, v) in &target.headers {
        upstream_req = upstream_req.header(k.as_str(), v.as_str());
    }
    if let Some(range) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        upstream_req = upstream_req.header(header::RANGE, range);
    }

    let upstream_resp = match upstream_req.send().await {
        Ok(r) => r,
        Err(err) => {
            return text_response(
                StatusCode::BAD_GATEWAY,
                &format!("Failed to connect to media server stream: {err}"),
            );
        }
    };

    let status = StatusCode::from_u16(upstream_resp.status().as_u16())
        .unwrap_or(StatusCode::BAD_GATEWAY);
    let content_type = upstream_resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .unwrap_or_else(|| target.mime_type.clone());
    let content_length = upstream_resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let content_range = upstream_resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(String::from);

    let mut builder = with_cors(
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::CACHE_CONTROL, "no-store"),
    );
    if let Some(len) = content_length {
        builder = builder.header(header::CONTENT_LENGTH, len);
    }
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    if method == Method::HEAD {
        return builder
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    let stream = upstream_resp.bytes_stream();
    builder
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectVideoProxyQuery {
    #[serde(default)]
    quality: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    start: Option<f64>,
}

async fn stream_connect_video_handler(
    State(server): State<LocalMediaStreamServer>,
    AxumPath((token, unit_uid)): AxumPath<(String, String)>,
    Query(query): Query<ConnectVideoProxyQuery>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if method == Method::OPTIONS {
        return with_cors(Response::builder().status(StatusCode::NO_CONTENT))
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::NO_CONTENT.into_response());
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !is_allowed_loopback_host(host) {
        return text_response(StatusCode::FORBIDDEN, "Forbidden host header");
    }
    if !constant_time_eq(token.as_bytes(), server.inner.token.as_bytes()) {
        return text_response(StatusCode::FORBIDDEN, "Invalid media stream token");
    }
    if method != Method::GET && method != Method::HEAD {
        return text_response(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed");
    }
    let Some(connect) = server.inner.connect.as_ref() else {
        return text_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "Kyaru Connect controller unavailable",
        );
    };

    let quality_override = query
        .quality
        .as_deref()
        .map(ConnectVideoQuality::from_query_str);
    let (upstream_url, cert_fp, bearer_token) = match connect
        .resolve_video_proxy_target(
            &unit_uid,
            quality_override,
            query.mode.as_deref(),
            query.start,
        )
        .await
    {
        Ok(triple) => triple,
        Err(err) => return text_response(StatusCode::BAD_GATEWAY, &err.to_string()),
    };

    let client = match crate::connect::tls::build_pinned_streaming_client(&cert_fp) {
        Ok(c) => c,
        Err(err) => return text_response(StatusCode::BAD_GATEWAY, &err),
    };

    let req_method = if method == Method::HEAD {
        reqwest::Method::HEAD
    } else {
        reqwest::Method::GET
    };
    let mut upstream_req = client
        .request(req_method, &upstream_url)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {bearer_token}"));
    if let Some(range) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        upstream_req = upstream_req.header(header::RANGE, range);
    }

    let upstream_resp = match upstream_req.send().await {
        Ok(r) => r,
        Err(err) => {
            return text_response(
                StatusCode::BAD_GATEWAY,
                &format!("Failed connecting to Kyaru Connect Host video stream: {err}"),
            );
        }
    };

    let status = StatusCode::from_u16(upstream_resp.status().as_u16())
        .unwrap_or(StatusCode::BAD_GATEWAY);
    let content_type = upstream_resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .unwrap_or_else(|| "video/mp4".to_string());
    let content_length = upstream_resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let content_range = upstream_resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(String::from);

    let mut builder = with_cors(
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::CACHE_CONTROL, "no-store"),
    );
    if let Some(len) = content_length {
        builder = builder.header(header::CONTENT_LENGTH, len);
    }
    if let Some(cr) = content_range {
        builder = builder.header(header::CONTENT_RANGE, cr);
    }
    if method == Method::HEAD {
        return builder
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    let stream = upstream_resp.bytes_stream();
    builder
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn stream_poster_handler(
    State(server): State<LocalMediaStreamServer>,
    AxumPath((token, server_uid, item_id)): AxumPath<(String, String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if method == Method::OPTIONS {
        return with_cors(Response::builder().status(StatusCode::NO_CONTENT))
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::NO_CONTENT.into_response());
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !is_allowed_loopback_host(host) {
        return text_response(StatusCode::FORBIDDEN, "Forbidden host header");
    }
    if !constant_time_eq(token.as_bytes(), server.inner.token.as_bytes()) {
        return text_response(StatusCode::FORBIDDEN, "Invalid media stream token");
    }
    if method != Method::GET && method != Method::HEAD {
        return text_response(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed");
    }
    let Some(ms) = server.inner.media_servers.as_ref() else {
        return text_response(StatusCode::SERVICE_UNAVAILABLE, "Media servers unavailable");
    };
    match ms.fetch_poster_bytes(&server_uid, &item_id).await {
        Ok((bytes, mime)) => {
            let body = if method == Method::HEAD {
                Body::empty()
            } else {
                Body::from(bytes)
            };
            with_cors(
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, mime)
                    .header(header::CACHE_CONTROL, "private, max-age=3600")
                    .header("X-Content-Type-Options", "nosniff"),
            )
            .body(body)
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(_) => text_response(StatusCode::NOT_FOUND, "Poster not found"),
    }
}

#[allow(clippy::result_large_err)]
fn resolve_range_plan(
    range_header: Option<&str>,
    total_len: u64,
) -> Result<(StatusCode, u64, u64, Option<String>), Response> {
    if let Some(raw) = range_header {
        let spec = match parse_single_byte_range(raw, total_len) {
            Ok(s) => s,
            Err(ByteRangeError::Malformed) | Err(ByteRangeError::Unsatisfiable) => {
                return Err(with_cors(
                    Response::builder()
                        .status(StatusCode::RANGE_NOT_SATISFIABLE)
                        .header(header::CONTENT_TYPE, "text/plain")
                        .header(header::CONTENT_RANGE, format!("bytes */{total_len}")),
                )
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::RANGE_NOT_SATISFIABLE.into_response()));
            }
        };
        let len = spec.end_inclusive.saturating_sub(spec.start).saturating_add(1);
        Ok((
            StatusCode::PARTIAL_CONTENT,
            spec.start,
            len,
            Some(format!("bytes {}-{}/{total_len}", spec.start, spec.end_inclusive)),
        ))
    } else {
        Ok((StatusCode::OK, 0, total_len, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::library::{create_work, upsert_unit};
    use crate::db::models::{
        CreateWorkInput, MediaCategory, TrackingStatus, UnitKind, UpsertUnitInput, WorkStatus,
    };
    use crate::db::DbPriority;
    use crate::media_assets::bind_unit_local_path_conn;

    #[tokio::test]
    async fn loopback_server_enforces_token_host_and_serves_byte_ranges() {
        let tmp = tempfile::tempdir().unwrap();
        let db = DbHandle::open(tmp.path().join("kyaru.db")).unwrap();
        let store = MediaAssetStore::new(tmp.path().join("media")).unwrap();
        let torrents = TorrentController::new(tmp.path().join("torrents"), db.clone(), store.clone());

        let video_path = tmp.path().join("clip.mp4");
        let payload: Vec<u8> = (0..1024).map(|i| (i % 251) as u8).collect();
        std::fs::write(&video_path, &payload).unwrap();

        let vp = video_path.clone();
        let unit_uid = db
            .write(DbPriority::High, move |conn| {
                let w = create_work(
                    conn,
                    "dev-test",
                    CreateWorkInput {
                        title: "StreamTest".into(),
                        variant: String::new(),
                        category: MediaCategory::Watching,
                        subcategory: "Anime".into(),
                        status: WorkStatus::Active,
                        tracking_status: TrackingStatus::Ongoing,
                        language: "ja".into(),
                        description: String::new(),
                        cover_blob_sha256: None,
                        character_count_target: 0,
                        unit_count_target: 0,
                        extra_data: Default::default(),
                        tag_uids: Vec::new(),
                    },
                )?;
                let u = upsert_unit(
                    conn,
                    "dev-test",
                    UpsertUnitInput {
                        uid: None,
                        work_uid: w.work.uid,
                        unit_kind: UnitKind::Episode,
                        sort_index: 0,
                        number_label: "Ep. 1".into(),
                        title: "clip".into(),
                        character_count: 0,
                        page_count: 0,
                        duration_seconds: 0,
                        cover_blob_sha256: None,
                        tracking_status: TrackingStatus::Ongoing,
                    },
                )?;
                bind_unit_local_path_conn(conn, "dev-test", &u.uid, &vp, None)?;
                Ok(u.uid)
            })
            .await
            .unwrap();

        let server = LocalMediaStreamServer::new(db, store, torrents);
        let url = server.unit_stream_url(&unit_uid).await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // Bad token -> 403
        let bad_url = url.replace(&server.inner.token, "wrongtoken");
        let r_bad = client.get(&bad_url).send().await.unwrap();
        assert_eq!(r_bad.status(), StatusCode::FORBIDDEN);

        // Non-loopback Host -> 403
        let r_host = client
            .get(&url)
            .header(header::HOST, "evil.example.com")
            .send()
            .await
            .unwrap();
        assert_eq!(r_host.status(), StatusCode::FORBIDDEN);

        // Full GET -> 200 with CORS & Accept-Ranges
        let r_full = client.get(&url).send().await.unwrap();
        assert_eq!(r_full.status(), StatusCode::OK);
        assert_eq!(
            r_full.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
            "*"
        );
        assert_eq!(r_full.headers().get(header::ACCEPT_RANGES).unwrap(), "bytes");
        assert_eq!(r_full.bytes().await.unwrap().as_ref(), payload.as_slice());

        // Range GET -> 206
        let r_part = client
            .get(&url)
            .header(header::RANGE, "bytes=100-199")
            .send()
            .await
            .unwrap();
        assert_eq!(r_part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            r_part.headers().get(header::CONTENT_RANGE).unwrap(),
            "bytes 100-199/1024"
        );
        assert_eq!(r_part.bytes().await.unwrap().as_ref(), &payload[100..200]);

        // HEAD -> 200 empty body
        let r_head = client.head(&url).send().await.unwrap();
        assert_eq!(r_head.status(), StatusCode::OK);
        assert_eq!(r_head.headers().get(header::CONTENT_LENGTH).unwrap(), "1024");
        assert!(r_head.bytes().await.unwrap().is_empty());

        // Unsatisfiable range -> 416
        let r_416 = client
            .get(&url)
            .header(header::RANGE, "bytes=5000-")
            .send()
            .await
            .unwrap();
        assert_eq!(r_416.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    }
}
