//! Minimal, ABI-accurate dynamic FFI bindings for `libmpv` API v2.x:
//! * `mpv/client.h`
//! * `mpv/render.h`
//! * `mpv/render_gl.h`
//! * `mpv/stream_cb.h`
//!
//! Loaded at runtime via `libloading` so Kyaru compiles and runs cleanly even
//! when `libmpv` is not installed (gracefully falling back to HTML5 `<video>`).

#![allow(non_camel_case_types, non_upper_case_globals, dead_code)]

use std::ffi::{c_char, c_double, c_int, c_void, CStr};
use std::path::PathBuf;
use std::sync::Arc;

use libloading::Library;

// =========================================================================
// Opaque handles & fundamental types
// =========================================================================

pub enum mpv_handle {}
pub enum mpv_render_context {}

pub type mpv_format = c_int;
pub const MPV_FORMAT_NONE: mpv_format = 0;
pub const MPV_FORMAT_STRING: mpv_format = 1;
pub const MPV_FORMAT_OSD_STRING: mpv_format = 2;
pub const MPV_FORMAT_FLAG: mpv_format = 3;
pub const MPV_FORMAT_INT64: mpv_format = 4;
pub const MPV_FORMAT_DOUBLE: mpv_format = 5;
pub const MPV_FORMAT_NODE: mpv_format = 6;
pub const MPV_FORMAT_NODE_ARRAY: mpv_format = 7;
pub const MPV_FORMAT_NODE_MAP: mpv_format = 8;
pub const MPV_FORMAT_BYTE_ARRAY: mpv_format = 9;

pub type mpv_event_id = c_int;
pub const MPV_EVENT_NONE: mpv_event_id = 0;
pub const MPV_EVENT_SHUTDOWN: mpv_event_id = 1;
pub const MPV_EVENT_LOG_MESSAGE: mpv_event_id = 2;
pub const MPV_EVENT_GET_PROPERTY_REPLY: mpv_event_id = 3;
pub const MPV_EVENT_SET_PROPERTY_REPLY: mpv_event_id = 4;
pub const MPV_EVENT_COMMAND_REPLY: mpv_event_id = 5;
pub const MPV_EVENT_START_FILE: mpv_event_id = 6;
pub const MPV_EVENT_END_FILE: mpv_event_id = 7;
pub const MPV_EVENT_FILE_LOADED: mpv_event_id = 8;
pub const MPV_EVENT_CLIENT_MESSAGE: mpv_event_id = 16;
pub const MPV_EVENT_VIDEO_RECONFIG: mpv_event_id = 17;
pub const MPV_EVENT_AUDIO_RECONFIG: mpv_event_id = 18;
pub const MPV_EVENT_SEEK: mpv_event_id = 20;
pub const MPV_EVENT_PLAYBACK_RESTART: mpv_event_id = 21;
pub const MPV_EVENT_PROPERTY_CHANGE: mpv_event_id = 22;
pub const MPV_EVENT_QUEUE_OVERFLOW: mpv_event_id = 24;

pub const MPV_ERROR_SUCCESS: c_int = 0;
pub const MPV_ERROR_GENERIC: c_int = -20;

// `mpv_render_param_type`
pub type mpv_render_param_type = c_int;
pub const MPV_RENDER_PARAM_INVALID: mpv_render_param_type = 0;
pub const MPV_RENDER_PARAM_API_TYPE: mpv_render_param_type = 1;
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: mpv_render_param_type = 2;
pub const MPV_RENDER_PARAM_OPENGL_FBO: mpv_render_param_type = 3;
pub const MPV_RENDER_PARAM_FLIP_Y: mpv_render_param_type = 4;
pub const MPV_RENDER_PARAM_DEPTH: mpv_render_param_type = 5;
pub const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: mpv_render_param_type = 13;
pub const MPV_RENDER_PARAM_SKIP_RENDERING: mpv_render_param_type = 14;

pub const MPV_RENDER_API_TYPE_OPENGL: &[u8] = b"opengl\0";
pub const MPV_RENDER_UPDATE_FRAME: u64 = 1;

