//! GameState → simulator input mapper.
//!
//! Converts the tracker's [`GameState`] (entity/tag store) into the
//! `BgsBattleInfo` JSON shape the node sidecar expects. Only fields we
//! actually track are emitted — anything the logs don't carry
//! (hand, trinkets, `globalInfo`, `validTribes`, hero powers) is omitted
//! rather than guessed; the sidecar's sanitizer fills defaults.
//!
//! Attached enchantments ARE mapped (FIX10):
//! - An attached stat-carrying enchantment's ATK/HEALTH tags are merged into
//!   the minion's mapped attack/health (persistent-token/player-enchant
//!   buffs can live only on the enchantment entity at dispatch time).
//! - Every attached enchantment is additionally passed through as a
//!   `enchantments` entry (card id + script data) so the simulator's
//!   per-card enchantment semantics can apply combat behaviors.
//!
//! Snapshot rules:
//! - Board order is preserved: minions are ordered by `ZonePosition`
//!   (left → right, matching the on-screen board).
//! - Hero `hpLeft` is health + armor (base health − damage + armor),
//!   matching the hearthlinux spike contract.
//! - Structural incompleteness (no local player, no opponent, no hero
//!   entity/card) is a typed [`SimMapperError`], never a guessed value.

use thiserror::Error;

use crate::core::entity::{Entity, EntityId};
use crate::core::game_state::{BgPlayer, GameState};
use crate::core::game_tag::GameTag;

/// Default number of simulations per combat (perf policy, ticket 08).
pub const DEFAULT_SIMS: u32 = 8000;

/// Hearthstone `ZONE` enum value for entities currently in play.
const ZONE_PLAY: i32 = 1;

/// Hearthstone `CARDTYPE` enum value for minions.
const CARDTYPE_MINION: i32 = 4;

/// Hearthstone `CARDTYPE` enum value for enchantments.
const CARDTYPE_ENCHANTMENT: i32 = 6;

/// Errors from mapping [`GameState`] into sidecar input.
#[derive(Debug, Error, PartialEq)]
pub enum SimMapperError {
    /// The local player has not been identified yet.
    #[error("local player not yet identified in game state")]
    MissingLocalPlayer,
    /// Combat started without a `NextOpponentPlayerId`.
    #[error("next opponent id unresolved at combat start")]
    UnresolvedOpponent,
    /// The `NextOpponentPlayerId` does not match any known player.
    #[error("opponent with player number {0} not found in game state")]
    OpponentNotFound(i32),
    /// Hero entity or its card id is missing for one side.
    #[error("hero state incomplete for {side}: {reason}")]
    HeroIncomplete {
        /// Which side ("local" or "opponent").
        side: &'static str,
        /// What is missing.
        reason: &'static str,
    },
}

/// Resolve which entity-controller id a player's minions carry.
///
/// Prefers the hero entity's `CONTROLLER` tag (authoritative, always the
/// player entity id), falling back to the player entity id stored on
/// [`BgPlayer`].
fn controller_id(state: &GameState, player: &BgPlayer) -> Option<i32> {
    player
        .hero_entity_id
        .and_then(|id| state.entities().get(id))
        .and_then(Entity::controller)
        .or((player.entity_id > 0).then_some(player.entity_id))
}

/// A stat contribution carried by an enchantment entity attached to a minion.
#[derive(Debug, Clone, Copy, PartialEq)]
struct EnchantContribution {
    atk: i32,
    health: i32,
}

impl EnchantContribution {
    fn zero() -> Self {
        Self { atk: 0, health: 0 }
    }
}

