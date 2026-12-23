//! What happened in a game, for the match history: the damage dealt and
//! taken in each fight, when you reached each tavern tier, your last board
//! and the lobby. Watches the game state as it changes (cheaply: only when
//! the turn or phase moves) and is also run over old Power.log files to
//! import games played before the history existed.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::core::game_state::{BgPhase, GameState};
use crate::core::game_tag::GameTag;
use crate::services::game_history::PastMinion;

/// One fight: your damage to them and theirs to you.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Fight {
    pub turn: i32,
    pub dealt: i32,
    pub taken: i32,
    /// The opponent's hero card id, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opponent_hero: Option<String>,
}

/// A game's story, stored with it in the history.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GameRecap {
    #[serde(default)]
    pub fights: Vec<Fight>,
    /// (tier, turn first seen), rising.
    #[serde(default)]
    pub tiers: Vec<(i32, i32)>,
    /// (tier, triples made at that tier).
    #[serde(default)]
    pub triples: Vec<(i32, i32)>,
    /// Lobby tribes (names), when known.
    #[serde(default)]
    pub tribes: Vec<String>,
    /// The anomaly's dbf id, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anomaly: Option<i32>,
}

impl GameRecap {
    pub fn dealt(&self) -> i32 {
        self.fights.iter().map(|f| f.dealt).sum()
    }
    pub fn taken(&self) -> i32 {
        self.fights.iter().map(|f| f.taken).sum()
    }
    /// The fight with the most damage dealt (ties: the latest).
    pub fn best_fight(&self) -> Option<&Fight> {
        self.fights.iter().filter(|f| f.dealt > 0).max_by_key(|f| (f.dealt, f.turn))
    }
    pub fn triple_count(&self) -> i32 {
        self.triples.iter().map(|(_, n)| n).sum()
    }
}

struct CombatStart {
    turn: i32,
    /// Player number -> health + armor at the start of the fight.
    hp: HashMap<i32, i32>,
    opponent: Option<i32>,
}

/// Follows one game.
#[derive(Default)]
pub struct Tracker {
    key: Option<(i32, BgPhase)>,
    in_combat: bool,
    combat: Option<CombatStart>,
    recap: GameRecap,
    board: Vec<PastMinion>,
    board_turn: u32,
    hero: Option<String>,
    place: Option<i32>,
}

const ZONE_PLAY: i32 = 1;
const CARDTYPE_HERO: i32 = 3;
const CARDTYPE_MINION: i32 = 4;

/// HEALTH + ARMOR − DAMAGE of a hero entity.
fn hero_hp(hero: &crate::core::entity::Entity) -> Option<i32> {
    let health = hero.get_tag(GameTag::Health)?;
    Some(health + hero.get_tag(GameTag::Armor).unwrap_or(0) - hero.get_tag(GameTag::Damage).unwrap_or(0))
}

fn tag_by_name(e: &crate::core::entity::Entity, name: &str) -> Option<i32> {
    e.get_tag(GameTag::Unknown(name.into()))
}

