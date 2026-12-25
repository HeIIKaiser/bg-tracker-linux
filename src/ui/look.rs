//! The overlay's look: Classic (the original) or Obsidian (dark, rounded,
//! one accent colour). Obsidian is a style sheet on top of each panel's own
//! CSS, switched on by a class on every overlay window, so Classic stays
//! exactly as it was. Also holds the layout choices that come with the new
//! look (one snapped column or loose panels) and the ☰ menu's actions.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::ui::user_layout::{self as ul};

/// Option keys.
pub mod key {
    /// "classic" or "obsidian".
    pub const LOOK: &str = "look";
    /// "gold", "blue", "purple" or "green".
    pub const ACCENT: &str = "accent";
    /// "column" (snapped next to the leaderboard) or "loose".
    pub const PANELS: &str = "panels";
    /// Keyword buttons: "text" or "icons".
    pub const KEYWORDS: &str = "keyword_style";
    /// Hotkey that opens the minion list search (off by default).
    pub const SEARCH_HOTKEY: &str = "search_hotkey";
    /// Which key: "F3", "F2", ...
    pub const SEARCH_KEY: &str = "search_key";
    /// Timewarped cards also in the tier lists (with an hourglass).
    pub const TIMEWARPED_IN_TIERS: &str = "timewarped_in_tiers";
    /// Counters at zero stay hidden in the strip.
    pub const HIDE_ZERO: &str = "hide_zero_counters";
    /// Deity box when Aberrations are in the lobby.
    pub const DEITY: &str = "deity";
    /// Anomaly box in the column.
    pub const ANOMALY: &str = "anomaly";
    /// Trinket badges on the portraits.
    pub const TRINKET_BADGES: &str = "trinket_badges";
    /// Dark Gift marks on last-seen boards.
    pub const GIFT_MARKS: &str = "gift_marks";
    /// Clicking a portrait pins its board open.
    pub const BOARD_PIN: &str = "board_pin";
    /// MMR graph in the column's session part.
    pub const MMR_GRAPH: &str = "mmr_graph";
    /// Tribes in the column: "split" (in / out rows) or "in" (in only).
    pub const TRIBE_ROWS: &str = "tribe_rows";
    /// Minion list tribe buttons: "text", "icons" or "images".
    pub const LIST_TRIBES: &str = "list_tribes";
    /// Minion list width in logical pixels (empty: the look's default).
    pub const LIST_WIDTH: &str = "list_width";
    /// Order of the top-right buttons (comma list of ids).
    pub const CORNER_ORDER: &str = "corner_order";
    /// Top-right buttons switched off (comma list of ids).
    pub const CORNER_HIDDEN: &str = "corner_hidden";
    /// Background of the name/rating tags by the portraits, 0–100 (%).
    pub const TAG_OPACITY: &str = "tag_opacity";
    /// Background of the tier badges by the portraits, 0–100 (%).
    pub const BADGE_OPACITY: &str = "badge_opacity";
}

/// The new look is on.
pub fn obsidian() -> bool {
    ul::choice(key::LOOK, "classic") == "obsidian"
}

/// Panels snap into one column (new look only).
pub fn column() -> bool {
    obsidian() && ul::choice(key::PANELS, "column") == "column"
}

/// Keyword buttons as icons.
/// How the minion list draws its tribe buttons (setting, default text).
pub fn list_tribes() -> Option<ul::TribeIcons> {
    match ul::choice(key::LIST_TRIBES, "text").as_str() {
        "icons" => Some(ul::TribeIcons::Symbols),
        "images" => Some(ul::TribeIcons::Art),
        _ => None,
    }
}

/// The top-right buttons: id and name, in their default order.
pub const CORNER_BUTTONS: [(&str, &str); 5] = [
    ("history", "Match history"),
    ("guide", "Hero guide"),
    ("layout", "Layout mode"),
    ("bell", "Updates & patch notes"),
    ("menu", "Menu ☰"),
];

