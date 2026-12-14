//! When each player reached each tavern tier, this game (like HDT's and
//! Firestone's tier progression). Fed by the log (players' tech level) and
//! the game's memory (each portrait's tier), whichever sees it first.

use std::collections::HashMap;
use std::sync::Mutex;

/// Player id -> (tier, Battlegrounds turn it was first seen), rising.
type Steps = HashMap<i32, Vec<(i32, i32)>>;
static HISTORY: Mutex<Option<Steps>> = Mutex::new(None);

/// Forgets everything (a new game).
pub fn reset() {
    if let Ok(mut h) = HISTORY.lock() {
        *h = None;
    }
}

/// Player `player` is at `tier` on turn `turn`.
pub fn observe(player: i32, tier: i32, turn: i32) {
    // Nobody is that high that early: a leftover from the last game.
    if !(2..=7).contains(&tier) || turn <= 0 || !(1..=8).contains(&player) || tier > turn + 2 {
        return;
    }
    let Ok(mut h) = HISTORY.lock() else { return };
    let steps = h.get_or_insert_with(HashMap::new).entry(player).or_default();
    if steps.last().is_none_or(|&(t, _)| tier > t) {
        steps.push((tier, turn));
    }
}

/// (tier, turn) steps for a player.
pub fn steps(player: i32) -> Vec<(i32, i32)> {
    HISTORY
        .lock()
        .ok()
        .and_then(|h| h.as_ref().and_then(|m| m.get(&player).cloned()))
        .unwrap_or_default()
}

/// "T2 turn 2 · T3 turn 4 · T4 turn 6", or None before they level.
pub fn line(player: i32) -> Option<String> {
    let s = steps(player);
    (!s.is_empty()).then(|| s.iter().map(|(t, turn)| format!("T{t} turn {turn}")).collect::<Vec<_>>().join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_first_turn_of_each_tier() {
        reset();
        observe(3, 1, 1);
        observe(3, 2, 2);
        observe(3, 2, 3);
        observe(3, 4, 6); // skipped seeing tier 3
        observe(3, 3, 7); // late, lower report: ignored
        observe(5, 2, 3);
        observe(6, 5, 1); // leftover from the last game
        assert_eq!(steps(3), vec![(2, 2), (4, 6)]);
        assert_eq!(line(3).as_deref(), Some("T2 turn 2 · T4 turn 6"));
        assert_eq!(line(5).as_deref(), Some("T2 turn 3"));
        assert_eq!(line(7), None);
        assert_eq!(line(6), None);
        reset();
        assert_eq!(line(3), None);
    }
}
