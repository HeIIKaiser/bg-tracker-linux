//! Card database for mapping between CardID and DBF ID.
//!
//! The HSReplay/Tier7 API uses DBF IDs (numeric) while the game logs use CardIDs (string).
//! This module provides lookups between these formats and hero name mapping.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use tracing::{debug, info, warn};

/// URL for HearthstoneJSON cards data.
const CARDS_JSON_URL: &str = "https://api.hearthstonejson.com/v1/latest/enUS/cards.json";

/// Information about a single card.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CardInfo {
    /// String card ID (e.g., "TB_BaconShop_HERO_01")
    #[serde(rename = "id")]
    pub card_id: String,

    /// Numeric DBF ID used by API
    #[serde(rename = "dbfId")]
    pub dbf_id: i32,

    /// Card name
    pub name: String,

    /// Card type (HERO, MINION, SPELL, etc.)
    #[serde(rename = "type", default)]
    pub card_type: String,

    /// Card set (BATTLEGROUNDS, etc.)
    #[serde(default)]
    pub set: String,

    /// Whether this is a Battlegrounds-specific card
    #[serde(default)]
    pub battlegrounds: bool,

    /// For hero skins, the DBF ID of the base hero.
    /// Used to map skin variants to their base hero for guide lookups.
    #[serde(rename = "battlegroundsSkinParentId", default)]
    pub skin_parent_id: Option<i32>,

    /// Battlegrounds tavern tier (1-7).
    #[serde(rename = "techLevel", default)]
    pub tech_level: Option<i32>,

    /// Tribes ("MURLOC", "MECH", "ALL", ...).
    #[serde(default)]
    pub races: Vec<String>,

    /// Keywords/mechanics ("BATTLECRY", "DEATHRATTLE", "BACON_TIMEWARPED", ...).
    #[serde(default)]
    pub mechanics: Vec<String>,

    /// Minion in the Battlegrounds tavern pool.
    #[serde(rename = "isBattlegroundsPoolMinion", default)]
    pub is_bg_pool_minion: bool,

    /// Tavern spell in the Battlegrounds pool.
    #[serde(rename = "isBattlegroundsPoolSpell", default)]
    pub is_bg_pool_spell: bool,

    /// Only offered in Duos.
    #[serde(rename = "isBattlegroundsDuosExclusive", default)]
    pub bg_duos_exclusive: bool,

    /// For a normal card: the golden version's DBF id.
    #[serde(rename = "battlegroundsPremiumDbfId", default)]
    pub bg_premium_dbf_id: Option<i32>,

    /// For a golden card: the normal version's DBF id.
    #[serde(rename = "battlegroundsNormalDbfId", default)]
    pub bg_normal_dbf_id: Option<i32>,

    /// Keywords mentioned in the text ("DIVINE_SHIELD", "BACON_BLOOD_GEM_TOOLTIP", ...).
    #[serde(rename = "referencedTags", default)]
    pub referenced_tags: Vec<String>,

    #[serde(default)]
    pub attack: Option<i32>,

    #[serde(default)]
    pub health: Option<i32>,

    /// Card text (with <b> markup).
    #[serde(default)]
    pub text: Option<String>,

    /// "LESSER_TRINKET" / "GREATER_TRINKET" for trinkets.
    #[serde(rename = "spellSchool", default)]
    pub spell_school: Option<String>,

    /// 1 for Timewarped Tavern cards.
    #[serde(rename = "battlegroundsTimewarpCard", default)]
    pub bg_timewarp: Option<i32>,
}

impl CardInfo {
    /// Check if this is a Battlegrounds hero.
    pub fn is_bg_hero(&self) -> bool {
        self.card_type == "HERO"
            && (self.card_id.starts_with("TB_BaconShop_HERO_")
                || self.card_id.starts_with("BG_")
                || self.set == "BATTLEGROUNDS"
                || self.battlegrounds)
    }
}