impl Tracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Looks at the game. Cheap unless the turn or phase moved.
    pub fn observe(&mut self, state: &GameState) {
        if !state.is_battlegrounds() {
            return;
        }
        let Some(me) = state.local_player() else { return };
        if let Some(h) = me.hero_card_id.as_ref().filter(|h| !h.is_empty() && !h.contains("HERO_PH")) {
            self.hero = Some(h.clone());
        }
        if me.leaderboard_place > 0 {
            self.place = Some(me.leaderboard_place);
        }
        let turn = state.bg_turn();
        let tier = me.tavern_tier;
        let phase = state.phase();
        if self.key == Some((turn, phase)) {
            return;
        }
        self.key = Some((turn, phase));
        let me_number = me.player_number;
        // A fight's damage lands on the leaderboard heroes some time after
        // the fight is logged; count each fight from its start to the next
        // fight's start (or the end of the game). Every player fights one
        // opponent a round, so their loss in that window is that fight.
        let entering = phase == BgPhase::Combat && !self.in_combat;
        self.in_combat = phase == BgPhase::Combat;
        if entering || phase == BgPhase::GameOver {
            let hp = leaderboard_hp(state);
            if let Some(c) = self.combat.take() {
                let drop = |n: i32| -> i32 {
                    match (c.hp.get(&n), hp.get(&n)) {
                        (Some(a), Some(b)) => (a - b).max(0),
                        _ => 0,
                    }
                };
                let taken = drop(me_number);
                let dealt = c.opponent.map_or(0, drop);
                let opponent_hero = c.opponent.and_then(|n| state.player_by_number(n)).and_then(|p| p.hero_card_id.clone());
                if c.turn > 0 && self.recap.fights.last().is_none_or(|f| f.turn != c.turn) {
                    self.recap.fights.push(Fight { turn: c.turn, dealt, taken, opponent_hero });
                }
            }
            if entering {
                // Your tier by this fight (the leaderboard hero has it right).
                let now_tier = leaderboard_tier(state, me_number).unwrap_or(tier);
                if (2..=7).contains(&now_tier)
                    && now_tier <= turn + 2
                    && self.recap.tiers.last().is_none_or(|&(t, _)| now_tier > t)
                {
                    self.recap.tiers.push((now_tier, turn));
                }
                self.board = own_board(state, me_number);
                self.board_turn = turn.max(0) as u32;
                self.combat = Some(CombatStart {
                    turn,
                    hp,
                    opponent: state.next_opponent_id().or_else(|| state.last_opponent_id()),
                });
            }
        }
        // Triples and the anomaly change rarely; read them at phase changes.
        if let Some(n) = me.hero_entity_id.and_then(|h| state.entities().get(h)).and_then(|e| {
            tag_by_name(e, "PLAYER_TRIPLES").or_else(|| tag_by_name(e, "1447"))
        }) {
            let counted: i32 = self.recap.triple_count();
            if n > counted {
                let at = self.recap.tiers.last().map_or(tier, |&(t, _)| t.max(tier)).clamp(1, 7);
                match self.recap.triples.iter_mut().find(|(t, _)| *t == at) {
                    Some((_, k)) => *k += n - counted,
                    None => {
                        self.recap.triples.push((at, n - counted));
                        self.recap.triples.sort();
                    }
                }
            }
        }
        if self.recap.anomaly.is_none() {
            self.recap.anomaly = anomaly_dbf(state);
        }
    }

    /// The lobby's tribes, when the caller knows them.
    pub fn set_tribes(&mut self, tribes: Vec<String>) {
        if !tribes.is_empty() {
            self.recap.tribes = tribes;
        }
    }

    /// Your board in the latest fight and its turn.
    pub fn last_board(&self) -> (u32, Vec<PastMinion>) {
        (self.board_turn, self.board.clone())
    }
    pub fn hero(&self) -> Option<&str> {
        self.hero.as_deref()
    }
    pub fn place(&self) -> Option<i32> {
        self.place
    }
    pub fn recap(&self) -> &GameRecap {
        &self.recap
    }
    pub fn into_recap(self) -> GameRecap {
        self.recap
    }
}

/// Player number -> health + armor of their leaderboard hero (the real
/// one; the copies made for fights don't take the damage).
fn leaderboard_hp(state: &GameState) -> HashMap<i32, i32> {
    let mut best: HashMap<i32, (i32, i32)> = HashMap::new();
    for e in state.entities().iter() {
        if e.get_tag(GameTag::CardId) != Some(CARDTYPE_HERO) || e.get_tag(GameTag::PlayerLeaderboardPlace).is_none() {
            continue;
        }
        let (Some(pid), Some(hp)) = (e.get_tag(GameTag::PlayerId), hero_hp(e)) else { continue };
        let slot = best.entry(pid).or_insert((e.id(), hp));
        if e.id() >= slot.0 {
            *slot = (e.id(), hp);
        }
    }
    best.into_iter().map(|(k, (_, hp))| (k, hp)).collect()
}

