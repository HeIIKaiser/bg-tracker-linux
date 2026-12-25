//! The Battlegrounds tavern pool for the minion list panel, and what the
//! current game tells us about it: which tribes are in the lobby (from
//! the minions we see), what Bob is offering right now, and our tier.
//!
//! Lobby tribes aren't in Power.log, so they're worked out from the
//! single-tribe pool minions that show up in the game. Five tribes are
//! in a lobby; after the first shop or two they're usually all known.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::core::game_state::{BgPhase, GameState};
use crate::core::game_tag::GameTag;
use crate::data::cards::{CardDatabase, CardInfo};

/// Tribes in a lobby.
pub const LOBBY_TRIBES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tribe {
    Aberration,
    Beast,
    Demon,
    Dragon,
    Elemental,
    Mech,
    Murloc,
    Naga,
    Pirate,
    Quilboar,
    Undead,
    /// Amalgam-style "all tribes".
    All,
}

impl Tribe {
    pub const REAL: [Tribe; 11] = [
        Tribe::Aberration,
        Tribe::Beast,
        Tribe::Demon,
        Tribe::Dragon,
        Tribe::Elemental,
        Tribe::Mech,
        Tribe::Murloc,
        Tribe::Naga,
        Tribe::Pirate,
        Tribe::Quilboar,
        Tribe::Undead,
    ];

    pub fn from_race(r: &str) -> Option<Tribe> {
        Some(match r {
            "ABERRATION" => Tribe::Aberration,
            "BEAST" => Tribe::Beast,
            "DEMON" => Tribe::Demon,
            "DRAGON" => Tribe::Dragon,
            "ELEMENTAL" => Tribe::Elemental,
            "MECHANICAL" | "MECH" => Tribe::Mech,
            "MURLOC" => Tribe::Murloc,
            "NAGA" => Tribe::Naga,
            "PIRATE" => Tribe::Pirate,
            "QUILBOAR" => Tribe::Quilboar,
            "UNDEAD" => Tribe::Undead,
            "ALL" => Tribe::All,
            _ => return None,
        })
    }

    /// HSReplay's numeric race id (composition guides' `primary_tribe`).
    pub fn from_race_id(id: i32) -> Option<Tribe> {
        Some(match id {
            11 => Tribe::Undead,
            14 => Tribe::Murloc,
            15 => Tribe::Demon,
            17 => Tribe::Mech,
            18 => Tribe::Elemental,
            20 => Tribe::Beast,
            23 => Tribe::Pirate,
            24 => Tribe::Dragon,
            26 => Tribe::All,
            43 => Tribe::Quilboar,
            92 => Tribe::Naga,
            126 => Tribe::Aberration,
            _ => return None,
        })
    }

    /// The game's race id (what the simulator's `validTribes` takes).
    pub fn race_id(self) -> i32 {
        match self {
            Tribe::Undead => 11,
            Tribe::Murloc => 14,
            Tribe::Demon => 15,
            Tribe::Mech => 17,
            Tribe::Elemental => 18,
            Tribe::Beast => 20,
            Tribe::Pirate => 23,
            Tribe::Dragon => 24,
            Tribe::All => 26,
            Tribe::Quilboar => 43,
            Tribe::Naga => 92,
            Tribe::Aberration => 126,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Tribe::Aberration => "Aberration",
            Tribe::Beast => "Beast",
            Tribe::Demon => "Demon",
            Tribe::Dragon => "Dragon",
            Tribe::Elemental => "Elemental",
            Tribe::Mech => "Mech",
            Tribe::Murloc => "Murloc",
            Tribe::Naga => "Naga",
            Tribe::Pirate => "Pirate",
            Tribe::Quilboar => "Quilboar",
            Tribe::Undead => "Undead",
            Tribe::All => "All tribes",
        }
    }

    /// Button label.
    pub fn short(self) -> &'static str {
        match self {
            Tribe::Aberration => "Abe",
            Tribe::Beast => "Bst",
            Tribe::Demon => "Dem",
            Tribe::Dragon => "Drg",
            Tribe::Elemental => "Ele",
            Tribe::Mech => "Mch",
            Tribe::Murloc => "Mur",
            Tribe::Naga => "Nag",
            Tribe::Pirate => "Pir",
            Tribe::Quilboar => "Qb",
            Tribe::Undead => "Und",
            Tribe::All => "All",
        }
    }

    /// CSS-friendly id.
    pub fn css(self) -> &'static str {
        match self {
            Tribe::Aberration => "aberration",
            Tribe::Beast => "beast",
            Tribe::Demon => "demon",
            Tribe::Dragon => "dragon",
            Tribe::Elemental => "elemental",
            Tribe::Mech => "mech",
            Tribe::Murloc => "murloc",
            Tribe::Naga => "naga",
            Tribe::Pirate => "pirate",
            Tribe::Quilboar => "quilboar",
            Tribe::Undead => "undead",
            Tribe::All => "all",
        }
    }
}

/// Keyword filters (HDT/Firestone style).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Keyword {
    Battlecry,
    Deathrattle,
    Mission,
    EndOfTurn,
    Rally,
    StartOfCombat,
    Avenge,
    DivineShield,
    Taunt,
    Reborn,
    Magnetic,
    BloodGem,
    SpellSynergy,
    Economy,
}

