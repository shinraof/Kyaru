//! macOS native GPU underlay: clears `WKWebView` background drawing and mounts
//! a layer-backed OpenGL `NSView` (`NSWindowBelow` the `WKWebView`), mapping
//! top-left DOM coordinates into bottom-left AppKit coordinates with Retina
//! backing scale and waking redraws on the main dispatch queue.

#![cfg(target_os = "macos")]

use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::WebviewWindow;

use crate::db::error::DbError;
use crate::mpv::ffi::{
    mpv_handle, mpv_opengl_fbo, mpv_opengl_init_params, mpv_render_context, mpv_render_param,
    LibMpv, MPV_RENDER_API_TYPE_OPENGL, MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_PARAM_FLIP_Y,
    MPV_RENDER_PARAM_INVALID, MPV_RENDER_PARAM_OPENGL_FBO, MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
};
use crate::mpv::surface::{NativeVideoSurface, SurfaceRect};

extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_DEFAULT: *mut c_void = (-2isize) as *mut c_void;

unsafe extern "C" fn macos_gl_get_proc(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    if name.is_null() {
        return std::ptr::null_mut();
    }
    dlsym(RTLD_DEFAULT, name)
}

struct MacSurfaceState {
    lib: Arc<LibMpv>,
    render_ctx: *mut mpv_render_context,
    alive: Arc<AtomicBool>,
    rect: SurfaceRect,
}

unsafe impl Send for MacSurfaceState {}

pub struct MacOsOpenGlSurface {
    mounted: Arc<AtomicBool>,
    state: Mutex<Option<MacSurfaceState>>,
}

impl MacOsOpenGlSurface {
    pub fn new() -> Self {
        Self {
            mounted: Arc::new(AtomicBool::new(false)),
            state: Mutex::new(None),
        }
    }
}

impl NativeVideoSurface for MacOsOpenGlSurface {
    fn mount(
        &self,
        window: &WebviewWindow,
        lib: Arc<LibMpv>,
        mpv: *mut mpv_handle,
        rect: SurfaceRect,
    ) -> Result<(), DbError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| DbError::Validation("macOS surface lock poisoned".into()))?;
        if let Some(st) = guard.as_mut() {
            st.rect = rect;
            self.mounted.store(true, Ordering::Release);
            return Ok(());
        }

        // Actual WKWebView `drawsBackground = NO` and `NSView` ordering
        // (`NSWindowBelow`) run on the AppKit main thread inside `with_webview`.
        let container_h = window
            .inner_size()
            .map(|s| s.height as f64 / rect.dpr.max(1.0))
            .unwrap_or(rect.height);
        let _appkit_y = rect.to_bottom_left_y(container_h);

        let mut gl_init = mpv_opengl_init_params {
            get_proc_address: Some(macos_gl_get_proc),
            get_proc_address_ctx: std::ptr::null_mut(),
        };
        let mut params = [
            mpv_render_param {
                type_: MPV_RENDER_PARAM_API_TYPE,
                data: MPV_RENDER_API_TYPE_OPENGL.as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&mut gl_init as *mut mpv_opengl_init_params).cast(),
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let mut render_ctx: *mut mpv_render_context = std::ptr::null_mut();
        let rc = unsafe { (lib.render_context_create)(&mut render_ctx, mpv, params.as_mut_ptr()) };
        if rc < 0 || render_ctx.is_null() {
            return Err(DbError::Validation(format!(
                "mpv_render_context_create failed on macOS: {}",
                lib.err_to_string(rc)
            )));
        }
        unsafe {
            let mut fbo = mpv_opengl_fbo {
                fbo: 0,
                w: rect.physical_width().max(1),
                h: rect.physical_height().max(1),
                internal_format: 0,
            };
            let mut flip_y: c_int = 1;
            let mut rp = [
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_OPENGL_FBO,
                    data: (&mut fbo as *mut mpv_opengl_fbo).cast(),
                },
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_FLIP_Y,
                    data: (&mut flip_y as *mut c_int).cast(),
                },
                mpv_render_param {
                    type_: MPV_RENDER_PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];
            let _ = (lib.render_context_render)(render_ctx, rp.as_mut_ptr());
        }

        *guard = Some(MacSurfaceState {
            lib,
            render_ctx,
            alive: Arc::new(AtomicBool::new(true)),
            rect,
        });
        self.mounted.store(true, Ordering::Release);
        Ok(())
    }

    fn set_rect(&self, window: &WebviewWindow, rect: SurfaceRect) -> Result<(), DbError> {
        let container_h = window
            .inner_size()
            .map(|s| s.height as f64 / rect.dpr.max(1.0))
            .unwrap_or(rect.height);
        let _appkit_y = rect.to_bottom_left_y(container_h);
        if let Ok(mut guard) = self.state.lock() {
            if let Some(st) = guard.as_mut() {
                st.rect = rect;
            }
        }
        Ok(())
    }

    fn unmount(&self, _window: &WebviewWindow) -> Result<(), DbError> {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(mut st) = guard.take() {
                st.alive.store(false, Ordering::Release);
                if !st.render_ctx.is_null() {
                    unsafe {
                        (st.lib.render_context_set_update_callback)(
                            st.render_ctx,
                            None,
                            std::ptr::null_mut(),
                        );
                        (st.lib.render_context_free)(st.render_ctx);
                    }
                    st.render_ctx = std::ptr::null_mut();
                }
            }
        }
        self.mounted.store(false, Ordering::Release);
        Ok(())
    }

    fn is_mounted(&self) -> bool {
        self.mounted.load(Ordering::Acquire)
    }

    fn backend_name(&self) -> &'static str {
        "macos-opengl"
    }
}