// =========================================================================
// Structs
// =========================================================================

#[repr(C)]
#[derive(Copy, Clone)]
pub union mpv_node_u {
    pub string: *mut c_char,
    pub flag: c_int,
    pub int64: i64,
    pub double_: c_double,
    pub list: *mut mpv_node_list,
    pub ba: *mut mpv_byte_array,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct mpv_node {
    pub u: mpv_node_u,
    pub format: mpv_format,
}

impl Default for mpv_node {
    fn default() -> Self {
        Self {
            u: mpv_node_u { int64: 0 },
            format: MPV_FORMAT_NONE,
        }
    }
}

#[repr(C)]
pub struct mpv_node_list {
    pub num: c_int,
    pub values: *mut mpv_node,
    pub keys: *mut *mut c_char,
}

#[repr(C)]
pub struct mpv_byte_array {
    pub data: *mut c_void,
    pub size: usize,
}

#[repr(C)]
pub struct mpv_event {
    pub event_id: mpv_event_id,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_event_property {
    pub name: *const c_char,
    pub format: mpv_format,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_event_end_file {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct mpv_render_param {
    pub type_: mpv_render_param_type,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_opengl_init_params {
    pub get_proc_address:
        Option<unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void>,
    pub get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub struct mpv_opengl_fbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

pub type mpv_render_update_fn = Option<unsafe extern "C" fn(cb_ctx: *mut c_void)>;

// `mpv/stream_cb.h`
pub type mpv_stream_cb_read_fn =
    Option<unsafe extern "C" fn(cookie: *mut c_void, buf: *mut c_char, nbytes: u64) -> i64>;
pub type mpv_stream_cb_seek_fn =
    Option<unsafe extern "C" fn(cookie: *mut c_void, offset: i64) -> i64>;
pub type mpv_stream_cb_size_fn = Option<unsafe extern "C" fn(cookie: *mut c_void) -> i64>;
pub type mpv_stream_cb_close_fn = Option<unsafe extern "C" fn(cookie: *mut c_void)>;
pub type mpv_stream_cb_cancel_fn = Option<unsafe extern "C" fn(cookie: *mut c_void)>;

#[repr(C)]
pub struct mpv_stream_cb_info {
    pub cookie: *mut c_void,
    pub read_fn: mpv_stream_cb_read_fn,
    pub seek_fn: mpv_stream_cb_seek_fn,
    pub size_fn: mpv_stream_cb_size_fn,
    pub close_fn: mpv_stream_cb_close_fn,
    pub cancel_fn: mpv_stream_cb_cancel_fn,
}

pub type mpv_stream_cb_open_ro_fn = Option<
    unsafe extern "C" fn(
        user_data: *mut c_void,
        uri: *mut c_char,
        info: *mut mpv_stream_cb_info,
    ) -> c_int,
>;

// =========================================================================
// Function pointer table loaded dynamically from libmpv
// =========================================================================

pub struct LibMpv {
    _lib: Arc<Library>,
    pub loaded_path: String,
    pub client_api_version: unsafe extern "C" fn() -> u64,
    pub error_string: unsafe extern "C" fn(error: c_int) -> *const c_char,
    pub free: unsafe extern "C" fn(data: *mut c_void),
    pub create: unsafe extern "C" fn() -> *mut mpv_handle,
    pub initialize: unsafe extern "C" fn(ctx: *mut mpv_handle) -> c_int,
    pub terminate_destroy: unsafe extern "C" fn(ctx: *mut mpv_handle),
    pub set_option_string:
        unsafe extern "C" fn(ctx: *mut mpv_handle, name: *const c_char, data: *const c_char) -> c_int,
    pub set_property_string:
        unsafe extern "C" fn(ctx: *mut mpv_handle, name: *const c_char, data: *const c_char) -> c_int,
    pub set_property_async: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        reply_userdata: u64,
        name: *const c_char,
        format: mpv_format,
        data: *mut c_void,
    ) -> c_int,
    pub get_property: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        name: *const c_char,
        format: mpv_format,
        data: *mut c_void,
    ) -> c_int,
    pub command: unsafe extern "C" fn(ctx: *mut mpv_handle, args: *mut *const c_char) -> c_int,
    pub command_async: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        reply_userdata: u64,
        args: *mut *const c_char,
    ) -> c_int,
    pub command_node: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        args: *mut mpv_node,
        result: *mut mpv_node,
    ) -> c_int,
    pub free_node_contents: unsafe extern "C" fn(node: *mut mpv_node),
    pub observe_property: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        reply_userdata: u64,
        name: *const c_char,
        format: mpv_format,
    ) -> c_int,
    pub wait_event: unsafe extern "C" fn(ctx: *mut mpv_handle, timeout: c_double) -> *mut mpv_event,
    pub wakeup: unsafe extern "C" fn(ctx: *mut mpv_handle),

