use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use futures_util::StreamExt;
use serde_json::json;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::process::Command;

use crate::covers::CoverStore;
use crate::db::library::{create_work, get_unit_by_uid, upsert_unit};
use crate::db::models::{
    CreateWorkInput, MediaCategory, TrackingStatus, UnitKind, UpsertUnitInput, WorkStatus,
};
use crate::db::{DbHandle, DbPriority};
use crate::dictionary::{
    DictionaryConfig, DictionaryDefinitionGroup, DictionaryEntry, DictionaryLookupRequest,
    DictionaryLookupResponse,
};
use crate::media_assets::{
    bind_unit_local_path_conn, parse_unit_progress, save_unit_reader_progress_conn,
    HoshiEpubBookmark, HoshiEpubProgress, HoshiHighlight, HoshiHighlightColor, MangaReaderProgress,
    MediaAssetStore, SaveUnitReaderProgressInput, UnitReaderProgress,
};
use crate::media_stream_server::LocalMediaStreamServer;
use crate::sync::orchestrator::{SyncConfigUpdate, SyncMediaPolicy, SyncTransportKind};
use crate::sync::SyncController;
use crate::telemetry::queries::{log_manual_session, ManualSessionInput};
use crate::telemetry::runtime::{ReadingEventInput, TelemetryRuntime};
use crate::telemetry::time::DatePrecision;
use crate::torrent::TorrentController;

use super::config::{
    ConnectAddressCandidate, ConnectApprovePairingInput, ConnectConfigUpdate,
    ConnectDictLookupResponseInput, ConnectDictionaryMode, ConnectPairRequestInput,
    ConnectPairRequestStatus, ConnectPairingUriInput, ConnectRole, ConnectRouteTier,
    ConnectVideoQuality,
};
use super::media_host::{
    build_ffmpeg_stream_args, ActiveTranscodeRegistry, ChildStdoutStream, VideoStreamMode,
};
use super::pairing::{
    compute_pairing_hmac, generate_nonce, is_direct_lan_request, parse_pairing_uri,
    PairPinWireReq, PairPollWireReq, PairPollWireResp, PairRequestWireReq, PairRequestWireResp,
};
use super::routes::{classify_ip_tier, normalize_ip, RouteRacer};
use super::tls::{build_pinned_http_client, build_server_config, build_tofu_http_client};
use super::ConnectController;

struct TestNode {
    _dir: TempDir,
    db: DbHandle,
    media_assets: MediaAssetStore,
    telemetry: TelemetryRuntime,
    sync: SyncController,
    connect: ConnectController,
    torrents: TorrentController,
}

impl TestNode {
    fn new(name: &str) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_path_buf();
        let db = DbHandle::open(root.join("kyaru.db")).expect("open db");
        let covers = CoverStore::new(root.join("covers")).expect("covers");
        let media_assets = MediaAssetStore::new(root.join("media")).expect("media");
        let telemetry = TelemetryRuntime::new(db.clone());
        let sync = SyncController::new(root.clone(), db.clone(), covers.clone(), telemetry.clone())
            .with_media_assets(media_assets.clone());
        let connect = ConnectController::new(
            root.clone(),
            db.clone(),
            covers,
            media_assets.clone(),
            telemetry.clone(),
            sync.clone(),
        );
        connect.enable_test_loopback_mode();
        let torrents = TorrentController::new(root.join("torrents"), db.clone(), media_assets.clone());
        // Give each node a distinct friendly name
        let mut st = super::config::load_connect_state(&root);
        st.config.device_name = name.to_string();
        let _ = super::config::save_connect_state(&root, &st);
        let connect = ConnectController::new(
            root.clone(),
            db.clone(),
            CoverStore::new(root.join("covers")).unwrap(),
            media_assets.clone(),
            telemetry.clone(),
            sync.clone(),
        );
        connect.enable_test_loopback_mode();
        Self {
            _dir: dir,
            db,
            media_assets,
            telemetry,
            sync,
            connect,
            torrents,
        }
    }

    async fn start_as_host(&self) -> String {
        self.connect
            .update_config(ConnectConfigUpdate {
                role: Some(ConnectRole::Host),
                ..Default::default()
            })
            .await
            .expect("enable host role");
        self.connect
            .host_loopback_url()
            .expect("host loopback url bound")
    }
}

fn ebml_vint_size(len: usize) -> Vec<u8> {
    assert!(len < 0x7f);
    vec![0x80 | (len as u8)]
}

fn ebml_elem(id: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(id.len() + 1 + body.len());
    out.extend_from_slice(id);
    out.extend_from_slice(&ebml_vint_size(body.len()));
    out.extend_from_slice(body);
    out
}

fn ebml_elem_unknown(id: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(id);
    out.push(0x01);
    out.extend_from_slice(&[0xff; 7]);
    out.extend_from_slice(body);
    out
}

fn build_synthetic_ja_mkv(text: &str) -> Vec<u8> {
    let mut ebml_body = Vec::new();
    ebml_body.extend_from_slice(&ebml_elem(&[0x42, 0x82], b"matroska"));
    ebml_body.extend_from_slice(&ebml_elem(&[0x42, 0x87], &[4]));
    ebml_body.extend_from_slice(&ebml_elem(&[0x42, 0x85], &[2]));
    let header = ebml_elem(&[0x1a, 0x45, 0xdf, 0xa3], &ebml_body);

    let mut info_body = Vec::new();
    info_body.extend_from_slice(&ebml_elem(&[0x2a, 0xd7, 0xb1], &1_000_000u32.to_be_bytes()));
    info_body.extend_from_slice(&ebml_elem(&[0x4d, 0x80], b"kyaru-connect-test"));
    info_body.extend_from_slice(&ebml_elem(&[0x57, 0x41], b"kyaru-connect-test"));
    let info = ebml_elem(&[0x15, 0x49, 0xa9, 0x66], &info_body);

    let mut te_body = Vec::new();
    te_body.extend_from_slice(&ebml_elem(&[0xd7], &[1]));
    te_body.extend_from_slice(&ebml_elem(&[0x73, 0xc5], &[1]));
    te_body.extend_from_slice(&ebml_elem(&[0x83], &[0x11]));
    te_body.extend_from_slice(&ebml_elem(&[0x86], b"S_TEXT/UTF8"));
    te_body.extend_from_slice(&ebml_elem(&[0x22, 0xb5, 0x9c], b"jpn"));
    te_body.extend_from_slice(&ebml_elem(&[0x53, 0x6e], b"Japanese"));
    let tracks = ebml_elem(&[0x16, 0x54, 0xae, 0x6b], &ebml_elem(&[0xae], &te_body));

    let mut block = Vec::new();
    block.push(0x81);
    block.extend_from_slice(&500i16.to_be_bytes());
    block.push(0x00);
    block.extend_from_slice(text.as_bytes());

    let mut bg_body = Vec::new();
    bg_body.extend_from_slice(&ebml_elem(&[0xa1], &block));
    bg_body.extend_from_slice(&ebml_elem(&[0x9b], &2500u16.to_be_bytes()));
    let block_group = ebml_elem(&[0xa0], &bg_body);

    let mut cluster_body = Vec::new();
    cluster_body.extend_from_slice(&ebml_elem(&[0xe7], &1000u16.to_be_bytes()));
    cluster_body.extend_from_slice(&block_group);
    let cluster = ebml_elem(&[0x1f, 0x43, 0xb6, 0x75], &cluster_body);

    let mut seg_body = Vec::new();
    seg_body.extend_from_slice(&info);
    seg_body.extend_from_slice(&tracks);
    seg_body.extend_from_slice(&cluster);
    let segment = ebml_elem_unknown(&[0x18, 0x53, 0x80, 0x67], &seg_body);

    let mut out = Vec::new();
    out.extend_from_slice(&header);
    out.extend_from_slice(&segment);
    out
}

