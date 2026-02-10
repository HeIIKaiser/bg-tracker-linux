//! Power.log parser for Hearthstone.
//!
//! Parses log lines into structured events that can be used
//! to track game state.

use lazy_static::lazy_static;
use regex::Regex;
use thiserror::Error;

use crate::core::entity::EntityId;
use crate::core::game_tag::GameTag;

/// Errors that can occur during log parsing.
#[derive(Debug, Error)]
pub enum ParseError {
    #[error("Invalid log line format: {0}")]
    InvalidFormat(String),

    #[error("Unknown event type: {0}")]
    UnknownEvent(String),
}

/// Result type for parsing operations.
pub type Result<T> = std::result::Result<T, ParseError>;

/// Events parsed from Power.log.
#[derive(Debug, Clone, PartialEq)]
pub enum LogEvent {
    /// A new game has started.
    CreateGame { game_entity_id: EntityId },

    /// A new entity has been created.
    FullEntity {
        entity_id: EntityId,
        card_id: Option<String>,
        tags: Vec<(GameTag, i32)>,
    },

    /// An entity has been revealed/shown.
    ShowEntity {
        entity_id: EntityId,
        card_id: String,
        tags: Vec<(GameTag, i32)>,
    },

    /// A tag value has changed.
    TagChange {
        entity_id: EntityId,
        tag: GameTag,
        value: i32,
    },

    /// A block of actions has started.
    BlockStart {
        block_type: String,
        entity_id: EntityId,
    },

    /// A block of actions has ended.
    BlockEnd,

    /// A player entity has been created.
    Player {
        entity_id: EntityId,
        player_id: i32,
        name: String,
    },

    /// Game entity tag (at game start).
    GameEntity {
        entity_id: EntityId,
        tags: Vec<(GameTag, i32)>,
    },

    /// Line couldn't be parsed (stored for debugging).
    Unknown(String),
}

lazy_static! {
    // CREATE_GAME GameEntity EntityID=1
    static ref CREATE_GAME_RE: Regex = Regex::new(
        r"CREATE_GAME"
    ).unwrap();

    // GameEntity EntityID=1
    static ref GAME_ENTITY_RE: Regex = Regex::new(
        r"GameEntity EntityID=(\d+)"
    ).unwrap();

    // Player EntityID=2 PlayerID=1 GameAccountId=[hi=144115198130930503 lo=123456789]
    static ref PLAYER_RE: Regex = Regex::new(
        r"Player EntityID=(\d+) PlayerID=(\d+)"
    ).unwrap();

    // FULL_ENTITY - Creating ID=4 CardID=TB_BaconShop_HERO_01
    static ref FULL_ENTITY_RE: Regex = Regex::new(
        r"FULL_ENTITY - Creating ID=(\d+)(?: CardID=(\S+))?"
    ).unwrap();

    // SHOW_ENTITY - Updating Entity=[entityName=UNKNOWN ENTITY [cardType=INVALID] id=5 zone=DECK zonePos=0 cardId= player=1] CardID=CS2_092
    static ref SHOW_ENTITY_RE: Regex = Regex::new(
        r"SHOW_ENTITY - Updating Entity=.*?id=(\d+).*?CardID=(\S+)"
    ).unwrap();

    // TAG_CHANGE Entity=[entityName=GameEntity id=1 zone=PLAY zonePos=0 cardId= player=1] tag=STEP value=BEGIN_MULLIGAN
    // TAG_CHANGE Entity=2 tag=MULLIGAN_STATE value=DONE
    // TAG_CHANGE Entity=GameEntity tag=STEP value=BEGIN_MULLIGAN  (named entity without brackets)
    static ref TAG_CHANGE_RE: Regex = Regex::new(
        r"TAG_CHANGE Entity=(?:\[.*?id=(\d+).*?\]|(\d+)|GameEntity) tag=(\w+) value=(\S+)"
    ).unwrap();

    // BLOCK_START BlockType=TRIGGER Entity=[entityName=BaconShopBob id=3 zone=PLAY zonePos=0 cardId=TB_BaconShop_HERO_PH player=1]
    static ref BLOCK_START_RE: Regex = Regex::new(
        r"BLOCK_START BlockType=(\w+) Entity=(?:\[.*?id=(\d+).*?\]|(\d+))"
    ).unwrap();

    // BLOCK_END
    static ref BLOCK_END_RE: Regex = Regex::new(
        r"BLOCK_END"
    ).unwrap();

    // tag=ZONE value=HAND (inside entity blocks)
    static ref TAG_RE: Regex = Regex::new(
        r"tag=(\w+) value=(\S+)"
    ).unwrap();
}

