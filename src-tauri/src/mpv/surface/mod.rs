//! Cross-platform native GPU video underlay behind the transparent Tauri WebView.

use std::ffi::c_void;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::WebviewWindow;

use crate::db::error::DbError;
use crate::mpv::ffi::{mpv_handle, LibMpv};

/// Logical DOM viewport coordinates (CSS px) + device pixel ratio.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub dpr: f64,
}

impl Default for SurfaceRect {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            dpr: 1.0,
        }
    }
}

impl SurfaceRect {
    pub fn physical_width(&self) -> i32 {
        let scale = if self.dpr.is_finite() && self.dpr > 0.0 {
            self.dpr
        } else {
            1.0
        };
        (self.width.max(0.0) * scale).round() as i32
    }

    pub fn physical_height(&self) -> i32 {
        let scale = if self.dpr.is_finite() && self.dpr > 0.0 {
            self.dpr
        } else {
            1.0
        };
        (self.height.max(0.0) * scale).round() as i32
    }

    /// Maps top-left DOM coordinates into bottom-left AppKit coordinates.
    #[allow(dead_code)]
    pub fn to_bottom_left_y(&self, container_height: f64) -> f64 {
        (container_height - self.y - self.height).max(0.0)
    }
}

/// Platform-specific native GPU underlay surface hosting `mpv_render_context`.
pub trait NativeVideoSurface: Send + Sync {
    /// Attaches the GPU underlay beneath the WebView and initializes
    /// `mpv_render_context` (`MPV_RENDER_API_TYPE_OPENGL`).
    fn mount(
        &self,
        window: &WebviewWindow,
        lib: Arc<LibMpv>,
        mpv: *mut mpv_handle,
        rect: SurfaceRect,
    ) -> Result<(), DbError>;

    /// Updates the underlay position/size and device pixel ratio.
    fn set_rect(&self, window: &WebviewWindow, rect: SurfaceRect) -> Result<(), DbError>;

    /// Unregisters the render callback, frees `mpv_render_context` on the GL
    /// thread, hides the surface, and restores opaque WebView drawing.
    fn unmount(&self, window: &WebviewWindow) -> Result<(), DbError>;

    /// Whether the native surface is currently mounted and visible.
    fn is_mounted(&self) -> bool;

    /// Whether this platform's native GPU underlay is implemented and usable.
    fn is_supported(&self) -> bool;

    /// Returns a human-readable platform backend label (e.g. `"gtk-glarea"`).
    fn backend_name(&self) -> &'static str;
}

/// Wrapper making a raw `*mut mpv_handle` movable across main-thread closures.
#[derive(Clone, Copy)]
pub struct SendMpvPtr(pub *mut mpv_handle);
unsafe impl Send for SendMpvPtr {}
unsafe impl Sync for SendMpvPtr {}

/// Wrapper making a raw `*mut c_void` movable for OpenGL `get_proc_address`.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct SendVoidPtr(pub *mut c_void);
unsafe impl Send for SendVoidPtr {}
unsafe impl Sync for SendVoidPtr {}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

pub fn create_platform_surface() -> Box<dyn NativeVideoSurface> {
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxGlAreaSurface::new())
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsWglSurface::new())
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacOsOpenGlSurface::new())
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        Box::new(UnsupportedSurface)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
struct UnsupportedSurface;

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
impl NativeVideoSurface for UnsupportedSurface {
    fn mount(
        &self,
        _window: &WebviewWindow,
        _lib: Arc<LibMpv>,
        _mpv: *mut mpv_handle,
        _rect: SurfaceRect,
    ) -> Result<(), DbError> {
        Err(DbError::Validation(
            "Native video underlay is not supported on this platform".into(),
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
        "unsupported"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_rect_scales_and_maps_bottom_left_coords() {
        let r = SurfaceRect {
            x: 20.0,
            y: 50.0,
            width: 800.0,
            height: 450.0,
            dpr: 1.5,
        };
        assert_eq!(r.physical_width(), 1200);
        assert_eq!(r.physical_height(), 675);
        assert!((r.to_bottom_left_y(720.0) - 220.0).abs() < 1e-6);
    }
}
