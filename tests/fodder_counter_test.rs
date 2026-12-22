//! Replay fodder enchantment updates from a game log.
use battlegrounds_tracker::controller::GameController;
use battlegrounds_tracker::core::game_state::BgPlayer;
use battlegrounds_tracker::services::log_parser::LogParser;
use battlegrounds_tracker::services::session::counters_for;

#[test]
fn fodder_counter_tracks_the_next_three_refreshes() {
    let mut controller = GameController::new(false);
    controller.state_mut().add_player(BgPlayer {
        entity_id: 14, player_number: 5, is_local: true, ..Default::default()
    });
    controller.state_mut().entities_mut().get_or_create(14);
    let mut parser = LogParser::new();
    let mut feed = |line: &str| {
        if let Some(event) = parser.parse_line(line) {
            controller.process_event::<fn(&str) -> Option<String>>(event, None);
        }
    };
    for line in [
        "D 17:48:31.8695046 GameState.DebugPrintPower() - FULL_ENTITY - Creating ID=3165 CardID=BG35_150pe",
        "D 17:48:31.8695046 GameState.DebugPrintPower() - tag=CONTROLLER value=5",
        "D 17:48:31.8695046 GameState.DebugPrintPower() - tag=ATTACHED value=14",
        "D 17:48:31.8695046 GameState.DebugPrintPower() - tag=ZONE value=PLAY",
        "D 17:48:31.8695046 GameState.DebugPrintPower() - unrelated log line",
        "D 17:48:31.8695046 GameState.DebugPrintPower() - TAG_CHANGE Entity=3165 tag=TAG_SCRIPT_DATA_NUM_1 value=1",
        "D 17:48:31.8695046 GameState.DebugPrintPower() - TAG_CHANGE Entity=3165 tag=TAG_SCRIPT_DATA_NUM_2 value=1",
        "D 17:48:31.8695046 GameState.DebugPrintPower() - TAG_CHANGE Entity=3165 tag=TAG_SCRIPT_DATA_NUM_3 value=1",
    ] { feed(line); }
    drop(feed);
    let shown = |controller: &GameController| counters_for(controller.state()).into_iter()
        .find(|c| c.label == "Fodders next refresh").map(|c| c.value);
    assert_eq!(shown(&controller).as_deref(), Some("1-1-1"));
    for (tag, value, expected) in [
        ("TAG_SCRIPT_DATA_NUM_1", 3, Some("3-1-1")),
        ("TAG_SCRIPT_DATA_NUM_1", 1, Some("1-1-1")),
        ("TAG_SCRIPT_DATA_NUM_3", 0, Some("1-1-0")),
        ("TAG_SCRIPT_DATA_NUM_2", 0, Some("1-0-0")),
        ("TAG_SCRIPT_DATA_NUM_1", 0, None),
    ] {
        let line = format!("D 02:15:23.7419622 GameState.DebugPrintPower() - TAG_CHANGE Entity=[entityName=Fodder Player Enchant [DNT] id=3165 zone=PLAY zonePos=0 cardId=BG35_150pe player=5] tag={tag} value={value}");
        if let Some(event) = parser.parse_line(&line) {
            controller.process_event::<fn(&str) -> Option<String>>(event, None);
        }
        assert_eq!(shown(&controller).as_deref(), expected);
    }
}