impl Keyword {
    pub const ALL: [Keyword; 14] = [
        Keyword::Battlecry,
        Keyword::Deathrattle,
        Keyword::Mission,
        Keyword::EndOfTurn,
        Keyword::Rally,
        Keyword::StartOfCombat,
        Keyword::Avenge,
        Keyword::DivineShield,
        Keyword::Taunt,
        Keyword::Reborn,
        Keyword::Magnetic,
        Keyword::BloodGem,
        Keyword::SpellSynergy,
        Keyword::Economy,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Keyword::Battlecry => "Battlecry",
            Keyword::Deathrattle => "Deathrattle",
            Keyword::Mission => "Mission",
            Keyword::EndOfTurn => "End of Turn",
            Keyword::Rally => "Rally",
            Keyword::StartOfCombat => "Start of Combat",
            Keyword::Avenge => "Avenge",
            Keyword::DivineShield => "Divine Shield",
            Keyword::Taunt => "Taunt",
            Keyword::Reborn => "Reborn",
            Keyword::Magnetic => "Magnetic",
            Keyword::BloodGem => "Blood Gems",
            Keyword::SpellSynergy => "Spell synergy",
            Keyword::Economy => "Economy (gold, refreshes, extra cards)",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Keyword::Battlecry => "B",
            Keyword::Deathrattle => "D",
            Keyword::Mission => "Mi",
            Keyword::EndOfTurn => "E",
            Keyword::Rally => "Ra",
            Keyword::StartOfCombat => "SoC",
            Keyword::Avenge => "Av",
            Keyword::DivineShield => "DS",
            Keyword::Taunt => "T",
            Keyword::Reborn => "Re",
            Keyword::Magnetic => "M",
            Keyword::BloodGem => "BG",
            Keyword::SpellSynergy => "SpS",
            Keyword::Economy => "Eco",
        }
    }

    fn matches(self, c: &CardInfo, text: &str) -> bool {
        let has = |m: &str| c.mechanics.iter().any(|x| x == m);
        let refs = |m: &str| c.referenced_tags.iter().any(|x| x == m);
        let lower = text.to_lowercase();
        match self {
            Keyword::Battlecry => has("BATTLECRY"),
            Keyword::Deathrattle => has("DEATHRATTLE"),
            Keyword::Mission => lower.split(|c: char| !c.is_alphanumeric()).any(|word| word == "mission"),
            Keyword::EndOfTurn => has("END_OF_TURN_TRIGGER") || has("END_OF_TURN") || lower.contains("end of turn"),
            Keyword::Rally => has("BACON_RALLY") || lower.contains("rally"),
            Keyword::StartOfCombat => has("START_OF_COMBAT") || lower.contains("start of combat"),
            Keyword::Avenge => has("AVENGE"),
            Keyword::DivineShield => has("DIVINE_SHIELD") || refs("DIVINE_SHIELD") || lower.contains("divine shield"),
            Keyword::Taunt => has("TAUNT") || refs("TAUNT") || lower.contains("taunt"),
            Keyword::Reborn => has("REBORN") || refs("REBORN") || lower.contains("reborn"),
            Keyword::Magnetic => has("MAGNETIC") || has("MODULAR") || refs("MAGNETIC"),
            Keyword::BloodGem => refs("BACON_BLOOD_GEM_TOOLTIP") || lower.contains("blood gem"),
            Keyword::SpellSynergy => lower.contains("spell"),
            Keyword::Economy => is_economy(&lower),
        }
    }
}

/// Cards that make you richer rather than stronger: gold, cheaper or free
/// refreshes, extra bodies or cards for your gold, sell value, stealing
/// from the tavern.
fn is_economy(t: &str) -> bool {
    const PHRASES: [&str; 19] = [
        "gain 1 gold",
        "gain 2 gold",
        "gain 3 gold",
        "gold next turn",
        "maximum gold",
        "sells for",
        "free refresh",
        "instead of gold",
        "costs health to buy",
        "less.",
        "when you sell this, get",
        "when you sell this, discover",
        "when you sell this, gain",
        "steal the",
        "fodder",
        "battlecry: summon",
        "get a different minion",
        "get a random tier",
        "get a random minion",
    ];
    if PHRASES.iter().any(|p| t.contains(p)) {
        return true;
    }
    // "Discover a minion / Tavern spell / Demon ..." and "get a random Beast"
    // (an extra card), but not "get a Blood Gem" (that's a buff).
    let extra_card = |verb: &str| {
        t.match_indices(verb).any(|(i, _)| {
            // "After you Discover a card, ..." is a trigger, not a card.
            if t[..i].ends_with("you ") {
                return false;
            }
            let rest = &t[i + verb.len()..];
            let rest = rest.trim_start_matches("a ").trim_start_matches("2 ").trim_start_matches("random ");
            !rest.starts_with("blood gem") && !rest.starts_with("tier 7")
        })
    };
    extra_card("discover ") || extra_card("get a random ") || extra_card("get 2 random ")
}

/// A minion or tavern spell in the pool.
#[derive(Debug, Clone)]
pub struct PoolCard {
    pub card_id: String,
    pub dbf_id: i32,
    pub name: String,
    pub tier: i32,
    /// Real tribes; empty for neutral minions and spells. `All` for amalgams.
    pub tribes: Vec<Tribe>,
    pub keywords: Vec<Keyword>,
    pub attack: i32,
    pub health: i32,
    /// Plain card text.
    pub text: String,
    pub is_spell: bool,
    /// Only offered in Duos.
    pub duos_only: bool,
    /// The golden version's card id.
    pub golden_id: Option<String>,
}

impl PoolCard {
    pub fn is_neutral(&self) -> bool {
        !self.is_spell && self.tribes.is_empty()
    }

    /// In a lobby with these tribes (`None` = not known yet: everything).
    /// Offered in this mode (Duos-only cards only in Duos).
    pub fn in_mode(&self, duos: bool) -> bool {
        duos || !self.duos_only
    }

    pub fn in_lobby(&self, tribes: Option<&[Tribe]>) -> bool {
        let Some(t) = tribes else { return true };
        self.is_spell
            || self.tribes.is_empty()
            || self.tribes.iter().any(|x| *x == Tribe::All || t.contains(x))
    }
}

