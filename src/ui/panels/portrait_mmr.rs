//! Ratings next to the leaderboard portraits, like HDT's MMR addon:
//! a small number left of each portrait, for everyone in the lobby at
//! once. Names come from the game's memory, places from the log.
//!
//! Each label is its own small window (see-through windows come out
//! black on some X11 setups, so one tall window over the column won't do).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, CssProvider, Label, Orientation, Window};

use crate::services::minion_pool;
use crate::services::mmr::{GAME_GEOMETRY, MENU_VISIBLE, PLAYER_RATINGS, PLAYER_RATINGS_REV, PlayerRating};
use crate::ui::layer::{Edge, KeyboardMode, Layer, OverlayLayer};
use crate::ui::panels::game_anchor::{self, GameAnchor};

/// Portrait column (1080p units), as in the MMR service's layout.
const PORTRAIT_X: f64 = 262.0;
const PORTRAIT_Y0: f64 = 170.0;
const PORTRAIT_H: f64 = 84.0;
const PORTRAIT_PITCH: f64 = 92.5;
/// Label size (logical px).
const LABEL_W: i32 = 62;
const LABEL_H: i32 = 34;

struct Slot {
    window: Window,
    rating: Label,
    rank: Label,
}

pub struct PortraitMmr {
    slots: Vec<Slot>,
    key: Cell<u64>,
}

impl PortraitMmr {
    pub fn new() -> Rc<Self> {
        let css = CssProvider::new();
        css.load_from_string(
            r"
            window.bgt-pmmr-window { background-color: rgb(20, 16, 28); }
            .bgt-pmmr { background-color: rgb(20, 16, 28); border: 1px solid #8a6d3b; padding: 1px 4px; }
            .bgt-pmmr-rating { font-size: 9.5pt; font-weight: bold; color: #ffd978; }
            .bgt-pmmr-rating.low { color: #8f86a0; font-weight: normal; font-size: 8pt; }
            .bgt-pmmr-rank { font-size: 7pt; color: #a99fbb; }
            ",
        );
        let mut slots = Vec::new();
        for i in 0..8 {
            let window = Window::builder()
                .title("Battlegrounds Portrait MMR")
                .decorated(false)
                .resizable(false)
                .build();
            window.init_layer_shell();
            window.set_layer(Layer::Overlay);
            // One shared name: dragging one label in layout mode moves them all.
            window.set_namespace("battlegrounds-tracker-portrait-mmr");
            window.set_exclusive_zone(-1);
            window.set_keyboard_mode(KeyboardMode::None);
            window.set_anchor(Edge::Top, true);
            window.set_anchor(Edge::Left, true);
            window.set_anchor(Edge::Right, false);
            window.set_anchor(Edge::Bottom, false);
            window.add_css_class("bgt-pmmr-window");
            let b = GtkBox::new(Orientation::Vertical, 0);
            b.add_css_class("bgt-pmmr");
            b.set_size_request(LABEL_W, LABEL_H);
            b.set_valign(gtk4::Align::Center);
            let rating = Label::new(None);
            rating.add_css_class("bgt-pmmr-rating");
            rating.set_xalign(1.0);
            let rank = Label::new(None);
            rank.add_css_class("bgt-pmmr-rank");
            rank.set_xalign(1.0);
            b.append(&rating);
            b.append(&rank);
            window.set_child(Some(&b));
            if i == 0 {
                gtk4::style_context_add_provider_for_display(
                    &WidgetExt::display(&window),
                    &css,
                    gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
            }
            crate::ui::layer::set_click_through(&window, true);
            slots.push(Slot { window, rating, rank });
        }
        let panel = Rc::new(Self { slots, key: Cell::new(u64::MAX) });
        let weak = Rc::downgrade(&panel);
        glib::timeout_add_local(Duration::from_millis(500), move || match weak.upgrade() {
            Some(p) => {
                p.tick();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        panel
    }

    fn hide_all(&self) {
        for s in &self.slots {
            if s.window.is_visible() {
                s.window.set_visible(false);
            }
        }
    }

    fn tick(&self) {
        let game = GAME_GEOMETRY.lock().ok().and_then(|g| *g);
        let live = minion_pool::live();
        let ratings: Vec<PlayerRating> = PLAYER_RATINGS.lock().map(|r| r.clone()).unwrap_or_default();
        let show = live.in_game
            && !MENU_VISIBLE.load(Ordering::Relaxed)
            && !ratings.is_empty()
            && !crate::ui::user_layout::ratings_hidden()
            && std::env::var("BGT_MMR").map(|v| v != "0").unwrap_or(true);
        // The game's own leaderboard order when readable, else the log's.
        let mem_places = crate::services::hs_memory::view().places;
        let places = if mem_places.is_empty() { live.places.clone() } else { mem_places };
        let Some(game) = game.filter(|_| show) else {
            self.hide_all();
            self.key.set(u64::MAX);
            return;
        };
        // Redraw only when something changed.
        let mut h = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        (game.x, game.y, game.width, game.height).hash(&mut h);
        places.hash(&mut h);
        PLAYER_RATINGS_REV.load(Ordering::Relaxed).hash(&mut h);
        crate::ui::layer::edit_mode().hash(&mut h);
        let key = h.finish();
        if key == self.key.get() {
            return;
        }
        self.key.set(key);

        let scale = crate::ui::layer::ui_scale().max(1) as f64;
        let units = scale * 1080.0 / game.height.max(1) as f64; // logical px -> 1080p units
        let w_units = LABEL_W as f64 * units;
        let h_units = (LABEL_H + 4) as f64 * units;
        for (i, slot) in self.slots.iter().enumerate() {
            let place = i as i32 + 1;
            let Some(player) = places.iter().find(|(_, p)| *p == place).map(|(id, _)| *id) else {
                slot.window.set_visible(false);
                continue;
            };
            let unknown = PlayerRating { player_id: player, name: String::new(), rating: None, rank: None, region: None };
            let r = ratings.iter().find(|r| r.player_id == player).unwrap_or(&unknown);
            if r.name.is_empty() {
                slot.rating.set_text("?");
                slot.rating.add_css_class("low");
                slot.rank.set_text("name unknown");
                slot.rank.set_visible(true);
            } else {
            match r.rating {
                Some(v) => {
                    slot.rating.set_text(&crate::services::mmr::format_rating(v));
                    slot.rating.remove_css_class("low");
                    let region = r.region.clone().unwrap_or_default();
                    slot.rank.set_text(&format!("{region} #{}", r.rank.unwrap_or(0)));
                    slot.rank.set_visible(true);
                }
                None => {
                    slot.rating.set_text("<8k");
                    slot.rating.add_css_class("low");
                    slot.rank.set_text("under 8,000");
                    slot.rank.set_visible(true);
                }
            }
            }
            slot.window.set_tooltip_text(Some(&r.name));
            let center = PORTRAIT_Y0 + PORTRAIT_H / 2.0 + i as f64 * PORTRAIT_PITCH;
            let anchor = GameAnchor::TopLeft {
                x: (PORTRAIT_X - 10.0 - w_units).max(0.0),
                y: center - h_units / 2.0,
            };
            game_anchor::place(&slot.window, &game, anchor);
            game_anchor::refit(&slot.window);
        }
    }
}
