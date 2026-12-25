//! Minion list, the way HDT and Firestone do it: a bar of buttons for
//! tavern tiers, the lobby's tribes, keywords, tavern spells and comp
//! guides. Clicking one opens the matching list under the bar:
//!
//! * a tier: that tier's minions grouped by tribe, spells at the bottom;
//! * a tribe or keyword: those minions grouped by tier;
//! * spells: tavern spells by tier;
//! * comps: HSReplay's comp guides; clicking a comp lists its core and
//!   add-on minions.
//!
//! Only the lobby's tribes are listed once all five are known. Minions
//! Bob is offering right now are highlighted. Hovering a row shows the
//! card text at the bottom.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use gdk4::gdk_pixbuf;
use gdk4::prelude::GdkCairoContextExt;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Box as GtkBox, CssProvider, DrawingArea, EventControllerMotion, GestureClick, Label, Orientation,
    Picture, PolicyType, ScrolledWindow, Window,
};

use crate::services::card_art::CardArtService;
use crate::services::minion_pool::{self, Keyword, Live, PoolCard, Special, SpecialKind, Tribe, LIVE_REV};
use crate::services::mmr::GAME_GEOMETRY;
use crate::ui::composition_viewmodel::CompositionGuidesViewModel;
use crate::ui::layer::{Edge, KeyboardMode, Layer, OverlayLayer};
use crate::ui::panels::game_anchor::{self, GameAnchor};

/// Right of the board, under the control bar (1080p units).
const ANCHOR: GameAnchor = GameAnchor::TopRight { right: 8.0, y: 56.0 };
/// Panel width in 1080p-ish logical pixels.
const WIDTH: i32 = 350;
/// The new look's default width (buttons in aligned rows).
const COMPACT_WIDTH: i32 = 300;
/// How narrow and wide the list can be set (Settings → Minion list).
pub const MIN_WIDTH: i32 = 250;
pub const MAX_WIDTH: i32 = 520;

/// The list's width: the setting, or the look's default.
pub fn list_width() -> i32 {
    let default = if crate::ui::look::obsidian() { COMPACT_WIDTH } else { WIDTH };
    crate::ui::user_layout::choice(crate::ui::look::key::LIST_WIDTH, "")
        .parse::<i32>()
        .map_or(default, |w| w.clamp(MIN_WIDTH, MAX_WIDTH))
}

/// The card art strip on each row grows and shrinks with the list, so
/// names keep their room.
fn art_width() -> i32 {
    ((f64::from(list_width()) * 0.3).round() as i32).clamp(60, ART_W)
}
/// Art strip on each row.
const ART_W: i32 = 110;
const ROW_H: i32 = 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Tier(i32),
    Tribe(Tribe),
    Keyword(Keyword),
    Spells,
    Comps,
    Comp(i32),
    Trinkets,
    DarkGifts,
    Timewarped,
    /// Results of the search field.
    Search,
}

pub struct MinionTiersPanel {
    window: Window,
    header: GtkBox,
    scroller: ScrolledWindow,
    list: GtkBox,
    info: Label,
    view: Cell<Option<View>>,
    max_h: Cell<i32>,
    rev: Cell<u64>,
    comps_loaded: Cell<bool>,
    placed_for: Cell<Option<(i32, i32, u32, u32)>>,
    /// The width the list was last built for (setting).
    built_width: Cell<i32>,
    /// Timewarped tab: also list the cards not seen in games lately.
    timewarp_rest: Cell<bool>,
    card_art: Arc<CardArtService>,
    comps: Arc<RwLock<CompositionGuidesViewModel>>,
    /// Header key last built, to skip rebuilding the bar.
    header_key: RefCell<String>,
    popup: CardPopup,
    last_why: RefCell<String>,
    /// The sample card is up for layout mode.
    layout_preview: Cell<bool>,
    search: gtk4::Entry,
    query: RefCell<String>,
    /// The view open before searching, back on Esc.
    before_search: Cell<Option<View>>,
}

/// Full card (normal and golden) next to the panel while a row is hovered.
struct CardPopup {
    window: Window,
    normal: Picture,
    golden: Picture,
    renders: Arc<CardArtService>,
    /// Card shown (or being loaded); stale loads are dropped.
    current: Rc<RefCell<String>>,
    /// Bumped on every enter/leave, so a delayed hide can tell it's stale.
    generation: Rc<Cell<u64>>,
}

const CARD_W: i32 = 200;
const CARD_H: i32 = 262;

impl CardPopup {
    fn new() -> Self {
        let window = Window::builder()
            .title("Battlegrounds Card")
            .decorated(false)
            .resizable(false)
            .build();
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-minion-card");
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Right, true);
        window.set_anchor(Edge::Left, false);
        window.set_anchor(Edge::Bottom, false);
        window.add_css_class("bgt-mt-card-window");
        let row = GtkBox::new(Orientation::Horizontal, 4);
        row.add_css_class("bgt-mt-card");
        let pic = || {
            let p = Picture::new();
            p.set_size_request(CARD_W, CARD_H);
            p.set_can_shrink(true);
            p.set_content_fit(gtk4::ContentFit::Contain);
            p
        };
        let normal = pic();
        let golden = pic();
        row.append(&normal);
        row.append(&golden);
        window.set_child(Some(&row));
        crate::ui::layer::set_click_through(&window, true);
        Self {
            window,
            normal,
            golden,
            renders: Arc::new(CardArtService::card_renders()),
            current: Rc::new(RefCell::new(String::new())),
            generation: Rc::new(Cell::new(0)),
        }
    }

    fn load(&self, pic: &Picture, id: String) {
        pic.set_paintable(None::<&gdk4::Paintable>);
        let renders = Arc::clone(&self.renders);
        let current = Rc::clone(&self.current);
        let key = current.borrow().clone();
        let pic = pic.clone();
        glib::spawn_future_local(async move {
            if let Ok(path) = renders.get(&id).await {
                if *current.borrow() == key {
                    pic.set_filename(Some(&path));
                }
            }
        });
    }

    fn hide_soon(&self) {
        let g = self.generation.get() + 1;
        self.generation.set(g);
        let generation = Rc::clone(&self.generation);
        let w = self.window.clone();
        let current = Rc::clone(&self.current);
        glib::timeout_add_local_once(Duration::from_millis(120), move || {
            if generation.get() == g {
                w.set_visible(false);
                current.borrow_mut().clear();
            }
        });
    }

    fn hide(&self) {
        self.generation.set(self.generation.get() + 1);
        self.window.set_visible(false);
        self.current.borrow_mut().clear();
    }
}

impl MinionTiersPanel {
    pub fn new(comps: Arc<RwLock<CompositionGuidesViewModel>>) -> Rc<Self> {
        let card_art = Arc::new(CardArtService::tiles());
        let window = Window::builder()
            .title("Battlegrounds Minions")
            .decorated(false)
            .resizable(false)
            .build();
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-minions");
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Right, true);
        window.set_anchor(Edge::Left, false);
        window.set_anchor(Edge::Bottom, false);
        window.add_css_class("bgt-mt-window");

        let outer = GtkBox::new(Orientation::Vertical, 0);
        outer.add_css_class("bgt-mt");
        outer.set_size_request(WIDTH, -1);
        let search = gtk4::Entry::new();
        search.add_css_class("bgt-mt-search");
        search.set_placeholder_text(Some("Search: name, tribe, keyword, t4…"));
        search.set_margin_start(6);
        search.set_margin_end(6);
        search.set_margin_top(6);
        outer.append(&search);
        let header = GtkBox::new(Orientation::Vertical, 3);
        header.add_css_class("bgt-mt-header");
        outer.append(&header);

        let list = GtkBox::new(Orientation::Vertical, 0);
        let scroller = ScrolledWindow::new();
        scroller.set_policy(PolicyType::Never, PolicyType::Automatic);
        scroller.set_propagate_natural_height(true);
        scroller.set_overlay_scrolling(false);
        scroller.set_child(Some(&list));
        scroller.set_visible(false);
        scroller.add_css_class("bgt-mt-scroll");
        outer.append(&scroller);

        let info = Label::new(None);
        info.add_css_class("bgt-mt-info");
        info.set_wrap(true);
        info.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        info.set_lines(4);
        info.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        info.set_xalign(0.0);
        info.set_yalign(0.0);
        info.set_max_width_chars(1);
        info.set_hexpand(true);
        info.set_visible(false);
        outer.append(&info);
        window.set_child(Some(&outer));

        let css = CssProvider::new();
        css.load_from_string(CSS);
        gtk4::style_context_add_provider_for_display(
            &WidgetExt::display(&window),
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );

        let panel = Rc::new(Self {
            window,
            header,
            scroller,
            list,
            info,
            view: Cell::new(None),
            max_h: Cell::new(500),
            rev: Cell::new(0),
            comps_loaded: Cell::new(false),
            placed_for: Cell::new(None),
            built_width: Cell::new(0),
            timewarp_rest: Cell::new(false),
            card_art,
            comps,
            header_key: RefCell::new(String::new()),
            popup: CardPopup::new(),
            last_why: RefCell::new(String::new()),
            layout_preview: Cell::new(false),
            search,
            query: RefCell::new(String::new()),
            before_search: Cell::new(None),
        });
        panel.wire_search();
        let weak = Rc::downgrade(&panel);
        glib::timeout_add_local(Duration::from_millis(300), move || match weak.upgrade() {
            Some(p) => {
                p.tick();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        panel
    }

    fn tick(self: &Rc<Self>) {
        if let Some(spec) = REQUEST.lock().ok().and_then(|mut r| r.take()) {
            let already = spec == "comps" && matches!(self.view.get(), Some(View::Comps | View::Comp(_)));
            if already {
                self.open(None);
            } else {
                self.demo_open(&spec);
            }
        }
        let game = GAME_GEOMETRY.lock().ok().and_then(|g| *g);
        let in_menu = crate::services::mmr::MENU_VISIBLE.load(Ordering::Relaxed);
        let live = minion_pool::live();
        let show = minion_pool::on_game_screen() && !in_menu && minion_pool::pool().is_some() && !forced_off();
        let why = format!(
            "in game {}, menu {}, card pool {}, switched off {}, game window {}",
            live.in_game,
            in_menu,
            minion_pool::pool().is_some(),
            forced_off(),
            game.is_some()
        );
        if *self.last_why.borrow() != why {
            tracing::info!("Minion list: {why}");
            *self.last_why.borrow_mut() = why;
        }
        let Some(game) = game.filter(|_| show) else {
            if self.window.is_visible() {
                self.window.set_visible(false);
                self.popup.hide();
            }
            self.layout_preview.set(false);
            self.placed_for.set(None);
            return;
        };
        self.sync_layout_preview();
        let comps_loaded = self.comps.read().map(|c| c.is_loaded()).unwrap_or(false);
        let rev = LIVE_REV.load(Ordering::Relaxed);
        let key = Some((game.x, game.y, game.width, game.height));
        if rev == self.rev.get()
            && key == self.placed_for.get()
            && comps_loaded == self.comps_loaded.get()
            && list_width() == self.built_width.get()
        {
            return;
        }
        self.built_width.set(list_width());
        let moved = key != self.placed_for.get();
        self.rev.set(rev);
        self.comps_loaded.set(comps_loaded);
        self.placed_for.set(key);

        let scale = crate::ui::layer::ui_scale().max(1) as f64;
        let max_h = (game.height as f64 / scale * 0.55) as i32;
        self.max_h.set(max_h.max(200));

        let header_changed = self.build_header(&live);
        let scroll = self.scroller.vadjustment().value();
        self.build_list(&live);
        if scroll > 0.0 {
            let adj = self.scroller.vadjustment();
            glib::idle_add_local_once(move || adj.set_value(scroll));
        }
        game_anchor::place(&self.window, &game, ANCHOR);
        if header_changed || moved || !self.window.is_visible() {
            game_anchor::refit(&self.window);
        }
    }

    /// Opens a view by name ("tier3", "tribe:Beast", "kw:D", "spells",
    /// "comps", "comp:110"); for demos.
    #[doc(hidden)]
    pub fn demo_open(self: &Rc<Self>, spec: &str) {
        let v = if let Some(t) = spec.strip_prefix("tier") {
            t.parse().ok().map(View::Tier)
        } else if let Some(t) = spec.strip_prefix("tribe:") {
            Tribe::REAL.iter().find(|x| x.name() == t).map(|x| View::Tribe(*x))
        } else if let Some(k) = spec.strip_prefix("kw:") {
            Keyword::ALL.iter().find(|x| x.short() == k).map(|x| View::Keyword(*x))
        } else if let Some(id) = spec.strip_prefix("comp:") {
            id.parse().ok().map(View::Comp)
        } else if spec == "comps" {
            Some(View::Comps)
        } else if spec == "spells" {
            Some(View::Spells)
        } else if spec == "trinkets" {
            Some(View::Trinkets)
        } else if spec == "gifts" {
            Some(View::DarkGifts)
        } else if spec == "timewarped" {
            Some(View::Timewarped)
        } else if let Some(q) = spec.strip_prefix("search:") {
            self.search.set_text(q);
            self.run_search(q);
            return;
        } else {
            None
        };
        self.open(v);
    }

    /// Opens `v`, or closes it when it's already open.
    fn toggle(self: &Rc<Self>, v: View) {
        let next = if self.view.get() == Some(v) { None } else { Some(v) };
        self.open(next);
    }

    fn open(self: &Rc<Self>, v: Option<View>) {
        self.view.set(v);
        self.header_key.borrow_mut().clear();
        let live = minion_pool::live();
        self.build_header(&live);
        self.build_list(&live);
        self.scroller.vadjustment().set_value(0.0);
        game_anchor::refit(&self.window);
    }

    /// Rebuilds the button bar if something on it changed.
    fn build_header(self: &Rc<Self>, live: &Live) -> bool {
        let max_tier = shown_max_tier(live);
        let pins = if crate::ui::user_layout::on(crate::ui::user_layout::opt::HALOS, false) {
            crate::ui::user_layout::pin_count()
        } else {
            0
        };
        let key = format!(
            "{:?}|{:?}|{}|{}|{pins}|{}|{}",
            self.view.get(),
            live.tribes,
            live.tier,
            max_tier,
            self.query.borrow(),
            crate::ui::look::keyword_icons()
        ) + &format!("{:?}{}", crate::ui::look::list_tribes(), crate::ui::look::obsidian());
        if *self.header_key.borrow() == key {
            return false;
        }
        *self.header_key.borrow_mut() = key;
        clear(&self.header);
        if let Some(outer) = self.header.parent() {
            outer.set_size_request(list_width(), -1);
        }
        let current = self.view.get();
        let q = self.query.borrow().clone();
        let search_tiers: Vec<i32> = if q.is_empty() { Vec::new() } else { search_hits(&q, live).iter().map(|h| h.tier()).collect() };
        let search_kw: Option<Keyword> = (!q.is_empty()).then(|| keyword_named(&q)).flatten();
        if crate::ui::look::obsidian() {
            self.compact_header(live, max_tier, pins, current, &search_tiers, search_kw);
            return true;
        }

        // Tiers + spells + comps.
        let row = GtkBox::new(Orientation::Horizontal, 3);
        let title = Label::new(Some("Tier"));
        title.add_css_class("bgt-mt-title");
        row.append(&title);
        for t in 1..=max_tier {
            let tip = if t > live.max_tier.max(6) {
                format!("Tavern tier {t} minions (the tavern stops at 6 this game, but cards, heroes and anomalies can still bring them)")
            } else {
                format!("Tavern tier {t} minions")
            };
            let b = self.button(&t.to_string(), &tip, View::Tier(t), current);
            b.add_css_class("bgt-mt-tier");
            if t == live.tier {
                b.add_css_class("current");
            }
            if search_tiers.contains(&t) {
                b.add_css_class("has-match");
            }
            row.append(&b);
        }
        let spacer = Label::new(None);
        spacer.set_hexpand(true);
        row.append(&spacer);
        row.append(&self.button("Spells", "Tavern spells", View::Spells, current));
        row.append(&self.button("Comps", "Comp guides with their minions", View::Comps, current));
        self.header.append(&row);

        // Seasonal and player-unique cards.
        let row = GtkBox::new(Orientation::Horizontal, 3);
        let title = Label::new(Some("More"));
        title.add_css_class("bgt-mt-title");
        row.append(&title);
        row.append(&self.button("Trinkets", "Trinkets: yours, the ones seen on opponents, and all of them", View::Trinkets, current));
        row.append(&self.button("Dark Gifts", "Every Dark Gift", View::DarkGifts, current));
        row.append(&self.button("Timewarped", "Timewarped minions and spells by tier", View::Timewarped, current));
        self.header.append(&row);

        // Lobby tribes.
        let row = GtkBox::new(Orientation::Horizontal, 3);
        let title = Label::new(Some("Tribes"));
        title.add_css_class("bgt-mt-title");
        row.append(&title);
        let shown: Vec<Tribe> = if live.tribes.is_empty() { Vec::new() } else { live.tribes.clone() };
        for t in &shown {
            if let Some(style) = crate::ui::look::list_tribes() {
                let tribe = *t;
                let b = self.drawn_button(View::Tribe(tribe), tribe.name(), current, 24, 20, move |cr, w, h, _active| {
                    crate::ui::tribe_icons::draw_icon(cr, style, tribe, w / 2.0, h / 2.0, 8.5);
                });
                b.add_css_class("bgt-mt-tribe");
                row.append(&b);
                continue;
            }
            let b = self.button(t.short(), t.name(), View::Tribe(*t), current);
            b.add_css_class("bgt-mt-tribe");
            b.add_css_class(t.css());
            row.append(&b);
        }
        let missing = minion_pool::LOBBY_TRIBES.saturating_sub(shown.len());
        if missing > 0 {
            let q = Label::new(Some(&"?".repeat(missing.min(5))));
            q.add_css_class("bgt-mt-unknown");
            q.set_tooltip_text(Some("Tribes not seen in the tavern yet"));
            row.append(&q);
        }
        // Unpin everything (cards and tribes) in one click.
        if pins > 0 {
            let spacer = Label::new(None);
            spacer.set_hexpand(true);
            row.append(&spacer);
            let b = Label::new(Some(&format!("Clear pins ({pins})")));
            b.add_css_class("bgt-mt-btn");
            b.add_css_class("bgt-mt-clear-pins");
            b.set_tooltip_text(Some("Clear all card, tribe, tier and keyword pins"));
            let click = GestureClick::new();
            let weak = Rc::downgrade(self);
            click.connect_released(move |_, _, _, _| {
                crate::ui::user_layout::clear_pins();
                if let Some(p) = weak.upgrade() {
                    p.open(p.view.get());
                }
            });
            b.add_controller(click);
            row.append(&b);
        }
        self.header.append(&row);

        // Keywords.
        let row = GtkBox::new(Orientation::Horizontal, 3);
        for k in Keyword::ALL {
            if crate::ui::look::keyword_icons() {
                let b = self.icon_button(k, current);
                if search_kw == Some(k) {
                    b.add_css_class("match");
                }
                row.append(&b);
                continue;
            }
            let b = self.button(k.short(), k.name(), View::Keyword(k), current);
            b.add_css_class("bgt-mt-kw");
            if search_kw == Some(k) {
                b.add_css_class("match");
            }
            row.append(&b);
        }
        self.header.append(&row);
        true
    }

    /// The new look's buttons: a label column and cells of equal width, so
    /// every row lines up (tiers 1–7, keywords in two rows of seven).
    fn compact_header(
        self: &Rc<Self>,
        live: &Live,
        max_tier: i32,
        pins: usize,
        current: Option<View>,
        search_tiers: &[i32],
        search_kw: Option<Keyword>,
    ) {
        const COLS: i32 = 7;
        let line = |title: &str| {
            let row = GtkBox::new(Orientation::Horizontal, 4);
            let t = Label::new(Some(title));
            t.add_css_class("bgt-mt-title");
            t.set_xalign(0.0);
            t.set_size_request(48, -1);
            row.append(&t);
            let grid = gtk4::Grid::new();
            grid.set_column_homogeneous(true);
            grid.set_column_spacing(3);
            grid.set_row_spacing(3);
            grid.set_hexpand(true);
            row.append(&grid);
            self.header.append(&row);
            grid
        };
        let fill = |w: &gtk4::Widget| {
            w.add_css_class("cell");
            w.set_hexpand(true);
            w.set_halign(gtk4::Align::Fill);
        };

        // Tiers.
        let grid = line("Tier");
        for t in 1..=max_tier.min(COLS) {
            let tip = if t > live.max_tier.max(6) {
                format!("Tavern tier {t} minions (the tavern stops at 6 this game, but cards, heroes and anomalies can still bring them)")
            } else {
                format!("Tavern tier {t} minions")
            };
            let b = self.button(&t.to_string(), &tip, View::Tier(t), current);
            b.add_css_class("bgt-mt-tier");
            if t == live.tier {
                b.add_css_class("current");
            }
            if search_tiers.contains(&t) {
                b.add_css_class("has-match");
            }
            fill(b.upcast_ref());
            grid.attach(&b, t - 1, 0, 1, 1);
        }

        // Card lists: three and two of equal width, filling the row.
        let grid = line("Cards");
        let lists: [(&str, &str, View, i32, i32); 5] = [
            ("Spells", "Tavern spells", View::Spells, 0, 0),
            ("Comps", "Comp guides with their minions", View::Comps, 1, 0),
            ("Trinkets", "Trinkets: yours, the ones seen on opponents, and all of them", View::Trinkets, 2, 0),
            ("Dark Gifts", "Every Dark Gift", View::DarkGifts, 0, 1),
            ("Timewarped", "Timewarped minions and spells by tier", View::Timewarped, 1, 1),
        ];
        // 6 columns: thirds on the first row, halves on the second.
        for (text, tip, v, col, row) in lists {
            let b = self.button(text, tip, v, current);
            fill(b.upcast_ref());
            let (c, span) = if row == 0 { (col * 2, 2) } else { (col * 3, 3) };
            grid.attach(&b, c, row, span, 1);
        }

        // Lobby tribes, then unknown ones, then Unpin.
        let grid = line("Tribes");
        let mut col = 0;
        for t in &live.tribes {
            let b: gtk4::Widget = if let Some(style) = crate::ui::look::list_tribes() {
                let tribe = *t;
                self.drawn_button(View::Tribe(tribe), tribe.name(), current, 24, 20, move |cr, w, h, _active| {
                    crate::ui::tribe_icons::draw_icon(cr, style, tribe, w / 2.0, h / 2.0, 8.5);
                })
                .upcast()
            } else {
                let b = self.button(t.short(), t.name(), View::Tribe(*t), current);
                b.add_css_class(t.css());
                b.upcast()
            };
            b.add_css_class("bgt-mt-tribe");
            fill(&b);
            grid.attach(&b, col, 0, 1, 1);
            col += 1;
        }
        for _ in live.tribes.len()..minion_pool::LOBBY_TRIBES {
            let q = Label::new(Some("?"));
            q.add_css_class("bgt-mt-unknown");
            q.set_tooltip_text(Some("Tribe not seen in the tavern yet"));
            grid.attach(&q, col, 0, 1, 1);
            col += 1;
        }
        if pins > 0 {
            let b = Label::new(Some(&format!("Unpin {pins}")));
            b.add_css_class("bgt-mt-btn");
            b.add_css_class("bgt-mt-clear-pins");
            b.set_tooltip_text(Some("Clear all card, tribe, tier and keyword pins"));
            let click = GestureClick::new();
            let weak = Rc::downgrade(self);
            click.connect_released(move |_, _, _, _| {
                crate::ui::user_layout::clear_pins();
                if let Some(p) = weak.upgrade() {
                    p.open(p.view.get());
                }
            });
            b.add_controller(click);
            fill(b.upcast_ref());
            grid.attach(&b, COLS - 2, 0, 2, 1);
        }

        // Keywords, seven to a row.
        let grid = line("Keywords");
        for (i, k) in Keyword::ALL.into_iter().enumerate() {
            let b: gtk4::Widget = if crate::ui::look::keyword_icons() {
                self.icon_button(k, current).upcast()
            } else {
                let b = self.button(k.short(), k.name(), View::Keyword(k), current);
                b.add_css_class("bgt-mt-kw");
                b.upcast()
            };
            if search_kw == Some(k) {
                b.add_css_class("match");
            }
            fill(&b);
            grid.attach(&b, i as i32 % COLS, i as i32 / COLS, 1, 1);
        }
    }

    /// A keyword button drawn as an icon (setting: keywords as icons).
    fn icon_button(self: &Rc<Self>, k: Keyword, current: Option<View>) -> DrawingArea {
        let b = self.drawn_button(View::Keyword(k), k.name(), current, 20, 18, move |cr, w, h, active| {
            let c = if active { (0.1, 0.07, 0.02) } else { (0.79, 0.80, 0.84) };
            crate::ui::tribe_icons::draw_keyword(cr, k, w / 2.0, h / 2.0, 6.5, c);
        });
        b.add_css_class("bgt-mt-kw");
        b
    }

    /// A button drawn with cairo (icons), with the same clicks as a text one.
    fn drawn_button(
        self: &Rc<Self>,
        v: View,
        tip: &str,
        current: Option<View>,
        w: i32,
        h: i32,
        draw: impl Fn(&gtk4::cairo::Context, f64, f64, bool) + 'static,
    ) -> DrawingArea {
        let b = DrawingArea::new();
        b.set_content_width(w);
        b.set_content_height(h);
        b.add_css_class("bgt-mt-btn");
        b.add_css_class("icon");
        b.set_tooltip_text(Some(tip));
        let active = current == Some(v);
        if active {
            b.add_css_class("active");
        }
        if is_pinned(v) {
            b.add_css_class("pinned");
        }
        b.set_draw_func(move |_, cr, w, h| draw(cr, f64::from(w), f64::from(h), active));
        self.add_clicks(&b, v);
        b
    }

    /// Left click opens the view; right click pins it (with rings on).
    fn add_clicks(self: &Rc<Self>, b: &impl IsA<gtk4::Widget>, v: View) {
        use crate::ui::user_layout as ul;
        let click = GestureClick::new();
        let weak = Rc::downgrade(self);
        click.connect_released(move |_, _, _, _| {
            if let Some(p) = weak.upgrade() {
                p.toggle(v);
            }
        });
        b.add_controller(click);
        if matches!(v, View::Tier(_) | View::Tribe(_) | View::Keyword(_)) {
            let click = GestureClick::new();
            click.set_button(3);
            let weak = Rc::downgrade(self);
            click.connect_released(move |_, _, _, _| {
                if !ul::on(ul::opt::HALOS, false) { return; }
                match v {
                    View::Tier(t) => ul::toggle_pin_tier(t),
                    View::Tribe(t) => ul::toggle_pin_tribe(t.name()),
                    View::Keyword(k) => ul::toggle_pin_keyword(k.name()),
                    _ => return,
                }
                if let Some(p) = weak.upgrade() {
                    p.open(p.view.get());
                }
            });
            b.add_controller(click);
        }
    }

    fn button(self: &Rc<Self>, text: &str, tip: &str, v: View, current: Option<View>) -> Label {
        let b = Label::new(Some(text));
        b.add_css_class("bgt-mt-btn");
        b.set_tooltip_text(Some(tip));
        if is_pinned(v) {
            b.add_css_class("pinned");
        }
        if current == Some(v) || matches!((current, v), (Some(View::Comp(_)), View::Comps)) {
            b.add_css_class("active");
        }
        self.add_clicks(&b, v);
        b
    }

    fn build_list(self: &Rc<Self>, live: &Live) {
        if !self.layout_preview.get() {
            self.popup.hide();
        }
        self.fill_list(live);
        // Overlay windows open at their minimum size, so the list's
        // height has to be its minimum too.
        let (_, nat, _, _) = self.list.measure(Orientation::Vertical, list_width());
        let h = if self.view.get() == Some(View::Search) { self.max_h.get() } else { nat.min(self.max_h.get()).max(1) };
        self.scroller.set_min_content_height(-1);
        self.scroller.set_max_content_height(h);
        self.scroller.set_min_content_height(h);
    }

    fn fill_list(self: &Rc<Self>, live: &Live) {
        clear(&self.list);
        let Some(view) = self.view.get() else {
            self.scroller.set_visible(false);
            self.info.set_visible(false);
            return;
        };
        let Some(pool) = minion_pool::pool() else { return };
        self.scroller.set_visible(true);
        self.info.set_visible(true);
        self.info.set_text("Hover a minion to see its text.");
        let lobby = live.known_tribes();
        let max_tier = shown_max_tier(live);
        let minions = || {
            pool.cards
                .iter()
                .filter(|c| !c.is_spell && c.tier <= max_tier && c.in_lobby(lobby) && c.in_mode(live.duos))
        };
        let spells = || pool.cards.iter().filter(|c| c.is_spell && c.tier <= max_tier && c.in_mode(live.duos));

        match view {
            View::Tier(t) => {
                if lobby.is_none() {
                    self.note("All tribes are listed until the lobby's five have been seen.");
                }
                let tribes: Vec<Tribe> = match lobby {
                    Some(l) => l.to_vec(),
                    None => Tribe::REAL.to_vec(),
                };
                for tribe in tribes {
                    let cards: Vec<&PoolCard> =
                        minions().filter(|c| c.tier == t && c.tribes.contains(&tribe)).collect();
                    self.group(tribe.name(), Some(tribe), &cards, live);
                }
                let all: Vec<&PoolCard> = minions().filter(|c| c.tier == t && c.tribes.contains(&Tribe::All)).collect();
                self.group("All tribes", Some(Tribe::All), &all, live);
                let neutral: Vec<&PoolCard> = minions().filter(|c| c.tier == t && c.is_neutral()).collect();
                self.group("Neutral", None, &neutral, live);
                let tier_spells: Vec<&PoolCard> = spells().filter(|c| c.tier == t).collect();
                self.group("Tavern spells", None, &tier_spells, live);
                if crate::ui::user_layout::on(crate::ui::look::key::TIMEWARPED_IN_TIERS, true) {
                    // Only the ones seen in games lately, once there are any.
                    let seen = crate::services::timewarp_seen::recent();
                    let tw: Vec<&Special> = pool
                        .specials_of(SpecialKind::Timewarped)
                        .filter(|c| c.tier == t && special_in_lobby(c, lobby))
                        .filter(|c| seen.is_empty() || seen.contains(&c.card_id))
                        .collect();
                    self.special_group("Timewarped", &tw);
                }
            }
            View::Tribe(tribe) => {
                for t in 1..=max_tier {
                    let cards: Vec<&PoolCard> = minions()
                        .filter(|c| c.tier == t && (c.tribes.contains(&tribe) || c.tribes.contains(&Tribe::All)))
                        .collect();
                    self.group(&format!("Tier {t}"), None, &cards, live);
                }
            }
            View::Keyword(k) => {
                for t in 1..=max_tier {
                    // Economy also covers tavern spells (Tavern Coin, ...).
                    let cards: Vec<&PoolCard> = minions()
                        .chain(spells().filter(|_| k == Keyword::Economy))
                        .filter(|c| c.tier == t && c.keywords.contains(&k))
                        .collect();
                    self.group(&format!("Tier {t}"), None, &cards, live);
                }
            }
            View::Spells => {
                for t in 1..=max_tier {
                    let cards: Vec<&PoolCard> = spells().filter(|c| c.tier == t).collect();
                    self.group(&format!("Tier {t}"), None, &cards, live);
                }
            }
            View::Comps => self.comps_list(live),
            View::Comp(id) => self.comp_detail(id, live),
            View::Trinkets => self.trinkets_list(live),
            View::DarkGifts => {
                self.info.set_text("Dark Gifts sit on minions; on last-seen boards a purple diamond marks them.");
                let all: Vec<&Special> = pool.specials_of(SpecialKind::DarkGift).collect();
                self.special_group("All Dark Gifts", &all);
            }
            View::Timewarped => {
                // The card list has every Timewarped card ever made; lead with
                // the ones seen in your games lately (the current pool).
                let seen = crate::services::timewarp_seen::recent();
                let all: Vec<&Special> =
                    pool.specials_of(SpecialKind::Timewarped).filter(|c| special_in_lobby(c, lobby)).collect();
                let (lately, rest): (Vec<&Special>, Vec<&Special>) =
                    all.iter().partition(|c| seen.is_empty() || seen.contains(&c.card_id));
                self.info.set_text(if seen.is_empty() {
                    "Every Timewarped card. Once you've played, the ones seen in your games come first."
                } else {
                    "Seen in your games in the last 30 days (the current pool); the rest below."
                });
                for t in 1..=7 {
                    let cards: Vec<&Special> = lately.iter().copied().filter(|c| c.tier == t).collect();
                    self.special_group(&format!("Tier {t}"), &cards);
                }
                if !rest.is_empty() {
                    let open = self.timewarp_rest.get();
                    let b = Label::new(Some(&format!(
                        "{} Not seen in your games lately  {}",
                        if open { "▾" } else { "▸" },
                        rest.len()
                    )));
                    b.add_css_class("bgt-mt-group");
                    b.add_css_class("toggle");
                    b.set_xalign(0.0);
                    b.set_tooltip_text(Some("Older Timewarped cards, probably out of the pool for now"));
                    let click = GestureClick::new();
                    let weak = Rc::downgrade(self);
                    click.connect_released(move |_, _, _, _| {
                        if let Some(p) = weak.upgrade() {
                            p.timewarp_rest.set(!p.timewarp_rest.get());
                            p.open(p.view.get());
                        }
                    });
                    b.add_controller(click);
                    self.list.append(&b);
                    if open {
                        for t in 1..=7 {
                            let cards: Vec<&Special> = rest.iter().copied().filter(|c| c.tier == t).collect();
                            self.special_group(&format!("Tier {t} · not seen lately"), &cards);
                        }
                    }
                }
            }
            View::Search => self.search_list(live),
        }
    }

    fn trinkets_list(self: &Rc<Self>, live: &Live) {
        let Some(pool) = minion_pool::pool() else { return };
        self.info.set_text("Trinkets belong to a player. Opponents' show once a fight reveals them.");
        let mine: Vec<&Special> = live.trinkets.iter().filter_map(|id| pool.special(id)).collect();
        self.special_group("Yours", &mine);
        let names = crate::services::hs_memory::view().names;
        let me = crate::services::session::own_name();
        for &(pid, _) in &live.places {
            let seen: Vec<&Special> = crate::services::game_recap::seen_trinkets(pid).iter().filter_map(|id| pool.special(id)).collect();
            if seen.is_empty() {
                continue;
            }
            let name = names
                .iter()
                .find(|(p, _)| *p == pid)
                .map(|(_, n)| n.split('#').next().unwrap_or(n).to_string())
                .unwrap_or_else(|| format!("Player {pid}"));
            if me.as_deref() == Some(name.as_str()) {
                continue;
            }
            self.special_group(&name, &seen);
        }
        let lesser: Vec<&Special> = pool.specials_of(SpecialKind::LesserTrinket).collect();
        self.special_group("Lesser trinkets", &lesser);
        let greater: Vec<&Special> = pool.specials_of(SpecialKind::GreaterTrinket).collect();
        self.special_group("Greater trinkets", &greater);
    }

    fn search_list(self: &Rc<Self>, live: &Live) {
        let q = self.query.borrow().clone();
        if q.trim().is_empty() {
            self.note("Type a name, tribe, keyword or tier (t4). Esc closes the search.");
            return;
        }
        let hits = search_hits(&q, live);
        self.info.set_text(&format!("{} matches. Esc closes the search.", hits.len()));
        if hits.is_empty() {
            self.note("Nothing matches.");
            return;
        }
        let mut minions: Vec<&PoolCard> = Vec::new();
        let mut spells: Vec<&PoolCard> = Vec::new();
        let mut specials: Vec<&Special> = Vec::new();
        for h in &hits {
            match h {
                Hit::Card(c) if c.is_spell => spells.push(c),
                Hit::Card(c) => minions.push(c),
                Hit::Special(s) => specials.push(s),
            }
        }
        self.group("Minions", None, &minions, live);
        self.group("Tavern spells", None, &spells, live);
        let tw: Vec<&Special> = specials.iter().copied().filter(|s| s.kind == SpecialKind::Timewarped).collect();
        self.special_group("Timewarped", &tw);
        let tr: Vec<&Special> = specials
            .iter()
            .copied()
            .filter(|s| matches!(s.kind, SpecialKind::LesserTrinket | SpecialKind::GreaterTrinket))
            .collect();
        self.special_group("Trinkets", &tr);
        let dg: Vec<&Special> = specials.iter().copied().filter(|s| s.kind == SpecialKind::DarkGift).collect();
        self.special_group("Dark Gifts", &dg);
    }

    fn special_group(self: &Rc<Self>, title: &str, cards: &[&Special]) {
        if cards.is_empty() {
            return;
        }
        let h = Label::new(Some(&format!("{title}  {}", cards.len())));
        h.add_css_class("bgt-mt-group");
        h.set_xalign(0.0);
        self.list.append(&h);
        for c in cards {
            self.list.append(&self.special_row(c));
        }
    }

    /// A trinket, Dark Gift or Timewarped card.
    fn special_row(self: &Rc<Self>, c: &Special) -> GtkBox {
        let row = GtkBox::new(Orientation::Horizontal, 5);
        row.add_css_class("bgt-mt-row");
        row.set_size_request(-1, ROW_H);
        let badge = match c.kind {
            SpecialKind::LesserTrinket => "L".to_string(),
            SpecialKind::GreaterTrinket => "G".to_string(),
            SpecialKind::DarkGift => "◆".to_string(),
            _ if c.tier > 0 => c.tier.to_string(),
            _ => "·".to_string(),
        };
        let tier = Label::new(Some(&badge));
        tier.add_css_class("bgt-mt-row-tier");
        match c.kind {
            SpecialKind::DarkGift => tier.add_css_class("gift"),
            SpecialKind::LesserTrinket | SpecialKind::GreaterTrinket => tier.add_css_class("trinket"),
            _ => {}
        }
        row.append(&tier);
        // The hourglass marks Timewarped cards, so their names drop the
        // "Timewarped " in front and keep room for the rest.
        let shown = match c.kind {
            SpecialKind::Timewarped => c.name.strip_prefix("Timewarped ").unwrap_or(&c.name),
            _ => &c.name,
        };
        if c.kind == SpecialKind::Timewarped {
            row.append(&hourglass());
        }
        let name = Label::new(Some(shown));
        name.add_css_class("bgt-mt-name");
        name.set_xalign(0.0);
        name.set_hexpand(true);
        name.set_max_width_chars(1);
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        row.append(&name);
        if c.kind == SpecialKind::Timewarped && !c.is_spell {
            let stats = Label::new(Some(&format!("{}/{}", c.attack, c.health)));
            stats.add_css_class("bgt-mt-stats");
            row.append(&stats);
        }
        row.append(&self.art(&c.card_id));
        let kind = match c.kind {
            SpecialKind::LesserTrinket => "lesser trinket".to_string(),
            SpecialKind::GreaterTrinket => "greater trinket".to_string(),
            SpecialKind::DarkGift => "Dark Gift".to_string(),
            SpecialKind::Timewarped if c.is_spell => format!("Timewarped spell, tier {}", c.tier),
            SpecialKind::Timewarped => format!("Timewarped minion, tier {}", c.tier),
            SpecialKind::Anomaly => "anomaly".to_string(),
            SpecialKind::Deity => "deity".to_string(),
        };
        self.hover_text(&row, format!("{} ({kind})\n{}", c.name, c.text));
        let motion = EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        let id = c.card_id.clone();
        let r = row.clone();
        motion.connect_enter(move |_, _, _| {
            if let Some(p) = weak.upgrade() {
                p.show_card(&r, &id, None);
            }
        });
        let weak = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let Some(p) = weak.upgrade()
                && !p.layout_preview.get()
            {
                p.popup.hide_soon();
            }
        });
        row.add_controller(motion);
        row
    }