/// A player's tavern tier from their leaderboard hero.
fn leaderboard_tier(state: &GameState, player: i32) -> Option<i32> {
    state
        .entities()
        .iter()
        .filter(|e| {
            e.get_tag(GameTag::CardId) == Some(CARDTYPE_HERO)
                && e.get_tag(GameTag::PlayerLeaderboardPlace).is_some()
                && e.get_tag(GameTag::PlayerId) == Some(player)
        })
        .max_by_key(|e| e.id())
        .and_then(|e| e.get_tag(GameTag::PlayerTechLevel))
}

/// Your minions in play (the copies made for the fight count once).
fn own_board(state: &GameState, me: i32) -> Vec<PastMinion> {
    let floor = state.combat_entity_floor();
    let mut ms: Vec<(i32, i32, PastMinion)> = state
        .entities()
        .iter()
        .filter(|e| {
            e.zone() == Some(ZONE_PLAY)
                && e.controller() == Some(me)
                && e.get_tag(GameTag::CardId) == Some(CARDTYPE_MINION)
                && e.card_id().is_some_and(|c| !c.is_empty())
        })
        .map(|e| {
            let pos = e.get_tag(GameTag::ZonePosition).unwrap_or(0);
            (
                pos,
                e.id(),
                PastMinion {
                    card_id: e.card_id().unwrap_or_default().to_string(),
                    attack: e.attack() as i64,
                    health: (e.health() - e.get_tag(GameTag::Damage).unwrap_or(0)) as i64,
                    golden: e.is_golden(),
                },
            )
        })
        .collect();
    // Prefer the fight's copies when there are any; else the shop board.
    if let Some(f) = floor
        && ms.iter().any(|(_, id, _)| *id >= f)
    {
        ms.retain(|(_, id, _)| *id >= f);
    }
    ms.sort_by_key(|(p, id, _)| (*p, *id));
    ms.dedup_by_key(|(p, _, _)| *p);
    ms.into_iter().map(|(_, _, m)| m).take(7).collect()
}

/// The lobby's anomaly (dbf id) from the game entity.
pub fn anomaly_dbf(state: &GameState) -> Option<i32> {
    let g = state.game_entity_id().and_then(|id| state.entities().get(id)).or_else(|| state.entities().get(1))?;
    g.get_tag(GameTag::Unknown("2897".into()))
        .or_else(|| g.get_tag(GameTag::Unknown("BACON_GLOBAL_ANOMALY_DBID".into())))
        .filter(|d| *d > 0)
}

/// Your deity this game (dbf id): the game keeps it on a hidden secret.
pub fn deity_dbf(state: &GameState) -> Option<i32> {
    let me = state.local_player()?.player_number;
    state
        .entities()
        .iter()
        .filter(|e| e.card_id() == Some("BG_OldGod") && e.controller() == Some(me))
        .filter_map(|e| {
            tag_by_name(e, "BACON_EVOLUTION_CARD_ID")
                .or_else(|| e.get_tag(GameTag::Unknown("TAG_SCRIPT_DATA_NUM_6".into())))
                .filter(|d| *d > 0)
        })
        .last()
}

/// Dark Gift enchantment card ids look like `BG36_MidGameEffect_000t9e2`;
/// the gift itself is the card id without the enchantment suffix.
pub fn dark_gift_of(enchantment_card_id: &str) -> Option<&str> {
    let rest = enchantment_card_id.strip_prefix("BG36_MidGameEffect_000t")?;
    let digits = rest.find('e')?;
    let gift_len = "BG36_MidGameEffect_000t".len() + digits;
    Some(&enchantment_card_id[..gift_len])
}

/// Entity id -> Dark Gift card ids on it (enchantments attached in play).
pub fn dark_gifts(state: &GameState) -> HashMap<i32, Vec<String>> {
    let mut out: HashMap<i32, Vec<String>> = HashMap::new();
    for e in state.entities().iter() {
        let Some(id) = e.card_id() else { continue };
        let Some(gift) = dark_gift_of(id) else { continue };
        let Some(target) = e.get_tag(GameTag::Attached) else { continue };
        let list = out.entry(target).or_default();
        if !list.iter().any(|g| g == gift) {
            list.push(gift.to_string());
        }
    }
    out
}

