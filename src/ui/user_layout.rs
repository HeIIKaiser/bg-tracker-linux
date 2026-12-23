//! User layout: where you dragged each panel, and the UI size.
//!
//! Saved to `~/bglnx-tracker/layout.json`. Offsets are per panel (keyed by
//! the panel's layer namespace, e.g. `battlegrounds-tracker-counters`) and
//! stored in 1080p units, so a panel moved on a 4K game stays in the same
//! spot relative to the game at any resolution.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserLayout {
    /// UI size: `None` = automatic (2x on 2160p+ monitors), else 1 or 2.
    #[serde(default)]
    pub ui_scale: Option<i32>,
    /// Per-panel offset (dx, dy) in 1080p units.
    #[serde(default)]
    pub offsets: HashMap<String, (f64, f64)>,
    /// The minion list bar is switched off.
    #[serde(default)]
    pub hide_minions: bool,
    /// Opponents' ratings are switched off.
    #[serde(default)]
    pub hide_ratings: bool,
    /// Per-panel size factor (1.0 = normal), keyed like `offsets`.
    #[serde(default)]
    pub zoom: HashMap<String, f64>,
    /// How tribes are drawn next to the portraits and in the lobby row.
    #[serde(default)]
    pub tribe_icons: TribeIcons,
    /// Counters switched off for good (by name).
    #[serde(default)]
    pub hidden_counters: Vec<String>,
    /// Other settings from the settings window, by key ("on"/"off" or a
    /// choice like "pills"). Missing keys use the default.
    #[serde(default)]
    pub options: HashMap<String, String>,
}

/// Tribe icon style (a setting), or off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TribeIcons {
    /// A minion of the tribe, in a round frame (like Firestone).
    #[default]
    Art,
    /// Coloured badge with a short name ("Pir").
    Letters,
    /// Our own simple symbols (paw, gear, skull...).
    Symbols,
    /// Tribes and tiers next to the portraits are switched off.
    Off,
}

impl TribeIcons {
    /// The next style when the button is clicked.
    pub fn next(self) -> Self {
        match self {
            Self::Art => Self::Letters,
            Self::Letters => Self::Symbols,
            Self::Symbols => Self::Off,
            Self::Off => Self::Art,
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Self::Art => "card art",
            Self::Letters => "letters",
            Self::Symbols => "symbols",
            Self::Off => "off",
        }
    }
}

fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join("bglnx-tracker");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("layout.json"))
}

static LAYOUT: Mutex<Option<UserLayout>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut UserLayout) -> R) -> R {
    let mut g = LAYOUT.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let loaded = path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        *g = Some(loaded);
    }
    f(g.as_mut().expect("loaded above"))
}

/// Bumped on every saved change, so panels can redraw when a setting moves.
pub static REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Current settings revision.
pub fn rev() -> u64 {
    REV.load(std::sync::atomic::Ordering::Relaxed)
}

/// Writes the layout to disk.
pub fn save() {
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let json = with(|l| serde_json::to_string_pretty(l));
    match (path(), json) {
        (Some(p), Ok(j)) => {
            if let Err(e) = std::fs::write(&p, j) {
                warn!("Layout: could not save {}: {}", p.display(), e);
            }
        }
        _ => warn!("Layout: could not save"),
    }
}

/// All settings as JSON (export, presets).
pub fn export_json() -> String {
    with(|l| serde_json::to_string_pretty(l)).unwrap_or_default()
}

/// Replaces all settings with `json` (import, presets) and saves them.
pub fn import_json(json: &str) -> Result<(), String> {
    let l: UserLayout = serde_json::from_str(json).map_err(|e| format!("not a settings file ({e})"))?;
    with(|cur| *cur = l);
    save();
    Ok(())
}

fn presets_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join("bglnx-tracker").join("presets");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Saved presets by name.
pub fn presets() -> Vec<String> {
    let mut v: Vec<String> = presets_dir()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".json").map(str::to_string))
        .collect();
    v.sort();
    v
}

/// Saves the current settings as a preset.
pub fn save_preset(name: &str) -> Result<(), String> {
    let clean: String = name.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).collect();
    let clean = clean.trim();
    if clean.is_empty() {
        return Err("Give the preset a name.".into());
    }
    let p = presets_dir().ok_or("no home folder")?.join(format!("{clean}.json"));
    std::fs::write(p, export_json()).map_err(|e| e.to_string())
}

/// Loads a preset over the current settings.
pub fn load_preset(name: &str) -> Result<(), String> {
    let p = presets_dir().ok_or("no home folder")?.join(format!("{name}.json"));
    let json = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
    import_json(&json)
}

/// Deletes a preset.
pub fn delete_preset(name: &str) {
    if let Some(d) = presets_dir() {
        let _ = std::fs::remove_file(d.join(format!("{name}.json")));
    }
}