/// Card text without markup.
pub fn plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.replace("[x]", "").chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if in_tag => {}
            '\n' => out.push(' '),
            '$' | '#' | '@' => {}
            _ => out.push(ch),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn golden_id(db: &CardDatabase, c: &CardInfo) -> Option<String> {
    c.bg_premium_dbf_id
        .and_then(|d| db.dbf_id_to_card_id(d))
        .map(str::to_owned)
}

pub struct Pool {
    pub cards: Vec<PoolCard>,
    /// Any card id (normal or golden) -> index in `cards`.
    by_card_id: HashMap<String, usize>,
    /// DBF id (normal or golden) -> index.
    by_dbf: HashMap<i32, usize>,
    /// Battlegrounds minions outside the pool (tokens, retired cards) that
    /// comp guides may still name.
    others: HashMap<i32, PoolCard>,
    others_by_card_id: HashMap<String, i32>,
    /// Trinkets, Dark Gifts, Timewarped cards, anomalies and deities.
    pub specials: Vec<Special>,
    special_by_card_id: HashMap<String, usize>,
    special_by_dbf: HashMap<i32, usize>,
}

/// What a [`Special`] card is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpecialKind {
    LesserTrinket,
    GreaterTrinket,
    DarkGift,
    Timewarped,
    Anomaly,
    Deity,
}

/// A card outside the minion pool that the minion list or the column shows.
#[derive(Debug, Clone)]
pub struct Special {
    pub card_id: String,
    pub dbf_id: i32,
    pub name: String,
    /// Plain card text.
    pub text: String,
    pub kind: SpecialKind,
    /// Tavern tier (Timewarped cards), 0 when there is none.
    pub tier: i32,
    pub is_spell: bool,
    pub attack: i32,
    pub health: i32,
    pub tribes: Vec<Tribe>,
}

fn special_kind(c: &crate::data::cards::CardInfo) -> Option<SpecialKind> {
    if c.set != "BATTLEGROUNDS" && !c.card_id.starts_with("BG") {
        return None;
    }
    let text = c.text.as_deref().unwrap_or("");
    match c.card_type.as_str() {
        "BATTLEGROUND_TRINKET" if !text.is_empty() && !c.card_id.starts_with("BG30_Trinket_") => {
            Some(if c.spell_school.as_deref() == Some("GREATER_TRINKET") {
                SpecialKind::GreaterTrinket
            } else {
                SpecialKind::LesserTrinket
            })
        }
        "BATTLEGROUND_ANOMALY" if !text.is_empty() => Some(SpecialKind::Anomaly),
        "SPELL"
            if c.card_id.starts_with("BG36_MidGameEffect_000t")
                && c.card_id["BG36_MidGameEffect_000t".len()..].chars().all(|ch| ch.is_ascii_digit())
                && !text.is_empty() =>
        {
            Some(SpecialKind::DarkGift)
        }
        "MINION" | "BATTLEGROUND_SPELL"
            if c.bg_timewarp == Some(1) && c.bg_normal_dbf_id.is_none() && c.tech_level.is_some() =>
        {
            Some(SpecialKind::Timewarped)
        }
        "MINION" if c.bg_normal_dbf_id.is_none() && plain_text(text).starts_with("Deity") => Some(SpecialKind::Deity),
        _ => None,
    }
}

