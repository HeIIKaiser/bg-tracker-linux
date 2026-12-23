//! Renders the last-board popup with sample minions.
use std::sync::Arc;

use battlegrounds_tracker::data::cards::CardDatabase;
use battlegrounds_tracker::services::card_art::CardArtService;
use battlegrounds_tracker::services::minion_pool;
use battlegrounds_tracker::services::opponent_board::{BoardSnapshot, MinionSnapshot};
use battlegrounds_tracker::ui::panels::OpponentBoardPopup;
use gtk4::glib;
use gtk4::prelude::*;

fn main() -> glib::ExitCode {
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };
    let app = gtk4::Application::builder().application_id("dev.bgt.boarddemo").build();
    app.connect_activate(|app| {
        let hold = app.hold();
        let mut db = CardDatabase::new();
        db.load_cached().expect("cards");
        minion_pool::init(&db);
        let popup = OpponentBoardPopup::new(Arc::new(CardArtService::new()));
        let css = gtk4::CssProvider::new();
        css.load_from_string(&OpponentBoardPopup::apply_css());
        gtk4::style_context_add_provider_for_display(
            &gtk4::gdk::Display::default().unwrap(),
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let (w, h) = std::env::var("DEMO_GAME")
            .ok()
            .and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())))
            .unwrap_or((1920u32, 1080u32));
        let s = battlegrounds_tracker::ui::layer::ui_scale().max(1);
        popup.set_game_geometry(0, 0, w / s as u32, h / s as u32);
        let m = |id: &str, a, hp, golden, f: &dyn Fn(&mut MinionSnapshot)| {
            let mut x = MinionSnapshot {
                card_id: id.into(), attack: a, health: hp, golden,
                taunt: false, divine_shield: false, poisonous: false, venomous: false,
                windfury: false, reborn: false, cleave: false, stealth: false, board_position: 0, dark_gifts: Vec::new(),
            };
            f(&mut x);
            x
        };
        let minions = vec![
            m("BG33_893", 779, 526, false, &|_| {}),
            m("BGS_004", 1100, 754, true, &|x| x.divine_shield = true),
            m("BG28_300", 12, 9, false, &|x| x.taunt = true),
            m("BG32_237", 6, 3, false, &|x| { x.reborn = true; x.venomous = true; if std::env::var("DEMO_OBSIDIAN").is_ok() { x.dark_gifts = vec!["BG36_MidGameEffect_000t9".into()]; } }),
            m("BG26_524", 45, 47, true, &|x| { x.taunt = true; x.divine_shield = true; x.windfury = true }),
            m("BG32_891", 3, 4, false, &|_| {}),
            m("BG37_180", 1, 7, false, &|x| x.stealth = true),
        ];
        let snap = BoardSnapshot {
            game_id: "demo".into(), player_number: 3, hero_card_id: "TB_BaconShop_HERO_57".into(),
            hp_left: 24, turn: 11, minions, trinkets: Vec::new(), captured_at: chrono::Utc::now(),
        };
        let popup = std::rc::Rc::new(popup);
        let p = popup.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            for (tier, turn) in [(2, 2), (3, 4), (4, 6), (5, 9)] {
                battlegrounds_tracker::services::tier_history::observe(3, tier, turn);
            }
            for (total, tier) in [(1, 3), (2, 4), (3, 4)] {
                battlegrounds_tracker::services::tier_history::observe_triples(3, total, tier);
            }
            *battlegrounds_tracker::services::mmr::PLAYER_RATINGS.lock().unwrap() = vec![battlegrounds_tracker::services::mmr::PlayerRating {
                player_id: 3, name: "Bobsbuddy".into(), rating: Some(9404), rank: Some(245), region: Some("EU".into()),
            }];
            battlegrounds_tracker::services::hs_memory::demo_set_view(battlegrounds_tracker::services::hs_memory::MemView {
                tiles: vec![battlegrounds_tracker::services::hs_memory::TileInfo {
                    player_id: 3, place: 4, tier: Some(5), tribe: Some((23, 5)), triples: Some(2),
                }],
                ..Default::default()
            });
            battlegrounds_tracker::services::minion_pool::demo_set_live(battlegrounds_tracker::services::minion_pool::Live {
                in_game: true, turn: 13, max_tier: 6, ..Default::default()
            });
            if std::env::var("DEMO_OBSIDIAN").is_ok() {
                battlegrounds_tracker::ui::look::set_look(true);
                let trinkets: Vec<String> = battlegrounds_tracker::services::minion_pool::pool()
                    .map(|p| {
                        p.specials_of(battlegrounds_tracker::services::minion_pool::SpecialKind::LesserTrinket)
                            .take(1)
                            .chain(p.specials_of(battlegrounds_tracker::services::minion_pool::SpecialKind::GreaterTrinket).take(1))
                            .map(|t| t.card_id.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                battlegrounds_tracker::services::game_recap::note_trinkets(3, &trinkets);
                if std::env::var("DEMO_PIN").is_ok() {
                    p.toggle_pin(3);
                }
            }
            if std::env::var("DEMO_CLASSIC").is_ok() {
                battlegrounds_tracker::ui::user_layout::set_choice("board_look", "classic");
            } else {
                battlegrounds_tracker::ui::user_layout::set_choice("board_look", "new");
            }
            if let Ok(z) = std::env::var("DEMO_LAYOUT") {
                // Layout mode with the popup made bigger (issue #13).
                battlegrounds_tracker::ui::user_layout::set_zoom("battlegrounds-tracker-popup", z.parse().unwrap_or(1.3));
                battlegrounds_tracker::ui::layer::set_edit_mode(true);
                p.sync_layout_sample();
            } else if std::env::var("DEMO_UNSEEN").is_ok() {
                p.show("SunManBG", Some(3), None, None, 0, 0);
            } else {
                p.show("Heistbaron Togwaggle", Some(3), Some(&snap), None, 0, 0);
            }
        });
        std::mem::forget((popup, hold));
    });
    app.run_with_args::<&str>(&[])
}
