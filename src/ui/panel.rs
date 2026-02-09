//! Panel system for organizing UI components in the overlay.
//!
//! Panels are individual UI components (turn counter, stats, etc.) that
//! can be positioned and shown/hidden independently.

use gtk4::prelude::*;
use gtk4::{Fixed, Widget};
use std::collections::HashMap;

/// Trait for overlay panels.
pub trait Panel {
    /// Get the panel's unique identifier.
    fn id(&self) -> &str;

    /// Get the panel's widget for display.
    fn widget(&self) -> &Widget;

    /// Update the panel's display based on current state.
    fn update(&self);

    /// Show the panel.
    fn show(&self) {
        self.widget().set_visible(true);
    }

    /// Hide the panel.
    fn hide(&self) {
        self.widget().set_visible(false);
    }

    /// Check if the panel is currently visible.
    fn is_visible(&self) -> bool {
        self.widget().is_visible()
    }
}

/// Container for managing multiple panels.
pub struct PanelContainer {
    container: Fixed,
    panels: HashMap<String, Box<dyn Panel>>,
}

impl PanelContainer {
    /// Create a new panel container.
    pub fn new() -> Self {
        let container = Fixed::new();
        container.set_hexpand(true);
        container.set_vexpand(true);

        Self {
            container,
            panels: HashMap::new(),
        }
    }

    /// Get the container widget.
    pub fn widget(&self) -> &Fixed {
        &self.container
    }

    /// Register a panel with the container.
    pub fn register<P: Panel + 'static>(&mut self, panel: P, x: f64, y: f64) {
        let id = panel.id().to_string();
        self.container.put(panel.widget(), x, y);
        self.panels.insert(id, Box::new(panel));
    }

    /// Get a panel by ID.
    pub fn get(&self, id: &str) -> Option<&dyn Panel> {
        self.panels.get(id).map(|p| p.as_ref())
    }

    /// Show a panel by ID.
    pub fn show_panel(&self, id: &str) {
        if let Some(panel) = self.panels.get(id) {
            panel.show();
        }
    }

    /// Hide a panel by ID.
    pub fn hide_panel(&self, id: &str) {
        if let Some(panel) = self.panels.get(id) {
            panel.hide();
        }
    }

    /// Update all panels.
    pub fn update_all(&self) {
        for panel in self.panels.values() {
            panel.update();
        }
    }

    /// Move a panel to a new position.
    pub fn move_panel(&self, id: &str, x: f64, y: f64) {
        if let Some(panel) = self.panels.get(id) {
            self.container.move_(panel.widget(), x, y);
        }
    }
}

impl Default for PanelContainer {
    fn default() -> Self {
        Self::new()
    }
}
