//! Exercise player bonus updates through the log parser and counter service.
use battlegrounds_tracker::controller::GameController;
use battlegrounds_tracker::core::game_state::BgPlayer;
use battlegrounds_tracker::services::log_parser::LogParser;
use battlegrounds_tracker::services::session::counters_for;

#[test]
fn player_enchantments_and_deity_stats_follow_log_updates() {
    let mut controller = GameController::new(false);
    controller.state_mut().add_player(BgPlayer { entity_id: 2, player_number: 1, is_local: true, ..Default::default() });
    controller.state_mut().entities_mut().get_or_create(2);
    let mut parser = LogParser::new();
    for line in [
        "FULL_ENTITY - Creating ID=20 CardID=BG25_011pe",
        "tag=ATTACHED value=2", "tag=ZONE value=PLAY", "tag=TAG_SCRIPT_DATA_NUM_1 value=7",
        "FULL_ENTITY - Creating ID=21 CardID=BG34_Giant_362pe",
        "tag=ATTACHED value=2", "tag=ZONE value=PLAY", "tag=TAG_SCRIPT_DATA_NUM_1 value=4", "tag=TAG_SCRIPT_DATA_NUM_2 value=4",
        "FULL_ENTITY - Creating ID=22 CardID=BGS_018pe",
        "tag=ATTACHED value=2", "tag=ZONE value=PLAY", "tag=TAG_SCRIPT_DATA_NUM_1 value=6", "tag=TAG_SCRIPT_DATA_NUM_2 value=6",
        "FULL_ENTITY - Creating ID=23 CardID=BG34_Giant_362pe",
        "tag=ATTACHED value=3", "tag=ZONE value=PLAY", "tag=TAG_SCRIPT_DATA_NUM_1 value=100", "tag=TAG_SCRIPT_DATA_NUM_2 value=100",
        "TAG_CHANGE Entity=2 tag=BACON_OLD_GOD_ATTACK value=3",
        "TAG_CHANGE Entity=2 tag=BACON_OLD_GOD_HEALTH value=2",
        "BLOCK_END", "BLOCK_END",
    ] {
        let line = format!("D 03:10:16.0625380 GameState.DebugPrintPower() - {line}");
        if let Some(event) = parser.parse_line(&line) {
            controller.process_event::<fn(&str) -> Option<String>>(event, None);
        }
    }
    let counters = counters_for(controller.state());
    for (label, value) in [("Undead attack", "+7"), ("Beasts", "+10/+10"), ("Deity", "+2/+1")] {
        assert_eq!(counters.iter().find(|c| c.label == label).map(|c| c.value.as_str()), Some(value));
    }
}