/// The top-right buttons in the order set in Settings.
pub fn corner_order() -> Vec<&'static str> {
    let saved = ul::choice(key::CORNER_ORDER, "");
    let mut out: Vec<&'static str> = saved
        .split(',')
        .filter_map(|id| CORNER_BUTTONS.iter().find(|(b, _)| *b == id.trim()).map(|(b, _)| *b))
        .collect();
    for (id, _) in CORNER_BUTTONS {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Whether a top-right button shows (the menu always does).
pub fn corner_shown(id: &str) -> bool {
    id == "menu" || !ul::choice(key::CORNER_HIDDEN, "").split(',').any(|h| h.trim() == id)
}

/// Moves a top-right button one place (`-1` left, `1` right).
pub fn move_corner(id: &str, by: i32) {
    let mut order = corner_order();
    let Some(i) = order.iter().position(|b| *b == id) else { return };
    let j = i as i32 + by;
    if j < 0 || j as usize >= order.len() {
        return;
    }
    order.swap(i, j as usize);
    ul::set_choice(key::CORNER_ORDER, &order.join(","));
}

/// Shows or hides a top-right button.
pub fn set_corner_shown(id: &str, on: bool) {
    let mut hidden: Vec<String> =
        ul::choice(key::CORNER_HIDDEN, "").split(',').map(|h| h.trim().to_string()).filter(|h| !h.is_empty() && h != id).collect();
    if !on {
        hidden.push(id.to_string());
    }
    ul::set_choice(key::CORNER_HIDDEN, &hidden.join(","));
}

/// An opacity setting as 0.0–1.0.
pub fn opacity(name: &str, default: u32) -> f64 {
    f64::from(ul::choice(name, &default.to_string()).parse::<u32>().unwrap_or(default).min(100)) / 100.0
}

/// Name/rating tag background (default solid).
pub fn tag_opacity() -> f64 {
    opacity(key::TAG_OPACITY, 100)
}

/// Tier badge background (default none).
pub fn badge_opacity() -> f64 {
    opacity(key::BADGE_OPACITY, 0)
}

pub fn keyword_icons() -> bool {
    ul::choice(key::KEYWORDS, "text") == "icons"
}

/// The accent colour, `#rrggbb`.
pub fn accent() -> &'static str {
    match ul::choice(key::ACCENT, "gold").as_str() {
        "blue" => "#7aa2f7",
        "purple" => "#b784f2",
        "green" => "#5bd68a",
        _ => "#e8b54a",
    }
}

/// The accent as 0..1 rgb.
pub fn accent_rgb() -> (f64, f64, f64) {
    let h = accent().trim_start_matches('#');
    let v = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).map(f64::from).unwrap_or(200.0) / 255.0;
    (v(0), v(2), v(4))
}

/// Panel background (no see-through: overlay windows can't blend).
pub const BG: (f64, f64, f64) = (0.055, 0.063, 0.086);