impl Pool {
    pub fn build(db: &CardDatabase) -> Pool {
        let mut cards = Vec::new();
        for c in db.iter() {
            if !(c.is_bg_pool_minion || c.is_bg_pool_spell) {
                continue;
            }
            let Some(tier) = c.tech_level.filter(|t| (1..=7).contains(t)) else { continue };
            let text = plain_text(c.text.as_deref().unwrap_or(""));
            let is_spell = !c.is_bg_pool_minion;
            let mut tribes: Vec<Tribe> = c.races.iter().filter_map(|r| Tribe::from_race(r)).collect();
            tribes.sort();
            tribes.dedup();
            let keywords = if is_spell {
                if Keyword::Economy.matches(c, &text) { vec![Keyword::Economy] } else { Vec::new() }
            } else {
                Keyword::ALL.iter().copied().filter(|k| k.matches(c, &text)).collect()
            };
            cards.push(PoolCard {
                card_id: c.card_id.clone(),
                dbf_id: c.dbf_id,
                name: c.name.clone(),
                tier,
                tribes,
                keywords,
                attack: c.attack.unwrap_or(0),
                health: c.health.unwrap_or(0),
                text,
                is_spell,
                duos_only: c.bg_duos_exclusive,
                golden_id: golden_id(db, c),
            });
        }
        cards.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.name.cmp(&b.name)));
        let mut by_card_id = HashMap::new();
        let mut by_dbf = HashMap::new();
        for (i, c) in cards.iter().enumerate() {
            by_card_id.insert(c.card_id.clone(), i);
            by_dbf.insert(c.dbf_id, i);
        }
        // Golden versions point at their normal card.
        for c in db.iter() {
            if let Some(&i) = c.bg_normal_dbf_id.and_then(|n| by_dbf.get(&n)) {
                by_card_id.entry(c.card_id.clone()).or_insert(i);
                by_dbf.entry(c.dbf_id).or_insert(i);
            }
        }
        let mut others = HashMap::new();
        for c in db.iter() {
            if by_dbf.contains_key(&c.dbf_id) || c.card_type != "MINION" || c.set != "BATTLEGROUNDS" {
                continue;
            }
            let Some(tier) = c.tech_level.filter(|t| (1..=7).contains(t)) else { continue };
            let mut tribes: Vec<Tribe> = c.races.iter().filter_map(|r| Tribe::from_race(r)).collect();
            tribes.sort();
            tribes.dedup();
            others.insert(
                c.dbf_id,
                PoolCard {
                    card_id: c.card_id.clone(),
                    dbf_id: c.dbf_id,
                    name: c.name.clone(),
                    tier,
                    tribes,
                    keywords: Vec::new(),
                    attack: c.attack.unwrap_or(0),
                    health: c.health.unwrap_or(0),
                    text: plain_text(c.text.as_deref().unwrap_or("")),
                    is_spell: false,
                    duos_only: false,
                    golden_id: golden_id(db, c),
                },
            );
        }
        let mut others_by_card_id: HashMap<String, i32> =
            others.values().map(|c| (c.card_id.clone(), c.dbf_id)).collect();
        for c in db.iter() {
            if let Some(n) = c.bg_normal_dbf_id.filter(|n| others.contains_key(n)) {
                others_by_card_id.entry(c.card_id.clone()).or_insert(n);
            }
        }
        let mut specials: Vec<Special> = db
            .iter()
            .filter_map(|c| {
                let kind = special_kind(c)?;
                let mut tribes: Vec<Tribe> = c.races.iter().filter_map(|r| Tribe::from_race(r)).collect();
                tribes.sort();
                tribes.dedup();
                Some(Special {
                    card_id: c.card_id.clone(),
                    dbf_id: c.dbf_id,
                    name: c.name.clone(),
                    text: plain_text(c.text.as_deref().unwrap_or("")),
                    kind,
                    tier: c.tech_level.unwrap_or(0),
                    is_spell: c.card_type != "MINION",
                    attack: c.attack.unwrap_or(0),
                    health: c.health.unwrap_or(0),
                    tribes,
                })
            })
            .collect();
        specials.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.name.cmp(&b.name)).then_with(|| a.card_id.cmp(&b.card_id)));
        // One entry per name and kind (anomalies and gifts have variants).
        specials.dedup_by(|a, b| a.kind == b.kind && a.name == b.name && a.tier == b.tier);
        let mut special_by_card_id = HashMap::new();
        let mut special_by_dbf = HashMap::new();
        for (i, c) in specials.iter().enumerate() {
            special_by_card_id.insert(c.card_id.clone(), i);
            special_by_dbf.insert(c.dbf_id, i);
        }
        // Variants (golden Timewarped, other anomaly versions) point at theirs.
        for c in db.iter() {
            if let Some(&i) = c.bg_normal_dbf_id.and_then(|n| special_by_dbf.get(&n)) {
                special_by_card_id.entry(c.card_id.clone()).or_insert(i);
                special_by_dbf.entry(c.dbf_id).or_insert(i);
            } else if let Some(kind) = special_kind(c)
                && let Some(i) = specials.iter().position(|s| s.kind == kind && s.name == c.name)
            {
                special_by_card_id.entry(c.card_id.clone()).or_insert(i);
                special_by_dbf.entry(c.dbf_id).or_insert(i);
            }
        }
        Pool { cards, by_card_id, by_dbf, others, others_by_card_id, specials, special_by_card_id, special_by_dbf }
    }

    /// A trinket, Dark Gift, Timewarped card, anomaly or deity by card id.
    pub fn special(&self, card_id: &str) -> Option<&Special> {
        self.special_by_card_id.get(card_id).map(|&i| &self.specials[i])
    }

    /// Like [`Pool::special`], by dbf id.
    pub fn special_by_dbf(&self, dbf: i32) -> Option<&Special> {
        self.special_by_dbf.get(&dbf).map(|&i| &self.specials[i])
    }

    /// All specials of one kind, in tier and name order.
    pub fn specials_of(&self, kind: SpecialKind) -> impl Iterator<Item = &Special> {
        self.specials.iter().filter(move |s| s.kind == kind)
    }

    pub fn by_card_id(&self, id: &str) -> Option<&PoolCard> {
        self.by_card_id.get(id).map(|&i| &self.cards[i])
    }

    pub fn by_dbf(&self, dbf: i32) -> Option<&PoolCard> {
        self.by_dbf.get(&dbf).map(|&i| &self.cards[i])
    }

    /// A Battlegrounds minion outside the pool, by card id.
    fn other_by_card_id(&self, id: &str) -> Option<&PoolCard> {
        self.others_by_card_id.get(id).and_then(|d| self.others.get(d))
    }

    /// Like `by_dbf`, also finding Battlegrounds minions outside the pool.
    pub fn any_by_dbf(&self, dbf: i32) -> Option<&PoolCard> {
        self.by_dbf(dbf).or_else(|| self.others.get(&dbf))
    }

    pub fn max_tier(&self) -> i32 {
        self.cards.iter().map(|c| c.tier).max().unwrap_or(6)
    }
}

static POOL: OnceLock<Pool> = OnceLock::new();

/// Builds the pool once the card database is loaded.
pub fn init(db: &CardDatabase) {
    if POOL.get().is_none() && !db.is_empty() {
        let pool = Pool::build(db);
        tracing::info!(
            "Minion pool: {} minions, {} spells",
            pool.cards.iter().filter(|c| !c.is_spell).count(),
            pool.cards.iter().filter(|c| c.is_spell).count()
        );
        let _ = POOL.set(pool);
        LIVE_REV.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn pool() -> Option<&'static Pool> {
    POOL.get()
}

/// What the current game shows.
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub in_game: bool,
    /// Tribes proven to be in the lobby, best evidence first.
    pub tribes: Vec<Tribe>,
    /// Card DBF ids (normal versions) Bob is offering right now.
    pub shop: HashSet<i32>,
    /// Our tavern tier.
    pub tier: i32,
    /// Highest tier in this game (7 when tier 7 is on).
    pub max_tier: i32,
    /// `tribes` came from the game's memory.
    pub tribes_exact: bool,
    /// This is a Duos game.
    pub duos: bool,
    /// (player id, leaderboard place 1-8) for everyone in the game.
    pub places: Vec<(i32, i32)>,
    /// Stable player number of the opponent in the last completed combat.
    pub last_opponent: Option<i32>,
    /// Battlegrounds turn (round), 0 before the first.
    pub turn: i32,
    /// (player id, triples this game) from the log's PLAYER_TRIPLES on each
    /// hero; the memory reader only knows triples for portraits hovered once.
    pub triples: Vec<(i32, i32)>,
    /// Bob's shop, minions in order then spells (recruit phase only).
    pub shop_slots: Vec<ShopSlot>,
    /// A Timewarped Thief / Master Thief is offered or in your hand
    /// (`Thief::Master` keeps stats, `Thief::Plain` sets them to 20/20).
    pub thief: Option<Thief>,
    /// The lobby's anomaly (dbf id).
    pub anomaly: Option<i32>,
    /// Your deity (dbf id) in an Aberration lobby.
    pub deity: Option<i32>,
    /// Your trinkets (card ids).
    pub trinkets: Vec<String>,
    /// Your player number.
    pub me: Option<i32>,
}

