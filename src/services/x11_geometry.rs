//! X11 window geometry detection for Hearthstone.
//!
//! Uses X11/XWayland to find the Hearthstone window and query its geometry.
//! This works even on Wayland systems because Wine/Proton uses XWayland.

use tracing::{debug, trace, warn};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window};
use x11rb::rust_connection::RustConnection;

/// Window geometry in screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGeometry {
    /// X position of the window's top-left corner.
    pub x: i32,
    /// Y position of the window's top-left corner.
    pub y: i32,
    /// Width of the window.
    pub width: u32,
    /// Height of the window.
    pub height: u32,
}

/// Errors that can occur during X11 operations.
#[derive(Debug, thiserror::Error)]
pub enum X11Error {
    #[error("Failed to connect to X11 display: {0}")]
    ConnectionFailed(#[from] x11rb::errors::ConnectError),

    #[error("X11 protocol error: {0}")]
    ProtocolError(#[from] x11rb::errors::ConnectionError),

    #[error("X11 reply error: {0}")]
    ReplyError(#[from] x11rb::errors::ReplyError),

    #[error("X11 not available")]
    NotAvailable,
}

/// X11 geometry detector for finding Hearthstone window position.
pub struct X11GeometryDetector {
    conn: RustConnection,
    root: Window,
    atom_wm_name: Atom,
    atom_wm_class: Atom,
    atom_net_wm_name: Atom,
    atom_utf8_string: Atom,
}

impl X11GeometryDetector {
    /// Create a new X11 geometry detector.
    ///
    /// Attempts to connect to the X11 display. Returns `None` if X11 is not available.
    pub fn new() -> Result<Self, X11Error> {
        let (conn, screen_num) = RustConnection::connect(None)?;
        let setup = conn.setup();
        let screen = &setup.roots[screen_num];
        let root = screen.root;

        // Intern atoms we'll need for property queries
        let atom_wm_name = conn.intern_atom(false, b"WM_NAME")?.reply()?.atom;
        let atom_wm_class = conn.intern_atom(false, b"WM_CLASS")?.reply()?.atom;
        let atom_net_wm_name = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
        let atom_utf8_string = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;

        debug!("X11 connection established, root window: {}", root);

        Ok(Self {
            conn,
            root,
            atom_wm_name,
            atom_wm_class,
            atom_net_wm_name,
            atom_utf8_string,
        })
    }

    /// Find the Hearthstone window and return its geometry.
    ///
    /// Returns `None` if the window is not found.
    pub fn find_hearthstone_geometry(&self) -> Result<Option<WindowGeometry>, X11Error> {
        let window = self.find_hearthstone_window()?;

        match window {
            Some(win) => {
                let geometry = self.get_window_geometry(win)?;
                Ok(Some(geometry))
            }
            None => Ok(None),
        }
    }

    /// Find the Hearthstone window by searching the window tree.
    pub fn find_hearthstone_window(&self) -> Result<Option<Window>, X11Error> {
        self.find_window_recursive(self.root)
    }

    /// Recursively search the window tree for Hearthstone.
    fn find_window_recursive(&self, window: Window) -> Result<Option<Window>, X11Error> {
        // Check if this window is Hearthstone
        if self.is_hearthstone_window(window)? {
            return Ok(Some(window));
        }

        // Query children
        let reply = self.conn.query_tree(window)?.reply()?;

        for child in reply.children {
            if let Some(found) = self.find_window_recursive(child)? {
                return Ok(Some(found));
            }
        }

        Ok(None)
    }

    /// Check if a window is the Hearthstone window.
    fn is_hearthstone_window(&self, window: Window) -> Result<bool, X11Error> {
        // Check WM_CLASS first (more reliable for Wine windows)
        if let Some(wm_class) = self.get_wm_class(window)? {
            let class_lower = wm_class.to_lowercase();
            if class_lower.contains("hearthstone") {
                debug!(
                    "Found Hearthstone window {} via WM_CLASS: {}",
                    window, wm_class
                );
                return Ok(true);
            }
        }

        // Check _NET_WM_NAME (modern window title)
        if let Some(name) = self.get_net_wm_name(window)? {
            let name_lower = name.to_lowercase();
            if name_lower.contains("hearthstone") {
                debug!(
                    "Found Hearthstone window {} via _NET_WM_NAME: {}",
                    window, name
                );
                return Ok(true);
            }
        }

        // Check WM_NAME (legacy window title)
        if let Some(name) = self.get_wm_name(window)? {
            let name_lower = name.to_lowercase();
            if name_lower.contains("hearthstone") {
                debug!("Found Hearthstone window {} via WM_NAME: {}", window, name);
                return Ok(true);
            }
        }

        Ok(false)
    }

    /// Get WM_CLASS property from a window.
    fn get_wm_class(&self, window: Window) -> Result<Option<String>, X11Error> {
        let reply = self
            .conn
            .get_property(false, window, self.atom_wm_class, AtomEnum::STRING, 0, 1024)?
            .reply()?;

        if reply.value.is_empty() {
            return Ok(None);
        }

        // WM_CLASS is null-separated: "instance\0class\0"
        // We want both parts for matching
        let value = String::from_utf8_lossy(&reply.value).to_string();
        trace!("Window {} WM_CLASS: {:?}", window, value);
        Ok(Some(value))
    }

    /// Get _NET_WM_NAME property from a window.
    fn get_net_wm_name(&self, window: Window) -> Result<Option<String>, X11Error> {
        let reply = self
            .conn
            .get_property(
                false,
                window,
                self.atom_net_wm_name,
                self.atom_utf8_string,
                0,
                1024,
            )?
            .reply()?;

        if reply.value.is_empty() {
            return Ok(None);
        }

        let name = String::from_utf8_lossy(&reply.value).to_string();
        trace!("Window {} _NET_WM_NAME: {}", window, name);
        Ok(Some(name))
    }

    /// Get WM_NAME property from a window.
    fn get_wm_name(&self, window: Window) -> Result<Option<String>, X11Error> {
        let reply = self
            .conn
            .get_property(false, window, self.atom_wm_name, AtomEnum::STRING, 0, 1024)?
            .reply()?;

        if reply.value.is_empty() {
            return Ok(None);
        }

        let name = String::from_utf8_lossy(&reply.value).to_string();
        trace!("Window {} WM_NAME: {}", window, name);
        Ok(Some(name))
    }

    /// Get the geometry of a window in screen coordinates.
    pub fn get_window_geometry(&self, window: Window) -> Result<WindowGeometry, X11Error> {
        // Get window geometry relative to parent
        let geom = self.conn.get_geometry(window)?.reply()?;

        // Translate coordinates to screen coordinates (relative to root)
        let translated = self
            .conn
            .translate_coordinates(window, self.root, 0, 0)?
            .reply()?;

        let geometry = WindowGeometry {
            x: translated.dst_x as i32,
            y: translated.dst_y as i32,
            width: geom.width as u32,
            height: geom.height as u32,
        };

        debug!(
            "Window {} geometry: x={}, y={}, width={}, height={}",
            window, geometry.x, geometry.y, geometry.width, geometry.height
        );

        Ok(geometry)
    }
}

/// Try to find Hearthstone window geometry.
///
/// This is a convenience function that creates a detector, finds the window,
/// and returns its geometry. Returns `None` if X11 is unavailable or window not found.
pub fn find_hearthstone_geometry() -> Option<WindowGeometry> {
    match X11GeometryDetector::new() {
        Ok(detector) => match detector.find_hearthstone_geometry() {
            Ok(geometry) => geometry,
            Err(e) => {
                warn!("Failed to query Hearthstone geometry: {}", e);
                None
            }
        },
        Err(e) => {
            warn!("Failed to connect to X11: {}", e);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_window_geometry_eq() {
        let g1 = WindowGeometry {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let g2 = WindowGeometry {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let g3 = WindowGeometry {
            x: 100,
            y: 0,
            width: 1920,
            height: 1080,
        };

        assert_eq!(g1, g2);
        assert_ne!(g1, g3);
    }

    #[test]
    fn test_window_geometry_clone() {
        let g1 = WindowGeometry {
            x: 100,
            y: 200,
            width: 800,
            height: 600,
        };
        let g2 = g1;

        assert_eq!(g1.x, g2.x);
        assert_eq!(g1.y, g2.y);
        assert_eq!(g1.width, g2.width);
        assert_eq!(g1.height, g2.height);
    }

    #[test]
    fn test_x11_error_display() {
        let err = X11Error::NotAvailable;
        assert_eq!(format!("{}", err), "X11 not available");
    }
}
