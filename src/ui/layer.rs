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
    // Variables an earlier copy of the tracker set (inherited through a
    // restart) are ours to decide again, not the user's.
    if std::env::var_os("BGT_ENV_SET").is_some() || std::env::var_os("BGT_GDK_SCALE_SET").is_some() {
        for v in ["GDK_BACKEND", "GDK_SCALE", "GSK_RENDERER", "BGT_GDK_SCALE_SET"] {
            // SAFETY: caller guarantees no other threads are running yet.
            unsafe { std::env::remove_var(v) };
        }
    }
    // SAFETY: as above.
    unsafe { std::env::set_var("BGT_ENV_SET", "1") };
    let explicit = std::env::var("GDK_BACKEND").ok().map(|b| b.to_lowercase());
    let pref = std::env::var("BGT_OVERLAY").unwrap_or_default().to_lowercase();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_lowercase();
    let use_x11 = match (explicit.as_deref(), pref.as_str()) {
        (Some(b), _) => b.split(',').next() == Some("x11"),
        (None, "x11") => true,
        (None, "layer-shell" | "layershell" | "wayland") => false,
        _ => desktop.split(':').any(|d| d == "gnome" || d == "ubuntu" || d == "unity"),
    };
    if use_x11 && std::env::var_os("DISPLAY").is_some() {
        // SAFETY: caller guarantees no other threads are running yet.
        unsafe { std::env::set_var("GDK_BACKEND", "x11") };
        // Panel size: GTK draws everything 2x on 4K so it looks as designed
        // for 1080p. User choice from layout.json, else automatic.
        // The size button's choice wins, then a GDK_SCALE the user set
        // themselves, then automatic.
        let from_env = std::env::var("GDK_SCALE")
            .ok()
            .and_then(|v| v.trim().parse::<i32>().ok())
            .filter(|v| (1..=4).contains(v));
        let (scale, source) = match (crate::ui::user_layout::ui_scale_choice(), from_env) {
            (Some(c), _) => (c, "size button".to_string()),
            (None, Some(e)) => (e, "GDK_SCALE from the environment".to_string()),
            (None, None) => {
                let (s, h) = auto_ui_scale();
                (s, format!("automatic, X screen height {h}"))
            }
        };
        // SAFETY: caller guarantees no other threads are running yet.
        unsafe {
            std::env::set_var("GDK_SCALE", scale.to_string());
        }
        let _ = SCALE_SOURCE.set(format!("{scale}x ({source})"));
        // GPU rendering of see-through X11 windows comes out black on some
        // setups (seen on GNOME + NVIDIA); the panels are small, so draw
        // them in software, which keeps transparency working.
        if std::env::var_os("GSK_RENDERER").is_none() {
            unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
        }
    }
}

/// 2 when the X screen is at least 2160 px tall (a 4K monitor), else 1.
fn auto_ui_scale() -> (i32, u16) {
    use x11rb::connection::Connection;
    match x11rb::connect(None) {
        Ok((c, screen)) => {
            let h = c.setup().roots.get(screen).map(|r| r.height_in_pixels).unwrap_or(0);
            (if h >= 2000 { 2 } else { 1 }, h)
        }
        Err(_) => (1, 0),
    }
}

/// How the UI size was picked (for the log).
static SCALE_SOURCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// How the UI size was picked, e.g. "2x (automatic, X screen height 2160)".
pub fn scale_source() -> Option<&'static str> {
    SCALE_SOURCE.get().map(String::as_str)
}

/// GTK's UI scale for this run (1 or 2).
pub fn ui_scale() -> i32 {
    gdk::Display::default()
        .and_then(|d| d.monitors().item(0))
        .and_then(|m| m.downcast::<gdk::Monitor>().ok())
        .map(|m| m.scale_factor())
        .unwrap_or(1)
        .max(1)
}

/// What a window is cut to: its content width in logical pixels, a
/// drawing generation and the drawing.
type MaskDraw = (i32, u64, ShapeDraw);

/// A drawing a window can be cut to.
pub type ShapeDraw = Rc<dyn Fn(&gtk4::cairo::Context)>;

