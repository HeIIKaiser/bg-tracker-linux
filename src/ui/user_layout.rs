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

/// Writes the layout to disk.
pub fn save() {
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

/// Forgets all moved positions.
pub fn reset_offsets() {
    with(|l| l.offsets.clear());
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
