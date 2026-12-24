//! Session recap, left of the leaderboard (like hsbg.cards): your rating
//! at the start of the session and now, and your last games with hero,
//! place and rating change. Hover a game to see its final warband.
//!
//! The classic session panel (today's summary, right side) is still there
//! as an option.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, CssProvider, DrawingArea, Label, Orientation, Window};

use crate::services::game_history;
use crate::services::mmr::{GAME_GEOMETRY, MENU_VISIBLE, format_rating};
use crate::services::session::{SESSION_REV, session};
use crate::ui::layer::{Edge, KeyboardMode, Layer, OverlayLayer};
use crate::ui::panels::game_anchor::{self, GameAnchor};
use crate::ui::panels::last_warband::{hover_game, place_text};
use crate::ui::panels::opponent_board_popup::resolve_card_name;
use crate::ui::user_layout::{self as ul, opt};

/// Left of the portraits (1080p units).
const ANCHOR: GameAnchor = GameAnchor::TopLeft { x: 6.0, y: 170.0 };
/// Games listed.
const SHOWN: usize = 5;

const CSS: &str = r#"
window.bgt-recap-window { background-color: #141821; }
.bgt-recap { background-color: #141821; border: 1px solid #2c3446; padding: 8px 10px; }
.bgt-recap .head { font-size: 7.5pt; font-weight: bold; color: #8a93a6; }
.bgt-recap .total { font-size: 8.5pt; font-weight: bold; }
.bgt-recap .ratings { font-size: 13pt; color: #ffffff; margin-bottom: 4px; }
.bgt-recap .game { padding: 4px 2px; border-top: 1px solid #262d3d; }
.bgt-recap .game.hover { background-color: #1f2536; }
.bgt-recap .hero { font-size: 9.5pt; color: #e6e6ea; }
.bgt-recap .place { font-size: 9.5pt; font-weight: bold; }
.bgt-recap .change { font-size: 9.5pt; font-weight: bold; }
.bgt-recap .up { color: #7fdc8a; }
.bgt-recap .down { color: #ff7b72; }
.bgt-recap .flat { color: #a9a3b5; }
.bgt-recap .empty { font-size: 9pt; color: #8a93a6; }
"#;

/// Card ids live for the whole run (the art cache wants `'static`).
fn leak_id(id: &str) -> &'static str {
    thread_local! {
        static IDS: std::cell::RefCell<HashMap<String, &'static str>> = std::cell::RefCell::new(HashMap::new());
    }
    IDS.with(|m| *m.borrow_mut().entry(id.to_string()).or_insert_with(|| Box::leak(id.to_string().into_boxed_str())))
}

fn class_for(v: i64) -> &'static str {
    match v.signum() {
        1 => "up",
        -1 => "down",
        _ => "flat",
    }
}

pub struct SessionRecap {
    window: Window,
    total: Label,
    ratings: Label,
    games: GtkBox,
    key: Cell<u64>,
    /// Last time a game or the Battlegrounds menu was on screen.
    last_bg: Cell<Option<std::time::Instant>>,
}

impl SessionRecap {
    pub fn new() -> Rc<Self> {
        let window = Window::builder().title("Battlegrounds Session Recap").decorated(false).resizable(false).build();
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-session-recap");
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, false);
        window.set_anchor(Edge::Bottom, false);
        window.add_css_class("bgt-recap-window");

        let outer = GtkBox::new(Orientation::Vertical, 2);
        outer.add_css_class("bgt-recap");
        outer.set_size_request(200, -1);
        let head = GtkBox::new(Orientation::Horizontal, 6);
        let h = Label::new(Some("SESSION RECAP"));
        h.add_css_class("head");
        h.set_hexpand(true);
        h.set_xalign(0.0);
        let total = Label::new(None);
        total.add_css_class("total");
        head.append(&h);
        head.append(&total);
        let ratings = Label::new(None);
        ratings.add_css_class("ratings");
        let games = GtkBox::new(Orientation::Vertical, 0);
        outer.append(&head);
        outer.append(&ratings);
        outer.append(&games);
        window.set_child(Some(&outer));

        // Hover: which game row is under the mouse (one controller for the
        // list, so redrawing the rows doesn't end a hover).
        let motion = gtk4::EventControllerMotion::new();
        let list = games.clone();
        let over = move |x: f64, y: f64| {
            let mut w = list.pick(x, y, gtk4::PickFlags::DEFAULT);
            while let Some(widget) = w {
                if let Some(i) = widget.widget_name().strip_prefix("game-").and_then(|n| n.parse::<usize>().ok()) {
                    let mut c = list.first_child();
                    while let Some(row) = c {
                        if row == widget {
                            row.add_css_class("hover");
                        } else {
                            row.remove_css_class("hover");
                        }
                        c = row.next_sibling();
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
        let list = games.clone();
        motion.connect_leave(move |_| {
            // Re-mapping the window after a redraw sends a leave; the mouse
            // hasn't actually left.
            if LAST_REFIT.with(|t| t.get().is_some_and(|t| t.elapsed() < Duration::from_millis(500))) {
                return;
            }
            let mut c = list.first_child();
            while let Some(row) = c {
                row.remove_css_class("hover");
                c = row.next_sibling();
            }
            hover_game(None);
        });
        games.add_controller(motion);

        let css = CssProvider::new();
        css.load_from_string(CSS);
        gtk4::style_context_add_provider_for_display(&WidgetExt::display(&window), &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
        // Takes the mouse (hovering a game shows its warband); the spot
        // left of the leaderboard has nothing of the game's to click.

        let panel = Rc::new(Self { window, total, ratings, games, key: Cell::new(u64::MAX), last_bg: Cell::new(None) });
        let weak = Rc::downgrade(&panel);
        glib::timeout_add_local(Duration::from_millis(500), move || match weak.upgrade() {
            Some(p) => {
                p.tick();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        // A hero picture arrived: repaint the pictures (rebuilding the rows
        // would end a hover).
        let w = Rc::downgrade(&panel);
        crate::ui::tribe_icons::on_art_loaded(move || {
            if let Some(p) = w.upgrade() {
                let mut c = p.games.first_child();
                while let Some(row) = c {
                    if let Some(pic) = row.first_child() {
                        pic.queue_draw();
                    }
                    c = row.next_sibling();
                }
            }
        });
        panel
    }

    fn tick(&self) {
        let on = ul::on(opt::SESSION, true)
            && !crate::ui::look::column()
            && ul::choice(opt::SESSION_LOOK, "new") != "classic"
            && std::env::var("BGT_SESSION").map(|v| v != "0").unwrap_or(true);
        let game = GAME_GEOMETRY.lock().ok().and_then(|g| *g);
        let in_game = crate::services::minion_pool::live().in_game;
        let history = game_history::all();
        // Up for as long as you're in Battlegrounds: in a game and in its
        // menu (lobby, queue), with a short grace for the screens in between
        // (the end of a game, loading into the next).
        let in_bg = in_game || crate::services::minion_pool::on_game_screen() || MENU_VISIBLE.load(Ordering::Relaxed);
        if in_bg {
            self.last_bg.set(Some(std::time::Instant::now()));
        }
        let recently = self.last_bg.get().is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(15));
        let show = on && (in_bg || recently);
        // Game over, last fight still on screen: don't show the result yet.
        if show && crate::services::minion_pool::result_hidden() && self.window.is_visible() {
            return;
        }
        let Some(game) = game.filter(|_| show) else {
            if self.window.is_visible() {
                self.window.set_visible(false);
                hover_game(None);
            }
            self.key.set(u64::MAX);
            return;
        };
        let s = session();
        let names_ready = history.iter().all(|g| resolve_card_name(&g.hero_card_id).is_some());
        let mut h = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        (game.x, game.y, game.width, game.height, names_ready).hash(&mut h);
        SESSION_REV.load(Ordering::Relaxed).hash(&mut h);
        game_history::REV.load(Ordering::Relaxed).hash(&mut h);
        history.len().hash(&mut h);
        crate::ui::layer::edit_mode().hash(&mut h);
        let key = h.finish();
        if key == self.key.get() {
            return;
        }
        self.key.set(key);
        tracing::debug!("Recap: redraw ({} games)", history.len());

        // Start -> now.
        match (s.start.as_ref(), s.current.as_ref()) {
            (Some(a), Some(b)) => {
                let d = b.rating as i64 - a.rating as i64;
                self.ratings.set_text(&format!("{} → {}", format_rating(a.rating), format_rating(b.rating)));
                self.total.set_text(&format!("{d:+}"));
                for c in ["up", "down", "flat"] {
                    self.total.remove_css_class(c);
                }
                self.total.add_css_class(class_for(d));
            }
            (_, Some(b)) => {
                self.ratings.set_text(&format_rating(b.rating));
                self.total.set_text("");
            }
            _ => {
                self.ratings.set_text("Rating shows after the menu");
                self.total.set_text("");
            }
        }

        while let Some(c) = self.games.first_child() {
            self.games.remove(&c);
        }
        if history.is_empty() {
            let l = Label::new(Some("Your games show here, with their final warband on hover."));
            l.add_css_class("empty");
            l.set_wrap(true);
            l.set_max_width_chars(26);
            self.games.append(&l);
        }
        for (i, g) in history.iter().take(SHOWN).enumerate() {
            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.add_css_class("game");
            let pic = DrawingArea::new();
            pic.set_content_width(30);
            pic.set_content_height(30);
            let id = leak_id(&g.hero_card_id);
            pic.set_draw_func(move |_, cr, w, h| {
                let (w, h) = (f64::from(w), f64::from(h));
                crate::ui::tribe_icons::draw_card_disc(cr, id, "?", w / 2.0, h / 2.0, w.min(h) / 2.0 - 1.0);
            });
            let text = GtkBox::new(Orientation::Vertical, 0);
            text.set_hexpand(true);
            let name = Label::new(Some(&resolve_card_name(&g.hero_card_id).unwrap_or_else(|| g.hero_card_id.clone())));
            name.add_css_class("hero");
            name.set_xalign(0.0);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            name.set_max_width_chars(16);
            let place = Label::new(Some(&g.place.map(place_text).unwrap_or_else(|| "?".into())));
            place.add_css_class("place");
            place.add_css_class(match g.place {
                Some(1..=4) => "up",
                Some(_) => "down",
                None => "flat",
            });
            place.set_xalign(0.0);
            text.append(&name);
            text.append(&place);
            let change = Label::new(Some(&g.rating_change.map(|c| format!("{c:+}")).unwrap_or_default()));
            change.add_css_class("change");
            change.add_css_class(class_for(g.rating_change.unwrap_or(0)));
            change.set_valign(gtk4::Align::End);
            row.append(&pic);
            row.append(&text);
            row.append(&change);
            row.set_widget_name(&format!("game-{i}"));
            self.games.append(&row);
        }
        game_anchor::place(&self.window, &game, ANCHOR);
        LAST_REFIT.with(|t| t.set(Some(std::time::Instant::now())));
        game_anchor::refit(&self.window);
    }
}

thread_local! {
    static LAST_REFIT: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}
