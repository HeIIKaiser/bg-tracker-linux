//! Renders the odds box with sample odds. DEMO_FOLDED=1 folds it.
use std::sync::{Arc, RwLock};

use battlegrounds_tracker::services::minion_pool::{self, Live};
use battlegrounds_tracker::services::x11_geometry::WindowGeometry;
use battlegrounds_tracker::ui::odds_viewmodel::{ODDS_DETAILS, OddsDetails, OddsViewModel};
use gtk4::glib;
use gtk4::prelude::*;

fn main() -> glib::ExitCode {
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };
    let app = gtk4::Application::builder().application_id("dev.bgt.oddsdemo").build();
    app.connect_activate(|app| {
        let hold = app.hold();
        let (w, h) = std::env::var("DEMO_GAME")
            .ok()
            .and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())))
            .unwrap_or((1920u32, 1080u32));
        *battlegrounds_tracker::services::mmr::GAME_GEOMETRY.lock().unwrap() =
            Some(WindowGeometry { x: 0, y: 0, width: w, height: h });
        minion_pool::demo_set_live(Live { in_game: true, ..Default::default() });
        use battlegrounds_tracker::ui::user_layout::{self as ul, opt};
        ul::set_on(opt::ODDS, true);
        ul::set_choice(opt::ODDS_LOOK, "new");
        ul::set_on(opt::ODDS_FOLDED, std::env::var("DEMO_FOLDED").is_ok());
        *ODDS_DETAILS.lock().unwrap() = OddsDetails {
            damage_won: Some(12.2), damage_lost: Some(10.1), lethal_won: Some(8.0), lethal_lost: Some(12.0),
            caveat: std::env::var("DEMO_CAVEAT").is_ok().then_some("Opponent has a secret: odds may be off"),
        };
        let mut vm = OddsViewModel::new();
        vm.on_game_started();
        vm.set_overlay_visible(true);
        vm.on_combat_started();
        let tie: f64 = std::env::var("DEMO_TIE").ok().and_then(|v| v.parse().ok()).unwrap_or(16.0);
        vm.set_result("Bobsbuddy", 62.0, tie, 38.0 - tie, 10000);
        let b = battlegrounds_tracker::ui::panels::odds_box::OddsBox::new(Arc::new(RwLock::new(vm)));
        // DEMO_TOGGLE=1: fold it a few seconds in, like a click.
        if std::env::var("DEMO_TOGGLE").is_ok() {
            glib::timeout_add_local_once(std::time::Duration::from_secs(4), || {
                ul::set_on(opt::ODDS_FOLDED, !ul::on(opt::ODDS_FOLDED, false));
            });
        }
        std::mem::forget((b, hold));
    });
    app.run_with_args::<&str>(&[])
}
