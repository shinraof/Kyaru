//! macOS native GPU underlay placeholder.
//!
//! Until an AppKit `NSOpenGLView` / `CAOpenGLLayer` subview (`NSWindowBelow`
//! the `WKWebView`), `WKWebView` `drawsBackground = NO`, and main-dispatch
//! redraw loop are wired up, this backend explicitly reports
//! `is_supported() == false` so macOS desktop cleanly falls back to HTML5 `<video>`.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use tauri::WebviewWindow;

use crate::db::error::DbError;
use crate::mpv::ffi::{mpv_handle, LibMpv};
use crate::mpv::surface::{NativeVideoSurface, SurfaceRect};

pub struct MacOsOpenGlSurface;

impl MacOsOpenGlSurface {
    pub fn new() -> Self {
        Self
    }
}

impl NativeVideoSurface for MacOsOpenGlSurface {
    fn mount(
        &self,
        _window: &WebviewWindow,
        _lib: Arc<LibMpv>,
        _mpv: *mut mpv_handle,
        _rect: SurfaceRect,
    ) -> Result<(), DbError> {
        Err(DbError::Validation(
            "macOS native OpenGL underlay is not yet enabled; falling back to HTML5 <video>".into(),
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
        "macos-opengl"
    }
}