/// One card in Bob's shop, for placing things over it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShopSlot {
    /// Position in the shop (ZONE_POSITION).
    pub pos: i32,
    pub card_id: String,
    /// The pool card it is (golden or not), when known.
    pub dbf_id: Option<i32>,
    pub spell: bool,
}

/// Cards that give a minion from your warband last game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thief {
    /// Timewarped Thief: set to 20/20.
    Plain,
    /// Timewarped Master Thief: keeps its stats and keywords.
    Master,
}

impl Thief {
    pub fn from_card_id(id: &str) -> Option<Thief> {
        match id {
            "BG34_Treasure_966" => Some(Thief::Plain),
            "BG34_Treasure_902" => Some(Thief::Master),
            _ => None,
        }
    }
}

impl Live {
    /// Lobby tribes once all of them are known.
    pub fn known_tribes(&self) -> Option<&[Tribe]> {
        (self.tribes.len() >= LOBBY_TRIBES || self.tribes_exact).then_some(&self.tribes[..])
    }
}

#[derive(Default)]
struct Tracking {
    live: Live,
    /// Tribe -> distinct single-tribe pool minions seen.
    evidence: BTreeMap<Tribe, HashSet<i32>>,
    last_scan: Option<Instant>,
    last_len: usize,
    /// A look was skipped; do one once the log goes quiet.
    dirty: bool,
    /// The lobby's tribes as read from the game's memory (exact).
    memory_tribes: Option<Vec<Tribe>>,
    /// Timewarped cards already noted this game.
    timewarp_noted: HashSet<String>,
}

static TRACK: Mutex<Option<Tracking>> = Mutex::new(None);
/// Bumped whenever `live()` changes.
pub static LIVE_REV: AtomicU64 = AtomicU64::new(1);

pub fn live() -> Live {
    TRACK.lock().ok().and_then(|t| t.as_ref().map(|t| t.live.clone())).unwrap_or_default()
}

/// Sets what the game shows (for demos and tests).
#[doc(hidden)]
pub fn demo_set_live(live: Live) {
    if let Ok(mut t) = TRACK.lock() {
        t.get_or_insert_with(Tracking::default).live = live;
    }
    LIVE_REV.fetch_add(1, Ordering::Relaxed);
}

/// The lobby's tribes read from the game's memory; these win over the
/// tribes worked out from the minions seen.
pub fn set_memory_tribes(mut tribes: Vec<Tribe>) {
    tribes.sort();
    tribes.dedup();
    let Ok(mut g) = TRACK.lock() else { return };
    let t = g.get_or_insert_with(Tracking::default);
    if t.memory_tribes.as_ref() == Some(&tribes) {
        return;
    }
    tracing::info!("Lobby tribes from memory: {:?}", tribes);
    t.memory_tribes = Some(tribes.clone());
    t.live.tribes = tribes;
    t.live.tribes_exact = true;
    LIVE_REV.fetch_add(1, Ordering::Relaxed);
}

/// When the last game ended (the log knows the result before the last
/// fight has played out on screen).
static ENDED_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// The game screen is still up: in a game, or a game just ended and the
/// player hasn't left it yet (its last fight and end screen). Panels stay
/// as they were until then, so nothing gives the result away early.
pub fn on_game_screen() -> bool {
    if live().in_game {
        return true;
    }
    let Some(at) = ENDED_AT.lock().ok().and_then(|e| *e) else { return false };
    if crate::services::mmr::MENU_VISIBLE.load(Ordering::Relaxed) {
        return false;
    }
    let v = crate::services::hs_memory::view();
    match v.scene.filter(|_| v.ok) {
        // Memory reading tells when the game screen is left.
        Some(scene) => scene == crate::services::hs_memory::SCENE_GAMEPLAY && at.elapsed() < std::time::Duration::from_secs(600),
        // Without it, long enough for the last fight to play out.
        None => at.elapsed() < std::time::Duration::from_secs(60),
    }
}

/// The game is over but still on screen (see `on_game_screen`).
pub fn result_hidden() -> bool {
    !live().in_game && on_game_screen()
}

/// A new game: forget the old lobby.
pub fn new_game() {
    if let Ok(mut t) = TRACK.lock() {
        *t = Some(Tracking::default());
    }
    if let Ok(mut e) = ENDED_AT.lock() {
        *e = None;
    }
    LIVE_REV.fetch_add(1, Ordering::Relaxed);
}

/// The game is over (first sign of it: the log's result, or the end being
/// shown); the hold on the panels counts from the first.
fn note_game_over() {
    if let Ok(mut e) = ENDED_AT.lock()
        && e.is_none()
    {
        *e = Some(std::time::Instant::now());
    }
}

