#[cfg(not(desktop))]
use std::sync::atomic::AtomicBool;
#[cfg(not(desktop))]
use std::sync::Arc;

#[cfg(not(desktop))]
use crate::webnovel::providers::WebnovelProvider;

#[cfg(desktop)]
mod desktop_impl {
    use std::collections::{HashMap, VecDeque};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use axum::extract::State;
    use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde::{Deserialize, Serialize};
    use tokio::sync::{oneshot, Notify};
    use tower_http::cors::CorsLayer;
    use uuid::Uuid;

    use crate::webnovel::providers::{is_allowed_webview_host, WebnovelProvider};

    const BRIDGE_TOKEN_HEADER: &str = "x-kyaru-bridge-token";
    const VERIFICATION_TIMEOUT: Duration = Duration::from_secs(180);
    const SINGLE_FETCH_TIMEOUT: Duration = Duration::from_secs(45);

    #[derive(Clone)]
    struct BridgeState {
        token: String,
        expected_origin: String,
        ready: Arc<AtomicBool>,
        ready_notify: Arc<Notify>,
        queue: Arc<Mutex<VecDeque<(String, String)>>>,
        pending: Arc<Mutex<HashMap<String, oneshot::Sender<Result<String, String>>>>>,
    }

    #[derive(Serialize)]
    struct NextJobResponse {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    }

    #[derive(Deserialize)]
    struct FetchResultBody {
        id: String,
        ok: bool,
        #[serde(default)]
        status: u16,
        #[serde(default)]
        html: String,
        #[serde(default)]
        error: Option<String>,
    }