/// Card database for lookups.
pub struct CardDatabase {
    /// Map from CardID to CardInfo
    by_card_id: HashMap<String, CardInfo>,
    /// Map from DBF ID to CardInfo
    by_dbf_id: HashMap<i32, CardInfo>,
    /// Data directory for caching
    data_dir: PathBuf,
}

impl CardDatabase {
    /// Create a new card database with XDG data directory.
    pub fn new() -> Self {
        let data_dir = directories::ProjectDirs::from("net", "hsreplay", "battlegrounds-tracker")
            .map(|dirs| dirs.data_dir().to_path_buf())
            .unwrap_or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join(".local/share/battlegrounds-tracker"))
                    .unwrap_or_else(|| PathBuf::from("."))
            });

        Self {
            by_card_id: HashMap::new(),
            by_dbf_id: HashMap::new(),
            data_dir,
        }
    }

    /// Create a card database with custom data directory (for testing).
    pub fn with_data_dir(data_dir: PathBuf) -> Self {
        Self {
            by_card_id: HashMap::new(),
            by_dbf_id: HashMap::new(),
            data_dir,
        }
    }

    /// Load card database from cache or download if needed.
    pub async fn load(&mut self) -> Result<(), CardDatabaseError> {
        // Try loading from cache first
        if self.load_from_cache()? {
            return Ok(());
        }

        // Download and cache
        self.download_and_cache().await
    }

    /// Like [`Self::load`], but a start doesn't wait long for the daily
    /// download: with an older saved list on disk it waits up to `wait`,
    /// then goes on with the saved list and finishes the download in the
    /// background (used from the next start). Also falls back to the saved
    /// list when the download fails.
    pub async fn load_quickly(&mut self, wait: std::time::Duration) -> Result<(), CardDatabaseError> {
        if self.load_from_cache()? {
            return Ok(());
        }
        let has_saved = self.data_dir.join("cards.json").exists();
        if !has_saved {
            return self.download_and_cache().await;
        }
        match tokio::time::timeout(wait, self.download_and_cache()).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => {
                warn!("Card list download failed ({e}); using the saved one");
                self.read_cache_any_age()
            }
            Err(_) => {
                info!("Card list download still running; starting with the saved one");
                let dir = self.data_dir.clone();
                tokio::spawn(async move {
                    let mut fresh = CardDatabase::with_data_dir(dir);
                    if let Err(e) = fresh.download_and_cache().await {
                        warn!("Background card list download failed: {e}");
                    }
                });
                self.read_cache_any_age()
            }
        }
    }

    fn read_cache_any_age(&mut self) -> Result<(), CardDatabaseError> {
        let content = std::fs::read_to_string(self.data_dir.join("cards.json"))
            .map_err(|e| CardDatabaseError::IoError(e.to_string()))?;
        self.parse_cards_json(&content)
    }

    /// Load card database synchronously from cache only.
    pub fn load_cached(&mut self) -> Result<bool, CardDatabaseError> {
        self.load_from_cache()
    }

    /// Check if the database is loaded.
    pub fn is_loaded(&self) -> bool {
        !self.by_card_id.is_empty()
    }

    /// Get card info by CardID.
    /// All cards.
    pub fn iter(&self) -> impl Iterator<Item = &CardInfo> {
        self.by_card_id.values()
    }

    pub fn get_by_card_id(&self, card_id: &str) -> Option<&CardInfo> {
        self.by_card_id.get(card_id)
    }

    /// Get card info by DBF ID.
    pub fn get_by_dbf_id(&self, dbf_id: i32) -> Option<&CardInfo> {
        self.by_dbf_id.get(&dbf_id)
    }

    /// Get DBF ID from CardID.
    pub fn card_id_to_dbf_id(&self, card_id: &str) -> Option<i32> {
        self.by_card_id.get(card_id).map(|c| c.dbf_id)
    }

    /// Get CardID from DBF ID.
    pub fn dbf_id_to_card_id(&self, dbf_id: i32) -> Option<&str> {
        self.by_dbf_id.get(&dbf_id).map(|c| c.card_id.as_str())
    }

    /// Get hero name from CardID.
    pub fn hero_name(&self, card_id: &str) -> Option<&str> {
        self.by_card_id
            .get(card_id)
            .filter(|c| c.card_type == "HERO")
            .map(|c| c.name.as_str())
    }

    /// Get hero name from DBF ID.
    pub fn hero_name_by_dbf(&self, dbf_id: i32) -> Option<&str> {
        self.by_dbf_id
            .get(&dbf_id)
            .filter(|c| c.card_type == "HERO")
            .map(|c| c.name.as_str())
    }

    /// Get the base hero DBF ID for a card.
    ///
    /// If the card is a skin, returns the parent hero's DBF ID.
    /// Otherwise, returns the card's own DBF ID.
    /// This is useful for API lookups that require base hero IDs.
    pub fn get_base_hero_dbf_id(&self, card_id: &str) -> Option<i32> {
        self.by_card_id.get(card_id).map(|card| {
            // If this is a skin, return the parent's DBF ID
            card.skin_parent_id.unwrap_or(card.dbf_id)
        })
    }

    /// Get the base hero DBF ID from a DBF ID.
    ///
    /// If the DBF ID corresponds to a skin, returns the parent hero's DBF ID.
    /// Otherwise, returns the input DBF ID.
    pub fn resolve_skin_to_base(&self, dbf_id: i32) -> i32 {
        self.by_dbf_id
            .get(&dbf_id)
            .and_then(|card| card.skin_parent_id)
            .unwrap_or(dbf_id)
    }

    /// Get all Battlegrounds heroes.
    pub fn bg_heroes(&self) -> impl Iterator<Item = &CardInfo> {
        self.by_card_id.values().filter(|c| c.is_bg_hero())
    }

    /// Get the number of loaded cards.
    pub fn len(&self) -> usize {
        self.by_card_id.len()
    }

    /// Check if the database is empty.
    pub fn is_empty(&self) -> bool {
        self.by_card_id.is_empty()
    }

    /// Load from cached file.
    fn load_from_cache(&mut self) -> Result<bool, CardDatabaseError> {
        let cache_path = self.data_dir.join("cards.json");

        if !cache_path.exists() {
            debug!("No cached cards.json found at {:?}", cache_path);
            return Ok(false);
        }

        // Check if cache is fresh (less than a day old: a patch can add
        // cards any day)
        if let Ok(metadata) = cache_path.metadata()
            && let Ok(modified) = metadata.modified()
        {
            let age = std::time::SystemTime::now()
                .duration_since(modified)
                .unwrap_or_default();
            if age > std::time::Duration::from_secs(24 * 60 * 60) {
                info!(
                    "Cached cards.json is stale ({} days old)",
                    age.as_secs() / 86400
                );
                return Ok(false);
            }
        }

        let content = std::fs::read_to_string(&cache_path)
            .map_err(|e| CardDatabaseError::IoError(e.to_string()))?;

        self.parse_cards_json(&content)?;
        info!(
            "Loaded {} cards from cache ({} BG heroes)",
            self.by_card_id.len(),
            self.bg_heroes().count()
        );

        Ok(true)
    }

    /// Download cards.json and cache it.
    async fn download_and_cache(&mut self) -> Result<(), CardDatabaseError> {
        info!("Downloading cards.json from HearthstoneJSON...");

        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| CardDatabaseError::NetworkError(e.to_string()))?;

        let response = client
            .get(CARDS_JSON_URL)
            .send()
            .await
            .map_err(|e| CardDatabaseError::NetworkError(e.to_string()))?;

        if !response.status().is_success() {
            return Err(CardDatabaseError::NetworkError(format!(
                "HTTP {}: {}",
                response.status(),
                response.status().canonical_reason().unwrap_or("Unknown")
            )));
        }

        let content = response
            .text()
            .await
            .map_err(|e| CardDatabaseError::NetworkError(e.to_string()))?;

        // Parse first to validate
        self.parse_cards_json(&content)?;

        // Cache to disk
        std::fs::create_dir_all(&self.data_dir)
            .map_err(|e| CardDatabaseError::IoError(e.to_string()))?;

        let cache_path = self.data_dir.join("cards.json");
        std::fs::write(&cache_path, &content)
            .map_err(|e| CardDatabaseError::IoError(e.to_string()))?;

        info!(
            "Downloaded and cached {} cards ({} BG heroes)",
            self.by_card_id.len(),
            self.bg_heroes().count()
        );

        Ok(())
    }

    /// Parse cards JSON and populate indexes.
    fn parse_cards_json(&mut self, content: &str) -> Result<(), CardDatabaseError> {
        let cards: Vec<CardInfo> = serde_json::from_str(content)
            .map_err(|e| CardDatabaseError::ParseError(e.to_string()))?;

        self.by_card_id.clear();
        self.by_dbf_id.clear();

        for card in cards {
            self.by_dbf_id.insert(card.dbf_id, card.clone());
            self.by_card_id.insert(card.card_id.clone(), card);
        }

        if self.by_card_id.is_empty() {
            return Err(CardDatabaseError::ParseError(
                "No cards found in JSON".to_string(),
            ));
        }

        Ok(())
    }

    /// Get the data directory path.
    pub fn data_dir(&self) -> &PathBuf {
        &self.data_dir
    }
}

