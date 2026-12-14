//! Renders the ratings next to the portraits with sample players.
use battlegrounds_tracker::services::minion_pool::{self, Live};
use battlegrounds_tracker::services::mmr::{PLAYER_RATINGS, PlayerRating};
use battlegrounds_tracker::services::x11_geometry::WindowGeometry;
use gtk4::glib;
use gtk4::prelude::*;

fn main() -> glib::ExitCode {
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };
    let app = gtk4::Application::builder().application_id("dev.bgt.pmmrdemo").build();
    app.connect_activate(|app| {
        let hold = app.hold();
        let (w, h) = std::env::var("DEMO_GAME")
            .ok()
            .and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())))
            .unwrap_or((1920u32, 1080u32));
        *battlegrounds_tracker::services::mmr::GAME_GEOMETRY.lock().unwrap() =
            Some(WindowGeometry { x: 0, y: 0, width: w, height: h });
        let rows = [("Fireside", Some(11616), 64), ("Bobsbuddy", Some(9404), 245), ("HellKaiser", Some(9079), 315),
            ("tavernrat", None, 0), ("Леший", Some(17526), 1), ("", None, 0), ("Murlocking", Some(8001), 2660), ("TripleGold", Some(17120), 2)];
        *PLAYER_RATINGS.lock().unwrap() = rows.iter().enumerate().map(|(i, (n, r, k))| PlayerRating {
            player_id: i as i32 + 1, name: n.to_string(), rating: *r, rank: r.map(|_| *k as u32), region: r.map(|_| "EU".into()),
        }).collect();
        use battlegrounds_tracker::services::hs_memory::{self, MemView, TileInfo};
        use battlegrounds_tracker::services::minion_pool::Tribe;
        let places: Vec<(i32, i32)> = (1..=8).map(|i| (i, 9 - i)).collect();
        // (tier, race id, count): pirate, mech, murloc, elemental, pirate, undead, mech, tie
        let boards = [(4, 14, 2), (4, 17, 4), (3, 11, 3), (5, 23, 5), (4, 18, 4), (5, 14, 7), (5, 17, 5), (6, 23, 6)];
        hs_memory::demo_set_view(MemView {
            ok: true,
            places: places.clone(),
            tiles: places
                .iter()
                .map(|&(id, place)| {
                    let (tier, race, n) = boards[id as usize - 1];
                    TileInfo { player_id: id, place, tier: Some(tier), tribe: (id != 3).then_some((race, n)), triples: None }
                })
                .collect(),
            ..Default::default()
        });
        if let Ok(style) = std::env::var("DEMO_TRIBES") {
            use battlegrounds_tracker::ui::user_layout::{self, TribeIcons};
            user_layout::set_tribe_icons(match style.as_str() {
                "letters" => TribeIcons::Letters,
                "symbols" => TribeIcons::Symbols,
                "off" => TribeIcons::Off,
                _ => TribeIcons::Art,
            });
        }
        minion_pool::demo_set_live(Live {
            in_game: true,
            places,
            tribes: vec![Tribe::Elemental, Tribe::Mech, Tribe::Murloc, Tribe::Pirate, Tribe::Undead],
            tribes_exact: true,
            ..Default::default()
        });
        std::mem::forget((
            battlegrounds_tracker::ui::panels::portrait_mmr::PortraitMmr::new(),
            battlegrounds_tracker::ui::panels::portrait_tribes::PortraitTribes::new(),
            hold,
        ));
    });
    app.run_with_args::<&str>(&[])
}
