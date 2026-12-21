//! Windows native GPU underlay placeholder.
//!
//! Until a dedicated child `HWND` + WGL/ANGLE OpenGL context + `WndProc`
//! redraw loop + WebView2 `DefaultBackgroundColor` transparency shim are
//! wired up, this backend explicitly reports `is_supported() == false` so
//! Windows desktop cleanly and safely falls back to HTML5 `<video>`.

#![cfg(target_os = "windows")]

use std::sync::Arc;

use tauri::WebviewWindow;

use crate::db::error::DbError;
use crate::mpv::ffi::{mpv_handle, LibMpv};
use crate::mpv::surface::{NativeVideoSurface, SurfaceRect};

pub struct WindowsWglSurface;

impl WindowsWglSurface {
    pub fn new() -> Self {
        Self
    }
}

impl NativeVideoSurface for WindowsWglSurface {
    fn mount(
        &self,
        _window: &WebviewWindow,
        _lib: Arc<LibMpv>,
        _mpv: *mut mpv_handle,
        _rect: SurfaceRect,
    ) -> Result<(), DbError> {
        Err(DbError::Validation(
            "Windows native WGL underlay is not yet enabled; falling back to HTML5 <video>".into(),
        ))
    }

    fn set_rect(&self, _window: &WebviewWindow, _rect: SurfaceRect) -> Result<(), DbError> {
        Ok(())
    }

    fn unmount(&self, _window: &WebviewWindow) -> Result<(), DbError> {
        Ok(())
    }

    fn is_mounted(&self) -> bool {
        false
    }

    fn is_supported(&self) -> bool {
        false
    }

    fn backend_name(&self) -> &'static str {
        "windows-wgl"
    }
}