/// Parser for Power.log lines.
#[derive(Debug, Default)]
pub struct LogParser {
    /// Lines accumulated for multi-line entities.
    pending_lines: Vec<String>,
    /// Current entity being built (for multi-line parsing).
    current_entity: Option<PendingEntity>,
}

#[derive(Debug)]
struct PendingEntity {
    entity_id: EntityId,
    card_id: Option<String>,
    tags: Vec<(GameTag, i32)>,
    is_show_entity: bool,
}

impl LogParser {
    /// Creates a new log parser.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses a single log line into an event.
    ///
    /// Returns `None` for lines that are part of a multi-line block
    /// or don't represent a meaningful event.
    pub fn parse_line(&mut self, line: &str) -> Option<LogEvent> {
        let line = line.trim();

        // Skip empty lines and non-Power lines
        // We parse both GameState.DebugPrintPower and PowerTaskList.DebugPrintPower
        // GameState contains the "source of truth", PowerTaskList contains duplicates
        if line.is_empty() {
            return None;
        }

        let is_game_state = line.contains("GameState.DebugPrintPower");
        let is_power_task_list = line.contains("PowerTaskList.DebugPrintPower");

        if !is_game_state && !is_power_task_list {
            return None;
        }

        // Extract the actual content after the prefix
        let content = Self::extract_content(line)?;

        // Check if we're accumulating a multi-line entity
        if let Some(ref mut pending) = self.current_entity {
            if content.starts_with("tag=") {
                // This is a tag line for the current entity
                if let Some((tag, value)) = Self::parse_tag_line(content) {
                    pending.tags.push((tag, value));
                }
                return None;
            } else {
                // End of the entity block, emit it
                // Safety: We're inside `if let Some(ref mut pending) = self.current_entity`
                // so take() will always return Some
                let entity = self.current_entity.take().expect("current_entity was Some");
                let event = if entity.is_show_entity {
                    LogEvent::ShowEntity {
                        entity_id: entity.entity_id,
                        card_id: entity.card_id.unwrap_or_default(),
                        tags: entity.tags,
                    }
                } else {
                    LogEvent::FullEntity {
                        entity_id: entity.entity_id,
                        card_id: entity.card_id,
                        tags: entity.tags,
                    }
                };

                // Also parse the current line
                if self.parse_content(content).is_some() {
                    // We have two events; emit the first one, store the second
                    // For simplicity, we'll just return the entity event
                    // The next call will re-parse this line
                    self.pending_lines.push(content.to_string());
                }

                return Some(event);
            }
        }

        // Check if there are pending lines to process first
        if !self.pending_lines.is_empty() {
            let pending = self.pending_lines.remove(0);
            if let Some(event) = self.parse_content(&pending) {
                return Some(event);
            }
        }

        self.parse_content(content)
    }

    fn extract_content(line: &str) -> Option<&str> {
        // Power log lines look like:
        // D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     TAG_CHANGE Entity=...
        // D 12:34:56.7890123 GameState.DebugPrintPower() -     TAG_CHANGE Entity=...
        // Note: There are typically leading spaces after " - " that we need to trim

        // Try GameState first (primary source), then PowerTaskList
        let prefixes = ["GameState.DebugPrintPower", "PowerTaskList.DebugPrintPower"];

        for prefix in prefixes {
            if let Some(idx) = line.find(prefix) {
                // Find the content after the method call
                if let Some(dash_idx) = line[idx..].find(" - ") {
                    let content = &line[idx + dash_idx + 3..];
                    return Some(content.trim_start());
                }
                if let Some(paren_idx) = line[idx..].find(") ") {
                    let content = &line[idx + paren_idx + 2..];
                    return Some(content.trim_start());
                }
            }
        }
        None
    }