/// A panel's offset in 1080p units.
pub fn offset(name: &str) -> (f64, f64) {
    with(|l| l.offsets.get(name).copied().unwrap_or((0.0, 0.0)))
}

/// Sets a panel's offset (not saved until [`save`]).
pub fn set_offset(name: &str, dx: f64, dy: f64) {
    with(|l| {
        l.offsets.insert(name.to_string(), (dx, dy));
    });
}

/// A panel's size factor (1.0 = normal).
pub fn zoom(name: &str) -> f64 {
    with(|l| l.zoom.get(name).copied().unwrap_or(1.0))
}

/// Sets a panel's size factor (not saved until [`save`]).
pub fn set_zoom(name: &str, z: f64) {
    with(|l| {
        if (z - 1.0).abs() < 0.01 {
            l.zoom.remove(name);
        } else {
            l.zoom.insert(name.to_string(), z);
        }
    });
}

/// Puts one panel back to where it started, at its normal size.
pub fn reset_one(name: &str) {
    with(|l| {
        l.offsets.remove(name);
        l.zoom.remove(name);
    });
    save();
    info!("Layout: {name} reset");
}

/// Forgets all moved positions and panel sizes.
pub fn reset_offsets() {
    with(|l| {
        l.offsets.clear();
        l.zoom.clear();
    });
    save();
    info!("Layout: panel positions reset");
}

/// The stored UI size choice (`None` = automatic).
pub fn ui_scale_choice() -> Option<i32> {
    with(|l| l.ui_scale)
}

/// Stores the UI size choice and saves.
pub fn set_ui_scale_choice(scale: Option<i32>) {
    with(|l| l.ui_scale = scale);
    save();
}

/// Whether the minion list bar is switched off.
pub fn minions_hidden() -> bool {
    with(|l| l.hide_minions)
}

/// Switches the minion list bar on or off (saved).
pub fn set_minions_hidden(hidden: bool) {
    with(|l| l.hide_minions = hidden);
    save();
}

/// Whether opponents' ratings are switched off.
pub fn ratings_hidden() -> bool {
    with(|l| l.hide_ratings)
}

/// Switches opponents' ratings off or on (saved).
pub fn set_ratings_hidden(hidden: bool) {
    with(|l| l.hide_ratings = hidden);
    save();
}

/// The tribe icon style.
pub fn tribe_icons() -> TribeIcons {
    with(|l| l.tribe_icons)
}

/// Sets the tribe icon style (saved).
pub fn set_tribe_icons(style: TribeIcons) {
    with(|l| l.tribe_icons = style);
    save();
}

/// Whether a counter is switched off for good.
pub fn counter_hidden(name: &str) -> bool {
    with(|l| l.hidden_counters.iter().any(|n| n == name))
}

/// Switches a counter off for good, or back on (saved).
pub fn set_counter_hidden(name: &str, hidden: bool) {
    with(|l| {
        l.hidden_counters.retain(|n| n != name);
        if hidden {
            l.hidden_counters.push(name.to_string());
        }
    });
    save();
}

// --- Settings window options --------------------------------------------

/// Option keys (see the settings window).
pub mod opt {
    /// Tier and main tribe next to the portraits.
    pub const PORTRAIT_TRIBES: &str = "portrait_tribes";
    pub const LAST_OPPONENT: &str = "last_opponent";
    /// The lobby's tribes in a row at the top-left.
    pub const LOBBY_TRIBES: &str = "lobby_tribes";
    pub const COUNTERS: &str = "counters";
    /// "tiles" or "pills".
    pub const COUNTER_LOOK: &str = "counter_look";
    /// Names under the numbers (pills).
    pub const COUNTER_NAMES: &str = "counter_names";
    pub const BOARD_POPUP: &str = "board_popup";
    /// "new" or "classic".
    pub const BOARD_LOOK: &str = "board_look";
    pub const SESSION: &str = "session";
    pub const ODDS: &str = "odds";
    /// "new" (box at the top) or "classic" (panel bottom right).
    pub const ODDS_LOOK: &str = "odds_look";
    /// The new odds box folded to one line.
    pub const ODDS_FOLDED: &str = "odds_folded";
    pub const AUTO_UPDATE: &str = "auto_update";
    /// Rings around pinned cards in Bob's shop (test feature, off by default).
    pub const HALOS: &str = "halos";
    /// Last game's warband for Timewarped (Master) Thief.
    pub const WARBANDS: &str = "warbands";
    /// "new" (recap of last games, left) or "classic" (today's summary).
    pub const SESSION_LOOK: &str = "session_look";
}

/// An on/off option.
pub fn on(key: &str, default: bool) -> bool {
    with(|l| match l.options.get(key).map(String::as_str) {
        Some("on") => true,
        Some("off") => false,
        _ => default,
    })
}

/// Sets an on/off option (saved).
pub fn set_on(key: &str, value: bool) {
    with(|l| l.options.insert(key.to_string(), if value { "on" } else { "off" }.to_string()));
    save();
}

