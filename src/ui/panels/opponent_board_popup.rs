//! Opponent board screenshot popup panel.
//!
//! Displays a popup window with the opponent's board screenshot
//! when the user hovers over an opponent portrait in the leaderboard.
//! Uses gtk4-layer-shell to ensure it appears above the game window.

use gdk4::Texture;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Label, Orientation, Picture, Window};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::path::Path;
use tracing::{debug, info, warn};

/// Panel ID for the opponent board popup.
pub const OPPONENT_BOARD_POPUP_ID: &str = "opponent_board_popup";

/// Popup window displaying opponent board screenshots.
///
/// This is a separate window from the main overlay because:
/// 1. It needs to accept input (not click-through) so users can interact with it
/// 2. It should appear near the cursor, not pinned to the game window
/// 3. It has a different lifecycle than the main overlay
pub struct OpponentBoardPopup {
    window: Window,
    picture: Picture,
    name_label: Label,
    turn_label: Label,
    no_screenshot_label: Label,
}

impl OpponentBoardPopup {
    /// Creates a new opponent board popup.
    ///
    /// The popup starts hidden and should be shown via `show()` when needed.
    pub fn new() -> Self {
        // Create window with gtk4-layer-shell to ensure it appears above the game
        let window = Window::builder()
            .title("Opponent Board")
            .decorated(false)
            .resizable(false)
            .modal(false)
            .default_width(1343)  // 1327px screenshot + 16px padding
            .default_height(320)  // 269px screenshot + ~50px for header/padding
            .build();

        // Initialize layer shell for Wayland overlay support
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-popup");

        // Don't reserve any exclusive space
        window.set_exclusive_zone(-1);

        // Disable keyboard focus - we don't need keyboard input
        window.set_keyboard_mode(KeyboardMode::None);

        // Initial anchor setup (will be adjusted when shown)
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Bottom, false);
        window.set_anchor(Edge::Right, false);

        window.add_css_class("opponent-board-popup");

        // Main container
        let container = GtkBox::new(Orientation::Vertical, 8);
        container.set_margin_top(8);
        container.set_margin_bottom(8);
        container.set_margin_start(8);
        container.set_margin_end(8);

        // Header with opponent name and turn info
        let header = GtkBox::new(Orientation::Horizontal, 8);

        let name_label = Label::new(Some("Opponent"));
        name_label.add_css_class("opponent-name");
        name_label.set_hexpand(true);
        name_label.set_halign(gtk4::Align::Start);

        let turn_label = Label::new(Some("Turn: --"));
        turn_label.add_css_class("opponent-turn");

        header.append(&name_label);
        header.append(&turn_label);

        // Picture widget for screenshot (GTK4 4.12+ preferred over Image)
        let picture = Picture::new();
        picture.add_css_class("opponent-board-image");
        picture.set_size_request(1327, 269); // Match actual screenshot dimensions
        picture.set_can_shrink(true);
        // Note: set_keep_aspect_ratio deprecated in GTK 4.8, use content-fit property instead
        picture.set_content_fit(gtk4::ContentFit::Contain);

        // Placeholder for when no screenshot is available
        let no_screenshot_label = Label::new(Some("No screenshot available"));
        no_screenshot_label.add_css_class("no-screenshot");
        no_screenshot_label.set_visible(false);

        container.append(&header);
        container.append(&picture);
        container.append(&no_screenshot_label);

        window.set_child(Some(&container));
        window.set_visible(false);

