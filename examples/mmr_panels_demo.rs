//! Renders the MMR badge and lobby panel with sample data (for checking
//! the look without a game running).
use gtk4::glib;
use gtk4::prelude::*;
use battlegrounds_tracker::services::mmr::{BadgeKind, LobbyRow, MmrEvent};
use battlegrounds_tracker::services::x11_geometry::WindowGeometry;
use battlegrounds_tracker::ui::panels::mmr_badge::MmrBadge;
use battlegrounds_tracker::ui::panels::mmr_lobby::MmrLobbyPanel;

fn main() -> glib::ExitCode {
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };
    let app = gtk4::Application::builder().application_id("dev.bgt.mmrdemo").build();
    app.connect_activate(|app| {
        let hold = app.hold();
        let badge = MmrBadge::new();
        let lobby = MmrLobbyPanel::new();
        let game = WindowGeometry { x: 0, y: 0, width: 1920, height: 1080 };
        *battlegrounds_tracker::services::mmr::GAME_GEOMETRY.lock().unwrap() = Some(game);

        // Sample counters + session.
        use battlegrounds_tracker::core::game_state::{BgPlayer, GameState};
        use battlegrounds_tracker::core::game_tag::GameTag;
        let mut st = GameState::new();
        st.add_player(BgPlayer { entity_id: 2, player_number: 1, is_local: true, name: "HellKaiser#2265".into(), ..Default::default() });
        let me = st.entities_mut().get_or_create(2);
        for (t, v) in [("BACON_BLOODGEMBUFFATKVALUE", 2), ("BACON_BLOODGEMBUFFHEALTHVALUE", 3),
                       ("TAVERN_SPELL_ATTACK_INCREASE", 1), ("TAVERN_SPELL_HEALTH_INCREASE", 1),
                       ("BACON_PLAYER_EXTRA_GOLD_NEXT_TURN", 2), ("BACON_FODDERS_IN_REFRESH", 2),
                       ("BACON_FREE_REFRESH_COUNT", 1), ("BATTLECRIES_TRIGGERED_THIS_GAME", 9),
                       ("NUM_SPELLS_PLAYED_THIS_GAME", 14)] {
            me.set_tag(GameTag::from_name(t), v);
        }
        battlegrounds_tracker::services::session::observe_state(&st);
        use battlegrounds_tracker::services::session::{record_game_end, record_rating};
        record_rating(8734, 412, "EU");
        for p in [4, 2, 6] { record_game_end(Some(p)); }
        record_rating(8790, 388, "EU");
        let counters = battlegrounds_tracker::ui::panels::counters_panel::CountersPanel::new();
        let session = battlegrounds_tracker::ui::panels::session_panel::SessionPanel::new();
        std::mem::forget((counters, session));
        let rows = [
            ("Mathrais", Some(17120), 2),
            ("haoran9797", None, 0),
            ("Леший", Some(17526), 1),
            ("Chilman", None, 0),
            ("Dejlity", Some(8001), 266),
        ];
        for (i, (n, r, rank)) in rows.iter().enumerate() {
            let ev = MmrEvent::Show {
                anchor_x: 900,
                anchor_y: 212 + 92 * i as i32,
                text: match r {
                    Some(v) => format!("{}  {} MMR · EU #{}", n, v, rank),
                    None => format!("{}  under 8,000", n),
                },
                kind: if r.is_some() { BadgeKind::Rated } else { BadgeKind::Unrated },
                row: Some(LobbyRow {
                    name: n.to_string(),
                    rating: *r,
                    region: r.map(|_| "EU".to_string()),
                    rank: r.map(|_| *rank),
                }),
                game,
            };
            badge.handle(&ev);
            lobby.handle(&ev);
        }
        std::mem::forget((badge, hold));
        std::mem::forget(lobby);
    });
    app.run_with_args::<&str>(&[])
}