    // render.h
    pub render_context_create: unsafe extern "C" fn(
        res: *mut *mut mpv_render_context,
        mpv: *mut mpv_handle,
        params: *mut mpv_render_param,
    ) -> c_int,
    pub render_context_set_update_callback: unsafe extern "C" fn(
        ctx: *mut mpv_render_context,
        callback: mpv_render_update_fn,
        callback_ctx: *mut c_void,
    ),
    pub render_context_update: unsafe extern "C" fn(ctx: *mut mpv_render_context) -> u64,
    pub render_context_render:
        unsafe extern "C" fn(ctx: *mut mpv_render_context, params: *mut mpv_render_param) -> c_int,
    pub render_context_report_swap: unsafe extern "C" fn(ctx: *mut mpv_render_context),
    pub render_context_free: unsafe extern "C" fn(ctx: *mut mpv_render_context),

    // stream_cb.h
    pub stream_cb_add_ro: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        protocol: *const c_char,
        user_data: *mut c_void,
        open_fn: mpv_stream_cb_open_ro_fn,
    ) -> c_int,
}

unsafe impl Send for LibMpv {}
unsafe impl Sync for LibMpv {}

/// Platform-default dynamic library names for `libmpv` v2.x.
pub fn platform_library_names() -> &'static [&'static str] {
    #[cfg(target_os = "linux")]
    {
        &["libmpv.so.2", "libmpv.so"]
    }
    #[cfg(target_os = "windows")]
    {
        &["libmpv-2.dll", "mpv-2.dll"]
    }
    #[cfg(target_os = "macos")]
    {
        &["libmpv.2.dylib", "libmpv.dylib"]
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        &["libmpv.so.2", "libmpv.so"]
    }
}

/// Builds the ordered list of candidate library paths / names to probe.
/// Bundled resource directories are checked before system search paths.
pub fn candidate_library_paths(resource_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let names = platform_library_names();
    let mut candidates = Vec::new();
    for dir in resource_dirs {
        for name in names {
            candidates.push(dir.join(name));
            candidates.push(dir.join("lib").join(name));
        }
    }
    #[cfg(target_os = "macos")]
    for prefix in [
        "/opt/homebrew/lib",
        "/usr/local/lib",
        "/opt/local/lib",
    ] {
        for name in names {
            candidates.push(PathBuf::from(prefix).join(name));
        }
    }
    for name in names {
        candidates.push(PathBuf::from(name));
    }
    candidates
}

#[derive(Debug, Clone)]
pub struct LibMpvLoadError {
    pub message: String,
    pub tried: Vec<String>,
}

