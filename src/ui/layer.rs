//! Overlay placement that works with and without wlr-layer-shell.
//!
//! The panels were written against `gtk4_layer_shell::LayerShell`
//! (anchors + margins on a monitor). GNOME/Mutter does not implement
//! layer-shell, so there the windows ended up as ordinary toplevels
//! placed wherever the compositor wanted.
//!
//! This module offers the same calls through [`OverlayLayer`]:
//! - on a Wayland compositor with layer-shell it forwards to
//!   gtk4-layer-shell unchanged;
//! - on the X11 backend (GNOME runs us under XWayland, next to the game)
//!   it turns each window into an override-redirect X11 window, which the
//!   window manager neither moves nor decorates and keeps above normal
//!   windows, and positions it from the same anchors and margins.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::LayerShell;
pub use gtk4_layer_shell::{Edge, KeyboardMode, Layer};
use tracing::{debug, warn};

const STATE_KEY: &str = "bgt-x11-layer-state";

/// Placement backend in use for this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// Real wlr-layer-shell (KDE, Sway, Hyprland, ...).
    LayerShell,
    /// Override-redirect X11 windows (GNOME via XWayland, or plain X11).
    X11,
}

/// Detects the backend once, from the default GDK display.
pub fn backend() -> Backend {
    static BACKEND: OnceLock<Backend> = OnceLock::new();
    *BACKEND.get_or_init(|| {
        let is_x11 = gdk::Display::default()
            .map(|d| d.is::<gdk4_x11::X11Display>())
            .unwrap_or(false);
        let b = if is_x11 { Backend::X11 } else { Backend::LayerShell };
        tracing::info!("Overlay placement backend: {:?}", b);
        b
    })
}

/// Chooses the GDK backend before GTK starts.
///
/// GNOME has no layer-shell, so on GNOME we run the UI under XWayland,
/// where we can place our own windows above the game. Override with
/// `BGT_OVERLAY=layer-shell` or `BGT_OVERLAY=x11`; an explicit
/// `GDK_BACKEND` always wins.
///
/// # Safety
/// Must be called at the very start of `main`, before any other thread
/// exists (it sets an environment variable).
pub unsafe fn select_gdk_backend() {
    if std::env::var_os("GDK_BACKEND").is_some() {
        return;
    }
    let pref = std::env::var("BGT_OVERLAY").unwrap_or_default().to_lowercase();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_lowercase();
    let use_x11 = match pref.as_str() {
        "x11" => true,
        "layer-shell" | "layershell" | "wayland" => false,
        _ => desktop.split(':').any(|d| d == "gnome" || d == "ubuntu" || d == "unity"),
    };
    if use_x11 && std::env::var_os("DISPLAY").is_some() {
        // SAFETY: caller guarantees no other threads are running yet.
        unsafe { std::env::set_var("GDK_BACKEND", "x11") };
        // GPU rendering of see-through X11 windows comes out black on some
        // setups (seen on GNOME + NVIDIA); the panels are small, so draw
        // them in software, which keeps transparency working.
        if std::env::var_os("GSK_RENDERER").is_none() {
            unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
        }
    }
}

#[derive(Default)]
struct X11State {
    /// top, bottom, left, right
    anchors: [bool; 4],
    margins: [i32; 4],
    monitor: Option<gdk::Monitor>,
    /// Last geometry sent to the X server.
    last: Option<(i32, i32)>,
}

fn edge_index(edge: Edge) -> usize {
    match edge {
        Edge::Top => 0,
        Edge::Bottom => 1,
        Edge::Left => 2,
        Edge::Right => 3,
        _ => 0,
    }
}

fn state_of(window: &gtk4::Window) -> Option<Rc<RefCell<X11State>>> {
    // SAFETY: the key is only ever used with this exact type.
    unsafe {
        window
            .data::<Rc<RefCell<X11State>>>(STATE_KEY)
            .map(|p| p.as_ref().clone())
    }
}