#[derive(Default)]
struct X11State {
    /// top, bottom, left, right
    anchors: [bool; 4],
    margins: [i32; 4],
    monitor: Option<gdk::Monitor>,
    /// Last geometry sent to the X server.
    last: Option<(i32, i32)>,
    /// Panel name (layer namespace), the key for its saved position.
    name: Option<String>,
    /// Clicks pass through to the game (outside layout mode).
    click_through: bool,
    /// Corner radius kept on the window shape as its size changes.
    round: Option<f64>,
    /// Size and radius the shape was last cut for.
    shaped: Option<(i32, i32, i64)>,
    /// A shape of its own (window pixels, one rectangle per run), e.g. a
    /// badge cut to what it draws; wins over `round`.
    mask: Option<MaskDraw>,
    /// Pixel size and drawing the shape was last cut for.
    mask_applied: Option<(i32, i32, u64)>,
}

// --- Layout mode: drag panels anywhere, positions remembered --------------

thread_local! {
    /// Every overlay window placed by this module.
    static WINDOWS: RefCell<Vec<glib::WeakRef<gtk4::Window>>> = const { RefCell::new(Vec::new()) };
    static EDIT_MODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether layout mode (dragging panels) is on.
pub fn edit_mode() -> bool {
    EDIT_MODE.with(std::cell::Cell::get)
}

fn apply_input(window: &gtk4::Window) {
    let Some(surface) = window.surface() else { return };
    let through = !edit_mode() && state_of(window).is_some_and(|s| s.borrow().click_through);
    if through {
        surface.set_input_region(&gtk4::cairo::Region::create());
    } else {
        let all = gtk4::cairo::RectangleInt::new(0, 0, 100_000, 100_000);
        surface.set_input_region(&gtk4::cairo::Region::create_rectangle(&all));
    }
}

/// Makes a panel let clicks through to the game (or not). Use this
/// instead of setting the input region directly, so layout mode can make
/// it draggable and restore it afterwards.
pub fn set_click_through(window: &impl IsA<gtk4::Window>, through: bool) {
    let w: &gtk4::Window = window.upcast_ref();
    if let Some(st) = state_of(w) {
        st.borrow_mut().click_through = through;
        apply_input(w);
        let w2 = w.clone();
        w.connect_realize(move |_| apply_input(&w2));
    } else if through {
        // Layer-shell: plain click-through.
        w.connect_realize(|w| {
            if let Some(surface) = w.surface() {
                surface.set_input_region(&gtk4::cairo::Region::create());
            }
        });
    }
}

/// Lets clicks through to the game everywhere but `rect` (x, y, w, h in
/// window pixels); `None` puts the panel's normal input back.
pub fn set_input_rect(window: &gtk4::Window, rect: Option<(i32, i32, i32, i32)>) {
    let Some(surface) = window.surface() else { return };
    match rect {
        Some((x, y, w, h)) if !edit_mode() => {
            let r = gtk4::cairo::RectangleInt::new(x.max(0), y.max(0), w.max(1), h.max(1));
            surface.set_input_region(&gtk4::cairo::Region::create_rectangle(&r));
        }
        _ => apply_input(window),
    }
}

/// Gives an overlay window the keyboard (typing in the minion search):
/// override-redirect windows never get it from the window manager.
pub fn take_keyboard(window: &gtk4::Window) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, InputFocus};
    let Some(xid) = x11_xid(window) else { return };
    with_x11(|c| {
        let _ = c.set_input_focus(InputFocus::PARENT, xid, x11rb::CURRENT_TIME);
        let _ = c.flush();
    });
}

/// Whether the key with X keysym `sym` is held down right now (read from
/// the keyboard state, so the game still gets the key as usual).
pub fn key_down(sym: u32) -> bool {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt as _;
    thread_local! {
        static CODES: RefCell<std::collections::HashMap<u32, Option<usize>>> = RefCell::new(std::collections::HashMap::new());
    }
    let mut down = false;
    with_x11(|c| {
        let code = CODES.with(|m| {
            *m.borrow_mut().entry(sym).or_insert_with(|| {
                let (min, max) = (c.setup().min_keycode, c.setup().max_keycode);
                let map = c.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
                let per = usize::from(map.keysyms_per_keycode.max(1));
                let i = map.keysyms.chunks(per).position(|k| k.contains(&sym))?;
                Some(usize::from(min) + i)
            })
        });
        let Some(code) = code else { return };
        if let Ok(cookie) = c.query_keymap()
            && let Ok(r) = cookie.reply()
        {
            down = r.keys[code / 8] & (1 << (code % 8)) != 0;
        }
    });
    down
}

/// The left mouse button is down (anywhere on screen).
pub fn left_button_down() -> bool {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask};
    let mut down = false;
    with_x11(|c| {
        let root = c.setup().roots.first().map(|r| r.root);
        if let Some(root) = root
            && let Ok(cookie) = c.query_pointer(root)
            && let Ok(r) = cookie.reply()
        {
            down = r.mask.contains(KeyButMask::BUTTON1);
        }
    });
    down
}