/// Sum the stat contributions of all enchantment entities attached to
/// `minion_id` (entities with CARDTYPE ENCHANTMENT and ATTACHED == minion id).
///
/// Deliberate design note: the sum is added to, not substituted for, the
/// minion's own tags — the enchantment entity is the authoritative carrier
/// for persistent-stat buffs that have not been tagged onto the minion yet
/// at dispatch time.
fn enchant_contribution(state: &GameState, minion_id: i32) -> EnchantContribution {
    let mut sum = EnchantContribution::zero();
    for e in state.entities().find(|e| {
        e.get_tag(GameTag::CardId) == Some(CARDTYPE_ENCHANTMENT)
            && e.get_tag(GameTag::Attached) == Some(minion_id)
    }) {
        sum.atk += e.get_tag(GameTag::Atk).unwrap_or(0);
        sum.health += e.get_tag(GameTag::Health).unwrap_or(0);
    }
    sum
}

/// Emit the sidecar `enchantments` payload for every enchantment entity
/// attached to `host_id`. Per-card semantics live in the simulator; we only
/// transport card id + script data. Stat-carrying enchantments without
/// script tags (e.g. Wax Warband's `+X/+Y` carrier) expose their bonus via
/// ATK/HEALTH tags, mirrored into the script slots like the reference
/// tracker's `SetBloodGemStats` path.
fn enchantments_payload(state: &GameState, host_id: i32) -> Vec<serde_json::Value> {
    state
        .entities()
        .find(|e| {
            e.get_tag(GameTag::CardId) == Some(CARDTYPE_ENCHANTMENT)
                && e.get_tag(GameTag::Attached) == Some(host_id)
        })
        .map(|e| {
            serde_json::json!({
                "cardId": e.card_id().unwrap_or(""),
                "tagScriptDataNum1": first_nonzero(
                    e.get_tag(GameTag::ScriptDataNum1),
                    e.get_tag(GameTag::Atk),
                ),
                "tagScriptDataNum2": first_nonzero(
                    e.get_tag(GameTag::ScriptDataNum2),
                    e.get_tag(GameTag::Health),
                ),
                "timing": 0,
            })
        })
        .collect()
}

fn first_nonzero(a: Option<i32>, b: Option<i32>) -> i32 {
    a.filter(|v| *v > 0)
        .or_else(|| b.filter(|v| *v > 0))
        .unwrap_or(0)
}

/// Serialize one minion entity into the sidecar `BoardEntity` shape.
///
/// Returns `None` for entities we cannot represent (no card id, no health
/// tag) — omitted rather than guessed.
fn minion_value(entity: &Entity, enchant: EnchantContribution) -> Option<serde_json::Value> {
    let card_id = entity.card_id()?;
    let health = entity.get_tag(GameTag::Health)?;
    let damage = entity.get_tag(GameTag::Damage).unwrap_or(0);
    // Attached enchantments can carry stat contributions the minion's own
    // ATK/HEALTH tags have not received yet at dispatch time (e.g.
    // Persistent Poet / Wax Warband style persistent-token buffs). Merge
    // them; the entity's own tags remain authoritative for damage.
    let attack = entity.attack() + enchant.atk;
    let health = (health + enchant.health - damage).max(0);
    Some(serde_json::json!({
        "entityId": entity.id(),
        "cardId": card_id,
        "attack": attack,
        "health": health,
        "golden": entity.is_golden(),
        "taunt": entity.has_tag(GameTag::Taunt),
        "divineShield": entity.has_tag(GameTag::DivineShield),
        "poisonous": entity.has_tag(GameTag::Poisonous),
        "venomous": entity.has_tag(GameTag::Venomous),
        "windfury": entity.has_tag(GameTag::Windfury),
        "reborn": entity.has_tag(GameTag::Reborn),
        "cleave": entity.has_tag(GameTag::Cleave),
        "stealth": entity.has_tag(GameTag::Stealth),
    }))
}

/// Is this entity a board minion of the given player's controller id
/// (excluding the hero entity itself)?
fn is_board_minion(entity: &&Entity, controller: i32, hero_entity_id: EntityId) -> bool {
    entity.zone() == Some(ZONE_PLAY)
        && entity.controller() == Some(controller)
        && entity.id() != hero_entity_id
        && entity.get_tag(GameTag::CardId) == Some(CARDTYPE_MINION)
}

