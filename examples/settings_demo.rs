//! Opens the settings window on a page (DEMO_PAGE, default "Counters").
use battlegrounds_tracker::data::cards::CardDatabase;
use gtk4::glib;
use gtk4::prelude::*;

fn main() -> glib::ExitCode {
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };
    let app = gtk4::Application::builder().application_id("dev.bgt.settingsdemo").build();
    app.connect_activate(|app| {
        let hold = app.hold();
        let mut db = CardDatabase::new();
        let _ = db.load_cached();
        use battlegrounds_tracker::ui::user_layout::{self as ul, opt};
        ul::set_counter_state("Gold spent this turn", 1);
        ul::set_counter_state("Deathrattles", 2);
        ul::set_on(opt::ODDS, false);
        let page = std::env::var("DEMO_PAGE").unwrap_or_else(|_| "Counters".into());
        battlegrounds_tracker::ui::settings_window::open_page(&page);
        std::mem::forget(hold);
    });
    app.run_with_args::<&str>(&[])
}