fn x11_xid(window: &gtk4::Window) -> Option<u32> {
    let surface = window.surface()?;
    let xs = surface.downcast_ref::<gdk4_x11::X11Surface>()?;
    Some(xs.xid() as u32)
}

fn with_x11<F: FnOnce(&x11rb::rust_connection::RustConnection)>(f: F) {
    use std::sync::Mutex;
    static CONN: OnceLock<Option<Mutex<x11rb::rust_connection::RustConnection>>> = OnceLock::new();
    let conn = CONN.get_or_init(|| match x11rb::connect(None) {
        Ok((c, _)) => Some(Mutex::new(c)),
        Err(e) => {
            warn!("Overlay: cannot open X11 connection: {}", e);
            None
        }
    });
    if let Some(m) = conn {
        if let Ok(c) = m.lock() {
            f(&c);
        }
    }
}

fn set_override_redirect(xid: u32) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt};
    with_x11(|c| {
        let aux = ChangeWindowAttributesAux::new().override_redirect(1);
        if let Err(e) = c.change_window_attributes(xid, &aux).map(|_| ()) {
            warn!("Overlay: override-redirect failed: {}", e);
        }
        let _ = c.flush();
    });
}

fn move_and_raise(xid: u32, x: i32, y: i32) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt, StackMode};
    with_x11(|c| {
        let aux = ConfigureWindowAux::new()
            .x(x)
            .y(y)
            .stack_mode(StackMode::ABOVE);
        if let Err(e) = c.configure_window(xid, &aux).map(|_| ()) {
            warn!("Overlay: configure failed: {}", e);
        }
        let _ = c.flush();
    });
}

/// Computes the absolute X11 position for the window from its anchors.
/// Returns `(x, y)` in X root coordinates, and resizes stretched axes.
fn desired_position(window: &gtk4::Window, st: &X11State) -> Option<(i32, i32)> {
    let monitor = st.monitor.clone().or_else(|| {
        let display = WidgetExt::display(window);
        display
            .monitors()
            .item(0)
            .and_then(|m| m.downcast::<gdk::Monitor>().ok())
    })?;
    let scale = monitor.scale_factor().max(1);
    let g = monitor.geometry();
    let [top, bottom, left, right] = st.anchors;
    let [mt, mb, ml, mr] = st.margins;

    // Stretched axes: size the window to the monitor minus margins.
    let (mut w, mut h) = (window.width(), window.height());
    if left && right {
        w = (g.width() - ml - mr).max(1);
    }
    if top && bottom {
        h = (g.height() - mt - mb).max(1);
    }
    if (left && right) || (top && bottom) {
        let (dw, dh) = window.default_size();
        if dw != w || dh != h {
            window.set_default_size(w, h);
        }
    }

    let x = if left {
        g.x() + ml
    } else if right {
        g.x() + g.width() - mr - w
    } else {
        g.x() + (g.width() - w) / 2
    };
    let y = if top {
        g.y() + mt
    } else if bottom {
        g.y() + g.height() - mb - h
    } else {
        g.y() + (g.height() - h) / 2
    };
    Some((x * scale, y * scale))
}

fn reposition(window: &gtk4::Window, force: bool) {
    let Some(st) = state_of(window) else { return };
    let Some(xid) = x11_xid(window) else { return };
    let pos = {
        let s = st.borrow();
        desired_position(window, &s)
    };
    let Some(pos) = pos else { return };
    let mut s = st.borrow_mut();
    if force || s.last != Some(pos) {
        debug!("Overlay window {:#x} -> ({}, {})", xid, pos.0, pos.1);
        move_and_raise(xid, pos.0, pos.1);
        s.last = Some(pos);
    }
}

