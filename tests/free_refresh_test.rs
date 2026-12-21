//! Replay refresh-button events captured while playing Leaf Through the Pages.
use battlegrounds_tracker::controller::GameController;
use battlegrounds_tracker::core::game_state::BgPlayer;
use battlegrounds_tracker::services::log_parser::LogParser;
use battlegrounds_tracker::services::session::counters_for;

#[test]
fn spell_refreshes_are_shown_until_spent() {
    let mut controller = GameController::new(false);
    controller.state_mut().add_player(BgPlayer {
        entity_id: 21, player_number: 5, is_local: true, ..Default::default()
    });
    controller.state_mut().entities_mut().get_or_create(21);
    let mut parser = LogParser::new();
    let setup = [
        "D 02:24:12.4371171 GameState.DebugPrintPower() - FULL_ENTITY - Creating ID=16041 CardID=TB_BaconShop_8p_Reroll_Button",
        "D 02:24:12.4371171 GameState.DebugPrintPower() - tag=CONTROLLER value=5",
        "D 02:24:12.4371171 GameState.DebugPrintPower() - tag=ZONE value=PLAY",
        "D 02:24:12.4371171 GameState.DebugPrintPower() - unrelated log line",
    ];
    for line in setup {
        if let Some(event) = parser.parse_line(line) {
            controller.process_event::<fn(&str) -> Option<String>>(event, None);
        }
    }
    for value in [3, 2, 1, 0] {
        let line = format!("D 02:25:23.4923896 GameState.DebugPrintPower() - TAG_CHANGE Entity=[entityName=Refresh id=16041 zone=PLAY zonePos=0 cardId=TB_BaconShop_8p_Reroll_Button player=5] tag=BACON_FREE_REFRESH_COUNT value={value}");
        if let Some(event) = parser.parse_line(&line) {
            controller.process_event::<fn(&str) -> Option<String>>(event, None);
        }
        let counter = counters_for(controller.state()).into_iter().find(|c| c.label == "Free refreshes");
        assert_eq!(counter.map(|c| c.value), (value > 0).then(|| value.to_string()));
    }
}
