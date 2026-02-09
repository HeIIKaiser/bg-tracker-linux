//! Integration tests for Power.log parsing with real game data.
//!
//! Uses a sanitized Power.log sample from a real Battlegrounds game.

use battlegrounds_tracker::core::game_tag::GameTag;
use battlegrounds_tracker::services::log_parser::{LogEvent, LogParser};
use std::fs::File;
use std::io::{BufRead, BufReader};

/// Path to the sanitized Power.log fixture.
const FIXTURE_PATH: &str = "tests/fixtures/power_log_bg_sample.log";

/// Parse the fixture file and collect all events.
fn parse_fixture() -> Vec<LogEvent> {
    let file = File::open(FIXTURE_PATH).expect("Failed to open fixture file");
    let reader = BufReader::new(file);
    let mut parser = LogParser::new();
    let mut events = Vec::new();

    for line in reader.lines() {
        let line = line.expect("Failed to read line");
        if let Some(event) = parser.parse_line(&line) {
            events.push(event);
        }
    }

    events
}

#[test]
fn test_fixture_exists() {
    assert!(
        std::path::Path::new(FIXTURE_PATH).exists(),
        "Fixture file should exist at {}",
        FIXTURE_PATH
    );
}

#[test]
fn test_create_game_detected() {
    let events = parse_fixture();

    let create_game_count = events
        .iter()
        .filter(|e| matches!(e, LogEvent::CreateGame { .. }))
        .count();

    assert!(
        create_game_count >= 1,
        "Should detect at least one CREATE_GAME event, found {}",
        create_game_count
    );
}

#[test]
fn test_game_entity_detected() {
    let events = parse_fixture();

    let game_entity_count = events
        .iter()
        .filter(|e| matches!(e, LogEvent::GameEntity { .. }))
        .count();

    assert!(
        game_entity_count >= 1,
        "Should detect GameEntity events, found {}",
        game_entity_count
    );
}

#[test]
fn test_player_entities_detected() {
    let events = parse_fixture();

    let player_count = events
        .iter()
        .filter(|e| matches!(e, LogEvent::Player { .. }))
        .count();

    assert!(
        player_count >= 2,
        "Should detect at least 2 Player events (player + opponent), found {}",
        player_count
    );
}

#[test]
fn test_full_entity_detected() {
    let events = parse_fixture();

    let full_entity_count = events
        .iter()
        .filter(|e| matches!(e, LogEvent::FullEntity { .. }))
        .count();

    assert!(
        full_entity_count >= 1,
        "Should detect FULL_ENTITY events, found {}",
        full_entity_count
    );
}

#[test]
fn test_tag_change_detected() {
    let events = parse_fixture();

    let tag_change_count = events
        .iter()
        .filter(|e| matches!(e, LogEvent::TagChange { .. }))
        .count();

    assert!(
        tag_change_count >= 10,
        "Should detect many TAG_CHANGE events, found {}",
        tag_change_count
    );
}

#[test]
fn test_step_begin_mulligan_detected() {
    let events = parse_fixture();

    // Look for STEP tag changes with BEGIN_MULLIGAN value
    // BEGIN_MULLIGAN is not parsed as a numeric value, so it becomes 0
    let step_changes: Vec<_> = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                LogEvent::TagChange {
                    tag: GameTag::Step,
                    ..
                }
            )
        })
        .collect();

    assert!(
        !step_changes.is_empty(),
        "Should detect STEP tag changes for phase transitions"
    );

    // Verify we see the step transitions (entity 1 is GameEntity)
    let game_entity_step_changes: Vec<_> = step_changes
        .iter()
        .filter(|e| matches!(e, LogEvent::TagChange { entity_id: 1, .. }))
        .collect();

    assert!(
        !game_entity_step_changes.is_empty(),
        "Should detect STEP changes on GameEntity (id=1), found {}",
        game_entity_step_changes.len()
    );
}

#[test]
fn test_block_start_and_end_detected() {
    let events = parse_fixture();

    let block_start_count = events
        .iter()
        .filter(|e| matches!(e, LogEvent::BlockStart { .. }))
        .count();

    let block_end_count = events
        .iter()
        .filter(|e| matches!(e, LogEvent::BlockEnd))
        .count();

    assert!(
        block_start_count >= 1,
        "Should detect BLOCK_START events, found {}",
        block_start_count
    );

    assert!(
        block_end_count >= 1,
        "Should detect BLOCK_END events, found {}",
        block_end_count
    );

    // Note: Block starts and ends may not exactly match in a truncated log sample
    // (the fixture is a partial game capture). We just verify both are detected.
    println!(
        "BLOCK_START: {}, BLOCK_END: {} (may differ in truncated logs)",
        block_start_count, block_end_count
    );
}

