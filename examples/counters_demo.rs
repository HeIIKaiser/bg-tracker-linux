//! Renders the counters with sample values. DEMO_EDIT=1 shows layout mode.
use battlegrounds_tracker::services::minion_pool::{self, Live};
use battlegrounds_tracker::services::session::{demo_set_counters, Counter, CounterKind};
use battlegrounds_tracker::services::x11_geometry::WindowGeometry;
use gtk4::glib;
use gtk4::prelude::*;

fn main() -> glib::ExitCode {
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };
    let app = gtk4::Application::builder().application_id("dev.bgt.countersdemo").build();
    app.connect_activate(|app| {
        let hold = app.hold();
        let (w, h) = std::env::var("DEMO_GAME")
            .ok()
            .and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())))
            .unwrap_or((1920u32, 1080u32));
        *battlegrounds_tracker::services::mmr::GAME_GEOMETRY.lock().unwrap() =
            Some(WindowGeometry { x: 0, y: 0, width: w, height: h });
        minion_pool::demo_set_live(Live { in_game: true, ..Default::default() });
        let b = |label, value: &str| Counter { label, value: value.into(), kind: CounterKind::Buff };
        let t = |label, value: &str| Counter { label, value: value.into(), kind: CounterKind::Tally };
        demo_set_counters(vec![
            b("Blood Gem", "+3/+4"),
            b("Tavern spells", "+1/+1"),
            b("Gold next turn", "+2"),
            b("Free refreshes", "1"),
            b("Gold spent this turn", "7"),
            t("Gold spent this game", "38"),
            t("Pirates summoned", "14"),
            t("Battlecries", "9"),
            t("Spells cast", "6"),
        ]);
        use battlegrounds_tracker::ui::user_layout::{self as ul, opt};
        ul::set_counter_state("Deathrattles", if std::env::var("DEMO_EDIT").is_ok() { 2 } else { 0 });
        ul::set_choice(opt::COUNTER_LOOK, if std::env::var("DEMO_PILLS").is_ok() { "pills" } else { "tiles" });
        ul::set_on(opt::COUNTER_NAMES, std::env::var("DEMO_NAMES").is_ok());
        ul::set_counter_own_place("Free refreshes", std::env::var("DEMO_OWN").is_ok(), Some((1180.0, 780.0)));
        let panel = battlegrounds_tracker::ui::panels::counters_panel::CountersPanel::new();
        if std::env::var("DEMO_EDIT").is_ok() {
            battlegrounds_tracker::ui::layer::set_edit_mode(true);
        }
        std::mem::forget((panel, hold));
    });
    app.run_with_args::<&str>(&[])
}
