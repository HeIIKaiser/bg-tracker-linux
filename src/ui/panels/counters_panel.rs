//! Counters: lingering buffs and economy (Blood Gems, tavern spells, gold
//! next turn, gold spent, ...) plus "this game" tallies, across the top of
//! the game. Each counter is its own small tile with a card picture, and
//! only counters with something to say show.
//!
//! Every counter can be switched off on its own, in the settings window or
//! in layout mode (⇲), where all counters show and clicking one cycles
//! shown → off for this game → off for good → shown.
//!
//! Two looks (a setting): tiles with names, or round pills with just the
//! picture and number (like hsbg.cards), names optional.
//!
//! Each tile is its own window (see-through windows come out black on some
//! X11 setups, so one window behind them all would be one big box). They
//! share one layout name, so dragging one moves them all.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, CssProvider, DrawingArea, Label, Orientation, Window};

use crate::services::mmr::GAME_GEOMETRY;
use crate::services::session::{counters, CounterKind, ALL_COUNTERS, COUNTERS_REV};
use crate::ui::layer::{Edge, KeyboardMode, Layer, OverlayLayer};
use crate::ui::panels::game_anchor::{self, GameAnchor};
use crate::ui::tribe_icons;
use crate::ui::user_layout;

/// Just right of the board's left edge, in the dark strip above the board
/// (1080p units).
const ANCHOR_X: f64 = 320.0;
const ANCHOR_Y: f64 = 4.0;
thread_local! {
    /// Where each counter was last placed (1080p units, before drags), so
    /// one switched to "own place" starts where it was.
    static LAST_POS: std::cell::RefCell<HashMap<&'static str, (f64, f64)>> = std::cell::RefCell::new(HashMap::new());
}

/// Where a counter was last placed in the block (1080p units).
pub fn last_position(name: &str) -> Option<(f64, f64)> {
    LAST_POS.with(|m| m.borrow().iter().find(|(n, _)| **n == name).map(|(_, p)| *p))
}

/// Default spot for a counter with its own place that was never shown:
/// a row under the block, in list order.
fn default_home(name: &str) -> (f64, f64) {
    let i = ALL_COUNTERS.iter().position(|(n, _)| *n == name).unwrap_or(0);
    (ANCHOR_X + (i % 9) as f64 * 70.0, ANCHOR_Y + 120.0 + (i / 9) as f64 * 45.0)
}

/// Gap between tiles (logical px).
const GAP: f64 = 5.0;

/// A card picture for each counter (mostly Firestone's picks) and a letter
/// to show until it loads.
pub fn art(name: &str) -> (&'static str, &'static str) {
    match name {
        "Blood Gem" => ("BG20_GEM", "B"),
        "Tavern spells" => ("BG28_168", "S"),
        "Elementals" => ("BG25_041", "E"),
        "Pirates" => ("BGS_048", "P"),
        "Undead attack" => ("BG25_011", "U"),
        "Beasts" => ("BGS_018", "B"),
        "Deity" => ("BGFYM_009", "D"),
        "Volumizer" => ("BG34_173", "V"),
        "Ancestral Automaton" => ("BG_TTN_401", "A"),
        "Gold next turn" => ("BG26_147", "G"),
        "Free refreshes" => ("BGS_116", "R"),
        "Fodders next refresh" => ("BG35_150", "F"),
        "Gold spent this turn" => ("BG26_814", "G"),
        "Gold spent this game" => ("BG26_814", "G"),
        "Elementals played" => ("BG25_046", "E"),
        "Beasts summoned" => ("BGS_018", "B"),
        "Pirates summoned" => ("TB_BaconShop_HERO_18_Buddy", "P"),
        "Magnetized" => ("BG31_176", "M"),
        "Battlecries" => ("BG_LOE_077", "B"),
        "Deathrattles" => ("BG25_354", "D"),
        "Spells cast" => ("BG31_035", "S"),
        _ => ("", "?"),
    }
}

struct Tile {
    window: Window,
    tile: GtkBox,
    /// Value over name (tiles) or side by side (pills).
    text: GtkBox,
    picture: DrawingArea,
    value: Label,
    label: Label,
}

/// Round ends for pills, once the window has its size.
fn round_later(window: &Window, pills: bool) {
    let win = window.clone();
    glib::timeout_add_local_once(Duration::from_millis(80), move || {
        let h = win.height() as f64;
        crate::ui::layer::set_rounded(&win, pills.then_some(h / 2.0));
    });
}

pub struct CountersPanel {
    tiles: HashMap<&'static str, Tile>,
    /// Bumped by picture loads, so the next tick redraws.
    dirty: Rc<Cell<u64>>,
    key: Cell<u64>,
    was_in_game: Cell<bool>,
}