/// A choice option, e.g. "pills".
pub fn choice(key: &str, default: &str) -> String {
    with(|l| l.options.get(key).cloned().unwrap_or_else(|| default.to_string()))
}

/// Sets a choice option (saved).
pub fn set_choice(key: &str, value: &str) {
    with(|l| l.options.insert(key.to_string(), value.to_string()));
    save();
}

// --- Counters switched off for the current game only (not saved) ----------

static OFF_THIS_GAME: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether a counter is switched off for this game.
pub fn counter_off_this_game(name: &str) -> bool {
    OFF_THIS_GAME.lock().map(|v| v.iter().any(|n| n == name)).unwrap_or(false)
}

/// Switches a counter off (or back on) for this game.
pub fn set_counter_off_this_game(name: &str, off: bool) {
    if let Ok(mut v) = OFF_THIS_GAME.lock() {
        v.retain(|n| n != name);
        if off {
            v.push(name.to_string());
        }
    }
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// A new game: everything switched off for the last one comes back.
pub fn new_game() {
    if let Ok(mut v) = OFF_THIS_GAME.lock()
        && !v.is_empty()
    {
        v.clear();
        REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// How a counter shows: 0 = on, 1 = off this game, 2 = off for good.
pub fn counter_state(name: &str) -> u8 {
    if counter_hidden(name) {
        2
    } else if counter_off_this_game(name) {
        1
    } else {
        0
    }
}

/// Sets how a counter shows (see [`counter_state`]).
pub fn set_counter_state(name: &str, state: u8) {
    set_counter_off_this_game(name, state == 1);
    set_counter_hidden(name, state == 2);
}

// --- Counters with their own place ------------------------------------------

/// Whether a counter sits on its own instead of in the counters block.
pub fn counter_own_place(name: &str) -> bool {
    on(&format!("counter_own:{name}"), false)
}

/// Where a counter with its own place starts (1080p units), before any drag.
pub fn counter_home(name: &str) -> Option<(f64, f64)> {
    let v = choice(&format!("counter_home:{name}"), "");
    let (x, y) = v.split_once(',')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// Gives a counter its own place starting at `home`, or puts it back in
/// the block.
pub fn set_counter_own_place(name: &str, own: bool, home: Option<(f64, f64)>) {
    with(|l| {
        l.options.insert(format!("counter_own:{name}"), if own { "on" } else { "off" }.to_string());
        if let Some((x, y)) = home {
            l.options.insert(format!("counter_home:{name}"), format!("{x:.1},{y:.1}"));
        }
    });
    save();
}

/// The layout name of a counter with its own place.
pub fn counter_layout_name(name: &str) -> String {
    let slug: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    format!("battlegrounds-tracker-counter-{slug}")
}

// --- Pinned cards and tribes (rings in the shop) ---------------------------

fn id_list(key: &str) -> Vec<String> {
    choice(key, "").split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn toggle_in(key: &str, item: &str) {
    let mut v = id_list(key);
    if let Some(i) = v.iter().position(|x| x == item) {
        v.remove(i);
    } else {
        v.push(item.to_string());
    }
    set_choice(key, &v.join(","));
}

/// Pinned pool cards (dbf ids).
pub fn pinned_cards() -> Vec<i32> {
    id_list("pins").iter().filter_map(|s| s.parse().ok()).collect()
}

/// Pins or unpins a card.
pub fn toggle_pin_card(dbf_id: i32) {
    toggle_in("pins", &dbf_id.to_string());
}

/// Sets the pinned cards (e.g. a comp's).
pub fn set_pinned_cards(ids: &[i32]) {
    set_choice("pins", &ids.iter().map(i32::to_string).collect::<Vec<_>>().join(","));
}

/// Pinned tribes, by name ("Pirate").
pub fn pinned_tribes() -> Vec<String> {
    id_list("pin_tribes")
}

/// Pins or unpins a tribe.
pub fn toggle_pin_tribe(name: &str) {
    toggle_in("pin_tribes", name);
}

/// Pinned minion keywords, by their stable display name.
pub fn pinned_keywords() -> Vec<String> {
    id_list("pin_keywords")
}

pub fn toggle_pin_keyword(name: &str) {
    toggle_in("pin_keywords", name);
}

/// Pinned tavern tiers.
pub fn pinned_tiers() -> Vec<i32> {
    id_list("pin_tiers").iter().filter_map(|s| s.parse().ok()).collect()
}

pub fn toggle_pin_tier(tier: i32) {
    toggle_in("pin_tiers", &tier.to_string());
}

pub fn pin_count() -> usize {
    pinned_cards().len() + pinned_tribes().len() + pinned_keywords().len() + pinned_tiers().len()
}

/// Unpins everything.
pub fn clear_pins() {
    set_choice("pins", "");
    set_choice("pin_tribes", "");
    set_choice("pin_keywords", "");
    set_choice("pin_tiers", "");
}
