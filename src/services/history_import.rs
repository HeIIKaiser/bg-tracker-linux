//! Imports games from old Power.log files into the match history, so it
//! isn't empty on day one. Each `Hearthstone_*` log folder is read once
//! (the newest one, which the game may still be writing, is left for the
//! live tracker); the folders done are listed in
//! `~/bglnx-tracker/history-imported.txt`. Games already in the history
//! (recorded live) are skipped.

use std::collections::HashSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use chrono::{Duration, NaiveDateTime, TimeZone};
use tracing::{info, warn};

use crate::controller::{GameController, StateChange};
use crate::core::game_tag::GameTag;
use crate::services::game_history::{self, PastGame};
use crate::services::game_recap::Tracker;
use crate::services::log_parser::LogParser;
use crate::services::log_watcher::LogWatcher;

/// An import is running.
pub static RUNNING: AtomicBool = AtomicBool::new(false);
/// Games found by the last (or running) import.
pub static FOUND: AtomicUsize = AtomicUsize::new(0);

fn done_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("bglnx-tracker").join("history-imported.txt"))
}

fn done_folders() -> HashSet<String> {
    done_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

fn mark_done(name: &str) {
    let Some(p) = done_file() else { return };
    let mut all = done_folders();
    all.insert(name.to_string());
    let mut v: Vec<_> = all.into_iter().collect();
    v.sort();
    let _ = std::fs::write(p, v.join("\n"));
}

/// The game's `Logs` folder holding the `Hearthstone_*` session folders.
pub fn logs_root() -> Option<PathBuf> {
    let p = LogWatcher::default_log_path();
    let session = p.parent()?;
    if session.file_name()?.to_str()?.starts_with("Hearthstone_") {
        session.parent().map(Path::to_path_buf)
    } else {
        Some(session.to_path_buf())
    }
}

/// `Hearthstone_2026_12_16_01_39_28` -> that time.
fn folder_start(name: &str) -> Option<NaiveDateTime> {
    let rest = name.strip_prefix("Hearthstone_")?;
    NaiveDateTime::parse_from_str(rest, "%Y_%m_%d_%H_%M_%S").ok()
}

/// Session folders with a Power.log, oldest first.
fn session_folders(root: &Path) -> Vec<(String, PathBuf, NaiveDateTime)> {
    let mut v: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let start = folder_start(&name)?;
            let log = e.path().join("Power.log");
            log.is_file().then_some((name, log, start))
        })
        .collect();
    v.sort_by_key(|(_, _, t)| *t);
    v
}

/// "D 02:34:47.7921308 ..." -> 02:34:47.
fn line_time(line: &str) -> Option<chrono::NaiveTime> {
    let t = line.get(2..10)?;
    chrono::NaiveTime::parse_from_str(t, "%H:%M:%S").ok()
}

/// Reads every finished Battlegrounds game in one Power.log.
pub fn games_in_log(path: &Path, start: NaiveDateTime) -> Vec<PastGame> {
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    let mut parser = LogParser::new();
    // Not catch-up mode: game ends are only reported outside it.
    let mut controller = GameController::new(false);
    let mut tracker = Tracker::new();
    let mut games = Vec::new();
    let mut day = start.date();
    let mut last_time = start.time();
    let mut now = start;
    let no_names: Option<&fn(&str) -> Option<String>> = None;
    for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
        if let Some(t) = line_time(&line) {
            // Past midnight.
            if t < last_time && (last_time - t) > Duration::hours(12) {
                day = day.succ_opt().unwrap_or(day);
            }
            last_time = t;
            now = day.and_time(t);
        }
        let Some(event) = parser.parse_line(&line) else { continue };
        let changes = controller.process_event(event, no_names);
        tracker.observe(controller.state());
        for c in changes {
            match c {
                StateChange::GameStarted => tracker = Tracker::new(),
                StateChange::GameEnded { placement, hero_card_id, .. } => {
                    let state = controller.state();
                    if !state.is_battlegrounds() {
                        continue;
                    }
                    let done = std::mem::take(&mut tracker);
                    let (turn, board) = done.last_board();
                    let hero = hero_card_id.or_else(|| done.hero().map(str::to_string)).unwrap_or_default();
                    if hero.is_empty() || turn == 0 {
                        continue;
                    }
                    let duos = state
                        .entities()
                        .iter()
                        .any(|e| e.get_tag(GameTag::Unknown("BACON_DUO_TEAMMATE_PLAYER_ID".into())).is_some_and(|v| v > 0));
                    let ended = chrono::Local
                        .from_local_datetime(&now)
                        .earliest()
                        .map(|t| t.to_rfc3339())
                        .unwrap_or_default();
                    games.push(PastGame {
                        ended,
                        hero_card_id: hero,
                        place: placement.or(done.place()),
                        turn,
                        duos,
                        board,
                        rating_change: None,
                        rating: None,
                        recap: Some(done.into_recap()),
                        imported: true,
                    });
                }
                _ => {}
            }
        }
    }
    games
}

