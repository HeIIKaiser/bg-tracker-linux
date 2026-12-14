//! Your last games: hero, place and final warband, kept in
//! `~/bglnx-tracker/history.json` (the latest 20). The final warband is
//! your board in the last fight of the game, as the combat simulator saw
//! it. Used for Timewarped Thief / Master Thief ("a minion from your
//! warband last game").

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

/// How many games are kept.
const KEEP: usize = 20;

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
    let Some((hero, turn, board)) = CURRENT.lock().ok().and_then(|mut c| c.take()) else { return };
    let game = PastGame {
        ended: chrono::Local::now().to_rfc3339(),
        hero_card_id: hero_card_id.map(str::to_string).unwrap_or(hero),
        place,
        turn,
        duos,
        board,
        rating_change: None,
    };
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    info!("History: game stored ({} minions, place {:?})", game.board.len(), place);
    let json = with_history(|h| {
        h.insert(0, game);
        h.truncate(KEEP);
        serde_json::to_string_pretty(h)
    });
    if let (Some(p), Ok(j)) = (path(), json)
        && let Err(e) = std::fs::write(&p, j)
    {
        warn!("History: could not save {}: {}", p.display(), e);
    }
}

/// The menu showed a new rating after a game: note the change on the
/// newest game that has none yet (if it ended in the last half hour).
pub fn set_rating_change(change: i64) {
    let json = with_history(|h| {
        let g = h.first_mut()?;
        let recent = chrono::DateTime::parse_from_rfc3339(&g.ended)
            .is_ok_and(|t| chrono::Local::now().signed_duration_since(t) < chrono::Duration::minutes(30));
        if g.rating_change.is_some() || !recent {
            return None;
        }
        g.rating_change = Some(change);
        serde_json::to_string_pretty(h).ok()
    });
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