impl CountersPanel {
    pub fn new() -> Rc<Self> {
        let css = CssProvider::new();
        css.load_from_string(
            r"
            window.bgt-counter-window { background-color: rgb(20, 16, 28); }
            window.bgt-counter-window.pill { background-color: rgb(16, 18, 26); }
            .bgt-counter.pill { border: none; background-color: rgb(16, 18, 26); padding: 3px 14px 3px 3px; }
            .bgt-counter.pill.tally { padding: 2px 11px 2px 2px; }
            .pill .bgt-counter-value { font-size: 13pt; color: #ffffff; }
            .pill.tally .bgt-counter-value { font-size: 10.5pt; color: #e4dcf0; }
            .bgt-counter { padding: 3px 9px 3px 4px; background-color: rgb(20, 16, 28); border: 2px solid #8a6d3b; }
            .bgt-counter.tally { border-width: 1px; border-color: #5d4a7a; padding: 2px 7px 2px 3px; }
            .bgt-counter-value { font-size: 12pt; font-weight: bold; color: #ffd978; }
            .bgt-counter-label { font-size: 7.5pt; color: #c9b98f; }
            .tally .bgt-counter-value { font-size: 10pt; color: #e4dcf0; }
            .tally .bgt-counter-label { color: #9a93a6; }
            .bgt-counter.off { opacity: 0.45; }
            .bgt-counter.off .bgt-counter-label { color: #ff9b8a; }
            ",
        );
        let dirty = Rc::new(Cell::new(0u64));
        let mut tiles = HashMap::new();
        for (i, &(name, kind)) in ALL_COUNTERS.iter().enumerate() {
            let window = Window::builder().title("Battlegrounds Counter").decorated(false).resizable(false).build();
            window.init_layer_shell();
            window.set_layer(Layer::Overlay);
            window.set_namespace("battlegrounds-tracker-counters");
            window.set_exclusive_zone(-1);
            window.set_keyboard_mode(KeyboardMode::None);
            window.set_anchor(Edge::Top, true);
            window.set_anchor(Edge::Left, true);
            window.set_anchor(Edge::Right, false);
            window.set_anchor(Edge::Bottom, false);
            window.add_css_class("bgt-counter-window");

            let tile = GtkBox::new(Orientation::Horizontal, 6);
            tile.add_css_class("bgt-counter");
            let size = if kind == CounterKind::Buff { 30 } else { 24 };
            if kind == CounterKind::Tally {
                tile.add_css_class("tally");
            }
            let picture = DrawingArea::new();
            picture.set_content_width(size);
            picture.set_content_height(size);
            picture.set_valign(gtk4::Align::Center);
            let (card, letter) = art(name);
            picture.set_draw_func(move |_, cr, w, h| {
                let (w, h) = (f64::from(w), f64::from(h));
                tribe_icons::draw_card_disc(cr, card, letter, w / 2.0, h / 2.0, w.min(h) / 2.0 - 1.0);
            });
            let text = GtkBox::new(Orientation::Vertical, 0);
            let text_ref = text.clone();
            text.set_valign(gtk4::Align::Center);
            let value = Label::new(None);
            value.add_css_class("bgt-counter-value");
            value.set_xalign(0.0);
            let label = Label::new(Some(name));
            label.add_css_class("bgt-counter-label");
            label.set_xalign(0.0);
            text.append(&value);
            text.append(&label);
            tile.append(&picture);
            tile.append(&text);
            window.set_child(Some(&tile));
            if i == 0 {
                gtk4::style_context_add_provider_for_display(
                    &WidgetExt::display(&window),
                    &css,
                    gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
            }
            // In layout mode a click (no drag) switches the counter.
            let click = gtk4::GestureClick::new();
            click.set_button(1);
            click.connect_released(move |_, _, _, _| {
                if crate::ui::layer::edit_mode() {
                    user_layout::set_counter_state(name, (user_layout::counter_state(name) + 1) % 3);
                }
            });
            window.add_controller(click);
            // Clicks pass through to the game (except in layout mode).
            crate::ui::layer::set_click_through(&window, true);
            tiles.insert(name, Tile { window, tile, text: text_ref, picture, value, label });
        }

        let panel = Rc::new(Self {
            tiles,
            dirty: Rc::clone(&dirty),
            key: Cell::new(u64::MAX),
            was_in_game: Cell::new(false),
        });
        tribe_icons::on_art_loaded(move || dirty.set(dirty.get() + 1));
        let weak = Rc::downgrade(&panel);
        glib::timeout_add_local(Duration::from_millis(400), move || match weak.upgrade() {
            Some(p) => {
                p.tick();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        panel
    }

    fn hide_all(&self) {
        for t in self.tiles.values() {
            if t.window.is_visible() {
                t.window.set_visible(false);
            }
        }
    }

    fn tick(&self) {
        // A new game brings back the counters switched off for the last one.
        let in_game = crate::services::minion_pool::live().in_game;
        if in_game && !self.was_in_game.get() {
            user_layout::new_game();
        }
        self.was_in_game.set(in_game);

        let game = GAME_GEOMETRY.lock().ok().and_then(|g| *g);
        let in_menu = crate::services::mmr::MENU_VISIBLE.load(Ordering::Relaxed);
        let enabled = user_layout::on(user_layout::opt::COUNTERS, true);
        let Some(game) = game.filter(|_| !in_menu && enabled) else {
            self.hide_all();
            self.key.set(u64::MAX);
            return;
        };
        let edit = crate::ui::layer::edit_mode();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        (game.x, game.y, game.width, game.height, edit).hash(&mut h);
        COUNTERS_REV.load(Ordering::Relaxed).hash(&mut h);
        self.dirty.get().hash(&mut h);
        user_layout::rev().hash(&mut h);
        let key = h.finish();
        if key == self.key.get() {
            return;
        }
        self.key.set(key);

        let values: HashMap<&str, String> = counters().into_iter().map(|c| (c.label, c.value)).collect();
        let pills = user_layout::choice(user_layout::opt::COUNTER_LOOK, "tiles") == "pills";
        let names = !pills || user_layout::on(user_layout::opt::COUNTER_NAMES, false);
        // What shows, in order: every counter in layout mode (so any can be
        // switched), else the ones with a value that aren't switched off.
        // Optionally leave out counters that are still at zero.
        let hide_zero = crate::ui::look::obsidian() && user_layout::on(crate::ui::look::key::HIDE_ZERO, false);
        let zero = |name: &str| {
            values.get(name).is_some_and(|v| v.chars().any(|c| c.is_ascii_digit()) && !v.chars().any(|c| c.is_ascii_digit() && c != '0'))
        };
        let mut rows: [Vec<&'static str>; 2] = [Vec::new(), Vec::new()];
        let mut own: Vec<&'static str> = Vec::new();
        for &(name, kind) in ALL_COUNTERS {
            let state = user_layout::counter_state(name);
            let show = if edit { true } else { state == 0 && values.contains_key(name) && !(hide_zero && zero(name)) };
            let Some(t) = self.tiles.get(name) else { continue };
            if !show {
                t.window.set_visible(false);
                continue;
            }
            t.value.set_text(values.get(name).map_or("–", String::as_str));
            for w in [t.tile.upcast_ref::<gtk4::Widget>(), t.window.upcast_ref()] {
                if pills {
                    w.add_css_class("pill");
                } else {
                    w.remove_css_class("pill");
                }
            }
            t.text.set_orientation(if pills { Orientation::Horizontal } else { Orientation::Vertical });
            t.text.set_spacing(if pills { 6 } else { 0 });
            let label = match state {
                0 => name.to_string(),
                1 => format!("{name} · off this game"),
                _ => format!("{name} · off"),
            };
            t.label.set_text(&label);
            // Pills show names only if asked (and in layout mode, to know
            // which is which).
            t.label.set_visible(names || edit);
            if state == 0 {
                t.tile.remove_css_class("off");
            } else {
                t.tile.add_css_class("off");
            }
            t.picture.queue_draw();
            if user_layout::counter_own_place(name) {
                own.push(name);
            } else {
                rows[usize::from(kind == CounterKind::Tally)].push(name);
            }
        }

        // Pack the tiles left to right, one row each for buffs and tallies.
        let k = game.height as f64 / 1080.0;
        let mut y = ANCHOR_Y;
        for row in &rows {
            let mut x = ANCHOR_X;
            let mut row_h: f64 = 0.0;
            for name in row {
                let t = &self.tiles[name];
                // Logical px -> 1080p units, with this window's size factor.
                let s = crate::ui::layer::monitor_of(&t.window).map_or(1, |m| m.scale_factor()).max(1) as f64;
                let zoom = crate::ui::zoom::bin_of(&t.window).map_or(1.0, |b| b.zoom());
                let unit = s * zoom / k;
                let child = &t.tile;
                let (_, w, _, _) = child.measure(Orientation::Horizontal, -1);
                let (_, hgt, _, _) = child.measure(Orientation::Vertical, w);
                crate::ui::layer::set_layout_name(&t.window, "battlegrounds-tracker-counters");
                game_anchor::place(&t.window, &game, GameAnchor::TopLeft { x, y });
                game_anchor::refit(&t.window);
                LAST_POS.with(|m| m.borrow_mut().insert(name, (x, y)));
                round_later(&t.window, pills);
                x += (f64::from(w) + GAP) * unit;
                row_h = row_h.max((f64::from(hgt) + GAP) * unit);
            }
            y += row_h;
        }

        // Counters with their own place: each at its home, moved and
        // sized on its own.
        for name in &own {
            let t = &self.tiles[name];
            let (x, y) = user_layout::counter_home(name).unwrap_or_else(|| default_home(name));
            crate::ui::layer::set_layout_name(&t.window, &user_layout::counter_layout_name(name));
            game_anchor::place(&t.window, &game, GameAnchor::TopLeft { x, y });
            game_anchor::refit(&t.window);
            round_later(&t.window, pills);
        }
    }
}