fn install_x11(window: &gtk4::Window) {
    if state_of(window).is_some() {
        return;
    }
    let st = Rc::new(RefCell::new(X11State::default()));
    // SAFETY: STATE_KEY is only used with Rc<RefCell<X11State>>.
    unsafe { window.set_data(STATE_KEY, st) };

    window.set_decorated(false);

    // Override-redirect must be set before the window is mapped.
    window.connect_realize(|w| {
        if let Some(xid) = x11_xid(w) {
            set_override_redirect(xid);
        } else {
            warn!("Overlay: realized window has no X11 surface");
        }
    });
    window.connect_map(|w| {
        let w = w.clone();
        glib::idle_add_local_once(move || reposition(&w, true));
    });

    // Content size changes (right/bottom anchoring) and the game window
    // moving are picked up by a light poll; it stops when the window dies.
    let weak = window.downgrade();
    glib::timeout_add_local(Duration::from_millis(250), move || match weak.upgrade() {
        Some(w) => {
            if w.is_visible() {
                reposition(&w, false);
            } else if let Some(st) = state_of(&w) {
                st.borrow_mut().last = None;
            }
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
}

/// Same surface as `gtk4_layer_shell::LayerShell` for the calls the
/// panels use; dispatches to layer-shell or X11 placement.
pub trait OverlayLayer {
    fn init_layer_shell(&self);
    fn set_layer(&self, layer: Layer);
    fn set_anchor(&self, edge: Edge, anchor_to_edge: bool);
    fn set_margin(&self, edge: Edge, margin_size: i32);
    fn set_monitor(&self, monitor: &gdk::Monitor);
    fn set_keyboard_mode(&self, mode: KeyboardMode);
    fn set_exclusive_zone(&self, exclusive_zone: i32);
    fn set_namespace(&self, name_space: &str);
}

impl<W: IsA<gtk4::Window>> OverlayLayer for W {
    fn init_layer_shell(&self) {
        match backend() {
            Backend::LayerShell => LayerShell::init_layer_shell(self),
            Backend::X11 => install_x11(self.upcast_ref()),
        }
    }

    fn set_layer(&self, layer: Layer) {
        if backend() == Backend::LayerShell {
            LayerShell::set_layer(self, layer);
        }
    }

    fn set_anchor(&self, edge: Edge, anchor_to_edge: bool) {
        match backend() {
            Backend::LayerShell => LayerShell::set_anchor(self, edge, anchor_to_edge),
            Backend::X11 => {
                if let Some(st) = state_of(self.upcast_ref()) {
                    st.borrow_mut().anchors[edge_index(edge)] = anchor_to_edge;
                    reposition(self.upcast_ref(), false);
                }
            }
        }
    }

    fn set_margin(&self, edge: Edge, margin_size: i32) {
        match backend() {
            Backend::LayerShell => LayerShell::set_margin(self, edge, margin_size),
            Backend::X11 => {
                if let Some(st) = state_of(self.upcast_ref()) {
                    st.borrow_mut().margins[edge_index(edge)] = margin_size;
                    reposition(self.upcast_ref(), false);
                }
            }
        }
    }

    fn set_monitor(&self, monitor: &gdk::Monitor) {
        match backend() {
            Backend::LayerShell => LayerShell::set_monitor(self, monitor),
            Backend::X11 => {
                if let Some(st) = state_of(self.upcast_ref()) {
                    st.borrow_mut().monitor = Some(monitor.clone());
                    reposition(self.upcast_ref(), false);
                }
            }
        }
    }

    fn set_keyboard_mode(&self, mode: KeyboardMode) {
        if backend() == Backend::LayerShell {
            LayerShell::set_keyboard_mode(self, mode);
        }
    }

    fn set_exclusive_zone(&self, exclusive_zone: i32) {
        if backend() == Backend::LayerShell {
            LayerShell::set_exclusive_zone(self, exclusive_zone);
        }
    }

    fn set_namespace(&self, name_space: &str) {
        if backend() == Backend::LayerShell {
            LayerShell::set_namespace(self, name_space);
        }
    }
}

/// Monitor the window was assigned with `set_monitor`, if any.
pub fn monitor_of(window: &impl IsA<gtk4::Window>) -> Option<gdk::Monitor> {
    match backend() {
        Backend::LayerShell => LayerShell::monitor(window),
        Backend::X11 => state_of(window.upcast_ref()).and_then(|s| s.borrow().monitor.clone()),
    }
}
