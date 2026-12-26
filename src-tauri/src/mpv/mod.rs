//! Cross-platform, single-window embedded `libmpv` video backend rendered as a
//! native GPU underlay behind the transparent Tauri v2 WebView.
//!
//! * Loads `libmpv` dynamically at runtime via `libloading` (zero compile-time
//!   link requirement; gracefully falls back to HTML5 `<video>`).
//! * Configures `mpv` with `sub-visibility=no`, `osc=no`, `osd-level=0`, and
//!   `hwdec=auto-safe` so React remains the sole owner of subtitle overlays,
//!   Hachidori lookups, A-B looping, and telemetry.
//! * Streams incomplete BitTorrent files directly via `kyaru-torrent://`
//!   (`mpv_stream_cb_add_ro` over `librqbit::FileStream`).

pub mod ffi;
pub mod mkv;
pub mod plugins;
pub mod stream_cb;
pub mod surface;

use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine;
use image::{imageops::FilterType, ImageBuffer, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use tauri::WebviewWindow;
use tokio::runtime::Handle as TokioHandle;
use tokio::sync::broadcast;

use crate::db::error::DbError;
use crate::mpv::ffi::{
    mpv_event_end_file, mpv_event_property, mpv_handle, mpv_node, mpv_node_u, LibMpv,
    MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_NONE, MPV_EVENT_PROPERTY_CHANGE,
    MPV_EVENT_SHUTDOWN, MPV_FORMAT_DOUBLE, MPV_FORMAT_FLAG, MPV_FORMAT_INT64, MPV_FORMAT_NODE,
    MPV_FORMAT_NODE_ARRAY, MPV_FORMAT_NODE_MAP, MPV_FORMAT_NONE, MPV_FORMAT_STRING,
};
use crate::mpv::stream_cb::{open_ro_cb, TorrentStreamRegistry};
use crate::mpv::surface::{create_platform_surface, NativeVideoSurface, SurfaceRect};
use crate::torrent::TorrentController;

const TIME_POS_THROTTLE: Duration = Duration::from_millis(60); // ~16.6 Hz
const DEFAULT_MAX_SCREENSHOT_WIDTH: u32 = 1280;

// =========================================================================
// Public DTOs
// =========================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VideoBackendCapabilities {
    pub active_backend: String,
    pub libmpv_available: bool,
    pub libmpv_version: Option<String>,
    pub loaded_path: Option<String>,
    pub surface_backend: String,
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeMediaTrack {
    pub id: i64,
    /// `"audio"`, `"sub"`, or `"video"`.
    pub track_type: String,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
    pub external: bool,
    pub selected: bool,
    /// True for bitmap subtitle codecs (PGS/VobSub/DVBSUB).
    pub is_bitmap: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeChapter {
    pub title: Option<String>,
    pub time: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeVideoState {
    pub unit_uid: Option<String>,
    pub source_uri: Option<String>,
    pub is_torrent_stream: bool,
    pub mounted: bool,
    pub loaded: bool,
    pub time_pos: f64,
    pub duration: f64,
    pub paused: bool,
    pub eof_reached: bool,
    pub paused_for_cache: bool,
    pub buffering_percent: f64,
    pub speed: f64,
    pub volume: f64,
    pub muted: bool,
    pub audio_track_id: Option<i64>,
    pub subtitle_track_id: Option<i64>,
    pub live_sub_text: Option<String>,
    pub live_sub_start: Option<f64>,
    pub live_sub_end: Option<f64>,
    pub tracks: Vec<NativeMediaTrack>,
    #[serde(default)]
    pub chapters: Vec<NativeChapter>,
    pub error: Option<String>,
}

impl Default for NativeVideoState {
    fn default() -> Self {
        Self {
            unit_uid: None,
            source_uri: None,
            is_torrent_stream: false,
            mounted: false,
            loaded: false,
            time_pos: 0.0,
            duration: 0.0,
            paused: true,
            eof_reached: false,
            paused_for_cache: false,
            buffering_percent: 0.0,
            speed: 1.0,
            volume: 100.0,
            muted: false,
            audio_track_id: None,
            subtitle_track_id: None,
            live_sub_text: None,
            live_sub_start: None,
            live_sub_end: None,
            tracks: Vec::new(),
            chapters: Vec::new(),
            error: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum NativeVideoCommand {
    Play,
    Pause,
    TogglePause,
    Seek { seconds: f64 },
    SetSpeed { speed: f64 },
    SetVolume { volume: f64 },
    SetMute { muted: bool },
    SetAudioTrack { #[serde(rename = "trackId")] track_id: i64 },
    SetSubtitleTrack { #[serde(rename = "trackId")] track_id: Option<i64> },
    Keypress { key: String },
    ScriptBinding { name: String },
    ScriptMessage { args: Vec<String> },
    Stop,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeVideoLoadResult {
    pub unit_uid: String,
    pub source_uri: String,
    pub is_torrent_stream: bool,
    pub state: NativeVideoState,
}

// =========================================================================
// Pure BGRA -> WebP Frame Encoding Helper (unit-testable without libmpv)
// =========================================================================

/// Converts an `mpv` `screenshot-raw` BGR0/BGRA buffer into a downscaled
/// `data:image/webp;base64,...` data URL (max width `max_width`, preserving
/// aspect ratio).
pub fn encode_bgra_frame_to_webp_data_url(
    bgra: &[u8],
    width: u32,
    height: u32,
    stride: usize,
    max_width: u32,
) -> Result<String, DbError> {
    if width == 0 || height == 0 {
        return Err(DbError::Validation("Video frame has zero dimensions".into()));
    }
    let min_stride = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| DbError::Validation("Video frame width overflow".into()))?;
    if stride < min_stride {
        return Err(DbError::Validation("Video frame stride smaller than width*4".into()));
    }
    let required = stride
        .checked_mul(height as usize)
        .ok_or_else(|| DbError::Validation("Video frame size overflow".into()))?;
    if bgra.len() < required {
        return Err(DbError::Validation("Video frame buffer is truncated".into()));
    }

    let mut rgba_buf = vec![0u8; (width as usize) * (height as usize) * 4];
    for y in 0..height as usize {
        let src_row = &bgra[y * stride..y * stride + min_stride];
        let dst_row = &mut rgba_buf[y * min_stride..(y + 1) * min_stride];
        for px in 0..width as usize {
            let i = px * 4;
            dst_row[i] = src_row[i + 2];     // R <- B+2
            dst_row[i + 1] = src_row[i + 1]; // G
            dst_row[i + 2] = src_row[i];     // B <- B
            dst_row[i + 3] = 255;            // Opaque alpha (BGR0 ignores alpha byte)
        }
    }

    let img: RgbaImage = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, rgba_buf)
        .ok_or_else(|| DbError::Validation("Failed to build RGBA image buffer".into()))?;
    let cap_w = if max_width == 0 {
        DEFAULT_MAX_SCREENSHOT_WIDTH
    } else {
        max_width
    };
    let final_img = if width > cap_w {
        let new_h = ((height as f64) * (cap_w as f64) / (width as f64))
            .round()
            .max(1.0) as u32;
        image::imageops::resize(&img, cap_w, new_h, FilterType::Triangle)
    } else {
        img
    };

    let mut webp_bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut webp_bytes);
    final_img
        .write_to(&mut cursor, image::ImageFormat::WebP)
        .map_err(|e| DbError::Validation(format!("WebP encode failed: {e}")))?;

    let b64 = base64::engine::general_purpose::STANDARD.encode(&webp_bytes);
    Ok(format!("data:image/webp;base64,{b64}"))
}

// =========================================================================
// NativeVideoController
// =========================================================================

struct MpvInstance {
    lib: Arc<LibMpv>,
    handle: *mut mpv_handle,
    stream_registry: Arc<TorrentStreamRegistry>,
    stop_flag: Arc<AtomicBool>,
    event_thread: Mutex<Option<JoinHandle<()>>>,
}

unsafe impl Send for MpvInstance {}
unsafe impl Sync for MpvInstance {}

impl MpvInstance {
    fn stop_event_thread(&self) {
        self.stop_flag.store(true, Ordering::Release);
        self.stream_registry.cancel_all();
        unsafe { (self.lib.wakeup)(self.handle) };
        if let Ok(mut guard) = self.event_thread.lock() {
            if let Some(jh) = guard.take() {
                let _ = jh.join();
            }
        }
    }
}

impl Drop for MpvInstance {
    fn drop(&mut self) {
        self.stop_event_thread();
        if !self.handle.is_null() {
            unsafe { (self.lib.terminate_destroy)(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

struct ControllerInner {
    resource_dirs: Vec<PathBuf>,
    load_probe: Mutex<Option<Result<Arc<LibMpv>, String>>>,
    instance: Mutex<Option<Arc<MpvInstance>>>,
    plugin_plan: Mutex<Option<plugins::MpvRuntimePluginPlan>>,
    surface: Box<dyn NativeVideoSurface>,
    mount_generation: std::sync::atomic::AtomicU64,
    state: Arc<Mutex<NativeVideoState>>,
    events: broadcast::Sender<NativeVideoState>,
    torrents: TorrentController,
    runtime: TokioHandle,
}

#[derive(Clone)]
pub struct NativeVideoController {
    inner: Arc<ControllerInner>,
}

impl NativeVideoController {
    pub fn new(
        resource_dirs: Vec<PathBuf>,
        torrents: TorrentController,
        runtime: TokioHandle,
    ) -> Self {
        let (events, _) = broadcast::channel(64);
        Self {
            inner: Arc::new(ControllerInner {
                resource_dirs,
                load_probe: Mutex::new(None),
                instance: Mutex::new(None),
                plugin_plan: Mutex::new(None),
                surface: create_platform_surface(),
                mount_generation: std::sync::atomic::AtomicU64::new(0),
                state: Arc::new(Mutex::new(NativeVideoState::default())),
                events,
                torrents,
                runtime,
            }),
        }
    }

    /// Updates the runtime plugin plan (enabled scripts, `config-dir`, and OSD mode).
    /// When the video surface is not mounted, drops any idle cached `libmpv` instance so
    /// the next player session boots cleanly with the updated scripts and `script-opts`.
    /// When currently mounted, applies `osd-level` immediately.
    pub fn set_plugin_plan(&self, plan: plugins::MpvRuntimePluginPlan) {
        let allow_osd = plan.allow_mpv_osd;
        if let Ok(mut guard) = self.inner.plugin_plan.lock() {
            *guard = Some(plan);
        }
        if !self.inner.surface.is_mounted() {
            let taken = self.inner.instance.lock().ok().and_then(|mut g| g.take());
            if let Some(inst) = taken {
                inst.stop_event_thread();
                drop(inst);
            }
        } else if let Some(inst) = self
            .inner
            .instance
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(Arc::clone))
        {
            let _ = self.set_prop_string(
                &inst.lib,
                inst.handle,
                "osd-level",
                if allow_osd { "1" } else { "0" },
            );
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<NativeVideoState> {
        self.inner.events.subscribe()
    }

    pub fn snapshot(&self) -> NativeVideoState {
        self.inner
            .state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    pub fn current_mount_generation(&self) -> u64 {
        self.inner.mount_generation.load(Ordering::Acquire)
    }

    fn probe_libmpv(&self) -> Result<Arc<LibMpv>, String> {
        let mut guard = self
            .inner
            .load_probe
            .lock()
            .map_err(|_| "libmpv probe lock poisoned".to_string())?;
        if let Some(cached) = guard.as_ref() {
            return cached.clone();
        }
        let res = LibMpv::load_with_dirs(&self.inner.resource_dirs).map_err(|e| e.to_string());
        *guard = Some(res.clone());
        res
    }

    pub fn capabilities(&self) -> VideoBackendCapabilities {
        if std::env::var("KYARU_DISABLE_LIBMPV")
            .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        {
            return VideoBackendCapabilities {
                active_backend: "html5".into(),
                libmpv_available: false,
                libmpv_version: None,
                loaded_path: None,
                surface_backend: self.inner.surface.backend_name().into(),
                fallback_reason: Some(
                    "Disabled via KYARU_DISABLE_LIBMPV; using HTML5 <video>".into(),
                ),
            };
        }
        if !self.inner.surface.is_supported() {
            return VideoBackendCapabilities {
                active_backend: "html5".into(),
                libmpv_available: false,
                libmpv_version: None,
                loaded_path: None,
                surface_backend: self.inner.surface.backend_name().into(),
                fallback_reason: Some(format!(
                    "Native GPU underlay ({}) is not yet enabled on this OS; using HTML5 <video>",
                    self.inner.surface.backend_name()
                )),
            };
        }
        match self.probe_libmpv() {
            Ok(lib) => VideoBackendCapabilities {
                active_backend: "libmpv".into(),
                libmpv_available: true,
                libmpv_version: Some(lib.api_version_string()),
                loaded_path: Some(lib.loaded_path.clone()),
                surface_backend: self.inner.surface.backend_name().into(),
                fallback_reason: None,
            },
            Err(reason) => VideoBackendCapabilities {
                active_backend: "html5".into(),
                libmpv_available: false,
                libmpv_version: None,
                loaded_path: None,
                surface_backend: self.inner.surface.backend_name().into(),
                fallback_reason: Some(reason),
            },
        }
    }

    fn emit_state(&self) {
        if let Ok(st) = self.inner.state.lock() {
            let _ = self.inner.events.send(st.clone());
        }
    }

    fn ensure_instance(&self) -> Result<Arc<MpvInstance>, DbError> {
        let mut guard = self
            .inner
            .instance
            .lock()
            .map_err(|_| DbError::Validation("mpv controller lock poisoned".into()))?;
        if let Some(inst) = guard.as_ref() {
            return Ok(Arc::clone(inst));
        }

        let lib = self.probe_libmpv().map_err(DbError::Validation)?;
        #[cfg(target_os = "linux")]
        unsafe {
            libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
        }
        let handle = unsafe { (lib.create)() };
        if handle.is_null() {
            return Err(DbError::Validation("mpv_create returned null".into()));
        }

        let plan = self
            .inner
            .plugin_plan
            .lock()
            .ok()
            .and_then(|g| g.clone());

        if let Some(ref p) = plan {
            if p.enabled {
                let cfg_dir = p.config_dir.to_string_lossy().into_owned();
                for (k, v) in [
                    ("config", "yes"),
                    ("config-dir", cfg_dir.as_str()),
                    ("load-scripts", "no"),
                ] {
                    if let (Ok(kc), Ok(vc)) = (CString::new(k), CString::new(v)) {
                        let _ = unsafe { (lib.set_option_string)(handle, kc.as_ptr(), vc.as_ptr()) };
                    }
                }
                for script_path in &p.script_paths {
                    let sp = script_path.to_string_lossy();
                    if let (Ok(kc), Ok(vc)) = (CString::new("scripts-append"), CString::new(sp.as_ref())) {
                        let _ = unsafe { (lib.set_option_string)(handle, kc.as_ptr(), vc.as_ptr()) };
                    }
                }
            }
        }

        let osd_level = if plan.as_ref().is_some_and(|p| p.allow_mpv_osd) {
            "1"
        } else {
            "0"
        };

        // React owns subtitles, OSC, and telemetry; enforce protected underlay options last.
        let options = [
            ("vo", "libmpv"),
            ("hwdec", "auto-safe"),
            ("sub-visibility", "no"),
            ("osc", "no"),
            ("osd-level", osd_level),
            ("keep-open", "yes"),
            ("idle", "yes"),
            ("audio-display", "no"),
        ];
        for (k, v) in options {
            let kc = CString::new(k).unwrap();
            let vc = CString::new(v).unwrap();
            let rc = unsafe { (lib.set_option_string)(handle, kc.as_ptr(), vc.as_ptr()) };
            if rc < 0 && matches!(k, "vo" | "sub-visibility") {
                unsafe { (lib.terminate_destroy)(handle) };
                return Err(DbError::Validation(format!(
                    "mpv_set_option_string('{k}') failed: {}",
                    lib.err_to_string(rc)
                )));
            }
        }

        let init_rc = unsafe { (lib.initialize)(handle) };
        if init_rc < 0 {
            unsafe { (lib.terminate_destroy)(handle) };
            return Err(DbError::Validation(format!(
                "mpv_initialize failed: {}",
                lib.err_to_string(init_rc)
            )));
        }

        let stream_registry =
            TorrentStreamRegistry::new(self.inner.runtime.clone(), self.inner.torrents.clone());
        let proto = c"kyaru-torrent";
        let reg_ptr = Arc::as_ptr(&stream_registry) as *mut c_void;
        let cb_rc =
            unsafe { (lib.stream_cb_add_ro)(handle, proto.as_ptr(), reg_ptr, Some(open_ro_cb)) };
        if cb_rc < 0 {
            unsafe { (lib.terminate_destroy)(handle) };
            return Err(DbError::Validation(format!(
                "mpv_stream_cb_add_ro failed: {}",
                lib.err_to_string(cb_rc)
            )));
        }

        // Observe all playback, cache, track, chapter, and live-subtitle properties.
        let observed: &[(&str, i32)] = &[
            ("time-pos", MPV_FORMAT_DOUBLE),
            ("duration", MPV_FORMAT_DOUBLE),
            ("pause", MPV_FORMAT_FLAG),
            ("eof-reached", MPV_FORMAT_FLAG),
            ("paused-for-cache", MPV_FORMAT_FLAG),
            ("cache-buffering-state", MPV_FORMAT_DOUBLE),
            ("speed", MPV_FORMAT_DOUBLE),
            ("volume", MPV_FORMAT_DOUBLE),
            ("mute", MPV_FORMAT_FLAG),
            ("track-list", MPV_FORMAT_NODE),
            ("chapter-list", MPV_FORMAT_NODE),
            ("aid", MPV_FORMAT_INT64),
            ("sid", MPV_FORMAT_INT64),
            ("sub-text", MPV_FORMAT_STRING),
            ("sub-start", MPV_FORMAT_DOUBLE),
            ("sub-end", MPV_FORMAT_DOUBLE),
        ];
        for (name, fmt) in observed {
            let cname = CString::new(*name).unwrap();
            let rc = unsafe { (lib.observe_property)(handle, 0, cname.as_ptr(), *fmt) };
            if rc < 0 {
                unsafe { (lib.terminate_destroy)(handle) };
                return Err(DbError::Validation(format!(
                    "mpv_observe_property('{name}') failed: {}",
                    lib.err_to_string(rc)
                )));
            }
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let thread_lib = Arc::clone(&lib);
        let thread_state = Arc::clone(&self.inner.state);
        let thread_events = self.inner.events.clone();
        let thread_stop = Arc::clone(&stop_flag);
        let handle_addr = handle as usize;

        let event_thread = match std::thread::Builder::new()
            .name("kyaru-mpv-events".into())
            .spawn(move || {
                let ctx = handle_addr as *mut mpv_handle;
                let mut last_time_emit: Option<Instant> = None;
                while !thread_stop.load(Ordering::Acquire) {
                    let ev_ptr = unsafe { (thread_lib.wait_event)(ctx, 0.25) };
                    if ev_ptr.is_null() {
                        continue;
                    }
                    let ev = unsafe { &*ev_ptr };
                    match ev.event_id {
                        MPV_EVENT_NONE => continue,
                        MPV_EVENT_SHUTDOWN => break,
                        MPV_EVENT_FILE_LOADED => {
                            let mut paused_flag: c_int = 0;
                            let got_pause = unsafe {
                                (thread_lib.get_property)(
                                    ctx,
                                    c"pause".as_ptr(),
                                    MPV_FORMAT_FLAG,
                                    (&mut paused_flag as *mut c_int) as *mut c_void,
                                )
                            } == 0;
                            if let Ok(mut st) = thread_state.lock() {
                                st.loaded = true;
                                st.eof_reached = false;
                                if got_pause {
                                    st.paused = paused_flag != 0;
                                }
                                st.error = None;
                                let _ = thread_events.send(st.clone());
                            }
                        }
                        MPV_EVENT_END_FILE => {
                            if !ev.data.is_null() {
                                let ef = unsafe { &*(ev.data as *const mpv_event_end_file) };
                                if ef.error < 0 {
                                    let msg = thread_lib.err_to_string(ef.error);
                                    if let Ok(mut st) = thread_state.lock() {
                                        st.error = Some(msg);
                                        let _ = thread_events.send(st.clone());
                                    }
                                }
                            }
                        }
                        MPV_EVENT_PROPERTY_CHANGE => {
                            if ev.data.is_null() {
                                continue;
                            }
                            let prop = unsafe { &*(ev.data as *const mpv_event_property) };
                            if prop.name.is_null() {
                                continue;
                            }
                            let prop_name = unsafe { CStr::from_ptr(prop.name) }.to_string_lossy();
                            let is_time_pos = prop_name == "time-pos";
                            let updated = if let Ok(mut st) = thread_state.lock() {
                                unsafe {
                                    apply_property_change(&mut st, &prop_name, prop.format, prop.data)
                                }
                            } else {
                                false
                            };
                            if !updated {
                                continue;
                            }
                            if is_time_pos {
                                let should_emit = last_time_emit
                                    .map(|prev| prev.elapsed() >= TIME_POS_THROTTLE)
                                    .unwrap_or(true);
                                if should_emit {
                                    last_time_emit = Some(Instant::now());
                                    if let Ok(st) = thread_state.lock() {
                                        let _ = thread_events.send(st.clone());
                                    }
                                }
                            } else if let Ok(st) = thread_state.lock() {
                                let _ = thread_events.send(st.clone());
                            }
                        }
                        _ => {}
                    }
                }
            }) {
            Ok(jh) => jh,
            Err(e) => {
                unsafe { (lib.terminate_destroy)(handle) };
                return Err(DbError::Validation(format!(
                    "Failed to spawn mpv event thread: {e}"
                )));
            }
        };

        let inst = Arc::new(MpvInstance {
            lib,
            handle,
            stream_registry,
            stop_flag,
            event_thread: Mutex::new(Some(event_thread)),
        });
        *guard = Some(Arc::clone(&inst));
        Ok(inst)
    }

    pub fn mount(&self, window: &WebviewWindow, rect: SurfaceRect) -> Result<NativeVideoState, DbError> {
        if !self.inner.surface.is_supported() {
            return Err(DbError::Validation(format!(
                "Native GPU underlay ({}) is not supported on this OS",
                self.inner.surface.backend_name()
            )));
        }
        let inst = self.ensure_instance()?;
        self.inner
            .surface
            .mount(window, Arc::clone(&inst.lib), inst.handle, rect)?;
        self.inner.mount_generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut st) = self.inner.state.lock() {
            st.mounted = true;
            st.error = None;
        }
        self.emit_state();
        Ok(self.snapshot())
    }

    pub fn set_rect(&self, window: &WebviewWindow, rect: SurfaceRect) -> Result<(), DbError> {
        if self.inner.surface.is_mounted() {
            self.inner.surface.set_rect(window, rect)?;
        }
        Ok(())
    }

    pub fn load_source(
        &self,
        unit_uid: &str,
        source_uri: &str,
        is_torrent_stream: bool,
        expected_generation: Option<u64>,
    ) -> Result<NativeVideoLoadResult, DbError> {
        self.load_source_with_referer(unit_uid, source_uri, is_torrent_stream, expected_generation, None)
    }

    pub fn load_source_with_referer(
        &self,
        unit_uid: &str,
        source_uri: &str,
        is_torrent_stream: bool,
        expected_generation: Option<u64>,
        referer_url: Option<&str>,
    ) -> Result<NativeVideoLoadResult, DbError> {
        if let Some(expected) = expected_generation {
            if !self.inner.surface.is_mounted()
                || self.inner.mount_generation.load(Ordering::Acquire) != expected
            {
                return Err(DbError::Validation(
                    "Native video surface unmounted before load completed".into(),
                ));
            }
        }
        let inst = self.ensure_instance()?;
        if let Ok(mut st) = self.inner.state.lock() {
            st.unit_uid = Some(unit_uid.to_string());
            st.source_uri = Some(source_uri.to_string());
            st.is_torrent_stream = is_torrent_stream;
            st.loaded = false;
            st.paused = false;
            st.time_pos = 0.0;
            st.duration = 0.0;
            st.eof_reached = false;
            st.live_sub_text = None;
            st.live_sub_start = None;
            st.live_sub_end = None;
            st.tracks.clear();
            st.chapters.clear();
            st.error = None;
        }
        // Preserve YouTube Referer header so po5/mpv_sponsorblock can extract the video ID
        // even when Kyaru resolves a YouTube URL via yt-dlp into a direct stream URL.
        if let Some(ref_url) = referer_url.map(str::trim).filter(|s| !s.is_empty()) {
            let header_val = format!("Referer:{ref_url}");
            let _ = self.set_prop_string(&inst.lib, inst.handle, "http-header-fields", &header_val);
        } else {
            let _ = self.set_prop_string(&inst.lib, inst.handle, "http-header-fields", "");
        }
        let _ = self.set_prop_string(&inst.lib, inst.handle, "pause", "no");
        self.send_command(&inst.lib, inst.handle, &["loadfile", source_uri, "replace"])?;
        self.emit_state();
        Ok(NativeVideoLoadResult {
            unit_uid: unit_uid.to_string(),
            source_uri: source_uri.to_string(),
            is_torrent_stream,
            state: self.snapshot(),
        })
    }

    pub fn command(&self, cmd: NativeVideoCommand) -> Result<NativeVideoState, DbError> {
        let inst = self.ensure_instance()?;
        let lib = &inst.lib;
        let handle = inst.handle;
        match cmd {
            NativeVideoCommand::Play => {
                self.set_prop_string(lib, handle, "pause", "no")?;
            }
            NativeVideoCommand::Pause => {
                self.set_prop_string(lib, handle, "pause", "yes")?;
            }
            NativeVideoCommand::TogglePause => {
                self.send_command(lib, handle, &["cycle", "pause"])?;
            }
            NativeVideoCommand::Seek { seconds } => {
                let s = format!("{:.3}", seconds.max(0.0));
                self.send_command(lib, handle, &["seek", &s, "absolute"])?;
            }
            NativeVideoCommand::SetSpeed { speed } => {
                let s = format!("{:.3}", speed.clamp(0.25, 4.0));
                self.set_prop_string(lib, handle, "speed", &s)?;
            }
            NativeVideoCommand::SetVolume { volume } => {
                let v = format!("{:.1}", volume.clamp(0.0, 150.0));
                self.set_prop_string(lib, handle, "volume", &v)?;
            }
            NativeVideoCommand::SetMute { muted } => {
                self.set_prop_string(lib, handle, "mute", if muted { "yes" } else { "no" })?;
            }
            NativeVideoCommand::SetAudioTrack { track_id } => {
                let id = track_id.to_string();
                self.set_prop_string(lib, handle, "aid", &id)?;
            }
            NativeVideoCommand::SetSubtitleTrack { track_id } => {
                let val = track_id
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "no".to_string());
                self.set_prop_string(lib, handle, "sid", &val)?;
            }
            NativeVideoCommand::Keypress { key } => {
                let trimmed = key.trim();
                if trimmed.is_empty() || trimmed.len() > 64 || trimmed.contains('\0') {
                    return Err(DbError::Validation("Invalid mpv key name".into()));
                }
                self.send_command(lib, handle, &["keypress", trimmed])?;
            }
            NativeVideoCommand::ScriptBinding { name } => {
                let trimmed = name.trim();
                if trimmed.is_empty() || trimmed.len() > 128 || trimmed.contains('\0') {
                    return Err(DbError::Validation("Invalid mpv script-binding name".into()));
                }
                self.send_command(lib, handle, &["script-binding", trimmed])?;
            }
            NativeVideoCommand::ScriptMessage { args } => {
                if args.is_empty() || args.len() > 16 {
                    return Err(DbError::Validation("Invalid mpv script-message arguments".into()));
                }
                let mut cmd_args: Vec<&str> = Vec::with_capacity(args.len() + 1);
                cmd_args.push("script-message");
                for a in &args {
                    if a.len() > 512 || a.contains('\0') {
                        return Err(DbError::Validation("Invalid mpv script-message argument".into()));
                    }
                    cmd_args.push(a.as_str());
                }
                self.send_command(lib, handle, &cmd_args)?;
            }
            NativeVideoCommand::Stop => {
                let _ = self.set_prop_string(lib, handle, "pause", "yes");
                self.send_command(lib, handle, &["stop"])?;
                if let Ok(mut st) = self.inner.state.lock() {
                    st.loaded = false;
                    st.paused = true;
                    st.live_sub_text = None;
                    st.live_sub_start = None;
                    st.live_sub_end = None;
                }
            }
        }
        self.emit_state();
        Ok(self.snapshot())
    }

    /// Captures the current raw video frame from `mpv` (`["screenshot-raw", "video"]`),
    /// downscales to `max_width` (default 1280px), and returns a WebP data URL.
    pub fn capture_frame_webp(&self, max_width: Option<u32>) -> Result<String, DbError> {
        let inst = {
            let guard = self
                .inner
                .instance
                .lock()
                .map_err(|_| DbError::Validation("mpv controller lock poisoned".into()))?;
            guard
                .as_ref()
                .map(Arc::clone)
                .ok_or_else(|| DbError::Validation("Native video player is not active".into()))?
        };

        let c_cmd = CString::new("screenshot-raw").unwrap();
        let c_mode = CString::new("video").unwrap();
        let mut nodes = [
            mpv_node {
                u: mpv_node_u {
                    string: c_cmd.as_ptr() as *mut c_char,
                },
                format: MPV_FORMAT_STRING,
            },
            mpv_node {
                u: mpv_node_u {
                    string: c_mode.as_ptr() as *mut c_char,
                },
                format: MPV_FORMAT_STRING,
            },
        ];
        let mut list = ffi::mpv_node_list {
            num: 2,
            values: nodes.as_mut_ptr(),
            keys: std::ptr::null_mut(),
        };
        let mut args = mpv_node {
            u: mpv_node_u { list: &mut list },
            format: MPV_FORMAT_NODE_ARRAY,
        };
        let mut result = mpv_node::default();
        let rc = unsafe { (inst.lib.command_node)(inst.handle, &mut args, &mut result) };
        if rc < 0 {
            return Err(DbError::Validation(format!(
                "screenshot-raw failed: {}",
                inst.lib.err_to_string(rc)
            )));
        }

        let encoded = unsafe { extract_screenshot_node(&result, max_width) };
        unsafe { (inst.lib.free_node_contents)(&mut result) };
        encoded
    }

    /// Deadlock-free unmount & teardown:
    /// 1. Advance mount generation so stale async loads are discarded.
    /// 2. Stop playback and cancel all active `kyaru-torrent://` streams.
    /// 3. Unregister render callback & destroy `mpv_render_context` on GL thread.
    /// 4. Reset visible state (keeps the mpv handle reusable until app shutdown).
    pub fn unmount(&self, window: &WebviewWindow) -> Result<(), DbError> {
        self.inner.mount_generation.fetch_add(1, Ordering::AcqRel);
        let inst = self
            .inner
            .instance
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(Arc::clone));
        if let Some(inst) = inst {
            inst.stream_registry.cancel_all();
            let _ = self.set_prop_string(&inst.lib, inst.handle, "pause", "yes");
            let _ = self.send_command(&inst.lib, inst.handle, &["stop"]);
        }
        let _ = self.inner.surface.unmount(window);
        if let Ok(mut st) = self.inner.state.lock() {
            *st = NativeVideoState::default();
        }
        self.emit_state();
        Ok(())
    }

    /// Full process shutdown teardown:
    /// advance generation -> render callback off & destroy render context ->
    /// cancel streams -> wake/join observer -> terminate_destroy on last Arc drop.
    pub fn shutdown(&self, window: Option<&WebviewWindow>) {
        self.inner.mount_generation.fetch_add(1, Ordering::AcqRel);
        if let Some(w) = window {
            let _ = self.inner.surface.unmount(w);
        }
        let taken = self.inner.instance.lock().ok().and_then(|mut g| g.take());
        if let Some(inst) = taken {
            inst.stop_event_thread();
            drop(inst);
        }
    }

    fn send_command(
        &self,
        lib: &LibMpv,
        handle: *mut mpv_handle,
        args: &[&str],
    ) -> Result<(), DbError> {
        let cargs: Vec<CString> = args
            .iter()
            .map(|a| CString::new(*a).unwrap_or_else(|_| CString::new("").unwrap()))
            .collect();
        let mut ptrs: Vec<*const c_char> = cargs.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let rc = unsafe { (lib.command)(handle, ptrs.as_mut_ptr()) };
        if rc < 0 {
            return Err(DbError::Validation(format!(
                "mpv command failed: {}",
                lib.err_to_string(rc)
            )));
        }
        Ok(())
    }

    fn set_prop_string(
        &self,
        lib: &LibMpv,
        handle: *mut mpv_handle,
        name: &str,
        value: &str,
    ) -> Result<(), DbError> {
        let cname = CString::new(name).unwrap();
        let cval = CString::new(value).unwrap();
        let rc = unsafe { (lib.set_property_string)(handle, cname.as_ptr(), cval.as_ptr()) };
        if rc < 0 {
            return Err(DbError::Validation(format!(
                "mpv set_property '{name}' failed: {}",
                lib.err_to_string(rc)
            )));
        }
        Ok(())
    }
}

unsafe fn extract_screenshot_node(node: &mpv_node, max_width: Option<u32>) -> Result<String, DbError> {
    if node.format != MPV_FORMAT_NODE_MAP || node.u.list.is_null() {
        return Err(DbError::Validation("Unexpected screenshot-raw response format".into()));
    }
    let list = &*node.u.list;
    if list.num <= 0 || list.keys.is_null() || list.values.is_null() {
        return Err(DbError::Validation("Empty screenshot-raw map".into()));
    }
    let mut w: u32 = 0;
    let mut h: u32 = 0;
    let mut stride: usize = 0;
    let mut data_slice: Option<&[u8]> = None;

    for i in 0..list.num.max(0) as usize {
        let key_ptr = *list.keys.add(i);
        if key_ptr.is_null() {
            continue;
        }
        let key = CStr::from_ptr(key_ptr).to_string_lossy();
        let val = &*list.values.add(i);
        match key.as_ref() {
            "w" if val.format == MPV_FORMAT_INT64 => w = val.u.int64.max(0) as u32,
            "h" if val.format == MPV_FORMAT_INT64 => h = val.u.int64.max(0) as u32,
            "stride" if val.format == MPV_FORMAT_INT64 => stride = val.u.int64.max(0) as usize,
            "data" if val.format == ffi::MPV_FORMAT_BYTE_ARRAY && !val.u.ba.is_null() => {
                let ba = &*val.u.ba;
                if !ba.data.is_null() && ba.size > 0 {
                    data_slice = Some(std::slice::from_raw_parts(ba.data as *const u8, ba.size));
                }
            }
            _ => {}
        }
    }

    let bytes = data_slice.ok_or_else(|| DbError::Validation("No frame data in screenshot-raw".into()))?;
    encode_bgra_frame_to_webp_data_url(
        bytes,
        w,
        h,
        stride,
        max_width.unwrap_or(DEFAULT_MAX_SCREENSHOT_WIDTH),
    )
}

unsafe fn apply_property_change(
    st: &mut NativeVideoState,
    name: &str,
    format: i32,
    data: *mut c_void,
) -> bool {
    if format == MPV_FORMAT_NONE || data.is_null() {
        return match name {
            "sub-text" => {
                let changed = st.live_sub_text.is_some();
                st.live_sub_text = None;
                changed
            }
            "sub-start" => {
                let changed = st.live_sub_start.is_some();
                st.live_sub_start = None;
                changed
            }
            "sub-end" => {
                let changed = st.live_sub_end.is_some();
                st.live_sub_end = None;
                changed
            }
            "sid" => {
                let changed = st.subtitle_track_id.is_some();
                st.subtitle_track_id = None;
                changed
            }
            "aid" => {
                let changed = st.audio_track_id.is_some();
                st.audio_track_id = None;
                changed
            }
            _ => false,
        };
    }
    match (name, format) {
        ("time-pos", MPV_FORMAT_DOUBLE) => {
            let v = *(data as *const c_double);
            if v.is_finite() {
                st.time_pos = v.max(0.0);
                return true;
            }
        }
        ("duration", MPV_FORMAT_DOUBLE) => {
            let v = *(data as *const c_double);
            if v.is_finite() {
                st.duration = v.max(0.0);
                return true;
            }
        }
        ("pause", MPV_FORMAT_FLAG) => {
            st.paused = *(data as *const c_int) != 0;
            return true;
        }
        ("eof-reached", MPV_FORMAT_FLAG) => {
            st.eof_reached = *(data as *const c_int) != 0;
            return true;
        }
        ("paused-for-cache", MPV_FORMAT_FLAG) => {
            st.paused_for_cache = *(data as *const c_int) != 0;
            return true;
        }
        ("cache-buffering-state", MPV_FORMAT_DOUBLE) => {
            let v = *(data as *const c_double);
            if v.is_finite() {
                st.buffering_percent = v.clamp(0.0, 100.0);
                return true;
            }
        }
        ("speed", MPV_FORMAT_DOUBLE) => {
            let v = *(data as *const c_double);
            if v.is_finite() {
                st.speed = v;
                return true;
            }
        }
        ("volume", MPV_FORMAT_DOUBLE) => {
            let v = *(data as *const c_double);
            if v.is_finite() {
                st.volume = v;
                return true;
            }
        }
        ("mute", MPV_FORMAT_FLAG) => {
            st.muted = *(data as *const c_int) != 0;
            return true;
        }
        ("aid", MPV_FORMAT_INT64) => {
            let v = *(data as *const i64);
            st.audio_track_id = (v > 0).then_some(v);
            return true;
        }
        ("sid", MPV_FORMAT_INT64) => {
            let v = *(data as *const i64);
            st.subtitle_track_id = (v > 0).then_some(v);
            return true;
        }
        ("sub-text", MPV_FORMAT_STRING) => {
            let ptr = *(data as *const *const c_char);
            st.live_sub_text = if ptr.is_null() {
                None
            } else {
                let s = CStr::from_ptr(ptr).to_string_lossy().trim().to_string();
                (!s.is_empty()).then_some(s)
            };
            return true;
        }
        ("sub-start", MPV_FORMAT_DOUBLE) => {
            let v = *(data as *const c_double);
            st.live_sub_start = (v.is_finite() && v >= 0.0).then_some(v);
            return true;
        }
        ("sub-end", MPV_FORMAT_DOUBLE) => {
            let v = *(data as *const c_double);
            st.live_sub_end = (v.is_finite() && v >= 0.0).then_some(v);
            return true;
        }
        ("track-list", MPV_FORMAT_NODE) => {
            let node = &*(data as *const mpv_node);
            if let Some(tracks) = parse_track_list_node(node) {
                st.tracks = tracks;
                return true;
            }
        }
        ("chapter-list", MPV_FORMAT_NODE) => {
            let node = &*(data as *const mpv_node);
            if let Some(chapters) = parse_chapter_list_node(node) {
                st.chapters = chapters;
                return true;
            }
        }
        _ => {}
    }
    false
}

unsafe fn parse_chapter_list_node(node: &mpv_node) -> Option<Vec<NativeChapter>> {
    if node.format != MPV_FORMAT_NODE_ARRAY || node.u.list.is_null() {
        return None;
    }
    let arr = &*node.u.list;
    let mut out = Vec::with_capacity(arr.num.max(0) as usize);
    for i in 0..arr.num.max(0) as usize {
        let item = &*arr.values.add(i);
        if item.format != MPV_FORMAT_NODE_MAP || item.u.list.is_null() {
            continue;
        }
        let map = &*item.u.list;
        let mut title: Option<String> = None;
        let mut time: f64 = 0.0;
        for j in 0..map.num.max(0) as usize {
            let kp = *map.keys.add(j);
            if kp.is_null() {
                continue;
            }
            let k = CStr::from_ptr(kp).to_string_lossy();
            let v = &*map.values.add(j);
            match (k.as_ref(), v.format) {
                ("title", MPV_FORMAT_STRING) if !v.u.string.is_null() => {
                    let s = CStr::from_ptr(v.u.string).to_string_lossy().trim().to_string();
                    if !s.is_empty() {
                        title = Some(s);
                    }
                }
                ("time", MPV_FORMAT_DOUBLE) if v.u.double_.is_finite() => {
                    time = v.u.double_.max(0.0);
                }
                _ => {}
            }
        }
        out.push(NativeChapter { title, time });
    }
    Some(out)
}

unsafe fn parse_track_list_node(node: &mpv_node) -> Option<Vec<NativeMediaTrack>> {
    if node.format != MPV_FORMAT_NODE_ARRAY || node.u.list.is_null() {
        return None;
    }
    let arr = &*node.u.list;
    let mut out = Vec::with_capacity(arr.num.max(0) as usize);
    for i in 0..arr.num.max(0) as usize {
        let item = &*arr.values.add(i);
        if item.format != MPV_FORMAT_NODE_MAP || item.u.list.is_null() {
            continue;
        }
        let map = &*item.u.list;
        let mut id: i64 = 0;
        let mut track_type = String::new();
        let mut title: Option<String> = None;
        let mut lang: Option<String> = None;
        let mut codec: Option<String> = None;
        let mut external = false;
        let mut selected = false;

        for j in 0..map.num.max(0) as usize {
            let kp = *map.keys.add(j);
            if kp.is_null() {
                continue;
            }
            let k = CStr::from_ptr(kp).to_string_lossy();
            let v = &*map.values.add(j);
            match (k.as_ref(), v.format) {
                ("id", MPV_FORMAT_INT64) => id = v.u.int64,
                ("type", MPV_FORMAT_STRING) if !v.u.string.is_null() => {
                    track_type = CStr::from_ptr(v.u.string).to_string_lossy().into_owned();
                }
                ("title", MPV_FORMAT_STRING) if !v.u.string.is_null() => {
                    title = Some(CStr::from_ptr(v.u.string).to_string_lossy().into_owned());
                }
                ("lang", MPV_FORMAT_STRING) if !v.u.string.is_null() => {
                    lang = Some(CStr::from_ptr(v.u.string).to_string_lossy().into_owned());
                }
                ("codec", MPV_FORMAT_STRING) if !v.u.string.is_null() => {
                    codec = Some(CStr::from_ptr(v.u.string).to_string_lossy().into_owned());
                }
                ("external", MPV_FORMAT_FLAG) => external = v.u.flag != 0,
                ("selected", MPV_FORMAT_FLAG) => selected = v.u.flag != 0,
                _ => {}
            }
        }

        let is_bitmap = track_type == "sub"
            && codec.as_deref().is_some_and(|c| {
                matches!(
                    c.to_ascii_lowercase().as_str(),
                    "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "pgssub" | "vobsub"
                )
            });

        out.push(NativeMediaTrack {
            id,
            track_type,
            title,
            lang,
            codec,
            external,
            selected,
            is_bitmap,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_downscales_bgra_frame_to_webp_data_url() {
        let w = 1600u32;
        let h = 900u32;
        let stride = (w as usize) * 4;
        let mut buf = vec![0u8; stride * (h as usize)];
        // Fill with solid BGR0 = (255, 128, 32, 0)
        for px in buf.as_chunks_mut::<4>().0 {
            px[0] = 255;
            px[1] = 128;
            px[2] = 32;
            px[3] = 0;
        }
        let url = encode_bgra_frame_to_webp_data_url(&buf, w, h, stride, 1280).unwrap();
        assert!(url.starts_with("data:image/webp;base64,"));
        let raw_b64 = url.strip_prefix("data:image/webp;base64,").unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(raw_b64).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!(decoded.width(), 1280);
        assert_eq!(decoded.height(), 720);
    }

    #[test]
    fn rejects_invalid_frame_dimensions() {
        assert!(encode_bgra_frame_to_webp_data_url(&[], 0, 10, 0, 1280).is_err());
        assert!(encode_bgra_frame_to_webp_data_url(&[0u8; 4], 4, 4, 16, 1280).is_err());
    }

    #[test]
    fn clears_live_subtitle_and_track_ids_on_mpv_format_none() {
        let mut st = NativeVideoState {
            live_sub_text: Some("旅の始まり".into()),
            live_sub_start: Some(1.0),
            live_sub_end: Some(4.0),
            subtitle_track_id: Some(2),
            audio_track_id: Some(1),
            ..NativeVideoState::default()
        };
        unsafe {
            assert!(apply_property_change(&mut st, "sub-text", MPV_FORMAT_NONE, std::ptr::null_mut()));
            assert!(apply_property_change(&mut st, "sub-start", MPV_FORMAT_NONE, std::ptr::null_mut()));
            assert!(apply_property_change(&mut st, "sub-end", MPV_FORMAT_NONE, std::ptr::null_mut()));
            assert!(apply_property_change(&mut st, "sid", MPV_FORMAT_NONE, std::ptr::null_mut()));
            assert!(apply_property_change(&mut st, "aid", MPV_FORMAT_NONE, std::ptr::null_mut()));
        }
        assert!(st.live_sub_text.is_none());
        assert!(st.live_sub_start.is_none());
        assert!(st.live_sub_end.is_none());
        assert!(st.subtitle_track_id.is_none());
        assert!(st.audio_track_id.is_none());
    }
}