pub fn game_ended() {
    note_game_over();
    if let Ok(mut t) = TRACK.lock() {
        if let Some(t) = t.as_mut() {
            t.live.in_game = false;
            t.live.shop.clear();
        }
    }
    LIVE_REV.fetch_add(1, Ordering::Relaxed);
}

fn tag_by_name(e: &crate::core::entity::Entity, name: &str) -> Option<i32> {
    e.get_tag(GameTag::Unknown(name.into()))
}

/// A look at the game was skipped and should still happen.
pub fn needs_rescan() -> bool {
    TRACK.lock().ok().is_some_and(|t| t.as_ref().is_some_and(|t| t.dirty))
}

/// Looks at the game now (when the log has gone quiet after a skip).
pub fn observe_state_now(state: &GameState) {
    if let Ok(mut t) = TRACK.lock() {
        if let Some(t) = t.as_mut() {
            t.last_scan = None;
        }
    }
    observe_state(state);
}

/// Looks at the game (at most every 400 ms).
pub fn observe_state(state: &GameState) {
    let Some(pool) = POOL.get() else { return };
    if !state.is_battlegrounds() {
        return;
    }
    let Ok(mut guard) = TRACK.lock() else { return };
    let t = guard.get_or_insert_with(Tracking::default);
    let now = Instant::now();
    let len = state.entities().len();
    // The very first look of a game always happens; after that, at most
    // every 400 ms (a full scan per log line would be far too slow).
    if t.last_scan.is_some_and(|l| now.duration_since(l) < Duration::from_millis(400)) && t.last_len != 0 {
        t.dirty = true;
        return;
    }
    t.dirty = false;
    t.last_scan = Some(now);
    t.last_len = len;

    let phase = state.phase();
    let me = state.local_player();
    let my_pid = me
        .and_then(|p| state.entities().get(p.entity_id))
        .and_then(|e| e.get_tag(GameTag::PlayerId));
    // Bob's side of the table: whoever controls Bob (his hero card).
    let bob_pid = state
        .entities()
        .iter()
        .find(|e| e.card_id().is_some_and(|c| c.starts_with("TB_BaconShopBob")))
        .and_then(|e| e.controller());
    let mut shop = HashSet::new();
    let mut duos = false;
    let mut thief: Option<Thief> = None;
    let mut triples: std::collections::BTreeMap<i32, i32> = std::collections::BTreeMap::new();
    let mut shop_slots: Vec<ShopSlot> = Vec::new();
    for e in state.entities().iter() {
        if !duos && tag_by_name(e, "BACON_DUO_TEAMMATE_PLAYER_ID").is_some_and(|v| v > 0) {
            duos = true;
        }
        if let (Some(n), Some(pid)) = (
            tag_by_name(e, "PLAYER_TRIPLES").or_else(|| tag_by_name(e, "1447")),
            e.get_tag(GameTag::PlayerId),
        ) && (1..=8).contains(&pid)
        {
            let t = triples.entry(pid).or_insert(0);
            *t = (*t).max(n);
        }
        let Some(id) = e.card_id() else { continue };
        let theirs = match (bob_pid, my_pid) {
            (Some(b), _) => e.controller() == Some(b),
            (None, Some(m)) => e.controller().is_some_and(|c| c != m),
            (None, None) => false,
        };
        // A Thief offered (Bob's side, in play) or in your hand (zone 3).
        if let Some(kind) = Thief::from_card_id(id)
            && phase != BgPhase::Combat
            && phase != BgPhase::GameOver
            && ((e.zone() == Some(1) && theirs) || (e.zone() == Some(3) && e.controller() == my_pid))
            && thief != Some(Thief::Master)
        {
            thief = Some(kind);
        }
        // In combat the opponent's board sits on Bob's side too.
        let in_shop = phase != BgPhase::Combat && phase != BgPhase::GameOver && e.zone() == Some(1) && theirs;
        // Every minion and spell Bob offers, known to the pool or not, so
        // positions on screen add up.
        // Tavern spells are BATTLEGROUND_SPELL (42) in the log; plain SPELL
        // (5) too, just in case.
        if in_shop && matches!(e.get_tag(GameTag::CardId), Some(4) | Some(5) | Some(42)) {
            shop_slots.push(ShopSlot {
                pos: e.get_tag(GameTag::ZonePosition).unwrap_or(99),
                card_id: id.to_string(),
                dbf_id: pool.by_card_id(id).or_else(|| pool.other_by_card_id(id)).map(|c| c.dbf_id),
                spell: matches!(e.get_tag(GameTag::CardId), Some(5) | Some(42)),
            });
        }
        // Pool minions anywhere prove their tribe. Bob only offers pool
        // minions, so anything in his shop counts too, even when our card
        // data doesn't know it's in the pool yet (new patch).
        let card = match pool.by_card_id(id) {
            Some(c) => c,
            None => match pool.other_by_card_id(id).filter(|_| in_shop) {
                Some(c) => c,
                None => continue,
            },
        };
        if !card.is_spell && card.tribes.len() == 1 && card.tribes[0] != Tribe::All {
            t.evidence.entry(card.tribes[0]).or_default().insert(card.dbf_id);
        }
        if in_shop {
            shop.insert(card.dbf_id);
        }
    }
    let mut ranked: Vec<(Tribe, usize)> = t.evidence.iter().map(|(k, v)| (*k, v.len())).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut tribes: Vec<Tribe> = match &t.memory_tribes {
        Some(m) => m.clone(),
        None => ranked.into_iter().take(LOBBY_TRIBES).map(|(k, _)| k).collect(),
    };
    tribes.sort();

    // Heroes carry the game's top tavern tier (6, or 7 when tier 7 is on).
    let max_tier = me
        .into_iter()
        .flat_map(|p| [p.hero_entity_id, Some(p.entity_id), state.game_entity_id()])
        .flatten()
        .filter_map(|id| state.entities().get(id))
        .filter_map(|e| tag_by_name(e, "BACON_MAX_PLAYER_TECH_LEVEL"))
        .max()
        .filter(|v| *v > 0)
        .unwrap_or(6)
        .max(if t.evidence_has_tier7(pool) { 7 } else { 0 });
    let live = Live {
        in_game: phase.is_in_game(),
        tribes,
        shop,
        tier: me.map(|p| p.tavern_tier).unwrap_or(1),
        max_tier,
        tribes_exact: t.memory_tribes.is_some(),
        duos,
        places: {
            let mut p: Vec<(i32, i32)> = state
                .players()
                .iter()
                .filter(|p| (1..=8).contains(&p.player_number) && (1..=8).contains(&p.leaderboard_place))
                .map(|p| (p.player_number, p.leaderboard_place))
                .collect();
            p.sort();
            p
        },
        last_opponent: state.last_opponent_id(),
        turn: state.bg_turn(),
        thief,
        triples: triples.into_iter().collect(),
        shop_slots: {
            shop_slots.sort_by_key(|s| (s.spell, s.pos));
            shop_slots
        },
        anomaly: crate::services::game_recap::anomaly_dbf(state),
        deity: crate::services::game_recap::deity_dbf(state),
        trinkets: me
            .and_then(|p| crate::services::game_recap::trinkets(state).remove(&p.player_number))
            .unwrap_or_default(),
        me: me.map(|p| p.player_number),
    };
    // The log has the result (game over) before the last fight has played
    // out on screen: from here the panels hold still (see on_game_screen).
    if t.live.in_game && !live.in_game {
        note_game_over();
    }
    // Tier progression: a new game starts over, then every player's tier.
    if live.in_game && !t.live.in_game {
        crate::services::tier_history::reset();
    }
    if live.in_game {
        for p in state.players() {
            crate::services::tier_history::observe(p.player_number, p.tavern_tier, live.turn);
        }
        // Triples: the log has everyone's count, even opponents not fought
        // yet.
        let tiles = crate::services::hs_memory::view().tiles;
        for &(pid, n) in &live.triples {
            // The game's portrait tier first: the log's is stale for anyone
            // you haven't fought lately.
            let tier = tiles
                .iter()
                .find(|t| t.player_id == pid)
                .and_then(|t| t.tier)
                .or_else(|| {
                    state.players().iter().find(|p| p.player_number == pid && p.tavern_tier > 0).map(|p| p.tavern_tier)
                });
            if let Some(tier) = tier {
                crate::services::tier_history::observe_triples(pid, n, tier);
            }
        }
    }
    // Timewarped cards in play: remembered, so the Timewarped list can
    // lead with the ones that are actually in the pool these days.
    let fresh: Vec<String> = state
        .entities()
        .iter()
        .filter_map(|e| e.card_id())
        .filter(|id| !t.timewarp_noted.contains(*id))
        .filter(|id| pool.special(id).is_some_and(|s| s.kind == SpecialKind::Timewarped))
        .map(str::to_string)
        .collect();
    if !fresh.is_empty() {
        crate::services::timewarp_seen::note(fresh.iter().map(String::as_str), chrono::Local::now().date_naive());
        t.timewarp_noted.extend(fresh);
    }
    let changed = live.in_game != t.live.in_game
        || live.tribes != t.live.tribes
        || live.shop != t.live.shop
        || live.tier != t.live.tier
        || live.max_tier != t.live.max_tier
        || live.places != t.live.places
        || live.last_opponent != t.live.last_opponent
        || live.turn != t.live.turn
        || live.thief != t.live.thief
        || live.triples != t.live.triples
        || live.shop_slots != t.live.shop_slots
        || live.anomaly != t.live.anomaly
        || live.deity != t.live.deity
        || live.trinkets != t.live.trinkets
        || live.me != t.live.me
        || live.duos != t.live.duos;
    if changed {
        if live.tribes != t.live.tribes {
            tracing::info!("Lobby tribes so far: {:?}", live.tribes);
        }
        t.live = live;
        LIVE_REV.fetch_add(1, Ordering::Relaxed);
    }
}

