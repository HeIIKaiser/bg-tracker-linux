//! Combat odds, the way other trackers show them: a box at the top of the
//! board with WIN / TIE / LOSS, a coloured bar, and your average damage,
//! your lethal chance, their lethal chance and their average damage.
//!
//! Click it to fold it to one line (remembered); click again to open it.
//! During the shop phase it shows the last fight's odds, dimmed. The
//! classic panel (bottom right) is still there as an option.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, CssProvider, DrawingArea, Label, Orientation, Window};

use crate::services::mmr::{GAME_GEOMETRY, MENU_VISIBLE};
use crate::ui::layer::{Edge, KeyboardMode, Layer, OverlayLayer};
use crate::ui::odds_viewmodel::{ODDS_DETAILS, OddsDisplayState, OddsViewModel};
use crate::ui::panels::game_anchor::{self, GameAnchor};
use crate::ui::panels::odds_panel::format_pct;
use crate::ui::user_layout::{self as ul, opt};

const CSS: &str = r#"
window.bgt-odds-window { background-color: #161a24; }
.bgt-odds { background-color: #161a24; border: 1px solid #2c3446; padding: 0; }
.bgt-odds.stale { opacity: 0.72; }
.bgt-odds label.caveat { color: #ffcf5a; font-size: 9pt; padding: 3px 8px 4px 8px; border-top: 1px solid #2c3446; }
.bgt-odds .cell { padding: 4px 22px 5px 22px; border-right: 1px solid #2c3446; }
.bgt-odds .cell.last { border-right: none; }
.bgt-odds .head { font-size: 7.5pt; font-weight: bold; color: #9aa3b5; }
.bgt-odds .head.win { color: #8fd18a; }
.bgt-odds .head.loss { color: #f08a7a; }
.bgt-odds .big { font-size: 15pt; color: #ffffff; }
.bgt-odds .chips { border-top: 1px solid #2c3446; }
.bgt-odds .chip { padding: 3px 14px; border-right: 1px solid #2c3446; font-size: 9.5pt; font-weight: bold; }
.bgt-odds .chip.last { border-right: none; }
.bgt-odds .good { color: #8fd18a; }
.bgt-odds .bad { color: #f08a7a; }
.bgt-odds .folded { padding: 3px 12px; font-size: 10pt; color: #e6e6ea; }
.bgt-odds .note { padding: 6px 14px; font-size: 9.5pt; color: #c9b98f; }
"#;

pub struct OddsBox {
    window: Window,
    frame: GtkBox,
    full: GtkBox,
    folded: Label,
    note: Label,
    pcts: [Label; 3],
    bar: DrawingArea,
    bar_values: Rc<Cell<(f64, f64, f64)>>,
    chips: [Label; 4],
    /// "⚠ ..." line under the chips.
    caveat: Label,
    key: Cell<u64>,
    /// Window width the box was last centred on.
    placed_w: Cell<i32>,
}

impl OddsBox {
    pub fn new(viewmodel: Arc<RwLock<OddsViewModel>>) -> Rc<Self> {
        let window = Window::builder().title("Battlegrounds Odds").decorated(false).resizable(false).build();
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-odds-box");
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, false);
        window.set_anchor(Edge::Bottom, false);
        window.add_css_class("bgt-odds-window");

        let frame = GtkBox::new(Orientation::Vertical, 0);
        frame.add_css_class("bgt-odds");

        let full = GtkBox::new(Orientation::Vertical, 0);
        let row = GtkBox::new(Orientation::Horizontal, 0);
        row.set_homogeneous(true);
        let mk = |head: &str, class: &str, last: bool| {
            let cell = GtkBox::new(Orientation::Vertical, 0);
            cell.add_css_class("cell");
            if last {
                cell.add_css_class("last");
            }
            let h = Label::new(Some(head));
            h.add_css_class("head");
            h.add_css_class(class);
            let v = Label::new(Some("–"));
            v.add_css_class("big");
            cell.append(&h);
            cell.append(&v);
            (cell, v)
        };
        let (c1, win) = mk("WIN", "win", false);
        let (c2, tie) = mk("TIE", "tie", false);
        let (c3, loss) = mk("LOSS", "loss", true);
        row.append(&c1);
        row.append(&c2);
        row.append(&c3);
        full.append(&row);

        let bar_values: Rc<Cell<(f64, f64, f64)>> = Rc::new(Cell::new((0.0, 0.0, 0.0)));
        let bar = DrawingArea::new();
        bar.set_content_height(4);
        {
            let v = Rc::clone(&bar_values);
            bar.set_draw_func(move |_, cr, w, h| {
                let (w, h) = (f64::from(w), f64::from(h));
                let (a, b, c) = v.get();
                let total = (a + b + c).max(0.001);
                let mut x = 0.0;
                for (part, rgb) in [(a, (0.40, 0.78, 0.38)), (b, (0.55, 0.57, 0.62)), (c, (0.90, 0.38, 0.33))] {
                    let pw = w * part / total;
                    cr.rectangle(x, 0.0, pw, h);
                    cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
                    let _ = cr.fill();
                    x += pw;
                }
            });
        }
        full.append(&bar);

        let chips_row = GtkBox::new(Orientation::Horizontal, 0);
        chips_row.add_css_class("chips");
        chips_row.set_homogeneous(true);
        let chip = |class: &str, last: bool, tip: &str| {
            let l = Label::new(None);
            l.add_css_class("chip");
            l.add_css_class(class);
            if last {
                l.add_css_class("last");
            }
            l.set_tooltip_text(Some(tip));
            chips_row.append(&l);
            l
        };
        let chips = [
            chip("good", false, "Your average damage when you win"),
            chip("good", false, "Chance you kill them"),
            chip("bad", false, "Chance they kill you"),
            chip("bad", true, "Their average damage when you lose"),
        ];
        full.append(&chips_row);
        // Why the odds may be off (a secret, too few simulations); hidden
        // when there's nothing to say.
        let caveat = Label::new(None);
        caveat.add_css_class("caveat");
        caveat.set_wrap(true);
        caveat.set_max_width_chars(40);
        caveat.set_visible(false);
        full.append(&caveat);

        let folded = Label::new(None);
        folded.add_css_class("folded");
        folded.set_use_markup(true);
        let note = Label::new(None);
        note.add_css_class("note");

        frame.append(&full);
        frame.append(&folded);
        frame.append(&note);
        window.set_child(Some(&frame));

        let css = CssProvider::new();
        css.load_from_string(CSS);
        gtk4::style_context_add_provider_for_display(&WidgetExt::display(&window), &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);

        // Click: fold / unfold (remembered).
        let click = gtk4::GestureClick::new();
        click.connect_released(|_, _, _, _| {
            if !crate::ui::layer::edit_mode() {
                ul::set_on(opt::ODDS_FOLDED, !ul::on(opt::ODDS_FOLDED, false));
            }
        });
        window.add_controller(click);

        let panel = Rc::new(Self {
            window,
            frame,
            full,
            folded,
            note,
            pcts: [win, tie, loss],
            bar,
            bar_values,
            chips,
            caveat,
            key: Cell::new(u64::MAX),
            placed_w: Cell::new(-1),
        });
        let weak = Rc::downgrade(&panel);
        glib::timeout_add_local(Duration::from_millis(250), move || match weak.upgrade() {
            Some(p) => {
                p.tick(&viewmodel);
                p.recentre();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        panel
    }

    fn tick(&self, viewmodel: &Arc<RwLock<OddsViewModel>>) {
        let new_look = ul::choice(opt::ODDS_LOOK, "new") != "classic";
        let enabled = ul::on(opt::ODDS, true) && new_look;
        let game = GAME_GEOMETRY.lock().ok().and_then(|g| *g);
        let Ok(vm) = viewmodel.read() else { return };
        let showable = vm.content_showable_any() && !MENU_VISIBLE.load(std::sync::atomic::Ordering::Relaxed);
        let Some(game) = game.filter(|_| enabled && (showable || crate::ui::layer::edit_mode())) else {
            if self.window.is_visible() {
                self.window.set_visible(false);
            }
            self.key.set(u64::MAX);
            return;
        };
        let details = ODDS_DETAILS.lock().map(|d| *d).unwrap_or_default();
        let folded = ul::on(opt::ODDS_FOLDED, false);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        (game.x, game.y, game.width, game.height, folded, vm.state_hash()).hash(&mut h);
        format!("{details:?}").hash(&mut h);
        crate::ui::layer::edit_mode().hash(&mut h);
        let key = h.finish();
        if key == self.key.get() {
            return;
        }
        self.key.set(key);

        let (w, t, l) = (vm.win_pct(), vm.tie_pct(), vm.loss_pct());
        let error = match vm.display_state() {
            OddsDisplayState::SetupError(m) => Some(m.clone()),
            _ => None,
        };
        let has = vm.has_result();
        if vm.is_stale() {
            self.frame.add_css_class("stale");
        } else {
            self.frame.remove_css_class("stale");
        }
        drop(vm);

        self.note.set_visible(error.is_some() || (!has && !folded));
        self.note.set_text(&error.clone().unwrap_or_else(|| "Working out the odds…".to_string()));
        self.full.set_visible(has && !folded && error.is_none());
        self.folded.set_visible(folded && error.is_none());
        let p = |v: Option<f64>| v.map(format_pct).unwrap_or_else(|| "–".to_string());
        // For markup: "<1%" / ">99%" would break it and leave the line empty.
        let pm = |v: Option<f64>| glib::markup_escape_text(&p(v)).to_string();
        if folded {
            self.folded.set_markup(&format!(
                "Odds  <span foreground=\"#8fd18a\"><b>{}</b></span>  ·  {}  ·  <span foreground=\"#f08a7a\"><b>{}</b></span>{}  ▾",
                pm(w),
                pm(t),
                pm(l),
                if has && details.caveat.is_some() { "  <span foreground=\"#ffcf5a\">⚠</span>" } else { "" }
            ));
        }
        let caveat = details.caveat.filter(|_| has && error.is_none());
        self.caveat.set_text(&caveat.map(|c| format!("⚠ {c}")).unwrap_or_default());
        self.caveat.set_visible(caveat.is_some());
        self.frame.set_tooltip_text(caveat);
        for (label, v) in self.pcts.iter().zip([w, t, l]) {
            label.set_text(&p(v));
        }
        self.bar_values.set((w.unwrap_or(0.0), t.unwrap_or(0.0), l.unwrap_or(0.0)));
        self.bar.queue_draw();
        let dmg = |v: Option<f64>| v.map(|d| format!("⚔ {d:.1}")).unwrap_or_else(|| "⚔ –".to_string());
        let pct = |v: Option<f64>| v.map(|d| format!("☠ {}", format_pct(d))).unwrap_or_else(|| "☠ –".to_string());
        self.chips[0].set_text(&dmg(details.damage_won));
        self.chips[1].set_text(&pct(details.lethal_won));
        self.chips[2].set_text(&pct(details.lethal_lost));
        self.chips[3].set_text(&dmg(details.damage_lost));

        // Top centre of the game, over the frame above Bob/the opponent.
        let k = game.height as f64 / 1080.0;
        let s = crate::ui::layer::monitor_of(&self.window).map_or(1, |m| m.scale_factor()).max(1) as f64;
        let zoom = crate::ui::zoom::bin_of(&self.window).map_or(1.0, |b| b.zoom());
        let (_, nat_w, _, _) = self.frame.measure(Orientation::Horizontal, -1);
        let width_units = f64::from(nat_w) * zoom * s / k;
        let game_w_units = game.width as f64 / k;
        game_anchor::place(
            &self.window,
            &game,
            GameAnchor::TopLeft { x: (game_w_units - width_units) / 2.0, y: 2.0 },
        );
        game_anchor::refit(&self.window);
        self.placed_w.set(-1);
    }

    /// Centres the box on the width the window really took: the measure
    /// before a refit can still be the old content's (fold/unfold, new
    /// numbers), which left it off-centre.
    fn recentre(&self) {
        let w = self.window.width();
        if w <= 1 || !self.window.is_visible() || w == self.placed_w.get() {
            return;
        }
        let Some(game) = GAME_GEOMETRY.lock().ok().and_then(|g| *g) else { return };
        let k = game.height as f64 / 1080.0;
        let s = crate::ui::layer::monitor_of(&self.window).map_or(1, |m| m.scale_factor()).max(1) as f64;
        let width_units = f64::from(w) * s / k;
        let game_w_units = game.width as f64 / k;
        game_anchor::place(&self.window, &game, GameAnchor::TopLeft { x: (game_w_units - width_units) / 2.0, y: 2.0 });
        self.placed_w.set(w);
    }
}
