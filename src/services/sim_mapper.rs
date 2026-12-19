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
//! Trinkets and `globalInfo` are mapped (ACC1):
//! - Equipped trinkets (CARDTYPE BATTLEGROUND_TRINKET entities in PLAY) are
//!   shipped as the player's `trinkets` array (card id + script data) so the
//!   simulator applies start-of-combat trinket effects (e.g. "All Will
//!   Burn!" +2 ATK to all minions). The `BG30_Trinket_1st/2nd` placeholder
//!   dummies carried before trinket pickup are excluded: they have no card
//!   semantics in the simulator and would only be noise.
//! - Player-entity counters (gold spent, pirates summoned, spells cast,
//!   tavern spell buffs, ...) arrive as named/numeric tags on the PLAYER
//!   entity and are mapped into the `globalInfo` object. Only counters the
//!   log demonstrably carries are emitted; everything else stays omitted
//!   (never guessed).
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

/// `ZONE` value for secrets (the log parser's numbering: SETASIDE 5,
/// SECRET 6, REMOVEDFROMGAME 7).
const ZONE_SECRET: i32 = 6;

/// Hearthstone `CARDTYPE` enum value for minions.
const CARDTYPE_MINION: i32 = 4;

/// Hearthstone `CARDTYPE` enum value for enchantments.
const CARDTYPE_ENCHANTMENT: i32 = 6;

/// Hearthstone `CARDTYPE` enum value for battlegrounds trinkets.
const CARDTYPE_TRINKET: i32 = 44;

/// `CARDTYPE` value for heroes.
const CARDTYPE_HERO: i32 = 3;

/// `CARDTYPE` value for hero powers.
const CARDTYPE_HERO_POWER: i32 = 10;

/// Trinket placeholder dummies present on the player entity from game start
/// until trinket pickup (turn 6/9). They have no simulator semantics.
const TRINKET_PLACEHOLDERS: [&str; 2] = ["BG30_Trinket_1st", "BG30_Trinket_2nd"];

/// Player-entity counters mapped into the simulator `globalInfo` object:
/// `(numeric tag id, log tag name, simulator field)`.
///
/// Power.log writes these tags either numerically (`tag=3685`) or by name
/// (`tag=NUM_SPELLS_PLAYED_THIS_GAME`), and our entity store keeps both
/// forms as distinct `GameTag::Unknown` keys, so both are looked up.
/// Only entries the log actually carries produce output; the table itself
/// is verified against the sidecar's `BgsPlayerGlobalInfo` type (ticket 01).
const GLOBAL_INFO_COUNTERS: &[(&str, &str, &str)] = &[
    ("1844", "BACON_BLOODGEMBUFFATKVALUE", "BloodGemAttackBonus"),
    (
        "2827",
        "BACON_BLOODGEMBUFFHEALTHVALUE",
        "BloodGemHealthBonus",
    ),
    ("4567", "BACON_PIRATE_BUFFATKVALUE", "PirateAttackBonus"),
    ("4568", "BACON_PIRATE_BUFFHEALTHVALUE", "PirateHealthBuff"),
    (
        "4002",
        "BACON_ELEMENTAL_BUFFATKVALUE",
        "ElementalAttackBuff",
    ),
    (
        "4001",
        "BACON_ELEMENTAL_BUFFHEALTHVALUE",
        "ElementalHealthBuff",
    ),
    ("4468", "BACON_VOLUMIZER_ATTACK_BUFF", "VolumizerAttackBuff"),
    ("4469", "BACON_VOLUMIZER_HEALTH_BUFF", "VolumizerHealthBuff"),
    (
        "3962",
        "BACON_BEASTS_SUMMONED_THIS_GAME",
        "BeastsSummonedThisGame",
    ),
    (
        "3685",
        "BACON_PIRATES_SUMMONED_THIS_GAME",
        "PiratesSummonedThisGame",
    ),
    (
        "2358",
        "BACON_PIRATES_PLAYED_THIS_GAME",
        "PiratesPlayedThisGame",
    ),
    (
        "3670",
        "BACON_NUM_MAGNETIZE_THIS_GAME",
        "MagnetizedThisGame",
    ),
    ("4212", "BACON_GOLD_SPENT_THIS_GAME", "GoldSpentThisGame"),
    (
        "4652",
        "BACON_MRRGLTON_PLAYED_THIS_GAME",
        "MrrgltonsPlayedThisGame",
    ),
    (
        "4665",
        "BACON_BACK_TO_BACK_CAST_THIS_GAME",
        "BackToBackCastThisGame",
    ),
    ("1780", "NUM_SPELLS_PLAYED_THIS_GAME", "SpellsCastThisGame"),
    (
        "3989",
        "TAVERN_SPELL_ATTACK_INCREASE",
        "TavernSpellAttackBuff",
    ),
    (
        "3990",
        "TAVERN_SPELL_HEALTH_INCREASE",
        "TavernSpellHealthBuff",
    ),
    (
        "4639",
        "DEATHRATTLES_TRIGGERED_THIS_GAME",
        "DeathrattlesTriggeredThisGame",
    ),
    (
        "3873",
        "BATTLECRIES_TRIGGERED_THIS_GAME",
        "BattlecriesTriggeredThisGame",
    ),
    ("3088", "TAVERN_SPELLS_PLAYED_THIS_GAME", "TavernSpellsCastThisGame"),
    (
        "2717",
        "NUM_FRIENDLY_MINIONS_THAT_DIED_LAST_TURN",
        "FriendlyMinionsDeadLastCombat",
    ),
    (
        "4799",
        "BACON_GOLDEN_MINIONS_PLAYED_THIS_GAME",
        "GoldenMinionsPlayedThisGame",
    ),
    ("4768", "CARDS_DISCARDED_THIS_GAME", "CardsDiscardedThisGame"),
];

