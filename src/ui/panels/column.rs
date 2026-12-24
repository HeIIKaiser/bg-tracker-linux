//! The new look's column left of the leaderboard (like Tantrum's toolkit):
//! turn, update bell and ☰ menu on top, then the lobby's tribes (in and
//! out), your deity in Aberration lobbies, the anomaly, and the session
//! with your rating graph. Only shown with the Obsidian look and snapped
//! panels; the loose panels it replaces (session recap, lobby row, control
//! bar) hide meanwhile.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, DrawingArea, GestureClick, Label, Orientation, Window};

use crate::services::game_history;
use crate::services::minion_pool::{self, Tribe};
use crate::services::mmr::{GAME_GEOMETRY, MENU_VISIBLE, format_rating};
use crate::services::session::{SESSION_REV, session};
use crate::ui::layer::{Edge, KeyboardMode, Layer, OverlayLayer};
use crate::ui::look::{self, key};
use crate::ui::panels::game_anchor::{self, GameAnchor};
use crate::ui::panels::last_warband::hover_game;
use crate::ui::tribe_icons;
use crate::ui::user_layout::{self as ul, TribeIcons, opt};

/// Left of the leaderboard (1080p units).
const ANCHOR: GameAnchor = GameAnchor::TopLeft { x: 6.0, y: 64.0 };
/// The bell and menu: top right, above the minion list.
const CORNER: GameAnchor = GameAnchor::TopRight { right: 8.0, y: 6.0 };
const WIDTH: i32 = 214;
/// Places shown in the session part.
const PLACES: usize = 5;

/// What the drawing areas draw.
#[derive(Default)]
struct Data {
    tribes_in: Vec<Tribe>,
    /// Slots not known yet in the "in" row.
    unknown: usize,
    tribes_out: Vec<Tribe>,
    /// Ratings oldest first, for the graph.
    ratings: Vec<u32>,
    update_ready: bool,
    menu_open: bool,
}

