//! Replay player-enchantment events as they appear in Power.log.
use battlegrounds_tracker::controller::GameController;
use battlegrounds_tracker::core::game_state::BgPlayer;
use battlegrounds_tracker::services::log_parser::LogParser;
use battlegrounds_tracker::services::session::counters_for;

#[test]
fn automaton_bonus_tracks_other_summons() {
    let mut controller = GameController::new(false);
    controller.state_mut().add_player(BgPlayer {
        entity_id: 21, player_number: 5, is_local: true, ..Default::default()
    });
    controller.state_mut().entities_mut().get_or_create(21);
    let mut parser = LogParser::new();
    for line in [
        "D 02:24:12.4371171 GameState.DebugPrintPower() - FULL_ENTITY - Creating ID=100 CardID=BG_TTN_401pe",
        "D 02:24:12.4371171 GameState.DebugPrintPower() - tag=ATTACHED value=21",
        "D 02:24:12.4371171 GameState.DebugPrintPower() - tag=ZONE value=PLAY",
        "D 02:24:12.4371171 GameState.DebugPrintPower() - unrelated log line",
    ] {
        if let Some(event) = parser.parse_line(line) {
            controller.process_event::<fn(&str) -> Option<String>>(event, None);
        }
    }
    for (count, expected) in [(1, "+0/+0"), (2, "+4/+2"), (3, "+8/+4"), (5, "+16/+8")] {
        let line = format!("D 02:25:23.4923896 GameState.DebugPrintPower() - TAG_CHANGE Entity=[entityName=Ancestral Automaton id=100 zone=PLAY zonePos=0 cardId=BG_TTN_401pe player=5] tag=TAG_SCRIPT_DATA_NUM_1 value={count}");
        if let Some(event) = parser.parse_line(&line) {
            controller.process_event::<fn(&str) -> Option<String>>(event, None);
        }
        let counter = counters_for(controller.state()).into_iter().find(|c| c.label == "Ancestral Automaton");
        assert_eq!(counter.map(|c| c.value), Some(expected.to_string()));
    }
}
