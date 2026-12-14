//! Renders the session recap from ~/bglnx-tracker/history.json; hover a
//! game for its warband. DEMO_THIEF=1 shows the Thief box instead.
use battlegrounds_tracker::data::cards::CardDatabase;
use battlegrounds_tracker::services::minion_pool::{self, Live, Thief};
use battlegrounds_tracker::services::x11_geometry::WindowGeometry;
use gtk4::glib;
use gtk4::prelude::*;

fn main() -> glib::ExitCode {
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };
    let app = gtk4::Application::builder().application_id("dev.bgt.recapdemo").build();
    app.connect_activate(|app| {
        let hold = app.hold();
        let _ = tracing_subscriber::fmt().with_env_filter("debug").try_init();
        let mut db = CardDatabase::new();
        let _ = db.load_cached();
        minion_pool::init(&db);
        let (w, h) = std::env::var("DEMO_GAME")
            .ok()
            .and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())))
            .unwrap_or((1920u32, 1080u32));
        *battlegrounds_tracker::services::mmr::GAME_GEOMETRY.lock().unwrap() =
            Some(WindowGeometry { x: 0, y: 0, width: w, height: h });
        let thief = std::env::var("DEMO_THIEF").is_ok().then_some(Thief::Plain);
        minion_pool::demo_set_live(Live { in_game: true, thief, ..Default::default() });
        battlegrounds_tracker::services::session::record_menu_rating(6480);
        battlegrounds_tracker::services::session::record_menu_rating(6612);
        use battlegrounds_tracker::ui::user_layout::{self as ul, opt};
        ul::set_choice(opt::SESSION_LOOK, "new");
        ul::set_on(opt::SESSION, true);
        let css = gtk4::CssProvider::new();
        css.load_from_string(&battlegrounds_tracker::ui::panels::OpponentBoardPopup::apply_css());
        gtk4::style_context_add_provider_for_display(&gtk4::gdk::Display::default().unwrap(), &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
        let a = battlegrounds_tracker::ui::panels::session_recap::SessionRecap::new();
        let b = battlegrounds_tracker::ui::panels::last_warband::LastWarband::new();
        std::mem::forget((a, b, hold));
    });
    app.run_with_args::<&str>(&[])
}
