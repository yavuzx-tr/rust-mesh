//! Screen and window capture.
//!
//! X11 (and XWayland) via `x11rb` `GetImage`, pure Rust with no system libraries.
//! Native Wayland capture requires the XDG ScreenCast portal + PipeWire stream, which is
//! not included in this build; [`capture_backend`] reports which path is available.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, ImageFormat};
use x11rb::rust_connection::RustConnection;

#[derive(Debug, thiserror::Error)]
pub enum ScreenError {
    #[error("no X11 display available (native Wayland screen capture needs the XDG ScreenCast portal)")]
    NoDisplay,
    #[error("X11 error: {0}")]
    X11(String),
}

/// Which capture path this session supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureBackend {
    X11,
    /// Running under Wayland with XWayland: only X11 windows are visible to capture.
    XWayland,
    Unavailable,
}

pub fn capture_backend() -> CaptureBackend {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland");
    let x11 = std::env::var_os("DISPLAY").is_some();
    match (x11, wayland) {
        (true, false) => CaptureBackend::X11,
        (true, true) => CaptureBackend::XWayland,
        _ => CaptureBackend::Unavailable,
    }
}

/// A capturable source shown in the pre-stream picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureSource {
    pub id: u32,
    pub name: String,
    pub is_window: bool,
    pub width: u16,
    pub height: u16,
}

/// A live X11 capture session.
pub struct ScreenCapture {
    conn: RustConnection,
    root: u32,
}

impl ScreenCapture {
    pub fn connect() -> Result<Self, ScreenError> {
        if capture_backend() == CaptureBackend::Unavailable {
            return Err(ScreenError::NoDisplay);
        }
        let (conn, screen_num) = x11rb::connect(None).map_err(|e| ScreenError::X11(e.to_string()))?;
        let root = conn.setup().roots[screen_num].root;
        Ok(Self { conn, root })
    }

    /// Entire screen plus top-level windows from `_NET_CLIENT_LIST`.
    pub fn sources(&self) -> Result<Vec<CaptureSource>, ScreenError> {
        let x = |e: &dyn std::fmt::Display| ScreenError::X11(e.to_string());
        let geo = self.conn.get_geometry(self.root).map_err(|e| x(&e))?.reply().map_err(|e| x(&e))?;
        let mut out =
            vec![CaptureSource { id: self.root, name: "Entire Screen".into(), is_window: false, width: geo.width, height: geo.height }];
        let client_list = self.conn.intern_atom(false, b"_NET_CLIENT_LIST").map_err(|e| x(&e))?.reply().map_err(|e| x(&e))?.atom;
        let net_name = self.conn.intern_atom(false, b"_NET_WM_NAME").map_err(|e| x(&e))?.reply().map_err(|e| x(&e))?.atom;
        let utf8 = self.conn.intern_atom(false, b"UTF8_STRING").map_err(|e| x(&e))?.reply().map_err(|e| x(&e))?.atom;
        if let Ok(reply) = self.conn.get_property(false, self.root, client_list, AtomEnum::WINDOW, 0, 1024).map_err(|e| x(&e))?.reply() {
            for w in reply.value32().into_iter().flatten() {
                let name = self
                    .conn
                    .get_property(false, w, net_name, utf8, 0, 256)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| String::from_utf8_lossy(&r.value).to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Window 0x{w:x}"));
                if let Ok(g) = self.conn.get_geometry(w).map_err(|e| x(&e))?.reply() {
                    out.push(CaptureSource { id: w, name, is_window: true, width: g.width, height: g.height });
                }
            }
        }
        Ok(out)
    }

    /// Grab a source as RGB24 `(width, height, pixels)`.
    pub fn grab(&self, source: &CaptureSource) -> Result<(usize, usize, Vec<u8>), ScreenError> {
        let x = |e: &dyn std::fmt::Display| ScreenError::X11(e.to_string());
        let reply = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, source.id, 0, 0, source.width, source.height, !0)
            .map_err(|e| x(&e))?
            .reply()
            .map_err(|e| x(&e))?;
        let (w, h) = (source.width as usize, source.height as usize);
        let bpp = if reply.data.len() >= w * h * 4 { 4 } else { 3 };
        let mut rgb = Vec::with_capacity(w * h * 3);
        for px in reply.data.chunks_exact(bpp).take(w * h) {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]); // BGRX → RGB
        }
        Ok((w, h, rgb))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_detection_is_consistent() {
        let b = capture_backend();
        if b == CaptureBackend::Unavailable {
            assert!(ScreenCapture::connect().is_err());
        }
    }
}