// =========================================================================
// Test 1: ECDSA P-256 TLS Handshake, Cert Pinning & Mismatch Rejection
// =========================================================================

#[tokio::test]
async fn tls_handshake_and_fingerprint_pinning_rejects_mismatch_and_detects_cert_change() {
    let host = TestNode::new("Desktop Host");
    let client = TestNode::new("Android Phone");
    let host_url = host.start_as_host().await;
    let host_fp = host.connect.host_identity().cert_sha256_hex;

    // 1. Pinned client with exact SHA-256 fingerprint succeeds over TLS.
    let good_client = build_pinned_http_client(&host_fp, Duration::from_secs(5)).unwrap();
    let ping_resp = good_client
        .get(format!("{host_url}/connect/v1/ping"))
        .send()
        .await
        .expect("pinned ping must succeed");
    assert_eq!(ping_resp.status(), StatusCode::OK);

    // 2. Pinned client with mismatched fingerprint MUST reject the TLS handshake.
    let wrong_fp = "0".repeat(64);
    let bad_client = build_pinned_http_client(&wrong_fp, Duration::from_secs(5)).unwrap();
    let err = bad_client
        .get(format!("{host_url}/connect/v1/ping"))
        .send()
        .await
        .expect_err("wrong fingerprint must fail TLS handshake");
    assert!(
        err.is_connect() || err.is_request() || err.to_string().contains("certificate"),
        "expected TLS rejection error, got: {err}"
    );

    // 3. Pair client, then regenerate Host cert -> old pin fails & re-pairing flags cert_changed=true!
    let ticket = host.connect.create_pairing_ticket().await.unwrap();
    let paired = client
        .connect
        .pair_with_uri(ConnectPairingUriInput {
            pairing_uri: ticket.pairing_uri,
        })
        .await
        .unwrap();
    assert_eq!(paired.cert_fingerprint, host_fp);

    let status_after_regen = host.connect.regenerate_host_cert().await.unwrap();
    let new_host_url = host.connect.host_loopback_url().unwrap();
    assert_ne!(status_after_regen.host_cert_fingerprint, host_fp);

    // Old pinned client fails against regenerated cert.
    assert!(good_client
        .get(format!("{new_host_url}/connect/v1/ping"))
        .send()
        .await
        .is_err());

    // Requesting pairing again detects certificate change!
    let req_res = client
        .connect
        .request_pairing(ConnectPairRequestInput {
            host_url: new_host_url,
        })
        .await
        .unwrap();
    assert!(
        req_res.cert_changed,
        "client must detect regenerated Host certificate"
    );
    assert_eq!(
        req_res.cert_fingerprint,
        status_after_regen.host_cert_fingerprint
    );

    host.connect.shutdown().await;
}

// =========================================================================
// Test 2: All 3 Pairing Flows Over Live HTTPS + Instant Revocation
// =========================================================================

