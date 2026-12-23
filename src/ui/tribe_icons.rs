//! Tribe icons and the tavern tier shield, drawn with cairo.
//!
//! Three styles (a setting, see [`TribeIcons`]): card art of a minion of
//! the tribe in a round frame (the same cards Firestone uses), coloured
//! letter badges, or our own simple symbols.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::f64::consts::{PI, TAU};
use std::rc::Rc;
use std::sync::Arc;

use gtk4::cairo::{Context, FillRule, FontSlant, FontWeight, LineCap};
use gtk4::gdk::prelude::GdkCairoContextExt;
use gtk4::{gdk_pixbuf, glib};

use crate::services::card_art::CardArtService;
use crate::services::minion_pool::Tribe;
use crate::ui::user_layout::TribeIcons;

/// Colour per tribe (the minion list's palette).
pub fn color(t: Tribe) -> (f64, f64, f64) {
    let hex: u32 = match t {
        Tribe::Beast => 0x9fd67a,
        Tribe::Demon => 0xc98bff,
        Tribe::Dragon => 0xff9b6a,
        Tribe::Elemental => 0xffb2e0,
        Tribe::Mech => 0x9cc7ff,
        Tribe::Murloc => 0x6fe0d0,
        Tribe::Naga => 0x7fb0ff,
        Tribe::Pirate => 0xffd36a,
        Tribe::Quilboar => 0xff8fa0,
        Tribe::Undead => 0xc7d0d8,
        Tribe::Aberration => 0xb9e86a,
        Tribe::All => 0xffffff,
    };
    (
        f64::from((hex >> 16) & 0xff) / 255.0,
        f64::from((hex >> 8) & 0xff) / 255.0,
        f64::from(hex & 0xff) / 255.0,
    )
}

/// A minion that stands for the tribe (Firestone's picks; Zoatroid for
/// Aberrations).
pub fn art_card(t: Tribe) -> &'static str {
    match t {
        Tribe::Mech => "BGS_071",
        Tribe::Beast => "BGS_018",
        Tribe::Demon => "BG21_006",
        Tribe::Dragon => "BG29_813",
        Tribe::Murloc => "BGS_020",
        Tribe::Pirate => "BG26_135",
        Tribe::Elemental => "BGS_115",
        Tribe::Naga => "BG23_002",
        Tribe::Quilboar => "BG20_301",
        Tribe::Undead => "BG25_001",
        Tribe::Aberration => "BG36_098",
        Tribe::All => "BG_TSC_069",
    }
}

const DARK: (f64, f64, f64) = (0.1, 0.08, 0.14);
const GOLD: (f64, f64, f64) = (0.95, 0.78, 0.3);

// ---------------------------------------------------------------------------
// Card art, loaded once and shared by every icon
// ---------------------------------------------------------------------------

struct ArtCache {
    service: Arc<CardArtService>,
    images: HashMap<&'static str, gdk_pixbuf::Pixbuf>,
    requested: HashSet<&'static str>,
    /// Called when a picture arrives (panels redraw).
    listeners: Vec<Rc<dyn Fn()>>,
}

thread_local! {
    static ART: RefCell<Option<ArtCache>> = const { RefCell::new(None) };
}

fn with_art<R>(f: impl FnOnce(&mut ArtCache) -> R) -> R {
    ART.with(|a| {
        let mut a = a.borrow_mut();
        let cache = a.get_or_insert_with(|| ArtCache {
            service: Arc::new(CardArtService::new()),
            images: HashMap::new(),
            requested: HashSet::new(),
            listeners: Vec::new(),
        });
        f(cache)
    })
}

/// Redraw `f` whenever a tribe picture finishes loading.
pub fn on_art_loaded(f: impl Fn() + 'static) {
    with_art(|a| a.listeners.push(Rc::new(f)));
}

/// A card's art, starting the download the first time.
pub fn card_art(id: &'static str) -> Option<gdk_pixbuf::Pixbuf> {
    let (have, service) = with_art(|a| {
        if let Some(p) = a.images.get(id) {
            return (Some(p.clone()), None);
        }
        if a.requested.insert(id) { (None, Some(Arc::clone(&a.service))) } else { (None, None) }
    });
    if let Some(service) = service {
        glib::spawn_future_local(async move {
            let Ok(path) = service.get(id).await else { return };
            let Ok(pixbuf) = gdk_pixbuf::Pixbuf::from_file_at_size(&path, 256, 256) else { return };
            let listeners = with_art(|a| {
                a.images.insert(id, pixbuf);
                a.listeners.clone()
            });
            for l in listeners {
                l();
            }
        });
    }
    have
}

