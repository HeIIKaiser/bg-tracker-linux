//! Which Timewarped cards show up in your games, and when they last did.
//!
//! The card list has every Timewarped card ever made, many of them long
//! out of the pool; the game's log only shows the ones in play. Kept in
//! `~/bglnx-tracker/timewarp-seen.json` (card id → last day seen).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use chrono::NaiveDate;

/// How recent "seen lately" is.
pub const RECENT_DAYS: i64 = 30;

static SEEN: Mutex<Option<HashMap<String, NaiveDate>>> = Mutex::new(None);

fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("bglnx-tracker").join("timewarp-seen.json"))
}

fn with<R>(f: impl FnOnce(&mut HashMap<String, NaiveDate>) -> R) -> Option<R> {
    let mut g = SEEN.lock().ok()?;
    let map = g.get_or_insert_with(|| {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    });
    Some(f(map))
}

/// The normal card for a golden one ("…_G").
pub fn base_id(card_id: &str) -> &str {
    card_id.strip_suffix("_G").unwrap_or(card_id)
}

/// Notes Timewarped cards seen on `day` (ids already checked to be
/// Timewarped). Saves when something changed.
pub fn note<'a>(ids: impl IntoIterator<Item = &'a str>, day: NaiveDate) {
    let json = with(|m| {
        let mut changed = false;
        for id in ids {
            let id = base_id(id);
            if m.get(id).is_none_or(|d| *d < day) {
                m.insert(id.to_string(), day);
                changed = true;
            }
        }
        changed.then(|| serde_json::to_string_pretty(m).ok()).flatten()
    })
    .flatten();
    if let (Some(json), Some(p)) = (json, path()) {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, json);
    }
}

/// Cards seen in the last `RECENT_DAYS` days (normal ids).
pub fn recent() -> HashSet<String> {
    let since = chrono::Local::now().date_naive() - chrono::Duration::days(RECENT_DAYS);
    with(|m| m.iter().filter(|(_, d)| **d >= since).map(|(id, _)| id.clone()).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_ids_count_as_the_normal_card() {
        assert_eq!(base_id("BG34_Giant_204_G"), "BG34_Giant_204");
        assert_eq!(base_id("BG34_Giant_204"), "BG34_Giant_204");
    }
}
