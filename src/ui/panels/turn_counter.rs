//! Turn counter panel displaying the current game turn.

use crate::ui::panel::Panel;
use crate::ui::viewmodel::GameViewModel;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Label, Orientation, Widget};
use std::cell::Cell;
use std::sync::Arc;

/// Panel ID for the turn counter.
pub const TURN_COUNTER_PANEL_ID: &str = "turn_counter";

/// Panel displaying the current turn number.
pub struct TurnCounterPanel {
    container: GtkBox,
    label: Label,
    viewmodel: Arc<GameViewModel>,
    last_turn: Cell<u32>,
}

impl TurnCounterPanel {
    /// Create a new turn counter panel.
    pub fn new(viewmodel: Arc<GameViewModel>) -> Self {
        let container = GtkBox::new(Orientation::Vertical, 0);
        container.add_css_class("panel");
        container.add_css_class("turn-counter-panel");

        let label = Label::new(Some("Turn: 0"));
        label.add_css_class("turn-counter-label");
        container.append(&label);

        // Always visible for now - panel update mechanism needs work
        // TODO: Add proper panel visibility update when viewmodel changes
        container.set_visible(true);

        Self {
            container,
            label,
            viewmodel,
            last_turn: Cell::new(0),
        }
    }

    /// Get the current turn from the viewmodel.
    fn current_turn(&self) -> u32 {
        self.viewmodel.turn()
    }

    /// Check if a game is active.
    fn is_game_active(&self) -> bool {
        self.viewmodel.is_game_active()
    }
}

impl Panel for TurnCounterPanel {
    fn id(&self) -> &str {
        TURN_COUNTER_PANEL_ID
    }

    fn widget(&self) -> &Widget {
        self.container.upcast_ref()
    }

    fn update(&self) {
        let turn = self.current_turn();
        let active = self.is_game_active();

        // Update visibility based on game state
        self.container.set_visible(active);

        // Only update label if turn changed
        if turn != self.last_turn.get() {
            self.label.set_text(&format!("Turn: {}", turn));
            self.last_turn.set(turn);
        }
    }
}