    /// The search field: click to type (the game gives the keyboard back
    /// on Esc, Enter or clicking elsewhere).
    fn wire_search(self: &Rc<Self>) {
        let click = GestureClick::new();
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, _, _, _| {
            if let Some(p) = weak.upgrade() {
                p.start_typing();
            }
        });
        self.search.add_controller(click);
        let weak = Rc::downgrade(self);
        self.search.connect_changed(move |e| {
            if let Some(p) = weak.upgrade() {
                p.run_search(&e.text());
            }
        });
        let keys = gtk4::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gtk4::gdk::Key::Escape => {
                    p.end_search();
                    glib::Propagation::Stop
                }
                gtk4::gdk::Key::Return | gtk4::gdk::Key::KP_Enter => {
                    crate::ui::layer::release_keyboard();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.search.add_controller(keys);
        let weak = Rc::downgrade(self);
        crate::ui::look::register("search", move || {
            if let Some(p) = weak.upgrade() {
                p.start_typing();
            }
        });
    }

    fn start_typing(self: &Rc<Self>) {
        if self.view.get() != Some(View::Search) {
            self.before_search.set(self.view.get());
            self.view.set(Some(View::Search));
            self.header_key.borrow_mut().clear();
            let live = minion_pool::live();
            self.build_header(&live);
            self.build_list(&live);
            game_anchor::refit(&self.window);
        }
        // After the window is back on screen.
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(60), move || {
            if let Some(p) = weak.upgrade() {
                crate::ui::layer::take_keyboard(&p.window);
                p.search.grab_focus();
                p.search.set_position(-1);
            }
        });
    }

    fn run_search(self: &Rc<Self>, q: &str) {
        if *self.query.borrow() == q {
            return;
        }
        *self.query.borrow_mut() = q.to_string();
        let live = minion_pool::live();
        if self.view.get() != Some(View::Search) {
            self.before_search.set(self.view.get());
            self.view.set(Some(View::Search));
            self.build_header(&live);
            self.build_list(&live);
            game_anchor::refit(&self.window);
            return;
        }
        self.build_header(&live);
        self.fill_list(&live);
        self.scroller.vadjustment().set_value(0.0);
    }

    fn end_search(self: &Rc<Self>) {
        crate::ui::layer::release_keyboard();
        self.query.borrow_mut().clear();
        self.search.set_text("");
        let back = self.before_search.take();
        self.open(back);
    }

    fn comps_list(self: &Rc<Self>, live: &Live) {
        let Ok(vm) = self.comps.read() else { return };
        if !vm.is_loaded() {
            self.note(if vm.has_error() { "Comp guides couldn't be loaded." } else { "Loading comp guides…" });
            return;
        }
        let lobby = live.known_tribes();
        let fits = |tribe: i32| match (lobby, Tribe::from_race_id(tribe)) {
            (Some(l), Some(t)) => t == Tribe::All || l.contains(&t),
            _ => true,
        };
        let mut guides: Vec<_> = vm.guides().iter().collect();
        guides.sort_by_key(|g| (!fits(g.primary_tribe), g.tier, g.tier_rank));
        let mut other_header = false;
        for g in guides {
            let ok = fits(g.primary_tribe);
            if !ok && !other_header {
                self.section("Tribes not in this lobby");
                other_header = true;
            }
            let row = GtkBox::new(Orientation::Horizontal, 6);
            row.add_css_class("bgt-mt-comp");
            if !ok {
                row.add_css_class("dim");
            }
            let tier = Label::new(Some(&g.tier_letter.to_string()));
            tier.add_css_class("bgt-mt-comp-tier");
            tier.add_css_class(g.tier_css_class());
            row.append(&tier);
            let text = GtkBox::new(Orientation::Vertical, 0);
            text.set_hexpand(true);
            text.set_valign(gtk4::Align::Center);
            let name = Label::new(Some(&g.name));
            name.set_xalign(0.0);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            name.add_css_class("bgt-mt-name");
            text.append(&name);
            let tribe = Label::new(Some(&format!("{} · {}", g.tribe, g.difficulty)));
            tribe.add_css_class("bgt-mt-stats");
            tribe.set_xalign(0.0);
            text.append(&tribe);
            row.append(&text);
            if !g.representative_card.is_empty() {
                row.append(&self.art(&g.representative_card));
            }
            let id = g.id;
            let summary = g.summary.clone();
            self.hover_text(&row, format!("{} — {}", g.name, summary));
            let click = GestureClick::new();
            let weak = Rc::downgrade(self);
            click.connect_released(move |_, _, _, _| {
                if let Some(p) = weak.upgrade() {
                    p.open(Some(View::Comp(id)));
                }
            });
            row.add_controller(click);
            self.list.append(&row);
        }
    }

    fn comp_detail(self: &Rc<Self>, id: i32, live: &Live) {
        let Some(pool) = minion_pool::pool() else { return };
        let Ok(vm) = self.comps.read() else { return };
        let Some(g) = vm.guides().iter().find(|g| g.id == id) else {
            self.note("This comp guide is gone.");
            return;
        };
        let back = Label::new(Some("‹ All comps"));
        back.add_css_class("bgt-mt-back");
        back.set_xalign(0.0);
        let click = GestureClick::new();
        let weak = Rc::downgrade(self);
        click.connect_released(move |_, _, _, _| {
            if let Some(p) = weak.upgrade() {
                p.open(Some(View::Comps));
            }
        });
        back.add_controller(click);
        self.list.append(&back);
        let head = GtkBox::new(Orientation::Horizontal, 6);
        head.add_css_class("bgt-mt-comp-head");
        let tier = Label::new(Some(&g.tier_letter.to_string()));
        tier.add_css_class("bgt-mt-comp-tier");
        tier.add_css_class(g.tier_css_class());
        head.append(&tier);
        let titles = GtkBox::new(Orientation::Vertical, 0);
        titles.set_hexpand(true);
        let name = Label::new(Some(&g.name));
        name.add_css_class("bgt-mt-comp-title");
        name.set_xalign(0.0);
        name.set_wrap(true);
        name.set_max_width_chars(1);
        name.set_hexpand(true);
        titles.append(&name);
        let sub = Label::new(Some(&format!("{} · {}", g.tribe, g.difficulty)));
        sub.add_css_class("bgt-mt-stats");
        sub.set_xalign(0.0);
        titles.append(&sub);
        head.append(&titles);
        if !g.representative_card.is_empty() {
            head.append(&self.art(&g.representative_card));
        }
        self.list.append(&head);
        if !g.summary.is_empty() {
            self.note(&g.summary);
        }
        let cards = |ids: &[i32]| -> Vec<&PoolCard> { ids.iter().filter_map(|d| pool.any_by_dbf(*d)).collect() };
        // Pin the comp's core cards (rings in the shop, test feature).
        if crate::ui::user_layout::on(crate::ui::user_layout::opt::HALOS, false) {
            let pin = Label::new(Some("◎ Pin these core cards (replaces your pins)"));
            pin.add_css_class("bgt-mt-back");
            pin.set_xalign(0.0);
            let ids = g.core_cards.clone();
            let click = GestureClick::new();
            let weak = Rc::downgrade(self);
            click.connect_released(move |_, _, _, _| {
                crate::ui::user_layout::set_pinned_cards(&ids);
                if let Some(p) = weak.upgrade() {
                    p.open(Some(View::Comp(id)));
                }
            });
            pin.add_controller(click);
            self.list.append(&pin);
        }
        self.group("Core", None, &cards(&g.core_cards), live);
        self.group("Add-ons", None, &cards(&g.addon_cards), live);
        for (title, text) in [
            ("When to commit", &g.when_to_commit),
            ("How to play", &g.how_to_play),
            ("Enablers", &g.common_enablers),
        ] {
            if !text.trim().is_empty() {
                self.section(title);
                self.note(text.trim());
            }
        }
        self.info.set_text(&format!("{}: {}", g.name, g.difficulty));
    }

    fn section(&self, title: &str) {
        let h = Label::new(Some(title));
        h.add_css_class("bgt-mt-group");
        h.set_xalign(0.0);
        self.list.append(&h);
    }

    fn note(&self, text: &str) {
        let n = Label::new(Some(text));
        n.add_css_class("bgt-mt-note");
        n.set_wrap(true);
        n.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        n.set_max_width_chars(1);
        n.set_hexpand(true);
        n.set_xalign(0.0);
        self.list.append(&n);
    }

    fn group(self: &Rc<Self>, title: &str, tribe: Option<Tribe>, cards: &[&PoolCard], live: &Live) {
        if cards.is_empty() {
            return;
        }
        let h = Label::new(Some(&format!("{title}  {}", cards.len())));
        h.add_css_class("bgt-mt-group");
        if let Some(t) = tribe {
            h.add_css_class(t.css());
        }
        h.set_xalign(0.0);
        // Right-click a tribe heading: pin / unpin the whole tribe.
        if let Some(t) = tribe {
            if crate::ui::user_layout::pinned_tribes().iter().any(|n| n == t.name()) {
                h.add_css_class("pinned");
            }
            let click = GestureClick::new();
            click.set_button(3);
            let hh = h.clone();
            let weak_pins = Rc::downgrade(self);
            click.connect_released(move |_, _, _, _| {
                use crate::ui::user_layout as ul;
                if !ul::on(ul::opt::HALOS, false) {
                    return;
                }
                ul::toggle_pin_tribe(t.name());
                if ul::pinned_tribes().iter().any(|n| n == t.name()) {
                    hh.add_css_class("pinned");
                } else {
                    hh.remove_css_class("pinned");
                }
                if let Some(p) = weak_pins.upgrade() {
                    p.build_header(&minion_pool::live());
                }
            });
            h.add_controller(click);
        }
        self.list.append(&h);
        for c in cards {
            self.list.append(&self.row(c, live));
        }
    }

    fn row(self: &Rc<Self>, c: &PoolCard, live: &Live) -> GtkBox {
        let row = GtkBox::new(Orientation::Horizontal, 5);
        row.add_css_class("bgt-mt-row");
        row.set_size_request(-1, ROW_H);
        let in_shop = live.shop.contains(&c.dbf_id);
        if in_shop {
            row.add_css_class("shop");
        }
        // Right-click: pin / unpin (rings around it in the shop, when the
        // test feature is on).
        if crate::ui::user_layout::pinned_cards().contains(&c.dbf_id) {
            row.add_css_class("pinned");
        }
        {
            let click = GestureClick::new();
            click.set_button(3);
            let dbf = c.dbf_id;
            let r = row.clone();
            let weak_pins = Rc::downgrade(self);
            click.connect_released(move |_, _, _, _| {
                use crate::ui::user_layout as ul;
                if !ul::on(ul::opt::HALOS, false) {
                    return;
                }
                ul::toggle_pin_card(dbf);
                if ul::pinned_cards().contains(&dbf) {
                    r.add_css_class("pinned");
                } else {
                    r.remove_css_class("pinned");
                }
                if let Some(p) = weak_pins.upgrade() {
                    p.build_header(&minion_pool::live());
                }
            });
            row.add_controller(click);
        }
        let tier = Label::new(Some(&c.tier.to_string()));
        tier.add_css_class("bgt-mt-row-tier");
        row.append(&tier);
        let name = Label::new(Some(&c.name));
        name.add_css_class("bgt-mt-name");
        name.set_xalign(0.0);
        name.set_hexpand(true);
        // Long names shorten instead of widening the list past its setting.
        name.set_max_width_chars(1);
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        row.append(&name);
        if !c.is_spell {
            let stats = Label::new(Some(&format!("{}/{}", c.attack, c.health)));
            stats.add_css_class("bgt-mt-stats");
            row.append(&stats);
        }
        row.append(&self.art(&c.card_id));

        let tribes: Vec<&str> = c.tribes.iter().map(|t| t.name()).collect();
        let kind = if c.is_spell {
            "Tavern spell".to_string()
        } else if tribes.is_empty() {
            "Neutral".to_string()
        } else {
            tribes.join(" / ")
        };
        let shop = if in_shop { "  · in the tavern now" } else { "" };
        let stats = if c.is_spell { String::new() } else { format!(" {}/{}", c.attack, c.health) };
        self.hover_text(
            &row,
            format!("{} (tier {}, {}{}){}\n{}", c.name, c.tier, kind, stats, shop, c.text),
        );
        self.hover_card(&row, c);
        row
    }

    /// Shows the full card (and its golden version) beside the panel.
    fn hover_card(self: &Rc<Self>, row: &GtkBox, c: &PoolCard) {
        let motion = EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        let id = c.card_id.clone();
        let golden = c.golden_id.clone();
        let r = row.clone();
        motion.connect_enter(move |_, _, _| {
            if let Some(p) = weak.upgrade() {
                p.show_card(&r, &id, golden.as_deref());
            }
        });
        let weak = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let Some(p) = weak.upgrade() {
                if !p.layout_preview.get() {
                    p.popup.hide_soon();
                }
            }
        });
        row.add_controller(motion);
    }

    fn show_card(&self, row: &GtkBox, id: &str, golden: Option<&str>) {
        if crate::ui::layer::edit_mode() {
            return;
        }
        let row_y = row
            .compute_point(&self.window, &gtk4::graphene::Point::new(0.0, 0.0))
            .map(|p| p.y() as f64)
            .unwrap_or(0.0);
        self.show_card_at(row_y, id, golden);
    }

    /// Layout mode: show a sample card so the card preview can be moved
    /// and resized like the other panels; put it away afterwards.
    fn sync_layout_preview(&self) {
        // Wait until the list has its size (the preview goes beside it).
        let editing = crate::ui::layer::edit_mode() && self.window.is_visible() && self.window.width() > 1;
        if editing == self.layout_preview.get() {
            return;
        }
        self.layout_preview.set(editing);
        if !editing {
            self.popup.hide();
            return;
        }
        let sample = minion_pool::pool().and_then(|p| p.cards.iter().find(|c| !c.is_spell && c.golden_id.is_some()));
        if let Some(c) = sample {
            self.show_card_at(0.0, &c.card_id, c.golden_id.as_deref());
        }
    }

    fn show_card_at(&self, row_y: f64, id: &str, golden: Option<&str>) {
        let pop = &self.popup;
        pop.generation.set(pop.generation.get() + 1);
        if *pop.current.borrow() != id {
            *pop.current.borrow_mut() = id.to_string();
            pop.load(&pop.normal, id.to_string());
            match golden {
                Some(g) => {
                    pop.golden.set_visible(true);
                    pop.load(&pop.golden, format!("{g}_golden"));
                }
                None => pop.golden.set_visible(false),
            }
        }
        let Some(game) = GAME_GEOMETRY.lock().ok().and_then(|g| *g) else { return };
        // Work in 1080p units, like the panel anchors.
        let scale = crate::ui::layer::ui_scale().max(1) as f64;
        let k = scale * 1080.0 / game.height.max(1) as f64;
        let (ox, oy) = crate::ui::user_layout::offset("battlegrounds-tracker-minions");
        let GameAnchor::TopRight { right: base_r, y: base_y } = ANCHOR else { return };
        let panel_right = base_r - ox;
        let panel_w = self.window.width() as f64 * k;
        let cards = if golden.is_some() { 2.0 } else { 1.0 };
        let pop_w = (CARD_W as f64 * cards + 12.0) * k;
        let pop_h = (CARD_H as f64 + 8.0) * k;
        let game_w = game.width as f64 * 1080.0 / game.height.max(1) as f64;
        let mut right = panel_right + panel_w + 6.0;
        if right + pop_w > game_w {
            // No room on the left: go right of the panel.
            right = (panel_right - pop_w - 6.0).max(0.0);
        }
        let y = (base_y + oy + row_y * k - pop_h / 3.0).clamp(0.0, (1080.0 - pop_h).max(0.0));
        game_anchor::place(&pop.window, &game, GameAnchor::TopRight { right, y });
        if !pop.window.is_visible() {
            game_anchor::refit(&pop.window);
        }
    }

    fn hover_text(self: &Rc<Self>, w: &GtkBox, text: String) {
        let motion = EventControllerMotion::new();
        let info = self.info.clone();
        motion.connect_enter(move |_, _, _| info.set_text(&text));
        w.add_controller(motion);
    }

    /// A strip of card art that fades into the row on the left.
    fn art(&self, card_id: &str) -> DrawingArea {
        let area = DrawingArea::new();
        area.set_content_width(art_width());
        area.set_content_height(ROW_H - 4);
        let pix: Rc<RefCell<Option<gdk_pixbuf::Pixbuf>>> = Rc::new(RefCell::new(None));
        {
            let pix = Rc::clone(&pix);
            area.set_draw_func(move |_, cr, w, h| {
                let Some(p) = pix.borrow().clone() else { return };
                // Tiles have a blank block on the left (where deck
                // trackers print the cost); use only the art after it.
                let skip = (p.width() as f64 * 0.35).round();
                let (pw, ph) = (p.width() as f64 - skip, p.height() as f64);
                let k = (w as f64 / pw).max(h as f64 / ph);
                cr.save().ok();
                cr.rectangle(0.0, 0.0, w as f64, h as f64);
                cr.clip();
                cr.scale(k, k);
                let x = w as f64 / k - pw - skip;
                let y = (h as f64 / k - ph) / 2.0;
                cr.set_source_pixbuf(&p, x, y);
                cr.paint().ok();
                cr.restore().ok();
                let g = gtk4::cairo::LinearGradient::new(0.0, 0.0, w as f64 * 0.45, 0.0);
                let (br, bg, bb) = if crate::ui::look::obsidian() { crate::ui::look::BG } else { (0.11, 0.09, 0.15) };
                g.add_color_stop_rgba(0.0, br, bg, bb, 1.0);
                g.add_color_stop_rgba(1.0, br, bg, bb, 0.0);
                cr.set_source(&g).ok();
                cr.rectangle(0.0, 0.0, w as f64, h as f64);
                cr.fill().ok();
            });
        }
        let card_art = Arc::clone(&self.card_art);
        let id = card_id.to_string();
        let weak = area.downgrade();
        glib::spawn_future_local(async move {
            if let Ok(path) = card_art.get(&id).await {
                if let Ok(p) = gdk_pixbuf::Pixbuf::from_file(&path) {
                    *pix.borrow_mut() = Some(p);
                    if let Some(a) = weak.upgrade() {
                        a.queue_draw();
                    }
                }
            }
        });
        area
    }
}

