//! Session statistics panel displaying current session performance.
//!
//! Shows games played, average placement, top 4 rate, and first place count
//! for the current tracking session.

use crate::ui::panel::Panel;
use crate::ui::session_viewmodel::SessionViewModel;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Label, Orientation, Widget};
use std::cell::RefCell;
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Panel ID for the session stats panel.
pub const SESSION_PANEL_ID: &str = "session_stats";

/// Update interval for the session panel (in milliseconds).
const UPDATE_INTERVAL_MS: u64 = 250;

/// Panel displaying session statistics.
///
/// Shows:
/// - Games played count
/// - Average placement
/// - Top 4 percentage
/// - First place count
pub struct SessionPanel {
    container: GtkBox,
    games_label: Label,
    avg_label: Label,
    top4_label: Label,
    first_label: Label,
    viewmodel: Arc<RwLock<SessionViewModel>>,
    /// Cache of last displayed values to avoid unnecessary redraws
    last_state: RefCell<SessionPanelState>,
}

/// Cached state for efficient update checks.
#[derive(Debug, Clone, PartialEq, Default)]
struct SessionPanelState {
    games_played: u32,
    avg_placement: Option<f32>,
    top4_rate: Option<f32>,
    first_place_count: u32,
    is_visible: bool,
}

impl SessionPanel {
    /// Create a new session statistics panel.
    pub fn new(viewmodel: Arc<RwLock<SessionViewModel>>) -> Self {
        let container = GtkBox::new(Orientation::Vertical, 4);
        container.add_css_class("panel");
        container.add_css_class("session-panel");

        // Create header label
        let header = Label::new(Some("Session Stats"));
        header.add_css_class("session-header");
        container.append(&header);

        // Create stats labels
        let games_label = Label::new(Some("Games: 0"));
        games_label.add_css_class("session-stat");
        games_label.set_halign(gtk4::Align::Start);
        container.append(&games_label);

        let avg_label = Label::new(Some("Avg: -"));
        avg_label.add_css_class("session-stat");
        avg_label.set_halign(gtk4::Align::Start);
        container.append(&avg_label);

        let top4_label = Label::new(Some("Top 4: -"));
        top4_label.add_css_class("session-stat");
        top4_label.set_halign(gtk4::Align::Start);
        container.append(&top4_label);

        let first_label = Label::new(Some("1st: 0"));
        first_label.add_css_class("session-stat");
        first_label.set_halign(gtk4::Align::Start);
        container.append(&first_label);

        // Read initial visibility from viewmodel
        let initial_visible = viewmodel.read().map(|vm| vm.is_visible()).unwrap_or(true);
        container.set_visible(initial_visible);

        // Set up periodic update timer
        let games_label_clone = games_label.clone();
        let avg_label_clone = avg_label.clone();
        let top4_label_clone = top4_label.clone();
        let first_label_clone = first_label.clone();
        let viewmodel_clone = Arc::clone(&viewmodel);
        let container_weak = container.downgrade();
        let last_state_for_timer = RefCell::new(SessionPanelState::default());

        glib::timeout_add_local(Duration::from_millis(UPDATE_INTERVAL_MS), move || {
            // Check if the widget still exists
            let Some(container) = container_weak.upgrade() else {
                return glib::ControlFlow::Break;
            };

            // If container has no parent, it's been removed
            if container.parent().is_none() {
                return glib::ControlFlow::Break;
            }

            // Read current state from viewmodel
            let Ok(vm) = viewmodel_clone.read() else {
                return glib::ControlFlow::Continue;
            };

            let current_state = SessionPanelState {
                games_played: vm.games_played(),
                avg_placement: vm.avg_placement(),
                top4_rate: vm.top4_rate(),
                first_place_count: vm.first_place_count(),
                is_visible: vm.is_visible(),
            };

            // Only update if state changed
            let last = last_state_for_timer.borrow();
            if *last != current_state {
                drop(last); // Release borrow before mutating

                // Update visibility
                container.set_visible(current_state.is_visible);

                // Update labels
                games_label_clone.set_text(&format!("Games: {}", current_state.games_played));

                let avg_text = current_state
                    .avg_placement
                    .map(|avg| format!("Avg: {:.1}", avg))
                    .unwrap_or_else(|| "Avg: -".to_string());
                avg_label_clone.set_text(&avg_text);

                let top4_text = current_state
                    .top4_rate
                    .map(|rate| format!("Top 4: {:.0}%", rate))
                    .unwrap_or_else(|| "Top 4: -".to_string());
                top4_label_clone.set_text(&top4_text);

                first_label_clone.set_text(&format!("1st: {}", current_state.first_place_count));

                // Update cache
                *last_state_for_timer.borrow_mut() = current_state;
            }

            glib::ControlFlow::Continue
        });

        let initial_state = SessionPanelState {
            is_visible: initial_visible,
            ..Default::default()
        };

        Self {
            container,
            games_label,
            avg_label,
            top4_label,
            first_label,
            viewmodel,
            last_state: RefCell::new(initial_state),
        }
    }
}