/// Player number -> equipped trinket card ids (placeholders left out).
pub fn trinkets(state: &GameState) -> HashMap<i32, Vec<String>> {
    let mut out: HashMap<i32, Vec<String>> = HashMap::new();
    for e in state.entities().iter() {
        if e.get_tag(GameTag::CardId) != Some(44) || e.zone() != Some(ZONE_PLAY) {
            continue;
        }
        let (Some(id), Some(ctrl)) = (e.card_id(), e.controller()) else { continue };
        if id.is_empty() || id.starts_with("BG30_Trinket_") {
            continue;
        }
        let list = out.entry(ctrl).or_default();
        if !list.iter().any(|t| t == id) {
            list.push(id.to_string());
        }
    }
    out
}

// --- The game being played ------------------------------------------------

static LIVE: Mutex<Option<Tracker>> = Mutex::new(None);
/// Opponents' trinkets seen in fights this game (player number -> card ids).
static SEEN_TRINKETS: Mutex<Option<HashMap<i32, Vec<String>>>> = Mutex::new(None);

/// A new game: start over.
pub fn new_game() {
    if let Ok(mut t) = LIVE.lock() {
        *t = Some(Tracker::new());
    }
    if let Ok(mut t) = SEEN_TRINKETS.lock() {
        *t = None;
    }
}

/// An opponent's trinkets as seen in a fight.
pub fn note_trinkets(player: i32, trinkets: &[String]) {
    if trinkets.is_empty() {
        return;
    }
    if let Ok(mut t) = SEEN_TRINKETS.lock() {
        let list = t.get_or_insert_with(HashMap::new).entry(player).or_default();
        for id in trinkets {
            if !list.contains(id) {
                list.push(id.clone());
            }
        }
    }
}

/// An opponent's trinkets seen so far this game.
pub fn seen_trinkets(player: i32) -> Vec<String> {
    SEEN_TRINKETS.lock().ok().and_then(|t| t.as_ref().and_then(|m| m.get(&player).cloned())).unwrap_or_default()
}

/// Feeds the game being played.
pub fn observe_live(state: &GameState) {
    if let Ok(mut t) = LIVE.lock() {
        t.get_or_insert_with(Tracker::new).observe(state);
    }
}

/// Notes the lobby tribes for the game being played.
pub fn set_live_tribes(tribes: Vec<String>) {
    if let Ok(mut t) = LIVE.lock()
        && let Some(t) = t.as_mut()
    {
        t.set_tribes(tribes);
    }
}

/// The game ended: hand over what was seen.
pub fn take_live() -> Option<Tracker> {
    LIVE.lock().ok().and_then(|mut t| t.take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_gift_from_enchantment() {
        assert_eq!(dark_gift_of("BG36_MidGameEffect_000t9e2"), Some("BG36_MidGameEffect_000t9"));
        assert_eq!(dark_gift_of("BG36_MidGameEffect_000t18e"), Some("BG36_MidGameEffect_000t18"));
        assert_eq!(dark_gift_of("BG36_MidGameEffect_000te2"), Some("BG36_MidGameEffect_000t"));
        assert_eq!(dark_gift_of("BG36_MidGameEffect_000t9"), None);
        assert_eq!(dark_gift_of("BG37_311e"), None);
    }

    #[test]
    fn best_fight_is_the_biggest_hit() {
        let r = GameRecap {
            fights: vec![
                Fight { turn: 3, dealt: 4, taken: 0, opponent_hero: None },
                Fight { turn: 9, dealt: 14, taken: 0, opponent_hero: None },
                Fight { turn: 10, dealt: 0, taken: 9, opponent_hero: None },
            ],
            ..Default::default()
        };
        assert_eq!(r.best_fight().map(|f| f.turn), Some(9));
        assert_eq!((r.dealt(), r.taken()), (18, 9));
    }
}