impl Tracking {
    fn evidence_has_tier7(&self, pool: &Pool) -> bool {
        self.evidence
            .values()
            .flatten()
            .any(|d| pool.by_dbf(*d).is_some_and(|c| c.tier >= 7))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Option<CardDatabase> {
        let mut db = CardDatabase::new();
        match db.load_cached() {
            Ok(true) => Some(db),
            _ => None,
        }
    }

    #[test]
    fn text_is_plain() {
        assert_eq!(
            plain_text("[x]<b>Battlecry:</b> Give a\nfriendly Beast +$2/+2."),
            "Battlecry: Give a friendly Beast +2/+2."
        );
    }

    #[test]
    fn mission_matches_the_keyword_in_card_text() {
        let card = CardInfo::default();
        assert!(Keyword::Mission.matches(&card, "Mission: Buy 3 minions."));
        assert!(Keyword::Mission.matches(&card, "Complete your MISSION!"));
        assert!(!Keyword::Mission.matches(&card, "Emission effects."));
        assert_eq!(Keyword::Mission.short(), "Mi");
    }

    #[test]
    fn lobby_tribes_and_shop_from_entities() {
        use crate::core::game_state::BgPlayer;
        let Some(db) = db() else { return };
        init(&db);
        let pool = pool().unwrap();
        let mut st = GameState::new();
        st.set_battlegrounds(true);
        st.set_phase(BgPhase::Recruit);
        st.add_player(BgPlayer { entity_id: 2, player_number: 1, is_local: true, ..Default::default() });
        st.set_local_player_id(2);
        st.entities_mut().get_or_create(2).set_tag(GameTag::PlayerId, 7);
        // Two single-tribe minions each of three tribes, one in the shop.
        let mut id = 100;
        let mut shop_dbf = 0;
        for tribe in [Tribe::Beast, Tribe::Mech, Tribe::Undead] {
            for c in pool.cards.iter().filter(|c| c.tribes == vec![tribe]).take(2) {
                let e = st.entities_mut().get_or_create(id);
                e.set_card_id(c.card_id.clone());
                e.set_tag(GameTag::Zone, 1);
                e.set_tag(GameTag::Controller, if id == 100 { 15 } else { 7 });
                if id == 100 {
                    shop_dbf = c.dbf_id;
                }
                id += 1;
            }
        }
        new_game();
        observe_state(&st);
        let live = live();
        assert_eq!(live.tribes, vec![Tribe::Beast, Tribe::Mech, Tribe::Undead]);
        assert!(live.known_tribes().is_none());
        assert_eq!(live.shop.iter().copied().collect::<Vec<_>>(), vec![shop_dbf]);
        assert!(live.in_game);
    }

    #[test]
    fn economy_cards() {
        let Some(db) = db() else { return };
        let pool = Pool::build(&db);
        let eco: Vec<&str> = pool
            .cards
            .iter()
            .filter(|c| c.keywords.contains(&Keyword::Economy))
            .map(|c| c.name.as_str())
            .collect();
        eprintln!("{} economy cards: {:?}", eco.len(), eco);
        for n in ["Alleycat", "Zoatroid", "Decoy Conjurer", "Chef's Choice", "Tavern Coin", "Accord-o-Tron"] {
            if pool.cards.iter().any(|c| c.name == n) {
                assert!(eco.contains(&n), "{n} should be Economy");
            }
        }
        for n in ["Roadboar", "Manasaber", "Hog Watcher"] {
            assert!(!eco.contains(&n), "{n} isn't Economy");
        }
    }

    #[test]
    fn pool_from_cached_cards() {
        let Some(db) = db() else { return };
        let pool = Pool::build(&db);
        let minions = pool.cards.iter().filter(|c| !c.is_spell).count();
        assert!(minions > 150, "{minions} minions");
        assert!(pool.cards.iter().any(|c| c.is_spell));
        let ww = pool.by_card_id("BGS_004").expect("Wrath Weaver");
        assert_eq!(ww.tier, 1);
        assert_eq!(ww.tribes, vec![Tribe::Demon]);
        // Golden maps to the normal card.
        assert_eq!(pool.by_card_id("TB_BaconUps_079").map(|c| c.dbf_id), Some(ww.dbf_id));
        assert!(pool.cards.iter().any(|c| c.keywords.contains(&Keyword::Deathrattle)));
        assert_eq!(ww.golden_id.as_deref(), Some("TB_BaconUps_079"));
    }
}

#[cfg(test)]
mod special_tests {
    use super::*;

