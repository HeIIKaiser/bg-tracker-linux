//! The settings window (⚙ on the control bar), laid out like the
//! hsbg.cards toolkit's: pages on the left, settings on the right.
//!
//! A normal window, not an overlay: it can be moved, takes the keyboard and
//! stays above the game while open. Every change applies right away and is
//! saved in `layout.json`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, CssProvider, DrawingArea, Label, Orientation, ScrolledWindow, Stack, ToggleButton, Window};

use crate::services::session::{ALL_COUNTERS, CounterKind};
use crate::ui::user_layout::{self as ul, TribeIcons, opt};

thread_local! {
    static OPEN: RefCell<Option<Window>> = const { RefCell::new(None) };
    /// Page being built, and every row with its page and words (search).
    static BUILDING: RefCell<&'static str> = const { RefCell::new("") };
    static ROWS: RefCell<Vec<(&'static str, gtk4::Widget, String)>> = const { RefCell::new(Vec::new()) };
}

fn note_row(w: &impl IsA<gtk4::Widget>, words: &str) {
    let page = BUILDING.with(|b| *b.borrow());
    ROWS.with(|r| r.borrow_mut().push((page, w.clone().upcast(), words.to_lowercase())));
}

/// Opens the settings window (or brings it to the front).
pub fn open() {
    let existing = OPEN.with(|o| o.borrow().clone());
    if let Some(w) = existing {
        w.present();
        return;
    }
    let w = build();
    OPEN.with(|o| *o.borrow_mut() = Some(w.clone()));
    w.connect_close_request(|_| {
        OPEN.with(|o| *o.borrow_mut() = None);
        glib::Propagation::Proceed
    });
    w.present();
    // Stay above the game while open.
    let w2 = w.clone();
    glib::timeout_add_local_once(Duration::from_millis(150), move || crate::ui::layer::keep_above(&w2));
}

const CSS: &str = r#"
window.bgt-settings { background-color: #141821; color: #e6e6ea; }
.bgt-settings .sidebar { background-color: #11141c; border-right: 1px solid #2c3446; padding: 14px 12px; }
.bgt-settings button { background-image: none; text-shadow: none; -gtk-icon-shadow: none; }
.bgt-settings .nav { background: none; border: 1px solid transparent; border-radius: 9px; padding: 9px 12px; color: #e6e6ea; box-shadow: none; }
.bgt-settings .nav:hover { background-color: #1b2030; }
.bgt-settings .nav.selected { background-color: #1b2030; border-color: #e0b44c; font-weight: bold; }
.bgt-settings .dot { min-width: 10px; min-height: 10px; border-radius: 5px; background-color: #5b6070; }
.bgt-settings .dot.on { background-color: #4cc764; }
.bgt-settings .page { padding: 22px 26px 30px 26px; }
.bgt-settings .page-title { font-size: 19pt; font-weight: bold; }
.bgt-settings .section { font-size: 9pt; font-weight: bold; color: #8a93a6; margin-top: 18px; margin-bottom: 2px; }
.bgt-settings .row { padding: 7px 0; }
.bgt-settings .row-title { font-size: 11.5pt; }
.bgt-settings .row-desc { font-size: 9pt; color: #8a93a6; }
.bgt-settings .card { background-color: #1b2030; border: 1px solid #2c3446; border-radius: 12px; padding: 10px 14px; margin-top: 8px; }
.bgt-settings .seg { background-color: #1b2030; border: 1px solid #2c3446; border-radius: 9px; padding: 3px; }
.bgt-settings .seg button { background: none; background-image: none; border: 1px solid transparent; border-radius: 7px; padding: 4px 12px; color: #8a93a6; box-shadow: none; min-height: 0; }
.bgt-settings .seg button:checked { background-color: #45391a; border-color: #e0b44c; color: #ffd978; font-weight: bold; }
.bgt-settings .action { background-color: #1b2030; border: 1px solid #e0b44c; border-radius: 9px; color: #ffd978; padding: 6px 14px; box-shadow: none; }
.bgt-settings .action:hover { background-color: #2a2616; }
.bgt-settings .action:disabled { border-color: #2c3446; color: #5b6070; }
.bgt-settings .support { background-color: #2a2414; border: 1px solid #e0b44c; border-radius: 10px; color: #ffd978; padding: 10px; font-weight: bold; box-shadow: none; }
.bgt-settings .version { color: #8a93a6; }
.bgt-settings .search { margin-bottom: 8px; }
.bgt-settings entry { background-color: #1b2030; color: #e6e6ea; border: 1px solid #2c3446; border-radius: 9px; }
"#;

// --- Small building blocks ---------------------------------------------------

/// A row of linked buttons, one selected.
fn seg(options: &[&str], current: usize, on_pick: impl Fn(usize) + 'static) -> GtkBox {
    let b = GtkBox::new(Orientation::Horizontal, 2);
    b.add_css_class("seg");
    b.set_valign(gtk4::Align::Center);
    let on_pick = Rc::new(on_pick);
    let mut first: Option<ToggleButton> = None;
    for (i, o) in options.iter().enumerate() {
        let t = ToggleButton::with_label(o);
        if let Some(f) = &first {
            t.set_group(Some(f));
        } else {
            first = Some(t.clone());
        }
        t.set_active(i == current);
        let f = Rc::clone(&on_pick);
        t.connect_toggled(move |t| {
            if t.is_active() {
                f(i);
            }
        });
        b.append(&t);
    }
    b
}

fn onoff(current: bool, on_change: impl Fn(bool) + 'static) -> GtkBox {
    seg(&["Off", "On"], usize::from(current), move |i| on_change(i == 1))
}

/// Title (and description) on the left, a control on the right.
fn row(title: &str, desc: Option<&str>, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let r = GtkBox::new(Orientation::Horizontal, 16);
    r.add_css_class("row");
    let text = GtkBox::new(Orientation::Vertical, 2);
    text.set_hexpand(true);
    text.set_valign(gtk4::Align::Center);
    let t = Label::new(Some(title));
    t.add_css_class("row-title");
    t.set_xalign(0.0);
    t.set_wrap(true);
    text.append(&t);
    if let Some(d) = desc {
        let d = Label::new(Some(d));
        d.add_css_class("row-desc");
        d.set_xalign(0.0);
        d.set_wrap(true);
        text.append(&d);
    }
    r.append(&text);
    r.append(control);
    note_row(&r, &format!("{title} {}", desc.unwrap_or("")));
    r
}

fn section(page: &GtkBox, title: &str) {
    let l = Label::new(Some(&title.to_uppercase()));
    l.add_css_class("section");
    l.set_xalign(0.0);
    page.append(&l);
}

/// A page with a title and, optionally, an on/off for the whole feature.
fn page(title: &'static str, master: Option<GtkBox>) -> GtkBox {
    BUILDING.with(|b| *b.borrow_mut() = title);
    let p = GtkBox::new(Orientation::Vertical, 2);
    p.add_css_class("page");
    let head = GtkBox::new(Orientation::Horizontal, 12);
    let t = Label::new(Some(title));
    t.add_css_class("page-title");
    t.set_xalign(0.0);
    t.set_hexpand(true);
    head.append(&t);
    if let Some(m) = master {
        head.append(&m);
    }
    p.append(&head);
    p
}

fn action(label: &str, f: impl Fn() + 'static) -> Button {
    let b = Button::with_label(label);
    b.add_css_class("action");
    b.set_valign(gtk4::Align::Center);
    b.connect_clicked(move |_| f());
    b
}

pub fn open_url(url: &str) {
    gtk4::UriLauncher::new(url).launch(None::<&Window>, None::<&gtk4::gio::Cancellable>, |_| {});
}

/// What each counter is for.
fn counter_desc(name: &str) -> &'static str {
    match name {
        "Blood Gem" => "What one Blood Gem gives now.",
        "Tavern spells" => "Extra stats your Tavern spells give.",
        "Elementals" => "Extra stats Elementals in the Tavern get.",
        "Pirates" => "Extra stats for your Pirates (Pirate buffs this game).",
        "Undead attack" => "Extra Attack your Undead have this game.",
        "Beasts" => "Extra stats your Beasts have this game.",
        "Deity" => "Bonus stats above your Deity's base 1/1.",
        "Volumizer" => "Volumizer's buff so far.",
        "Gold next turn" => "Extra gold you get at the start of next turn.",
        "Free refreshes" => "Free Refreshes you have left.",
        "Ancestral Automaton" => "Bonus stats for a new regular Ancestral Automaton from Automatons already summoned.",
        "Fodders next refresh" => "Fodders added to each of the next three Refreshes, in order.",
        "Gold spent this turn" => "For Lovesick Balladist's buff.",
        "Gold spent this game" => "For Thorim and the 45-gold Timewarp hero.",
        "Elementals played" => "Elementals you played this game.",
        "Beasts summoned" => "Beasts summoned this game.",
        "Pirates summoned" => "Pirates summoned this game.",
        "Magnetized" => "Times you Magnetized this game.",
        "Battlecries" => "Battlecries triggered this game.",
        "Deathrattles" => "Deathrattles triggered this game.",
        "Spells cast" => "Spells you cast this game.",
        _ => "",
    }
}

// --- Pages -------------------------------------------------------------------

fn look_page() -> GtkBox {
    use crate::ui::look::{self, key};
    let p = page("Look & layout", None);
    let desc = Label::new(Some("Every change shows in the game right away."));
    desc.add_css_class("row-desc");
    desc.set_xalign(0.0);
    p.append(&desc);
    section(&p, "Overlay design");
    p.append(&row(
        "Look",
        Some("Obsidian: the new dark, rounded design. Classic: the look so far."),
        &seg(&["Classic", "Obsidian"], usize::from(look::obsidian()), |i| look::set_look(i == 1)),
    ));
    let accents = ["gold", "blue", "purple", "green"];
    let now = accents.iter().position(|a| *a == ul::choice(key::ACCENT, "gold")).unwrap_or(0);
    p.append(&row(
        "Accent colour",
        Some("New look only."),
        &seg(&["Gold", "Blue", "Purple", "Green"], now, move |i| {
            ul::set_choice(key::ACCENT, accents[i]);
            look::apply();
        }),
    ));
    p.append(&row(
        "Panels",
        Some("New look only. Snapped: turn, menu, lobby tribes, deity, anomaly and session in one column left of the leaderboard. Loose: separate panels as before."),
        &seg(&["Snapped column", "Loose"], usize::from(ul::choice(key::PANELS, "column") == "loose"), |i| {
            ul::set_choice(key::PANELS, ["column", "loose"][i]);
            look::apply();
        }),
    ));
    section(&p, "Top-right buttons");
    p.append(&row(
        "Order and which show",
        Some("New look. ‹ › move a button left or right; the menu ☰ always shows, and a button switched off moves into it."),
        &GtkBox::new(Orientation::Horizontal, 0),
    ));
    let corner = GtkBox::new(Orientation::Vertical, 4);
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    {
        let corner = corner.clone();
        let fill2 = Rc::clone(&fill);
        *fill.borrow_mut() = Some(Rc::new(move || {
            while let Some(c) = corner.first_child() {
                corner.remove(&c);
            }
            let order = crate::ui::look::corner_order();
            for (i, id) in order.iter().copied().enumerate() {
                let name = crate::ui::look::CORNER_BUTTONS.iter().find(|(b, _)| *b == id).map_or(id, |(_, n)| *n);
                let line = GtkBox::new(Orientation::Horizontal, 8);
                line.add_css_class("card");
                let l = Label::new(Some(&format!("{}. {name}", i + 1)));
                l.add_css_class("row-title");
                l.set_xalign(0.0);
                l.set_hexpand(true);
                line.append(&l);
                for (text, by) in [("‹", -1), ("›", 1)] {
                    let f = Rc::clone(&fill2);
                    let b = action(text, move || {
                        crate::ui::look::move_corner(id, by);
                        if let Some(f) = f.borrow().clone() {
                            f();
                        }
                    });
                    b.set_sensitive(if by < 0 { i > 0 } else { i + 1 < order.len() });
                    line.append(&b);
                }
                if id != "menu" {
                    line.append(&onoff(crate::ui::look::corner_shown(id), move |on| crate::ui::look::set_corner_shown(id, on)));
                }
                corner.append(&line);
            }
        }));
    }
    if let Some(f) = fill.borrow().clone() {
        f();
    }
    p.append(&corner);
    section(&p, "Tribes");
    let style_now = match ul::tribe_icons() {
        TribeIcons::Letters => 0,
        TribeIcons::Symbols => 1,
        _ => 2,
    };
    p.append(&row(
        "Tribes",
        Some("Text (short names), icons, or the in-game images. In the column and by the portraits. The minion list's buttons have their own settings on the Minion list page."),
        &seg(&["Text", "Icons", "In-game images"], style_now, |i| {
            ul::set_tribe_icons([TribeIcons::Letters, TribeIcons::Symbols, TribeIcons::Art][i]);
        }),
    ));
    section(&p, "In the column");
    p.append(&row(
        "Lobby tribes",
        Some("The tribes in this game, and on a second row the ones that aren't."),
        &seg(&["In and out", "In only"], usize::from(ul::choice(key::TRIBE_ROWS, "split") == "in"), |i| {
            ul::set_choice(key::TRIBE_ROWS, ["split", "in"][i])
        }),
    ));
    p.append(&row(
        "Deity",
        Some("Your deity (C'Thun, N'Zoth or Y'Shaarj) and what it does, in Aberration lobbies."),
        &onoff(ul::on(key::DEITY, true), |on| ul::set_on(key::DEITY, on)),
    ));
    p.append(&row(
        "Anomaly",
        Some("The lobby's anomaly and its text, when there is one."),
        &onoff(ul::on(key::ANOMALY, true), |on| ul::set_on(key::ANOMALY, on)),
    ));
    p.append(&row(
        "Rating graph",
        Some("Your MMR over this session's games."),
        &onoff(ul::on(key::MMR_GRAPH, true), |on| ul::set_on(key::MMR_GRAPH, on)),
    ));
    section(&p, "Presets");
    let presets_box = GtkBox::new(Orientation::Vertical, 6);
    let status = Label::new(None);
    status.add_css_class("row-desc");
    status.set_xalign(0.0);
    status.set_wrap(true);
    let name = gtk4::Entry::new();
    name.set_placeholder_text(Some("Preset name"));
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    {
        let presets_box = presets_box.clone();
        let status = status.clone();
        let fill2 = Rc::clone(&fill);
        *fill.borrow_mut() = Some(Rc::new(move || {
            while let Some(c) = presets_box.first_child() {
                presets_box.remove(&c);
            }
            for n in ul::presets() {
                let line = GtkBox::new(Orientation::Horizontal, 8);
                let l = Label::new(Some(&n));
                l.set_xalign(0.0);
                l.set_hexpand(true);
                l.add_css_class("row-title");
                line.append(&l);
                let n2 = n.clone();
                let st = status.clone();
                line.append(&action("Use", move || {
                    match ul::load_preset(&n2) {
                        Ok(()) => {
                            crate::ui::look::apply();
                            st.set_text(&format!("“{n2}” is on. Reopen this window to see its settings here."));
                        }
                        Err(e) => st.set_text(&e),
                    }
                }));
                let n3 = n.clone();
                let f = Rc::clone(&fill2);
                line.append(&action("Delete", move || {
                    ul::delete_preset(&n3);
                    if let Some(f) = f.borrow().clone() {
                        f();
                    }
                }));
                presets_box.append(&line);
            }
        }));
    }
    if let Some(f) = fill.borrow().clone() {
        f();
    }
    let save_row = GtkBox::new(Orientation::Horizontal, 8);
    name.set_hexpand(true);
    save_row.append(&name);
    {
        let (name, status, fill) = (name.clone(), status.clone(), Rc::clone(&fill));
        save_row.append(&action("Save as preset", move || {
            match ul::save_preset(&name.text()) {
                Ok(()) => {
                    status.set_text(&format!("Saved “{}”.", name.text()));
                    name.set_text("");
                    if let Some(f) = fill.borrow().clone() {
                        f();
                    }
                }
                Err(e) => status.set_text(&e),
            }
        }));
    }
    p.append(&row("Save the current settings", Some("Panel places and sizes included."), &GtkBox::new(Orientation::Horizontal, 0)));
    p.append(&save_row);
    p.append(&presets_box);
    let io = GtkBox::new(Orientation::Horizontal, 8);
    {
        let status = status.clone();
        io.append(&action("Export…", move || {
            let dialog = gtk4::FileDialog::builder().title("Export settings").initial_name("bg-tracker-settings.json").build();
            let status = status.clone();
            let parent = OPEN.with(|o| o.borrow().clone());
            dialog.save(parent.as_ref(), None::<&gtk4::gio::Cancellable>, move |res| {
                if let Ok(file) = res
                    && let Some(path) = file.path()
                {
                    match std::fs::write(&path, ul::export_json()) {
                        Ok(()) => status.set_text(&format!("Exported to {}", path.display())),
                        Err(e) => status.set_text(&format!("Couldn't export: {e}")),
                    }
                }
            });
        }));
    }
    {
        let status = status.clone();
        io.append(&action("Import…", move || {
            let dialog = gtk4::FileDialog::builder().title("Import settings").build();
            let status = status.clone();
            let parent = OPEN.with(|o| o.borrow().clone());
            dialog.open(parent.as_ref(), None::<&gtk4::gio::Cancellable>, move |res| {
                if let Ok(file) = res
                    && let Some(path) = file.path()
                {
                    let r = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|j| ul::import_json(&j));
                    match r {
                        Ok(()) => {
                            crate::ui::look::apply();
                            status.set_text("Imported. Reopen this window to see the new settings here.");
                        }
                        Err(e) => status.set_text(&format!("Couldn't import: {e}")),
                    }
                }
            });
        }));
    }
    p.append(&row("Export or import", Some("A settings file to keep or share (or one from a friend)."), &io));
    p.append(&status);
    p
}

fn history_page() -> GtkBox {
    let p = page("Match history", None);
    let desc = Label::new(Some(
        "Your last 200 games on this PC: rating over time, and for each game the best turn, damage per fight, tiers, triples and the final board. Also in the ☰ menu.",
    ));
    desc.add_css_class("row-desc");
    desc.set_xalign(0.0);
    desc.set_wrap(true);
    p.append(&desc);
    p.append(&row("Open", None, &action("Match history", crate::ui::panels::history_window::open)));
    let status = Label::new(None);
    status.add_css_class("row-desc");
    status.set_xalign(0.0);
    let st = status.clone();
    p.append(&row(
        "Games from old logs",
        Some("Hearthstone keeps its logs from earlier sessions; the tracker reads each one once in the background. Read them all again here."),
        &action("Import again", move || {
            st.set_text("Reading old logs…");
            std::thread::spawn(|| {
                crate::services::history_import::import(true);
            });
        }),
    ));
    p.append(&status);
    p
}

fn general_page() -> GtkBox {
    let p = page("General", None);
    section(&p, "Display");
    let size_now = match ul::ui_scale_choice() {
        None => 0,
        Some(1) => 1,
        _ => 2,
    };
    let size = seg(&["Auto", "1x", "2x"], size_now, |i| ul::set_ui_scale_choice([None, Some(1), Some(2)][i]));
    p.append(&row("Overall size", Some("Auto is 2x on 4K screens. Applies after a restart."), &size));
    let restart = action("Restart now", || {
        if crate::services::updater::spawn_restart()
            && let Some(app) = gtk4::gio::Application::default()
        {
            use gtk4::prelude::ApplicationExt;
            app.quit();
        }
    });
    p.append(&row("Restart the tracker", Some("To apply a new size."), &restart));
    section(&p, "Panels");
    let buttons = GtkBox::new(Orientation::Horizontal, 8);
    buttons.append(&action("Move panels", || crate::ui::layer::set_edit_mode(true)));
    buttons.append(&action("Reset positions", crate::ui::layer::reset_positions));
    p.append(&row(
        "Layout mode",
        Some("Drag panels, mouse wheel to resize, click a counter to switch it. Click ⇲ on the bar when done."),
        &buttons,
    ));
    p
}

fn portraits_page() -> GtkBox {
    let p = page("Portraits & lobby", None);
    section(&p, "By the portraits");
    p.append(&row(
        "Names and ratings",
        Some("Everyone's name and MMR on their portrait (the MMR button on the bar)."),
        &onoff(!ul::ratings_hidden(), |on| ul::set_ratings_hidden(!on)),
    ));
    p.append(&row(
        "Tavern tier and main tribe",
        Some("Tier shield and the tribe their board leans on, with the count (the Tribes button on the bar)."),
        &onoff(ul::on(opt::PORTRAIT_TRIBES, true), |on| ul::set_on(opt::PORTRAIT_TRIBES, on)),
    ));
    p.append(&row(
        "Last opponent",
        Some("Show crossed swords next to the opponent from your previous fight."),
        &onoff(ul::on(opt::LAST_OPPONENT, true), |on| ul::set_on(opt::LAST_OPPONENT, on)),
    ));
    p.append(&row(
        "Trinkets seen",
        Some("New look: a gold diamond with how many of their trinkets the fights have shown."),
        &onoff(ul::on(crate::ui::look::key::TRINKET_BADGES, true), |on| ul::set_on(crate::ui::look::key::TRINKET_BADGES, on)),
    ));
    section(&p, "Backgrounds (new look)");
    let steps = ["0", "25", "50", "75", "100"];
    let pick = |name: &'static str, default: &str| {
        let now = steps.iter().position(|v| *v == ul::choice(name, default)).unwrap_or(0);
        seg(&["0%", "25%", "50%", "75%", "100%"], now, move |i| {
            ul::set_choice(name, steps[i]);
            crate::ui::look::apply();
        })
    };
    p.append(&row(
        "Behind names and ratings",
        Some("How solid the box behind each name and rating is. Below 100% the game shows through (needs desktop compositing, which GNOME has)."),
        &pick(crate::ui::look::key::TAG_OPACITY, "100"),
    ));
    p.append(&row(
        "Behind tier shields and tribes",
        Some("0%: no box, just the shield and tribe over the game."),
        &pick(crate::ui::look::key::BADGE_OPACITY, "0"),
    ));
    section(&p, "Lobby");
    p.append(&row(
        "Lobby tribes row",
        Some("The five tribes in this game, top-left."),
        &onoff(ul::on(opt::LOBBY_TRIBES, true), |on| ul::set_on(opt::LOBBY_TRIBES, on)),
    ));
    p
}

fn counters_page() -> GtkBox {
    let master = onoff(ul::on(opt::COUNTERS, true), |on| ul::set_on(opt::COUNTERS, on));
    let p = page("Counters", Some(master));
    section(&p, "Look");
    let look_now = usize::from(ul::choice(opt::COUNTER_LOOK, "tiles") == "pills");
    p.append(&row(
        "Style",
        Some("Tiles with names, or round pills with just the picture and number."),
        &seg(&["Tiles", "Pills"], look_now, |i| ul::set_choice(opt::COUNTER_LOOK, ["tiles", "pills"][i])),
    ));
    p.append(&row(
        "Names on pills",
        None,
        &onoff(ul::on(opt::COUNTER_NAMES, false), |on| ul::set_on(opt::COUNTER_NAMES, on)),
    ));
    p.append(&row(
        "Hide counters at zero",
        Some("New look: a counter only shows once it has something to count."),
        &onoff(ul::on(crate::ui::look::key::HIDE_ZERO, false), |on| ul::set_on(crate::ui::look::key::HIDE_ZERO, on)),
    ));
    section(&p, "Each counter");
    let hint = Label::new(Some(
        "On · off for this game only · off until you switch it back. Own place: the counter leaves the block and can be moved and sized on its own in layout mode.",
    ));
    hint.set_wrap(true);
    hint.add_css_class("row-desc");
    hint.set_xalign(0.0);
    p.append(&hint);
    for &(name, kind) in ALL_COUNTERS {
        let card = GtkBox::new(Orientation::Horizontal, 12);
        card.add_css_class("card");
        let pic = DrawingArea::new();
        let size = if kind == CounterKind::Buff { 34 } else { 30 };
        pic.set_content_width(size);
        pic.set_content_height(size);
        pic.set_valign(gtk4::Align::Center);
        let (id, letter) = crate::ui::panels::counters_panel::art(name);
        pic.set_draw_func(move |_, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            crate::ui::tribe_icons::draw_card_disc(cr, id, letter, w / 2.0, h / 2.0, w.min(h) / 2.0 - 1.0);
        });
        let p2 = pic.clone();
        crate::ui::tribe_icons::on_art_loaded(move || p2.queue_draw());
        card.append(&pic);
        let controls = GtkBox::new(Orientation::Vertical, 6);
        controls.set_valign(gtk4::Align::Center);
        controls.append(&seg(
            &["On", "This game", "Off"],
            usize::from(ul::counter_state(name)),
            move |i| ul::set_counter_state(name, i as u8),
        ));
        let place = seg(&["In the block", "Own place"], usize::from(ul::counter_own_place(name)), move |i| {
            // Starts where it was in the block; drag it in layout mode.
            let home = crate::ui::panels::counters_panel::last_position(name);
            ul::set_counter_own_place(name, i == 1, home);
        });
        place.set_halign(gtk4::Align::End);
        controls.append(&place);
        let r = row(name, Some(counter_desc(name)), &controls);
        r.set_hexpand(true);
        card.append(&r);
        p.append(&card);
    }
    p
}

fn boards_page() -> GtkBox {
    let master = onoff(ul::on(opt::BOARD_POPUP, true), |on| ul::set_on(opt::BOARD_POPUP, on));
    let p = page("Opponents' last boards", Some(master));
    let desc = Label::new(Some(
        "Hover a portrait for the board that player last fought you with, when they reached each tier, their triples and main tribe.",
    ));
    desc.add_css_class("row-desc");
    desc.set_xalign(0.0);
    desc.set_wrap(true);
    p.append(&desc);
    section(&p, "Look");
    let now = usize::from(ul::choice(opt::BOARD_LOOK, "new") == "classic");
    p.append(&row(
        "Style",
        Some("New: dark-and-gold with the tier timeline. Classic: the earlier look."),
        &seg(&["New", "Classic"], now, |i| ul::set_choice(opt::BOARD_LOOK, ["new", "classic"][i])),
    ));
    section(&p, "More");
    p.append(&row(
        "Click a portrait to pin its board",
        Some("The board stays up until you click the portrait again or its ✕. It lets clicks through to the game."),
        &onoff(ul::on(crate::ui::look::key::BOARD_PIN, true), |on| ul::set_on(crate::ui::look::key::BOARD_PIN, on)),
    ));
    p.append(&row(
        "Dark Gift marks",
        Some("A purple diamond on minions that carry a Dark Gift; hover it for the gift."),
        &onoff(ul::on(crate::ui::look::key::GIFT_MARKS, true), |on| ul::set_on(crate::ui::look::key::GIFT_MARKS, on)),
    ));
    p
}

fn minions_page() -> GtkBox {
    let master = onoff(!ul::minions_hidden(), |on| ul::set_minions_hidden(!on));
    let p = page("Minion list", Some(master));
    let desc = Label::new(Some(
        "Tiers, the lobby's tribes, keywords (Eco included), tavern spells and comp guides, top right. The ML button on the bar does the same.",
    ));
    desc.add_css_class("row-desc");
    desc.set_xalign(0.0);
    desc.set_wrap(true);
    p.append(&desc);
    section(&p, "Size");
    {
        use crate::ui::panels::minion_tiers::{MAX_WIDTH, MIN_WIDTH, list_width};
        let scale = gtk4::Scale::with_range(Orientation::Horizontal, f64::from(MIN_WIDTH), f64::from(MAX_WIDTH), 10.0);
        scale.set_value(f64::from(list_width()));
        scale.set_draw_value(true);
        scale.set_digits(0);
        scale.set_size_request(220, -1);
        scale.connect_value_changed(|s| {
            let v = (s.value() / 10.0).round() as i32 * 10;
            ul::set_choice(crate::ui::look::key::LIST_WIDTH, &v.to_string());
        });
        let line = GtkBox::new(Orientation::Horizontal, 8);
        line.append(&scale);
        let sc = scale.clone();
        line.append(&action("Default", move || {
            ul::set_choice(crate::ui::look::key::LIST_WIDTH, "");
            sc.set_value(f64::from(list_width()));
            // Setting the slider saved its value: back to the default.
            ul::set_choice(crate::ui::look::key::LIST_WIDTH, "");
        }));
        p.append(&row(
            "List width",
            Some("Wider gives the card names more room; the card pictures grow and shrink with it. The default suits the look you use."),
            &line,
        ));
    }
    section(&p, "Buttons");
    let tribes_now = match ul::choice(crate::ui::look::key::LIST_TRIBES, "text").as_str() {
        "icons" => 1,
        "images" => 2,
        _ => 0,
    };
    p.append(&row(
        "Tribe buttons",
        Some("The lobby's tribes in the list: short names, icons or the in-game images (hover for the name)."),
        &seg(&["Text", "Icons", "In-game images"], tribes_now, |i| {
            ul::set_choice(crate::ui::look::key::LIST_TRIBES, ["text", "icons", "images"][i])
        }),
    ));
    p.append(&row(
        "Keyword buttons",
        Some("Taunt, Divine Shield, Reborn and the rest: short text or icons (hover for the name)."),
        &seg(&["Text", "Icons"], usize::from(crate::ui::look::keyword_icons()), |i| {
            ul::set_choice(crate::ui::look::key::KEYWORDS, ["text", "icons"][i])
        }),
    ));
    section(&p, "Search and lists");
    let keys = ["F2", "F3", "F4", "F6", "F7", "F8", "F9"];
    let key_now = keys.iter().position(|k| *k == ul::choice(crate::ui::look::key::SEARCH_KEY, "F3")).unwrap_or(1);
    p.append(&row(
        "Search hotkey",
        Some("Click the search field to type. With the hotkey on, pressing that key in the game opens the search too (the game still gets the key)."),
        &onoff(ul::on(crate::ui::look::key::SEARCH_HOTKEY, false), |on| ul::set_on(crate::ui::look::key::SEARCH_HOTKEY, on)),
    ));
    p.append(&row(
        "Hotkey",
        None,
        &seg(&keys, key_now, move |i| ul::set_choice(crate::ui::look::key::SEARCH_KEY, keys[i])),
    ));
    p.append(&row(
        "Timewarped cards in the tier lists",
        Some("Also list each tier's Timewarped minions and spells (marked with an hourglass) under its regular cards: the ones seen in your games lately."),
        &onoff(ul::on(crate::ui::look::key::TIMEWARPED_IN_TIERS, true), |on| ul::set_on(crate::ui::look::key::TIMEWARPED_IN_TIERS, on)),
    ));
    section(&p, "Pinned cards (test)");
    p.append(&row(
        "Rings around pinned cards in the shop",
        Some("Test feature. Right-click a minion, tier, tribe or keyword in the minion list to pin it; a comp's guide can pin its core cards. Pinned cards in Bob's shop get a gold ring."),
        &onoff(ul::on(opt::HALOS, false), |on| ul::set_on(opt::HALOS, on)),
    ));
    p.append(&row(
        "Line the rings up with your screen",
        Some("Open layout mode (⇲ on the control bar) while Bob's shop is on screen: every shop card gets a ring, with a gold Shop row bar under them. Drag the bar to move the rings, scroll on it to make the row bigger or smaller."),
        &action("Reset rings", || ul::reset_one(crate::ui::panels::shop_halos::LAYOUT_NAME)),
    ));
    let pins = ul::pin_count();
    p.append(&row(
        "Unpin everything",
        Some(&format!("{pins} pinned now.")),
        &action("Clear pins", ul::clear_pins),
    ));
    p
}

fn session_page() -> GtkBox {
    let p = page("Session & odds", None);
    section(&p, "Session");
    p.append(&row(
        "Session panel",
        Some("Your rating this session and your last games."),
        &onoff(ul::on(opt::SESSION, true), |on| ul::set_on(opt::SESSION, on)),
    ));
    let now = usize::from(ul::choice(opt::SESSION_LOOK, "new") == "classic");
    p.append(&row(
        "Session style",
        Some("New: recap left of the leaderboard with your last games; hover one for its final warband. Classic: today's summary, right side."),
        &seg(&["New", "Classic"], now, |i| ul::set_choice(opt::SESSION_LOOK, ["new", "classic"][i])),
    ));
    p.append(&row(
        "Last game's warband for Thieves",
        Some("While a Timewarped Thief or Master Thief is offered or in your hand, show your warband from last game."),
        &onoff(ul::on(opt::WARBANDS, true), |on| ul::set_on(opt::WARBANDS, on)),
    ));
    section(&p, "Combat odds");
    p.append(&row(
        "Combat odds",
        Some("Win/tie/loss chances against your next opponent. Needs Node.js."),
        &onoff(ul::on(opt::ODDS, true), |on| ul::set_on(opt::ODDS, on)),
    ));
    let now = usize::from(ul::choice(opt::ODDS_LOOK, "new") == "classic");
    p.append(&row(
        "Odds style",
        Some("New: a box at the top with damage and lethal chances; click it to fold it to one line. Classic: the earlier panel, bottom right."),
        &seg(&["New", "Classic"], now, |i| ul::set_choice(opt::ODDS_LOOK, ["new", "classic"][i])),
    ));
    p
}

fn app_page() -> GtkBox {
    let p = page("App & updates", None);
    let v = Label::new(Some(&format!("BG Tracker for Linux v{}", crate::services::updater::VERSION)));
    v.add_css_class("version");
    v.set_xalign(0.0);
    p.append(&v);
    section(&p, "Updates");
    p.append(&row(
        "Automatic updates",
        Some("Checks GitHub for a new version and updates itself (AppImage only). Applies from the next start."),
        &onoff(ul::on(opt::AUTO_UPDATE, true), |on| ul::set_on(opt::AUTO_UPDATE, on)),
    ));
    // Check now, with what it found; restart into an installed update.
    let status = Label::new(None);
    status.add_css_class("row-desc");
    status.set_xalign(0.0);
    status.set_wrap(true);
    let buttons = GtkBox::new(Orientation::Horizontal, 8);
    let check = action("Check now", crate::services::updater::check_now);
    let restart = action("Restart now", || {
        if crate::services::updater::spawn_restart()
            && let Some(app) = gtk4::gio::Application::default()
        {
            use gtk4::prelude::ApplicationExt;
            app.quit();
        }
    });
    restart.set_visible(false);
    buttons.append(&check);
    buttons.append(&restart);
    let r = row("Check for updates", None, &buttons);
    p.append(&r);
    p.append(&status);
    {
        let (status, check, restart) = (status.clone(), check.clone(), restart.clone());
        glib::timeout_add_local(Duration::from_millis(300), move || {
            if status.root().is_none() {
                return glib::ControlFlow::Break;
            }
            let s = crate::services::updater::status();
            status.set_text(if s.is_empty() { "Checks on start and every 30 minutes." } else { &s });
            check.set_sensitive(!crate::services::updater::checking());
            restart.set_visible(crate::services::updater::installed_version().is_some());
            glib::ControlFlow::Continue
        });
    }
    let links = GtkBox::new(Orientation::Horizontal, 8);
    links.append(&action("Patch notes", crate::ui::panels::patch_notes::open));
    links.append(&action("GitHub", || open_url("https://github.com/HeIIKaiser/bg-tracker-linux")));
    p.append(&row("Project", Some("Bug reports and ideas are welcome on GitHub."), &links));
    p
}

// --- The window --------------------------------------------------------------

/// Whether a page's feature is on (the dot next to it); None = no dot.
fn page_on(name: &str) -> Option<bool> {
    Some(match name {
        "Portraits & lobby" => !ul::ratings_hidden() || ul::on(opt::PORTRAIT_TRIBES, true),
        "Counters" => ul::on(opt::COUNTERS, true),
        "Opponents' last boards" => ul::on(opt::BOARD_POPUP, true),
        "Minion list" => !ul::minions_hidden(),
        "Session & odds" => ul::on(opt::SESSION, true) || ul::on(opt::ODDS, true),
        _ => return None,
    })
}

/// A sidebar button, its status dot and its page name.
type NavEntry = (Button, Option<GtkBox>, &'static str);

fn build() -> Window {
    let window = Window::builder()
        .title("BG Tracker · Settings")
        .default_width(860)
        .default_height(820)
        .build();
    window.add_css_class("bgt-settings");
    let css = CssProvider::new();
    css.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(&WidgetExt::display(&window), &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);

    let outer = GtkBox::new(Orientation::Horizontal, 0);
    let sidebar = GtkBox::new(Orientation::Vertical, 4);
    sidebar.add_css_class("sidebar");
    sidebar.set_size_request(240, -1);
    let stack = Stack::new();
    stack.set_hexpand(true);
    stack.set_transition_type(gtk4::StackTransitionType::None);

    ROWS.with(|r| r.borrow_mut().clear());
    let pages: Vec<(&str, GtkBox)> = vec![
        ("Look & layout", look_page()),
        ("General", general_page()),
        ("Portraits & lobby", portraits_page()),
        ("Counters", counters_page()),
        ("Opponents' last boards", boards_page()),
        ("Minion list", minions_page()),
        ("Session & odds", session_page()),
        ("Match history", history_page()),
        ("App & updates", app_page()),
    ];
    // Search over every setting: rows that don't match hide, pages
    // without a match drop out of the list.
    let search = gtk4::SearchEntry::new();
    search.set_placeholder_text(Some("Search settings"));
    search.add_css_class("search");
    sidebar.append(&search);
    let navs: Rc<RefCell<Vec<NavEntry>>> = Rc::default();
    for (name, content) in pages {
        let scroll = ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).child(&content).build();
        stack.add_named(&scroll, Some(name));
        let b = Button::new();
        b.add_css_class("nav");
        let inner = GtkBox::new(Orientation::Horizontal, 8);
        let l = Label::new(Some(name));
        l.set_xalign(0.0);
        l.set_hexpand(true);
        inner.append(&l);
        let dot = page_on(name).map(|_| {
            let d = GtkBox::new(Orientation::Horizontal, 0);
            d.add_css_class("dot");
            d.set_valign(gtk4::Align::Center);
            inner.append(&d);
            d
        });
        b.set_child(Some(&inner));
        let st = stack.clone();
        let nv = Rc::clone(&navs);
        b.connect_clicked(move |_| {
            st.set_visible_child_name(name);
            for (b, _, n) in nv.borrow().iter() {
                if *n == name {
                    b.add_css_class("selected");
                } else {
                    b.remove_css_class("selected");
                }
            }
        });
        sidebar.append(&b);
        navs.borrow_mut().push((b, dot, name));
    }
    if let Some((b, _, _)) = navs.borrow().first() {
        b.add_css_class("selected");
    }
    {
        let nv = Rc::clone(&navs);
        let st = stack.clone();
        search.connect_search_changed(move |e| {
            let q = e.text().to_lowercase();
            let words: Vec<&str> = q.split_whitespace().collect();
            let mut hits: Vec<&'static str> = Vec::new();
            ROWS.with(|rows| {
                for (page, w, text) in rows.borrow().iter() {
                    let ok = words.iter().all(|x| text.contains(x));
                    w.set_visible(ok);
                    if ok && !hits.contains(page) {
                        hits.push(page);
                    }
                }
            });
            let mut first: Option<&'static str> = None;
            for (b, _, name) in nv.borrow().iter() {
                let show = words.is_empty() || hits.contains(name);
                b.set_visible(show);
                if show && first.is_none() {
                    first = Some(name);
                }
            }
            if !words.is_empty()
                && let Some(f) = first
            {
                st.set_visible_child_name(f);
                for (b, _, n) in nv.borrow().iter() {
                    if *n == f {
                        b.add_css_class("selected");
                    } else {
                        b.remove_css_class("selected");
                    }
                }
            }
        });
    }
    let spacer = GtkBox::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    sidebar.append(&spacer);
    let support = Button::with_label("Ko-fi · support the project");
    support.add_css_class("support");
    support.connect_clicked(|_| open_url("https://ko-fi.com/kaiser384"));
    sidebar.append(&support);

    outer.append(&sidebar);
    outer.append(&stack);
    window.set_child(Some(&outer));

    // Keep the dots in step with the settings (the bar can change them too).
    let nv = Rc::clone(&navs);
    let last = std::cell::Cell::new(u64::MAX);
    let w = window.downgrade();
    glib::timeout_add_local(Duration::from_millis(300), move || {
        if w.upgrade().is_none() {
            return glib::ControlFlow::Break;
        }
        if last.replace(ul::rev()) != ul::rev() {
            for (_, dot, name) in nv.borrow().iter() {
                if let (Some(d), Some(on)) = (dot, page_on(name)) {
                    if on {
                        d.add_css_class("on");
                    } else {
                        d.remove_css_class("on");
                    }
                }
            }
        }
        glib::ControlFlow::Continue
    });
    window
}

/// Opens a page by name (screenshots and links).
pub fn open_page(name: &str) {
    open();
    OPEN.with(|o| {
        if let Some(w) = o.borrow().as_ref()
            && let Some(outer) = w.child().and_downcast::<GtkBox>()
            && let Some(stack) = outer.last_child().and_downcast::<Stack>()
        {
            stack.set_visible_child_name(name);
            if let Some(sidebar) = outer.first_child() {
                let mut c = sidebar.first_child();
                while let Some(b) = c {
                    let is = b
                        .first_child()
                        .and_then(|i| i.first_child())
                        .and_downcast::<Label>()
                        .is_some_and(|l| l.text() == name);
                    if is {
                        b.add_css_class("selected");
                    } else {
                        b.remove_css_class("selected");
                    }
                    c = b.next_sibling();
                }
            }
        }
    });
}