/// The picture for a tribe.
fn art(t: Tribe) -> Option<gdk_pixbuf::Pixbuf> {
    card_art(art_card(t))
}

/// A card's art in a round gold frame; until it loads, a dark disc with
/// `fallback` (a letter or two).
pub fn draw_card_disc(cr: &Context, id: &'static str, fallback: &str, x: f64, y: f64, r: f64) {
    let _ = cr.save();
    cr.new_path();
    match card_art(id) {
        Some(p) => art_icon(cr, &p, x, y, r),
        None => {
            cr.arc(x, y, r, 0.0, TAU);
            cr.set_source_rgb(0.12, 0.1, 0.16);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(GOLD.0, GOLD.1, GOLD.2);
            cr.set_line_width(r * 0.14);
            let _ = cr.stroke();
            cr.select_font_face("Sans", FontSlant::Normal, FontWeight::Bold);
            cr.set_font_size(r * 0.8);
            if let Ok(e) = cr.text_extents(fallback) {
                cr.move_to(x - e.width() / 2.0 - e.x_bearing(), y + e.height() / 2.0);
                let _ = cr.show_text(fallback);
            }
        }
    }
    let _ = cr.restore();
    cr.new_path();
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// Draws the tribe's icon as a disc of radius `r` centred on (x, y).
pub fn draw_icon(cr: &Context, style: TribeIcons, t: Tribe, x: f64, y: f64, r: f64) {
    let _ = cr.save();
    cr.new_path();
    match style {
        TribeIcons::Art => match art(t) {
            Some(p) => art_icon(cr, &p, x, y, r),
            // Until the picture is in, the symbol stands in for it.
            None => symbol_icon(cr, t, x, y, r),
        },
        TribeIcons::Letters => letter_icon(cr, t, x, y, r),
        TribeIcons::Symbols | TribeIcons::Off => symbol_icon(cr, t, x, y, r),
    }
    let _ = cr.restore();
    cr.new_path();
}

fn art_icon(cr: &Context, p: &gdk_pixbuf::Pixbuf, x: f64, y: f64, r: f64) {
    let (w, h) = (f64::from(p.width()), f64::from(p.height()));
    let _ = cr.save();
    cr.arc(x, y, r, 0.0, TAU);
    cr.clip();
    // The minion's face sits a bit above the middle of the art.
    let k = (2.0 * r) / (w * 0.62);
    cr.translate(x - w * k / 2.0, y - h * 0.42 * k);
    cr.scale(k, k);
    cr.set_source_pixbuf(p, 0.0, 0.0);
    let _ = cr.paint();
    let _ = cr.restore();
    cr.new_path();
    cr.arc(x, y, r, 0.0, TAU);
    cr.set_source_rgb(GOLD.0, GOLD.1, GOLD.2);
    cr.set_line_width(r * 0.14);
    let _ = cr.stroke();
}

fn letter_icon(cr: &Context, t: Tribe, x: f64, y: f64, r: f64) {
    let (cr_, cg, cb) = color(t);
    cr.arc(x, y, r, 0.0, TAU);
    cr.set_source_rgb(cr_, cg, cb);
    let _ = cr.fill_preserve();
    cr.set_source_rgb(DARK.0, DARK.1, DARK.2);
    cr.set_line_width(r * 0.1);
    let _ = cr.stroke();
    let short = t.short();
    cr.select_font_face("Sans", FontSlant::Normal, FontWeight::Bold);
    cr.set_font_size(r * if short.len() < 3 { 0.8 } else { 0.68 });
    if let Ok(e) = cr.text_extents(short) {
        cr.move_to(x - e.width() / 2.0 - e.x_bearing(), y + e.height() / 2.0);
        let _ = cr.show_text(short);
    }
}

fn symbol_icon(cr: &Context, t: Tribe, x: f64, y: f64, r: f64) {
    let (cr_, cg, cb) = color(t);
    cr.arc(x, y, r, 0.0, TAU);
    cr.set_source_rgb(0.12, 0.1, 0.16);
    let _ = cr.fill_preserve();
    cr.set_source_rgb(cr_, cg, cb);
    cr.set_line_width(r * 0.1);
    let _ = cr.stroke();
    glyph(cr, t, x, y, r * 0.72);
}

/// `n`-point star centred on (cx, cy).
fn star(cr: &Context, cx: f64, cy: f64, outer: f64, inner: f64) {
    for i in 0..10 {
        let a = -PI / 2.0 + f64::from(i) * PI / 5.0;
        let rr = if i % 2 == 0 { outer } else { inner };
        cr.line_to(cx + rr * a.cos(), cy + rr * a.sin());
    }
    cr.close_path();
}

fn ellipse(cr: &Context, x: f64, y: f64, rx: f64, ry: f64) {
    let _ = cr.save();
    cr.translate(x, y);
    cr.scale(rx, ry);
    cr.new_sub_path();
    cr.arc(0.0, 0.0, 1.0, 0.0, TAU);
    let _ = cr.restore();
}

/// Our own symbol for the tribe, in a unit box scaled to `r`. The
/// current source colour is the symbol's colour.
fn glyph(cr: &Context, t: Tribe, x: f64, y: f64, r: f64) {
    let _ = cr.save();
    cr.translate(x, y);
    cr.scale(r, r);
    cr.new_path();
    let dark = || cr.set_source_rgb(DARK.0, DARK.1, DARK.2);
    let fill = || {
        let _ = cr.fill();
    };
    match t {
        Tribe::Beast => {
            // paw
            ellipse(cr, 0.0, 0.25, 0.42, 0.34);
            fill();
            for (dx, dy) in [(-0.5, -0.25), (-0.18, -0.52), (0.18, -0.52), (0.5, -0.25)] {
                ellipse(cr, dx, dy, 0.16, 0.2);
                fill();
            }
        }
        Tribe::Demon => {
            // horns
            for s in [-1.0, 1.0] {
                cr.move_to(0.12 * s, 0.35);
                cr.curve_to(0.55 * s, 0.4, 0.7 * s, -0.1, 0.45 * s, -0.65);
                cr.curve_to(0.5 * s, -0.2, 0.35 * s, 0.1, 0.05 * s, 0.05);
                cr.close_path();
                fill();
            }
            cr.arc(0.0, 0.35, 0.28, 0.0, TAU);
            fill();
        }
        Tribe::Dragon => {
            // wing
            cr.move_to(-0.7, 0.5);
            cr.line_to(-0.2, -0.7);
            cr.curve_to(0.3, -0.6, 0.6, -0.4, 0.75, -0.1);
            cr.curve_to(0.45, -0.05, 0.4, 0.1, 0.42, 0.25);
            cr.curve_to(0.15, 0.15, 0.05, 0.3, 0.05, 0.45);
            cr.curve_to(-0.2, 0.3, -0.35, 0.4, -0.7, 0.5);
            cr.close_path();
            fill();
        }
        Tribe::Elemental => {
            // flame
            cr.move_to(0.0, -0.75);
            cr.curve_to(0.15, -0.35, 0.6, -0.2, 0.55, 0.25);
            cr.curve_to(0.5, 0.6, 0.2, 0.75, 0.0, 0.75);
            cr.curve_to(-0.35, 0.75, -0.6, 0.5, -0.55, 0.15);
            cr.curve_to(-0.5, -0.15, -0.2, -0.2, -0.2, -0.45);
            cr.curve_to(-0.05, -0.3, 0.05, -0.45, 0.0, -0.75);
            cr.close_path();
            fill();
        }
        Tribe::Mech => {
            // gear
            let n = 8;
            for i in 0..n * 2 {
                let a = f64::from(i) * PI / f64::from(n);
                let rr = if i % 2 == 0 { 0.72 } else { 0.55 };
                for da in [-0.17, 0.17] {
                    cr.line_to(rr * (a + da).cos(), rr * (a + da).sin());
                }
            }
            cr.close_path();
            cr.new_sub_path();
            cr.arc_negative(0.0, 0.0, 0.24, TAU, 0.0);
            cr.set_fill_rule(FillRule::EvenOdd);
            fill();
        }
        Tribe::Murloc => {
            // fish
            ellipse(cr, -0.1, 0.0, 0.5, 0.32);
            cr.move_to(0.3, 0.0);
            cr.line_to(0.75, -0.35);
            cr.line_to(0.75, 0.35);
            cr.close_path();
            fill();
            dark();
            cr.arc(-0.35, -0.06, 0.07, 0.0, TAU);
            fill();
        }
        Tribe::Naga => {
            // trident
            cr.set_line_width(0.13);
            cr.set_line_cap(LineCap::Round);
            cr.move_to(0.0, 0.75);
            cr.line_to(0.0, -0.6);
            let _ = cr.stroke();
            cr.move_to(-0.45, -0.6);
            cr.curve_to(-0.45, -0.05, 0.45, -0.05, 0.45, -0.6);
            let _ = cr.stroke();
            for dx in [-0.45, 0.0, 0.45] {
                cr.move_to(dx - 0.12, -0.55);
                cr.line_to(dx, -0.78);
                cr.line_to(dx + 0.12, -0.55);
                cr.close_path();
                fill();
            }
        }
        Tribe::Pirate => {
            // crossed swords
            cr.set_line_width(0.12);
            cr.set_line_cap(LineCap::Round);
            for s in [-1.0, 1.0] {
                cr.move_to(-0.55 * s, 0.55);
                cr.line_to(0.6 * s, -0.65);
                let _ = cr.stroke();
                cr.move_to(-0.5 * s, 0.28);
                cr.line_to(-0.28 * s, 0.5);
                let _ = cr.stroke();
            }
        }
        Tribe::Quilboar => {
            // snout and tusks
            ellipse(cr, 0.0, 0.0, 0.42, 0.3);
            fill();
            dark();
            for s in [-1.0, 1.0] {
                cr.arc(0.16 * s, 0.0, 0.07, 0.0, TAU);
                fill();
            }
            cr.set_source_rgb(1.0, 1.0, 1.0);
            for s in [-1.0, 1.0] {
                cr.move_to(0.38 * s, 0.15);
                cr.curve_to(0.7 * s, 0.25, 0.75 * s, -0.3, 0.55 * s, -0.6);
                cr.curve_to(0.6 * s, -0.2, 0.5 * s, 0.05, 0.35 * s, 0.0);
                cr.close_path();
                fill();
            }
        }
        Tribe::Undead => {
            // skull
            cr.arc(0.0, -0.1, 0.55, PI * 0.85, PI * 2.15);
            cr.line_to(0.3, 0.65);
            cr.line_to(-0.3, 0.65);
            cr.close_path();
            fill();
            dark();
            for s in [-1.0, 1.0] {
                cr.arc(0.22 * s, -0.05, 0.14, 0.0, TAU);
                fill();
            }
            cr.move_to(0.0, 0.15);
            cr.line_to(0.08, 0.3);
            cr.line_to(-0.08, 0.3);
            cr.close_path();
            fill();
        }
        Tribe::Aberration => {
            // eye
            cr.move_to(-0.75, 0.0);
            cr.curve_to(-0.3, -0.55, 0.3, -0.55, 0.75, 0.0);
            cr.curve_to(0.3, 0.55, -0.3, 0.55, -0.75, 0.0);
            cr.close_path();
            fill();
            dark();
            cr.arc(0.0, 0.0, 0.24, 0.0, TAU);
            fill();
        }
        Tribe::All => {
            star(cr, 0.0, 0.0, 0.75, 0.32);
            fill();
        }
    }
    let _ = cr.restore();
}

/// The tavern tier shield (purple, gold edge, one star per tier) in the
/// box (x, y, w, h).
pub fn draw_tier(cr: &Context, tier: i32, x: f64, y: f64, w: f64, h: f64) {
    let _ = cr.save();
    cr.new_path();
    cr.move_to(x, y);
    cr.line_to(x + w, y);
    cr.line_to(x + w, y + h * 0.62);
    cr.curve_to(x + w, y + h * 0.85, x + w * 0.6, y + h * 0.95, x + w / 2.0, y + h);
    cr.curve_to(x + w * 0.4, y + h * 0.95, x, y + h * 0.85, x, y + h * 0.62);
    cr.close_path();
    cr.set_source_rgb(0.55, 0.16, 0.55);
    let _ = cr.fill_preserve();
    cr.set_source_rgb(GOLD.0, GOLD.1, GOLD.2);
    cr.set_line_width((w * 0.06).max(1.0));
    let _ = cr.stroke();
    // Stars in two columns, like the game's tier icon.
    let stars = tier.clamp(1, 7);
    let cols = if stars > 1 { 2 } else { 1 };
    let rows = (stars + cols - 1) / cols;
    let sr = (w / (f64::from(cols) * 2.6)).min(h * 0.8 / (f64::from(rows) * 2.4));
    cr.set_source_rgb(1.0, 0.85, 0.35);
    for i in 0..stars {
        let (c, row) = (i % cols, i / cols);
        let cx = if cols == 1 || (stars % 2 == 1 && i == stars - 1) {
            x + w / 2.0
        } else {
            x + w / 2.0 + (f64::from(c) - 0.5) * sr * 2.3
        };
        let cy = y + h * 0.12 + sr * 1.2 + f64::from(row) * sr * 2.3;
        cr.new_path();
        star(cr, cx, cy, sr, sr * 0.45);
        let _ = cr.fill();
    }
    let _ = cr.restore();
    cr.new_path();
}

/// A tier shield not reached yet: grey, dim stars.
pub fn draw_tier_dim(cr: &Context, tier: i32, x: f64, y: f64, w: f64, h: f64) {
    let _ = cr.save();
    cr.push_group();
    draw_tier(cr, tier, x, y, w, h);
    let _ = cr.pop_group_to_source();
    let _ = cr.paint_with_alpha(0.28);
    let _ = cr.restore();
    cr.new_path();
}

/// White text with a dark outline, left edge at x, baseline at y.
pub fn outlined_text(cr: &Context, text: &str, x: f64, y: f64, size: f64) {
    let _ = cr.save();
    cr.new_path();
    cr.select_font_face("Sans", FontSlant::Normal, FontWeight::Bold);
    cr.set_font_size(size);
    cr.move_to(x, y);
    cr.text_path(text);
    cr.set_source_rgb(0.0, 0.0, 0.0);
    cr.set_line_width(size * 0.16);
    let _ = cr.stroke_preserve();
    cr.set_source_rgb(1.0, 1.0, 1.0);
    let _ = cr.fill();
    let _ = cr.restore();
    cr.new_path();
}

/// A keyword as a small line icon centred on (x, y), `r` its half size.
pub fn draw_keyword(cr: &Context, k: crate::services::minion_pool::Keyword, x: f64, y: f64, r: f64, rgb: (f64, f64, f64)) {
    use crate::services::minion_pool::Keyword as K;
    use std::f64::consts::{PI, TAU};
    cr.save().ok();
    cr.translate(x, y);
    cr.scale(r / 10.0, r / 10.0);
    cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
    cr.set_line_width(2.2);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    match k {
        // Megaphone.
        K::Battlecry => {
            cr.move_to(-9.0, -3.0);
            cr.line_to(-5.0, -3.0);
            cr.line_to(4.0, -8.0);
            cr.line_to(4.0, 8.0);
            cr.line_to(-5.0, 3.0);
            cr.line_to(-9.0, 3.0);
            cr.close_path();
            cr.move_to(7.0, -4.0);
            cr.curve_to(10.0, -2.0, 10.0, 2.0, 7.0, 4.0);
        }
        // Gravestone with a cross.
        K::Deathrattle => {
            cr.move_to(-7.0, 9.0);
            cr.line_to(-7.0, -2.0);
            cr.arc(0.0, -2.0, 7.0, PI, 0.0);
            cr.line_to(7.0, 9.0);
            cr.close_path();
            cr.move_to(0.0, -5.0);
            cr.line_to(0.0, 4.0);
            cr.move_to(-3.5, -1.5);
            cr.line_to(3.5, -1.5);
        }
        // Page with a tick.
        K::Mission => {
            cr.rectangle(-7.0, -9.0, 14.0, 18.0);
            cr.move_to(-3.5, 0.5);
            cr.line_to(-1.0, 3.5);
            cr.line_to(4.0, -3.0);
        }
        // Hourglass.
        K::EndOfTurn => {
            cr.move_to(-7.0, -9.0);
            cr.line_to(7.0, -9.0);
            cr.line_to(-7.0, 9.0);
            cr.line_to(7.0, 9.0);
            cr.close_path();
        }
        // Flag.
        K::Rally => {
            cr.move_to(-6.0, 9.0);
            cr.line_to(-6.0, -9.0);
            cr.line_to(7.0, -9.0);
            cr.line_to(4.0, -4.5);
            cr.line_to(7.0, 0.0);
            cr.line_to(-6.0, 0.0);
        }
        // Crossed swords.
        K::StartOfCombat => {
            cr.move_to(-8.0, 8.0);
            cr.line_to(8.0, -8.0);
            cr.move_to(8.0, 8.0);
            cr.line_to(-8.0, -8.0);
            cr.move_to(4.0, -8.0);
            cr.line_to(8.0, -8.0);
            cr.line_to(8.0, -4.0);
            cr.move_to(-8.0, -4.0);
            cr.line_to(-8.0, -8.0);
            cr.line_to(-4.0, -8.0);
        }
        // Sword up.
        K::Avenge => {
            cr.move_to(0.0, -9.0);
            cr.line_to(3.0, -6.0);
            cr.line_to(0.0, 4.0);
            cr.line_to(-3.0, -6.0);
            cr.close_path();
            cr.move_to(-5.0, 4.0);
            cr.line_to(5.0, 4.0);
            cr.move_to(0.0, 4.0);
            cr.line_to(0.0, 9.0);
        }
        // Bubble with a shine.
        K::DivineShield => {
            cr.arc(0.0, 0.0, 8.5, 0.0, TAU);
            cr.new_sub_path();
            cr.arc(0.0, 0.0, 4.5, PI * 1.05, PI * 1.55);
        }
        // Shield.
        K::Taunt => {
            cr.move_to(0.0, -9.0);
            cr.line_to(8.0, -6.0);
            cr.line_to(8.0, 0.0);
            cr.curve_to(8.0, 5.0, 4.0, 8.0, 0.0, 9.5);
            cr.curve_to(-4.0, 8.0, -8.0, 5.0, -8.0, 0.0);
            cr.line_to(-8.0, -6.0);
            cr.close_path();
        }
        // Circle arrow.
        K::Reborn => {
            cr.arc(0.0, 0.0, 7.5, -0.95, 4.4);
            cr.move_to(0.9, -8.6);
            cr.line_to(4.4, -6.1);
            cr.line_to(4.6, -1.8);
        }
        // Magnet.
        K::Magnetic => {
            cr.move_to(-7.0, -9.0);
            cr.line_to(-7.0, 1.0);
            cr.arc_negative(0.0, 1.0, 7.0, PI, 0.0);
            cr.line_to(7.0, -9.0);
            cr.move_to(-7.0, -5.0);
            cr.line_to(-3.0, -5.0);
            cr.move_to(3.0, -5.0);
            cr.line_to(7.0, -5.0);
        }
        // Gem.
        K::BloodGem => {
            cr.move_to(-5.0, -8.0);
            cr.line_to(5.0, -8.0);
            cr.line_to(9.0, -2.0);
            cr.line_to(0.0, 9.0);
            cr.line_to(-9.0, -2.0);
            cr.close_path();
            cr.move_to(-9.0, -2.0);
            cr.line_to(9.0, -2.0);
        }
        // Four-point sparkle.
        K::SpellSynergy => {
            cr.move_to(0.0, -9.0);
            cr.line_to(2.5, -2.5);
            cr.line_to(9.0, 0.0);
            cr.line_to(2.5, 2.5);
            cr.line_to(0.0, 9.0);
            cr.line_to(-2.5, 2.5);
            cr.line_to(-9.0, 0.0);
            cr.line_to(-2.5, -2.5);
            cr.close_path();
        }
        // Coin.
        K::Economy => {
            cr.arc(0.0, 0.0, 8.5, 0.0, TAU);
            cr.move_to(0.0, -5.5);
            cr.line_to(0.0, 5.5);
            cr.move_to(3.0, -3.0);
            cr.curve_to(1.0, -4.5, -3.5, -4.0, -3.0, -1.5);
            cr.curve_to(-2.5, 0.5, 3.5, 0.0, 3.0, 2.0);
            cr.curve_to(2.5, 4.5, -2.0, 4.5, -3.0, 3.0);
        }
    }
    let _ = cr.stroke();
    cr.restore().ok();
}