    /// The cached card data has every kind of special card.
    /// Replays a log (DEBUG_LOG) and prints how the end-of-game hold behaves.
    #[test]
    #[ignore]
    fn debug_game_over_hold() {
        use std::io::BufRead;
        let path = std::env::var("DEBUG_LOG").expect("DEBUG_LOG");
        let mut db = CardDatabase::new();
        assert!(matches!(db.load_cached(), Ok(true)), "needs the cached card list");
        init(&db);
        let mut parser = crate::services::log_parser::LogParser::new();
        let mut controller = crate::controller::GameController::new(false);
        let mut phase = None;
        let none: Option<&fn(&str) -> Option<String>> = None;
        for (n, line) in std::io::BufReader::new(std::fs::File::open(path).unwrap()).lines().map_while(Result::ok).enumerate() {
            let Some(event) = parser.parse_line(&line) else { continue };
            for c in controller.process_event(event, none) {
                if matches!(c, crate::controller::StateChange::GameStarted) {
                    new_game();
                }
                if let crate::controller::StateChange::GameEnded { placement, .. } = c {
                    // The app shows the end later (once the fight has played
                    // out), so game_ended() isn't called here.
                    println!("line {}: GameEnded place {placement:?}; hold {} hidden {}", n + 1, on_game_screen(), result_hidden());
                }
            }
            let p = controller.state().phase();
            if Some(p) != phase {
                phase = Some(p);
                observe_state_now(controller.state());
                println!("line {}: phase {p:?} in_game {} hold {} hidden {}", n + 1, live().in_game, on_game_screen(), result_hidden());
            }
        }
    }

    #[test]
    fn specials_from_cached_cards() {
        // Needs the downloaded card list (not there on CI).
        let mut db = CardDatabase::new();
        if !matches!(db.load_cached(), Ok(true)) {
            return;
        }
        let pool = Pool::build(&db);
        let count = |k| pool.specials_of(k).count();
        println!(
            "lesser {} greater {} gifts {} timewarped {} anomalies {} deities {}",
            count(SpecialKind::LesserTrinket),
            count(SpecialKind::GreaterTrinket),
            count(SpecialKind::DarkGift),
            count(SpecialKind::Timewarped),
            count(SpecialKind::Anomaly),
            count(SpecialKind::Deity)
        );
        assert!(count(SpecialKind::LesserTrinket) > 10);
        assert!(count(SpecialKind::GreaterTrinket) > 10);
        assert!(count(SpecialKind::DarkGift) > 10);
        assert!(count(SpecialKind::Timewarped) > 10);
        assert!(count(SpecialKind::Anomaly) > 5);
        assert_eq!(pool.special_by_dbf(130610).map(|s| s.kind), Some(SpecialKind::Deity));
        assert_eq!(pool.special("BG36_MidGameEffect_000t9").map(|s| s.kind), Some(SpecialKind::DarkGift));
        for s in pool.specials_of(SpecialKind::Deity) {
            println!("deity {} {} {}", s.card_id, s.name, s.text);
        }
    }
}
