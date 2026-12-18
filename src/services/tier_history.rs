//! When each player reached each tavern tier, this game (like HDT's and
//! Firestone's tier progression). Fed by the log (players' tech level) and
//! the game's memory (each portrait's tier), whichever sees it first.

use std::collections::HashMap;
use std::sync::Mutex;

/// Player id -> (tier, Battlegrounds turn it was first seen), rising.
type Steps = HashMap<i32, Vec<(i32, i32)>>;
static HISTORY: Mutex<Option<Steps>> = Mutex::new(None);

/// Player id -> (triples counted so far, triples made at each tier).
type Triples = HashMap<i32, (i32, std::collections::BTreeMap<i32, i32>)>;
static TRIPLES: Mutex<Option<Triples>> = Mutex::new(None);

/// Forgets everything (a new game).
pub fn reset() {
    if let Ok(mut h) = HISTORY.lock() {
        *h = None;
    }
    if let Ok(mut t) = TRIPLES.lock() {
        *t = None;
    }
}

/// Player `player` has made `total` triples this game and is at `tier`:
/// new ones count for that tier.
pub fn observe_triples(player: i32, total: i32, tier: i32) {
    if !(1..=8).contains(&player) || total <= 0 {
        return;
    }
    // Tiers only go up: the highest one seen wins over a stale reading (the
    // log keeps tier 1 for an opponent until you fight them).
    let tier = steps(player).last().map_or(tier, |&(t, _)| t.max(tier));
    let Ok(mut t) = TRIPLES.lock() else { return };
    let (seen, by_tier) = t.get_or_insert_with(HashMap::new).entry(player).or_default();
    if total > *seen {
        *by_tier.entry(tier.clamp(1, 7)).or_default() += total - *seen;
        *seen = total;
    }
}

/// (tier, triples made at it) for a player, lowest tier first.
pub fn triples_by_tier(player: i32) -> Vec<(i32, i32)> {
    TRIPLES
        .lock()
        .ok()
        .and_then(|t| t.as_ref().and_then(|m| m.get(&player).map(|(_, b)| b.iter().map(|(k, v)| (*k, *v)).collect())))
        .unwrap_or_default()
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

    /// The history is global: one test at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn records_first_turn_of_each_tier() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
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

    #[test]
    fn triples_count_for_the_tier_they_were_made_at() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        observe_triples(4, 1, 2);
        observe_triples(4, 1, 3); // same triple seen again
        observe_triples(4, 3, 4); // two more at tier 4
        observe_triples(4, 2, 5); // a lower count is never taken back
        observe_triples(2, 0, 3);
        assert_eq!(triples_by_tier(4), vec![(2, 1), (4, 2)]);
        assert!(triples_by_tier(2).is_empty());

        // A stale tier 1 from the log doesn't put a triple on tier 1 when
        // the player is known to be at tier 4.
        observe(6, 2, 2);
        observe(6, 4, 5);
        observe_triples(6, 1, 1);
        assert_eq!(triples_by_tier(6), vec![(4, 1)]);
        reset();
        assert!(triples_by_tier(4).is_empty());
    }
}
