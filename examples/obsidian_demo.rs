//! The new look with sample data (screenshots). DEMO_PART = column (the
//! default: column, counters, odds, minion list, a pinned board) | history
//! | notes | settings. DEMO_IMPORT=<Power.log>[,<Power.log>] first fills the
//! match history from real logs (with made-up rating changes).
use std::sync::{Arc, RwLock};

use battlegrounds_tracker::data::cards::CardDatabase;
use battlegrounds_tracker::services::minion_pool::{self, Live, SpecialKind, Tribe};
use battlegrounds_tracker::services::x11_geometry::WindowGeometry;
use battlegrounds_tracker::ui::composition_viewmodel::CompositionGuidesViewModel;
use battlegrounds_tracker::ui::look;
use battlegrounds_tracker::ui::user_layout as ul;
use gtk4::glib;
use gtk4::prelude::*;

fn main() -> glib::ExitCode {
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };
    if let Ok(logs) = std::env::var("DEMO_IMPORT") {
        use battlegrounds_tracker::services::{game_history, history_import};
        let mut all = Vec::new();
        let mut start = chrono::Local::now().naive_local() - chrono::Duration::hours(30);
        for (k, path) in logs.split(',').enumerate() {
            let mut games = history_import::games_in_log(std::path::Path::new(path), start);
            for (i, g) in games.iter_mut().enumerate() {
                let p = g.place.unwrap_or(4);
                g.rating_change = Some([98, 52, 31, 12, -24, -41, -62, -77][(p - 1).clamp(0, 7) as usize] + (i as i64 % 3) - 1);
                g.imported = k == 0;
            }
            all.extend(games);
            start += chrono::Duration::hours(6);
        }
        println!("imported {} games", all.len());
        game_history::store(all);
        return glib::ExitCode::SUCCESS;
    }
    let app = gtk4::Application::builder().application_id("dev.bgt.obsidiandemo").build();
    app.connect_activate(|app| {
        let hold = app.hold();
        let _ = tracing_subscriber::fmt().with_env_filter("info").try_init();
        let mut db = CardDatabase::new();
        let _ = db.load_cached();
        minion_pool::init(&db);
        let (w, h) = std::env::var("DEMO_GAME")
            .ok()
            .and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())))
            .unwrap_or((1920u32, 1080u32));
        *battlegrounds_tracker::services::mmr::GAME_GEOMETRY.lock().unwrap() = Some(WindowGeometry { x: 0, y: 0, width: w, height: h });
        let pool = minion_pool::pool().unwrap();
        let anomaly = pool.specials_of(SpecialKind::Anomaly).find(|s| s.name == "Golden Arena").or_else(|| pool.specials_of(SpecialKind::Anomaly).next()).map(|s| s.dbf_id);
        let deity = pool.specials_of(SpecialKind::Deity).find(|s| s.name == "C'Thun").map(|s| s.dbf_id);
        minion_pool::demo_set_live(Live {
            in_game: true,
            tribes: vec![Tribe::Aberration, Tribe::Beast, Tribe::Demon, Tribe::Dragon, Tribe::Pirate],
            tribes_exact: true,
            tier: 4,
            max_tier: 6,
            turn: 9,
            anomaly,
            deity,
            ..Default::default()
        });
        use battlegrounds_tracker::services::session;
        session::record_menu_rating(10_210);
        for (p, r) in [(1, 10_308), (5, 10_284), (3, 10_325), (8, 10_248), (2, 10_286)] {
            session::record_game_end(Some(p));
            session::record_menu_rating(r);
        }
        ul::set_choice(look::key::LOOK, "obsidian");
        if let Ok(a) = std::env::var("DEMO_ACCENT") {
            ul::set_choice(look::key::ACCENT, &a);
        }
        if let Ok(s) = std::env::var("DEMO_TRIBES") {
            ul::set_tribe_icons(match s.as_str() {
                "letters" => ul::TribeIcons::Letters,
                "symbols" => ul::TribeIcons::Symbols,
                _ => ul::TribeIcons::Art,
            });
        }
        let part = std::env::var("DEMO_PART").unwrap_or_else(|_| "column".into());
        match part.as_str() {
            "history" => battlegrounds_tracker::ui::panels::history_window::open(),
            "notes" => battlegrounds_tracker::ui::panels::patch_notes::open(),
            "settings" => battlegrounds_tracker::ui::settings_window::open(),
            _ => {
                let col = battlegrounds_tracker::ui::panels::column::Column::new();
                let vm = Arc::new(RwLock::new(CompositionGuidesViewModel::new()));
                let list = battlegrounds_tracker::ui::panels::minion_tiers::MinionTiersPanel::new(vm);
                let view = std::env::var("DEMO_VIEW").unwrap_or_default();
                let l = list.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || {
                    l.demo_open(&view);
                    if std::env::var("DEMO_MENU").is_ok() {
                        look::run("demo_open_menu");
                    }
                });
                // Names, ratings and tier badges by the portraits.
                use battlegrounds_tracker::services::hs_memory::{self, MemView, TileInfo};
                use battlegrounds_tracker::services::mmr::{PLAYER_RATINGS, PlayerRating};
                let rows = [("Bobsbuddy", Some(10412), 1204), ("TripleGold", Some(11616), 1064), ("Murlocking", Some(10801), 1660), ("tavernrat", Some(10179), 1515),
                    ("Fireside", Some(10955), 1350), ("HellKaiser", Some(10286), 1388), ("Pirate Pete", Some(10528), 1277), ("Goldrinn", Some(10044), 1719)];
                *PLAYER_RATINGS.lock().unwrap() = rows.iter().enumerate().map(|(i, (n, r, k))| PlayerRating {
                    player_id: i as i32 + 1, name: n.to_string(), rating: *r, rank: r.map(|_| *k as u32), region: r.map(|_| "EU".into()),
                }).collect();
                let places: Vec<(i32, i32)> = (1..=8).map(|i| (i, i)).collect();
                let boards = [(1, 0, 0), (1, 20, 1), (1, 17, 1), (1, 23, 1), (1, 20, 1), (1, 126, 1), (1, 15, 1), (1, 20, 1)];
                hs_memory::demo_set_view(MemView {
                    ok: true,
                    places: places.clone(),
                    tiles: places
                        .iter()
                        .map(|&(id, place)| {
                            let (tier, race, n) = boards[id as usize - 1];
                            TileInfo { player_id: id, place, tier: Some(tier), tribe: (n > 0).then_some((race, n)), triples: None }
                        })
                        .collect(),
                    ..Default::default()
                });
                let mut live = minion_pool::live();
                live.places = places;
                live.last_opponent = Some(3);
                minion_pool::demo_set_live(live);
                let pm = battlegrounds_tracker::ui::panels::portrait_mmr::PortraitMmr::new();
                let pt = battlegrounds_tracker::ui::panels::portrait_tribes::PortraitTribes::new();
                std::mem::forget((col, list, pm, pt));
            }
        }
        look::apply();
        std::mem::forget(hold);
    });
    app.run_with_args::<&str>(&[])
}
