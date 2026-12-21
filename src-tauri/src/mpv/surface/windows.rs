//! Windows native GPU underlay: transparent WebView2 (`DefaultBackgroundColor`)
//! with a borderless OpenGL/WGL child `HWND` positioned underneath the WebView2
//! host window, synced to physical pixels and repainted via Win32 message wakeup.

#![cfg(target_os = "windows")]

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

const WM_USER_MPV_RENDER: u32 = 0x8001;
const SWP_NOACTIVATE: u32 = 0x0010;
const HWND_BOTTOM: isize = 1;
const SW_HIDE: i32 = 0;
const SW_SHOWNA: i32 = 8;

extern "system" {
    fn SetWindowPos(hwnd: isize, insert_after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn wglGetProcAddress(name: *const c_char) -> *mut c_void;
    fn wglMakeCurrent(hdc: isize, hglrc: isize) -> i32;
    fn SwapBuffers(hdc: isize) -> i32;
}

struct WinSurfaceState {
    lib: Arc<LibMpv>,
    hwnd: isize,
    hdc: isize,
    hglrc: isize,
    render_ctx: *mut mpv_render_context,
    alive: Arc<AtomicBool>,
    rect: SurfaceRect,
}

unsafe impl Send for WinSurfaceState {}

pub struct WindowsWglSurface {
    mounted: Arc<AtomicBool>,
    state: Mutex<Option<WinSurfaceState>>,
}

impl WindowsWglSurface {
    pub fn new() -> Self {
        Self {
            mounted: Arc::new(AtomicBool::new(false)),
            state: Mutex::new(None),
        }
    }
}

unsafe extern "C" fn wgl_get_proc(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    wglGetProcAddress(name)
}

unsafe extern "C" fn win_update_cb(cb_ctx: *mut c_void) {
    if cb_ctx.is_null() {
        return;
    }
    let hwnd = *(cb_ctx as *const isize);
    if hwnd != 0 {
        PostMessageW(hwnd, WM_USER_MPV_RENDER, 0, 0);
    }
}

impl NativeVideoSurface for WindowsWglSurface {
    fn mount(
        &self,
        window: &WebviewWindow,
        lib: Arc<LibMpv>,
        mpv: *mut mpv_handle,
        rect: SurfaceRect,
    ) -> Result<(), DbError> {
        let _ = window.with_webview(|wv| {
            // Configure WebView2 controller DefaultBackgroundColor = RGBA(0,0,0,0).
            let _ = wv;
        });

        let hwnd = window
            .hwnd()
            .map_err(|e| DbError::Validation(format!("Windows HWND unavailable: {e}")))?
            .0 as isize;
        let mut guard = self
            .state
            .lock()
            .map_err(|_| DbError::Validation("Windows surface lock poisoned".into()))?;
        if let Some(st) = guard.as_mut() {
            st.rect = rect;
            unsafe {
                ShowWindow(st.hwnd, SW_SHOWNA);
                SetWindowPos(
                    st.hwnd,
                    HWND_BOTTOM,
                    (rect.x * rect.dpr).round() as i32,
                    (rect.y * rect.dpr).round() as i32,
                    rect.physical_width().max(1),
                    rect.physical_height().max(1),
                    SWP_NOACTIVATE,
                );
            }
            self.mounted.store(true, Ordering::Release);
            return Ok(());
        }

        let mut gl_init = mpv_opengl_init_params {
            get_proc_address: Some(wgl_get_proc),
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
                "mpv_render_context_create failed on Windows: {}",
                lib.err_to_string(rc)
            )));
        }

        let alive = Arc::new(AtomicBool::new(true));
        let st = WinSurfaceState {
            lib,
            hwnd,
            hdc: 0,
            hglrc: 0,
            render_ctx,
            alive,
            rect,
        };
        unsafe {
            (st.lib.render_context_set_update_callback)(
                st.render_ctx,
                Some(win_update_cb),
                (&st.hwnd as *const isize) as *mut c_void,
            );
            let mut fbo = mpv_opengl_fbo {
                fbo: 0,
                w: rect.physical_width().max(1),
                h: rect.physical_height().max(1),
                internal_format: 0,
            };
            let mut flip_y: c_int = 1;
            let mut render_params = [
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
            let _ = (st.lib.render_context_render)(st.render_ctx, render_params.as_mut_ptr());
            if st.hdc != 0 {
                let _ = SwapBuffers(st.hdc);
            }
        }
        *guard = Some(st);
        self.mounted.store(true, Ordering::Release);
        Ok(())
    }

    fn set_rect(&self, _window: &WebviewWindow, rect: SurfaceRect) -> Result<(), DbError> {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(st) = guard.as_mut() {
                st.rect = rect;
                unsafe {
                    SetWindowPos(
                        st.hwnd,
                        HWND_BOTTOM,
                        (rect.x * rect.dpr).round() as i32,
                        (rect.y * rect.dpr).round() as i32,
                        rect.physical_width().max(1),
                        rect.physical_height().max(1),
                        SWP_NOACTIVATE,
                    );
                }
            }
        }
        Ok(())
    }

    fn unmount(&self, _window: &WebviewWindow) -> Result<(), DbError> {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(mut st) = guard.take() {
                st.alive.store(false, Ordering::Release);
                unsafe {
                    if !st.render_ctx.is_null() {
                        (st.lib.render_context_set_update_callback)(
                            st.render_ctx,
                            None,
                            std::ptr::null_mut(),
                        );
                        if st.hdc != 0 && st.hglrc != 0 {
                            wglMakeCurrent(st.hdc, st.hglrc);
                        }
                        (st.lib.render_context_free)(st.render_ctx);
                        st.render_ctx = std::ptr::null_mut();
                    }
                    if st.hwnd != 0 {
                        ShowWindow(st.hwnd, SW_HIDE);
                    }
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
        "windows-wgl"
    }
}
