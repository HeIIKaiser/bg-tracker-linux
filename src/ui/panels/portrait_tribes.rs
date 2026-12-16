//! Tavern tier and main tribe next to each leaderboard portrait, plus a
//! row with the lobby's tribes at the top-left (the hsbg.cards layout).
//!
//! The game shows both in the portrait's tooltip; here they are always
//! visible. Data comes from the game's memory (`m_realTimePlayerTechLevel`
//! and the tile's tribe counts, as Firestone reads them). The icon style
//! is a setting (card art, letters or symbols; see the control bar).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{CssProvider, DrawingArea, Window};

use crate::services::hs_memory::{self, TileInfo};
use crate::services::minion_pool::{self, Tribe};
use crate::services::mmr::{GAME_GEOMETRY, MENU_VISIBLE};
use crate::ui::layer::{Edge, KeyboardMode, Layer, OverlayLayer};
use crate::ui::panels::game_anchor::{self, GameAnchor};
use crate::ui::tribe_icons;
use crate::ui::user_layout::{self, TribeIcons};

/// Portrait column (1080p units), as in `portrait_mmr`.
const PORTRAIT_Y0: f64 = 170.0;
const PORTRAIT_PITCH: f64 = 92.5;
/// Just right of the portraits (the current opponent's sticks out a bit).
const BADGE_X: f64 = 362.0;
/// Badge size (logical px at UI size 1).
const BADGE_W: i32 = 40;
const BADGE_H: i32 = 64;
/// Lobby tribes row.
const LOBBY_ANCHOR: GameAnchor = GameAnchor::TopLeft { x: 6.0, y: 96.0 };
const LOBBY_STEP: i32 = 46;
const LOBBY_H: i32 = 50;

#[derive(Debug, Default, Clone, PartialEq)]
struct Badge {
    tier: Option<i32>,
    tribe: Option<(Tribe, i32)>,
}

struct Slot {
    window: Window,
    area: DrawingArea,
    data: Rc<RefCell<Badge>>,
}

pub struct PortraitTribes {
    slots: Vec<Slot>,
    lobby: Window,
    lobby_area: DrawingArea,
    lobby_tribes: Rc<RefCell<Vec<Tribe>>>,
    key: Cell<u64>,
    art_rev: Rc<Cell<u64>>,
}

fn overlay_window(title: &str, namespace: &str) -> Window {
    let window = Window::builder().title(title).decorated(false).resizable(false).build();
    window.init_layer_shell();
    window.set_layer(Layer::Overlay);
    window.set_namespace(namespace);
    window.set_exclusive_zone(-1);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, false);
    window.set_anchor(Edge::Bottom, false);
    window.add_css_class("bgt-ptribe-window");
    window
}

