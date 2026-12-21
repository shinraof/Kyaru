//! Linux native GPU underlay: `gtk::Overlay` + `gtk::Layout` + `gtk::GLArea`
//! placed underneath the transparent WebKitGTK `WebView` inside the Tauri v2
//! `ApplicationWindow`.
//!
//! * Uses `gtk::Layout` (rather than `gtk::Fixed`) so positioning/sizing the
//!   `GLArea` never raises the window's minimum size on tiling WMs (Hyprland).
//! * Connects `GLArea::connect_render` once per widget lifetime to avoid
//!   stacking duplicate render callbacks across mount/unmount cycles.
//! * Runs main-thread teardown inline when already on the GTK main thread
//!   (e.g. `tauri::RunEvent::Exit`) to prevent shutdown deadlocks.

use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use gdk::RGBA;
use gtk::prelude::*;
use tauri::WebviewWindow;
use webkit2gtk::WebViewExt;

use crate::db::error::DbError;
use crate::mpv::ffi::{
    mpv_handle, mpv_opengl_fbo, mpv_opengl_init_params, mpv_render_context, mpv_render_param,
    LibMpv, MPV_RENDER_API_TYPE_OPENGL, MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_PARAM_FLIP_Y,
    MPV_RENDER_PARAM_INVALID, MPV_RENDER_PARAM_OPENGL_FBO, MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
    MPV_RENDER_UPDATE_FRAME,
};
use crate::mpv::surface::{NativeVideoSurface, SendMpvPtr, SurfaceRect};

const GL_FRAMEBUFFER_BINDING: c_uint = 0x8CA6;

type GlGetIntegervFn = unsafe extern "C" fn(pname: c_uint, data: *mut c_int);
type ProcAddrFn = unsafe extern "C" fn(name: *const c_char) -> *mut c_void;

struct GlState {
    lib: Arc<LibMpv>,
    render_ctx: *mut mpv_render_context,
    update_token: Box<AtomicBool>,
    gl_get_integerv: Option<GlGetIntegervFn>,
    alive: Arc<AtomicBool>,
    gl_area: gtk::GLArea,
    layout: gtk::Layout,
    overlay_installed: bool,
    webview: webkit2gtk::WebView,
    rect: SurfaceRect,
}

// All `GlState` accesses occur exclusively on the GTK main thread via `thread_local!`.
thread_local! {
    static GTK_STATE: RefCell<Option<GlState>> = const { RefCell::new(None) };
}

pub struct LinuxGlAreaSurface {
    mounted: Arc<AtomicBool>,
}

impl LinuxGlAreaSurface {
    pub fn new() -> Self {
        Self {
            mounted: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn cached_egl_proc() -> Option<ProcAddrFn> {
    static CELL: OnceLock<Option<ProcAddrFn>> = OnceLock::new();
    *CELL.get_or_init(|| {
        let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"eglGetProcAddress".as_ptr()) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { std::mem::transmute::<*mut c_void, ProcAddrFn>(ptr) })
        }
    })
}

fn cached_glx_proc() -> Option<ProcAddrFn> {
    static CELL: OnceLock<Option<ProcAddrFn>> = OnceLock::new();
    *CELL.get_or_init(|| {
        let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"glXGetProcAddressARB".as_ptr()) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { std::mem::transmute::<*mut c_void, ProcAddrFn>(ptr) })
        }
    })
}

unsafe extern "C" fn resolve_gl_proc_address(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    if name.is_null() {
        return std::ptr::null_mut();
    }
    if let Some(egl_fn) = cached_egl_proc() {
        let addr = egl_fn(name);
        if !addr.is_null() {
            return addr;
        }
    }
    if let Some(glx_fn) = cached_glx_proc() {
        let addr = glx_fn(name);
        if !addr.is_null() {
            return addr;
        }
    }
    libc::dlsym(libc::RTLD_DEFAULT, name)
}