    fn verify_bridge_token(headers: &HeaderMap, expected: &str) -> bool {
        headers
            .get(BRIDGE_TOKEN_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(|v| v == expected)
            .unwrap_or(false)
    }

    async fn bridge_ready(
        State(state): State<BridgeState>,
        headers: HeaderMap,
    ) -> impl IntoResponse {
        if !verify_bridge_token(&headers, &state.token) {
            return StatusCode::UNAUTHORIZED;
        }
        state.ready.store(true, Ordering::SeqCst);
        state.ready_notify.notify_waiters();
        StatusCode::OK
    }

    async fn bridge_next(
        State(state): State<BridgeState>,
        headers: HeaderMap,
    ) -> impl IntoResponse {
        if !verify_bridge_token(&headers, &state.token) {
            return (
                StatusCode::UNAUTHORIZED,
                Json(NextJobResponse {
                    id: None,
                    url: None,
                }),
            );
        }
        let next = state
            .queue
            .lock()
            .ok()
            .and_then(|mut q| q.pop_front());
        match next {
            Some((id, url)) => (
                StatusCode::OK,
                Json(NextJobResponse {
                    id: Some(id),
                    url: Some(url),
                }),
            ),
            None => (
                StatusCode::OK,
                Json(NextJobResponse {
                    id: None,
                    url: None,
                }),
            ),
        }
    }

    async fn bridge_result(
        State(state): State<BridgeState>,
        headers: HeaderMap,
        Json(body): Json<FetchResultBody>,
    ) -> impl IntoResponse {
        if !verify_bridge_token(&headers, &state.token) {
            return StatusCode::UNAUTHORIZED;
        }
        let sender = state
            .pending
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&body.id));
        if let Some(tx) = sender {
            if body.ok {
                let _ = tx.send(Ok(body.html));
            } else {
                let msg = body.error.unwrap_or_else(|| {
                    format!("Browser fetch failed with HTTP status {}", body.status)
                });
                let _ = tx.send(Err(msg));
            }
        }
        StatusCode::OK
    }

    /// A live, single-use desktop WebView session bound to an ephemeral authenticated
    /// loopback bridge. Lets the user clear Cloudflare Turnstile once and reuses the
    /// verified browser session to fetch subsequent pages on the same origin.
    pub struct WebviewFetchSession {
        state: BridgeState,
        window: tauri::WebviewWindow,
        shutdown_tx: Option<oneshot::Sender<()>>,
        closed: Arc<AtomicBool>,
    }

    impl WebviewFetchSession {
        pub async fn open(
            app_handle: &tauri::AppHandle,
            provider: WebnovelProvider,
            start_url: &str,
            cancel: &Arc<AtomicBool>,
        ) -> Result<Self, String> {
            let parsed_url = tauri::Url::parse(start_url)
                .map_err(|e| format!("Invalid verification URL: {e}"))?;
            let host = parsed_url
                .host_str()
                .ok_or_else(|| "Verification URL is missing a host".to_string())?;
            if !is_allowed_webview_host(host) {
                return Err(format!("Blocked verification host: {host}"));
            }

            let expected_origin = provider.canonical_origin().to_string();
            let origin_header = HeaderValue::from_str(&expected_origin)
                .map_err(|e| format!("Invalid origin header: {e}"))?;
            let token = Uuid::new_v4().simple().to_string();

            let state = BridgeState {
                token: token.clone(),
                expected_origin: expected_origin.clone(),
                ready: Arc::new(AtomicBool::new(false)),
                ready_notify: Arc::new(Notify::new()),
                queue: Arc::new(Mutex::new(VecDeque::new())),
                pending: Arc::new(Mutex::new(HashMap::new())),
            };

            let cors = CorsLayer::new()
                .allow_origin(origin_header)
                .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
                .allow_headers([
                    header::CONTENT_TYPE,
                    HeaderName::from_static(BRIDGE_TOKEN_HEADER),
                ]);

            let router = Router::new()
                .route("/ready", post(bridge_ready))
                .route("/next", get(bridge_next))
                .route("/result", post(bridge_result))
                .with_state(state.clone())
                .layer(cors);

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(|e| format!("Failed to bind local verification bridge: {e}"))?;
            let port = listener
                .local_addr()
                .map_err(|e| format!("Failed to inspect bridge port: {e}"))?
                .port();

            let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
            tokio::spawn(async move {
                let server = axum::serve(listener, router).with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                });
                let _ = server.await;
            });

            let r18_cookie_js = match provider.r18_cookie_header() {
                Some(cookie_kv) => format!(
                    "try {{ document.cookie = {cookie_kv:?} + '; path=/; max-age=86400; SameSite=Lax'; }} catch (_) {{}}"
                ),
                None => String::new(),
            };

            let bridge_base = format!("http://127.0.0.1:{port}");
            let init_script = format!(
                r#"(function() {{
  if (window.__kyaruWebnovelBridgeStarted) return;
  window.__kyaruWebnovelBridgeStarted = true;
  const ORIGIN = {expected_origin:?};
  const BRIDGE = {bridge_base:?};
  const TOKEN = {token:?};
  if (window.location.origin !== ORIGIN) return;
  {r18_cookie_js}

  function isChallengePage() {{
    const t = (document.title || '').toLowerCase();
    if (t.includes('just a moment') || t.includes('attention required')) return true;
    if (document.querySelector('#challenge-running, #cf-please-wait, .cf-turnstile, iframe[src*="challenges.cloudflare.com"]')) return true;
    return false;
  }}

  async function postReady() {{
    try {{
      await fetch(BRIDGE + '/ready', {{
        method: 'POST',
        headers: {{ 'x-kyaru-bridge-token': TOKEN }},
      }});
    }} catch (_) {{}}
  }}

  async function pollLoop() {{
    while (true) {{
      if (isChallengePage()) {{
        await new Promise((r) => setTimeout(r, 600));
        continue;
      }}
      await postReady();
      try {{
        const res = await fetch(BRIDGE + '/next', {{
          method: 'GET',
          headers: {{ 'x-kyaru-bridge-token': TOKEN }},
        }});
        if (!res.ok) {{
          await new Promise((r) => setTimeout(r, 500));
          continue;
        }}
        const job = await res.json();
        if (!job || !job.id || !job.url) {{
          await new Promise((r) => setTimeout(r, 250));
          continue;
        }}
        if (!job.url.startsWith(ORIGIN + '/')) {{
          await fetch(BRIDGE + '/result', {{
            method: 'POST',
            headers: {{ 'Content-Type': 'application/json', 'x-kyaru-bridge-token': TOKEN }},
            body: JSON.stringify({{ id: job.id, ok: false, status: 403, error: 'Cross-origin fetch blocked' }}),
          }});
          continue;
        }}
        try {{
          const pageRes = await fetch(job.url, {{ credentials: 'include' }});
          const html = await pageRes.text();
          await fetch(BRIDGE + '/result', {{
            method: 'POST',
            headers: {{ 'Content-Type': 'application/json', 'x-kyaru-bridge-token': TOKEN }},
            body: JSON.stringify({{ id: job.id, ok: pageRes.ok, status: pageRes.status, html }}),
          }});
        }} catch (err) {{
          await fetch(BRIDGE + '/result', {{
            method: 'POST',
            headers: {{ 'Content-Type': 'application/json', 'x-kyaru-bridge-token': TOKEN }},
            body: JSON.stringify({{ id: job.id, ok: false, status: 0, error: String(err) }}),
          }});
        }}
      }} catch (_) {{
        await new Promise((r) => setTimeout(r, 500));
      }}
    }}
  }}

  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', () => {{ void pollLoop(); }});
  }} else {{
    void pollLoop();
  }}
}})();"#,
            );

            let label = format!("kyaru-wn-{}", &Uuid::new_v4().simple().to_string()[..10]);
            let window = tauri::WebviewWindowBuilder::new(
                app_handle,
                &label,
                tauri::WebviewUrl::External(parsed_url),
            )
            // Hyprland-safe title: starts with "Kyaru", never "Library" or "dialog".
            .title("Kyaru — Site Verification")
            .inner_size(960.0, 720.0)
            .resizable(true)
            .initialization_script(&init_script)
            .on_navigation(|nav_url| {
                nav_url
                    .host_str()
                    .map(is_allowed_webview_host)
                    .unwrap_or(false)
            })
            .build()
            .map_err(|e| format!("Could not open site verification window: {e}"))?;

            let closed = Arc::new(AtomicBool::new(false));
            let closed_for_event = Arc::clone(&closed);
            window.on_window_event(move |event| {
                if matches!(event, tauri::WindowEvent::Destroyed | tauri::WindowEvent::CloseRequested { .. }) {
                    closed_for_event.store(true, Ordering::SeqCst);
                }
            });

            let session = Self {
                state,
                window,
                shutdown_tx: Some(shutdown_tx),
                closed,
            };

            // Wait for Cloudflare challenge to clear (user interaction if Turnstile appears)
            let deadline = tokio::time::Instant::now() + VERIFICATION_TIMEOUT;
            while !session.state.ready.load(Ordering::SeqCst) {
                if cancel.load(Ordering::SeqCst) {
                    return Err("Download cancelled.".to_string());
                }
                if session.closed.load(Ordering::SeqCst) {
                    return Err(
                        "Site verification window was closed before verification completed."
                            .to_string(),
                    );
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(
                        "Timed out waiting for site verification to complete. Please try again."
                            .to_string(),
                    );
                }
                let _ = tokio::time::timeout(
                    Duration::from_millis(350),
                    session.state.ready_notify.notified(),
                )
                .await;
            }

            Ok(session)
        }

        pub async fn fetch_text(
            &self,
            url: &str,
            cancel: &Arc<AtomicBool>,
        ) -> Result<String, String> {
            if !url.starts_with(&format!("{}/", self.state.expected_origin)) {
                return Err(format!(
                    "Verification session cannot fetch cross-origin URL: {url}"
                ));
            }
            if self.closed.load(Ordering::SeqCst) {
                return Err("Site verification window was closed.".to_string());
            }

            let job_id = Uuid::new_v4().simple().to_string();
            let (tx, mut rx) = oneshot::channel::<Result<String, String>>();
            {
                let mut pending = self
                    .state
                    .pending
                    .lock()
                    .map_err(|_| "Verification bridge lock poisoned".to_string())?;
                pending.insert(job_id.clone(), tx);
            }
            {
                let mut q = self
                    .state
                    .queue
                    .lock()
                    .map_err(|_| "Verification bridge queue lock poisoned".to_string())?;
                q.push_back((job_id.clone(), url.to_string()));
            }

            let deadline = tokio::time::Instant::now() + SINGLE_FETCH_TIMEOUT;
            loop {
                if cancel.load(Ordering::SeqCst) {
                    if let Ok(mut pending) = self.state.pending.lock() {
                        pending.remove(&job_id);
                    }
                    return Err("Download cancelled.".to_string());
                }
                if self.closed.load(Ordering::SeqCst) {
                    return Err("Site verification window was closed.".to_string());
                }
                match tokio::time::timeout(Duration::from_millis(250), &mut rx).await {
                    Ok(Ok(res)) => return res,
                    Ok(Err(_)) => {
                        return Err("Site verification bridge dropped the request.".to_string())
                    }
                    Err(_) => {
                        if tokio::time::Instant::now() >= deadline {
                            if let Ok(mut pending) = self.state.pending.lock() {
                                pending.remove(&job_id);
                            }
                            return Err(format!("Timed out fetching {url} via verification window."));
                        }
                    }
                }
            }
        }
    }

    impl Drop for WebviewFetchSession {
        fn drop(&mut self) {
            if let Some(tx) = self.shutdown_tx.take() {
                let _ = tx.send(());
            }
            let _ = self.window.close();
        }
    }
}

#[cfg(desktop)]
pub use desktop_impl::WebviewFetchSession;

#[cfg(not(desktop))]
pub struct WebviewFetchSession;

#[cfg(not(desktop))]
impl WebviewFetchSession {
    pub async fn open(
        _provider: WebnovelProvider,
        _start_url: &str,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<Self, String> {
        Err(
            "This site requires interactive browser verification, which is only available in the Kyaru desktop app."
                .to_string(),
        )
    }

    pub async fn fetch_text(
        &self,
        _url: &str,
        _cancel: &Arc<AtomicBool>,
    ) -> Result<String, String> {
        Err("Interactive browser verification is unavailable on this platform.".to_string())
    }
}
