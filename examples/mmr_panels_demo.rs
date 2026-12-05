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
        let rows = [
            ("Mathrais", Some(17120), 2),
            ("haoran9797", None, 0),
            ("Леший", Some(17526), 1),
            ("Chilman", None, 0),
            ("Dejlity", Some(8001), 266),
        ];
        for (i, (n, r, rank)) in rows.iter().enumerate() {
            let ev = MmrEvent::Show {
                anchor_x: 262,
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