impl Panel for SessionPanel {
    fn id(&self) -> &str {
        SESSION_PANEL_ID
    }

    fn widget(&self) -> &Widget {
        self.container.upcast_ref()
    }

    fn update(&self) {
        let Ok(vm) = self.viewmodel.read() else {
            return;
        };

        let current_state = SessionPanelState {
            games_played: vm.games_played(),
            avg_placement: vm.avg_placement(),
            top4_rate: vm.top4_rate(),
            first_place_count: vm.first_place_count(),
            is_visible: vm.is_visible(),
        };

        let last = self.last_state.borrow();
        if *last == current_state {
            return;
        }
        drop(last);

        // Update visibility
        self.container.set_visible(current_state.is_visible);

        // Update labels
        self.games_label
            .set_text(&format!("Games: {}", current_state.games_played));

        let avg_text = current_state
            .avg_placement
            .map(|avg| format!("Avg: {:.1}", avg))
            .unwrap_or_else(|| "Avg: -".to_string());
        self.avg_label.set_text(&avg_text);

        let top4_text = current_state
            .top4_rate
            .map(|rate| format!("Top 4: {:.0}%", rate))
            .unwrap_or_else(|| "Top 4: -".to_string());
        self.top4_label.set_text(&top4_text);

        self.first_label
            .set_text(&format!("1st: {}", current_state.first_place_count));

        // Update cache
        *self.last_state.borrow_mut() = current_state;
    }
}

/// Generate CSS for the session panel.
#[must_use]
pub fn session_panel_css() -> &'static str {
    r"
    .session-panel {
        background-color: rgba(0, 0, 0, 0.75);
        border-radius: 8px;
        padding: 8px 12px;
        min-width: 100px;
    }

    .session-header {
        font-size: 12px;
        font-weight: bold;
        color: #ffd700;
        margin-bottom: 4px;
    }

    .session-stat {
        font-size: 11px;
        color: #ffffff;
        font-family: monospace;
    }
    "
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_panel_id() {
        assert_eq!(SESSION_PANEL_ID, "session_stats");
    }

    #[test]
    fn test_session_panel_css() {
        let css = session_panel_css();
        assert!(css.contains(".session-panel"));
        assert!(css.contains(".session-header"));
        assert!(css.contains(".session-stat"));
    }

    #[test]
    fn test_session_panel_state_default() {
        let state = SessionPanelState::default();
        assert_eq!(state.games_played, 0);
        assert!(state.avg_placement.is_none());
        assert!(state.top4_rate.is_none());
        assert_eq!(state.first_place_count, 0);
        assert!(!state.is_visible);
    }

    #[test]
    fn test_session_panel_state_equality() {
        let state1 = SessionPanelState {
            games_played: 5,
            avg_placement: Some(3.5),
            top4_rate: Some(60.0),
            first_place_count: 1,
            is_visible: true,
        };

        let state2 = state1.clone();
        assert_eq!(state1, state2);

        let state3 = SessionPanelState {
            games_played: 6,
            ..state1.clone()
        };
        assert_ne!(state1, state3);
    }
}