impl PortraitTribes {
    pub fn new() -> Rc<Self> {
        let css = CssProvider::new();
        css.load_from_string("window.bgt-ptribe-window { background-color: rgb(12, 10, 16); }");
        let style = || user_layout::tribe_icons();

        let mut slots = Vec::new();
        for i in 0..8 {
            // One shared name: dragging one badge in layout mode moves them all.
            let window = overlay_window("Battlegrounds Portrait Tribes", "battlegrounds-tracker-portrait-tribes");
            let area = DrawingArea::new();
            area.set_content_width(BADGE_W);
            area.set_content_height(BADGE_H);
            let data: Rc<RefCell<Badge>> = Rc::default();
            let d = Rc::clone(&data);
            area.set_draw_func(move |_, cr, w, _h| {
                cr.set_source_rgb(12.0 / 255.0, 10.0 / 255.0, 16.0 / 255.0);
                let _ = cr.paint();
                let b = d.borrow();
                let w = f64::from(w);
                if let Some(tier) = b.tier {
                    tribe_icons::draw_tier(cr, tier, w / 2.0 - 11.0, 3.0, 22.0, 27.0);
                }
                if let Some((tribe, count)) = b.tribe {
                    tribe_icons::draw_icon(cr, style(), tribe, 13.0, 47.0, 11.0);
                    tribe_icons::outlined_text(cr, &count.to_string(), 26.0, 52.0, 14.0);
                }
            });
            window.set_child(Some(&area));
            if i == 0 {
                gtk4::style_context_add_provider_for_display(
                    &WidgetExt::display(&window),
                    &css,
                    gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
            }
            crate::ui::layer::set_click_through(&window, true);
            slots.push(Slot { window, area, data });
        }

        let lobby = overlay_window("Battlegrounds Lobby Tribes", "battlegrounds-tracker-lobby-tribes");
        let lobby_area = DrawingArea::new();
        lobby_area.set_content_height(LOBBY_H);
        let lobby_tribes: Rc<RefCell<Vec<Tribe>>> = Rc::default();
        let lt = Rc::clone(&lobby_tribes);
        lobby_area.set_draw_func(move |_, cr, _w, _h| {
            cr.set_source_rgb(12.0 / 255.0, 10.0 / 255.0, 16.0 / 255.0);
            let _ = cr.paint();
            for (i, t) in lt.borrow().iter().enumerate() {
                let x = 6.0 + f64::from(LOBBY_STEP) * (i as f64 + 0.5);
                tribe_icons::draw_icon(cr, style(), *t, x, 19.0, 14.0);
                cr.select_font_face("Sans", gtk4::cairo::FontSlant::Normal, gtk4::cairo::FontWeight::Normal);
                cr.set_font_size(8.5);
                cr.set_source_rgb(0.9, 0.88, 0.95);
                if let Ok(e) = cr.text_extents(t.name()) {
                    cr.move_to(x - e.width() / 2.0 - e.x_bearing(), 45.0);
                    let _ = cr.show_text(t.name());
                }
            }
        });
        lobby.set_child(Some(&lobby_area));
        crate::ui::layer::set_click_through(&lobby, true);

        let panel = Rc::new(Self {
            slots,
            lobby,
            lobby_area,
            lobby_tribes,
            key: Cell::new(u64::MAX),
            art_rev: Rc::new(Cell::new(0)),
        });
        // A tribe picture arrived: redraw.
        let rev = Rc::clone(&panel.art_rev);
        tribe_icons::on_art_loaded(move || rev.set(rev.get() + 1));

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
        if self.lobby.is_visible() {
            self.lobby.set_visible(false);
        }
    }

    fn tick(&self) {
        let style = user_layout::tribe_icons();
        let live = minion_pool::live();
        let game = GAME_GEOMETRY.lock().ok().and_then(|g| *g);
        let show = live.in_game && !MENU_VISIBLE.load(Ordering::Relaxed);
        let badges_on = style != TribeIcons::Off && user_layout::on(user_layout::opt::PORTRAIT_TRIBES, true);
        let lobby_on = user_layout::on(user_layout::opt::LOBBY_TRIBES, true);
        let Some(game) = game.filter(|_| show) else {
            self.hide_all();
            self.key.set(u64::MAX);
            return;
        };
        let view = hs_memory::view();
        let lobby: Vec<Tribe> = if live.tribes_exact && lobby_on { live.tribes.clone() } else { Vec::new() };
        // Duos lays the leaderboard out in teams; only the lobby row there.
        let badges: Vec<Option<Badge>> = (1..=8)
            .map(|place| if live.duos || !badges_on { None } else { badge_for(&view.tiles, place) })
            .collect();

        let mut h = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        (game.x, game.y, game.width, game.height).hash(&mut h);
        format!("{style:?}{lobby:?}").hash(&mut h);
        for b in &badges {
            b.as_ref().map(|b| (b.tier, b.tribe.map(|(t, n)| (format!("{t:?}"), n)))).hash(&mut h);
        }
        self.art_rev.get().hash(&mut h);
        // Right of the name/rating tags when they show, so the rank stays
        // readable.
        let badge_x = BADGE_X.max(crate::ui::panels::portrait_mmr::tags_right() + 4.0);
        (badge_x as i64).hash(&mut h);
        crate::ui::layer::edit_mode().hash(&mut h);
        let key = h.finish();
        if key == self.key.get() {
            return;
        }
        self.key.set(key);

        for (i, (slot, badge)) in self.slots.iter().zip(&badges).enumerate() {
            let Some(badge) = badge else {
                slot.window.set_visible(false);
                continue;
            };
            *slot.data.borrow_mut() = badge.clone();
            slot.area.queue_draw();
            let top = PORTRAIT_Y0 + i as f64 * PORTRAIT_PITCH;
            game_anchor::place(&slot.window, &game, GameAnchor::TopLeft { x: badge_x, y: top + 2.0 });
            game_anchor::refit(&slot.window);
        }

        if lobby.is_empty() {
            self.lobby.set_visible(false);
        } else {
            self.lobby_area.set_content_width(12 + LOBBY_STEP * lobby.len() as i32);
            *self.lobby_tribes.borrow_mut() = lobby;
            self.lobby_area.queue_draw();
            game_anchor::place(&self.lobby, &game, LOBBY_ANCHOR);
            game_anchor::refit(&self.lobby);
        }
    }
}

/// What the portrait at `place` shows; None when there's nothing to show.
fn badge_for(tiles: &[TileInfo], place: i32) -> Option<Badge> {
    let t = tiles.iter().find(|t| t.place == place)?;
    let b = Badge {
        tier: t.tier,
        tribe: t.tribe.and_then(|(race, n)| Some((Tribe::from_race_id(race)?, n))),
    };
    (b.tier.is_some() || b.tribe.is_some()).then_some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_for_place() {
        let tiles = vec![
            TileInfo { player_id: 3, place: 1, tier: Some(5), tribe: Some((23, 5)), triples: None },
            TileInfo { player_id: 4, place: 2, tier: None, tribe: None, triples: None },
            TileInfo { player_id: 5, place: 3, tier: Some(2), tribe: Some((999, 2)), triples: None },
        ];
        assert_eq!(badge_for(&tiles, 1), Some(Badge { tier: Some(5), tribe: Some((Tribe::Pirate, 5)) }));
        assert_eq!(badge_for(&tiles, 2), None);
        assert_eq!(badge_for(&tiles, 3), Some(Badge { tier: Some(2), tribe: None }));
        assert_eq!(badge_for(&tiles, 4), None);
    }
}
