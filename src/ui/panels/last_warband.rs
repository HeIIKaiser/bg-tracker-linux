//! Your warband from a past game, in a box like the last-board hover:
//! shown while you hover a game in the session recap, or while a
//! Timewarped Thief / Master Thief is offered or in your hand (then it's
//! last game's warband, at 20/20 for the plain Thief).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gtk4::glib;

use crate::services::card_art::CardArtService;
use crate::services::game_history::{self, PastGame};
use crate::services::minion_pool::{self, Thief};
use crate::services::opponent_board::{BoardSnapshot, MinionSnapshot};
use crate::ui::panels::opponent_board_popup::{OpponentBoardPopup, resolve_card_name};

thread_local! {
    /// Index into the history of the game being hovered in the recap.
    static HOVERED: Cell<Option<usize>> = const { Cell::new(None) };
    static SHOWN: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The session recap's row `index` is hovered (None: nothing hovered).
pub fn hover_game(index: Option<usize>) {
    HOVERED.with(|h| h.set(index));
}

fn snapshot_of(game: &PastGame, stats: Option<(i64, i64)>) -> BoardSnapshot {
    BoardSnapshot {
        game_id: "history".into(),
        player_number: 0,
        hero_card_id: game.hero_card_id.clone(),
        hp_left: 0,
        turn: game.turn,
        minions: game
            .board
            .iter()
            .enumerate()
            .map(|(i, m)| MinionSnapshot {
                card_id: m.card_id.clone(),
                attack: stats.map_or(m.attack, |s| s.0),
                health: stats.map_or(m.health, |s| s.1),
                golden: m.golden,
                taunt: false,
                divine_shield: false,
                poisonous: false,
                venomous: false,
                windfury: false,
                reborn: false,
                cleave: false,
                stealth: false,
                board_position: i, dark_gifts: Vec::new(),
            })
            .collect(),
        trinkets: Vec::new(),
        captured_at: chrono::Utc::now(),
    }
}

/// "1st", "2nd", ...
pub fn place_text(p: i32) -> String {
    let suffix = match p {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    };
    format!("{p}{suffix}")
}

/// What the box shows: a key, the game, stats to show instead, "title|note".
type Shown = (String, PastGame, Option<(i64, i64)>, String);

pub struct LastWarband {
    popup: OpponentBoardPopup,
    placed: Cell<Option<(i32, i32, u32, u32)>>,
}

impl LastWarband {
    pub fn new() -> Rc<Self> {
        let popup = OpponentBoardPopup::new_named(Arc::new(CardArtService::new()), "battlegrounds-tracker-last-warband");
        let panel = Rc::new(Self { popup, placed: Cell::new(None) });
        let weak = Rc::downgrade(&panel);
        glib::timeout_add_local(Duration::from_millis(200), move || match weak.upgrade() {
            Some(p) => {
                p.tick();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        panel
    }

    fn tick(&self) {
        let on = crate::ui::user_layout::on(crate::ui::user_layout::opt::WARBANDS, true);
        let geometry = crate::services::mmr::GAME_GEOMETRY.lock().ok().and_then(|g| *g);
        if let Some(g) = geometry.filter(|g| Some((g.x, g.y, g.width, g.height)) != self.placed.get()) {
            self.placed.set(Some((g.x, g.y, g.width, g.height)));
            let s = crate::ui::layer::ui_scale().max(1);
            self.popup.set_game_geometry(g.x / s, g.y / s, g.width / s as u32, g.height / s as u32);
        }
        let hovered = HOVERED.with(Cell::get);
        let thief = minion_pool::live().thief;
        // What to show: a hovered recap game, else last game for a Thief.
        let what: Option<Shown> = if let Some(i) = hovered {
            game_history::all().get(i).cloned().map(|g| {
                let hero = resolve_card_name(&g.hero_card_id).unwrap_or_else(|| g.hero_card_id.clone());
                let place = g.place.map(place_text).unwrap_or_default();
                let note = format!("Final warband · {place} · turn {}", g.turn);
                (format!("k{i}"), g, None, format!("{hero}|{note}"))
            })
        } else if let (Some(kind), true) = (thief, on) {
            game_history::last().map(|g| {
                let (stats, note) = match kind {
                    Thief::Plain => (Some((20, 20)), "as 20/20 (Timewarped Thief)"),
                    Thief::Master => (None, "with their stats and keywords (Timewarped Master Thief)"),
                };
                (format!("t{kind:?}"), g, stats, format!("Your warband last game|{note}"))
            })
        } else if on && crate::ui::layer::edit_mode() {
            // Layout mode: put it up so it can be moved and resized.
            game_history::last().map(|g| (String::from("layout"), g, None, String::from("Your warband last game|Layout mode: drag to move, mouse wheel to resize")))
        } else {
            None
        };
        // Layout mode before any game was recorded: a sample board.
        if what.is_none() && hovered.is_none() && on && crate::ui::layer::edit_mode() {
            let key = Some(String::from("layout-sample"));
            if SHOWN.with(|s| *s.borrow() == key) {
                return;
            }
            if let Some(sample) = crate::ui::panels::opponent_board_popup::sample_snapshot() {
                SHOWN.with(|s| *s.borrow_mut() = key);
                self.popup.show_warband("Your warband last game", "Layout mode: drag to move, mouse wheel to resize", &sample);
            }
            return;
        }
        // The title and minion names fill in once the card names load.
        let key = what.as_ref().map(|(k, g, _, t)| format!("{k}{}{t}", g.ended));
        let same = SHOWN.with(|s| *s.borrow() == key);
        if same {
            return;
        }
        SHOWN.with(|s| *s.borrow_mut() = key);
        match what {
            Some((_, game, stats, text)) => {
                let (title, note) = text.split_once('|').unwrap_or((&text, ""));
                self.popup.show_warband(title, note, &snapshot_of(&game, stats));
            }
            None => self.popup.hide(),
        }
    }
}
