//! Rings around pinned cards in Bob's shop (test feature, off by default;
//! Settings → Minion list). Pin cards or tribes in the minion list with a
//! right-click; a comp's cards can be pinned from its guide.
//!
//! The shop's contents and order come from the game log; where each card
//! sits on screen follows from how many cards Bob offers (the row is
//! centred, minions first, then spells). Measured on a 16:9 4K screen;
//! positions are in 1080p units from the centre, so other sizes scale.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{CssProvider, DrawingArea, Window};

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
fn pinned(slot: &ShopSlot, cards: &[i32], tribes: &[String]) -> bool {
    let Some(dbf) = slot.dbf_id else { return false };
    if cards.contains(&dbf) {
        return true;
    }
    if tribes.is_empty() {
        return false;
    }
    minion_pool::pool()
        .and_then(|p| p.by_dbf(dbf).cloned())
        .is_some_and(|c| {
            c.tribes.iter().any(|t| *t == crate::services::minion_pool::Tribe::All || tribes.iter().any(|n| n == t.name()))
        })
}

pub struct ShopHalos {
    rings: Vec<(Window, DrawingArea)>,
    key: Cell<u64>,
}

impl ShopHalos {
    pub fn new() -> Rc<Self> {
        let css = CssProvider::new();
        css.load_from_string("window.bgt-halo { background-color: #ffd54a; }");
        let mut rings = Vec::new();
        for i in 0..MAX {
            let w = Window::builder().title("Battlegrounds Pinned").decorated(false).resizable(false).build();
            w.init_layer_shell();
            w.set_layer(Layer::Overlay);
            w.set_namespace("battlegrounds-tracker-halos");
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
        let panel = Rc::new(Self { rings, key: Cell::new(u64::MAX) });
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
        let offsets = slot_offsets(&live.shop_slots);
        let mut used = 0;
        for (slot, dx) in live.shop_slots.iter().zip(offsets) {
            // Layout mode rings every card, to check the positions.
            if !(edit || pinned(slot, &cards, &tribes)) || used >= self.rings.len() {
                continue;
            }
            let (w, area) = &self.rings[used];
            used += 1;
            let (rw, rh) = if slot.spell { CARD } else { OVAL };
            // The overlay's scale (2 on 4K): the window may not have a
            // monitor yet the first time.
            let s = crate::ui::layer::ui_scale().max(1) as f64;
            // Units -> logical px.
            area.set_content_width((rw * k / s).round() as i32);
            area.set_content_height((rh * k / s).round() as i32);
            game_anchor::place(w, &game, GameAnchor::TopLeft { x: center + dx - rw / 2.0, y: SHOP_Y - rh / 2.0 });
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
}