impl std::fmt::Display for LibMpvLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl LibMpv {
    pub fn load_with_dirs(resource_dirs: &[PathBuf]) -> Result<Arc<Self>, LibMpvLoadError> {
        let candidates = candidate_library_paths(resource_dirs);
        let mut tried = Vec::new();
        for cand in candidates {
            let label = cand.to_string_lossy().to_string();
            // Skip absolute bundled paths that don't exist so error logs stay clean.
            if cand.is_absolute() && !cand.exists() {
                tried.push(format!("{label} (missing)"));
                continue;
            }
            match unsafe { Library::new(&cand) } {
                Ok(lib) => {
                    let lib = Arc::new(lib);
                    match unsafe { Self::bind(lib, label.clone()) } {
                        Ok(mpv) => {
                            if mpv.api_major_version() < 2 {
                                tried.push(format!(
                                    "{label} (unsupported libmpv API v{}; require >= 2.0)",
                                    mpv.api_version_string()
                                ));
                                continue;
                            }
                            return Ok(Arc::new(mpv));
                        }
                        Err(e) => tried.push(format!("{label} (symbol error: {e})")),
                    }
                }
                Err(e) => tried.push(format!("{label} ({e})")),
            }
        }
        Err(LibMpvLoadError {
            message: format!(
                "libmpv v2 not found (tried {}); falling back to HTML5 <video>",
                platform_library_names().join(", ")
            ),
            tried,
        })
    }

    unsafe fn bind(lib: Arc<Library>, loaded_path: String) -> Result<Self, libloading::Error> {
        macro_rules! sym {
            ($name:literal) => {
                *lib.get($name)?
            };
        }
        Ok(Self {
            client_api_version: sym!(b"mpv_client_api_version\0"),
            error_string: sym!(b"mpv_error_string\0"),
            free: sym!(b"mpv_free\0"),
            create: sym!(b"mpv_create\0"),
            initialize: sym!(b"mpv_initialize\0"),
            terminate_destroy: sym!(b"mpv_terminate_destroy\0"),
            set_option_string: sym!(b"mpv_set_option_string\0"),
            set_property_string: sym!(b"mpv_set_property_string\0"),
            set_property_async: sym!(b"mpv_set_property_async\0"),
            get_property: sym!(b"mpv_get_property\0"),
            command: sym!(b"mpv_command\0"),
            command_async: sym!(b"mpv_command_async\0"),
            command_node: sym!(b"mpv_command_node\0"),
            free_node_contents: sym!(b"mpv_free_node_contents\0"),
            observe_property: sym!(b"mpv_observe_property\0"),
            wait_event: sym!(b"mpv_wait_event\0"),
            wakeup: sym!(b"mpv_wakeup\0"),
            render_context_create: sym!(b"mpv_render_context_create\0"),
            render_context_set_update_callback: sym!(b"mpv_render_context_set_update_callback\0"),
            render_context_update: sym!(b"mpv_render_context_update\0"),
            render_context_render: sym!(b"mpv_render_context_render\0"),
            render_context_report_swap: sym!(b"mpv_render_context_report_swap\0"),
            render_context_free: sym!(b"mpv_render_context_free\0"),
            stream_cb_add_ro: sym!(b"mpv_stream_cb_add_ro\0"),
            _lib: lib,
            loaded_path,
        })
    }

    pub fn api_major_version(&self) -> u64 {
        let v = unsafe { (self.client_api_version)() };
        (v >> 16) & 0xffff
    }

    pub fn api_version_string(&self) -> String {
        let v = unsafe { (self.client_api_version)() };
        format!("{}.{}", (v >> 16) & 0xffff, v & 0xffff)
    }

    pub fn err_to_string(&self, err: c_int) -> String {
        let ptr = unsafe { (self.error_string)(err) };
        if ptr.is_null() {
            return format!("mpv error {err}");
        }
        unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_paths_check_bundled_dirs_before_system() {
        let bundled = PathBuf::from("/opt/kyaru/resources");
        let cands = candidate_library_paths(std::slice::from_ref(&bundled));
        assert!(!cands.is_empty());
        assert!(cands[0].starts_with(&bundled));
        let names = platform_library_names();
        assert!(cands
            .last()
            .unwrap()
            .to_string_lossy()
            .ends_with(names.last().unwrap()));
    }

    #[test]
    fn missing_resource_dir_falls_back_gracefully() {
        // Should never panic regardless of whether libmpv is installed on the host.
        let res = LibMpv::load_with_dirs(&[PathBuf::from("/nonexistent/kyaru-mpv-dir")]);
        if let Err(err) = res {
            assert!(err.message.contains("HTML5"));
            assert!(!err.tried.is_empty());
        }
    }
}
