use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::db::error::DbError;
use crate::db::DbHandle;
use crate::dictionary::{
    lookup_dictionary_terms, DictionaryConfig, DictionaryLookupResponse,
};

use super::config::{ConnectDictLookupRequestEvent, ConnectDictLookupResponseInput};

pub const EMBEDDED_LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

type EmbeddedDispatchHook =
    Arc<dyn Fn(ConnectDictLookupRequestEvent) + Send + Sync>;
type PendingLookupMap =
    HashMap<String, oneshot::Sender<Result<DictionaryLookupResponse, String>>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectDictionaryLookupWireReq {
    pub text: String,
    #[serde(default)]
    pub scan_length: Option<usize>,
}

/// Host-side Hachidori dictionary bridge supporting BOTH:
/// 1. Relay mode (`127.0.0.1:19633` queried directly in Rust)
/// 2. Embedded Wasm mode (dispatches `kyaru://connect-dict-lookup-req` to the mounted Host
///    WebView runtime and awaits `respond_connect_dictionary_lookup_cmd` with a 5s timeout).
#[derive(Clone, Default)]
pub struct DictionaryBridge {
    pending: Arc<Mutex<PendingLookupMap>>,
    app_handle: Arc<Mutex<Option<tauri::AppHandle>>>,
    test_dispatch_hook: Arc<Mutex<Option<EmbeddedDispatchHook>>>,
}

impl DictionaryBridge {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_app_handle(&self, handle: tauri::AppHandle) {
        if let Ok(mut g) = self.app_handle.lock() {
            *g = Some(handle);
        }
    }

    /// Registers a custom dispatch hook for Embedded Wasm RPC (used in unit/integration tests
    /// without a live Tauri WebView).
    pub fn set_embedded_dispatch_hook(&self, hook: EmbeddedDispatchHook) {
        if let Ok(mut g) = self.test_dispatch_hook.lock() {
            *g = Some(hook);
        }
    }

    pub fn respond(&self, input: ConnectDictLookupResponseInput) -> Result<(), DbError> {
        let sender = self
            .pending
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&input.request_id));
        let Some(tx) = sender else {
            return Ok(());
        };
        let result = if let Some(resp) = input.response {
            Ok(resp)
        } else {
            Err(input
                .error
                .unwrap_or_else(|| "Embedded dictionary lookup failed".to_string()))
        };
        let _ = tx.send(result);
        Ok(())
    }

    pub async fn handle_host_lookup(
        &self,
        db: &DbHandle,
        req: ConnectDictionaryLookupWireReq,
    ) -> Result<DictionaryLookupResponse, DbError> {
        let trimmed = req.text.trim();
        if trimmed.is_empty() {
            return Ok(DictionaryLookupResponse {
                query: String::new(),
                matched_length: 0,
                entries: Vec::new(),
            });
        }

        let cfg = db.read(DictionaryConfig::load).await?;
        let scan_length = req.scan_length.unwrap_or(cfg.scan_length).clamp(4, 64);

        if cfg.mode == "embedded" {
            let has_hook = self
                .test_dispatch_hook
                .lock()
                .ok()
                .and_then(|g| g.clone());
            let has_app = self.app_handle.lock().ok().and_then(|g| g.clone());

            if has_hook.is_some() || has_app.is_some() {
                return self
                    .dispatch_embedded_lookup(trimmed.to_string(), scan_length, has_hook, has_app)
                    .await;
            }
            // Fall through to relay endpoint if headless web_server without mounted WebView.
        }

        lookup_dictionary_terms(&cfg.endpoint, trimmed, scan_length).await
    }

    async fn dispatch_embedded_lookup(
        &self,
        text: String,
        scan_length: usize,
        hook: Option<EmbeddedDispatchHook>,
        app: Option<tauri::AppHandle>,
    ) -> Result<DictionaryLookupResponse, DbError> {
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(request_id.clone(), tx);
        }

        let event = ConnectDictLookupRequestEvent {
            request_id: request_id.clone(),
            text,
            scan_length,
        };

        if let Some(cb) = hook {
            cb(event);
        } else if let Some(handle) = app {
            use tauri::Emitter;
            if let Err(e) = handle.emit("kyaru://connect-dict-lookup-req", &event) {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&request_id);
                }
                return Err(DbError::Validation(format!(
                    "Failed dispatching embedded dictionary lookup: {e}"
                )));
            }
        }

        match tokio::time::timeout(EMBEDDED_LOOKUP_TIMEOUT, rx).await {
            Ok(Ok(Ok(resp))) => Ok(resp),
            Ok(Ok(Err(err_msg))) => Err(DbError::Validation(err_msg)),
            Ok(Err(_)) => Err(DbError::Validation(
                "Host embedded dictionary responder channel closed".into(),
            )),
            Err(_) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&request_id);
                }
                Err(DbError::Validation(
                    "Host embedded dictionary lookup timed out after 5s".into(),
                ))
            }
        }
    }
}