#[tokio::test]
async fn all_three_pairing_flows_and_revocation_over_live_https() {
    let host = TestNode::new("Desktop Host");
    let client_qr = TestNode::new("QR Tablet");
    let client_lan = TestNode::new("LAN Laptop");
    let host_url = host.start_as_host().await;

    // --- Flow 1: 5-minute single-use QR ticket (`kyaru://pair`) ---
    let ticket = host.connect.create_pairing_ticket().await.unwrap();
    assert!(ticket.pairing_uri.starts_with("kyaru://pair?"));
    let parsed = parse_pairing_uri(&ticket.pairing_uri).unwrap();
    assert_eq!(parsed.host_id, ticket.host_id);
    assert_eq!(parsed.cert_fingerprint, ticket.cert_fingerprint);

    let paired_qr = client_qr
        .connect
        .pair_with_uri(ConnectPairingUriInput {
            pairing_uri: ticket.pairing_uri.clone(),
        })
        .await
        .expect("QR pairing must succeed");
    assert_eq!(paired_qr.host_id, ticket.host_id);

    // Single-use replay rejection: reusing the same QR URI fails.
    let replay_err = client_lan
        .connect
        .pair_with_uri(ConnectPairingUriInput {
            pairing_uri: ticket.pairing_uri.clone(),
        })
        .await
        .expect_err("QR ticket must be single-use");
    assert!(replay_err.to_string().contains("rejected"));

    // --- Flow 2: Direct LAN Allow (loopback, no proxy headers) ---
    let lan_req = client_lan
        .connect
        .request_pairing(ConnectPairRequestInput {
            host_url: host_url.clone(),
        })
        .await
        .unwrap();
    assert!(!lan_req.requires_pin);
    assert_eq!(lan_req.status, ConnectPairRequestStatus::Pending);

    // Host approves LAN request
    let approved = host
        .connect
        .respond_pairing_request(ConnectApprovePairingInput {
            request_id: lan_req.request_id.clone(),
            approve: true,
        })
        .await
        .unwrap();
    assert_eq!(approved.status, ConnectPairRequestStatus::Approved);

    // Client polls and receives Completed + paired host
    let polled = client_lan
        .connect
        .poll_pairing(&host_url, &lan_req.request_id)
        .await
        .unwrap();
    assert_eq!(polled.status, ConnectPairRequestStatus::Completed);
    assert!(polled.host.is_some());

    // --- Flow 3: Non-LAN (Proxied / Tailscale) 6-Digit PIN HMAC-SHA256 + 5-Attempt Cap + Replay Rejection ---
    let (tofu_client, captured_fp) = build_tofu_http_client(Duration::from_secs(5)).unwrap();
    let req_body = serde_json::to_vec(&PairRequestWireReq {
        client_device_id: "remote-phone-1".to_string(),
        client_device_name: "Remote Phone".to_string(),
        client_platform: "android".to_string(),
    })
    .unwrap();
    // Sending X-Forwarded-For simulates reverse-proxy / non-LAN request (BUG-4390 mitigation)
    let raw_req_resp = tofu_client
        .post(format!("{host_url}/connect/v1/pair/request"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header("X-Forwarded-For", "203.0.113.42")
        .body(req_body)
        .send()
        .await
        .unwrap();
    assert_eq!(raw_req_resp.status(), StatusCode::OK);
    let wire_req: PairRequestWireResp =
        serde_json::from_slice(&raw_req_resp.bytes().await.unwrap()).unwrap();
    assert!(!wire_req.is_lan, "proxied request must not be treated as LAN");
    assert!(wire_req.requires_pin);

    let fp = captured_fp.lock().unwrap().clone().unwrap();
    let pinned_remote = build_pinned_http_client(&fp, Duration::from_secs(5)).unwrap();

    // Host approves -> generates 6-digit PIN and moves to PinRequired
    let pin_pending = host
        .connect
        .respond_pairing_request(ConnectApprovePairingInput {
            request_id: wire_req.request_id.clone(),
            approve: true,
        })
        .await
        .unwrap();
    assert_eq!(pin_pending.status, ConnectPairRequestStatus::PinRequired);
    let valid_pin = pin_pending.pin_code.clone().expect("6-digit pin issued");
    assert_eq!(valid_pin.len(), 6);

    // Poll to fetch hostNonce
    let poll_resp = pinned_remote
        .post(format!("{host_url}/connect/v1/pair/poll"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(
            serde_json::to_vec(&PairPollWireReq {
                request_id: wire_req.request_id.clone(),
                client_device_id: "remote-phone-1".to_string(),
            })
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    let poll_wire: PairPollWireResp =
        serde_json::from_slice(&poll_resp.bytes().await.unwrap()).unwrap();
    assert_eq!(poll_wire.status, ConnectPairRequestStatus::PinRequired);
    let host_nonce = poll_wire.host_nonce.expect("host nonce present");

    // Exhaust 5 wrong PIN attempts -> request expires!
    for attempt in 0..5 {
        let cn = format!("nonce-wrong-{attempt:04}");
        let bad_proof = compute_pairing_hmac(b"000000", &cn, &host_nonce);
        let resp = pinned_remote
            .post(format!("{host_url}/connect/v1/pair/pin"))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(
                serde_json::to_vec(&PairPinWireReq {
                    request_id: wire_req.request_id.clone(),
                    client_device_id: "remote-phone-1".to_string(),
                    client_nonce: cn,
                    proof: bad_proof,
                })
                .unwrap(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }
    // Even the correct PIN MUST now fail because max 5 attempts expired the session!
    let cn_after = generate_nonce().unwrap();
    let late_proof = compute_pairing_hmac(valid_pin.as_bytes(), &cn_after, &host_nonce);
    let expired_resp = pinned_remote
        .post(format!("{host_url}/connect/v1/pair/pin"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(
            serde_json::to_vec(&PairPinWireReq {
                request_id: wire_req.request_id.clone(),
                client_device_id: "remote-phone-1".to_string(),
                client_nonce: cn_after,
                proof: late_proof,
            })
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(expired_resp.status(), StatusCode::UNAUTHORIZED);

    // Now test a clean valid PIN flow + replay rejection
    let raw_req2 = pinned_remote
        .post(format!("{host_url}/connect/v1/pair/request"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header("X-Forwarded-For", "198.51.100.12")
        .body(
            serde_json::to_vec(&PairRequestWireReq {
                client_device_id: "remote-phone-2".to_string(),
                client_device_name: "Remote Phone 2".to_string(),
                client_platform: "android".to_string(),
            })
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    let wire_req2: PairRequestWireResp =
        serde_json::from_slice(&raw_req2.bytes().await.unwrap()).unwrap();
    let pin_pending2 = host
        .connect
        .respond_pairing_request(ConnectApprovePairingInput {
            request_id: wire_req2.request_id.clone(),
            approve: true,
        })
        .await
        .unwrap();
    let pin2 = pin_pending2.pin_code.unwrap();

    let poll2: PairPollWireResp = serde_json::from_slice(
        &pinned_remote
            .post(format!("{host_url}/connect/v1/pair/poll"))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(
                serde_json::to_vec(&PairPollWireReq {
                    request_id: wire_req2.request_id.clone(),
                    client_device_id: "remote-phone-2".to_string(),
                })
                .unwrap(),
            )
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap(),
    )
    .unwrap();
    let cn2 = generate_nonce().unwrap();
    let good_proof2 = compute_pairing_hmac(pin2.as_bytes(), &cn2, poll2.host_nonce.as_deref().unwrap());
    let pin_ok_body = serde_json::to_vec(&PairPinWireReq {
        request_id: wire_req2.request_id.clone(),
        client_device_id: "remote-phone-2".to_string(),
        client_nonce: cn2,
        proof: good_proof2,
    })
    .unwrap();
    let ok_resp = pinned_remote
        .post(format!("{host_url}/connect/v1/pair/pin"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(pin_ok_body.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);

    // Replaying the exact same PIN proof MUST be rejected!
    let replay_pin_resp = pinned_remote
        .post(format!("{host_url}/connect/v1/pair/pin"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(pin_ok_body)
        .send()
        .await
        .unwrap();
    assert_eq!(replay_pin_resp.status(), StatusCode::UNAUTHORIZED);

    // --- Instant per-peer token revocation ---
    // Before revoke: client_qr can sync / call authenticated endpoints.
    assert!(client_qr.connect.run_sync_now(None).await.is_ok());

    // Revoke client_qr on Host
    let qr_dev_id = client_qr.db.device_id().to_string();
    host.connect.revoke_client(&qr_dev_id).await.unwrap();

    // Immediately after revoke: client_qr fails with authorization rejected, while client_lan still succeeds!
    let revoked_err = client_qr
        .connect
        .run_sync_now(None)
        .await
        .expect_err("revoked client must be rejected immediately");
    assert!(
        revoked_err.to_string().contains("authorization") || revoked_err.to_string().contains("revoked"),
        "expected auth rejection, got: {revoked_err}"
    );
    assert!(
        client_lan.connect.run_sync_now(None).await.is_ok(),
        "unrevoked peer must keep working"
    );

    host.connect.shutdown().await;
}

// =========================================================================
// Test 3: Concurrent Route Racer (LAN > Overlay > Public, 300ms Grace, Fallback & IPv6 Norm)
// =========================================================================

#[tokio::test]
async fn route_racer_prefers_lan_within_grace_falls_back_and_normalizes_ipv6() {
    // Unit checks: IPv4-mapped IPv6 normalization & tier classification
    let mapped_lan = IpAddr::V6("::ffff:192.168.1.44".parse::<Ipv6Addr>().unwrap());
    assert_eq!(normalize_ip(mapped_lan), IpAddr::V4(Ipv4Addr::new(192, 168, 1, 44)));
    assert_eq!(classify_ip_tier(mapped_lan), Some(ConnectRouteTier::Lan));

    let mapped_ts = IpAddr::V6("::ffff:100.88.12.5".parse::<Ipv6Addr>().unwrap());
    assert_eq!(classify_ip_tier(mapped_ts), Some(ConnectRouteTier::Overlay));
    assert_eq!(
        classify_ip_tier(IpAddr::V6("fd7a:115c:a1e0::1234".parse().unwrap())),
        Some(ConnectRouteTier::Overlay)
    );
    assert_eq!(
        classify_ip_tier(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))),
        Some(ConnectRouteTier::Public)
    );

    // Direct LAN check rejects proxy headers and Tailscale overlay IPs
    let empty_hdrs = HeaderMap::new();
    assert!(is_direct_lan_request(mapped_lan, &empty_hdrs));
    assert!(!is_direct_lan_request(mapped_ts, &empty_hdrs));
    let mut proxy_hdrs = HeaderMap::new();
    proxy_hdrs.insert("x-forwarded-for", HeaderValue::from_static("1.2.3.4"));
    assert!(!is_direct_lan_request(mapped_lan, &proxy_hdrs));

    // Live TLS concurrent route racing with two servers sharing the same host identity:
    // Public responds in 0ms, LAN responds in 80ms (within 300ms priority grace) -> LAN MUST win!
    let identity = super::tls::generate_self_signed_identity(Some("host-race-1"), &[]).unwrap();
    let tls_cfg = build_server_config(&identity).unwrap();
    let host_id = identity.host_id.clone();

    async fn spawn_ping_tls_server(
        tls_cfg: Arc<rustls::ServerConfig>,
        host_id: String,
        delay: Duration,
    ) -> (String, tokio::sync::oneshot::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let acceptor = tokio_rustls::TlsAcceptor::from(tls_cfg);
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    res = listener.accept() => {
                        let Ok((stream, _)) = res else { break };
                        let acc = acceptor.clone();
                        let hid = host_id.clone();
                        tokio::spawn(async move {
                            let Ok(tls) = acc.accept(stream).await else { return };
                            let io = hyper_util::rt::TokioIo::new(tls);
                            let app = Router::new().route(
                                "/connect/v1/ping",
                                axum::routing::get(move || {
                                    let hid = hid.clone();
                                    async move {
                                        if !delay.is_zero() {
                                            tokio::time::sleep(delay).await;
                                        }
                                        Json(json!({ "ok": true, "hostId": hid }))
                                    }
                                }),
                            );
                            let svc = tower::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                                let app = app.clone();
                                async move {
                                    use tower::ServiceExt;
                                    app.oneshot(req.map(axum::body::Body::new)).await
                                }
                            });
                            let _ = hyper_util::server::conn::auto::Builder::new(
                                hyper_util::rt::TokioExecutor::new(),
                            )
                            .serve_connection(io, hyper_util::service::TowerToHyperService::new(svc))
                            .await;
                        });
                    }
                }
            }
        });
        (format!("https://127.0.0.1:{port}"), tx)
    }

    let (public_url, pub_stop) =
        spawn_ping_tls_server(tls_cfg.clone(), host_id.clone(), Duration::from_millis(0)).await;
    let (lan_url, lan_stop) =
        spawn_ping_tls_server(tls_cfg.clone(), host_id.clone(), Duration::from_millis(80)).await;

    let candidates = vec![
        ConnectAddressCandidate {
            url: public_url.clone(),
            tier: ConnectRouteTier::Public,
            label: "Public".into(),
        },
        ConnectAddressCandidate {
            url: lan_url.clone(),
            tier: ConnectRouteTier::Lan,
            label: "LAN".into(),
        },
    ];

    let racer = RouteRacer::new();
    let winner = racer
        .resolve_best_route(&host_id, &identity.cert_sha256_hex, &candidates)
        .await
        .expect("race must succeed");
    assert_eq!(winner.tier, ConnectRouteTier::Lan);
    assert_eq!(winner.url, lan_url);

    // Winner is cached
    assert_eq!(racer.cached_route(&host_id).unwrap().url, lan_url);

    // Drop LAN server + invalidate cache -> racer automatically falls back to Public!
    let _ = lan_stop.send(());
    tokio::time::sleep(Duration::from_millis(40)).await;
    racer.invalidate(&host_id);
    let fallback = racer
        .resolve_best_route(&host_id, &identity.cert_sha256_hex, &candidates)
        .await
        .expect("fallback to public must succeed");
    assert_eq!(fallback.tier, ConnectRouteTier::Public);
    assert_eq!(fallback.url, public_url);

    let _ = pub_stop.send(());
}

// =========================================================================
// Test 4: 3-Node Dual-Channel Sync Coexistence (Client <-> Host <-> Cloud)
// =========================================================================

#[tokio::test]
async fn three_node_dual_channel_sync_coexistence_and_no_infinite_loops() {
    let cloud_dir = tempfile::tempdir().unwrap();
    let host = TestNode::new("Desktop Host");
    let phone = TestNode::new("Phone Client");
    let tablet = TestNode::new("Cloud Tablet");

    // Configure Cloud Sync (LocalFolderTransport) on Host AND Tablet
    for node in [&host, &tablet] {
        node.sync
            .update_config(SyncConfigUpdate {
                enabled: true,
                transport_kind: SyncTransportKind::LocalFolder,
                profile_id: "main".into(),
                local_folder_path: cloud_dir.path().to_string_lossy().to_string(),
                sync_covers: true,
                sync_media_policy: SyncMediaPolicy::AutoAll,
                sync_preferences: true,
                sync_media_servers: false,
                sync_jimaku: false,
                auto_sync_interval_minutes: 0,
            })
            .await
            .unwrap();
    }

    // Start Host Connect server and pair Phone via QR ticket with AutoAll media policy
    let _host_url = host.start_as_host().await;
    let ticket = host.connect.create_pairing_ticket().await.unwrap();
    let paired = phone
        .connect
        .pair_with_uri(ConnectPairingUriInput {
            pairing_uri: ticket.pairing_uri,
        })
        .await
        .unwrap();
    phone
        .connect
        .update_config(ConnectConfigUpdate {
            media_policy: Some(SyncMediaPolicy::AutoAll),
            ..Default::default()
        })
        .await
        .unwrap();

    // 1. Phone creates an EPUB book with a Hoshi highlight + reading event + managed EPUB file
    let epub_bytes = b"PK\x03\x04dummy-epub-content-for-connect-sync-test".to_vec();
    let (epub_uri, epub_sha, _, _) = phone
        .media_assets
        .store_uploaded_bytes("novel1.epub", &epub_bytes)
        .unwrap();
    let epub_uri_c = epub_uri.clone();
    let epub_sha_c = epub_sha.clone();
    let (phone_work_uid, phone_unit_uid) = phone
        .db
        .write(DbPriority::High, move |conn| {
            let w = create_work(
                conn,
                "phone",
                CreateWorkInput {
                    title: "Phone Novel".into(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Light Novel".into(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "ja".into(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 100_000,
                    unit_count_target: 1,
                    extra_data: Default::default(),
                    tag_uids: Vec::new(),
                },
            )?;
            let u = upsert_unit(
                conn,
                "phone",
                UpsertUnitInput {
                    uid: None,
                    work_uid: w.work.uid.clone(),
                    unit_kind: UnitKind::Volume,
                    sort_index: 0,
                    number_label: "Vol. 1".into(),
                    title: "Volume 1".into(),
                    character_count: 50_000,
                    page_count: 0,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;
            conn.execute(
                "UPDATE units SET media_asset_uri = ?1, media_asset_sha256 = ?2 WHERE uid = ?3",
                rusqlite::params![epub_uri_c, epub_sha_c, u.uid],
            )?;
            let progress = UnitReaderProgress {
                active_surface: Some("epub".into()),
                percent_complete: 42.5,
                epub: Some(HoshiEpubProgress {
                    bookmark: Some(HoshiEpubBookmark {
                        chapter_index: 3,
                        progress: 0.425,
                        character_count: 21_250,
                    }),
                    highlights: vec![HoshiHighlight {
                        id: "hl-phone-1".into(),
                        character: 1200,
                        offset: 0,
                        text: "静かな夜だった。".into(),
                        text_furigana: None,
                        note: Some("nice phrasing".into()),
                        color: HoshiHighlightColor::Yellow,
                        created_at: 1_750_000_000_000,
                    }],
                    ..Default::default()
                }),
                updated_at: 1_750_000_000_000,
                last_opened_at: Some(1_750_000_000_000),
                ..Default::default()
            };
            save_unit_reader_progress_conn(
                conn,
                "phone",
                SaveUnitReaderProgressInput {
                    unit_uid: u.uid.clone(),
                    progress,
                    mark_opened: true,
                    auto_set_ongoing: true,
                },
            )?;
            Ok((w.work.uid, u.uid))
        })
        .await
        .unwrap();

    phone
        .telemetry
        .ingest_reading_events(vec![ReadingEventInput {
            event_uid: Some("ev-phone-1".into()),
            work_uid: Some(phone_work_uid.clone()),
            unit_uid: Some(phone_unit_uid.clone()),
            title: None,
            variant: None,
            unit_number_label: None,
            category: Some(MediaCategory::Reading),
            subcategory: None,
            source: Some("kyaru:epub".into()),
            raw_text: "静かな夜だった。".into(),
            pages_delta: 0,
            media_position_ms: None,
            timestamp_ms: Some(1_750_000_001_000),
            revision: 1,
            external_line_id: None,
            anki_note_id: None,
            dedupe_consecutive: Some(false),
        }])
        .await
        .unwrap();

    // 2. Host creates a Manga work + CBZ + .mokuro sidecar AND Watch progress
    let cbz_bytes = b"PK\x03\x04dummy-manga-cbz-bytes".to_vec();
    let mokuro_bytes = br#"{"version":"0.2.0","title":"Host Manga","volume":"1","pages":[]}"#.to_vec();
    let (cbz_uri, cbz_sha, _, _) = host
        .media_assets
        .store_uploaded_bytes("vol1.cbz", &cbz_bytes)
        .unwrap();
    let (mokuro_uri, mokuro_sha, _, _) = host
        .media_assets
        .store_uploaded_bytes("vol1.mokuro", &mokuro_bytes)
        .unwrap();
    let cbz_uri_c = cbz_uri.clone();
    let cbz_sha_c = cbz_sha.clone();
    let mokuro_uri_c = mokuro_uri.clone();
    let host_manga_unit_uid = host
        .db
        .write(DbPriority::High, move |conn| {
            let w = create_work(
                conn,
                "host",
                CreateWorkInput {
                    title: "Host Manga".into(),
                    variant: String::new(),
                    category: MediaCategory::Reading,
                    subcategory: "Manga".into(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "ja".into(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 1,
                    extra_data: Default::default(),
                    tag_uids: Vec::new(),
                },
            )?;
            let u = upsert_unit(
                conn,
                "host",
                UpsertUnitInput {
                    uid: None,
                    work_uid: w.work.uid,
                    unit_kind: UnitKind::Volume,
                    sort_index: 0,
                    number_label: "Vol. 1".into(),
                    title: "Manga Vol 1".into(),
                    character_count: 0,
                    page_count: 180,
                    duration_seconds: 0,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;
            conn.execute(
                "UPDATE units SET media_asset_uri = ?1, media_asset_sha256 = ?2 WHERE uid = ?3",
                rusqlite::params![cbz_uri_c, cbz_sha_c, u.uid],
            )?;
            let progress = UnitReaderProgress {
                active_surface: Some("manga".into()),
                percent_complete: 50.0,
                manga: Some(MangaReaderProgress {
                    current_page: 90,
                    total_pages: 180,
                    page_mode: None,
                    reading_direction: None,
                    zoom_mode: None,
                    first_page_single: None,
                    mokuro_visible: Some(true),
                    mokuro_display_mode: None,
                    mokuro_font_scale: None,
                    reader_theme: None,
                    mokuro_asset_uri: Some(mokuro_uri_c),
                }),
                updated_at: 1_750_000_002_000,
                last_opened_at: Some(1_750_000_002_000),
                ..Default::default()
            };
            let progress_json = serde_json::to_string(&progress).unwrap();
            conn.execute(
                "UPDATE units SET reader_progress_json = ?1, updated_at = ?2 WHERE uid = ?3",
                rusqlite::params![progress_json, 1_750_000_002_000i64, u.uid],
            )?;
            Ok(u.uid)
        })
        .await
        .unwrap();

    // 3. Tablet creates a third work + session on Cloud
    let tablet_work_uid = tablet
        .db
        .write(DbPriority::High, move |conn| {
            let w = create_work(
                conn,
                "tablet",
                CreateWorkInput {
                    title: "Cloud Anime".into(),
                    variant: String::new(),
                    category: MediaCategory::Watching,
                    subcategory: "Anime".into(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "ja".into(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 12,
                    extra_data: Default::default(),
                    tag_uids: Vec::new(),
                },
            )?;
            log_manual_session(
                conn,
                "tablet",
                ManualSessionInput {
                    work_uid: w.work.uid.clone(),
                    unit_uid: None,
                    category: Some(MediaCategory::Watching),
                    date: "2026-12-20".into(),
                    date_precision: DatePrecision::Day,
                    duration_minutes: 24.0,
                    characters_read: 0,
                    pages_read: 0,
                    cards_mined: 0,
                    notes: "ep 1".into(),
                },
            )?;
            Ok(w.work.uid)
        })
        .await
        .unwrap();
    tablet.sync.run_sync().await.unwrap();

    // 4. Phone syncs with Host via Connect
    let r1 = phone.connect.run_sync_now(Some("initial".into())).await.unwrap();
    assert!(r1.pushed_generation.is_some());

    // Isolated baseline file exists on Phone
    let peer_state_file =
        super::config::peer_sync_state_path(phone._dir.path(), &paired.host_id);
    assert!(peer_state_file.is_file(), "isolated connect/sync_state_<hostId>.json must exist");

    // Verify Host received Phone's EPUB + highlight + reading event
    let host_unit = host
        .db
        .read({
            let uid = phone_unit_uid.clone();
            move |conn| get_unit_by_uid(conn, &uid)
        })
        .await
        .unwrap();
    let host_prog = parse_unit_progress(&host_unit.reader_progress_json);
    assert_eq!(host_prog.epub.unwrap().highlights.len(), 1);
    assert_eq!(host_unit.media_asset_sha256.as_deref(), Some(epub_sha.as_str()));

    // Verify Phone received Host's Manga + .mokuro sidecar
    let phone_manga = phone
        .db
        .read({
            let uid = host_manga_unit_uid.clone();
            move |conn| get_unit_by_uid(conn, &uid)
        })
        .await
        .unwrap();
    assert_eq!(phone_manga.media_asset_sha256.as_deref(), Some(cbz_sha.as_str()));
    let phone_manga_prog = parse_unit_progress(&phone_manga.reader_progress_json);
    assert!(
        phone_manga_prog
            .manga
            .and_then(|m| m.mokuro_asset_uri)
            .is_some_and(|u| u.contains(&mokuro_sha)),
        "Phone must have auto-downloaded and bound Host's .mokuro sidecar"
    );

    // Zero infinite push loop check: immediate second peer sync MUST be a strict no-op!
    let r2 = phone.connect.run_sync_now(Some("noop-check".into())).await.unwrap();
    assert_eq!(r2.pushed_generation, None, "second peer sync must not re-push");
    assert!(!r2.local_changed, "second peer sync must not mutate local DB");

    // 5. Host runs Cloud Sync -> pushes Phone + Host works to Cloud & pulls Tablet's Cloud Anime!
    let host_cloud = host.sync.run_sync().await.unwrap();
    assert!(host_cloud.local_changed);

    // 6. Phone syncs with Host again -> clean pull of Tablet's Cloud Anime (no re-push!)
    let phone_pull = phone.connect.run_sync_now(Some("pull-cloud".into())).await.unwrap();
    assert!(phone_pull.local_changed);
    assert_eq!(phone_pull.pushed_generation, None, "clean pull must not push back");

    // 7. Tablet runs Cloud Sync -> pulls Phone's EPUB highlight + Host's Manga!
    let tablet_pull = tablet.sync.run_sync().await.unwrap();
    assert!(tablet_pull.local_changed);

    // Verify all 3 nodes converged with all 3 works!
    for (label, node) in [("host", &host), ("phone", &phone), ("tablet", &tablet)] {
        let count: i64 = node
            .db
            .read(|conn| {
                Ok(conn.query_row("SELECT COUNT(*) FROM works", [], |r| r.get(0))?)
            })
            .await
            .unwrap();
        assert_eq!(count, 3, "node '{label}' must have all 3 converged works");
        let has_cloud_anime: bool = node
            .db
            .read({
                let w = tablet_work_uid.clone();
                move |conn| {
                    Ok(conn
                        .query_row("SELECT 1 FROM works WHERE uid = ?1", rusqlite::params![w], |_| Ok(true))
                        .unwrap_or(false))
                }
            })
            .await
            .unwrap();
        assert!(has_cloud_anime, "node '{label}' missing Cloud Anime");
    }

    // Final stability check: running sync again on every channel is a strict no-op!
    let phone_stable = phone.connect.run_sync_now(None).await.unwrap();
    assert_eq!(phone_stable.pushed_generation, None);
    assert!(!phone_stable.local_changed);

    let host_stable = host.sync.run_sync().await.unwrap();
    assert_eq!(host_stable.pushed_generation, None);
    assert!(!host_stable.local_changed);

    host.connect.shutdown().await;
}

// =========================================================================
// Test 5: HTTP 206 Loopback Video Proxy + MKV Subs + ffmpeg Args & RAII Cleanup
// =========================================================================

#[tokio::test]
async fn loopback_video_proxy_mkv_subtitles_and_ffmpeg_raii_cleanup() {
    let host = TestNode::new("Desktop Host");
    let client = TestNode::new("Android Client");

    // Create a synthetic MKV with embedded Japanese subtitle track + a 4 KiB MP4 on Host
    let mkv_path = host._dir.path().join("episode01.mkv");
    let mkv_bytes = build_synthetic_ja_mkv("こんにちは世界");
    std::fs::write(&mkv_path, &mkv_bytes).unwrap();

    let mp4_path = host._dir.path().join("episode02.mp4");
    let mp4_bytes: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
    std::fs::write(&mp4_path, &mp4_bytes).unwrap();

    let mkv_p = mkv_path.clone();
    let mp4_p = mp4_path.clone();
    let (mkv_unit_uid, mp4_unit_uid) = host
        .db
        .write(DbPriority::High, move |conn| {
            let w = create_work(
                conn,
                "host",
                CreateWorkInput {
                    title: "Connect Anime".into(),
                    variant: String::new(),
                    category: MediaCategory::Watching,
                    subcategory: "Anime".into(),
                    status: WorkStatus::Active,
                    tracking_status: TrackingStatus::Ongoing,
                    language: "ja".into(),
                    description: String::new(),
                    cover_blob_sha256: None,
                    character_count_target: 0,
                    unit_count_target: 2,
                    extra_data: Default::default(),
                    tag_uids: Vec::new(),
                },
            )?;
            let u1 = upsert_unit(
                conn,
                "host",
                UpsertUnitInput {
                    uid: None,
                    work_uid: w.work.uid.clone(),
                    unit_kind: UnitKind::Episode,
                    sort_index: 0,
                    number_label: "Ep. 1".into(),
                    title: "MKV Episode".into(),
                    character_count: 0,
                    page_count: 0,
                    duration_seconds: 1440,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;
            bind_unit_local_path_conn(conn, "host", &u1.uid, &mkv_p, None)?;

            let u2 = upsert_unit(
                conn,
                "host",
                UpsertUnitInput {
                    uid: None,
                    work_uid: w.work.uid,
                    unit_kind: UnitKind::Episode,
                    sort_index: 1,
                    number_label: "Ep. 2".into(),
                    title: "MP4 Episode".into(),
                    character_count: 0,
                    page_count: 0,
                    duration_seconds: 1440,
                    cover_blob_sha256: None,
                    tracking_status: TrackingStatus::Ongoing,
                },
            )?;
            bind_unit_local_path_conn(conn, "host", &u2.uid, &mp4_p, None)?;
            Ok((u1.uid, u2.uid))
        })
        .await
        .unwrap();

    // Start Host & pair Client
    let _host_url = host.start_as_host().await;
    let ticket = host.connect.create_pairing_ticket().await.unwrap();
    client
        .connect
        .pair_with_uri(ConnectPairingUriInput {
            pairing_uri: ticket.pairing_uri,
        })
        .await
        .unwrap();

    // 1. Refresh Watch shelf on Client -> merged shelf contains Host episodes with metadata
    let shelf = client.connect.refresh_watch_shelf(false).await.unwrap();
    assert_eq!(shelf.len(), 1);
    assert_eq!(shelf[0].connect_host_name.as_deref(), Some("Desktop Host"));
    assert_eq!(shelf[0].units.len(), 2);
    assert!(shelf[0].units[0].is_connect_host_stream);
    assert_eq!(
        shelf[0].units[1].remote_file_size_bytes,
        Some(mp4_bytes.len() as u64)
    );

    // 1b. Remote video asset inspection synthesizes MediaAssetInfo for ReaderShell
    let remote_info = client
        .connect
        .inspect_remote_video_asset(&mp4_unit_uid)
        .await
        .unwrap()
        .expect("remote Connect video must produce synthetic MediaAssetInfo");
    assert!(remote_info.exists);
    assert_eq!(remote_info.size_bytes, Some(mp4_bytes.len() as u64));
    assert!(remote_info
        .media_asset_uri
        .as_deref()
        .is_some_and(|u| u.starts_with("kyaru-connect://")));

    // 2. Proxy MP4 via LocalMediaStreamServer over plain HTTP loopback -> Rust fetches over pinned TLS!
    let lms = LocalMediaStreamServer::new(
        client.db.clone(),
        client.media_assets.clone(),
        client.torrents.clone(),
    )
    .with_connect(client.connect.clone());
    let stream_url = lms
        .connect_video_stream_url(&mp4_unit_uid, Some(ConnectVideoQuality::Original), None)
        .await
        .unwrap();
    let plain_http = reqwest::Client::builder().no_proxy().build().unwrap();

    // Range GET -> 206 Partial Content
    let r206 = plain_http
        .get(&stream_url)
        .header(header::RANGE, "bytes=100-199")
        .send()
        .await
        .unwrap();
    assert_eq!(r206.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        r206.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes 100-199/4096"
    );
    assert_eq!(r206.bytes().await.unwrap().as_ref(), &mp4_bytes[100..200]);

    // HEAD -> 200 OK with Content-Length and empty body
    let r_head = plain_http.head(&stream_url).send().await.unwrap();
    assert_eq!(r_head.status(), StatusCode::OK);
    assert_eq!(r_head.headers().get(header::CONTENT_LENGTH).unwrap(), "4096");
    assert!(r_head.bytes().await.unwrap().is_empty());

    // 3. Embedded MKV Japanese subtitle extraction delivered over Connect!
    let subs = client
        .connect
        .fetch_unit_subtitles_fallback(&mkv_unit_uid)
        .await
        .unwrap()
        .expect("embedded MKV subtitles must be returned");
    assert_eq!(subs.source.as_deref(), Some("embedded"));
    assert_eq!(subs.cues.len(), 1);
    assert_eq!(subs.cues[0].text, "こんにちは世界");

    // 4. Offline download streams video + subtitles into Client MediaAssetStore!
    let dl = client
        .connect
        .download_connect_video(&mkv_unit_uid)
        .await
        .unwrap();
    assert_eq!(dl.bytes_downloaded, mkv_bytes.len() as u64);
    assert!(dl.media_asset_uri.starts_with("managed://"));
    assert!(dl.subtitle_asset_uri.is_some());

    // 5. Verify safe ffmpeg arguments (no shell interpolation, proper fragmented MP4 flags)
    let remux_args = build_ffmpeg_stream_args(
        Path::new("/tmp/ep 01 [jp].mkv"),
        VideoStreamMode::Remux,
        ConnectVideoQuality::Original,
        42.5,
    );
    assert!(remux_args.contains(&"-ss".to_string()));
    assert!(remux_args.contains(&"42.500".to_string()));
    assert!(remux_args.contains(&"copy".to_string()));
    assert!(remux_args.contains(&"frag_keyframe+empty_moov+default_base_moof".to_string()));
    assert_eq!(remux_args.last().map(String::as_str), Some("pipe:1"));

    let t720_args = build_ffmpeg_stream_args(
        Path::new("/tmp/ep01.mkv"),
        VideoStreamMode::Transcode,
        ConnectVideoQuality::P720,
        0.0,
    );
    assert!(t720_args.contains(&"libx264".to_string()));
    assert!(t720_args.contains(&"2500k".to_string()));
    assert!(!t720_args.contains(&"-ss".to_string()));

    let t480_args = build_ffmpeg_stream_args(
        Path::new("/tmp/ep01.mkv"),
        VideoStreamMode::Transcode,
        ConnectVideoQuality::P480,
        10.0,
    );
    assert!(t480_args.contains(&"1000k".to_string()));

    // 6. Verify RAII ChildStdoutStream + ActiveTranscodeRegistry terminates superseded child process
    let registry = ActiveTranscodeRegistry::new();
    let mut child1 = Command::new("sh")
        .args(["-c", "echo first; sleep 30"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn sh child1");
    let pid1 = child1.id().expect("pid1");
    let stdout1 = child1.stdout.take().unwrap();
    let (id1, rx1) = registry.register("peer-1", "unit-1");
    let mut stream1 = ChildStdoutStream::new(
        child1,
        stdout1,
        rx1,
        Some((registry.clone(), "peer-1".into(), "unit-1".into(), id1)),
    );

    // Read initial bytes to prove child1 is alive
    let first_chunk = stream1.next().await.expect("chunk").expect("ok bytes");
    assert!(String::from_utf8_lossy(&first_chunk).contains("first"));

    // Registering a new stream for the same (peer-1, unit-1) immediately cancels stream1!
    let (_id2, _rx2) = registry.register("peer-1", "unit-1");
    let ended = tokio::time::timeout(Duration::from_secs(2), stream1.next())
        .await
        .expect("cancelled stream must end immediately");
    assert!(ended.is_none(), "superseded stream must terminate cleanly");
    drop(stream1);

    // Give OS a brief moment to reap the killed child and confirm it's no longer alive.
    tokio::time::sleep(Duration::from_millis(80)).await;
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid1}/stat")).unwrap_or_default();
        assert!(
            stat.is_empty() || stat.contains(") Z "),
            "superseded child pid {pid1} should be terminated, got /proc stat: {stat}"
        );
    }

    host.connect.shutdown().await;
}

// =========================================================================
// Test 6: Remote Hachidori Dictionary Bridge (Relay + Embedded Wasm + Policies)
// =========================================================================

#[tokio::test]
async fn remote_hachidori_dictionary_bridge_relay_embedded_and_client_modes() {
    // Helper: spawn a tiny mock Yomitan/Hachidori Relay HTTP server on 127.0.0.1:0
    async fn spawn_mock_relay(term: &'static str, gloss: &'static str) -> String {
        let app = Router::new().route(
            "/termEntries",
            post(move || async move {
                Json(json!({
                    "results": [{
                        "originalTextLength": term.chars().count(),
                        "dictionaryEntries": [{
                            "headwords": [{
                                "term": term,
                                "reading": "たべる",
                                "tags": [{ "name": "v1" }]
                            }],
                            "definitions": [{
                                "dictionary": "MockDict",
                                "tags": [],
                                "entries": [gloss]
                            }]
                        }]
                    }]
                }))
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://127.0.0.1:{port}")
    }

    let host_relay_url = spawn_mock_relay("食べる", "to eat (from host relay)").await;
    let client_relay_url = spawn_mock_relay("食べる", "to eat (from client local)").await;

    let host = TestNode::new("Desktop Host");
    let client = TestNode::new("Android Client");

    // Configure Host dictionary in Relay mode pointing to mock host relay
    let host_relay_c = host_relay_url.clone();
    host.db
        .write(DbPriority::High, move |conn| {
            let cfg = DictionaryConfig {
                enabled: true,
                mode: "relay".into(),
                endpoint: host_relay_c,
                ..Default::default()
            };
            cfg.save(conn, "host")?;
            Ok(())
        })
        .await
        .unwrap();

    // Start Host & pair Client
    let _host_url = host.start_as_host().await;
    let ticket = host.connect.create_pairing_ticket().await.unwrap();
    client
        .connect
        .pair_with_uri(ConnectPairingUriInput {
            pairing_uri: ticket.pairing_uri,
        })
        .await
        .unwrap();

    // 1. Host Relay mode: Client queries Host directly
    let relay_res = client
        .connect
        .lookup_host_dictionary("食べる", Some(16))
        .await
        .unwrap();
    assert_eq!(relay_res.entries.len(), 1);
    assert_eq!(relay_res.entries[0].headword, "食べる");
    assert_eq!(
        relay_res.entries[0].definitions[0].glosses[0],
        "to eat (from host relay)"
    );

    // 2. Host Embedded Wasm mode: dispatch hook simulates WebView calling respond_dictionary_lookup
    host.db
        .write(DbPriority::High, |conn| {
            let cfg = DictionaryConfig {
                enabled: true,
                mode: "embedded".into(),
                ..Default::default()
            };
            cfg.save(conn, "host")?;
            Ok(())
        })
        .await
        .unwrap();

    let host_connect_for_cb = host.connect.clone();
    host.connect
        .dictionary_bridge()
        .set_embedded_dispatch_hook(Arc::new(move |evt| {
            let ctrl = host_connect_for_cb.clone();
            tokio::spawn(async move {
                let resp = DictionaryLookupResponse {
                    query: evt.text.clone(),
                    matched_length: evt.text.chars().count(),
                    entries: vec![DictionaryEntry {
                        headword: "猫".into(),
                        reading: "ねこ".into(),
                        deinflection_trace: Vec::new(),
                        tags: vec!["n".into()],
                        pitch_accents: Vec::new(),
                        frequencies: Vec::new(),
                        definitions: vec![DictionaryDefinitionGroup {
                            dictionary: "HostEmbeddedWasm".into(),
                            tags: Vec::new(),
                            glosses: vec!["cat (from embedded wasm)".into()],
                        }],
                    }],
                };
                let _ = ctrl.respond_dictionary_lookup(ConnectDictLookupResponseInput {
                    request_id: evt.request_id,
                    response: Some(resp),
                    error: None,
                });
            });
        }));

    let embedded_res = client
        .connect
        .lookup_host_dictionary("猫", Some(16))
        .await
        .unwrap();
    assert_eq!(embedded_res.entries.len(), 1);
    assert_eq!(embedded_res.entries[0].headword, "猫");
    assert_eq!(
        embedded_res.entries[0].definitions[0].glosses[0],
        "cat (from embedded wasm)"
    );

    // 3. Client AutoFallback: when Client local relay is unreachable, falls back automatically to Host!
    client
        .db
        .write(DbPriority::High, |conn| {
            let cfg = DictionaryConfig {
                enabled: true,
                mode: "relay".into(),
                endpoint: "http://127.0.0.1:1".into(), // unreachable local relay
                ..Default::default()
            };
            cfg.save(conn, "client")?;
            Ok(())
        })
        .await
        .unwrap();
    client
        .connect
        .update_config(ConnectConfigUpdate {
            dictionary_mode: Some(ConnectDictionaryMode::AutoFallback),
            ..Default::default()
        })
        .await
        .unwrap();
    let auto_res = client
        .connect
        .lookup_dictionary_with_policy(&DictionaryLookupRequest {
            text: "猫".into(),
            scan_length: Some(16),
            endpoint: None,
        })
        .await
        .unwrap();
    assert_eq!(auto_res.entries[0].definitions[0].dictionary, "HostEmbeddedWasm");

    // 4. Client PreferHost vs Off when Client ALSO has a working local relay!
    let client_relay_c = client_relay_url.clone();
    client
        .db
        .write(DbPriority::High, move |conn| {
            let cfg = DictionaryConfig {
                enabled: true,
                mode: "relay".into(),
                endpoint: client_relay_c,
                ..Default::default()
            };
            cfg.save(conn, "client")?;
            Ok(())
        })
        .await
        .unwrap();

    // PreferHost -> Host wins over Client's local relay
    client
        .connect
        .update_config(ConnectConfigUpdate {
            dictionary_mode: Some(ConnectDictionaryMode::PreferHost),
            ..Default::default()
        })
        .await
        .unwrap();
    let prefer_res = client
        .connect
        .lookup_dictionary_with_policy(&DictionaryLookupRequest {
            text: "食べる".into(),
            scan_length: Some(16),
            endpoint: None,
        })
        .await
        .unwrap();
    assert_eq!(
        prefer_res.entries[0].definitions[0].dictionary,
        "HostEmbeddedWasm"
    );

    // Off -> uses ONLY Client's local relay
    client
        .connect
        .update_config(ConnectConfigUpdate {
            dictionary_mode: Some(ConnectDictionaryMode::Off),
            ..Default::default()
        })
        .await
        .unwrap();
    let off_res = client
        .connect
        .lookup_dictionary_with_policy(&DictionaryLookupRequest {
            text: "食べる".into(),
            scan_length: Some(16),
            endpoint: None,
        })
        .await
        .unwrap();
    assert_eq!(
        off_res.entries[0].definitions[0].glosses[0],
        "to eat (from client local)"
    );

    host.connect.shutdown().await;
}

#[tokio::test]
async fn test_virtual_bridge_filtering_and_route_failure_diagnostics() {
    use super::routes::is_virtual_bridge_interface_name;

    assert!(is_virtual_bridge_interface_name("docker0"));
    assert!(is_virtual_bridge_interface_name("br-a1b2c3d4"));
    assert!(is_virtual_bridge_interface_name("virbr0"));
    assert!(is_virtual_bridge_interface_name("veth1234"));
    assert!(is_virtual_bridge_interface_name("waydroid0"));
    assert!(!is_virtual_bridge_interface_name("wlan0"));
    assert!(!is_virtual_bridge_interface_name("enp4s0"));
    assert!(!is_virtual_bridge_interface_name("tailscale0"));

    // Closed local port produces actionable per-route error diagnostics with URL + reason + firewall hint.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_port = listener.local_addr().unwrap().port();
    drop(listener);

    let racer = RouteRacer::new();
    let fp = "a".repeat(64);
    let url = format!("https://127.0.0.1:{closed_port}");
    let err = racer
        .race_candidates_with_config(
            "host-1",
            &fp,
            &[ConnectAddressCandidate {
                url: url.clone(),
                tier: ConnectRouteTier::Lan,
                label: "LAN".into(),
            }],
            Duration::from_millis(800),
            Duration::from_millis(100),
        )
        .await
        .unwrap_err();

    assert!(err.contains(&url), "error should include tried URL: {err}");
    assert!(
        err.contains("connection refused") || err.contains("timed out"),
        "error should include compact failure reason: {err}"
    );
    assert!(
        err.contains("firewall"),
        "error should include firewall hint: {err}"
    );
}