        Self {
            window,
            picture,
            name_label,
            turn_label,
            no_screenshot_label,
        }
    }

    /// Shows the popup with the specified opponent's board screenshot.
    ///
    /// # Arguments
    /// * `player_name` - The name of the opponent.
    /// * `screenshot_path` - Path to the screenshot file, or None if no screenshot available.
    /// * `turn` - The turn number when the screenshot was captured.
    /// * `x` - X position to show the popup at (screen coordinates).
    /// * `y` - Y position to show the popup at (screen coordinates).
    pub fn show(
        &self,
        player_name: &str,
        screenshot_path: Option<&Path>,
        turn: Option<u32>,
        x: i32,
        y: i32,
    ) {
        debug!(
            "Showing opponent board popup for {} at ({}, {})",
            player_name, x, y
        );

        // Update labels
        self.name_label.set_text(player_name);

        if let Some(turn) = turn {
            self.turn_label.set_text(&format!("Turn: {}", turn));
            self.turn_label.set_visible(true);
        } else {
            self.turn_label.set_visible(false);
        }

        // Load and display screenshot
        match screenshot_path {
            Some(path) => {
                if path.exists() {
                    match self.load_screenshot(path) {
                        Ok(()) => {
                            self.picture.set_visible(true);
                            self.no_screenshot_label.set_visible(false);
                        }
                        Err(e) => {
                            warn!("Failed to load screenshot: {}", e);
                            self.picture.set_visible(false);
                            self.no_screenshot_label.set_visible(true);
                        }
                    }
                } else {
                    debug!("Screenshot file does not exist: {}", path.display());
                    self.picture.set_visible(false);
                    self.no_screenshot_label.set_visible(true);
                }
            }
            None => {
                self.picture.set_visible(false);
                self.no_screenshot_label.set_visible(true);
            }
        }

        // Position the popup using layer-shell margins
        self.update_position(x, y);

        // Show the window using present() - avoid set_visible() due to gtk4-layer-shell issues
        // See: https://github.com/wmww/gtk4-layer-shell/issues/23
        info!(
            "Popup window presenting (was_visible={}, realized={})",
            self.window.is_visible(),
            self.window.is_realized()
        );
        self.window.present();
        info!(
            "Popup window after present (visible={}, realized={})",
            self.window.is_visible(),
            self.window.is_realized()
        );
    }

    /// Hides the popup.
    pub fn hide(&self) {
        debug!("Hiding opponent board popup");
        // Use set_visible(false) for hiding - this should work even with layer-shell
        self.window.set_visible(false);
    }

    /// Updates the popup position using layer-shell margins.
    ///
    /// On Wayland, we can't set arbitrary window positions. Instead, we use
    /// layer-shell anchoring with margins to position the popup relative to
    /// the monitor edges.
    ///
    /// # Arguments
    /// * `x` - X position (screen coordinates).
    /// * `y` - Y position (screen coordinates).
    pub fn update_position(&self, x: i32, y: i32) {
        // Find the monitor containing this position and calculate relative coordinates
        let (monitor, rel_x, rel_y) = Self::find_monitor_for_position(x, y);

        if let Some(mon) = monitor {
            self.window.set_monitor(&mon);
            let mon_geom = mon.geometry();
            debug!(
                "Popup positioned on monitor {}x{} at ({}, {}) -> margin ({}, {})",
                mon_geom.width(),
                mon_geom.height(),
                x,
                y,
                rel_x,
                rel_y
            );
        } else {
            debug!(
                "No monitor found for position ({}, {}), using raw coordinates",
                x, y
            );
        }

        // Offset the popup slightly to the right/below the cursor so it doesn't
        // immediately disappear when the mouse enters it
        let popup_offset_x = 20;
        let popup_offset_y = 10;

        // Set margins to position the popup (anchored to top-left)
        self.window.set_margin(Edge::Left, rel_x + popup_offset_x);
        self.window.set_margin(Edge::Top, rel_y + popup_offset_y);
    }

    /// Find the monitor containing the given screen coordinates and return
    /// relative coordinates within that monitor.
    fn find_monitor_for_position(x: i32, y: i32) -> (Option<gdk4::Monitor>, i32, i32) {
        let display = match gdk4::Display::default() {
            Some(d) => d,
            None => {
                warn!("No default display, using original coordinates");
                return (None, x, y);
            }
        };

        let monitors = display.monitors();
        let n_monitors = monitors.n_items();

        // Find the monitor that contains this point
        for i in 0..n_monitors {
            if let Some(item) = monitors.item(i)
                && let Ok(monitor) = item.downcast::<gdk4::Monitor>() {
                    let mon_geom = monitor.geometry();

                    // Check if the point is within this monitor
                    let in_x = x >= mon_geom.x() && x < mon_geom.x() + mon_geom.width();
                    let in_y = y >= mon_geom.y() && y < mon_geom.y() + mon_geom.height();

                    if in_x && in_y {
                        // Found the monitor! Calculate relative coordinates
                        let rel_x = x - mon_geom.x();
                        let rel_y = y - mon_geom.y();

                        info!(
                            "Popup cursor at ({},{}) on monitor {} -> relative ({},{})",
                            x, y, i, rel_x, rel_y
                        );

                        return (Some(monitor), rel_x, rel_y);
                    }
                }
        }

        warn!(
            "No monitor found containing ({}, {}), using original coordinates",
            x, y
        );
        (None, x, y)
    }

    /// Loads a screenshot from a file into the picture widget.
    fn load_screenshot(&self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        // Use GFile for loading which is the GTK4 way
        let file = gtk4::gio::File::for_path(path);

        // Load texture from file (GTK4 4.12+ preferred method)
        let texture = Texture::from_file(&file)?;

        // Picture handles scaling automatically via keep_aspect_ratio
        self.picture.set_paintable(Some(&texture));
        Ok(())
    }

    /// Returns whether the popup is currently visible.
    pub fn is_visible(&self) -> bool {
        self.window.is_visible()
    }

    /// Gets the underlying window for additional configuration.
    pub fn window(&self) -> &Window {
        &self.window
    }

    /// Applies CSS styling to the popup.
    pub fn apply_css() -> String {
        r#"
        .opponent-board-popup {
            background-color: rgba(30, 30, 40, 0.95);
            border-radius: 8px;
            border: 2px solid rgba(100, 100, 120, 0.8);
        }

        .opponent-name {
            font-size: 14px;
            font-weight: bold;
            color: #ffffff;
        }

        .opponent-turn {
            font-size: 12px;
            color: #aaaaaa;
        }

        .opponent-board-image {
            border-radius: 4px;
            background-color: rgba(0, 0, 0, 0.3);
        }

        .no-screenshot {
            font-size: 12px;
            color: #888888;
            font-style: italic;
            padding: 60px 20px;
        }
        "#
        .to_string()
    }
}

impl Default for OpponentBoardPopup {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Note: GTK widget tests require GTK to be initialized,
    // which isn't always available in test environments.
    // These tests focus on non-widget functionality.

    #[test]
    fn test_popup_css_generation() {
        let css = OpponentBoardPopup::apply_css();
        assert!(css.contains(".opponent-board-popup"));
        assert!(css.contains(".opponent-name"));
        assert!(css.contains(".opponent-turn"));
        assert!(css.contains(".no-screenshot"));
    }

    #[test]
    fn test_popup_panel_id() {
        assert_eq!(OPPONENT_BOARD_POPUP_ID, "opponent_board_popup");
    }
}
