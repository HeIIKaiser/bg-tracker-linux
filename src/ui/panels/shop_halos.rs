//! Rings around pinned cards in Bob's shop (test feature, off by default;
//! Settings → Minion list). Pin cards or tribes in the minion list with a
//! right-click; a comp's cards can be pinned from its guide.
//!
//! The shop's contents and order come from the game log; where each card
//! sits on screen follows from how many cards Bob offers (the row is
//! centred, minions first, then spells). Measured on a 16:9 4K screen;
//! positions are in 1080p units from the centre, so other sizes scale.
//!
//! In layout mode a gold "Shop row" bar sits under the row: dragging it
//! moves every ring, scrolling on it makes the row (ring size and
//! spacing) bigger or smaller. The rings and the bar share one layout
//! name, so they keep one saved position and size.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{CssProvider, DrawingArea, Label, Window};

use crate::services::minion_pool::{self, ShopSlot};
use crate::services::mmr::{GAME_GEOMETRY, MENU_VISIBLE};
use crate::ui::layer::{Edge, KeyboardMode, Layer, OverlayLayer};
use crate::ui::panels::game_anchor::{self, GameAnchor};
use crate::ui::user_layout::{self as ul, opt};

/// Centre height of the shop row (1080p units).
const SHOP_Y: f64 = 402.0;
/// Distance between neighbouring minions, and from a minion to a spell.
const MINION_STEP: f64 = 135.5;
const SPELL_STEP: f64 = 148.0;
/// Ring size around a minion (oval) and a spell (card), 1080p units.
const OVAL: (f64, f64) = (132.0, 166.0);
const CARD: (f64, f64) = (140.0, 148.0);
const THICK: f64 = 5.0;
const MAX: usize = 9;
/// Saved position and size of the whole row (rings and the layout bar).
pub const LAYOUT_NAME: &str = "battlegrounds-tracker-halos";
/// The layout-mode bar: as wide as a full row of seven minions, just
/// under the rings.
const BAR_W: f64 = 6.0 * MINION_STEP + OVAL.0;
const BAR_H: f64 = 30.0;
const BAR_GAP: f64 = 8.0;

/// Centre x of each slot, relative to the screen centre (1080p units).
pub fn slot_offsets(slots: &[ShopSlot]) -> Vec<f64> {
    let mut xs = Vec::with_capacity(slots.len());
    let mut x = 0.0;
    for (i, s) in slots.iter().enumerate() {
        if i > 0 {
            x += if s.spell { SPELL_STEP } else { MINION_STEP };
        }
        xs.push(x);
    }
    let mid = xs.last().copied().unwrap_or(0.0) / 2.0;
    xs.iter().map(|x| x - mid).collect()
}

/// Whether a shop card is pinned (itself, or one of its tribes).
fn pinned(slot: &ShopSlot, cards: &[i32], tribes: &[String], tiers: &[i32], keywords: &[String]) -> bool {
    let Some(dbf) = slot.dbf_id else { return false };
    if cards.contains(&dbf) {
        return true;
    }
    if tribes.is_empty() && tiers.is_empty() && keywords.is_empty() {
        return false;
    }
    minion_pool::pool()
        .and_then(|p| p.by_dbf(dbf))
        .is_some_and(|c| matches_group(c, tribes, tiers, keywords))
}

fn matches_group(c: &minion_pool::PoolCard, tribes: &[String], tiers: &[i32], keywords: &[String]) -> bool {
    tiers.contains(&c.tier)
        || c.keywords.iter().any(|k| keywords.iter().any(|n| n == k.name()))
        || (!tribes.is_empty() && c.tribes.iter().any(|t| *t == minion_pool::Tribe::All || tribes.iter().any(|n| n == t.name())))
}

pub struct ShopHalos {
    rings: Vec<(Window, DrawingArea)>,
    bar: (Window, Label),
    key: Cell<u64>,
}