impl Default for CardDatabase {
    fn default() -> Self {
        Self::new()
    }
}

/// Errors that can occur with the card database.
#[derive(Debug)]
pub enum CardDatabaseError {
    /// Network error during download
    NetworkError(String),
    /// I/O error reading/writing cache
    IoError(String),
    /// JSON parsing error
    ParseError(String),
}

impl std::fmt::Display for CardDatabaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CardDatabaseError::NetworkError(msg) => write!(f, "Network error: {}", msg),
            CardDatabaseError::IoError(msg) => write!(f, "I/O error: {}", msg),
            CardDatabaseError::ParseError(msg) => write!(f, "Parse error: {}", msg),
        }
    }
}

impl std::error::Error for CardDatabaseError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// An old saved list is used right away when the download takes longer
    /// than the start may wait (issue #12).
    #[test]
    fn old_saved_list_is_used_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cards.json");
        std::fs::write(&path, r#"[{"id":"TB_BaconShop_HERO_01","dbfId":56550,"name":"Millhouse","type":"HERO"}]"#).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 24 * 3600);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut db = CardDatabase::with_data_dir(dir.path().to_path_buf());
        rt.block_on(db.load_quickly(std::time::Duration::ZERO)).unwrap();
        assert_eq!(db.card_id_to_dbf_id("TB_BaconShop_HERO_01"), Some(56550));
    }

    #[test]
    fn test_card_info_is_bg_hero() {
        let bg_hero = CardInfo {
            card_id: "TB_BaconShop_HERO_01".to_string(),
            dbf_id: 56550,
            name: "Millhouse Manastorm".to_string(),
            card_type: "HERO".to_string(),
            set: "BATTLEGROUNDS".to_string(),
            battlegrounds: true,
            skin_parent_id: None,
            ..Default::default()
        };
        assert!(bg_hero.is_bg_hero());

        let bg_hero2 = CardInfo {
            card_id: "BG_HERO_001".to_string(),
            dbf_id: 12345,
            name: "Some Hero".to_string(),
            card_type: "HERO".to_string(),
            set: "".to_string(),
            battlegrounds: false,
            skin_parent_id: None,
            ..Default::default()
        };
        assert!(bg_hero2.is_bg_hero());

        let regular_hero = CardInfo {
            card_id: "HERO_01".to_string(),
            dbf_id: 274,
            name: "Garrosh Hellscream".to_string(),
            card_type: "HERO".to_string(),
            set: "CORE".to_string(),
            battlegrounds: false,
            skin_parent_id: None,
            ..Default::default()
        };
        assert!(!regular_hero.is_bg_hero());

        let minion = CardInfo {
            card_id: "TB_BaconShop_HERO_01".to_string(),
            dbf_id: 12345,
            name: "Not a hero".to_string(),
            card_type: "MINION".to_string(),
            set: "BATTLEGROUNDS".to_string(),
            battlegrounds: true,
            skin_parent_id: None,
            ..Default::default()
        };
        assert!(!minion.is_bg_hero());
    }

    #[test]
    fn test_card_database_creation() {
        let db = CardDatabase::new();
        assert!(!db.is_loaded());
        assert!(db.is_empty());
        assert_eq!(db.len(), 0);
    }

    #[test]
    fn test_card_database_with_custom_dir() {
        let db = CardDatabase::with_data_dir(PathBuf::from("/tmp/test"));
        assert_eq!(db.data_dir(), &PathBuf::from("/tmp/test"));
    }

    #[test]
    fn test_card_database_parse() {
        let mut db = CardDatabase::with_data_dir(PathBuf::from("/tmp/test"));

        let json = r#"[
            {"id": "TB_BaconShop_HERO_01", "dbfId": 56550, "name": "Millhouse Manastorm", "type": "HERO", "set": "BATTLEGROUNDS"},
            {"id": "CS2_001", "dbfId": 1234, "name": "Goldshire Footman", "type": "MINION", "set": "CORE"}
        ]"#;

        db.parse_cards_json(json).expect("parse should succeed");

        assert!(db.is_loaded());
        assert_eq!(db.len(), 2);

        // Test CardID lookup
        let millhouse = db.get_by_card_id("TB_BaconShop_HERO_01");
        assert!(millhouse.is_some());
        assert_eq!(millhouse.unwrap().name, "Millhouse Manastorm");
        assert_eq!(millhouse.unwrap().dbf_id, 56550);

        // Test DBF ID lookup
        let footman = db.get_by_dbf_id(1234);
        assert!(footman.is_some());
        assert_eq!(footman.unwrap().name, "Goldshire Footman");

        // Test conversions
        assert_eq!(db.card_id_to_dbf_id("TB_BaconShop_HERO_01"), Some(56550));
        assert_eq!(db.dbf_id_to_card_id(1234), Some("CS2_001"));

        // Test hero name lookup
        assert_eq!(
            db.hero_name("TB_BaconShop_HERO_01"),
            Some("Millhouse Manastorm")
        );
        assert!(db.hero_name("CS2_001").is_none()); // Not a hero

        // Test BG heroes
        let bg_heroes: Vec<_> = db.bg_heroes().collect();
        assert_eq!(bg_heroes.len(), 1);
        assert_eq!(bg_heroes[0].name, "Millhouse Manastorm");
    }

    #[test]
    fn test_card_database_error_display() {
        let err = CardDatabaseError::NetworkError("timeout".to_string());
        assert_eq!(err.to_string(), "Network error: timeout");

        let err = CardDatabaseError::IoError("permission denied".to_string());
        assert_eq!(err.to_string(), "I/O error: permission denied");

        let err = CardDatabaseError::ParseError("invalid json".to_string());
        assert_eq!(err.to_string(), "Parse error: invalid json");
    }

    #[test]
    fn test_card_database_empty_json() {
        let mut db = CardDatabase::with_data_dir(PathBuf::from("/tmp/test"));
        let result = db.parse_cards_json("[]");
        assert!(result.is_err());
    }

    #[test]
    fn test_card_database_invalid_json() {
        let mut db = CardDatabase::with_data_dir(PathBuf::from("/tmp/test"));
        let result = db.parse_cards_json("not valid json");
        assert!(result.is_err());
    }
}