    fn parse_content(&mut self, content: &str) -> Option<LogEvent> {
        // Try each pattern in order of likelihood

        // TAG_CHANGE (most common)
        if let Some(caps) = TAG_CHANGE_RE.captures(content) {
            // Entity can be: [...]id=X[...], numeric ID, or "GameEntity" (which is always entity 1)
            let entity_id: EntityId = caps
                .get(1)
                .or_else(|| caps.get(2))
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(1); // GameEntity case - always entity_id 1
            let tag_name = caps.get(3)?.as_str();
            let value_str = caps.get(4)?.as_str();
            let value = Self::parse_value(value_str);
            let tag = GameTag::from_name(tag_name);

            return Some(LogEvent::TagChange {
                entity_id,
                tag,
                value,
            });
        }

        // FULL_ENTITY
        if let Some(caps) = FULL_ENTITY_RE.captures(content) {
            let entity_id: EntityId = caps.get(1)?.as_str().parse().ok()?;
            let card_id = caps.get(2).map(|m| m.as_str().to_string());

            // Start accumulating tags
            self.current_entity = Some(PendingEntity {
                entity_id,
                card_id,
                tags: Vec::new(),
                is_show_entity: false,
            });
            return None;
        }

        // SHOW_ENTITY
        if let Some(caps) = SHOW_ENTITY_RE.captures(content) {
            let entity_id: EntityId = caps.get(1)?.as_str().parse().ok()?;
            let card_id = caps.get(2)?.as_str().to_string();

            self.current_entity = Some(PendingEntity {
                entity_id,
                card_id: Some(card_id),
                tags: Vec::new(),
                is_show_entity: true,
            });
            return None;
        }

        // BLOCK_START
        if let Some(caps) = BLOCK_START_RE.captures(content) {
            let block_type = caps.get(1)?.as_str().to_string();
            let entity_id: EntityId = caps
                .get(2)
                .or_else(|| caps.get(3))
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0);

            return Some(LogEvent::BlockStart {
                block_type,
                entity_id,
            });
        }

        // BLOCK_END
        if BLOCK_END_RE.is_match(content) {
            return Some(LogEvent::BlockEnd);
        }

        // CREATE_GAME
        if CREATE_GAME_RE.is_match(content) {
            return Some(LogEvent::CreateGame { game_entity_id: 1 });
        }

        // GameEntity
        if let Some(caps) = GAME_ENTITY_RE.captures(content) {
            let entity_id: EntityId = caps.get(1)?.as_str().parse().ok()?;
            return Some(LogEvent::GameEntity {
                entity_id,
                tags: Vec::new(),
            });
        }

        // Player
        if let Some(caps) = PLAYER_RE.captures(content) {
            let entity_id: EntityId = caps.get(1)?.as_str().parse().ok()?;
            let player_id: i32 = caps.get(2)?.as_str().parse().ok()?;
            return Some(LogEvent::Player {
                entity_id,
                player_id,
                name: String::new(), // Name is usually in a separate field
            });
        }

