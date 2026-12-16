//! Rings over the shop row of a 4K frame: 4 minions and a spell.
//! DEMO_EDIT=1 rings every card (layout mode).
use battlegrounds_tracker::services::minion_pool::{self, Live, ShopSlot};
use battlegrounds_tracker::services::x11_geometry::WindowGeometry;
use gtk4::glib;
use gtk4::prelude::*;

fn main() -> glib::ExitCode {
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };
    let app = gtk4::Application::builder().application_id("dev.bgt.halosdemo").build();
    app.connect_activate(|app| {
        let hold = app.hold();
        let (w, h) = std::env::var("DEMO_GAME")
            .ok()
            .and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())))
            .unwrap_or((1920u32, 1080u32));
        *battlegrounds_tracker::services::mmr::GAME_GEOMETRY.lock().unwrap() =
            Some(WindowGeometry { x: 0, y: 0, width: w, height: h });
        let slot = |pos, dbf, spell| ShopSlot { pos, card_id: String::new(), dbf_id: Some(dbf), spell };
        minion_pool::demo_set_live(Live {
            in_game: true,
            shop_slots: vec![slot(1, 101, false), slot(2, 102, false), slot(3, 103, false), slot(4, 104, false), slot(5, 105, true)],
            ..Default::default()
        });
        use battlegrounds_tracker::ui::user_layout as ul;
        ul::set_on(ul::opt::HALOS, true);
        ul::set_pinned_cards(&[102, 105]);
        let p = battlegrounds_tracker::ui::panels::shop_halos::ShopHalos::new();
        if std::env::var("DEMO_EDIT").is_ok() {
            battlegrounds_tracker::ui::layer::set_edit_mode(true);
        }
        std::mem::forget((p, hold));
    });
    app.run_with_args::<&str>(&[])
}
