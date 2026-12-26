use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::http::{header, HeaderName, Method};
use serde::Serialize;
use tokio::sync::oneshot;
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::connect::ConnectController;
use crate::covers::CoverStore;
use crate::db::DbHandle;
use crate::media_assets::MediaAssetStore;
use crate::sync::SyncController;
use crate::telemetry::config::TelemetryConfig;
use crate::telemetry::TelemetryRuntime;
use crate::web_api::{build_router_with_connect, ApiScope, WebApiOptions};

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpServerStatus {
    pub running: bool,
    pub bind_addr: Option<String>,
    pub scope: String,
    pub last_error: Option<String>,
}

struct RunningHandle {
    bind_addr: String,
    scope: String,
    shutdown_tx: oneshot::Sender<()>,
    join_handle: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
pub struct HttpServerController {
    db: DbHandle,
    covers: CoverStore,
    media_assets: MediaAssetStore,
    telemetry: TelemetryRuntime,
    sync: SyncController,
    connect: ConnectController,
    inner: Arc<Mutex<Option<RunningHandle>>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl HttpServerController {
    pub fn new(
        db: DbHandle,
        covers: CoverStore,
        media_assets: MediaAssetStore,
        telemetry: TelemetryRuntime,
        sync: SyncController,
        connect: ConnectController,
    ) -> Self {
        Self {
            db,
            covers,
            media_assets,
            telemetry,
            sync,
            connect,
            inner: Arc::new(Mutex::new(None)),
            last_error: Arc::new(Mutex::new(None)),
        }
    }

    pub fn status(&self) -> HttpServerStatus {
        let last_error = self.last_error.lock().ok().and_then(|g| g.clone());
        if let Ok(guard) = self.inner.lock() {
            if let Some(ref handle) = *guard {
                return HttpServerStatus {
                    running: true,
                    bind_addr: Some(handle.bind_addr.clone()),
                    scope: handle.scope.clone(),
                    last_error,
                };
            }
        }
        HttpServerStatus {
            running: false,
            bind_addr: None,
            scope: "automation".to_string(),
            last_error,
        }
    }

    pub async fn apply_config(&self, cfg: &TelemetryConfig) {
        // Stop any existing listener and wait for it to release the socket before rebinding.
        let prev = self
            .inner
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        if let Some(old) = prev {
            let _ = old.shutdown_tx.send(());
            let _ = old.join_handle.await;
        }
        if let Ok(mut err) = self.last_error.lock() {
            *err = None;
        }

        if !cfg.http_api_enabled {
            return;
        }

        let ip = if cfg.http_api_allow_lan {
            "0.0.0.0"
        } else {
            "127.0.0.1"
        };
        let addr_str = format!("{ip}:{}", cfg.http_api_port);
        let Ok(addr) = addr_str.parse::<SocketAddr>() else {
            if let Ok(mut err) = self.last_error.lock() {
                *err = Some(format!("Invalid HTTP bind address: {addr_str}"));
            }
            return;
        };

        let listener = match tokio::net::TcpListener::bind(addr).await {
            Ok(l) => l,
            Err(e) => {
                if let Ok(mut err) = self.last_error.lock() {
                    *err = Some(format!("Failed to bind {addr}: {e}"));
                }
                return;
            }
        };

        let scope = if cfg.http_api_scope.eq_ignore_ascii_case("full") {
            ApiScope::Full
        } else {
            ApiScope::Automation
        };

        let cors = CorsLayer::new()
            .allow_origin(AllowOrigin::predicate(|origin, _| {
                let Ok(s) = origin.to_str() else {
                    return false;
                };
                s.starts_with("http://localhost:")
                    || s == "http://localhost"
                    || s.starts_with("http://127.0.0.1:")
                    || s == "http://127.0.0.1"
                    || s == "tauri://localhost"
                    || s == "http://tauri.localhost"
                    || s == "https://tauri.localhost"
                    || s.starts_with("chrome-extension://")
                    || s.starts_with("moz-extension://")
            }))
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

        let router = build_router_with_connect(
            self.db.clone(),
            self.covers.clone(),
            self.media_assets.clone(),
            self.telemetry.clone(),
            self.sync.clone(),
            self.connect.clone(),
            WebApiOptions {
                allow_lan: cfg.http_api_allow_lan,
                scope,
            },
        )
        .layer(cors);

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let join_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await;
        });
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(RunningHandle {
                bind_addr: addr_str,
                scope: cfg.http_api_scope.clone(),
                shutdown_tx,
                join_handle,
            });
        }
    }
}