/// A search result.
enum Hit {
    Card(&'static PoolCard),
    Special(&'static Special),
}

impl Hit {
    fn tier(&self) -> i32 {
        match self {
            Hit::Card(c) => c.tier,
            Hit::Special(s) => s.tier,
        }
    }
}

/// Lower case without accents ("Spött" -> "spott").
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ý' | 'ÿ' | 'Ý' => 'y',
            'ñ' | 'Ñ' | 'ň' | 'Ň' => 'n',
            'č' | 'Č' | 'ç' | 'Ç' => 'c',
            'š' | 'Š' => 's',
            'ž' | 'Ž' => 'z',
            'ř' | 'Ř' => 'r',
            'ť' | 'Ť' => 't',
            'ď' | 'Ď' => 'd',
            'ľ' | 'Ľ' | 'ĺ' | 'Ĺ' => 'l',
            '’' | '\'' => '\'',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

/// A keyword typed in full ("taunt", "divine shield").
fn keyword_named(q: &str) -> Option<Keyword> {
    let q = fold(q.trim());
    Keyword::ALL.iter().copied().find(|k| fold(k.name()) == q || fold(k.short()) == q)
}

/// A Timewarped card fits the lobby (no tribe, a lobby tribe, or the
/// lobby isn't known yet).
fn special_in_lobby(c: &Special, lobby: Option<&[Tribe]>) -> bool {
    match lobby {
        Some(l) if !c.tribes.is_empty() => c.tribes.iter().any(|t| *t == Tribe::All || l.contains(t)),
        _ => true,
    }
}

/// Everything matching every word of `q`: minions in the lobby, tavern
/// spells, Timewarped cards, trinkets and Dark Gifts. `t4` / `tier 4`
/// limit the tier.
fn search_hits(q: &str, live: &Live) -> Vec<Hit> {
    let Some(pool) = minion_pool::pool() else { return Vec::new() };
    let mut words: Vec<String> = fold(q).split_whitespace().map(str::to_string).collect();
    let mut tier: Option<i32> = None;
    let mut i = 0;
    while i < words.len() {
        let w = words[i].clone();
        let t = w.strip_prefix("tier").or_else(|| w.strip_prefix('t')).and_then(|n| n.parse::<i32>().ok());
        if let Some(t) = t.filter(|t| (1..=7).contains(t)) {
            tier = Some(t);
            words.remove(i);
        } else if w == "tier" && words.get(i + 1).and_then(|n| n.parse::<i32>().ok()).is_some() {
            tier = words[i + 1].parse().ok();
            words.drain(i..=i + 1);
        } else {
            i += 1;
        }
    }
    if words.is_empty() && tier.is_none() {
        return Vec::new();
    }
    let lobby = live.known_tribes();
    let max_tier = shown_max_tier(live);
    let fits = |hay: String, t: i32| -> bool { tier.is_none_or(|x| x == t) && words.iter().all(|w| hay.contains(w.as_str())) };
    let mut out = Vec::new();
    for c in &pool.cards {
        if c.tier > max_tier || !c.in_mode(live.duos) || (!c.is_spell && !c.in_lobby(lobby)) {
            continue;
        }
        let kws: Vec<&str> = c.keywords.iter().map(|k| k.name()).collect();
        let tribes: Vec<&str> = c.tribes.iter().map(|t| t.name()).collect();
        let hay = fold(&format!(
            "{} {} {} {} {}",
            c.name,
            c.text,
            tribes.join(" "),
            kws.join(" "),
            if c.is_spell { "spell tavern spell" } else { "minion" }
        ));
        if fits(hay, c.tier) {
            out.push(Hit::Card(c));
        }
    }
    for s in &pool.specials {
        let kind = match s.kind {
            SpecialKind::Timewarped => "timewarped",
            SpecialKind::LesserTrinket => "trinket lesser",
            SpecialKind::GreaterTrinket => "trinket greater",
            SpecialKind::DarkGift => "dark gift",
            SpecialKind::Anomaly | SpecialKind::Deity => continue,
        };
        if s.kind == SpecialKind::Timewarped && !special_in_lobby(s, lobby) {
            continue;
        }
        let tribes: Vec<&str> = s.tribes.iter().map(|t| t.name()).collect();
        let hay = fold(&format!("{} {} {} {}", s.name, s.text, tribes.join(" "), kind));
        if fits(hay, s.tier) {
            out.push(Hit::Special(s));
        }
    }
    out.truncate(120);
    out
}

/// A small hourglass (Timewarped).
fn hourglass() -> DrawingArea {
    let a = DrawingArea::new();
    a.set_content_width(10);
    a.set_content_height(14);
    a.set_valign(gtk4::Align::Center);
    a.set_tooltip_text(Some("Timewarped"));
    a.set_draw_func(|_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        cr.set_source_rgb(0.48, 0.83, 0.91);
        cr.set_line_width(1.4);
        cr.move_to(1.0, 1.0);
        cr.line_to(w - 1.0, 1.0);
        cr.line_to(1.0, h - 1.0);
        cr.line_to(w - 1.0, h - 1.0);
        cr.close_path();
        let _ = cr.stroke();
    });
    a
}

/// A view another panel asked for ("comps", "tier3", ...), opened on the
/// next tick.
static REQUEST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Opens a view of the minion list (e.g. "comps" from the CG button), or
/// closes it when that view is already open.
pub fn request_view(spec: &str) {
    if let Ok(mut r) = REQUEST.lock() {
        *r = Some(spec.to_string());
    }
}

/// `BGT_MINIONS=0` turns the panel off.
fn forced_off() -> bool {
    std::env::var("BGT_MINIONS").is_ok_and(|v| v == "0") || crate::ui::user_layout::minions_hidden()
}


/// Tiers the list offers: always up to the highest tier in the card pool
/// (7), even when this game's tavern stops at 6, since cards, heroes and
/// anomalies bring tier 7 minions into many games.
fn shown_max_tier(live: &Live) -> i32 {
    let pool_max = minion_pool::pool().map_or(7, |p| p.max_tier());
    live.max_tier.max(pool_max).max(6)
}

/// A tier, tribe or keyword pinned for the shop rings.
fn is_pinned(v: View) -> bool {
    use crate::ui::user_layout as ul;
    match v {
        View::Tier(t) => ul::pinned_tiers().contains(&t),
        View::Tribe(t) => ul::pinned_tribes().iter().any(|name| name == t.name()),
        View::Keyword(k) => ul::pinned_keywords().iter().any(|name| name == k.name()),
        _ => false,
    }
}

fn clear(b: &GtkBox) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

const CSS: &str = r"
window.bgt-mt-window { background-color: rgb(28, 23, 38); }
window.bgt-mt-card-window { background-color: rgb(20, 16, 28); }
.bgt-mt-card { padding: 4px; background-color: rgb(20, 16, 28); border: 2px solid #8a6d3b; }
.bgt-mt { background-color: rgb(28, 23, 38); border: 2px solid #8a6d3b; }
.bgt-mt-header { padding: 5px 6px; background-color: rgb(20, 16, 28); }
.bgt-mt-title { font-size: 8pt; color: #8f86a0; min-width: 34px; }
.bgt-mt-btn { font-size: 9pt; font-weight: bold; color: #c9c0d8; background-color: rgb(48, 40, 64);
              padding: 1px 5px; min-width: 14px; }
.bgt-mt-btn:hover { background-color: rgb(72, 60, 96); color: #ffffff; }
.bgt-mt-btn.active { background-color: #8a6d3b; color: #ffffff; }
.bgt-mt-btn.pinned { box-shadow: inset 0 0 0 1px #ffd54a; }
.bgt-mt-tier.current { color: #ffd978; border-bottom: 2px solid #ffd978; }
.bgt-mt-kw { padding: 1px 3px; font-size: 8pt; }
.bgt-mt-unknown { font-size: 9pt; color: #6f6680; padding: 1px 4px; }
.bgt-mt-clear-pins { color: #ffd978; }
.bgt-mt-scroll { border-top: 1px solid #4a3d5e; background-color: rgb(28, 23, 38); }
.bgt-mt-scroll scrollbar { background-color: rgb(20, 16, 28); border: none; }
.bgt-mt-scroll scrollbar slider { background-color: #6b5a86; min-width: 5px; border-radius: 0; border: none; }
.bgt-mt-scroll scrollbar slider:hover { background-color: #8a6d3b; }
.bgt-mt-group { font-size: 9pt; font-weight: bold; color: #ffd978; padding: 4px 6px 2px 6px;
                background-color: rgb(36, 29, 50); }
.bgt-mt-row { padding: 0 0 0 6px; border-bottom: 1px solid rgb(40, 33, 54); }
.bgt-mt-row:hover { background-color: rgb(46, 38, 62); }
.bgt-mt-row.shop { background-color: rgb(58, 48, 22); }
.bgt-mt-row.shop .bgt-mt-name { color: #ffe08a; }
.bgt-mt-row.pinned { border-left: 3px solid #ffd54a; box-shadow: inset 0 0 0 1px #ffd54a; }
.bgt-mt-group.pinned { border-left: 3px solid #ffd54a; }
.bgt-mt-row-tier { font-size: 8pt; font-weight: bold; color: #1c1626; background-color: #c9a75a;
                   min-width: 12px; padding: 0 2px; }
.bgt-mt-name { font-size: 9pt; color: #e8e2f2; }
.bgt-mt-stats { font-size: 8pt; color: #a99fbb; }
.bgt-mt-note { font-size: 8pt; color: #b8aecb; padding: 3px 8px; }
.bgt-mt-info { font-size: 8pt; color: #d8d0e6; padding: 5px 8px; min-height: 44px;
               background-color: rgb(20, 16, 28); border-top: 1px solid #4a3d5e; }
.bgt-mt-comp { padding: 0 0 0 6px; min-height: 34px; border-bottom: 1px solid rgb(40, 33, 54); }
.bgt-mt-comp:hover { background-color: rgb(46, 38, 62); }
.bgt-mt-comp.dim .bgt-mt-name { color: #7d7490; }
.bgt-mt-comp-tier { font-weight: bold; font-size: 9pt; min-width: 16px; color: #1c1626; background-color: #9a93a6; }
.bgt-mt-comp-tier.tier-s { background-color: #ff7f50; }
.bgt-mt-comp-tier.tier-a { background-color: #ffb347; }
.bgt-mt-comp-tier.tier-b { background-color: #ffd978; }
.bgt-mt-comp-tier.tier-c { background-color: #b5d99c; }
.bgt-mt-comp-head { padding: 4px 6px; background-color: rgb(36, 29, 50); }
.bgt-mt-comp-title { font-size: 10pt; font-weight: bold; color: #f2ead8; }
.bgt-mt-back { font-size: 9pt; font-weight: bold; color: #ffd978; padding: 4px 6px; }
.bgt-mt-back:hover { color: #ffffff; }
.bgt-mt-tribe.beast, .bgt-mt-group.beast { color: #9fd67a; }
.bgt-mt-tribe.demon, .bgt-mt-group.demon { color: #c98bff; }
.bgt-mt-tribe.dragon, .bgt-mt-group.dragon { color: #ff9b6a; }
.bgt-mt-tribe.elemental, .bgt-mt-group.elemental { color: #ffb2e0; }
.bgt-mt-tribe.mech, .bgt-mt-group.mech { color: #9cc7ff; }
.bgt-mt-tribe.murloc, .bgt-mt-group.murloc { color: #6fe0d0; }
.bgt-mt-tribe.naga, .bgt-mt-group.naga { color: #7fb0ff; }
.bgt-mt-tribe.pirate, .bgt-mt-group.pirate { color: #ffd36a; }
.bgt-mt-tribe.quilboar, .bgt-mt-group.quilboar { color: #ff8fa0; }
.bgt-mt-tribe.undead, .bgt-mt-group.undead { color: #c7d0d8; }
.bgt-mt-tribe.aberration, .bgt-mt-group.aberration { color: #b9e86a; }
.bgt-mt-tribe.active { color: #ffffff; }
.bgt-mt-tier.has-match { box-shadow: inset 0 -2px 0 0 #5bd68a; }
.bgt-mt-btn.match { box-shadow: inset 0 0 0 1px #5bd68a; color: #ffffff; }
.bgt-mt-row-tier.gift { background-color: #b784f2; }
.bgt-mt-row-tier.trinket { background-color: #8fa6c9; }
entry.bgt-mt-search { background-color: rgb(20, 16, 28); color: #e8e2f2; border: 1px solid #4a3d5e; min-height: 22px; padding: 0 6px; }
";