unsafe extern "C" fn mpv_update_cb(cb_ctx: *mut c_void) {
    if cb_ctx.is_null() {
        return;
    }
    let alive = &*(cb_ctx as *const AtomicBool);
    if !alive.load(Ordering::Acquire) {
        return;
    }
    glib::idle_add_once(|| {
        GTK_STATE.with(|cell| {
            if let Ok(borrow) = cell.try_borrow() {
                if let Some(st) = borrow.as_ref() {
                    if st.alive.load(Ordering::Acquire) && st.gl_area.is_visible() {
                        st.gl_area.queue_render();
                    }
                }
            }
        });
    });
}

fn run_on_gtk_main_sync<T, F>(window: &WebviewWindow, f: F) -> Result<T, DbError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    if glib::MainContext::default().is_owner() {
        return Ok(f());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    window
        .run_on_main_thread(move || {
            let _ = tx.send(f());
        })
        .map_err(|e| DbError::Validation(format!("Failed to dispatch to GTK main thread: {e}")))?;
    rx.recv_timeout(std::time::Duration::from_secs(5))
        .map_err(|_| DbError::Validation("GTK main thread did not complete surface request".into()))
}

fn ensure_gl_area_attached(
    window: &WebviewWindow,
    rect: SurfaceRect,
) -> Result<(gtk::GLArea, gtk::Layout, webkit2gtk::WebView, bool), DbError> {
    let existing = GTK_STATE.with(|cell| {
        cell.borrow().as_ref().map(|st| {
            (
                st.gl_area.clone(),
                st.layout.clone(),
                st.webview.clone(),
                st.overlay_installed,
            )
        })
    });
    if let Some(found) = existing {
        return Ok(found);
    }

    let app_window = window
        .gtk_window()
        .map_err(|e| DbError::Validation(format!("GTK window unavailable: {e}")))?;
    let vbox = window
        .default_vbox()
        .map_err(|e| DbError::Validation(format!("GTK default vbox unavailable: {e}")))?;

    let webview = {
        thread_local! {
            static LAST_WV: RefCell<Option<webkit2gtk::WebView>> = const { RefCell::new(None) };
        }
        let _ = window.with_webview(move |wv| {
            LAST_WV.with(|cell| {
                *cell.borrow_mut() = Some(wv.inner());
            });
        });
        LAST_WV
            .with(|cell| cell.borrow_mut().take())
            .ok_or_else(|| DbError::Validation("Failed to acquire WebKitGTK WebView".into()))?
    };

    // Enable RGBA visual so transparent WebView cutouts composite over the GLArea.
    if let Some(screen) = gtk::prelude::GtkWindowExt::screen(&app_window) {
        if let Some(visual) = screen.rgba_visual() {
            app_window.set_visual(Some(&visual));
        }
    }
    app_window.set_app_paintable(true);

    // `gtk::Layout` never inflates the top-level window's minimum size when children
    // are positioned or resized, keeping Hyprland tiling shrink behavior intact.
    let layout = gtk::Layout::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    layout.set_hexpand(true);
    layout.set_vexpand(true);

    let gl_area = gtk::GLArea::new();
    gl_area.set_auto_render(false);
    gl_area.set_has_alpha(false);
    gl_area.set_can_focus(false);
    gl_area.set_sensitive(false);
    gl_area.set_size_request(
        rect.width.max(1.0).round() as i32,
        rect.height.max(1.0).round() as i32,
    );
    layout.put(&gl_area, rect.x.max(0.0).round() as i32, rect.y.max(0.0).round() as i32);

    // Connect the `render` handler ONCE for the lifetime of this `GLArea` so
    // repeated mount/unmount cycles never stack duplicate callbacks.
    gl_area.connect_render(|area, _ctx| {
        GTK_STATE.with(|cell| {
            let Ok(mut borrow) = cell.try_borrow_mut() else {
                return glib::Propagation::Stop;
            };
            let Some(st) = borrow.as_mut() else {
                return glib::Propagation::Stop;
            };
            if st.render_ctx.is_null() || !st.alive.load(Ordering::Acquire) {
                return glib::Propagation::Stop;
            }
            let flags = unsafe { (st.lib.render_context_update)(st.render_ctx) };
            let _ = flags & MPV_RENDER_UPDATE_FRAME;

            let mut fbo_id: c_int = 0;
            if let Some(get_int) = st.gl_get_integerv {
                unsafe { get_int(GL_FRAMEBUFFER_BINDING, &mut fbo_id) };
            }
            let scale = area.scale_factor().max(1);
            let w = (area.allocated_width() * scale).max(1);
            let h = (area.allocated_height() * scale).max(1);
            let mut fbo = mpv_opengl_fbo {
                fbo: fbo_id,
                w,
                h,
                internal_format: 0,
            };
            let mut flip_y: c_int = 1;
            let mut params = [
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
            let rc = unsafe { (st.lib.render_context_render)(st.render_ctx, params.as_mut_ptr()) };
            if rc == 0 {
                unsafe { (st.lib.render_context_report_swap)(st.render_ctx) };
            }
            glib::Propagation::Stop
        })
    });

    // Reparent `vbox` over `layout` inside a `gtk::Overlay` so WebView sits on top.
    let mut overlay_installed = false;
    if let Some(parent) = vbox.parent() {
        if let Ok(overlay) = parent.clone().downcast::<gtk::Overlay>() {
            if overlay.child().is_none() {
                overlay.add(&layout);
            }
            overlay.reorder_overlay(&vbox, -1);
            overlay_installed = true;
        } else if parent == app_window.clone().upcast::<gtk::Widget>() {
            app_window.remove(&vbox);
            let overlay = gtk::Overlay::new();
            overlay.add(&layout);
            overlay.add_overlay(&vbox);
            overlay.set_overlay_pass_through(&vbox, false);
            app_window.add(&overlay);
            overlay.show_all();
            overlay_installed = true;
        }
    }

    Ok((gl_area, layout, webview, overlay_installed))
}

fn init_render_context(st: &mut GlState, mpv_ptr: *mut mpv_handle) -> Result<(), DbError> {
    st.gl_area.realize();
    st.gl_area.make_current();
    if let Some(err) = st.gl_area.error() {
        return Err(DbError::Validation(format!("GTK GLArea error: {err}")));
    }

    let get_int_ptr =
        unsafe { resolve_gl_proc_address(std::ptr::null_mut(), c"glGetIntegerv".as_ptr()) };
    if !get_int_ptr.is_null() {
        st.gl_get_integerv =
            Some(unsafe { std::mem::transmute::<*mut c_void, GlGetIntegervFn>(get_int_ptr) });
    }

    let mut gl_init = mpv_opengl_init_params {
        get_proc_address: Some(resolve_gl_proc_address),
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
    let status =
        unsafe { (st.lib.render_context_create)(&mut render_ctx, mpv_ptr, params.as_mut_ptr()) };
    if status < 0 || render_ctx.is_null() {
        return Err(DbError::Validation(format!(
            "mpv_render_context_create failed: {}",
            st.lib.err_to_string(status)
        )));
    }
    st.render_ctx = render_ctx;
    st.alive.store(true, Ordering::Release);
    let cb_ptr = (&*st.update_token as *const AtomicBool) as *mut c_void;
    st.update_token.store(true, Ordering::Release);
    unsafe {
        (st.lib.render_context_set_update_callback)(render_ctx, Some(mpv_update_cb), cb_ptr);
    }
    Ok(())
}

impl NativeVideoSurface for LinuxGlAreaSurface {
    fn mount(
        &self,
        window: &WebviewWindow,
        lib: Arc<LibMpv>,
        mpv: *mut mpv_handle,
        rect: SurfaceRect,
    ) -> Result<(), DbError> {
        let win = window.clone();
        let mpv_addr = SendMpvPtr(mpv).0 as usize;
        let mounted_flag = Arc::clone(&self.mounted);

        run_on_gtk_main_sync(window, move || {
            let already_mounted = GTK_STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .is_some_and(|st| !st.render_ctx.is_null())
            });
            if already_mounted {
                GTK_STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        st.webview
                            .set_background_color(&RGBA::new(0.0, 0.0, 0.0, 0.0));
                        st.gl_area.set_visible(true);
                        st.layout.set_visible(true);
                        apply_rect(&st.layout, &st.gl_area, rect);
                        st.rect = rect;
                        st.gl_area.queue_render();
                    }
                });
                mounted_flag.store(true, Ordering::Release);
                return Ok(());
            }

            let (gl_area, layout, webview, overlay_installed) =
                ensure_gl_area_attached(&win, rect)?;
            webview.set_background_color(&RGBA::new(0.0, 0.0, 0.0, 0.0));
            gl_area.set_visible(true);
            layout.set_visible(true);
            apply_rect(&layout, &gl_area, rect);

            let alive = Arc::new(AtomicBool::new(false));
            let mut state = GlState {
                lib,
                render_ctx: std::ptr::null_mut(),
                update_token: Box::new(AtomicBool::new(false)),
                gl_get_integerv: None,
                alive,
                gl_area,
                layout,
                overlay_installed,
                webview,
                rect,
            };
            init_render_context(&mut state, mpv_addr as *mut mpv_handle)?;
            state.gl_area.queue_render();
            GTK_STATE.with(|cell| {
                *cell.borrow_mut() = Some(state);
            });
            mounted_flag.store(true, Ordering::Release);
            Ok(())
        })?
    }

    fn set_rect(&self, window: &WebviewWindow, rect: SurfaceRect) -> Result<(), DbError> {
        let win = window.clone();
        let _ = win.run_on_main_thread(move || {
            GTK_STATE.with(|cell| {
                if let Ok(mut borrow) = cell.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        apply_rect(&st.layout, &st.gl_area, rect);
                        st.rect = rect;
                        if st.gl_area.is_visible() {
                            st.gl_area.queue_render();
                        }
                    }
                }
            });
        });
        Ok(())
    }

    fn unmount(&self, window: &WebviewWindow) -> Result<(), DbError> {
        let mounted_flag = Arc::clone(&self.mounted);
        let _ = run_on_gtk_main_sync(window, move || {
            GTK_STATE.with(|cell| {
                if let Ok(mut borrow) = cell.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        // 1. Stop callbacks before freeing render context.
                        st.alive.store(false, Ordering::Release);
                        st.update_token.store(false, Ordering::Release);
                        if !st.render_ctx.is_null() {
                            unsafe {
                                (st.lib.render_context_set_update_callback)(
                                    st.render_ctx,
                                    None,
                                    std::ptr::null_mut(),
                                );
                            }
                            // 2. Free render context on the GL context thread.
                            st.gl_area.make_current();
                            unsafe { (st.lib.render_context_free)(st.render_ctx) };
                            st.render_ctx = std::ptr::null_mut();
                        }
                        // 3. Hide underlay so non-Watch tabs pay zero compositing cost.
                        // CSS restores the active light/dark/custom theme background on `#root`.
                        st.gl_area.set_visible(false);
                        st.layout.set_visible(false);
                    }
                }
            });
            mounted_flag.store(false, Ordering::Release);
        });
        Ok(())
    }

    fn is_mounted(&self) -> bool {
        self.mounted.load(Ordering::Acquire)
    }

    fn is_supported(&self) -> bool {
        true
    }

    fn backend_name(&self) -> &'static str {
        "gtk-glarea"
    }
}

fn apply_rect(layout: &gtk::Layout, gl_area: &gtk::GLArea, rect: SurfaceRect) {
    let x = rect.x.max(0.0).round() as i32;
    let y = rect.y.max(0.0).round() as i32;
    let w = rect.width.max(1.0).round() as i32;
    let h = rect.height.max(1.0).round() as i32;
    layout.move_(gl_area, x, y);
    gl_area.set_size_request(w, h);
    layout.queue_resize();
}