        None
    }

    fn parse_tag_line(line: &str) -> Option<(GameTag, i32)> {
        let caps = TAG_RE.captures(line)?;
        let tag_name = caps.get(1)?.as_str();
        let value_str = caps.get(2)?.as_str();
        let value = Self::parse_value(value_str);
        let tag = GameTag::from_name(tag_name);
        Some((tag, value))
    }

    fn parse_value(s: &str) -> i32 {
        // Try to parse as integer first
        if let Ok(n) = s.parse::<i32>() {
            return n;
        }

        // Handle known string values
        match s {
            // Zone values
            "PLAY" => 1,
            "HAND" => 2,
            "DECK" => 3,
            "GRAVEYARD" => 4,
            "SETASIDE" => 5,
            "SECRET" => 6,
            "REMOVEDFROMGAME" => 7,
            // Step values (game phases)
            "BEGIN_MULLIGAN" => 1,
            "MAIN_BEGIN" => 2,
            "MAIN_READY" => 5,
            "MAIN_START_TRIGGERS" => 6,
            "MAIN_START" => 7,
            "MAIN_ACTION" => 8,
            "MAIN_COMBAT" => 9,
            "MAIN_END" => 10,
            "MAIN_CLEANUP" => 11,
            "MAIN_NEXT" => 12,
            "FINAL_WRAPUP" => 13,
            "FINAL_GAMEOVER" => 14,
            // Boolean values
            "True" | "true" | "TRUE" => 1,
            "False" | "false" | "FALSE" => 0,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_tag_change() {
        let mut parser = LogParser::new();
        let line = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     TAG_CHANGE Entity=2 tag=ZONE value=HAND";

        let event = parser.parse_line(line);
        assert!(matches!(
            event,
            Some(LogEvent::TagChange {
                entity_id: 2,
                tag: GameTag::Zone,
                value: 2, // HAND = 2
            })
        ));
    }

    #[test]
    fn test_parse_tag_change_with_entity_block() {
        let mut parser = LogParser::new();
        let line = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     TAG_CHANGE Entity=[entityName=GameEntity id=1 zone=PLAY zonePos=0 cardId= player=1] tag=STEP value=5";

        let event = parser.parse_line(line);
        assert!(matches!(
            event,
            Some(LogEvent::TagChange {
                entity_id: 1,
                tag: GameTag::Step,
                value: 5,
            })
        ));
    }

    #[test]
    fn test_parse_create_game() {
        let mut parser = LogParser::new();
        let line = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() - CREATE_GAME";

        let event = parser.parse_line(line);
        assert!(matches!(event, Some(LogEvent::CreateGame { .. })));
    }

    #[test]
    fn test_parse_block_start() {
        let mut parser = LogParser::new();
        let line = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     BLOCK_START BlockType=TRIGGER Entity=[entityName=BaconShopBob id=3 zone=PLAY zonePos=0 cardId=TB_BaconShop_HERO_PH player=1] EffectCardId= EffectIndex=0 Target=0 SubOption=-1";

        let event = parser.parse_line(line);
        assert!(matches!(
            event,
            Some(LogEvent::BlockStart {
                block_type,
                entity_id: 3,
            }) if block_type == "TRIGGER"
        ));
    }

    #[test]
    fn test_parse_block_end() {
        let mut parser = LogParser::new();
        let line = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     BLOCK_END";

        let event = parser.parse_line(line);
        assert!(matches!(event, Some(LogEvent::BlockEnd)));
    }

    #[test]
    fn test_skip_non_power_lines() {
        let mut parser = LogParser::new();

        assert!(parser.parse_line("").is_none());
        assert!(parser.parse_line("Some other log line").is_none());
        assert!(
            parser
                .parse_line("D 12:34:56 Zone.ChangeZone() - ...")
                .is_none()
        );
    }

    #[test]
    fn test_parse_value() {
        assert_eq!(LogParser::parse_value("42"), 42);
        assert_eq!(LogParser::parse_value("HAND"), 2);
        assert_eq!(LogParser::parse_value("PLAY"), 1);
        assert_eq!(LogParser::parse_value("True"), 1);
        assert_eq!(LogParser::parse_value("False"), 0);
    }
}

#[cfg(test)]
mod game_entity_tests {
    use super::*;

    #[test]
    fn test_parse_game_entity_tag_change() {
        let mut parser = LogParser::new();

        // Test GameEntity (named entity without brackets)
        let line = "D 20:45:39.4166022 PowerTaskList.DebugPrintPower() -     TAG_CHANGE Entity=GameEntity tag=STEP value=BEGIN_MULLIGAN";
        let event = parser.parse_line(line);

        match event {
            Some(LogEvent::TagChange {
                entity_id,
                tag,
                value: _,
            }) => {
                assert_eq!(entity_id, 1, "GameEntity should map to entity_id 1");
                assert_eq!(tag, GameTag::Step);
            }
            other => panic!("Expected TagChange, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_board_visual_state() {
        let mut parser = LogParser::new();

        let line = "D 20:46:57.5953666 PowerTaskList.DebugPrintPower() -     TAG_CHANGE Entity=GameEntity tag=BOARD_VISUAL_STATE value=2";
        let event = parser.parse_line(line);

        match event {
            Some(LogEvent::TagChange {
                entity_id,
                tag,
                value,
            }) => {
                assert_eq!(entity_id, 1, "GameEntity should map to entity_id 1");
                assert_eq!(tag, GameTag::BoardVisualState);
                assert_eq!(value, 2);
            }
            other => panic!("Expected TagChange, got {:?}", other),
        }
    }
}

#[cfg(test)]
mod multi_line_entity_tests {
    use super::*;

    #[test]
    fn test_full_entity_with_tags() {
        let mut parser = LogParser::new();

        // First line starts the FULL_ENTITY block
        let line1 = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     FULL_ENTITY - Creating ID=42 CardID=TB_BaconShop_HERO_01";
        let result1 = parser.parse_line(line1);
        assert!(
            result1.is_none(),
            "FULL_ENTITY should not emit immediately, it waits for tags"
        );

        // Add some tag lines
        let tag1 =
            "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -         tag=ZONE value=PLAY";
        let result2 = parser.parse_line(tag1);
        assert!(result2.is_none(), "Tag lines should accumulate");

        let tag2 =
            "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -         tag=HEALTH value=40";
        let result3 = parser.parse_line(tag2);
        assert!(result3.is_none(), "Tag lines should accumulate");

        // End with a different line (e.g., TAG_CHANGE) to flush the entity
        let line_end = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     TAG_CHANGE Entity=1 tag=TURN value=1";
        let result4 = parser.parse_line(line_end);

        // Should emit the FULL_ENTITY event
        match result4 {
            Some(LogEvent::FullEntity {
                entity_id,
                card_id,
                tags,
            }) => {
                assert_eq!(entity_id, 42);
                assert_eq!(card_id, Some("TB_BaconShop_HERO_01".to_string()));
                assert_eq!(tags.len(), 2);
                assert!(tags.contains(&(GameTag::Zone, 1))); // PLAY = 1
                assert!(tags.contains(&(GameTag::Health, 40)));
            }
            other => panic!("Expected FullEntity, got {:?}", other),
        }
    }

    #[test]
    fn test_full_entity_without_card_id() {
        let mut parser = LogParser::new();

        // FULL_ENTITY without CardID
        let line1 =
            "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     FULL_ENTITY - Creating ID=99";
        let result1 = parser.parse_line(line1);
        assert!(result1.is_none());

        // End the entity block
        let line_end = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     BLOCK_END";
        let result2 = parser.parse_line(line_end);

        match result2 {
            Some(LogEvent::FullEntity {
                entity_id,
                card_id,
                tags,
            }) => {
                assert_eq!(entity_id, 99);
                assert!(card_id.is_none());
                assert!(tags.is_empty());
            }
            other => panic!("Expected FullEntity, got {:?}", other),
        }
    }

    #[test]
    fn test_show_entity_with_tags() {
        let mut parser = LogParser::new();

        // SHOW_ENTITY line
        let line1 = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     SHOW_ENTITY - Updating Entity=[entityName=UNKNOWN ENTITY [cardType=INVALID] id=123 zone=DECK zonePos=0 cardId= player=1] CardID=CS2_092";
        let result1 = parser.parse_line(line1);
        assert!(result1.is_none(), "SHOW_ENTITY should not emit immediately");

        // Add tags
        let tag1 = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -         tag=ATK value=5";
        let result2 = parser.parse_line(tag1);
        assert!(result2.is_none());

        let tag2 =
            "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -         tag=HEALTH value=3";
        let result3 = parser.parse_line(tag2);
        assert!(result3.is_none());

        // End with different line
        let line_end = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     BLOCK_END";
        let result4 = parser.parse_line(line_end);

        match result4 {
            Some(LogEvent::ShowEntity {
                entity_id,
                card_id,
                tags,
            }) => {
                assert_eq!(entity_id, 123);
                assert_eq!(card_id, "CS2_092");
                assert_eq!(tags.len(), 2);
                assert!(tags.contains(&(GameTag::Atk, 5)));
                assert!(tags.contains(&(GameTag::Health, 3)));
            }
            other => panic!("Expected ShowEntity, got {:?}", other),
        }
    }
}

#[cfg(test)]
mod extract_content_tests {
    use super::*;

    #[test]
    fn test_extract_content_game_state() {
        let line = "D 12:34:56.7890123 GameState.DebugPrintPower() -     TAG_CHANGE Entity=1 tag=ZONE value=PLAY";
        let content = LogParser::extract_content(line);
        assert_eq!(content, Some("TAG_CHANGE Entity=1 tag=ZONE value=PLAY"));
    }

    #[test]
    fn test_extract_content_power_task_list() {
        let line = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     BLOCK_START BlockType=PLAY Entity=5";
        let content = LogParser::extract_content(line);
        assert_eq!(content, Some("BLOCK_START BlockType=PLAY Entity=5"));
    }

    #[test]
    fn test_extract_content_without_dash() {
        // Some lines might use ") " instead of " - "
        let line = "D 12:34:56.7890123 GameState.DebugPrintPower() CREATE_GAME";
        let content = LogParser::extract_content(line);
        assert_eq!(content, Some("CREATE_GAME"));
    }

    #[test]
    fn test_extract_content_no_prefix() {
        let line = "Some random line without Power prefix";
        let content = LogParser::extract_content(line);
        assert!(content.is_none());
    }
}

#[cfg(test)]
mod parse_value_tests {
    use super::*;

    #[test]
    fn test_parse_value_zones() {
        assert_eq!(LogParser::parse_value("PLAY"), 1);
        assert_eq!(LogParser::parse_value("HAND"), 2);
        assert_eq!(LogParser::parse_value("DECK"), 3);
        assert_eq!(LogParser::parse_value("GRAVEYARD"), 4);
        assert_eq!(LogParser::parse_value("SETASIDE"), 5);
        assert_eq!(LogParser::parse_value("SECRET"), 6);
        assert_eq!(LogParser::parse_value("REMOVEDFROMGAME"), 7);
    }

    #[test]
    fn test_parse_value_booleans() {
        assert_eq!(LogParser::parse_value("True"), 1);
        assert_eq!(LogParser::parse_value("true"), 1);
        assert_eq!(LogParser::parse_value("TRUE"), 1);
        assert_eq!(LogParser::parse_value("False"), 0);
        assert_eq!(LogParser::parse_value("false"), 0);
        assert_eq!(LogParser::parse_value("FALSE"), 0);
    }

    #[test]
    fn test_parse_value_numbers() {
        assert_eq!(LogParser::parse_value("0"), 0);
        assert_eq!(LogParser::parse_value("1"), 1);
        assert_eq!(LogParser::parse_value("-5"), -5);
        assert_eq!(LogParser::parse_value("12345"), 12345);
    }

    #[test]
    fn test_parse_value_unknown() {
        assert_eq!(LogParser::parse_value("UNKNOWN_VALUE"), 0);
        assert_eq!(LogParser::parse_value("SomeRandomString"), 0);
    }

    #[test]
    fn test_parse_value_step_phases() {
        // These are the critical STEP values for BG phase detection
        assert_eq!(LogParser::parse_value("BEGIN_MULLIGAN"), 1);
        assert_eq!(LogParser::parse_value("MAIN_READY"), 5);
        assert_eq!(LogParser::parse_value("MAIN_START_TRIGGERS"), 6);
        assert_eq!(LogParser::parse_value("MAIN_START"), 7);
        assert_eq!(LogParser::parse_value("MAIN_ACTION"), 8);
        assert_eq!(LogParser::parse_value("MAIN_END"), 10);
        assert_eq!(LogParser::parse_value("MAIN_CLEANUP"), 11);
        assert_eq!(LogParser::parse_value("MAIN_NEXT"), 12);
        assert_eq!(LogParser::parse_value("FINAL_GAMEOVER"), 14);
    }
}

#[cfg(test)]
mod game_entity_block_tests {
    use super::*;

    #[test]
    fn test_parse_game_entity_line() {
        let mut parser = LogParser::new();
        let line = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     GameEntity EntityID=1";

        let event = parser.parse_line(line);
        match event {
            Some(LogEvent::GameEntity { entity_id, tags }) => {
                assert_eq!(entity_id, 1);
                assert!(tags.is_empty());
            }
            other => panic!("Expected GameEntity, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_player_entity() {
        let mut parser = LogParser::new();
        let line = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     Player EntityID=2 PlayerID=1 GameAccountId=[hi=144115198130930503 lo=123456789]";

        let event = parser.parse_line(line);
        match event {
            Some(LogEvent::Player {
                entity_id,
                player_id,
                name,
            }) => {
                assert_eq!(entity_id, 2);
                assert_eq!(player_id, 1);
                assert!(name.is_empty()); // Name is not in the log line
            }
            other => panic!("Expected Player, got {:?}", other),
        }
    }
}

#[cfg(test)]
mod block_start_tests {
    use super::*;

    #[test]
    fn test_block_start_with_numeric_entity() {
        let mut parser = LogParser::new();
        let line = "D 12:34:56.7890123 PowerTaskList.DebugPrintPower() -     BLOCK_START BlockType=ATTACK Entity=42";

        let event = parser.parse_line(line);
        match event {
            Some(LogEvent::BlockStart {
                block_type,
                entity_id,
            }) => {
                assert_eq!(block_type, "ATTACK");
                assert_eq!(entity_id, 42);
            }
            other => panic!("Expected BlockStart, got {:?}", other),
        }
    }
}