const CSS: &str = r#"
window.bgt-obsidian { background-color: #0e1016; }
window.bgt-obsidian * { font-family: "Inter", "Cantarell", "Noto Sans", sans-serif; }

/* Session recap */
window.bgt-obsidian .bgt-recap { background-color: #0e1016; border: 1px solid #262a36; border-radius: 10px; padding: 10px 12px; }
window.bgt-obsidian .bgt-recap .head { color: #9097a6; letter-spacing: 1px; }
window.bgt-obsidian .bgt-recap .ratings { font-weight: 600; }
window.bgt-obsidian .bgt-recap .game { border-top: none; border-radius: 6px; }
window.bgt-obsidian .bgt-recap .game.hover { background-color: #1a1d27; }

/* Odds box */
window.bgt-obsidian.bgt-odds-window { background-color: #0e1016; }
window.bgt-obsidian .bgt-odds { background-color: #0e1016; border: 1px solid #262a36; border-radius: 10px; }
window.bgt-obsidian .bgt-odds .cell { border-right: 1px solid #1f2330; }
window.bgt-obsidian .bgt-odds .chips { border-top: 1px solid #1f2330; }
window.bgt-obsidian .bgt-odds .chip { border-right: 1px solid #1f2330; }
window.bgt-obsidian .bgt-odds .head { color: #9097a6; letter-spacing: 1px; }
window.bgt-obsidian .bgt-odds .head.win, window.bgt-obsidian .bgt-odds .good { color: #7be3a3; }
window.bgt-obsidian .bgt-odds .head.loss, window.bgt-obsidian .bgt-odds .bad { color: #ff9a9a; }

/* Counters */
window.bgt-obsidian.bgt-counter-window, window.bgt-obsidian.bgt-counter-window.pill { background-color: #0e1016; }
window.bgt-obsidian .bgt-counter, window.bgt-obsidian .bgt-counter.pill { background-color: #0e1016; border: 1px solid #262a36; border-radius: 7px; }
window.bgt-obsidian .bgt-counter.tally { border-color: #1f2330; }
window.bgt-obsidian .bgt-counter-value, window.bgt-obsidian .pill .bgt-counter-value { color: #f2f3f6; }
window.bgt-obsidian .tally .bgt-counter-value { color: #c9cdd6; }
window.bgt-obsidian .bgt-counter-label, window.bgt-obsidian .tally .bgt-counter-label { color: #9097a6; }

/* Minion list */
window.bgt-obsidian.bgt-mt-window, window.bgt-obsidian.bgt-mt-card-window { background-color: #0e1016; }
window.bgt-obsidian .bgt-mt { background-color: #0e1016; border: 1px solid #262a36; border-radius: 10px; }
window.bgt-obsidian .bgt-mt-card { background-color: #0e1016; border: 1px solid #262a36; border-radius: 10px; }
window.bgt-obsidian .bgt-mt-header { background-color: #0e1016; padding: 8px 8px 6px 8px; }
window.bgt-obsidian .bgt-mt-title { color: #9097a6; }
window.bgt-obsidian .bgt-mt-btn { color: #c9cdd6; background-color: #1a1d27; border-radius: 6px; padding: 2px 6px; }
window.bgt-obsidian .bgt-mt-btn:hover { background-color: #262a36; color: #ffffff; }
window.bgt-obsidian .bgt-mt-btn.active { background-color: @accent; color: #1a1206; }
window.bgt-obsidian .bgt-mt-btn.pinned { box-shadow: inset 0 0 0 1px @accent; }
window.bgt-obsidian .bgt-mt-tier.current { color: @accent; border-bottom: 2px solid @accent; }
window.bgt-obsidian .bgt-mt-tier.current.active { color: #1a1206; border-bottom-color: #f2f3f6; }
window.bgt-obsidian .bgt-mt-clear-pins { color: @accent; }
window.bgt-obsidian .bgt-mt-scroll { border-top: 1px solid #1f2330; background-color: #0e1016; }
window.bgt-obsidian .bgt-mt-scroll scrollbar { background-color: #0e1016; }
window.bgt-obsidian .bgt-mt-scroll scrollbar slider { background-color: #2c3140; border-radius: 4px; }
window.bgt-obsidian .bgt-mt-group { color: @accent; background-color: #12141b; }
window.bgt-obsidian .bgt-mt-row { border-bottom: 1px solid #161922; }
window.bgt-obsidian .bgt-mt-row:hover, window.bgt-obsidian .bgt-mt-comp:hover { background-color: #1a1d27; }
window.bgt-obsidian .bgt-mt-row.shop { background-color: #2a2414; }
window.bgt-obsidian .bgt-mt-row.pinned { border-left: 3px solid @accent; box-shadow: inset 0 0 0 1px @accent; }
window.bgt-obsidian .bgt-mt-row-tier { color: #1a1206; background-color: @accent; border-radius: 4px; }
window.bgt-obsidian .bgt-mt-name { color: #e8eaf0; }
window.bgt-obsidian .bgt-mt-stats, window.bgt-obsidian .bgt-mt-note { color: #9097a6; }
window.bgt-obsidian .bgt-mt-info { background-color: #0e1016; border-top: 1px solid #1f2330; color: #c9cdd6; }
window.bgt-obsidian .bgt-mt-comp { border-bottom: 1px solid #161922; }
window.bgt-obsidian .bgt-mt-comp-head { background-color: #12141b; }
window.bgt-obsidian .bgt-mt-back { color: @accent; }
window.bgt-obsidian .bgt-mt-tier.has-match { box-shadow: inset 0 -2px 0 0 @accent; }
window.bgt-obsidian .bgt-mt-btn.match { box-shadow: inset 0 0 0 1px @accent; color: #ffffff; }
window.bgt-obsidian .bgt-mt-btn.icon { padding: 2px 3px; }
window.bgt-obsidian .bgt-mt-btn.cell { padding: 2px 1px; }
window.bgt-obsidian .bgt-mt-row-tier.gift { background-color: #b784f2; }
window.bgt-obsidian .bgt-mt-row-tier.trinket { background-color: #8fa6c9; }
window.bgt-obsidian entry.bgt-mt-search { background-color: #1a1d27; color: #f2f3f6; border: 1px solid #2c3140; border-radius: 8px; padding: 3px 8px; min-height: 22px; caret-color: @accent; }
window.bgt-obsidian entry.bgt-mt-search:focus-within { border-color: @accent; }

/* Last-seen boards */
window.bgt-obsidian .opponent-board-popup.new-look { background-color: #0e1016; border: 1px solid #3a3424; border-radius: 12px; }
window.bgt-obsidian .opponent-board-popup.new-look.pinned { border-color: @accent; }
window.bgt-obsidian .new-look .opp-player { color: #c9cdd6; }
window.bgt-obsidian .new-look .opponent-turn { color: #9097a6; }
window.bgt-obsidian .new-look .opp-hp.opponent-turn { color: #ff9a9a; }

/* Portraits, badges, lobby */
window.bgt-obsidian.bgt-pmmr-window, window.bgt-obsidian.bgt-ptribe-window { background-color: #0e1016; }
window.bgt-obsidian .bgt-pmmr { background-color: #0e1016; }
window.bgt-obsidian .bgt-pmmr-rating { color: @accent; }
window.bgt-obsidian .mmr-badge { background-color: #0e1016; border: 1px solid #262a36; border-radius: 8px; }
window.bgt-obsidian .mmr-lobby { background-color: #0e1016; border: 1px solid #262a36; border-radius: 10px; }

/* Control bar (loose panels) */
window.bgt-obsidian .control-bar-container { background-color: #0e1016; border: 1px solid #262a36; border-radius: 10px; padding: 4px; }
window.bgt-obsidian .control-bar-button { background-color: transparent; color: #8a90a0; border-radius: 7px; padding: 4px 9px; }
window.bgt-obsidian .control-bar-button.active { background-color: #1f2330; color: #f2f3f6; }
window.bgt-obsidian .control-bar-turn { color: #f2f3f6; font-weight: 600; }

/* The column (new look) */
.bgt-col { background-color: #0e1016; border: 1px solid #262a36; border-radius: 12px; }
.bgt-col .sec { padding: 9px 12px; border-top: 1px solid #1b1e28; }
.bgt-col .lbl { font-size: 7.5pt; font-weight: 700; letter-spacing: 1px; color: #9097a6; }
.bgt-col .turn { font-size: 13pt; font-weight: 600; color: #f2f3f6; }
.bgt-col .ib { padding: 3px 7px; border-radius: 7px; color: #c9cdd6; font-size: 11pt; }
.bgt-col .ib:hover { background-color: #1a1d27; }
.bgt-col .ib.open { background-color: #2a2414; color: @accent; }
.bgt-col .ib.ready { color: #7be3a3; }
.bgt-col .tag-in { font-size: 7.5pt; font-weight: 800; color: #7be3a3; min-width: 26px; }
.bgt-col .tag-out { font-size: 7.5pt; font-weight: 800; color: #ff9a9a; min-width: 26px; }
.bgt-col .tribe { font-size: 8.5pt; font-weight: 600; padding: 2px 6px; border-radius: 6px; background-color: #161922; }
.bgt-col .tribe.out { opacity: 0.45; }
.bgt-col .deity { background-color: #1c1430; border: 1px solid #4a3470; border-radius: 9px; padding: 6px 8px; }
.bgt-col .deity-name { font-size: 9.5pt; font-weight: 600; color: #f2f3f6; }
.bgt-col .deity-text { font-size: 8pt; color: #c9b8e8; }
.bgt-col .anomaly-name { font-size: 9.5pt; font-weight: 600; color: #f2f3f6; }
.bgt-col .anomaly-text { font-size: 8pt; color: #a3a9b7; }
.bgt-col .rating { font-size: 15pt; font-weight: 600; color: #f2f3f6; }
.bgt-col .rank { font-size: 8pt; color: #9097a6; }
.bgt-col .delta { font-size: 8pt; font-weight: 700; padding: 1px 7px; border-radius: 9px; }
.bgt-col .delta.up { color: #5bd68a; background-color: #12271c; }
.bgt-col .delta.down { color: #ff7a7a; background-color: #2c1618; }
.bgt-col .summary { font-size: 7.5pt; color: #9097a6; }
.bgt-col .place { font-size: 8.5pt; font-weight: 700; padding: 2px 0; border-radius: 5px; color: #9097a6; background-color: #13151c; }
.bgt-col .place.first { color: #1a1206; background-color: @accent; }
.bgt-col .place.top4 { color: #dde1e8; background-color: #22252f; }
.bgt-col .place.hover { box-shadow: inset 0 0 0 1px @accent; }
.bgt-col .game-row { padding: 2px 4px; border-radius: 7px; }
.bgt-col .game-row.hover { background-color: #1a1d27; }
.bgt-col .game-hero { font-size: 8.5pt; color: #dde1e8; }
.bgt-col .game-delta { font-size: 8.5pt; font-weight: 700; color: #9097a6; }
.bgt-col .game-delta.up { color: #5bd68a; }
.bgt-col .game-delta.down { color: #ff7a7a; }
.bgt-col .menu-item { padding: 6px 10px; border-radius: 7px; font-size: 9.5pt; color: #e8eaf0; }
.bgt-col .menu-item:hover { background-color: #1a1d27; }
.bgt-col .menu-item.main { color: @accent; font-weight: 600; }
.bgt-col .menu-hint { font-size: 8pt; color: #7d8290; }
.bgt-col .menu-sep { min-height: 1px; background-color: #1b1e28; margin: 3px 6px; }
.bgt-col .menu-sub { padding: 4px 10px 4px 22px; font-size: 9pt; color: #c9cdd6; border-radius: 7px; }
.bgt-col .menu-sub:hover { background-color: #1a1d27; }
.bgt-col .menu-sub.on { color: @accent; }
"#;

thread_local! {
    static PROVIDER: RefCell<Option<(gtk4::CssProvider, String)>> = const { RefCell::new(None) };
    static ACTIONS: RefCell<HashMap<&'static str, Vec<Rc<dyn Fn()>>>> = RefCell::new(HashMap::new());
}

/// Loads (or reloads, for a new accent) the Obsidian style sheet.
fn ensure_css() {
    let Some(display) = gdk::Display::default() else { return };
    let (ta, ba) = (tag_opacity(), badge_opacity());
    let accent = format!("{}|{ta}|{ba}", accent());
    PROVIDER.with(|p| {
        let mut p = p.borrow_mut();
        if p.as_ref().is_some_and(|(_, a)| *a == accent) {
            return;
        }
        // See-through backgrounds by the portraits (a compositing desktop
        // blends them; the badges at 0 are cut to their drawing instead).
        let extra = format!(
            "window.bgt-obsidian.bgt-pmmr-window {{ background-color: {}; }}\n\
             window.bgt-obsidian .bgt-pmmr {{ background-color: rgba(14, 16, 22, {ta}); }}\n\
             window.bgt-obsidian.bgt-ptribe-window {{ background-color: {}; }}\n",
            if ta < 1.0 { "transparent" } else { "#0e1016" },
            if ba < 1.0 { "transparent" } else { "#0e1016" },
        );
        let css = format!("@define-color accent {};\n{CSS}\n{extra}", self::accent());
        let provider = p.take().map(|(pr, _)| pr).unwrap_or_else(|| {
            let pr = gtk4::CssProvider::new();
            gtk4::style_context_add_provider_for_display(&display, &pr, gtk4::STYLE_PROVIDER_PRIORITY_USER);
            pr
        });
        provider.load_from_string(&css);
        *p = Some((provider, accent.clone()));
    });
}

/// Corner radius for a window in the new look; None leaves it alone.
fn radius_for(w: &gtk4::Window) -> Option<f64> {
    if w.has_css_class("bgt-halo") || w.has_css_class("bgt-halo-bar") || w.has_css_class("bgt-no-look") {
        return None;
    }
    Some(if w.has_css_class("bgt-counter-window") {
        if w.has_css_class("pill") { 20.0 } else { 7.0 }
    } else if w.has_css_class("bgt-pmmr-window") || w.has_css_class("bgt-ptribe-window") {
        6.0
    } else if w.has_css_class("opponent-board-popup-window") {
        12.0
    } else {
        10.0
    })
}

/// Puts the current look on one window.
pub fn style(w: &gtk4::Window) {
    let Some(r) = radius_for(w) else { return };
    if obsidian() {
        ensure_css();
        w.add_css_class("bgt-obsidian");
        crate::ui::layer::set_auto_round(w, Some(r));
    } else {
        w.remove_css_class("bgt-obsidian");
        crate::ui::layer::set_auto_round(w, None);
    }
}

/// A new overlay window: style it once its panel has set its classes.
pub fn on_new_window(w: &gtk4::Window) {
    let weak = w.downgrade();
    glib::idle_add_local_once(move || {
        if let Some(w) = weak.upgrade() {
            style(&w);
        }
    });
}

/// The look or accent changed: restyle every overlay window.
pub fn apply() {
    if obsidian() {
        ensure_css();
    }
    for w in crate::ui::layer::all_windows() {
        style(&w);
    }
    run("look_changed");
}

/// Sets the look and applies it.
pub fn set_look(obsidian_on: bool) {
    ul::set_choice(key::LOOK, if obsidian_on { "obsidian" } else { "classic" });
    apply();
}

// --- Menu actions (registered by whoever owns the thing) -------------------

/// Registers what a menu entry does (several may listen to one name).
pub fn register(name: &'static str, f: impl Fn() + 'static) {
    ACTIONS.with(|a| {
        a.borrow_mut().entry(name).or_default().push(Rc::new(f));
    });
}

/// Runs a registered action; false when nothing is registered for it.
pub fn run(name: &str) -> bool {
    let fs = ACTIONS.with(|a| a.borrow().get(name).cloned().unwrap_or_default());
    for f in &fs {
        f();
    }
    !fs.is_empty()
}

#[cfg(test)]
mod tests {
    #[test]
    fn css_parses_shape() {
        // Every rule closes.
        let opens = super::CSS.matches('{').count();
        let closes = super::CSS.matches('}').count();
        assert_eq!(opens, closes);
    }
}