/// Per-game buffs the game keeps on enchantments attached to the player
/// (not as player tags): `(card id, globalInfo field for script data 1,
/// field for script data 2)`. Card ids from the simulator's own table; the
/// same list HDT reads.
const PLAYER_ENCHANT_COUNTERS: &[(&str, &str, Option<&str>)] = &[
    ("BG25_011pe", "UndeadAttackBonus", Some("UndeadHealthBonus")),
    ("BG26_159pe", "BloodGemAttackBonus", Some("BloodGemHealthBonus")),
    ("BG25_008pe", "EternalKnightsDeadThisGame", None),
    ("BG31_808pe", "BeetleAttackBuff", Some("BeetleHealthBuff")),
    ("BG34_402pe", "WhelpAttackBuff", Some("WhelpHealthBuff")),
    ("BG33_112pe", "HauntedCarapaceAttackBonus", Some("HauntedCarapaceHealthBonus")),
    ("BG36_305pe", "GrowingOozeAttackBuff", Some("GrowingOozeHealthBuff")),
    ("BG31_852e", "MutatedLasherAttackBuff", Some("MutatedLasherHealthBuff")),
    ("BG26_537pe", "FrostlingBonus", None),
    ("BG26_502pe", "DeepBluesPlayed", None),
    ("BGDUO31_208pe", "SanlaynScribesDeadThisGame", None),
    ("BG_TTN_401pe", "AstralAutomatonsSummonedThisGame", None),
    ("BGS_018pe", "GoldrinnBuffAtk", Some("GoldrinnBuffHealth")),
    ("BG34_Giant_362pe", "GoldrinnBuffAtk", Some("GoldrinnBuffHealth")),
];

/// The enchantment the game puts on the opponent side's player entity at
/// every fight, carrying that opponent's per-game counters and tier (their
/// own entity's tags can be stale, e.g. for a ghost).
const TAG_TRANSFER: &str = "Bacon_TagTransferPlayerE";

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

