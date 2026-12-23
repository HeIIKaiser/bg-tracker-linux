//! Your last games: hero, place, final warband and what happened in them
//! (damage per fight, tiers), kept in `~/bglnx-tracker/history.json` (the
//! latest 200). The final warband is
//! your board in the last fight of the game, as the combat simulator saw
//! it. Used for Timewarped Thief / Master Thief ("a minion from your
//! warband last game").

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

/// How many games are kept.
pub const KEEP: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PastMinion {
    pub card_id: String,
    pub attack: i64,
    pub health: i64,
    #[serde(default)]
    pub golden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PastGame {
    /// When it ended (local time, RFC 3339).
    pub ended: String,
    pub hero_card_id: String,
    pub place: Option<i32>,
    /// Turn of the last fight.
    pub turn: u32,
    pub duos: bool,
    pub board: Vec<PastMinion>,
    /// Rating change, once the menu shows the new rating.
    #[serde(default)]
    pub rating_change: Option<i64>,
    /// Your rating after the game, when the menu showed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<u32>,
    /// Damage per fight, tiers, triples, lobby.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recap: Option<crate::services::game_recap::GameRecap>,
    /// Read from an old log rather than recorded live.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub imported: bool,
}

/// Your board in the latest fight of the game being played.
static CURRENT: Mutex<Option<(String, u32, Vec<PastMinion>)>> = Mutex::new(None);
static HISTORY: Mutex<Option<Vec<PastGame>>> = Mutex::new(None);

fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join("bglnx-tracker");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("history.json"))
}

fn with_history<R>(f: impl FnOnce(&mut Vec<PastGame>) -> R) -> R {
    let mut g = HISTORY.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let loaded = path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        *g = Some(loaded);
    }
    f(g.as_mut().expect("loaded above"))
}

/// Your side of a combat-simulator input (`playerBoard`).
pub fn own_board_from_battle_input(battle_input: &serde_json::Value) -> Option<(String, Vec<PastMinion>)> {
    let side = &battle_input["playerBoard"];
    let hero = side["player"]["cardId"].as_str()?.to_string();
    let board = side["board"]
        .as_array()?
        .iter()
        .filter_map(|m| {
            Some(PastMinion {
                card_id: m["cardId"].as_str()?.to_string(),
                attack: m["attack"].as_i64()?,
                health: m["health"].as_i64()?,
                golden: m["golden"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    Some((hero, board))
}

/// A fight is starting: remember your board.
pub fn observe_own_board(battle_input: &serde_json::Value, turn: u32) {
    if let Some((hero, board)) = own_board_from_battle_input(battle_input)
        && !board.is_empty()
        && let Ok(mut c) = CURRENT.lock()
    {
        *c = Some((hero, turn, board));
    }
}

/// A new game: forget the last one's board.
pub fn new_game() {
    if let Ok(mut c) = CURRENT.lock() {
        *c = None;
    }
}

/// The game ended: store it (with the board from its last fight).
pub fn finish(place: Option<i32>, hero_card_id: Option<&str>, duos: bool) {
    let mut tracker = crate::services::game_recap::take_live();
    if let Some(t) = tracker.as_mut()
        && let Some(tribes) = crate::services::minion_pool::live().known_tribes()
    {
        t.set_tribes(tribes.iter().map(|t| t.name().to_string()).collect());
    }
    let current = CURRENT.lock().ok().and_then(|mut c| c.take());
    let (hero, turn, board) = match (current, tracker.as_ref()) {
        (Some(c), _) => c,
        (None, Some(t)) if !t.last_board().1.is_empty() => {
            let (turn, board) = t.last_board();
            (t.hero().unwrap_or_default().to_string(), turn, board)
        }
        _ => return,
    };
    let game = PastGame {
        ended: chrono::Local::now().to_rfc3339(),
        hero_card_id: hero_card_id.map(str::to_string).unwrap_or(hero),
        place: place.or_else(|| tracker.as_ref().and_then(|t| t.place())),
        turn,
        duos,
        board,
        rating_change: None,
        rating: None,
        recap: tracker.map(|t| t.into_recap()),
        imported: false,
    };
    let mut game = game;
    // A rating change read just before the game was stored.
    if let Some((change, rating, at)) = PENDING_CHANGE.lock().ok().and_then(|mut p| p.take())
        && at.elapsed() < std::time::Duration::from_secs(10 * 60)
    {
        game.rating_change = Some(change);
        game.rating = rating;
    }
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    info!("History: game stored ({} minions, place {:?})", game.board.len(), place);
    store(vec![game]);
}

/// A rating change seen before its game was stored: (change, rating, when).
static PENDING_CHANGE: std::sync::Mutex<Option<(i64, Option<u32>, std::time::Instant)>> = std::sync::Mutex::new(None);

/// Adds games (any order) and saves; keeps the newest [`KEEP`].
pub fn store(games: Vec<PastGame>) {
    let json = with_history(|h| {
        h.extend(games);
        h.sort_by(|a, b| b.ended.cmp(&a.ended));
        h.truncate(KEEP);
        serde_json::to_string_pretty(h)
    });
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if let (Some(p), Ok(j)) = (path(), json)
        && let Err(e) = std::fs::write(&p, j)
    {
        warn!("History: could not save {}: {}", p.display(), e);
    }
}

/// The menu showed a new rating after a game: note the change on the
/// newest game that has none yet (if it ended in the last half hour).
pub fn set_rating_change(change: i64) {
    set_rating_change_to(change, None);
}

/// Like [`set_rating_change`], also noting the rating it came to.
pub fn set_rating_change_to(change: i64, rating: Option<u32>) {
    let json = with_history(|h| {
        let g = h.iter_mut().find(|g| !g.imported)?;
        let recent = chrono::DateTime::parse_from_rfc3339(&g.ended)
            .is_ok_and(|t| chrono::Local::now().signed_duration_since(t) < chrono::Duration::minutes(10));
        if g.rating_change.is_some() || !recent {
            return None;
        }
        g.rating_change = Some(change);
        g.rating = rating.or(g.rating);
        serde_json::to_string_pretty(h).ok()
    });
    if json.is_none() {
        // The game shows the new rating on its end screen, which can be
        // read before the game itself is stored: keep it for that game.
        if let Ok(mut p) = PENDING_CHANGE.lock() {
            *p = Some((change, rating, std::time::Instant::now()));
        }
        return;
    }
    if let (Some(p), Some(j)) = (path(), json) {
        let _ = std::fs::write(p, j);
    }
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Bumped when the history changes.
pub static REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Your previous game, newest first.
pub fn last() -> Option<PastGame> {
    with_history(|h| h.first().cloned())
}

/// All kept games, newest first.
pub fn all() -> Vec<PastGame> {
    with_history(|h| h.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_own_board() {
        let input = serde_json::json!({
            "playerBoard": {"player": {"cardId": "TB_BaconShop_HERO_57"}, "board": [
                {"cardId": "BG26_135", "attack": 20, "health": 18, "golden": true},
                {"cardId": "BGS_018", "attack": 9, "health": 9}
            ]},
            "opponentBoard": {"player": {"cardId": "X"}, "board": []}
        });
        let (hero, board) = own_board_from_battle_input(&input).unwrap();
        assert_eq!(hero, "TB_BaconShop_HERO_57");
        assert_eq!(board.len(), 2);
        assert!(board[0].golden && !board[1].golden);
        assert_eq!((board[1].attack, board[1].health), (9, 9));
    }
}