/// Build the board half of the input for one player.
///
/// # Errors
///
/// [`SimMapperError::HeroIncomplete`] when the hero entity, its card id, or
/// the player's controller id is unknown for this side.
fn board_info(
    state: &GameState,
    player: &BgPlayer,
    friendly: bool,
) -> Result<serde_json::Value, SimMapperError> {
    let side = if friendly { "local" } else { "opponent" };
    let Some(hero_entity_id) = player.hero_entity_id else {
        return Err(SimMapperError::HeroIncomplete {
            side,
            reason: "hero entity unknown",
        });
    };
    let Some(hero_card_id) = player.hero_card_id.as_deref() else {
        return Err(SimMapperError::HeroIncomplete {
            side,
            reason: "hero card id unknown",
        });
    };
    let Some(controller) = controller_id(state, player) else {
        return Err(SimMapperError::HeroIncomplete {
            side,
            reason: "player controller id unknown",
        });
    };

    // Board minions: in PLAY, controlled by this player, carrying a MINION
    // card type and a health tag (so enchantment/dummy entities are filtered
    // out). Ordered left→right by ZonePosition; unknown positions last.
    let mut minions: Vec<(i32, &Entity)> = state
        .entities()
        .find(|e| {
            is_board_minion(&e, controller, hero_entity_id) && e.get_tag(GameTag::Health).is_some()
        })
        .map(|e| (e.get_tag(GameTag::ZonePosition).unwrap_or(i32::MAX), e))
        .collect();
    minions.sort_by_key(|(pos, _)| *pos);

    let board: Vec<serde_json::Value> = minions
        .iter()
        .filter_map(|(_, e)| {
            let ench = enchant_contribution(state, e.id());
            minion_value(e, ench).map(|mut m| {
                let payload = enchantments_payload(state, e.id());
                if !payload.is_empty() {
                    m["enchantments"] = serde_json::Value::Array(payload);
                }
                m
            })
        })
        .collect();

    Ok(serde_json::json!({
        "player": {
            "cardId": hero_card_id,
            "hpLeft": player.effective_health(),
            "tavernTier": player.tavern_tier,
            "heroPowers": [],
            "questEntities": [],
            "friendly": friendly,
            "entityId": hero_entity_id,
        },
        "board": board,
    }))
}

/// Build the full `BgsBattleInfo` input for the simulator sidecar.
///
/// # Errors
///
/// Any [`SimMapperError`] variant: missing local player, unresolved or
/// unknown opponent, or incomplete hero state on either side.
pub fn build_battle_input(
    state: &GameState,
    next_opponent_id: Option<EntityId>,
) -> Result<serde_json::Value, SimMapperError> {
    let player = state
        .local_player()
        .ok_or(SimMapperError::MissingLocalPlayer)?;
    let opponent_number = next_opponent_id.ok_or(SimMapperError::UnresolvedOpponent)?;
    let opponent = state
        .player_by_number(opponent_number)
        .ok_or(SimMapperError::OpponentNotFound(opponent_number))?;

    Ok(serde_json::json!({
        "playerBoard": board_info(state, player, true)?,
        "opponentBoard": board_info(state, opponent, false)?,
        "gameState": { "currentTurn": state.bg_turn() },
    }))
}

