//! Match history (☰ → Match history): your last 200 games with your
//! rating over time, and a recap of the game you pick: best turn, damage
//! dealt and taken per fight against your averages, when you reached each
//! tier, triples and the final board. Games from old logs are imported in
//! the background (see `history_import`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, CssProvider, DrawingArea, GestureClick, Label, Orientation, ScrolledWindow, Window};

use crate::services::game_history::{self, PastGame};
use crate::services::history_import;
use crate::ui::look;
use crate::ui::panels::last_warband::place_text;
use crate::ui::panels::opponent_board_popup::resolve_card_name;
use crate::ui::tribe_icons;

const CSS: &str = r#"
window.bgt-hist { background-color: #0d0f15; color: #e8eaf0; }
.bgt-hist .left { border-right: 1px solid #1f2330; }
.bgt-hist .title { font-size: 16pt; font-weight: 600; }
.bgt-hist .muted { font-size: 9pt; color: #9097a6; }
.bgt-hist .chip { font-size: 9pt; font-weight: 600; padding: 3px 10px; border-radius: 12px; background: #1a1d27; color: #c9cdd6; border: none; min-height: 0; }
.bgt-hist .chip.on { background: @accent; color: #1a1206; }
.bgt-hist .stat { background: #12141b; padding: 6px 10px; }
.bgt-hist .stat-v { font-size: 12pt; font-weight: 600; }
.bgt-hist .stat-k { font-size: 8pt; color: #9097a6; }
.bgt-hist .card { background: #12141b; border: 1px solid #1c1f29; border-radius: 10px; padding: 10px 12px; }
.bgt-hist .lbl { font-size: 8pt; font-weight: 700; letter-spacing: 1px; color: #9097a6; }
.bgt-hist .row { padding: 6px 8px; border-radius: 9px; }
.bgt-hist .row:hover { background: #161923; }
.bgt-hist .row.sel { background: #231f14; }
.bgt-hist .hero { font-size: 10.5pt; font-weight: 500; }
.bgt-hist .place { font-size: 9pt; font-weight: 700; padding: 2px 7px; border-radius: 6px; color: #9097a6; background: #13151c; }
.bgt-hist .place.first { color: #1a1206; background: @accent; }
.bgt-hist .place.top4 { color: #dde1e8; background: #22252f; }
.bgt-hist .up { color: #5bd68a; font-weight: 600; }
.bgt-hist .down { color: #ff7a7a; font-weight: 600; }
.bgt-hist .big { font-size: 20pt; font-weight: 600; }
.bgt-hist .gold { color: @accent; }
.bgt-hist .tier { font-size: 9pt; padding: 3px 8px; border-radius: 7px; background: #231f14; border: 1px solid #5a4a24; }
.bgt-hist button.import { border-radius: 9px; }
"#;

thread_local! {
    static OPEN: RefCell<Option<glib::WeakRef<Window>>> = const { RefCell::new(None) };
}

fn leak_id(id: &str) -> &'static str {
    thread_local! {
        static IDS: RefCell<HashMap<String, &'static str>> = RefCell::new(HashMap::new());
    }
    IDS.with(|m| *m.borrow_mut().entry(id.to_string()).or_insert_with(|| Box::leak(id.to_string().into_boxed_str())))
}

fn label(text: &str, class: &str) -> Label {
    let l = Label::new(Some(text));
    l.set_xalign(0.0);
    if !class.is_empty() {
        l.add_css_class(class);
    }
    l
}

pub(crate) fn hero_name(id: &str) -> String {
    crate::ui::panels::opponent_board_popup::load_card_names();
    resolve_card_name(id).unwrap_or_else(|| id.to_string())
}

fn when(ended: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(ended)
        .map(|t| {
            let t = t.with_timezone(&chrono::Local);
            let today = chrono::Local::now().date_naive();
            match (today - t.date_naive()).num_days() {
                0 => format!("Today {}", t.format("%H:%M")),
                1 => format!("Yesterday {}", t.format("%H:%M")),
                2..=6 => t.format("%a %H:%M").to_string(),
                _ => t.format("%d %b %H:%M").to_string(),
            }
        })
        .unwrap_or_default()
}

/// Hero picture (round card art).
pub(crate) fn hero_pic(id: &str, size: i32) -> DrawingArea {
    let pic = DrawingArea::new();
    pic.set_content_width(size);
    pic.set_content_height(size);
    let id = leak_id(id);
    pic.set_draw_func(move |_, cr, w, h| {
        let r = f64::from(w.min(h)) / 2.0 - 1.0;
        tribe_icons::draw_card_disc(cr, id, "?", f64::from(w) / 2.0, f64::from(h) / 2.0, r);
    });
    pic
}

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Top4,
    Wins,
    Season,
}

struct State {
    games: Vec<PastGame>,
    filter: Filter,
    selected: usize,
}

/// Averages over every game with a recap: (dealt per fight, taken per
/// fight, triples per game).
fn averages(games: &[PastGame]) -> (f64, f64, f64) {
    let recs: Vec<_> = games.iter().filter_map(|g| g.recap.as_ref()).collect();
    let fights: usize = recs.iter().map(|r| r.fights.len()).sum();
    if fights == 0 {
        return (0.0, 0.0, 0.0);
    }
    let dealt: i32 = recs.iter().map(|r| r.dealt()).sum();
    let taken: i32 = recs.iter().map(|r| r.taken()).sum();
    let triples: i32 = recs.iter().map(|r| r.triple_count()).sum();
    (f64::from(dealt) / fights as f64, f64::from(taken) / fights as f64, f64::from(triples) / recs.len() as f64)
}

fn draw_damage(cr: &cairo::Context, w: f64, h: f64, g: &PastGame) {
    let Some(r) = g.recap.as_ref().filter(|r| !r.fights.is_empty()) else {
        cr.set_source_rgb(0.56, 0.59, 0.65);
        cr.set_font_size(12.0);
        cr.move_to(10.0, h / 2.0);
        let _ = cr.show_text("No fight data for this game.");
        return;
    };
    let n = r.fights.len();
    let max = r.fights.iter().map(|f| f.dealt.max(f.taken)).max().unwrap_or(1).max(5) as f64;
    let mid = h / 2.0;
    let half = mid - 22.0;
    let step = w / n as f64;
    let bw = (step * 0.6).min(28.0);
    let best = r.best_fight().map(|f| f.turn);
    let (ar, ag, ab) = look::accent_rgb();
    cr.set_source_rgb(0.2, 0.22, 0.27);
    cr.set_line_width(1.0);
    cr.move_to(0.0, mid);
    cr.line_to(w, mid);
    let _ = cr.stroke();
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
    cr.set_font_size(10.0);
    let text = |cr: &cairo::Context, s: &str, cx: f64, y: f64| {
        if let Ok(e) = cr.text_extents(s) {
            cr.move_to(cx - e.width() / 2.0 - e.x_bearing(), y);
            let _ = cr.show_text(s);
        }
    };
    for (i, f) in r.fights.iter().enumerate() {
        let cx = step * (i as f64 + 0.5);
        if f.dealt > 0 {
            let bh = half * f64::from(f.dealt) / max;
            if best == Some(f.turn) {
                cr.set_source_rgb(ar, ag, ab);
            } else {
                cr.set_source_rgb(0.36, 0.84, 0.54);
            }
            cr.rectangle(cx - bw / 2.0, mid - bh, bw, bh);
            let _ = cr.fill();
            cr.set_source_rgb(0.62, 0.89, 0.72);
            text(cr, &f.dealt.to_string(), cx, mid - bh - 4.0);
        }
        if f.taken > 0 {
            let bh = half * f64::from(f.taken) / max;
            cr.set_source_rgb(1.0, 0.48, 0.48);
            cr.rectangle(cx - bw / 2.0, mid, bw, bh);
            let _ = cr.fill();
            cr.set_source_rgb(1.0, 0.69, 0.69);
            text(cr, &f.taken.to_string(), cx, mid + bh + 12.0);
        }
        if best == Some(f.turn) {
            cr.set_source_rgb(ar, ag, ab);
        } else {
            cr.set_source_rgb(0.56, 0.59, 0.65);
        }
        text(cr, &f.turn.to_string(), cx, h - 2.0);
    }
}

fn draw_rating(cr: &cairo::Context, w: f64, h: f64, ratings: &[u32]) {
    if ratings.len() < 2 {
        cr.set_source_rgb(0.56, 0.59, 0.65);
        cr.set_font_size(11.0);
        cr.move_to(4.0, h / 2.0);
        let _ = cr.show_text("Your rating shows after a few games.");
        return;
    }
    let lo = *ratings.iter().min().unwrap_or(&0) as f64;
    let hi = *ratings.iter().max().unwrap_or(&1) as f64;
    let span = (hi - lo).max(30.0);
    let pt = |i: usize, r: u32| {
        (3.0 + (w - 8.0) * i as f64 / (ratings.len() - 1) as f64, 4.0 + (h - 8.0) * (1.0 - (f64::from(r) - lo) / span))
    };
    let (ar, ag, ab) = look::accent_rgb();
    cr.move_to(pt(0, ratings[0]).0, h);
    for (i, r) in ratings.iter().enumerate() {
        let (x, y) = pt(i, *r);
        cr.line_to(x, y);
    }
    cr.line_to(pt(ratings.len() - 1, 0).0, h);
    cr.close_path();
    cr.set_source_rgba(ar, ag, ab, 0.13);
    let _ = cr.fill();
    for (i, r) in ratings.iter().enumerate() {
        let (x, y) = pt(i, *r);
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    cr.set_source_rgb(ar, ag, ab);
    cr.set_line_width(2.0);
    let _ = cr.stroke();
}

fn build() -> Window {
    let window = Window::builder().title("BG Tracker · Match history").default_width(1180).default_height(800).build();
    window.add_css_class("bgt-hist");
    let css = CssProvider::new();
    css.load_from_string(&format!("@define-color accent {};\n{CSS}", look::accent()));
    gtk4::style_context_add_provider_for_display(&WidgetExt::display(&window), &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 2);

    let state = Rc::new(RefCell::new(State { games: game_history::all(), filter: Filter::All, selected: 0 }));
    let outer = GtkBox::new(Orientation::Horizontal, 0);

    // Left: list.
    let left = GtkBox::new(Orientation::Vertical, 8);
    left.add_css_class("left");
    left.set_size_request(430, -1);
    left.set_margin_top(16);
    left.set_margin_start(16);
    left.set_margin_end(12);
    left.append(&label("Match history", "title"));
    let sub = label("", "muted");
    left.append(&sub);
    let chips = GtkBox::new(Orientation::Horizontal, 6);
    left.append(&chips);
    let stats = gtk4::Grid::new();
    stats.set_column_homogeneous(true);
    stats.set_column_spacing(1);
    left.append(&stats);
    let graph_card = GtkBox::new(Orientation::Vertical, 4);
    graph_card.add_css_class("card");
    let ghead = GtkBox::new(Orientation::Horizontal, 6);
    let gl = label("RATING, LAST 30 GAMES", "lbl");
    gl.set_hexpand(true);
    let gnow = label("", "");
    ghead.append(&gl);
    ghead.append(&gnow);
    let graph = DrawingArea::new();
    graph.set_content_height(80);
    let ratings: Rc<RefCell<Vec<u32>>> = Rc::default();
    let r2 = Rc::clone(&ratings);
    graph.set_draw_func(move |_, cr, w, h| draw_rating(cr, f64::from(w), f64::from(h), &r2.borrow()));
    graph_card.append(&ghead);
    graph_card.append(&graph);
    left.append(&graph_card);
    let list = GtkBox::new(Orientation::Vertical, 1);
    let list_scroll = ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).vexpand(true).child(&list).build();
    left.append(&list_scroll);
    let import_row = GtkBox::new(Orientation::Horizontal, 8);
    import_row.set_margin_bottom(12);
    let import = Button::with_label("Import games from old logs");
    import.add_css_class("import");
    let import_status = label("", "muted");
    import_status.set_hexpand(true);
    import_status.set_wrap(true);
    import_row.append(&import);
    import_row.append(&import_status);
    left.append(&import_row);

    // Right: recap.
    let right = GtkBox::new(Orientation::Vertical, 14);
    right.set_hexpand(true);
    right.set_margin_top(18);
    right.set_margin_start(20);
    right.set_margin_end(20);
    right.set_margin_bottom(16);
    let right_scroll = ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).hexpand(true).child(&right).build();

    outer.append(&left);
    outer.append(&right_scroll);
    window.set_child(Some(&outer));

    // Fill everything from the state.
    type Redraw = Rc<RefCell<Option<Rc<dyn Fn()>>>>;
    let redraw: Redraw = Rc::default();
    let fill_right = {
        let right = right.clone();
        let state = Rc::clone(&state);
        move || {
            while let Some(c) = right.first_child() {
                right.remove(&c);
            }
            let st = state.borrow();
            let shown: Vec<&PastGame> = filtered(&st.games, st.filter);
            let Some(g) = shown.get(st.selected).copied() else {
                right.append(&label("No games yet. Play one, or import games from old logs.", "muted"));
                return;
            };
            let (avg_d, avg_t, avg_tr) = averages(&st.games);
            let head = GtkBox::new(Orientation::Horizontal, 14);
            head.append(&hero_pic(&g.hero_card_id, 54));
            let names = GtkBox::new(Orientation::Vertical, 2);
            names.set_hexpand(true);
            names.append(&label(&hero_name(&g.hero_card_id), "title"));
            let mut sub = format!("{} · {} turns", when(&g.ended), g.turn);
            if let Some(r) = g.recap.as_ref().filter(|r| !r.tribes.is_empty()) {
                sub.push_str(&format!(" · {}", r.tribes.join(", ")));
            }
            if g.imported {
                sub.push_str(" · from an old log");
            }
            names.append(&label(&sub, "muted"));
            head.append(&names);
            let res = GtkBox::new(Orientation::Vertical, 0);
            let pl = Label::new(Some(&g.place.map(place_text).unwrap_or_else(|| "?".into())));
            pl.add_css_class("big");
            pl.add_css_class("gold");
            pl.set_xalign(1.0);
            res.append(&pl);
            if let Some(c) = g.rating_change {
                let l = Label::new(Some(&format!("{c:+} MMR")));
                l.add_css_class(if c >= 0 { "up" } else { "down" });
                l.set_xalign(1.0);
                res.append(&l);
            }
            head.append(&res);
            right.append(&head);

            let tiles = gtk4::Grid::new();
            tiles.set_column_homogeneous(true);
            tiles.set_column_spacing(10);
            let r = g.recap.clone().unwrap_or_default();
            let per = |n: i32| if r.fights.is_empty() { 0.0 } else { f64::from(n) / r.fights.len() as f64 };
            let tile = |k: &str, v: String, s: String, good: Option<bool>| {
                let b = GtkBox::new(Orientation::Vertical, 3);
                b.add_css_class("card");
                b.append(&label(k, "lbl"));
                b.append(&label(&v, "big"));
                let sl = label(&s, "muted");
                match good {
                    Some(true) => sl.add_css_class("up"),
                    Some(false) => sl.add_css_class("down"),
                    None => {}
                }
                b.append(&sl);
                b
            };
            let best = r.best_fight();
            tiles.attach(
                &tile("BEST TURN", best.map(|f| format!("Turn {}", f.turn)).unwrap_or_else(|| "—".into()), best.map(|f| format!("{} damage dealt", f.dealt)).unwrap_or_default(), None),
                0, 0, 1, 1,
            );
            tiles.attach(
                &tile("DAMAGE DEALT", r.dealt().to_string(), format!("{:.1} a fight · your avg {:.1}", per(r.dealt()), avg_d), (!r.fights.is_empty()).then(|| per(r.dealt()) >= avg_d)),
                1, 0, 1, 1,
            );
            tiles.attach(
                &tile("DAMAGE TAKEN", r.taken().to_string(), format!("{:.1} a fight · your avg {:.1}", per(r.taken()), avg_t), (!r.fights.is_empty()).then(|| per(r.taken()) <= avg_t)),
                2, 0, 1, 1,
            );
            tiles.attach(
                &tile("TRIPLES", r.triple_count().to_string(), format!("your avg {avg_tr:.1}"), (!r.fights.is_empty()).then(|| f64::from(r.triple_count()) >= avg_tr)),
                3, 0, 1, 1,
            );
            right.append(&tiles);

            let dmg = GtkBox::new(Orientation::Vertical, 6);
            dmg.add_css_class("card");
            dmg.append(&label("DAMAGE PER FIGHT  ·  up: dealt   down: taken", "lbl"));
            let area = DrawingArea::new();
            area.set_content_height(250);
            let gg = g.clone();
            area.set_draw_func(move |_, cr, w, h| draw_damage(cr, f64::from(w), f64::from(h), &gg));
            dmg.append(&area);
            right.append(&dmg);

            if !r.tiers.is_empty() {
                right.append(&label("TAVERN TIER", "lbl"));
                let row = GtkBox::new(Orientation::Horizontal, 6);
                for (t, turn) in &r.tiers {
                    let n = r.triples.iter().find(|(tt, _)| tt == t).map(|(_, n)| *n).unwrap_or(0);
                    let extra = match n {
                        0 => String::new(),
                        1 => " · 1 triple".into(),
                        n => format!(" · {n} triples"),
                    };
                    row.append(&label(&format!("T{t} turn {turn}{extra}"), "tier"));
                }
                right.append(&row);
            }

            if !g.board.is_empty() {
                right.append(&label("FINAL BOARD", "lbl"));
                let row = GtkBox::new(Orientation::Horizontal, 12);
                for m in &g.board {
                    let cell = GtkBox::new(Orientation::Vertical, 4);
                    let pic = DrawingArea::new();
                    pic.set_content_width(64);
                    pic.set_content_height(74);
                    let id = leak_id(&m.card_id);
                    let (a, hp, golden) = (m.attack, m.health, m.golden);
                    pic.set_draw_func(move |_, cr, w, h| {
                        let (w, h) = (f64::from(w), f64::from(h));
                        tribe_icons::draw_card_disc(cr, id, "?", w / 2.0, h / 2.0 - 4.0, w / 2.0 - 4.0);
                        if golden {
                            cr.set_source_rgb(0.95, 0.78, 0.3);
                            cr.set_line_width(2.5);
                            cr.arc(w / 2.0, h / 2.0 - 4.0, w / 2.0 - 4.0, 0.0, std::f64::consts::TAU);
                            let _ = cr.stroke();
                        }
                        // Short numbers ("1.1k") so big boards stay readable.
                        let (ta, th) = (
                            crate::ui::panels::opponent_board_popup::stat_text(i64::from(a)),
                            crate::ui::panels::opponent_board_popup::stat_text(i64::from(hp)),
                        );
                        let size = |t: &str| if t.len() >= 4 { 10.5 } else { 13.0 };
                        tribe_icons::outlined_text(cr, &ta, 2.0, h - 4.0, size(&ta));
                        let tw = cr.text_extents(&th).map_or(14.0, |e| e.x_advance());
                        tribe_icons::outlined_text(cr, &th, (w - tw - 4.0).max(w / 2.0), h - 4.0, size(&th));
                    });
                    cell.append(&pic);
                    let n = label(&hero_name(&m.card_id), "muted");
                    n.set_max_width_chars(10);
                    n.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    n.set_xalign(0.5);
                    cell.append(&n);
                    row.append(&cell);
                }
                right.append(&row);
            }
        }
    };

    let fill_left = {
        let list = list.clone();
        let chips = chips.clone();
        let stats = stats.clone();
        let state = Rc::clone(&state);
        let sub = sub.clone();
        let ratings = Rc::clone(&ratings);
        let graph = graph.clone();
        let gnow = gnow.clone();
        let redraw = Rc::clone(&redraw);
        move || {
            let st = state.borrow();
            let shown = filtered(&st.games, st.filter);
            let imported = st.games.iter().filter(|g| g.imported).count();
            sub.set_text(&format!(
                "Last {} Solos and Duos games, kept on this PC{}",
                game_history::KEEP,
                if imported > 0 { format!(" · {imported} from old logs") } else { String::new() }
            ));
            while let Some(c) = chips.first_child() {
                chips.remove(&c);
            }
            for (name, f) in [("All", Filter::All), ("Top 4", Filter::Top4), ("Wins", Filter::Wins), ("Last 30 days", Filter::Season)] {
                let b = Button::with_label(name);
                b.add_css_class("chip");
                if st.filter == f {
                    b.add_css_class("on");
                }
                let state = Rc::clone(&state);
                let redraw = Rc::clone(&redraw);
                b.connect_clicked(move |_| {
                    {
                        let mut s = state.borrow_mut();
                        s.filter = f;
                        s.selected = 0;
                    }
                    if let Some(r) = redraw.borrow().clone() {
                        r();
                    }
                });
                chips.append(&b);
            }
            while let Some(c) = stats.first_child() {
                stats.remove(&c);
            }
            let places: Vec<i32> = shown.iter().filter_map(|g| g.place).collect();
            let avg = if places.is_empty() { 0.0 } else { f64::from(places.iter().sum::<i32>()) / places.len() as f64 };
            let top4 = if places.is_empty() { 0.0 } else { 100.0 * places.iter().filter(|p| **p <= 4).count() as f64 / places.len() as f64 };
            let change: i64 = shown.iter().filter_map(|g| g.rating_change).sum();
            for (i, (v, k)) in [
                (shown.len().to_string(), "games"),
                (format!("{avg:.2}"), "avg place"),
                (format!("{top4:.0}%"), "top 4"),
                (format!("{change:+}"), "rating"),
            ]
            .into_iter()
            .enumerate()
            {
                let b = GtkBox::new(Orientation::Vertical, 0);
                b.add_css_class("stat");
                b.append(&label(&v, "stat-v"));
                b.append(&label(k, "stat-k"));
                stats.attach(&b, i as i32, 0, 1, 1);
            }
            let current = crate::services::session::session().current.map(|r| r.rating);
            *ratings.borrow_mut() = crate::ui::panels::column::rating_series(current, &st.games, 30);
            gnow.set_text(&ratings.borrow().last().map(|r| crate::services::mmr::format_rating(*r)).unwrap_or_default());
            graph.queue_draw();

            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            for (i, g) in shown.iter().enumerate() {
                let row = GtkBox::new(Orientation::Horizontal, 10);
                row.add_css_class("row");
                if i == st.selected {
                    row.add_css_class("sel");
                }
                row.append(&hero_pic(&g.hero_card_id, 32));
                let names = GtkBox::new(Orientation::Vertical, 0);
                names.set_hexpand(true);
                let n = label(&hero_name(&g.hero_card_id), "hero");
                n.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                names.append(&n);
                names.append(&label(&format!("{} · {} turns{}", when(&g.ended), g.turn, if g.duos { " · Duos" } else { "" }), "muted"));
                row.append(&names);
                let p = g.place.unwrap_or(0);
                let pl = Label::new(Some(&if p > 0 { p.to_string() } else { "?".into() }));
                pl.add_css_class("place");
                if p == 1 {
                    pl.add_css_class("first");
                } else if (2..=4).contains(&p) {
                    pl.add_css_class("top4");
                }
                pl.set_valign(gtk4::Align::Center);
                row.append(&pl);
                let d = Label::new(Some(&g.rating_change.map(|c| format!("{c:+}")).unwrap_or_default()));
                d.set_width_chars(5);
                d.set_xalign(1.0);
                if let Some(c) = g.rating_change {
                    d.add_css_class(if c >= 0 { "up" } else { "down" });
                }
                row.append(&d);
                let click = GestureClick::new();
                let state = Rc::clone(&state);
                let redraw = Rc::clone(&redraw);
                click.connect_released(move |_, _, _, _| {
                    state.borrow_mut().selected = i;
                    if let Some(r) = redraw.borrow().clone() {
                        r();
                    }
                });
                row.add_controller(click);
                list.append(&row);
            }
        }
    };
    let all: Rc<dyn Fn()> = Rc::new(move || {
        fill_left();
        fill_right();
    });
    *redraw.borrow_mut() = Some(Rc::clone(&all));
    all();

    // New games or an import: reload.
    {
        let state = Rc::clone(&state);
        let all = Rc::clone(&all);
        let w = window.downgrade();
        let rev = Cell::new(game_history::REV.load(Ordering::Relaxed));
        // Card names and pictures load after the window opens: redraw
        // once they're in.
        let names_in = Cell::new(false);
        let art_dirty = Rc::new(Cell::new(false));
        {
            let d = Rc::clone(&art_dirty);
            tribe_icons::on_art_loaded(move || d.set(true));
        }
        let st = import_status.clone();
        let btn = import.clone();
        glib::timeout_add_local(Duration::from_millis(700), move || {
            if w.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            let running = history_import::RUNNING.load(Ordering::Relaxed);
            btn.set_sensitive(!running);
            if running {
                st.set_text(&format!("Reading old logs… {} games so far", history_import::FOUND.load(Ordering::Relaxed)));
            }
            let now = game_history::REV.load(Ordering::Relaxed);
            let names = !names_in.get()
                && crate::ui::panels::opponent_board_popup::resolve_card_name("TB_BaconShop_HERO_01").is_some();
            if names {
                names_in.set(true);
            }
            if rev.replace(now) != now {
                state.borrow_mut().games = game_history::all();
                all();
            } else if names || art_dirty.replace(false) {
                all();
            }
            glib::ControlFlow::Continue
        });
    }
    {
        let st = import_status.clone();
        import.connect_clicked(move |_| {
            st.set_text("Reading old logs…");
            std::thread::spawn(|| {
                history_import::import(true);
            });
        });
    }
    window
}

fn filtered(games: &[PastGame], f: Filter) -> Vec<&PastGame> {
    let month_ago = chrono::Local::now() - chrono::Duration::days(30);
    games
        .iter()
        .filter(|g| match f {
            Filter::All => true,
            Filter::Top4 => g.place.is_some_and(|p| p <= 4),
            Filter::Wins => g.place == Some(1),
            Filter::Season => chrono::DateTime::parse_from_rfc3339(&g.ended).is_ok_and(|t| t > month_ago),
        })
        .collect()
}

/// Opens the window (or brings it to the front).
pub fn open() {
    let existing = OPEN.with(|o| o.borrow().as_ref().and_then(glib::WeakRef::upgrade));
    let w = existing.unwrap_or_else(|| {
        let w = build();
        OPEN.with(|o| *o.borrow_mut() = Some(w.downgrade()));
        w
    });
    w.present();
    crate::ui::layer::keep_above(&w);
}