/// Emit the sidecar `enchantments` payload for every enchantment entity
/// attached to `host_id` (as Firestone sends them: card id, the entity that
/// made it, and its script data). The simulator needs them to know which
/// effects a minion carries (extra deathrattles, Blood Gems, ...) and to not
/// add aura buffs a second time: it re-applies an aura to any minion that
/// lacks the aura's enchantment.
fn enchantments_payload(state: &GameState, host_id: i32) -> Vec<serde_json::Value> {
    state
        .entities()
        .find(|e| {
            e.get_tag(GameTag::CardId) == Some(CARDTYPE_ENCHANTMENT)
                && e.get_tag(GameTag::Attached) == Some(host_id)
                && e.card_id().is_some_and(|c| !c.is_empty())
        })
        .map(|e| {
            serde_json::json!({
                "cardId": e.card_id().unwrap_or(""),
                "originEntityId": unknown_tag(e, "313", "CREATOR").unwrap_or(0),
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

/// Look up a possibly-unknown tag on an entity by its raw numeric id and
/// log name (the two forms Power.log uses; both are stored as distinct
/// `GameTag::Unknown` keys).
fn unknown_tag(entity: &Entity, numeric_id: &str, name: &str) -> Option<i32> {
    entity
        .get_tag(GameTag::Unknown(numeric_id.into()))
        .or_else(|| entity.get_tag(GameTag::Unknown(name.into())))
}

/// Serialize the equipped trinkets of one player into the sidecar
/// `trinkets` payload: CARDTYPE BATTLEGROUND_TRINKET entities in PLAY
/// controlled by this player. Placeholder dummies (`BG30_Trinket_1st/2nd`)
/// are excluded; entities without a card id are skipped. Script data slots
/// are shipped when present (`TAG_SCRIPT_DATA_NUM_1/2/6`).
fn trinkets_payload(state: &GameState, controller: i32) -> Vec<serde_json::Value> {
    state
        .entities()
        .find(|e| {
            e.zone() == Some(ZONE_PLAY)
                && e.controller() == Some(controller)
                && e.get_tag(GameTag::CardId) == Some(CARDTYPE_TRINKET)
                && e.card_id()
                    .is_some_and(|c| !TRINKET_PLACEHOLDERS.contains(&c))
        })
        .filter_map(|e| {
            let card_id = e.card_id()?;
            let mut trinket = serde_json::json!({
                "cardId": card_id,
                "entityId": e.id(),
                "scriptDataNum1": e.get_tag(GameTag::ScriptDataNum1).unwrap_or(0),
                "scriptDataNum2": e.get_tag(GameTag::ScriptDataNum2).unwrap_or(0),
            });
            if let Some(num6) = e.get_tag(GameTag::Unknown("TAG_SCRIPT_DATA_NUM_6".into())) {
                trinket["scriptDataNum6"] = serde_json::json!(num6);
            }
            Some(trinket)
        })
        .collect()
}

/// The player's hero power(s) in the shape the simulator takes (as
/// Firestone sends them): several heroes' powers act in combat, and some
/// keep their state in the script data (e.g. a size or a stored minion).
/// The newest copy wins: the game makes a fresh one for the fight.
fn hero_powers_payload(state: &GameState, controller: i32) -> Vec<serde_json::Value> {
    let mut powers: Vec<&Entity> = state
        .entities()
        .find(|e| {
            e.zone() == Some(ZONE_PLAY)
                && e.controller() == Some(controller)
                && e.get_tag(GameTag::CardId) == Some(CARDTYPE_HERO_POWER)
                && e.card_id().is_some_and(|c| !c.is_empty())
        })
        .collect();
    powers.sort_by_key(|e| std::cmp::Reverse(e.id()));
    let mut seen = std::collections::HashSet::new();
    powers
        .into_iter()
        .filter(|e| seen.insert(e.card_id().unwrap_or_default().to_string()))
        .filter_map(|e| {
            let tag = |name: &str| e.get_tag(GameTag::Unknown(name.into())).unwrap_or(0);
            Some(serde_json::json!({
                "cardId": e.card_id()?,
                "entityId": e.id(),
                "used": unknown_tag(e, "43", "EXHAUSTED") == Some(1),
                "info": e.get_tag(GameTag::ScriptDataNum1).unwrap_or(0),
                "info2": e.get_tag(GameTag::ScriptDataNum2).unwrap_or(0),
                "info3": tag("TAG_SCRIPT_DATA_NUM_3"),
                "info4": tag("TAG_SCRIPT_DATA_NUM_4"),
                "info5": tag("TAG_SCRIPT_DATA_NUM_5"),
                "info6": tag("TAG_SCRIPT_DATA_NUM_6"),
            }))
        })
        .collect()
}

/// Where one side's player-level state lives during a fight.
struct PlayerSources<'a> {
    /// Carries the counter tags: your player entity, or for the opponent
    /// the tag-transfer enchantment of this fight.
    counters: Option<&'a Entity>,
    /// The player entity the per-game buff enchantments are attached to.
    player_entity: Option<EntityId>,
}

fn player_sources<'a>(state: &'a GameState, player: &BgPlayer, controller: i32, friendly: bool) -> PlayerSources<'a> {
    if friendly {
        return PlayerSources {
            counters: state.entities().get(player.entity_id),
            player_entity: Some(player.entity_id).filter(|id| *id > 0),
        };
    }
    // The newest transfer under the opponent's controller is this fight's.
    let transfer = state
        .entities()
        .find(|e| e.card_id() == Some(TAG_TRANSFER) && e.controller() == Some(controller) && e.zone() == Some(ZONE_PLAY))
        .max_by_key(|e| e.id());
    // Without a transfer (older logs), their own player entity.
    let own = Some(player.entity_id).filter(|id| *id > 0);
    PlayerSources {
        counters: transfer.or_else(|| own.and_then(|id| state.entities().get(id))),
        player_entity: transfer.and_then(|t| t.get_tag(GameTag::Attached)).or(own),
    }
}

/// Enchantments attached to a player entity (in play). For the opponent
/// only the ones made for this fight: the opponent side's player entity is
/// shared by every opponent.
fn player_enchantments(state: &GameState, player_entity: EntityId, friendly: bool) -> Vec<&Entity> {
    state
        .entities()
        .find(|e| {
            e.get_tag(GameTag::Attached) == Some(player_entity)
                && e.zone() == Some(ZONE_PLAY)
                && e.get_tag(GameTag::CardId) == Some(CARDTYPE_ENCHANTMENT)
                && e.card_id().is_some_and(|c| !c.is_empty() && c != TAG_TRANSFER)
                && (friendly || state.combat_entity_floor().is_none_or(|floor| e.id() > floor))
        })
        .collect()
}

/// Build the `globalInfo` object for one player: the counter tags (see
/// [`GLOBAL_INFO_COUNTERS`]) plus the buffs kept on player enchantments
/// (see [`PLAYER_ENCHANT_COUNTERS`]). Returns `None` when there are none.
fn global_info(src: &PlayerSources, enchants: &[&Entity]) -> Option<serde_json::Value> {
    let mut info = serde_json::Map::new();
    if let Some(entity) = src.counters {
        for (numeric_id, name, field) in GLOBAL_INFO_COUNTERS {
            if let Some(value) = unknown_tag(entity, numeric_id, name).filter(|v| *v != 0) {
                info.insert((*field).to_string(), serde_json::json!(value));
            }
        }
    }
    for e in enchants {
        let Some((_, f1, f2)) = PLAYER_ENCHANT_COUNTERS.iter().find(|(id, _, _)| e.card_id() == Some(id)) else { continue };
        let sd = [e.get_tag(GameTag::ScriptDataNum1).unwrap_or(0), e.get_tag(GameTag::ScriptDataNum2).unwrap_or(0)];
        for (field, v) in [(Some(*f1), sd[0]), (*f2, sd[1])] {
            let Some(field) = field else { continue };
            if v == 0 {
                continue;
            }
            // Blood Gems: the player tags and the enchantment can both say;
            // take the larger (as HDT). Goldrinn: several enchantments add up.
            let old = info.get(field).and_then(|x| x.as_i64()).unwrap_or(0);
            let new = if field.starts_with("Goldrinn") { old + i64::from(v) } else { old.max(i64::from(v)) };
            info.insert(field.to_string(), serde_json::json!(new));
        }
    }
    (!info.is_empty()).then_some(serde_json::Value::Object(info))
}

/// HEALTH + ARMOR − DAMAGE of a hero entity.
fn hero_hp(hero: &Entity) -> Option<i32> {
    let health = hero.get_tag(GameTag::Health)?;
    let armor = hero.get_tag(GameTag::Armor).unwrap_or(0);
    Some(health + armor - hero.get_tag(GameTag::Damage).unwrap_or(0))
}

/// Serialize one minion entity into the sidecar `BoardEntity` shape, the
/// way HDT and Firestone read it: attack = ATK, health = HEALTH - DAMAGE,
/// max health = HEALTH (the tags already include every buff), keywords and
/// the script data slots some cards keep their state in.
///
/// Returns `None` for entities we cannot represent (no card id, no health
/// tag) — omitted rather than guessed.
fn minion_value(entity: &Entity) -> Option<serde_json::Value> {
    let card_id = entity.card_id()?;
    let max_health = entity.get_tag(GameTag::Health)?;
    let damage = entity.get_tag(GameTag::Damage).unwrap_or(0);
    let tag = |id: &str, name: &str| unknown_tag(entity, id, name).unwrap_or(0);
    // WINDFURY 3 is mega-windfury (the simulator has one flag for both).
    let windfury = entity.get_tag(GameTag::Windfury).unwrap_or(0) > 0 || tag("1207", "MEGA_WINDFURY") > 0;
    // A minion can carry several divine shields.
    let shields = entity.get_tag(GameTag::DivineShield).unwrap_or(0);
    let mut m = serde_json::json!({
        "entityId": entity.id(),
        "cardId": card_id,
        "attack": entity.attack(),
        "health": (max_health - damage).max(0),
        "maxHealth": max_health,
        "golden": entity.is_golden(),
        "taunt": entity.has_tag(GameTag::Taunt),
        "divineShield": shields > 0,
        "poisonous": entity.has_tag(GameTag::Poisonous),
        "venomous": entity.has_tag(GameTag::Venomous),
        "windfury": windfury,
        "reborn": entity.has_tag(GameTag::Reborn),
        "cleave": entity.has_tag(GameTag::Cleave),
        "stealth": entity.has_tag(GameTag::Stealth),
        "resilient": tag("4983", "KEYWORD_RESILIENT") > 0,
        "scriptDataNum1": entity.get_tag(GameTag::ScriptDataNum1).unwrap_or(0),
        "scriptDataNum2": entity.get_tag(GameTag::ScriptDataNum2).unwrap_or(0),
        "scriptDataNum3": tag("2889", "TAG_SCRIPT_DATA_NUM_3"),
        "scriptDataNum4": tag("2919", "TAG_SCRIPT_DATA_NUM_4"),
        "scriptDataNum5": tag("2920", "TAG_SCRIPT_DATA_NUM_5"),
        "scriptDataNum6": tag("2921", "TAG_SCRIPT_DATA_NUM_6"),
    });
    if shields > 1 {
        m["extraDivineShieldCharges"] = serde_json::json!(shields - 1);
    }
    Some(m)
}

/// The minion's health as the simulator would get it: HEALTH − DAMAGE,
/// floored at 0 (same formula as [`minion_value`]), so "dead" here means
/// exactly "would be sent with 0 health".
fn mapped_health(entity: &Entity, _state: &GameState) -> i32 {
    (entity.get_tag(GameTag::Health).unwrap_or(0) - entity.get_tag(GameTag::Damage).unwrap_or(0)).max(0)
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
        // Their fight board is made of new entities created at combat start;
        // older ones under the same controller are Bob's shop, still on the
        // table for a moment (it was being sent as their board).
        .filter(|e| friendly || state.combat_entity_floor().is_none_or(|floor| e.id() > floor))
        // Dead minions must not reach the simulator: at combat start this is
        // a no-op (nothing is damaged yet); mid-combat (rerun path) dead
        // minions linger in ZONE_PLAY for a while with DAMAGE >= HEALTH.
        .filter(|e| mapped_health(e, state) > 0)
        .map(|e| (e.get_tag(GameTag::ZonePosition).unwrap_or(i32::MAX), e))
        .collect();
    minions.sort_by_key(|(pos, _)| *pos);

    let board: Vec<serde_json::Value> = minions
        .iter()
        .filter_map(|(_, e)| {
            minion_value(e).map(|mut m| {
                let payload = enchantments_payload(state, e.id());
                if !payload.is_empty() {
                    m["enchantments"] = serde_json::Value::Array(payload);
                }
                m
            })
        })
        .collect();

    let src = player_sources(state, player, controller, friendly);
    // Your hero entity is kept up to date. The opponent's tracked hero can be
    // stale (its tier reads 0); their hero copy in play for this fight isn't.
    let hero = if friendly {
        state.entities().get(hero_entity_id)
    } else {
        state
            .entities()
            .find(|e| {
                e.get_tag(GameTag::CardId) == Some(CARDTYPE_HERO)
                    && e.zone() == Some(ZONE_PLAY)
                    && e.controller() == Some(controller)
            })
            .max_by_key(|e| e.id())
            .or_else(|| state.entities().get(hero_entity_id))
    };
    // Tier (PLAYER_TECH_LEVEL): for the opponent this fight's transfer first,
    // then the hero; the tracked value is the last resort.
    let from_hero = hero.and_then(|h| h.get_tag(GameTag::PlayerTechLevel));
    let from_src = src.counters.and_then(|c| c.get_tag(GameTag::PlayerTechLevel));
    let tier = if friendly { from_hero.or(from_src) } else { from_src.or(from_hero) }
        .filter(|t| (1..=7).contains(t))
        .unwrap_or(player.tavern_tier);
    let hp_left = hero.and_then(hero_hp).unwrap_or_else(|| player.effective_health());
    let enchants = src.player_entity.map(|p| player_enchantments(state, p, friendly)).unwrap_or_default();

    Ok(serde_json::json!({
        "player": {
            "cardId": hero_card_id,
            "hpLeft": hp_left,
            "tavernTier": tier,
            "heroPowers": [],
            "questEntities": [],
            "friendly": friendly,
            "entityId": hero_entity_id,
        },
        "board": board,
    }))
    .map(|mut value| {
        if !enchants.is_empty() {
            value["player"]["enchantments"] = serde_json::Value::Array(
                enchants
                    .iter()
                    .map(|e| {
                        serde_json::json!({
                            "cardId": e.card_id().unwrap_or(""),
                            "originEntityId": unknown_tag(e, "313", "CREATOR").unwrap_or(0),
                            "tagScriptDataNum1": e.get_tag(GameTag::ScriptDataNum1).unwrap_or(0),
                            "tagScriptDataNum2": e.get_tag(GameTag::ScriptDataNum2).unwrap_or(0),
                            "timing": 0,
                        })
                    })
                    .collect(),
            );
        }
        let powers = hero_powers_payload(state, controller);
        if let Some(first) = powers.first() {
            value["player"]["heroPowerId"] = first["cardId"].clone();
            value["player"]["heroPowerEntityId"] = first["entityId"].clone();
            value["player"]["heroPowerUsed"] = first["used"].clone();
            value["player"]["heroPowerInfo"] = first["info"].clone();
            value["player"]["heroPowerInfo2"] = first["info2"].clone();
            value["player"]["heroPowers"] = serde_json::Value::Array(powers);
        }
        let trinkets = trinkets_payload(state, controller);
        if !trinkets.is_empty() {
            value["player"]["trinkets"] = serde_json::Value::Array(trinkets);
        }
        if let Some(global) = global_info(&src, &enchants) {
            value["player"]["globalInfo"] = global;
        }
        value
    })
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

    let player_board = board_info(state, player, true)?;
    // The opponent side by their own controller; in combat, when that
    // finds nothing (a dead player's ghost fights with a different hero and
    // controller), every minion in play that isn't yours is theirs.
    let mut opponent_board = match board_info(state, opponent, false) {
        Ok(b) if b["board"].as_array().is_some_and(|m| !m.is_empty()) => b,
        other => match combat_opponent_fallback(state, player, opponent) {
            Some(b) => b,
            None => other?,
        },
    };
    // The opponent's secrets aren't known until they trigger (and so aren't
    // simulated); count them so the odds can say they may be off. Yours are
    // known and go in.
    if let Some(ctrl) = board_controller(state, &opponent_board) {
        let hidden = secrets_of(state, ctrl).filter(|e| e.card_id().is_none_or(str::is_empty)).count();
        if hidden > 0 {
            opponent_board["hiddenSecrets"] = serde_json::json!(hidden);
        }
    }
    let mut player_board = player_board;
    if let Some(ctrl) = controller_id(state, player) {
        let mine: Vec<serde_json::Value> = secrets_of(state, ctrl).filter_map(secret_value).collect();
        if !mine.is_empty() {
            player_board["secrets"] = serde_json::Value::Array(mine);
        }
    }
    Ok(serde_json::json!({
        "playerBoard": player_board,
        "opponentBoard": opponent_board,
        "gameState": game_state_payload(state),
    }))
}

/// The controller of a board's minions.
fn board_controller(state: &GameState, board: &serde_json::Value) -> Option<i32> {
    board["board"][0]["entityId"]
        .as_i64()
        .and_then(|id| state.entities().get(id as i32))
        .and_then(Entity::controller)
}

/// A player's secrets: entities in the secret zone, minus the game's own
/// bookkeeping entity kept there (the deity tracker).
fn secrets_of(state: &GameState, controller: i32) -> impl Iterator<Item = &Entity> {
    state.entities().find(move |e| {
        e.zone() == Some(ZONE_SECRET)
            && e.controller() == Some(controller)
            && !e.card_id().is_some_and(|c| c.starts_with("BG_OldGod"))
    })
}

/// A known secret in the simulator's shape.
fn secret_value(e: &Entity) -> Option<serde_json::Value> {
    let card_id = e.card_id().filter(|c| !c.is_empty())?;
    Some(serde_json::json!({
        "entityId": e.id(),
        "cardId": card_id,
        "scriptDataNum1": e.get_tag(GameTag::ScriptDataNum1).unwrap_or(0),
        "scriptDataNum2": e.get_tag(GameTag::ScriptDataNum2).unwrap_or(0),
    }))
}

/// The opponent's secrets that are known by now (revealed during the
/// fight), for re-running a fight's starting snapshot with them.
pub fn opponent_revealed_secrets(state: &GameState, input: &serde_json::Value) -> Vec<serde_json::Value> {
    let Some(ctrl) = board_controller(state, &input["opponentBoard"]) else { return Vec::new() };
    secrets_of(state, ctrl).filter_map(secret_value).collect()
}

/// The lobby around the fight: turn, the tribes in the lobby (random
/// summons pick from these; without them every tribe is possible) and the
/// anomaly. The anomaly goes as its dbf id; the sidecar turns it into the
/// card id the simulator takes.
fn game_state_payload(state: &GameState) -> serde_json::Value {
    let mut gs = serde_json::json!({ "currentTurn": state.bg_turn() });
    let live = crate::services::minion_pool::live();
    if let Some(tribes) = live.known_tribes() {
        let ids: Vec<i32> = tribes.iter().map(|t| t.race_id()).collect();
        if !ids.is_empty() {
            gs["validTribes"] = serde_json::json!(ids);
        }
    }
    if let Some(anomaly) = state
        .entities()
        .get(1)
        .and_then(|g| unknown_tag(g, "2897", "BACON_GLOBAL_ANOMALY_DBID"))
        .filter(|d| *d > 0)
    {
        gs["anomalyDbfId"] = serde_json::json!(anomaly);
    }
    if let Some(cap) = damage_cap(state, live.duos) {
        gs["damageCap"] = serde_json::json!(cap);
    }
    gs
}

/// The game's own combat damage cap right now, solos only: 5, then 10, then
/// 15, and 0 (no cap) once it's switched off with four players left. None
/// when the game hasn't said (or in Duos), and the damage stays uncapped.
fn damage_cap(state: &GameState, duos: bool) -> Option<i32> {
    if duos {
        return None;
    }
    let game = state.entities().get(1)?;
    let tag = |name: &str| game.get_tag(GameTag::Unknown(name.into()));
    if tag("BACON_COMBAT_DAMAGE_CAP_ENABLED") == Some(0) {
        return Some(0);
    }
    tag("BACON_COMBAT_DAMAGE_CAP").filter(|c| *c > 0)
}

/// The opponent's board during combat without knowing their controller:
/// every minion in play not controlled by you. None outside combat or when
/// there's nothing.
fn combat_opponent_fallback(state: &GameState, local: &BgPlayer, opponent: &BgPlayer) -> Option<serde_json::Value> {
    if state.phase() != crate::core::game_state::BgPhase::Combat {
        return None;
    }
    let mine = controller_id(state, local)?;
    let mut minions: Vec<(i32, &Entity)> = state
        .entities()
        .find(|e| {
            e.zone() == Some(ZONE_PLAY)
                && e.controller().is_some_and(|c| c != mine)
                && state.combat_entity_floor().is_none_or(|floor| e.id() > floor)
                && e.get_tag(GameTag::CardId) == Some(CARDTYPE_MINION)
                && e.get_tag(GameTag::Health).is_some()
        })
        .filter(|e| mapped_health(e, state) > 0)
        .map(|e| (e.get_tag(GameTag::ZonePosition).unwrap_or(i32::MAX), e))
        .collect();
    if minions.is_empty() {
        return None;
    }
    minions.sort_by_key(|(pos, _)| *pos);
    let board: Vec<serde_json::Value> = minions
        .iter()
        .filter_map(|(_, e)| {
            minion_value(e).map(|mut m| {
                let payload = enchantments_payload(state, e.id());
                if !payload.is_empty() {
                    m["enchantments"] = serde_json::Value::Array(payload);
                }
                m
            })
        })
        .collect();
    let hero = opponent.hero_card_id.clone().unwrap_or_else(|| "TB_BaconShop_HERO_KelThuzad".to_string());
    Some(serde_json::json!({
        "player": {
            "cardId": hero,
            "hpLeft": opponent.effective_health(),
            "tavernTier": opponent.tavern_tier,
            "heroPowers": [],
            "questEntities": [],
            "friendly": false,
            "entityId": opponent.hero_entity_id.unwrap_or(0),
        },
        "board": board,
    }))
}

/// Compact one-line summary of a built sim input for the dispatch debug
/// line. Makes live mismatch reports diagnosable from the tracker log alone:
/// minion counts, first card id + its stats per side, hero hp, trinket
/// count, and the turn.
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
        if let Some(trinkets) = players["trinkets"].as_array() {
            let ids: Vec<&str> = trinkets
                .iter()
                .filter_map(|t| t["cardId"].as_str())
                .collect();
            summary.push_str(&format!(", trinkets [{}]", ids.join(",")));
        }
        if let Some(global) = players["globalInfo"].as_object() {
            let keys: Vec<&str> = global.keys().map(String::as_str).collect();
            summary.push_str(&format!(", globalInfo [{}]", keys.join(",")));
        }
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
        // More than 7 minions can't be a real board (two boards mixed up).
        if input[board]["board"].as_array().is_some_and(|m| m.len() > 7) {
            return false;
        }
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

    /// The game's own damage cap goes to the simulator: 5/10/15, then none
    /// with four players left; nothing when the game hasn't said, or in Duos.
    #[test]
    fn damage_cap_follows_the_game() {
        let mut state = fixture();
        assert_eq!(damage_cap(&state, false), None);
        let game = state.entities_mut().get_or_create(1);
        game.set_tag(GameTag::Unknown("BACON_COMBAT_DAMAGE_CAP_ENABLED".into()), 1);
        game.set_tag(GameTag::Unknown("BACON_COMBAT_DAMAGE_CAP".into()), 10);
        assert_eq!(damage_cap(&state, false), Some(10));
        assert_eq!(damage_cap(&state, true), None);
        let game = state.entities_mut().get_or_create(1);
        game.set_tag(GameTag::Unknown("BACON_COMBAT_DAMAGE_CAP_ENABLED".into()), 0);
        assert_eq!(damage_cap(&state, false), Some(0));
    }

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

    // ---- mid-combat rerun validity (ACC2) --------------------------------

    /// Mid-combat state: dead minions still linger in ZONE PLAY with
    /// DAMAGE >= HEALTH until their graveyard scrub. They must be excluded
    /// from mapped boards — at combat start this is a no-op.
    #[test]
    fn dead_minions_are_excluded_from_boards() {
        let mut state = fixture();
        let entities = state.entities_mut();
        // Local minion 101: 5 damage on 3 health -> dead, but still PLAY.
        entities
            .get_mut(101)
            .expect("minion 101")
            .set_tag(GameTag::Damage, 5);
        // Also prove the merged-health path: minion 200 would only be dead
        // after the enchant merge is included in the health computation.
        state
            .entities_mut()
            .get_mut(200)
            .expect("minion 200")
            .set_tag(GameTag::Damage, 7); // 7 health - 7 damage = 0

        let input = build_battle_input(&state, Some(5)).expect("mapper must succeed");
        let local = input["playerBoard"]["board"].as_array().unwrap();
        assert_eq!(
            local.len(),
            1,
            "dead local minion excluded from the rerun board"
        );
        assert_eq!(local[0]["cardId"], "BG_MINION_A");
        let opp = input["opponentBoard"]["board"].as_array().unwrap();
        assert!(opp.is_empty(), "0-health opponent minion excluded");

        // An all-dead state is not dispatch-ready (reruns are gated).
        assert!(!is_dispatch_ready(&input));
    }

    #[test]
    fn badly_damaged_but_alive_minions_stay_on_the_board() {
        let mut state = fixture();
        // Local minion 101: 3 health, 2 damage -> 1 health left, still alive.
        state
            .entities_mut()
            .get_mut(101)
            .expect("minion 101")
            .set_tag(GameTag::Damage, 2);

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let local = input["playerBoard"]["board"].as_array().unwrap();
        assert_eq!(local.len(), 2);
        assert_eq!(local[1]["health"], 1);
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
        let mut state = fixture();
        add_trinket(&mut state, 410, 2, "BG30_MagicItem_426", 3);
        state
            .entities_mut()
            .get_or_create(2)
            .set_tag(GameTag::Unknown("4212".into()), 12);
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let s = sim_input_summary(&input);
        assert!(s.contains("local 2 minions [BG_MINION_A 4/3]"), "{s}");
        assert!(s.contains("hpLeft local = 42"), "{s}");
        assert!(s.contains("opp 1 minions [BG_MINION_C 1/7]"), "{s}");
        assert!(s.contains("hpLeft opp = 40"), "{s}");
        assert!(s.contains("trinkets [BG30_MagicItem_426]"), "{s}");
        assert!(s.contains("globalInfo [GoldSpentThisGame]"), "{s}");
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

    // ---- trinkets + globalInfo (ACC1) ------------------------------------

    /// Adds a trinket entity in the real-log shape: CARDTYPE
    /// BATTLEGROUND_TRINKET (44), zone PLAY, controller = player entity id,
    /// real card id + script data tags.
    fn add_trinket(state: &mut GameState, id: i32, controller: i32, card: &str, num1: i32) {
        let entities = state.entities_mut();
        let t = entities.get_or_create(id);
        t.set_card_id(card);
        t.set_tag(GameTag::CardId, CARDTYPE_TRINKET);
        t.set_tag(GameTag::Zone, ZONE_PLAY);
        t.set_tag(GameTag::Controller, controller);
        t.set_tag(GameTag::ScriptDataNum1, num1);
    }

    #[test]
    fn equipped_trinkets_are_mapped() {
        let mut state = fixture();
        add_trinket(&mut state, 400, 2, "BG30_MagicItem_426", 24);
        // Opponent trinket, different controller.
        add_trinket(&mut state, 401, 3, "BG30_MagicItem_841", 5);
        // Placeholder dummy on the local player must be excluded.
        add_trinket(&mut state, 402, 2, "BG30_Trinket_1st", 3);
        // A trinket in the graveyard / setaside must be excluded.
        add_trinket(&mut state, 403, 2, "BG30_MagicItem_430", 1);
        state
            .entities_mut()
            .get_mut(403)
            .expect("trinket 403")
            .set_tag(GameTag::Zone, 5); // SETASIDE

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let trinkets = input["playerBoard"]["player"]["trinkets"]
            .as_array()
            .expect("local trinkets");
        assert_eq!(trinkets.len(), 1, "placeholder + non-PLAY excluded");
        assert_eq!(trinkets[0]["cardId"], "BG30_MagicItem_426");
        assert_eq!(trinkets[0]["scriptDataNum1"], 24);

        let opp = input["opponentBoard"]["player"]["trinkets"]
            .as_array()
            .expect("opp trinkets");
        assert_eq!(opp.len(), 1);
        assert_eq!(opp[0]["cardId"], "BG30_MagicItem_841");
    }

    #[test]
    fn trinkets_omitted_when_none_equipped() {
        let state = fixture();
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        assert!(input["playerBoard"]["player"].get("trinkets").is_none());
        assert!(input["opponentBoard"]["player"].get("trinkets").is_none());
    }

    #[test]
    fn global_info_counters_are_mapped_from_player_entity() {
        let mut state = fixture();
        // Real-log shapes: numeric tag on the local player entity (2),
        // named tag on the opponent player entity (3).
        state
            .entities_mut()
            .get_or_create(2)
            .set_tag(GameTag::Unknown("3685".into()), 5); // PiratesSummonedThisGame
        state
            .entities_mut()
            .get_or_create(3)
            .set_tag(GameTag::Unknown("NUM_SPELLS_PLAYED_THIS_GAME".into()), 7);

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let local = &input["playerBoard"]["player"]["globalInfo"];
        assert_eq!(local["PiratesSummonedThisGame"], 5);
        let opp = &input["opponentBoard"]["player"]["globalInfo"];
        assert_eq!(opp["SpellsCastThisGame"], 7);
    }

    #[test]
    fn opponent_counters_come_from_the_fight_transfer() {
        let mut state = fixture();
        // Stale value on the opponent's own entity…
        state.entities_mut().get_or_create(3).set_tag(GameTag::Unknown("3088".into()), 2);
        // …and this fight's transfer enchantment under their controller,
        // attached to the opponent side's player entity, with a per-game
        // buff enchantment next to it.
        let opp_ctrl = state.entities().get(200).and_then(Entity::controller).unwrap_or(3);
        let t = state.entities_mut().get_or_create(900);
        t.set_card_id("Bacon_TagTransferPlayerE");
        t.set_tag(GameTag::CardId, CARDTYPE_ENCHANTMENT);
        t.set_tag(GameTag::Controller, opp_ctrl);
        t.set_tag(GameTag::Zone, ZONE_PLAY);
        t.set_tag(GameTag::Attached, 3);
        t.set_tag(GameTag::Unknown("3088".into()), 9);
        t.set_tag(GameTag::PlayerTechLevel, 5);
        let u = state.entities_mut().get_or_create(901);
        u.set_card_id("BG25_011pe");
        u.set_tag(GameTag::CardId, CARDTYPE_ENCHANTMENT);
        u.set_tag(GameTag::Zone, ZONE_PLAY);
        u.set_tag(GameTag::Attached, 3);
        u.set_tag(GameTag::ScriptDataNum1, 8);

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let opp = &input["opponentBoard"]["player"];
        assert_eq!(opp["globalInfo"]["TavernSpellsCastThisGame"], 9);
        assert_eq!(opp["globalInfo"]["UndeadAttackBonus"], 8);
        assert_eq!(opp["tavernTier"], 5);
    }

    #[test]
    fn secrets_known_and_hidden() {
        let mut state = fixture();
        let mut add = |id: i32, card: Option<&str>, ctrl: i32| {
            let e = state.entities_mut().get_or_create(id);
            if let Some(c) = card {
                e.set_card_id(c);
            }
            e.set_tag(GameTag::Zone, ZONE_SECRET);
            e.set_tag(GameTag::Controller, ctrl);
        };
        add(950, Some("BG_OldGod"), 3); // the game's deity tracker: not a secret
        add(951, None, 3); // opponent's secret, not revealed
        add(952, Some("BG34_889"), 2); // yours, known
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        assert_eq!(input["opponentBoard"]["hiddenSecrets"], 1);
        assert_eq!(input["playerBoard"]["secrets"][0]["cardId"], "BG34_889");
        assert!(opponent_revealed_secrets(&state, &input).is_empty());
        // It triggers: now it's known.
        state.entities_mut().get_or_create(951).set_card_id("BG34_889");
        assert_eq!(opponent_revealed_secrets(&state, &input).len(), 1);
    }

    #[test]
    fn global_info_omitted_when_no_counters() {
        let state = fixture();
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        assert!(input["playerBoard"]["player"].get("globalInfo").is_none());
        assert!(input["opponentBoard"]["player"].get("globalInfo").is_none());
    }

    #[test]
    fn global_info_skips_zero_counters() {
        let mut state = fixture();
        state
            .entities_mut()
            .get_or_create(2)
            .set_tag(GameTag::Unknown("BACON_GOLD_SPENT_THIS_GAME".into()), 0);
        let input = build_battle_input(&state, Some(5)).expect("mapper");
        assert!(input["playerBoard"]["player"].get("globalInfo").is_none());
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
    fn minion_stats_are_taken_as_they_are() {
        let mut state = fixture();
        // A minion's ATK/HEALTH already include its buffs (HDT and Firestone
        // read them as is); stats on an attached enchantment must not be
        // added again, or buffed minions count twice.
        add_enchantment(&mut state, 302, "TB_BaconShop_HP_037te2", 101, 2, 3);

        let input = build_battle_input(&state, Some(5)).expect("mapper");
        let board = input["playerBoard"]["board"].as_array().unwrap();
        let ma = &board[1];
        assert_eq!(ma["cardId"], "BG_MINION_B");
        assert_eq!(ma["attack"], 2);
        assert_eq!(ma["health"], 3);
        assert_eq!(ma["enchantments"][0]["cardId"], "TB_BaconShop_HP_037te2");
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
