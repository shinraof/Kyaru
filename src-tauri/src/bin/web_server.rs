use std::net::SocketAddr;
use std::path::PathBuf;

use axum::http::{header, HeaderName, HeaderValue, Method};
use tower_http::cors::CorsLayer;

use kyaru_lib::covers::CoverStore;
use kyaru_lib::db::DbHandle;
use kyaru_lib::telemetry::rollups::rebuild_stale_rollups;
use kyaru_lib::telemetry::TelemetryRuntime;
use kyaru_lib::web_api::{build_router_with_connect, WebApiOptions};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db_path = std::env::var("KYARU_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("kyaru.db"));
    let addr: SocketAddr = std::env::var("KYARU_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:3031".to_string())
        .parse()?;

    let raw_origins = std::env::var("KYARU_CORS_ORIGINS")
        .unwrap_or_else(|_| "http://localhost:1420,http://127.0.0.1:1420".to_string());
    let allowed_origins: Vec<HeaderValue> = raw_origins
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(HeaderValue::from_str)
        .collect::<Result<_, _>>()?;

    let cors = CorsLayer::new()
        .allow_origin(allowed_origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::RANGE,
            HeaderName::from_static("x-kyaru-api"),
            HeaderName::from_static("x-kechimochi-api"),
            HeaderName::from_static("x-file-name"),
        ])
        .expose_headers([
            header::ACCEPT_RANGES,
            header::CONTENT_RANGE,
            header::CONTENT_LENGTH,
            header::CONTENT_TYPE,
        ]);

    let db = DbHandle::open(&db_path)?;
    let _ = rebuild_stale_rollups(&db).await;
    let app_data_dir = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let covers_dir = app_data_dir.join("covers");
    let covers = CoverStore::new(covers_dir)?;
    let media_assets = kyaru_lib::media_assets::MediaAssetStore::new(app_data_dir.join("media"))?;
    let telemetry = TelemetryRuntime::new(db.clone());
    let sync = kyaru_lib::sync::SyncController::new(
        app_data_dir.clone(),
        db.clone(),
        covers.clone(),
        telemetry.clone(),
    )
    .with_media_assets(media_assets.clone());
    let _ = sync.recover_on_startup().await;
    sync.spawn_auto_sync();
    let connect = kyaru_lib::connect::ConnectController::new(
        app_data_dir,
        db.clone(),
        covers.clone(),
        media_assets.clone(),
        telemetry.clone(),
        sync.clone(),
    );
    connect.start_on_boot().await;
    if let Some(worker) = telemetry.nlp_worker().cloned() {
        tokio::spawn(async move {
            let _ = worker.backfill_untokenized(500).await;
        });
    }
    kyaru_lib::anki::spawn_anki_background_sync(db.clone());
    let opts = WebApiOptions {
        allow_lan: !addr.ip().is_loopback(),
        ..WebApiOptions::default()
    };
    let app = build_router_with_connect(
        db,
        covers,
        media_assets,
        telemetry,
        sync,
        connect,
        opts,
    )
    .layer(cors);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Kyaru web server listening on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}