impl ShopHalos {
    pub fn new() -> Rc<Self> {
        let css = CssProvider::new();
        css.load_from_string(
            "window.bgt-halo { background-color: #ffd54a; } \
             window.bgt-halo-bar { background-color: #ffd54a; background-image: none; } \
             window.bgt-halo-bar label { color: #2a1d05; font-weight: bold; }",
        );
        let mut rings = Vec::new();
        for i in 0..MAX {
            let w = Window::builder().title("Battlegrounds Pinned").decorated(false).resizable(false).build();
            w.init_layer_shell();
            w.set_layer(Layer::Overlay);
            w.set_namespace(LAYOUT_NAME);
            w.set_exclusive_zone(-1);
            w.set_keyboard_mode(KeyboardMode::None);
            w.set_anchor(Edge::Top, true);
            w.set_anchor(Edge::Left, true);
            w.set_anchor(Edge::Right, false);
            w.set_anchor(Edge::Bottom, false);
            w.add_css_class("bgt-halo");
            let area = DrawingArea::new();
            w.set_child(Some(&area));
            if i == 0 {
                gtk4::style_context_add_provider_for_display(&WidgetExt::display(&w), &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
            }
            crate::ui::layer::set_click_through(&w, true);
            rings.push((w, area));
        }
        let bar = {
            let w = Window::builder().title("Battlegrounds Shop Row").decorated(false).resizable(false).build();
            w.init_layer_shell();
            w.set_layer(Layer::Overlay);
            w.set_exclusive_zone(-1);
            w.set_keyboard_mode(KeyboardMode::None);
            w.set_anchor(Edge::Top, true);
            w.set_anchor(Edge::Left, true);
            w.set_anchor(Edge::Right, false);
            w.set_anchor(Edge::Bottom, false);
            w.add_css_class("bgt-halo-bar");
            let label = Label::new(Some("Shop row: drag to line the rings up with the cards, scroll to resize"));
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            w.set_child(Some(&label));
            w.set_namespace(LAYOUT_NAME);
            (w, label)
        };
        let panel = Rc::new(Self { rings, bar, key: Cell::new(u64::MAX) });
        let weak = Rc::downgrade(&panel);
        // Fast: rolling replaces the shop several times a second.
        glib::timeout_add_local(Duration::from_millis(50), move || match weak.upgrade() {
            Some(p) => {
                p.tick();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        panel
    }

    fn hide_all(&self) {
        for (w, _) in &self.rings {
            if w.is_visible() {
                w.set_visible(false);
            }
        }
        if self.bar.0.is_visible() {
            self.bar.0.set_visible(false);
        }
    }

    fn tick(&self) {
        let live = minion_pool::live();
        let on = ul::on(opt::HALOS, false);
        let game = GAME_GEOMETRY.lock().ok().and_then(|g| *g);
        let show = on && live.in_game && !MENU_VISIBLE.load(std::sync::atomic::Ordering::Relaxed);
        let Some(game) = game.filter(|_| show) else {
            self.hide_all();
            self.key.set(u64::MAX);
            return;
        };
        let cards = ul::pinned_cards();
        let tribes = ul::pinned_tribes();
        let tiers = ul::pinned_tiers();
        let keywords = ul::pinned_keywords();
        let edit = crate::ui::layer::edit_mode();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        (game.x, game.y, game.width, game.height, edit, ul::rev()).hash(&mut h);
        live.shop_slots.hash(&mut h);
        let key = h.finish();
        if key == self.key.get() {
            return;
        }
        self.key.set(key);

        let k = game.height as f64 / 1080.0;
        let center = game.width as f64 / k / 2.0;
        // The overlay's scale (2 on 4K): the window may not have a
        // monitor yet the first time.
        let s = crate::ui::layer::ui_scale().max(1) as f64;
        // Row size from layout mode (scroll on the bar). The windows'
        // zoom containers grow their content by `z`; positions are worked
        // out here so the row grows around its centre.
        let z = ul::zoom(LAYOUT_NAME);
        // Keep every window's zoom in step with the saved one (a reset in
        // Settings changes it without going through layout mode).
        for w in self.rings.iter().map(|(w, _)| w).chain(std::iter::once(&self.bar.0)) {
            if let Some(b) = crate::ui::zoom::bin_of(w)
                && (b.zoom() - z).abs() > 0.001
            {
                b.set_zoom(z);
            }
        }

        if edit {
            let (w, label) = &self.bar;
            label.set_size_request((BAR_W * k / s).round() as i32, (BAR_H * k / s).round() as i32);
            game_anchor::place(
                w,
                &game,
                GameAnchor::TopLeft { x: center - BAR_W * z / 2.0, y: SHOP_Y + (OVAL.1 / 2.0 + BAR_GAP) * z },
            );
            game_anchor::refit(w);
        } else if self.bar.0.is_visible() {
            self.bar.0.set_visible(false);
        }

        let offsets = slot_offsets(&live.shop_slots);
        let mut used = 0;
        for (slot, dx) in live.shop_slots.iter().zip(offsets) {
            // Layout mode rings every card, to check the positions.
            if !(edit || pinned(slot, &cards, &tribes, &tiers, &keywords)) || used >= self.rings.len() {
                continue;
            }
            let (w, area) = &self.rings[used];
            used += 1;
            let (rw, rh) = if slot.spell { CARD } else { OVAL };
            // Units -> logical px (the zoom container adds `z`).
            area.set_content_width((rw * k / s).round() as i32);
            area.set_content_height((rh * k / s).round() as i32);
            game_anchor::place(
                w,
                &game,
                GameAnchor::TopLeft { x: center + (dx - rw / 2.0) * z, y: SHOP_Y - rh / 2.0 * z },
            );
            game_anchor::refit(w);
            let win = w.clone();
            let oval = !slot.spell;
            glib::timeout_add_local_once(Duration::from_millis(40), move || {
                crate::ui::layer::set_ring(&win, oval, THICK * k / s);
            });
        }
        for (w, _) in &self.rings[used..] {
            if w.is_visible() {
                w.set_visible(false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(spell: bool) -> ShopSlot {
        ShopSlot { pos: 0, card_id: String::new(), dbf_id: None, spell }
    }

    #[test]
    fn shop_row_is_centred_like_the_game() {
        // Measured: 4 minions and a spell at 683, 818, 955, 1090, 1238
        // (1080p units, screen centre 960).
        let xs = slot_offsets(&[slot(false), slot(false), slot(false), slot(false), slot(true)]);
        let measured = [683.0, 818.0, 955.0, 1090.0, 1238.0];
        for (x, m) in xs.iter().zip(measured) {
            assert!((960.0 + x - m).abs() < 4.0, "{} vs {m}", 960.0 + x);
        }
    }

    #[test]
    fn group_pins_match_independently() {
        use minion_pool::{Keyword, PoolCard, Tribe};
        let mut card = PoolCard {
            card_id: "test".into(), dbf_id: 1, name: "Test".into(), tier: 3,
            tribes: vec![Tribe::Beast], keywords: vec![Keyword::Battlecry],
            attack: 1, health: 1, text: String::new(), is_spell: false,
            duos_only: false, golden_id: None,
        };
        assert!(matches_group(&card, &[], &[3], &[]));
        assert!(matches_group(&card, &[], &[], &["Battlecry".into()]));
        assert!(matches_group(&card, &["Beast".into()], &[], &[]));
        assert!(!matches_group(&card, &["Mech".into()], &[2], &["Deathrattle".into()]));
        card.tribes = vec![Tribe::All];
        assert!(matches_group(&card, &["Mech".into()], &[], &[]));
        assert!(!matches_group(&card, &[], &[], &[]));
    }
}