/// Compact one-line summary of a built sim input for the dispatch debug
/// line. Makes live mismatch reports diagnosable from the tracker log alone:
/// minion counts, first card id + its stats per side, hero hp, and the turn.
#[must_use]
pub fn sim_input_summary(input: &serde_json::Value) -> String {
    let mut summary = String::new();
    for (label, key) in [("local", "playerBoard"), ("opp", "opponentBoard")] {
        let board = &input[key]["board"];
        let players = &input[key]["player"];
        let minions = board.as_array().map(Vec::len).unwrap_or(0);
        summary.push_str(&format!(" {label} {minions} minions"));
        if let Some(first) = board.get(0) {
            summary.push_str(&format!(
                " [{} {}/{}]",
                first["cardId"].as_str().unwrap_or("?"),
                first["attack"],
                first["health"]
            ));
        }
        summary.push_str(&format!(", hpLeft {} = {}", label, players["hpLeft"]));
    }
    summary.push_str(&format!(", turn {}", input["gameState"]["currentTurn"]));
    summary.trim_start().to_owned()
}

/// Minimal completeness check before dispatching a simulation: BOTH sides
/// must have at least one board minion with attack and health > 0.
///
/// The map step happily succeeds on half-scrubbed combat transitions (one or
/// both boards mid-refresh), which fed the sidecar guaranteed-garbage inputs;
/// the caller may instead keep retrying until this passes or the retry
/// budget is exhausted (last attempt still ships whatever exists).
#[must_use]
pub fn is_dispatch_ready(input: &serde_json::Value) -> bool {
    for board in ["playerBoard", "opponentBoard"] {
        let has_viable = input[board]["board"].as_array().is_some_and(|minions| {
            minions.iter().any(|m| {
                m["attack"].as_i64().unwrap_or(0) > 0 && m["health"].as_i64().unwrap_or(0) > 0
            })
        });
        if !has_viable {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::game_state::BgPhase;

    /// Fixture helper: a GameState with two players, hero entities, and
    /// boards.
    fn fixture() -> GameState {
        let mut state = GameState::new();
        state.set_battlegrounds(true);
        state.set_phase(BgPhase::Recruit);
        state.set_bg_turn(7);

        // Local player (entity id 2, player number 1).
        state.add_player(BgPlayer {
            entity_id: 2,
            player_number: 1,
            is_local: true,
            hero_entity_id: Some(10),
            hero_card_id: Some("TB_BaconShop_HERO_11".into()),
            base_health: 40,
            damage: 5,
            armor: 7,
            tavern_tier: 3,
            name: "LocalTester".into(),
            ..Default::default()
        });
        // Opponent (entity id 3, player number 5).
        state.add_player(BgPlayer {
            entity_id: 3,
            player_number: 5,
            is_local: false,
            hero_entity_id: Some(20),
            hero_card_id: Some("TB_BaconShop_HERO_22".into()),
            base_health: 40,
            damage: 0,
            armor: 0,
            tavern_tier: 2,
            name: "OpponentTest".into(),
            ..Default::default()
        });

        let entities = state.entities_mut();
        // Hero entities: in PLAY, controller = player entity id.
        for (id, controller) in [(10, 2), (20, 3)] {
            let hero = entities.get_or_create(id);
            hero.set_card_id("HERO_CARD");
            hero.set_tag(GameTag::Zone, ZONE_PLAY);
            hero.set_tag(GameTag::Controller, controller);
        }

        // Local minions, deliberately out-of-order zone positions plus one
        // untiered entity to test min-ordering.
        let m1 = entities.get_or_create(100);
        m1.set_card_id("BG_MINION_A");
        m1.set_tag(GameTag::CardId, CARDTYPE_MINION);
        m1.set_tag(GameTag::Zone, ZONE_PLAY);
        m1.set_tag(GameTag::ZonePosition, 1);
        m1.set_tag(GameTag::Controller, 2);
        m1.set_tag(GameTag::Atk, 4);
        m1.set_tag(GameTag::Health, 5);
        m1.set_tag(GameTag::Damage, 2);
        m1.set_tag(GameTag::Taunt, 1);
        m1.set_tag(GameTag::Premium, 1);

        let m2 = entities.get_or_create(101);
        m2.set_card_id("BG_MINION_B");
        m2.set_tag(GameTag::CardId, CARDTYPE_MINION);
        m2.set_tag(GameTag::Zone, ZONE_PLAY);
        m2.set_tag(GameTag::ZonePosition, 2);
        m2.set_tag(GameTag::Controller, 2);
        m2.set_tag(GameTag::Atk, 2);
        m2.set_tag(GameTag::Health, 3);
        m2.set_tag(GameTag::DivineShield, 1);
        m2.set_tag(GameTag::Venomous, 1);

        // Opponent minion.
        let m3 = entities.get_or_create(200);
        m3.set_card_id("BG_MINION_C");
        m3.set_tag(GameTag::CardId, CARDTYPE_MINION);
        m3.set_tag(GameTag::Zone, ZONE_PLAY);
        m3.set_tag(GameTag::ZonePosition, 1);
        m3.set_tag(GameTag::Controller, 3);
        m3.set_tag(GameTag::Atk, 1);
        m3.set_tag(GameTag::Health, 7);
        m3.set_tag(GameTag::Reborn, 1);
        m3.set_tag(GameTag::Cleave, 1);
        m3.set_tag(GameTag::Stealth, 1);
        m3.set_tag(GameTag::Windfury, 1);
        m3.set_tag(GameTag::Poisonous, 1);

        // Decoys that must be excluded: a hand card, an enchantment entity
        // (no CARDTYPE MINION / no health), a dead minion, opponent-1
        // minion in another zone.
        let hand = entities.get_or_create(300);
        hand.set_card_id("HAND_CARD");
        hand.set_tag(GameTag::CardId, CARDTYPE_MINION);
        hand.set_tag(GameTag::Zone, 3); // HAND
        hand.set_tag(GameTag::Controller, 2);
        hand.set_tag(GameTag::Health, 3);

        let ench = entities.get_or_create(301);
        ench.set_card_id("ENCHANT_CARD");
        ench.set_tag(GameTag::Zone, ZONE_PLAY);
        ench.set_tag(GameTag::Controller, 2);

        state
    }

    #[test]
    fn builds_valid_battle_input() {
        let state = fixture();
        let input = build_battle_input(&state, Some(5)).expect("mapper must succeed");
        assert_eq!(input["gameState"]["currentTurn"], 7);

        let player = &input["playerBoard"]["player"];
        assert_eq!(player["cardId"], "TB_BaconShop_HERO_11");
        // hpLeft = health + armor = 40 - 5 + 7
        assert_eq!(player["hpLeft"], 42);
        assert_eq!(player["tavernTier"], 3);
        assert_eq!(player["friendly"], true);
        assert_eq!(player["heroPowers"], serde_json::json!([]));
        assert_eq!(player["questEntities"], serde_json::json!([]));

        let opponent = &input["opponentBoard"]["player"];
        assert_eq!(opponent["hpLeft"], 40);
        assert_eq!(opponent["friendly"], false);

        let board = input["playerBoard"]["board"]
            .as_array()
            .expect("board array");
        assert_eq!(board.len(), 2, "only PLAY minions of local player");
        assert_eq!(board[0]["cardId"], "BG_MINION_A");
        assert_eq!(board[0]["health"], 3); // 5 - 2 damage
        assert_eq!(board[0]["taunt"], true);
        assert_eq!(board[0]["golden"], true);
        assert_eq!(board[1]["cardId"], "BG_MINION_B");
        assert_eq!(board[1]["divineShield"], true);
        assert_eq!(board[1]["poisonous"], false);

        let opp_board = input["opponentBoard"]["board"].as_array().unwrap();
        assert_eq!(opp_board.len(), 1);
        assert_eq!(opp_board[0]["reborn"], true);
        assert_eq!(opp_board[0]["cleave"], true);
        assert_eq!(opp_board[0]["stealth"], true);
        assert_eq!(opp_board[0]["windfury"], true);
        assert_eq!(opp_board[0]["poisonous"], true);
    }

    #[test]
    fn preserves_board_order_left_to_right() {
        let mut state = fixture();
        // Make entity 101 (pos 2) become min-taunt etc.; instead add a third
        // minion with the *lowest* zone position inserted late, to prove we
        // sort rather than rely on insertion order.
        let early = state.entities_mut().get_or_create(102);
        early.set_card_id("BG_MINION_LEFTMOST");
        early.set_tag(GameTag::CardId, CARDTYPE_MINION);
        early.set_tag(GameTag::Zone, ZONE_PLAY);
        early.set_tag(GameTag::ZonePosition, 0);
        early.set_tag(GameTag::Controller, 2);
        early.set_tag(GameTag::Health, 2);

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let order: Vec<&str> = input["playerBoard"]["board"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["cardId"].as_str().unwrap())
            .collect();
        assert_eq!(
            order,
            vec!["BG_MINION_LEFTMOST", "BG_MINION_A", "BG_MINION_B"],
            "board order must be by ZonePosition"
        );
    }

    #[test]
    fn missing_local_player_errors() {
        let blocked = {
            let mut state = GameState::new();
            state.add_player(BgPlayer {
                player_number: 5,
                ..Default::default()
            });
            state
        };
        let err = build_battle_input(&blocked, Some(5)).expect_err("no local player");
        assert_eq!(err, SimMapperError::MissingLocalPlayer);
    }

    #[test]
    fn unresolved_opponent_errors() {
        let state = fixture();
        let err = build_battle_input(&state, None).expect_err("no opponent id");
        assert_eq!(err, SimMapperError::UnresolvedOpponent);
    }

    #[test]
    fn opponent_not_found_errors() {
        let state = fixture();
        let err = build_battle_input(&state, Some(8)).expect_err("unknown player number");
        assert_eq!(err, SimMapperError::OpponentNotFound(8));
    }

    #[test]
    fn incomplate_opponent_hero_errors() {
        let mut state = fixture();
        // Opponent has no hero card id.
        let opp = state.player_by_number_mut(5).expect("opponent exists");
        opp.hero_card_id = None;
        let err = build_battle_input(&state, Some(5)).expect_err("hero card missing");
        assert!(
            matches!(
                err,
                SimMapperError::HeroIncomplete {
                    side: "opponent",
                    ..
                }
            ),
            "unexpected: {err:?}"
        );
    }

    #[test]
    fn incomplate_local_hero_entity_errors() {
        let mut state = fixture();
        if let Some(local) = state.local_player_mut() {
            local.hero_entity_id = None;
        }
        let err = build_battle_input(&state, Some(5)).expect_err("hero entity missing");
        assert!(
            matches!(err, SimMapperError::HeroIncomplete { side: "local", .. }),
            "unexpected: {err:?}"
        );
    }

    // ---- real-sidecar end-to-end ----------------------------------------
    // Needs node + cached card DB (BG_SIM_CARDS_FILE or the XDG cache).

    fn find_cached_cards_file() -> Option<std::path::PathBuf> {
        if let Some(path) = std::env::var_os("BG_SIM_CARDS_FILE") {
            let p = std::path::PathBuf::from(path);
            return if p.is_file() { Some(p) } else { None };
        }
        let xdg = std::env::var_os("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/home".into()))
                    .join(".cache")
            });
        let candidate = xdg
            .join("battlegrounds-tracker")
            .join("firestone-cards.json");
        candidate.is_file().then_some(candidate)
    }

    use std::os::unix::fs::PermissionsExt as _;

    fn node_in_path() -> Option<std::path::PathBuf> {
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("node");
            let executable = std::fs::metadata(&candidate)
                .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false);
            if executable {
                return Some(candidate);
            }
        }
        None
    }

    /// End-to-end: real GameState fixture (mapper-compatible card IDs) →
    /// mapper → real sidecar → odds log line. Skipped when node or the
    /// cached card DB is unavailable.
    #[tokio::test]
    async fn contract_mapper_to_sidecar() {
        let Some(_node) = node_in_path().filter(|n| !n.as_os_str().is_empty()) else {
            eprintln!("skipping: no node in PATH");
            return;
        };
        if find_cached_cards_file().is_none() {
            eprintln!("skipping: no cached card DB");
            return;
        }

        // Fixture with real BG card ids
        let mut state = fixture();
        let minions = [
            (
                100,
                "BG_UNG_073",
                4,
                5,
                &[GameTag::Taunt, GameTag::Premium][..],
            ),
            (200, "BG_UNG_073", 1, 7, &[GameTag::Taunt][..]),
            (101, "BG23_000", 2, 3, &[][..]),
        ];
        for (id, card, atk, hp, tags) in minions {
            let m = state.entities_mut().get_mut(id).expect("minion");
            m.set_card_id(card);
            m.set_tag(GameTag::Atk, atk);
            m.set_tag(GameTag::Health, hp);
            for t in tags {
                m.set_tag(t.clone(), 1);
            }
        }
        // Opponent hero card → real hero id for readability
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        eprintln!("mapper input: {input}");

        let mut svc = crate::services::simulator::SimulatorService::new(
            crate::services::simulator::SimulatorConfig {
                sidecar_dir: std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sidecar"),
                ..Default::default()
            },
        );
        let outcome = svc.simulate(input, 2_000).await.expect("simulate");
        eprintln!(
            "Combat odds vs OpponentTest: W {:.1}% / T {:.1}% / L {:.1}% ({} sims)",
            outcome.won_percent, outcome.tied_percent, outcome.lost_percent, 2_000
        );
        assert!(outcome.trials() > 0);
    }

    #[test]
    fn dispatch_ready_requires_viable_minions_on_both_sides() {
        let mut state = fixture();
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        assert!(is_dispatch_ready(&input), "fixture has viable minions");

        // All minions at 0 attack & 0 health -> not ready.
        for id in [100, 101, 200, 300, 301] {
            if let Some(e) = state.entities_mut().get_mut(id) {
                e.set_tag(GameTag::Atk, 0);
                e.set_tag(GameTag::Health, 0);
            }
        }
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        assert!(
            !is_dispatch_ready(&input),
            "empty boards are not dispatchable"
        );

        // Opponent board empty -> not ready.
        let mut state = fixture();
        state
            .entities_mut()
            .get_mut(200)
            .expect("opp minion")
            .set_tag(GameTag::Zone, 6);
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        assert!(
            !is_dispatch_ready(&input),
            "one-sided empty board is not dispatchable"
        );
    }

    #[test]
    fn dispatch_ready_ignores_zero_attack_minions() {
        let mut state = fixture();
        state
            .entities_mut()
            .get_mut(100)
            .expect("minion")
            .set_tag(GameTag::Atk, 0);
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        // Local side still has a viable 2-attack minion (101): ready.
        assert!(is_dispatch_ready(&input));
    }

    #[test]
    fn summary_lists_counts_stats_and_turn() {
        let state = fixture();
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let s = sim_input_summary(&input);
        assert!(s.contains("local 2 minions [BG_MINION_A 4/3]"), "{s}");
        assert!(s.contains("hpLeft local = 42"), "{s}");
        assert!(s.contains("opp 1 minions [BG_MINION_C 1/7]"), "{s}");
        assert!(s.contains("hpLeft opp = 40"), "{s}");
        assert!(s.contains("turn 7"), "{s}");
    }

    #[test]
    fn incomplete_minions_are_omitted() {
        let mut state = fixture();
        // Entity 101 loses its health tag → cannot be represented, so it
        // must be omitted rather than guessed (health defaults to 0).
        state
            .entities_mut()
            .get_mut(101)
            .expect("minion 101")
            .remove_tag(&GameTag::Health);
        let input = build_battle_input(&state, Some(5)).expect("mapper must not fail");
        let board = input["playerBoard"]["board"].as_array().unwrap();
        assert_eq!(board.len(), 1, "missing-health minion omitted, not guessed");
        assert_eq!(board[0]["cardId"], "BG_MINION_A");
    }

    // ---- enchantment merge (FIX10) ---------------------------------------

    /// Synthesizes the enchantment-entity shape seen in real Power.log
    /// sessions: an entity with CARDTYPE ENCHANTMENT, ATTACHED = host entity
    /// id, and (for stat-carrying kinds like Wax Warband / Persistent Poet
    /// player enchants) ATK/HEALTH tags holding the pending stat bonus.
    fn add_enchantment(
        state: &mut GameState,
        id: i32,
        card: &str,
        attached: i32,
        atk: i32,
        hp: i32,
    ) {
        let entities = state.entities_mut();
        let ench = entities.get_or_create(id);
        ench.set_card_id(card);
        ench.set_tag(GameTag::CardId, CARDTYPE_ENCHANTMENT);
        ench.set_tag(GameTag::Attached, attached);
        if atk > 0 {
            ench.set_tag(GameTag::Atk, atk);
        }
        if hp > 0 {
            ench.set_tag(GameTag::Health, hp);
        }
    }

    #[test]
    fn attached_enchantment_stats_merge_into_minion() {
        let mut state = fixture();
        // Real-log shape: stat-carrying enchantment attached to minion 101
        // whose own tags are still at base stats.
        add_enchantment(&mut state, 302, "TB_BaconShop_HP_037te2", 101, 2, 3);

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let board = input["playerBoard"]["board"].as_array().unwrap();
        let ma = &board[1];
        assert_eq!(ma["cardId"], "BG_MINION_B");
        // 2/3 base + enchant 2/3 = 4/6
        assert_eq!(ma["attack"], 4);
        assert_eq!(ma["health"], 6);
        // Minions without attached enchants keep their own tags.
        assert_eq!(board[0]["attack"], 4);
        assert_eq!(board[0]["health"], 3);
    }

    #[test]
    fn plain_enchantments_add_nothing() {
        let mut state = fixture();
        // Keyword-only enchant attachment (no ATK/HEALTH tags, e.g. hero
        // player enchants like TB_BaconShopBadsongE): must not distort stats.
        add_enchantment(&mut state, 303, "TB_BaconShopBadsongE", 100, 0, 0);

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let board = input["playerBoard"]["board"].as_array().unwrap();
        assert_eq!(board[0]["attack"], 4);
        assert_eq!(board[0]["health"], 3);
        // Payload is still shipped so the simulator's per-card semantics apply.
        let ench = board[0]["enchantments"].as_array().expect("enchantments");
        assert_eq!(ench.len(), 1);
        assert_eq!(ench[0]["cardId"], "TB_BaconShopBadsongE");
    }

    #[test]
    fn enchantments_are_excluded_from_the_board() {
        let mut state = fixture();
        add_enchantment(&mut state, 304, "BG29_813e", 101, 5, 5);
        // Even a HEALTH-carrying enchantment must never become a board minion.
        state
            .entities_mut()
            .get_mut(304)
            .expect("enchant")
            .set_tag(GameTag::Health, 5);

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let board = input["playerBoard"]["board"].as_array().unwrap();
        assert_eq!(board.len(), 2, "enchantment entity is not a board minion");
        for m in board {
            assert_ne!(m["cardId"], "BG29_813e");
            assert_ne!(m["cardId"], "ENCHANT_CARD");
        }
    }

    #[test]
    fn opposite_side_enchantments_do_not_leak() {
        let mut state = fixture();
        add_enchantment(&mut state, 305, "BG_BUFF_e", 200, 7, 7);

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let local = input["playerBoard"]["board"].as_array().unwrap();
        assert_eq!(local[0]["attack"], 4);
        assert_eq!(local[0]["health"], 3);
    }
}
