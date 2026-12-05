//! "Lobby MMR" panel: every opponent you've hovered this game, with name,
//! rating and leaderboard rank, best first. Fills in as you hover and
//! starts over when a new game begins.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, CssProvider, Label, Orientation, Window};

use crate::services::mmr::{format_rating, LobbyRow, MmrEvent, GAME_GENERATION};
use crate::services::x11_geometry::WindowGeometry;
use crate::ui::layer::{Edge, KeyboardMode, Layer, OverlayLayer};

/// Gap to the game window's right edge and top, at 1080p (scaled).
const RIGHT_GAP_1080: f64 = 12.0;
const TOP_GAP_1080: f64 = 400.0;
/// Rows kept: you plus seven opponents.
const MAX_ROWS: usize = 8;

/// The lobby panel.
pub struct MmrLobbyPanel {
    window: Window,
    list: GtkBox,
    header: Label,
    rows: Rc<RefCell<HashMap<String, LobbyRow>>>,
    generation: Rc<Cell<u64>>,
}

impl MmrLobbyPanel {
    pub fn new() -> Rc<Self> {
        let window = Window::builder()
            .title("Battlegrounds Lobby MMR")
            .decorated(false)
            .resizable(false)
            .build();
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-mmr-lobby");
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Right, true);
        window.set_anchor(Edge::Bottom, false);
        window.set_anchor(Edge::Left, false);
        window.add_css_class("mmr-lobby-window");

        let outer = GtkBox::new(Orientation::Vertical, 4);
        outer.add_css_class("mmr-lobby");
        let header = Label::new(Some("Lobby MMR"));
        header.add_css_class("mmr-lobby-header");
        header.set_xalign(0.0);
        outer.append(&header);
        let list = GtkBox::new(Orientation::Vertical, 2);
        outer.append(&list);
        window.set_child(Some(&outer));

        let css = CssProvider::new();
        css.load_from_string(
            r"
            window.mmr-lobby-window { background-color: rgb(20, 16, 28); }
            .mmr-lobby {
                padding: 10px 14px;
                background-color: rgb(20, 16, 28);
                border: 2px solid #8a6d3b;
            }
            .mmr-lobby-header { font-size: 12pt; font-weight: bold; color: #e0b44c; margin-bottom: 4px; }
            .mmr-lobby-name { font-size: 12pt; color: #f4ead5; }
            .mmr-lobby-rating { font-size: 12pt; font-weight: bold; color: #ffd978; }
            .mmr-lobby-rank { font-size: 10pt; color: #b8a98a; }
            .mmr-lobby-unrated { font-size: 11pt; color: #8f8899; }
            ",
        );
        gtk4::style_context_add_provider_for_display(
            &WidgetExt::display(&window),
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        window.connect_realize(|w| {
            if let Some(surface) = w.surface() {
                surface.set_input_region(&gtk4::cairo::Region::create());
            }
        });

        let panel = Rc::new(Self {
            window,
            list,
            header,
            rows: Rc::new(RefCell::new(HashMap::new())),
            generation: Rc::new(Cell::new(GAME_GENERATION.load(Ordering::Relaxed))),
        });

        // Clear as soon as a new game starts, even before the next hover.
        let weak = Rc::downgrade(&panel);
        glib::timeout_add_local(Duration::from_secs(1), move || match weak.upgrade() {
            Some(p) => {
                p.check_new_game();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        panel
    }

    fn check_new_game(&self) {
        let now = GAME_GENERATION.load(Ordering::Relaxed);
        if now != self.generation.get() {
            self.generation.set(now);
            self.rows.borrow_mut().clear();
            self.window.set_visible(false);
        }
    }

    /// Applies an event from the MMR service.
    pub fn handle(&self, ev: &MmrEvent) {
        self.check_new_game();
        let MmrEvent::Show { row: Some(row), game, .. } = ev else {
            return;
        };
        {
            let mut rows = self.rows.borrow_mut();
            // Same player read slightly differently (e.g. before the
            // leaderboard loaded) - keep the newest.
            rows.retain(|k, _| !k.eq_ignore_ascii_case(&row.name));
            rows.insert(row.name.clone(), row.clone());
            if rows.len() > MAX_ROWS {
                // Shouldn't happen in one lobby; drop unrated extras.
                if let Some(k) = rows.iter().find(|(_, r)| r.rating.is_none()).map(|(k, _)| k.clone()) {
                    rows.remove(&k);
                }
            }
        }
        self.rebuild();
        self.place(game);
        // Let the window take the new content's size (it doesn't shrink or
        // grow on its own once mapped).
        self.window.set_visible(false);
        self.window.set_default_size(1, 1);
        self.window.set_visible(true);
    }

    fn rebuild(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        let rows = self.rows.borrow();
        let mut sorted: Vec<&LobbyRow> = rows.values().collect();
        sorted.sort_by(|a, b| {
            b.rating
                .cmp(&a.rating)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        let rated = sorted.iter().filter(|r| r.rating.is_some()).count();
        self.header.set_text(&format!(
            "Lobby MMR · {} read · {} at 8,000+",
            sorted.len(),
            rated
        ));
        for r in sorted {
            let line = GtkBox::new(Orientation::Horizontal, 10);
            let name = Label::new(Some(&r.name));
            name.add_css_class("mmr-lobby-name");
            name.set_xalign(0.0);
            name.set_hexpand(true);
            line.append(&name);
            match (r.rating, &r.region, r.rank) {
                (Some(rating), region, rank) => {
                    let v = Label::new(Some(&format_rating(rating)));
                    v.add_css_class("mmr-lobby-rating");
                    line.append(&v);
                    let rk = Label::new(Some(&format!(
                        "{} #{}",
                        region.as_deref().unwrap_or(""),
                        rank.map(|n| n.to_string()).unwrap_or_default()
                    )));
                    rk.add_css_class("mmr-lobby-rank");
                    line.append(&rk);
                }
                _ => {
                    let v = Label::new(Some("under 8,000"));
                    v.add_css_class("mmr-lobby-unrated");
                    line.append(&v);
                }
            }
            self.list.append(&line);
        }
    }

    /// Right edge of the game window, below the composition guides panel.
    fn place(&self, game: &WindowGeometry) {
        let display = WidgetExt::display(&self.window);
        let monitors = display.monitors();
        let cx = game.x + game.width as i32 / 2;
        let cy = game.y + game.height as i32 / 2;
        let mut chosen: Option<gdk::Monitor> = None;
        for i in 0..monitors.n_items() {
            if let Some(m) = monitors.item(i).and_then(|o| o.downcast::<gdk::Monitor>().ok()) {
                let g = m.geometry();
                let s = m.scale_factor().max(1);
                if cx >= g.x() * s && cx < (g.x() + g.width()) * s && cy >= g.y() * s && cy < (g.y() + g.height()) * s {
                    chosen = Some(m);
                    break;
                }
            }
        }
        let Some(m) = chosen else { return };
        let g = m.geometry();
        let s = m.scale_factor().max(1);
        let k = game.height as f64 / 1080.0;
        let game_right = (game.x + game.width as i32) / s;
        let right = (g.x() + g.width() - game_right) + (RIGHT_GAP_1080 * k) as i32 / s;
        let top = (game.y / s - g.y()) + (TOP_GAP_1080 * k) as i32 / s;
        self.window.set_monitor(&m);
        self.window.set_margin(Edge::Right, right.max(0));
        self.window.set_margin(Edge::Top, top.max(0));
    }
}
