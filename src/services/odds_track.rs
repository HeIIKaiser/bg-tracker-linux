//! Checks the combat odds against how fights really end, the way HDT keeps
//! an eye on its own: every fight's prediction and real result go to
//! `~/bglnx-tracker/odds-history.jsonl`, the log keeps a running score, and
//! a result the odds called (nearly) impossible is logged as a warning —
//! that's how the next input bug shows up.
//!
//! The game logs the whole fight before it plays out, so the real result is
//! usually known before the simulation finishes; the two are paired by turn
//! whichever comes first.

use std::collections::HashMap;
use std::io::Write as _;
use std::sync::Mutex;

use tracing::{info, warn};

/// How a fight ended for you.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Won,
    Tied,
    Lost,
}

impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Outcome::Won => "won",
            Outcome::Tied => "tied",
            Outcome::Lost => "lost",
        }
    }
}

/// Win / tie / loss in percent.
type Prediction = (f64, f64, f64);

#[derive(Default)]
struct Track {
    predictions: HashMap<i32, Prediction>,
    outcomes: HashMap<i32, Outcome>,
    /// Sum of squared win-probability errors, and how many fights.
    brier_sum: f64,
    fights: u32,
    /// Results the odds gave under 1%.
    surprises: u32,
}

static TRACK: Mutex<Option<Track>> = Mutex::new(None);

/// A new game: forget the turns of the last one (the score carries on).
pub fn new_game() {
    if let Ok(mut t) = TRACK.lock() {
        let t = t.get_or_insert_with(Track::default);
        t.predictions.clear();
        t.outcomes.clear();
    }
}

/// The odds shown for this turn's fight (the latest one wins: a re-run
/// with a revealed secret replaces the first).
pub fn set_prediction(turn: i32, win: f64, tie: f64, loss: f64) {
    with(|t| {
        t.predictions.insert(turn, (win, tie, loss));
        settle(t, turn);
    });
}

/// How this turn's fight ended.
pub fn set_outcome(turn: i32, outcome: Outcome) {
    with(|t| {
        t.outcomes.insert(turn, outcome);
        settle(t, turn);
    });
}

fn with(f: impl FnOnce(&mut Track)) {
    if let Ok(mut t) = TRACK.lock() {
        f(t.get_or_insert_with(Track::default));
    }
}

fn settle(t: &mut Track, turn: i32) {
    let (Some(&(win, tie, loss)), Some(&outcome)) = (t.predictions.get(&turn), t.outcomes.get(&turn)) else {
        return;
    };
    // Only the first pairing counts; a later re-run is ignored here.
    t.outcomes.remove(&turn);
    let p_win = win / 100.0;
    let err = match outcome {
        Outcome::Won => (1.0 - p_win).powi(2),
        _ => p_win.powi(2),
    };
    t.brier_sum += err;
    t.fights += 1;
    let given = match outcome {
        Outcome::Won => win,
        Outcome::Tied => tie,
        Outcome::Lost => loss,
    };
    let surprise = given < 1.0;
    if surprise {
        t.surprises += 1;
        warn!(
            "Odds check: turn {turn} {} although the odds gave that {given:.1}% (W {win:.1} / T {tie:.1} / L {loss:.1}) — possibly wrong input",
            outcome.name()
        );
    }
    info!(
        "Odds check: turn {turn} predicted W {win:.1}% / T {tie:.1}% / L {loss:.1}%, {}; running score {:.3} over {} fights, {} surprises",
        outcome.name(),
        t.brier_sum / f64::from(t.fights),
        t.fights,
        t.surprises
    );
    let line = serde_json::json!({
        "time": chrono_now(),
        "turn": turn,
        "win": win, "tie": tie, "loss": loss,
        "actual": outcome.name(),
        "engine": if crate::services::simulator::LEGACY_ENGINE.load(std::sync::atomic::Ordering::Relaxed) { "legacy" } else { "current" },
        "version": crate::services::updater::VERSION,
    });
    if let Some(home) = std::env::var_os("HOME") {
        let path = std::path::PathBuf::from(home).join("bglnx-tracker").join("odds-history.jsonl");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Seconds since the epoch (no date crate needed for a log line).
fn chrono_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Follows the fight's own log lines to tell how it ended: the losing hero
/// takes damage (PREDAMAGE on a hero) inside the fight window; no hero hit
/// is a tie.
#[derive(Default)]
pub struct OutcomeWatcher {
    in_fight: bool,
    hit_owner: Option<i32>,
}

impl OutcomeWatcher {
    /// Feed one `GameState` line; returns the fight's outcome when it ends.
    /// `mine` is your controller id.
    pub fn line(&mut self, line: &str, mine: Option<i32>) -> Option<Outcome> {
        if !line.contains("GameState.DebugPrintPower()") {
            return None;
        }
        if line.contains("Entity=GameEntity tag=BOARD_VISUAL_STATE value=2") {
            self.in_fight = true;
            self.hit_owner = None;
            return None;
        }
        if !self.in_fight {
            return None;
        }
        if line.contains("Entity=GameEntity tag=BOARD_VISUAL_STATE value=1") {
            self.in_fight = false;
            let mine = mine?;
            return Some(match self.hit_owner.take() {
                None => Outcome::Tied,
                Some(owner) if owner == mine => Outcome::Lost,
                Some(_) => Outcome::Won,
            });
        }
        if line.contains("tag=PREDAMAGE value=") && line.contains("zonePos=0") && line.contains("HERO") {
            let num = |key: &str| -> Option<i32> {
                let i = line.rfind(key)? + key.len();
                line[i..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
            };
            if let (Some(d), Some(owner)) = (num("tag=PREDAMAGE value="), num(" player="))
                && d > 0
            {
                self.hit_owner = Some(owner);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_reads_who_took_the_hit() {
        let mut w = OutcomeWatcher::default();
        let g = |s: &str| format!("D 02:21:13.6 GameState.DebugPrintPower() -     {s}");
        assert_eq!(w.line(&g("TAG_CHANGE Entity=GameEntity tag=BOARD_VISUAL_STATE value=2"), Some(5)), None);
        w.line(&g("TAG_CHANGE Entity=[entityName=X id=9 zone=PLAY zonePos=0 cardId=BG31_HERO_005 player=5] tag=PREDAMAGE value=7"), Some(5));
        assert_eq!(w.line(&g("TAG_CHANGE Entity=GameEntity tag=BOARD_VISUAL_STATE value=1"), Some(5)), Some(Outcome::Lost));
        w.line(&g("TAG_CHANGE Entity=GameEntity tag=BOARD_VISUAL_STATE value=2"), Some(5));
        assert_eq!(w.line(&g("TAG_CHANGE Entity=GameEntity tag=BOARD_VISUAL_STATE value=1"), Some(5)), Some(Outcome::Tied));
    }
}