pub struct Column {
    window: Window,
    /// The top-right buttons' row, the buttons by id, and the order shown.
    corner_icons: GtkBox,
    corner_btns: Vec<(&'static str, DrawingArea)>,
    corner_order: RefCell<String>,
    /// Bell and ☰ at the top right, the menu dropping down from there.
    corner: Window,
    turn: Label,
    bell: DrawingArea,
    menu_btn: DrawingArea,
    menu: GtkBox,
    panels_menu: GtkBox,
    /// Menu entries for top-right buttons switched off in Settings.
    hidden_btns_menu: GtkBox,
    tribes_sec: GtkBox,
    in_area: DrawingArea,
    out_row: GtkBox,
    out_area: DrawingArea,
    deity: GtkBox,
    deity_name: Label,
    deity_text: Label,
    anomaly_sec: GtkBox,
    anomaly_name: Label,
    anomaly_text: Label,
    session_sec: GtkBox,
    delta: Label,
    rating: Label,
    rank: Label,
    graph: DrawingArea,
    summary: Label,
    places: GtkBox,
    data: Rc<RefCell<Data>>,
    key: Cell<u64>,
    last_bg: Cell<Option<Instant>>,
}

fn label(text: &str, class: &str) -> Label {
    let l = Label::new(Some(text));
    l.add_css_class(class);
    l.set_xalign(0.0);
    l
}

fn section() -> GtkBox {
    let b = GtkBox::new(Orientation::Vertical, 4);
    b.add_css_class("sec");
    b
}

fn on_click(w: &impl IsA<gtk4::Widget>, f: impl Fn() + 'static) {
    let c = GestureClick::new();
    c.connect_released(move |_, _, _, _| f());
    w.add_controller(c);
}

/// A small bell (cairo, no emoji fonts needed).
fn draw_bell(cr: &cairo::Context, w: f64, h: f64, ready: bool) {
    let (cx, cy) = (w / 2.0, h / 2.0);
    cr.set_source_rgb(0.79, 0.80, 0.84);
    cr.set_line_width(1.6);
    cr.move_to(cx - 6.0, cy + 4.0);
    cr.curve_to(cx - 5.0, cy + 2.0, cx - 5.5, cy - 7.0, cx, cy - 7.0);
    cr.curve_to(cx + 5.5, cy - 7.0, cx + 5.0, cy + 2.0, cx + 6.0, cy + 4.0);
    cr.close_path();
    let _ = cr.stroke();
    cr.arc(cx, cy + 6.0, 1.6, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();
    if ready {
        cr.set_source_rgb(0.36, 0.84, 0.54);
        cr.arc(cx + 5.5, cy - 6.0, 3.2, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
}

/// Match history: a clock with a back arrow.
fn draw_history_icon(cr: &cairo::Context, w: f64, h: f64) {
    let (cx, cy) = (w / 2.0, h / 2.0);
    cr.set_source_rgb(0.79, 0.80, 0.84);
    cr.set_line_width(1.6);
    cr.arc(cx, cy, 6.5, -2.2, 3.6);
    let _ = cr.stroke();
    // Arrow head at the open end.
    cr.move_to(cx - 7.6, cy - 5.6);
    cr.line_to(cx - 5.2, cy - 5.2);
    cr.line_to(cx - 5.8, cy - 7.8);
    let _ = cr.stroke();
    cr.move_to(cx, cy - 3.5);
    cr.line_to(cx, cy);
    cr.line_to(cx + 2.8, cy + 2.0);
    let _ = cr.stroke();
}

/// Hero guide: a crowned shield.
fn draw_guide_icon(cr: &cairo::Context, w: f64, h: f64, on: bool) {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (r, g, b) = if on { look::accent_rgb() } else { (0.79, 0.80, 0.84) };
    cr.set_source_rgb(r, g, b);
    cr.set_line_width(1.6);
    cr.move_to(cx - 6.0, cy - 3.0);
    cr.line_to(cx + 6.0, cy - 3.0);
    cr.line_to(cx + 6.0, cy + 1.5);
    cr.curve_to(cx + 6.0, cy + 5.0, cx + 2.0, cy + 7.0, cx, cy + 8.0);
    cr.curve_to(cx - 2.0, cy + 7.0, cx - 6.0, cy + 5.0, cx - 6.0, cy + 1.5);
    cr.close_path();
    let _ = cr.stroke();
    cr.move_to(cx - 5.0, cy - 5.0);
    cr.line_to(cx - 5.0, cy - 8.0);
    cr.line_to(cx - 2.5, cy - 6.0);
    cr.line_to(cx, cy - 8.5);
    cr.line_to(cx + 2.5, cy - 6.0);
    cr.line_to(cx + 5.0, cy - 8.0);
    cr.line_to(cx + 5.0, cy - 5.0);
    let _ = cr.stroke();
}

/// Layout mode: four arrows; gold while it's on.
fn draw_layout_icon(cr: &cairo::Context, w: f64, h: f64, on: bool) {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (r, g, b) = if on { look::accent_rgb() } else { (0.79, 0.80, 0.84) };
    cr.set_source_rgb(r, g, b);
    cr.set_line_width(1.6);
    cr.move_to(cx - 8.0, cy);
    cr.line_to(cx + 8.0, cy);
    cr.move_to(cx, cy - 8.0);
    cr.line_to(cx, cy + 8.0);
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let (tx, ty) = (cx + dx * 8.0, cy + dy * 8.0);
        cr.move_to(tx - dx * 3.0 - dy * 3.0, ty - dy * 3.0 - dx * 3.0);
        cr.line_to(tx, ty);
        cr.line_to(tx - dx * 3.0 + dy * 3.0, ty - dy * 3.0 + dx * 3.0);
    }
    let _ = cr.stroke();
}

/// Three lines; gold while the menu is open.
fn draw_menu_icon(cr: &cairo::Context, w: f64, h: f64, open: bool) {
    let (r, g, b) = if open { look::accent_rgb() } else { (0.79, 0.80, 0.84) };
    cr.set_source_rgb(r, g, b);
    cr.set_line_width(1.8);
    for dy in [-5.0, 0.0, 5.0] {
        cr.move_to(w / 2.0 - 7.0, h / 2.0 + dy);
        cr.line_to(w / 2.0 + 7.0, h / 2.0 + dy);
    }
    let _ = cr.stroke();
}

/// One row of tribes, evenly spread.
fn draw_tribes(cr: &cairo::Context, w: f64, h: f64, tribes: &[Tribe], unknown: usize, out: bool) {
    let style = match ul::tribe_icons() {
        TribeIcons::Off => TribeIcons::Letters,
        s => s,
    };
    let n = tribes.len() + unknown;
    if n == 0 {
        return;
    }
    let step = w / n as f64;
    let r = (step * 0.36).min(h * 0.42);
    for (i, t) in tribes.iter().enumerate() {
        let cx = step * (i as f64 + 0.5);
        let cy = h / 2.0;
        if out {
            cr.push_group();
            tribe_icons::draw_icon(cr, style, *t, cx, cy, r);
            let _ = cr.pop_group_to_source();
            let _ = cr.paint_with_alpha(0.4);
            cr.set_source_rgb(1.0, 0.48, 0.48);
            cr.set_line_width(1.6);
            cr.move_to(cx - r, cy + r * 0.45);
            cr.line_to(cx + r, cy - r * 0.45);
            let _ = cr.stroke();
        } else {
            tribe_icons::draw_icon(cr, style, *t, cx, cy, r);
        }
    }
    for k in 0..unknown {
        let cx = step * ((tribes.len() + k) as f64 + 0.5);
        cr.set_source_rgb(0.35, 0.37, 0.43);
        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(12.0);
        if let Ok(e) = cr.text_extents("?") {
            cr.move_to(cx - e.width() / 2.0 - e.x_bearing(), h / 2.0 + e.height() / 2.0);
            let _ = cr.show_text("?");
        }
    }
}

/// Rating line with a soft fill, the last point marked.
fn draw_graph(cr: &cairo::Context, w: f64, h: f64, ratings: &[u32]) {
    if ratings.len() < 2 {
        return;
    }
    let lo = *ratings.iter().min().unwrap_or(&0) as f64;
    let hi = *ratings.iter().max().unwrap_or(&1) as f64;
    let span = (hi - lo).max(20.0);
    let pt = |i: usize, r: u32| {
        let x = 2.0 + (w - 6.0) * i as f64 / (ratings.len() - 1) as f64;
        let y = 3.0 + (h - 6.0) * (1.0 - (r as f64 - lo) / span);
        (x, y)
    };
    let (ar, ag, ab) = look::accent_rgb();
    cr.move_to(pt(0, ratings[0]).0, h);
    for (i, r) in ratings.iter().enumerate() {
        let (x, y) = pt(i, *r);
        cr.line_to(x, y);
    }
    cr.line_to(pt(ratings.len() - 1, 0).0, h);
    cr.close_path();
    cr.set_source_rgba(ar, ag, ab, 0.14);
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
    cr.set_line_width(1.8);
    cr.set_line_join(cairo::LineJoin::Round);
    let _ = cr.stroke();
    let (x, y) = pt(ratings.len() - 1, *ratings.last().unwrap_or(&0));
    cr.arc(x, y, 2.6, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();
}

/// Your rating before each recent game and now, oldest first.
pub fn rating_series(current: Option<u32>, games: &[game_history::PastGame], n: usize) -> Vec<u32> {
    let Some(mut r) = current.or_else(|| games.first().and_then(|g| g.rating)) else { return Vec::new() };
    let mut out = vec![r];
    for g in games.iter().take(n) {
        let Some(c) = g.rating_change else { break };
        r = (r as i64 - c).max(0) as u32;
        out.push(r);
    }
    out.reverse();
    out
}

impl Column {
    pub fn new() -> Rc<Self> {
        let window = Window::builder().title("Battlegrounds Column").decorated(false).resizable(false).build();
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-column");
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, false);
        window.set_anchor(Edge::Bottom, false);
        window.add_css_class("bgt-col-window");

        let outer = GtkBox::new(Orientation::Vertical, 0);
        outer.add_css_class("bgt-col");
        outer.set_size_request(WIDTH, -1);
        let data: Rc<RefCell<Data>> = Rc::default();

        // Header: turn, bell, menu.
        let head = GtkBox::new(Orientation::Horizontal, 2);
        head.set_margin_start(12);
        head.set_margin_end(6);
        head.set_margin_top(6);
        head.set_margin_bottom(6);
        let turn = label("", "turn");
        turn.set_hexpand(true);
        let bell = DrawingArea::new();
        bell.set_content_width(28);
        bell.set_content_height(28);
        bell.add_css_class("ib");
        bell.set_tooltip_text(Some("Updates and patch notes"));
        let d = Rc::clone(&data);
        bell.set_draw_func(move |_, cr, w, h| draw_bell(cr, f64::from(w), f64::from(h), d.borrow().update_ready));
        on_click(&bell, crate::ui::panels::patch_notes::open);
        let menu_btn = DrawingArea::new();
        menu_btn.set_content_width(28);
        menu_btn.set_content_height(28);
        menu_btn.add_css_class("ib");
        menu_btn.set_tooltip_text(Some("Menu"));
        let d = Rc::clone(&data);
        menu_btn.set_draw_func(move |_, cr, w, h| draw_menu_icon(cr, f64::from(w), f64::from(h), d.borrow().menu_open));
        head.append(&turn);
        outer.append(&head);

        // Top right: bell and ☰, with the menu dropping down under them.
        let corner = Window::builder().title("Battlegrounds Menu").decorated(false).resizable(false).build();
        corner.init_layer_shell();
        corner.set_layer(Layer::Overlay);
        corner.set_namespace("battlegrounds-tracker-menu");
        corner.set_exclusive_zone(-1);
        corner.set_keyboard_mode(KeyboardMode::None);
        corner.set_anchor(Edge::Top, true);
        corner.set_anchor(Edge::Right, true);
        corner.set_anchor(Edge::Left, false);
        corner.set_anchor(Edge::Bottom, false);
        corner.add_css_class("bgt-col-window");
        let corner_box = GtkBox::new(Orientation::Vertical, 0);
        corner_box.add_css_class("bgt-col");
        let icons = GtkBox::new(Orientation::Horizontal, 2);
        icons.set_halign(gtk4::Align::End);
        icons.set_margin_start(6);
        icons.set_margin_end(6);
        icons.set_margin_top(4);
        icons.set_margin_bottom(4);
        let icon = |tip: &str| {
            let a = DrawingArea::new();
            a.set_content_width(28);
            a.set_content_height(28);
            a.add_css_class("ib");
            a.set_tooltip_text(Some(tip));
            a
        };
        let history_btn = icon("Match history");
        history_btn.set_draw_func(|_, cr, w, h| draw_history_icon(cr, f64::from(w), f64::from(h)));
        on_click(&history_btn, || {
            look::run("history");
        });
        let guide_btn = icon("Hero guide");
        guide_btn.set_draw_func(|_, cr, w, h| {
            draw_guide_icon(cr, f64::from(w), f64::from(h), crate::ui::panels::control_bar::guide_active())
        });
        let gb = guide_btn.clone();
        on_click(&guide_btn, move || {
            look::run("hero_guide");
            gb.queue_draw();
        });
        let layout_btn = icon("Layout mode: move and resize panels (click again when done)");
        layout_btn.set_draw_func(|_, cr, w, h| draw_layout_icon(cr, f64::from(w), f64::from(h), crate::ui::layer::edit_mode()));
        let lb = layout_btn.clone();
        on_click(&layout_btn, move || {
            crate::ui::layer::set_edit_mode(!crate::ui::layer::edit_mode());
            lb.queue_draw();
        });
        let corner_btns: Vec<(&'static str, DrawingArea)> = vec![
            ("history", history_btn),
            ("guide", guide_btn),
            ("layout", layout_btn),
            ("bell", bell.clone()),
            ("menu", menu_btn.clone()),
        ];
        corner_box.append(&icons);
        let menu = GtkBox::new(Orientation::Vertical, 1);
        menu.set_margin_start(6);
        menu.set_margin_end(6);
        menu.set_margin_bottom(6);
        menu.set_size_request(WIDTH - 12, -1);
        menu.set_visible(false);
        let hidden_btns_menu = GtkBox::new(Orientation::Vertical, 1);
        let panels_menu = GtkBox::new(Orientation::Vertical, 0);
        panels_menu.set_visible(false);
        corner_box.append(&menu);
        corner.set_child(Some(&corner_box));

        // Lobby tribes.
        let tribes_sec = section();
        tribes_sec.append(&label("LOBBY TRIBES", "lbl"));
        let in_row = GtkBox::new(Orientation::Horizontal, 4);
        in_row.append(&label("IN", "tag-in"));
        let in_area = DrawingArea::new();
        in_area.set_content_height(26);
        in_area.set_hexpand(true);
        let d = Rc::clone(&data);
        in_area.set_draw_func(move |_, cr, w, h| {
            let d = d.borrow();
            draw_tribes(cr, f64::from(w), f64::from(h), &d.tribes_in, d.unknown, false);
        });
        in_row.append(&in_area);
        let out_row = GtkBox::new(Orientation::Horizontal, 4);
        out_row.append(&label("OUT", "tag-out"));
        let out_area = DrawingArea::new();
        out_area.set_content_height(24);
        out_area.set_hexpand(true);
        let d = Rc::clone(&data);
        out_area.set_draw_func(move |_, cr, w, h| {
            let d = d.borrow();
            draw_tribes(cr, f64::from(w), f64::from(h), &d.tribes_out, 0, true);
        });
        out_row.append(&out_area);
        tribes_sec.append(&in_row);
        tribes_sec.append(&out_row);
        // Deity (Aberration lobbies).
        let deity = GtkBox::new(Orientation::Vertical, 1);
        deity.add_css_class("deity");
        deity.set_margin_top(4);
        let deity_name = label("", "deity-name");
        let deity_text = label("", "deity-text");
        deity_text.set_wrap(true);
        deity_text.set_max_width_chars(28);
        deity.append(&deity_name);
        deity.append(&deity_text);
        tribes_sec.append(&deity);
        outer.append(&tribes_sec);

        // Anomaly.
        let anomaly_sec = section();
        anomaly_sec.append(&label("ANOMALY", "lbl"));
        let anomaly_name = label("", "anomaly-name");
        let anomaly_text = label("", "anomaly-text");
        anomaly_text.set_wrap(true);
        anomaly_text.set_max_width_chars(30);
        anomaly_sec.append(&anomaly_name);
        anomaly_sec.append(&anomaly_text);
        outer.append(&anomaly_sec);

        // Session.
        let session_sec = section();
        let shead = GtkBox::new(Orientation::Horizontal, 4);
        let sl = label("SESSION", "lbl");
        sl.set_hexpand(true);
        let delta = label("", "delta");
        shead.append(&sl);
        shead.append(&delta);
        let rrow = GtkBox::new(Orientation::Horizontal, 8);
        let rating = label("", "rating");
        let rank = label("", "rank");
        rank.set_valign(gtk4::Align::Center);
        rrow.append(&rating);
        rrow.append(&rank);
        let graph = DrawingArea::new();
        graph.set_content_height(36);
        graph.set_hexpand(true);
        let d = Rc::clone(&data);
        graph.set_draw_func(move |_, cr, w, h| draw_graph(cr, f64::from(w), f64::from(h), &d.borrow().ratings));
        let summary = label("", "summary");
        summary.set_wrap(true);
        // This session's games, newest first: hero, place, rating change.
        let places = GtkBox::new(Orientation::Vertical, 2);
        places.set_margin_top(4);
        session_sec.append(&shead);
        session_sec.append(&rrow);
        session_sec.append(&graph);
        session_sec.append(&summary);
        session_sec.append(&places);
        outer.append(&session_sec);
        window.set_child(Some(&outer));

        // Hovering a place shows that game's final warband.
        let motion = gtk4::EventControllerMotion::new();
        let row = places.clone();
        let over = move |x: f64, y: f64| {
            let mut w = row.pick(x, y, gtk4::PickFlags::DEFAULT);
            while let Some(widget) = w {
                if let Some(i) = widget.widget_name().strip_prefix("game-").and_then(|n| n.parse::<usize>().ok()) {
                    let mut c = row.first_child();
                    while let Some(p) = c {
                        if p == widget {
                            p.add_css_class("hover");
                        } else {
                            p.remove_css_class("hover");
                        }
                        c = p.next_sibling();
                    }
                    hover_game(Some(i));
                    return;
                }
                w = widget.parent();
            }
            hover_game(None);
        };
        let over2 = over.clone();
        motion.connect_enter(move |_, x, y| over(x, y));
        motion.connect_motion(move |_, x, y| over2(x, y));
        let row = places.clone();
        motion.connect_leave(move |_| {
            let mut c = row.first_child();
            while let Some(p) = c {
                p.remove_css_class("hover");
                c = p.next_sibling();
            }
            hover_game(None);
        });
        places.add_controller(motion);

        let panel = Rc::new(Self {
            window,
            corner_icons: icons,
            corner_btns,
            corner_order: RefCell::new(String::new()),
            corner,
            turn,
            bell,
            menu_btn,
            menu,
            panels_menu,
            hidden_btns_menu,
            tribes_sec,
            in_area,
            out_row,
            out_area,
            deity,
            deity_name,
            deity_text,
            anomaly_sec,
            anomaly_name,
            anomaly_text,
            session_sec,
            delta,
            rating,
            rank,
            graph,
            summary,
            places,
            data,
            key: Cell::new(u64::MAX),
            last_bg: Cell::new(None),
        });
        panel.build_menu();
        panel.arrange_corner();
        let weak = Rc::downgrade(&panel);
        on_click(&panel.menu_btn, move || {
            if let Some(p) = weak.upgrade() {
                p.toggle_menu();
            }
        });
        let weak = Rc::downgrade(&panel);
        look::register("close_menu", move || {
            if let Some(p) = weak.upgrade()
                && p.data.borrow().menu_open
            {
                p.toggle_menu();
            }
        });
        let weak = Rc::downgrade(&panel);
        look::register("demo_open_menu", move || {
            if let Some(p) = weak.upgrade() {
                p.toggle_menu();
            }
        });
        let w = Rc::downgrade(&panel);
        tribe_icons::on_art_loaded(move || {
            if let Some(p) = w.upgrade() {
                p.in_area.queue_draw();
                p.out_area.queue_draw();
            }
        });
        let weak = Rc::downgrade(&panel);
        glib::timeout_add_local(Duration::from_millis(400), move || match weak.upgrade() {
            Some(p) => {
                p.tick();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        panel
    }

    /// Puts the top-right buttons in the order (and on/off) from Settings.
    fn arrange_corner(&self) {
        let order: Vec<&str> = look::corner_order().into_iter().filter(|id| look::corner_shown(id)).collect();
        let key = order.join(",");
        if *self.corner_order.borrow() == key {
            return;
        }
        *self.corner_order.borrow_mut() = key;
        while let Some(c) = self.corner_icons.first_child() {
            self.corner_icons.remove(&c);
        }
        for id in order {
            if let Some((_, b)) = self.corner_btns.iter().find(|(b, _)| *b == id) {
                self.corner_icons.append(b);
            }
        }
        game_anchor::refit(&self.corner);
    }

    fn toggle_menu(&self) {
        let open = !self.data.borrow().menu_open;
        self.data.borrow_mut().menu_open = open;
        if open {
            self.rebuild_panel_toggles();
            self.rebuild_hidden_btns();
        }
        self.menu.set_visible(open);
        self.menu_btn.queue_draw();
        self.key.set(u64::MAX);
        game_anchor::refit(&self.corner);
    }

    fn build_menu(self: &Rc<Self>) {
        let item = |text: &str, hint: &str, main: bool| -> GtkBox {
            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.add_css_class("menu-item");
            if main {
                row.add_css_class("main");
            }
            let l = Label::new(Some(text));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            row.append(&l);
            if !hint.is_empty() {
                let h = Label::new(Some(hint));
                h.add_css_class("menu-hint");
                row.append(&h);
            }
            row
        };
        let sep = || {
            let s = GtkBox::new(Orientation::Horizontal, 0);
            s.add_css_class("menu-sep");
            s
        };
        self.menu.append(&self.hidden_btns_menu);
        let entries: Vec<(&str, &str, &'static str, bool)> = vec![
            ("Opponents list", "boards on hover", "opponents", false),
            ("Reset session", "", "reset_session", false),
            ("Search the minion list", "", "search", false),
        ];
        for (text, hint, action, main) in entries {
            let row = item(text, hint, main);
            let weak = Rc::downgrade(self);
            on_click(&row, move || {
                look::run(action);
                if let Some(p) = weak.upgrade() {
                    p.toggle_menu();
                }
            });
            self.menu.append(&row);
        }
        self.menu.append(&sep());
        let panels = item("Show or hide panels", "›", false);
        let weak = Rc::downgrade(self);
        on_click(&panels, move || {
            if let Some(p) = weak.upgrade() {
                let v = !p.panels_menu.is_visible();
                p.panels_menu.set_visible(v);
                p.rebuild_panel_toggles();
                game_anchor::refit(&p.window);
            }
        });
        self.menu.append(&panels);
        self.menu.append(&self.panels_menu);
        let reset = item("Reset panel positions", "", false);
        on_click(&reset, crate::ui::layer::reset_positions);
        self.menu.append(&reset);
        self.menu.append(&sep());
        let tail: Vec<(&str, &str, &'static str)> = vec![
            ("Settings", "", "settings"),
            ("Updates & patch notes", "", "patch_notes"),
            ("GitHub · Ko-fi", "", "links"),
        ];
        for (text, hint, action) in tail {
            let row = item(text, hint, false);
            let weak = Rc::downgrade(self);
            on_click(&row, move || {
                match action {
                    "settings" => crate::ui::settings_window::open(),
                    "patch_notes" => crate::ui::panels::patch_notes::open(),
                    _ => crate::ui::settings_window::open_url("https://github.com/HeIIKaiser/bg-tracker-linux"),
                }
                if let Some(p) = weak.upgrade() {
                    p.toggle_menu();
                }
            });
            self.menu.append(&row);
        }
        self.menu.append(&sep());
        let quit = item("Quit tracker", "", false);
        on_click(&quit, || {
            look::run("quit");
        });
        self.menu.append(&quit);
    }

    /// The show/hide switches (rebuilt on open, so they show the state).
    /// Buttons switched off in the top-right bar stay reachable here.
    fn rebuild_hidden_btns(&self) {
        while let Some(c) = self.hidden_btns_menu.first_child() {
            self.hidden_btns_menu.remove(&c);
        }
        for (id, name) in look::CORNER_BUTTONS {
            if id == "menu" || look::corner_shown(id) {
                continue;
            }
            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.add_css_class("menu-item");
            let l = Label::new(Some(name));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            row.append(&l);
            on_click(&row, move || {
                match id {
                    "history" => {
                        look::run("history");
                    }
                    "guide" => {
                        look::run("hero_guide");
                    }
                    "layout" => crate::ui::layer::set_edit_mode(!crate::ui::layer::edit_mode()),
                    "bell" => crate::ui::panels::patch_notes::open(),
                    _ => {}
                }
                look::run("close_menu");
            });
            self.hidden_btns_menu.append(&row);
        }
    }

    fn rebuild_panel_toggles(&self) {
        while let Some(c) = self.panels_menu.first_child() {
            self.panels_menu.remove(&c);
        }
        #[allow(clippy::type_complexity)]
        let toggles: Vec<(&str, bool, Box<dyn Fn(bool)>)> = vec![
            ("Minion list", !ul::minions_hidden(), Box::new(|v| ul::set_minions_hidden(!v))),
            ("Names & ratings by the portraits", !ul::ratings_hidden(), Box::new(|v| ul::set_ratings_hidden(!v))),
            ("Tier & tribe by the portraits", ul::on(opt::PORTRAIT_TRIBES, true), Box::new(|v| ul::set_on(opt::PORTRAIT_TRIBES, v))),
            ("Fight odds", ul::on(opt::ODDS, true), Box::new(|v| ul::set_on(opt::ODDS, v))),
            ("Counters", ul::on(opt::COUNTERS, true), Box::new(|v| ul::set_on(opt::COUNTERS, v))),
            ("Last-seen boards", ul::on(opt::BOARD_POPUP, true), Box::new(|v| ul::set_on(opt::BOARD_POPUP, v))),
            ("Session", ul::on(opt::SESSION, true), Box::new(|v| ul::set_on(opt::SESSION, v))),
        ];
        for (name, on, set) in toggles {
            let l = Label::new(Some(&format!("{} {name}", if on { "●" } else { "○" })));
            l.set_xalign(0.0);
            l.add_css_class("menu-sub");
            if on {
                l.add_css_class("on");
            }
            let set = Rc::new(set);
            let lab = l.clone();
            let state = Rc::new(Cell::new(on));
            let name = name.to_string();
            on_click(&l, move || {
                let v = !state.get();
                state.set(v);
                set(v);
                lab.set_text(&format!("{} {name}", if v { "●" } else { "○" }));
                if v {
                    lab.add_css_class("on");
                } else {
                    lab.remove_css_class("on");
                }
            });
            self.panels_menu.append(&l);
        }
    }

    fn tick(&self) {
        let game = GAME_GEOMETRY.lock().ok().and_then(|g| *g);
        let live = minion_pool::live();
        let in_bg = minion_pool::on_game_screen() || MENU_VISIBLE.load(Ordering::Relaxed);
        if in_bg {
            self.last_bg.set(Some(Instant::now()));
        }
        let recently = self.last_bg.get().is_some_and(|t| t.elapsed() < Duration::from_secs(15));
        let show = look::column() && (in_bg || recently || crate::ui::layer::edit_mode());
        // The game is over but its last fight is still playing: keep the
        // column as it was, so the session doesn't show the result yet.
        if show && minion_pool::result_hidden() && self.window.is_visible() {
            return;
        }
        let Some(game) = game.filter(|_| show) else {
            if self.window.is_visible() {
                self.window.set_visible(false);
                hover_game(None);
            }
            if self.corner.is_visible() {
                self.corner.set_visible(false);
            }
            self.key.set(u64::MAX);
            return;
        };
        let pool = minion_pool::pool();
        let s = session();
        let history = game_history::all();
        let update_ready = crate::services::updater::installed_version().is_some();

        // Tribes: in, then out (the rest of this season's tribes).
        let tribes_in: Vec<Tribe> = live.tribes.clone();
        let complete = live.known_tribes().is_some();
        let unknown = if complete { 0 } else { minion_pool::LOBBY_TRIBES.saturating_sub(tribes_in.len()) };
        let tribes_out: Vec<Tribe> = if complete && ul::choice(key::TRIBE_ROWS, "split") == "split" {
            let mut all: Vec<Tribe> = pool
                .map(|p| {
                    p.cards
                        .iter()
                        .filter(|c| !c.is_spell && !c.duos_only)
                        .flat_map(|c| c.tribes.iter().copied())
                        .filter(|t| *t != Tribe::All)
                        .collect()
                })
                .unwrap_or_default();
            all.sort();
            all.dedup();
            all.into_iter().filter(|t| !tribes_in.contains(t)).collect()
        } else {
            Vec::new()
        };
        let deity = live
            .deity
            .filter(|_| ul::on(key::DEITY, true) && (live.tribes.contains(&Tribe::Aberration) || live.deity.is_some()))
            .and_then(|d| pool.and_then(|p| p.special_by_dbf(d)).map(|c| (c.name.clone(), c.text.clone())));
        let anomaly = live
            .anomaly
            .filter(|_| ul::on(key::ANOMALY, true))
            .and_then(|d| pool.and_then(|p| p.special_by_dbf(d)).map(|c| (c.name.clone(), c.text.clone())));
        let ratings = if ul::on(key::MMR_GRAPH, true) {
            let mut series = rating_series(s.current.as_ref().map(|r| r.rating), &history, s.games().clamp(4, 30));
            // Games without a rating change: at least the session's start
            // to now.
            if series.len() < 2
                && let (Some(a), Some(b)) = (s.start.as_ref().map(|r| r.rating), s.current.as_ref().map(|r| r.rating))
                && a != b
            {
                series = vec![a, b];
            }
            series
        } else {
            Vec::new()
        };

        let mut h = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        (game.x, game.y, game.width, game.height).hash(&mut h);
        (live.in_game, live.turn, format!("{tribes_in:?}{tribes_out:?}{unknown}")).hash(&mut h);
        (&deity, &anomaly, &ratings, update_ready).hash(&mut h);
        SESSION_REV.load(Ordering::Relaxed).hash(&mut h);
        game_history::REV.load(Ordering::Relaxed).hash(&mut h);
        // Hero names come in once the card list has loaded.
        crate::ui::panels::opponent_board_popup::load_card_names();
        history.iter().take(PLACES).all(|g| crate::ui::panels::opponent_board_popup::resolve_card_name(&g.hero_card_id).is_some()).hash(&mut h);
        ul::rev().hash(&mut h);
        crate::ui::layer::edit_mode().hash(&mut h);
        let key = h.finish();
        if key == self.key.get() {
            return;
        }
        self.key.set(key);

        self.turn.set_text(&if live.in_game && live.turn > 0 { format!("Turn {}", live.turn) } else { "Battlegrounds".into() });
        {
            let mut d = self.data.borrow_mut();
            d.tribes_in = tribes_in;
            d.unknown = unknown;
            d.tribes_out = tribes_out;
            d.ratings = ratings;
            d.update_ready = update_ready;
        }
        let show_tribes = live.in_game && ul::on(opt::LOBBY_TRIBES, true) && !live.duos;
        self.tribes_sec.set_visible(show_tribes || deity.is_some());
        self.out_row.set_visible(!self.data.borrow().tribes_out.is_empty());
        match &deity {
            Some((name, text)) => {
                self.deity_name.set_text(&format!("Deity: {name}"));
                self.deity_text.set_text(text);
                self.deity.set_visible(true);
            }
            None => self.deity.set_visible(false),
        }
        match &anomaly {
            Some((name, text)) if live.in_game => {
                self.anomaly_name.set_text(name);
                self.anomaly_text.set_text(text);
                self.anomaly_sec.set_visible(true);
            }
            _ => self.anomaly_sec.set_visible(false),
        }

        // Session.
        let session_on = ul::on(opt::SESSION, true);
        self.session_sec.set_visible(session_on);
        match (s.start.as_ref(), s.current.as_ref()) {
            (Some(a), Some(b)) => {
                let d = b.rating as i64 - a.rating as i64;
                self.delta.set_text(&format!("{d:+}"));
                self.delta.remove_css_class("up");
                self.delta.remove_css_class("down");
                self.delta.add_css_class(if d >= 0 { "up" } else { "down" });
                self.delta.set_visible(true);
                self.rating.set_text(&format_rating(b.rating));
            }
            (_, Some(b)) => {
                self.delta.set_visible(false);
                self.rating.set_text(&format_rating(b.rating));
            }
            _ => {
                self.delta.set_visible(false);
                self.rating.set_text("—");
            }
        }
        let rank = s.leaderboard.as_ref().filter(|l| l.rank > 0).map(|l| format!("{} #{}", l.region, l.rank));
        self.rank.set_text(rank.as_deref().unwrap_or(""));
        self.graph.set_visible(self.data.borrow().ratings.len() >= 2);
        self.summary.set_text(&match s.avg_placement() {
            Some(avg) => format!(
                "{} game{} · {} top 4 · avg place {:.1}",
                s.games(),
                if s.games() == 1 { "" } else { "s" },
                s.wins(),
                avg
            ),
            None => "No games yet this session".into(),
        });
        while let Some(c) = self.places.first_child() {
            self.places.remove(&c);
        }
        let shown = s.games().min(PLACES).min(history.len());
        for (i, g) in history.iter().take(shown).enumerate() {
            let row = GtkBox::new(Orientation::Horizontal, 6);
            row.add_css_class("game-row");
            row.set_widget_name(&format!("game-{i}"));
            let pic = crate::ui::panels::history_window::hero_pic(&g.hero_card_id, 22);
            let weak = pic.downgrade();
            tribe_icons::on_art_loaded(move || {
                if let Some(p) = weak.upgrade() {
                    p.queue_draw();
                }
            });
            row.append(&pic);
            let name = label(&crate::ui::panels::history_window::hero_name(&g.hero_card_id), "game-hero");
            name.set_hexpand(true);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            name.set_max_width_chars(1);
            row.append(&name);
            let p = g.place.unwrap_or(0);
            let l = Label::new(Some(&if p > 0 { p.to_string() } else { "?".into() }));
            l.add_css_class("place");
            l.set_size_request(22, -1);
            if p == 1 {
                l.add_css_class("first");
            } else if (2..=4).contains(&p) {
                l.add_css_class("top4");
            }
            row.append(&l);
            let d = Label::new(Some(&match g.rating_change {
                Some(c) if c > 0 => format!("+{c}"),
                Some(c) => c.to_string(),
                None => "–".into(),
            }));
            d.add_css_class("game-delta");
            match g.rating_change {
                Some(c) if c > 0 => d.add_css_class("up"),
                Some(c) if c < 0 => d.add_css_class("down"),
                _ => {}
            }
            d.set_xalign(1.0);
            d.set_size_request(36, -1);
            row.append(&d);
            self.places.append(&row);
        }
        self.places.set_visible(shown > 0);

        self.in_area.queue_draw();
        self.out_area.queue_draw();
        self.graph.queue_draw();
        self.bell.queue_draw();
        game_anchor::place(&self.window, &game, ANCHOR);
        game_anchor::refit(&self.window);
        self.arrange_corner();
        game_anchor::place(&self.corner, &game, CORNER);
        game_anchor::refit(&self.corner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(change: Option<i64>) -> game_history::PastGame {
        game_history::PastGame {
            ended: String::new(),
            hero_card_id: String::new(),
            place: Some(1),
            turn: 10,
            duos: false,
            board: Vec::new(),
            rating_change: change,
            rating: None,
            recap: None,
            imported: false,
        }
    }

    #[test]
    fn ratings_walk_back_from_now() {
        let games = vec![game(Some(40)), game(Some(-20)), game(None), game(Some(5))];
        assert_eq!(rating_series(Some(1000), &games, 10), vec![980, 960, 1000]);
        assert!(rating_series(None, &games, 10).is_empty());
    }
}