/// Hands the keyboard back (to the window under the mouse, i.e. the game).
pub fn release_keyboard() {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, InputFocus};
    with_x11(|c| {
        let _ = c.set_input_focus(InputFocus::POINTER_ROOT, x11rb::NONE, x11rb::CURRENT_TIME);
        let _ = c.flush();
    });
}

/// Every overlay window placed by this module that is still alive.
pub fn all_windows() -> Vec<gtk4::Window> {
    WINDOWS.with(|ws| {
        ws.borrow_mut().retain(|w| w.upgrade().is_some());
        ws.borrow().iter().filter_map(glib::WeakRef::upgrade).collect()
    })
}

fn apply_mask(xid: u32, mask: &[(i16, i16, u16, u16)]) {
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
    use x11rb::protocol::xproto::{ClipOrdering, Rectangle};
    let rects: Vec<Rectangle> = mask.iter().map(|&(x, y, width, height)| Rectangle { x, y, width, height }).collect();
    with_x11(|c| {
        let _ = c.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, xid, 0, 0, &rects);
        let _ = c.flush();
    });
}

/// Rectangles (one per run of covered pixels) of what `draw` paints at
/// `factor` window pixels per logical pixel.
fn mask_rects(pw: i32, ph: i32, factor: f64, draw: &dyn Fn(&gtk4::cairo::Context)) -> Vec<(i16, i16, u16, u16)> {
    let mut rects = Vec::new();
    if let Ok(mut surf) = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, pw.max(1), ph.max(1)) {
        if let Ok(cr) = gtk4::cairo::Context::new(&surf) {
            cr.scale(factor, factor);
            draw(&cr);
        }
        surf.flush();
        let stride = surf.stride() as usize;
        if let Ok(data) = surf.data() {
            for y in 0..ph as usize {
                let row = &data[y * stride..y * stride + pw as usize * 4];
                let mut start: Option<usize> = None;
                for x in 0..=pw as usize {
                    let on = x < pw as usize
                        && (u32::from_ne_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]) >> 24) >= 110;
                    match (on, start) {
                        (true, None) => start = Some(x),
                        (false, Some(s0)) => {
                            rects.push((s0 as i16, y as i16, (x - s0) as u16, 1));
                            start = None;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    if rects.is_empty() {
        rects.push((0, 0, 1, 1));
    }
    rects
}

/// Cuts the window to what `draw` paints (pixels with enough cover), so
/// the game shows around it: X11 overlays have no see-through background.
/// `width` is the content width in logical pixels (the drawing's units);
/// the cut follows the window's size. `None` puts the normal shape back.
pub fn set_shape_from(window: &gtk4::Window, width: i32, draw: Option<ShapeDraw>) {
    thread_local! {
        static GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    let Some(st) = state_of(window) else { return };
    {
        let mut s = st.borrow_mut();
        if draw.is_none() && s.mask.is_none() {
            return;
        }
        s.mask = draw.map(|d| (width, GEN.with(|g| {
            g.set(g.get() + 1);
            g.get()
        }), d));
    }
    reposition(window, false);
}

/// Keeps the window's corners cut round (`None`: square) as it resizes.
pub fn set_auto_round(window: &gtk4::Window, radius: Option<f64>) {
    if let Some(st) = state_of(window) {
        let changed = st.borrow().round != radius;
        if changed {
            st.borrow_mut().round = radius;
            drop(st);
            reposition(window, false);
        }
    }
}

/// Turns layout mode on or off. While on, every panel takes the mouse (so
/// nothing reaches the game), shows an outline and can be dragged; turning
/// it off saves the positions.
pub fn set_edit_mode(on: bool) {
    thread_local! {
        static CSS: std::cell::OnceCell<()> = const { std::cell::OnceCell::new() };
    }
    CSS.with(|c| {
        c.get_or_init(|| {
            if let Some(display) = gdk::Display::default() {
                let css = gtk4::CssProvider::new();
                css.load_from_string(
                    "window.bgt-edit-mode { outline: 3px dashed #e0b44c; outline-offset: -3px; } \
                     window.bgt-edit-mode * { cursor: move; }",
                );
                gtk4::style_context_add_provider_for_display(
                    &display,
                    &css,
                    gtk4::STYLE_PROVIDER_PRIORITY_USER,
                );
            }
        });
    });
    EDIT_MODE.with(|e| e.set(on));
    WINDOWS.with(|ws| {
        ws.borrow_mut().retain(|w| w.upgrade().is_some());
        for w in ws.borrow().iter().filter_map(glib::WeakRef::upgrade) {
            if on {
                w.add_css_class("bgt-edit-mode");
            } else {
                w.remove_css_class("bgt-edit-mode");
            }
            apply_input(&w);
        }
    });
    if !on {
        crate::ui::user_layout::save();
    }
    tracing::info!("Layout mode {}", if on { "on" } else { "off" });
}

/// Puts every moved panel back where it started.
pub fn reset_positions() {
    crate::ui::user_layout::reset_offsets();
    WINDOWS.with(|ws| {
        for w in ws.borrow().iter().filter_map(glib::WeakRef::upgrade) {
            if let Some(b) = crate::ui::zoom::bin_of(&w) {
                if (b.zoom() - 1.0).abs() > 0.001 {
                    b.set_zoom(1.0);
                    if w.is_visible() {
                        crate::ui::panels::game_anchor::refit(&w);
                    }
                }
            }
            reposition(&w, true);
        }
    });
}

/// 1080p-units → logical pixels for the current game window.
fn layout_unit(scale: i32) -> f64 {
    crate::services::mmr::GAME_GEOMETRY
        .lock()
        .ok()
        .and_then(|g| *g)
        .map(|g| g.height as f64 / scale.max(1) as f64 / 1080.0)
        .unwrap_or(1.0)
}

fn pointer_root() -> Option<(i32, i32)> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    let mut out = None;
    with_x11(|c| {
        if let Some(screen) = c.setup().roots.first()
            && let Ok(cookie) = c.query_pointer(screen.root)
            && let Ok(r) = cookie.reply()
        {
            out = Some((r.root_x as i32, r.root_y as i32));
        }
    });
    out
}

fn install_drag(window: &gtk4::Window) {
    let drag = gtk4::GestureDrag::new();
    drag.set_button(1);
    drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
    // (pointer start in root pixels, offset at start in 1080p units)
    let start: Rc<RefCell<Option<((i32, i32), (f64, f64))>>> = Rc::new(RefCell::new(None));
    let claimed = Rc::new(std::cell::Cell::new(false));
    let claimed0 = claimed.clone();
    let w = window.downgrade();
    let st0 = start.clone();
    drag.connect_drag_begin(move |g, _, _| {
        let Some(w) = w.upgrade() else { return };
        if !edit_mode() {
            g.set_state(gtk4::EventSequenceState::Denied);
            return;
        }
        // Not claimed yet: a click without movement still reaches buttons
        // (e.g. the layout toggle itself).
        claimed0.set(false);
        let name = state_of(&w).and_then(|s| s.borrow().name.clone());
        if let (Some(name), Some(p)) = (name, pointer_root()) {
            *st0.borrow_mut() = Some((p, crate::ui::user_layout::offset(&name)));
        }
    });
    let w = window.downgrade();
    let st1 = start.clone();
    drag.connect_drag_update(move |g, ox, oy| {
        let (Some(w), Some((p0, off0))) = (w.upgrade(), *st1.borrow()) else { return };
        if !claimed.get() {
            if ox.abs() < 4.0 && oy.abs() < 4.0 {
                return;
            }
            claimed.set(true);
            g.set_state(gtk4::EventSequenceState::Claimed);
        }
        let Some(name) = state_of(&w).and_then(|s| s.borrow().name.clone()) else { return };
        let Some(p) = pointer_root() else { return };
        let scale = WidgetExt::display(&w)
            .monitors()
            .item(0)
            .and_then(|m| m.downcast::<gdk::Monitor>().ok())
            .map(|m| m.scale_factor())
            .unwrap_or(1)
            .max(1);
        let unit = layout_unit(scale) * scale as f64;
        let dx = off0.0 + (p.0 - p0.0) as f64 / unit;
        let dy = off0.1 + (p.1 - p0.1) as f64 / unit;
        crate::ui::user_layout::set_offset(&name, dx, dy);
        reposition(&w, true);
    });
    let st2 = start;
    drag.connect_drag_end(move |_, _, _| {
        if st2.borrow_mut().take().is_some() {
            crate::ui::user_layout::save();
        }
    });
    window.add_controller(drag);

    // Mouse wheel in layout mode: make this panel bigger or smaller.
    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    scroll.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let w = window.downgrade();
    scroll.connect_scroll(move |_, _, dy| {
        if !edit_mode() {
            return glib::Propagation::Proceed;
        }
        let Some(w) = w.upgrade() else { return glib::Propagation::Stop };
        let Some(name) = state_of(&w).and_then(|s| s.borrow().name.clone()) else {
            return glib::Propagation::Stop;
        };
        let Some(bin) = crate::ui::zoom::bin_of(&w) else { return glib::Propagation::Stop };
        // The shop rings get small steps: they are lined up with the cards.
        let fine = name == crate::ui::panels::shop_halos::LAYOUT_NAME;
        let up = if fine { 1.01 } else { 1.1 };
        let step = if dy < 0.0 { up } else { 1.0 / up };
        let z = (bin.zoom() * step).clamp(crate::ui::zoom::MIN_ZOOM, crate::ui::zoom::MAX_ZOOM);
        let z = (z * 100.0).round() / 100.0;
        crate::ui::user_layout::set_zoom(&name, z);
        crate::ui::user_layout::save();
        // Panels sharing a name (the portrait ratings) change together.
        WINDOWS.with(|ws| {
            for other in ws.borrow().iter().filter_map(glib::WeakRef::upgrade) {
                let same = state_of(&other).is_some_and(|s| s.borrow().name.as_deref() == Some(name.as_str()));
                if same {
                    if let Some(b) = crate::ui::zoom::bin_of(&other) {
                        b.set_zoom(z);
                    }
                    if other.is_visible() {
                        crate::ui::panels::game_anchor::refit(&other);
                    }
                }
            }
        });
        glib::Propagation::Stop
    });
    window.add_controller(scroll);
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
    // Where the user dragged this panel to (layout mode).
    let (ox, oy) = st
        .name
        .as_deref()
        .map(crate::ui::user_layout::offset)
        .unwrap_or((0.0, 0.0));
    let unit = layout_unit(scale);
    let x = x + (ox * unit).round() as i32;
    let y = y + (oy * unit).round() as i32;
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
    let pixels = window.surface().map(|surf| {
        let sc = surf.scale_factor().max(1);
        (surf.width() * sc, surf.height() * sc)
    });
    if let (Some((content_w, generation, draw)), Some((pw, ph)), false) = (s.mask.clone(), pixels, edit_mode()) {
        if s.mask_applied != Some((pw, ph, generation)) && pw > 1 && ph > 1 {
            s.mask_applied = Some((pw, ph, generation));
            s.shaped = None;
            apply_mask(xid, &mask_rects(pw, ph, f64::from(pw) / f64::from(content_w.max(1)), &*draw));
        }
    } else if let Some(r) = s.round {
        s.mask_applied = None;
        let key = (window.width(), window.height(), (r * 10.0) as i64);
        if s.shaped != Some(key) && key.0 > 1 && key.1 > 1 {
            s.shaped = Some(key);
            set_rounded(window, Some(r));
        }
    } else if s.shaped.take().is_some() || s.mask_applied.take().is_some() {
        set_rounded(window, None);
    }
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
    WINDOWS.with(|ws| ws.borrow_mut().push(window.downgrade()));
    install_drag(window);
    crate::ui::look::on_new_window(window);
    if edit_mode() {
        window.add_css_class("bgt-edit-mode");
    }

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
        crate::ui::zoom::attach(self.upcast_ref(), name_space);
        match backend() {
            Backend::LayerShell => LayerShell::set_namespace(self, name_space),
            Backend::X11 => {
                if let Some(st) = state_of(self.upcast_ref()) {
                    st.borrow_mut().name = Some(name_space.to_string());
                    reposition(self.upcast_ref(), false);
                }
            }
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

/// Cuts an X11 overlay window to a rounded rectangle (`radius` in logical
/// px; `None` puts the plain rectangle back). See-through corners come
/// out black on some setups, so the window's shape is cut instead.
pub fn set_rounded(window: &gtk4::Window, radius: Option<f64>) {
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
    use x11rb::protocol::xproto::{ClipOrdering, Rectangle};
    let Some(xid) = x11_xid(window) else { return };
    let Some(surface) = window.surface() else { return };
    let scale = surface.scale_factor().max(1) as f64;
    let (w, h) = (surface.width() as f64 * scale, surface.height() as f64 * scale);
    if w < 2.0 || h < 2.0 {
        return;
    }
    let rects: Vec<Rectangle> = match radius {
        None => vec![Rectangle { x: 0, y: 0, width: w as u16, height: h as u16 }],
        Some(r) => {
            let r = (r * scale).min(h / 2.0).min(w / 2.0);
            (0..h as i32)
                .map(|y| {
                    // Inset of this row from the left/right edge.
                    let yc = y as f64 + 0.5;
                    let dy = if yc < r { r - yc } else if yc > h - r { yc - (h - r) } else { 0.0 };
                    let inset = if dy > 0.0 { (r - (r * r - dy * dy).max(0.0).sqrt()).round() } else { 0.0 };
                    Rectangle {
                        x: inset as i16,
                        y: y as i16,
                        width: (w - 2.0 * inset).max(1.0) as u16,
                        height: 1,
                    }
                })
                .collect()
        }
    };
    with_x11(|c| {
        let _ = c.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, xid, 0, 0, &rects);
        let _ = c.flush();
    });
}

/// Keeps a normal (managed) window above others, e.g. the settings window
/// over the game.
pub fn keep_above(window: &gtk4::Window) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};
    let Some(xid) = x11_xid(window) else { return };
    with_x11(|c| {
        let atom = |n: &str| c.intern_atom(false, n.as_bytes()).ok().and_then(|r| r.reply().ok()).map(|r| r.atom);
        let (Some(state), Some(above)) = (atom("_NET_WM_STATE"), atom("_NET_WM_STATE_ABOVE")) else { return };
        let Some(root) = c.setup().roots.first().map(|s| s.root) else { return };
        let ev = ClientMessageEvent::new(32, xid, state, [1u32, above, 0, 1, 0]);
        let _ = c.send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ev,
        );
        let _ = c.flush();
    });
}

/// Gives a panel window a different layout name (its own saved position
/// and size), e.g. a counter leaving the counters block.
pub fn set_layout_name(window: &gtk4::Window, name: &str) {
    if let Some(st) = state_of(window) {
        if st.borrow().name.as_deref() == Some(name) {
            return;
        }
        st.borrow_mut().name = Some(name.to_string());
    }
    if let Some(b) = crate::ui::zoom::bin_of(window) {
        b.set_zoom(crate::ui::user_layout::zoom(name));
    }
    reposition(window, true);
}

/// Cuts an X11 overlay window to a ring: an ellipse outline (`oval`) or a
/// rounded-rectangle outline, `thickness` logical px wide. Used for the
/// rings around pinned shop cards (see-through windows come out black on
/// some setups, so the window itself is cut to the ring).
pub fn set_ring(window: &gtk4::Window, oval: bool, thickness: f64) {
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
    use x11rb::protocol::xproto::{ClipOrdering, Rectangle};
    let Some(xid) = x11_xid(window) else { return };
    let Some(surface) = window.surface() else { return };
    let scale = surface.scale_factor().max(1) as f64;
    let (w, h) = (surface.width() as f64 * scale, surface.height() as f64 * scale);
    if w < 4.0 || h < 4.0 {
        return;
    }
    let t = (thickness * scale).max(1.0);
    // Half-width of the shape at height y (from the centre), outer and inner.
    let span = |y: f64, a: f64, b: f64| -> Option<f64> {
        if a <= 0.0 || b <= 0.0 {
            return None;
        }
        if oval {
            let dy = y / b;
            (dy.abs() <= 1.0).then(|| a * (1.0 - dy * dy).sqrt())
        } else {
            // Rounded rectangle, corner radius 12% of the width.
            let r = (a * 0.24).min(b);
            let ay = y.abs();
            if ay > b {
                None
            } else if ay <= b - r {
                Some(a)
            } else {
                let d = ay - (b - r);
                Some(a - r + (r * r - d * d).max(0.0).sqrt())
            }
        }
    };
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mut rects = Vec::new();
    for row in 0..h as i32 {
        let y = row as f64 + 0.5 - cy;
        let Some(outer) = span(y, cx, cy) else { continue };
        let inner = span(y, cx - t, cy - t);
        let seg = |x0: f64, x1: f64| Rectangle {
            x: x0.round() as i16,
            y: row as i16,
            width: (x1 - x0).round().max(1.0) as u16,
            height: 1,
        };
        match inner {
            Some(i) if i > 0.5 => {
                rects.push(seg(cx - outer, cx - i));
                rects.push(seg(cx + i, cx + outer));
            }
            _ => rects.push(seg(cx - outer, cx + outer)),
        }
    }
    with_x11(|c| {
        let _ = c.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, xid, 0, 0, &rects);
        // Clicks go through the ring to the card.
        let _ = c.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, xid, 0, 0, &[]);
        let _ = c.flush();
    });
}