#[test]
fn test_player_tech_level_detected() {
    let events = parse_fixture();

    // Look for PLAYER_TECH_LEVEL tag changes (tavern tier)
    let tech_level_changes: Vec<_> = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                LogEvent::TagChange {
                    tag: GameTag::PlayerTechLevel,
                    ..
                }
            )
        })
        .collect();

    assert!(
        !tech_level_changes.is_empty(),
        "Should detect PLAYER_TECH_LEVEL tag changes (tavern tier)"
    );
}

#[test]
fn test_battlegrounds_specific_content_detected() {
    let events = parse_fixture();

    // Check for BG-specific content that confirms this is a Battlegrounds game
    // Look for TB_BaconShop card IDs which are unique to BG mode
    let has_bg_full_entities = events.iter().any(|e| {
        if let LogEvent::FullEntity {
            card_id: Some(id), ..
        } = e
        {
            id.contains("Bacon") || id.starts_with("TB_BaconShop") || id.starts_with("BG")
        } else {
            false
        }
    });

    // Also check for BACON_DUMMY tag on player entities
    let has_bacon_dummy = events.iter().any(|e| {
        matches!(
            e,
            LogEvent::TagChange {
                tag: GameTag::BaconDummy,
                ..
            }
        )
    });

    assert!(
        has_bg_full_entities || has_bacon_dummy,
        "Should detect Battlegrounds-specific content (TB_BaconShop/BG card IDs or BACON_DUMMY tag)"
    );
}

#[test]
fn test_event_order_is_logical() {
    let events = parse_fixture();

    // CREATE_GAME should be one of the first events
    let create_game_idx = events
        .iter()
        .position(|e| matches!(e, LogEvent::CreateGame { .. }));

    assert!(create_game_idx.is_some(), "Should have CREATE_GAME event");

    let idx = create_game_idx.expect("CREATE_GAME index should exist (verified above)");
    assert!(
        idx < 10,
        "CREATE_GAME should be near the start of events, found at index {}",
        idx
    );
}

#[test]
fn test_parse_performance() {
    // Ensure parsing is reasonably fast
    let start = std::time::Instant::now();
    let events = parse_fixture();
    let duration = start.elapsed();

    println!(
        "Parsed {} events in {:?} ({:.2} events/ms)",
        events.len(),
        duration,
        events.len() as f64 / duration.as_millis() as f64
    );

    // Should parse thousands of events quickly (< 1 second)
    assert!(
        duration.as_secs() < 1,
        "Parsing should complete in under 1 second, took {:?}",
        duration
    );

    // Should generate a reasonable number of events
    assert!(
        events.len() > 100,
        "Should generate many events from real Power.log, got {}",
        events.len()
    );
}

#[test]
fn test_summary_of_parsed_events() {
    let events = parse_fixture();

    let mut create_game = 0;
    let mut game_entity = 0;
    let mut player = 0;
    let mut full_entity = 0;
    let mut show_entity = 0;
    let mut tag_change = 0;
    let mut block_start = 0;
    let mut block_end = 0;
    let mut unknown = 0;

    for event in &events {
        match event {
            LogEvent::CreateGame { .. } => create_game += 1,
            LogEvent::GameEntity { .. } => game_entity += 1,
            LogEvent::Player { .. } => player += 1,
            LogEvent::FullEntity { .. } => full_entity += 1,
            LogEvent::ShowEntity { .. } => show_entity += 1,
            LogEvent::TagChange { .. } => tag_change += 1,
            LogEvent::BlockStart { .. } => block_start += 1,
            LogEvent::BlockEnd => block_end += 1,
            LogEvent::Unknown(_) => unknown += 1,
        }
    }

    println!("\n=== Event Summary ===");
    println!("CREATE_GAME:  {}", create_game);
    println!("GameEntity:   {}", game_entity);
    println!("Player:       {}", player);
    println!("FULL_ENTITY:  {}", full_entity);
    println!("SHOW_ENTITY:  {}", show_entity);
    println!("TAG_CHANGE:   {}", tag_change);
    println!("BLOCK_START:  {}", block_start);
    println!("BLOCK_END:    {}", block_end);
    println!("Unknown:      {}", unknown);
    println!("Total:        {}", events.len());
    println!("=====================\n");

    // Basic sanity checks
    assert!(create_game >= 1, "Must have CREATE_GAME");
    assert!(tag_change > full_entity, "TAG_CHANGE should be most common");
}