/// Same game already in the history (recorded live): same hero and place,
/// ended within 20 minutes.
fn already_kept(g: &PastGame, kept: &[PastGame]) -> bool {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(&g.ended) else { return false };
    kept.iter().any(|k| {
        k.hero_card_id == g.hero_card_id
            && k.place == g.place
            && chrono::DateTime::parse_from_rfc3339(&k.ended)
                .is_ok_and(|kt| (kt - t).num_minutes().abs() <= 20)
    })
}

/// Imports the folders not done yet (all but the newest). Returns the
/// number of games added. `again` reads every folder again.
pub fn import(again: bool) -> usize {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return 0;
    }
    FOUND.store(0, Ordering::Relaxed);
    let added = (|| {
        let root = logs_root()?;
        let folders = session_folders(&root);
        let done = if again { HashSet::new() } else { done_folders() };
        let newest = folders.last().map(|(n, _, _)| n.clone());
        let mut added = 0;
        for (name, log, start) in &folders {
            if done.contains(name) || Some(name) == newest.as_ref() {
                continue;
            }
            let games = games_in_log(log, *start);
            let kept = game_history::all();
            let fresh: Vec<PastGame> = games.into_iter().filter(|g| !already_kept(g, &kept)).collect();
            info!("History import: {} -> {} games", name, fresh.len());
            added += fresh.len();
            FOUND.fetch_add(fresh.len(), Ordering::Relaxed);
            if !fresh.is_empty() {
                game_history::store(fresh);
            }
            mark_done(name);
        }
        Some(added)
    })()
    .unwrap_or_else(|| {
        warn!("History import: no Hearthstone log folder found");
        0
    });
    RUNNING.store(false, Ordering::SeqCst);
    added
}

/// Timewarped cards in one Power.log (normal ids).
pub fn timewarp_in_log(path: &Path) -> HashSet<String> {
    let mut found = HashSet::new();
    let Some(pool) = crate::services::minion_pool::pool() else { return found };
    let Ok(file) = std::fs::File::open(path) else { return found };
    for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
        let Some(i) = line.find("CardID=") else { continue };
        let id: String = line[i + 7..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        if id.starts_with("BG")
            && pool.special(&id).is_some_and(|s| s.kind == crate::services::minion_pool::SpecialKind::Timewarped)
        {
            found.insert(crate::services::timewarp_seen::base_id(&id).to_string());
        }
    }
    found
}

/// Notes the Timewarped cards in older logs not read yet for them.
fn scan_timewarp() {
    let Some(root) = logs_root() else { return };
    let list = root_file("timewarp-scanned.txt");
    let done: HashSet<String> = list
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default();
    let folders = session_folders(&root);
    let newest = folders.last().map(|(n, _, _)| n.clone());
    for (name, log, start) in &folders {
        if done.contains(name) || Some(name) == newest.as_ref() {
            continue;
        }
        let ids = timewarp_in_log(log);
        crate::services::timewarp_seen::note(ids.iter().map(String::as_str), start.date());
        info!("Timewarped cards in {name}: {}", ids.len());
        if let Some(p) = &list {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{name}");
            }
        }
    }
}

/// A file in ~/bglnx-tracker.
fn root_file(name: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join("bglnx-tracker");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join(name))
}

/// Imports in the background (once per folder; quietly).
pub fn start() {
    let _ = std::thread::Builder::new()
        .name("history-import".into())
        .spawn(|| {
            // Let the tracker settle in first.
            std::thread::sleep(std::time::Duration::from_secs(20));
            let n = import(false);
            info!("History import: {n} games added");
            // The card list may still be loading.
            for _ in 0..60 {
                if crate::services::minion_pool::pool().is_some() {
                    scan_timewarp();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_give_their_start() {
        let t = folder_start("Hearthstone_2026_12_16_01_39_28").unwrap();
        assert_eq!(t.to_string(), "2026-12-16 01:39:28");
        assert!(folder_start("Logs").is_none());
    }

    #[test]
    fn time_of_a_log_line() {
        let t = line_time("D 02:34:47.7921308 GameState.DebugPrintPower() - x").unwrap();
        assert_eq!(t.to_string(), "02:34:47");
    }

    /// DEBUG_LOG=<Power.log> prints what the import makes of it.
    #[test]
    #[ignore]
    fn debug_import_log() {
        let path = std::env::var("DEBUG_LOG").expect("DEBUG_LOG");
        let start = chrono::Local::now().naive_local();
        for g in games_in_log(Path::new(&path), start) {
            let r = g.recap.clone().unwrap_or_default();
            println!(
                "{} place {:?} turn {} board {} | dealt {} taken {} best {:?} | tiers {:?} triples {:?} anomaly {:?}",
                g.hero_card_id,
                g.place,
                g.turn,
                g.board.len(),
                r.dealt(),
                r.taken(),
                r.best_fight().map(|f| (f.turn, f.dealt)),
                r.tiers,
                r.triples,
                r.anomaly
            );
            println!("   fights {:?}", r.fights.iter().map(|f| (f.turn, f.dealt, f.taken)).collect::<Vec<_>>());
        }
    }
}
