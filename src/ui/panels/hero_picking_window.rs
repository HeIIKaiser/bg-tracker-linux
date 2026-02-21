//! Hero picking window displaying hero statistics during hero selection.
//!
//! Shows tier ratings, average placement, and pick rates for available
//! hero choices during the Battlegrounds hero selection phase.
//!
//! This is a standalone interactive window (not embedded in the click-through overlay)
//! so users can click to minimize/restore the panel.

use crate::ui::hero_picking_viewmodel::{HeroPickingViewModel, LoadingState};
use gdk4;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, CssProvider, Label, Orientation, Window};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::Duration;

/// Update interval for the hero picking panel (in milliseconds).
const UPDATE_INTERVAL_MS: u64 = 250;

/// Standalone window displaying hero picking statistics.
///
/// Uses layer-shell to appear above the game window. Unlike the main overlay,
/// this window is NOT click-through - users can click to minimize/restore.
///
/// Supports minimize/restore functionality:
/// - Full panel view (default): Shows all hero statistics
/// - Minimized view: Shows a small restore button at top-left of screen
pub struct HeroPickingWindow {
    /// The main panel window showing full hero stats
    window: Window,
    /// Content box for the main panel (kept for potential future direct updates)
    #[allow(dead_code)]
    content_box: GtkBox,
    /// The minimized restore button window
    restore_button_window: Window,
    /// Shared viewmodel
    viewmodel: Arc<RwLock<HeroPickingViewModel>>,
    /// Hash for detecting content changes in main panel (used by timer closure)
    #[allow(dead_code)]
    last_update_hash: Rc<Cell<u64>>,
    /// Hash for detecting minimized state changes (used by timer closure)
    #[allow(dead_code)]
    last_minimized_hash: Rc<Cell<bool>>,
}

impl HeroPickingWindow {
    /// Create a new hero picking window.
    ///
    /// The window starts hidden and should be shown when hero choices are available.
    pub fn new(viewmodel: Arc<RwLock<HeroPickingViewModel>>) -> Self {
        let window = Window::builder()
            .title("Hero Stats")
            .decorated(false)
            .resizable(false)
            .modal(false)
            .default_width(350)
            .default_height(200)
            .build();

        // Initialize layer shell for Wayland overlay support
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-hero-picking");

        // Don't reserve exclusive space
        window.set_exclusive_zone(-1);

        // No keyboard focus needed (but mouse/scroll will work)
        window.set_keyboard_mode(KeyboardMode::None);

        // Position on the top-left of the screen
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Bottom, false);
        window.set_anchor(Edge::Right, false);

        // Margin from edges
        window.set_margin(Edge::Top, 80);
        window.set_margin(Edge::Left, 20);

        window.add_css_class("hero-picking-window");

        // Main container
        let container = GtkBox::new(Orientation::Vertical, 0);
        container.add_css_class("hero-picking-panel");

        // Add fixed header row with title and minimize button
        let header_row = GtkBox::new(Orientation::Horizontal, 8);
        header_row.add_css_class("hero-picking-header-row");

        let header = Label::new(Some("Hero Stats"));
        header.add_css_class("hero-picking-header");
        header.set_hexpand(true);
        header.set_xalign(0.0);
        header_row.append(&header);

        // Minimize button
        let minimize_btn = Label::new(Some("\u{2212}")); // minus sign
        minimize_btn.add_css_class("minimize-button");
        minimize_btn.set_tooltip_text(Some("Minimize"));

        // Make minimize button clickable
        let click_controller = gtk4::GestureClick::new();
        let viewmodel_for_minimize = Arc::clone(&viewmodel);
        click_controller.connect_released(move |_, _, _, _| {
            if let Ok(mut vm) = viewmodel_for_minimize.write() {
                vm.minimize();
            }
        });
        minimize_btn.add_controller(click_controller);

        header_row.append(&minimize_btn);
        container.append(&header_row);

        // Create content box for hero entries (below the fixed header)
        let content_box = GtkBox::new(Orientation::Vertical, 4);
        content_box.add_css_class("hero-picking-content");
        container.append(&content_box);

        window.set_child(Some(&container));

        // Apply custom CSS
        Self::apply_css(&window);

        // Initialize with current viewmodel state
        let initial_hash = Self::compute_state_hash(&viewmodel);
        Self::update_content(&content_box, &viewmodel);

        // Window starts hidden - will be shown when hero choices are available
        window.set_visible(false);

        let last_update_hash = Rc::new(Cell::new(initial_hash));

        // Create the minimized restore button window
        let restore_button_window = Self::create_restore_button_window(Arc::clone(&viewmodel));

        let last_minimized_hash = Rc::new(Cell::new(false));

        // Set up periodic update timer to sync content with viewmodel changes
        let content_box_clone = content_box.clone();
        let viewmodel_clone = Arc::clone(&viewmodel);
        let window_weak = window.downgrade();
        let restore_button_weak = restore_button_window.downgrade();
        let last_hash_clone = Rc::clone(&last_update_hash);
        let last_minimized_clone = Rc::clone(&last_minimized_hash);

        glib::timeout_add_local(Duration::from_millis(UPDATE_INTERVAL_MS), move || {
            // Check if the window still exists
            let Some(main_win) = window_weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let Some(restore_win) = restore_button_weak.upgrade() else {
                return glib::ControlFlow::Break;
            };

            // Check if content state has changed (not visibility)
            let current_hash = Self::compute_state_hash(&viewmodel_clone);
            if current_hash != last_hash_clone.get() {
                Self::update_content(&content_box_clone, &viewmodel_clone);
                last_hash_clone.set(current_hash);
            }

            // Check minimized state and update window visibility accordingly
            let is_minimized = viewmodel_clone
                .read()
                .map(|vm| vm.is_minimized())
                .unwrap_or(false);
            let is_visible = viewmodel_clone
                .read()
                .map(|vm| vm.is_visible())
                .unwrap_or(false);

            if is_minimized != last_minimized_clone.get() {
                // State changed, update window visibility
                if is_visible {
                    if is_minimized {
                        main_win.set_visible(false);
                        restore_win.set_visible(true);
                    } else {
                        main_win.set_visible(true);
                        restore_win.set_visible(false);
                    }
                }
                last_minimized_clone.set(is_minimized);
            }

            // Also sync visibility when viewmodel visibility changes
            if !is_visible {
                main_win.set_visible(false);
                restore_win.set_visible(false);
            }

            glib::ControlFlow::Continue
        });

        Self {
            window,
            content_box,
            restore_button_window,
            viewmodel,
            last_update_hash,
            last_minimized_hash,
        }
    }

    /// Create the minimized restore button window.
    fn create_restore_button_window(viewmodel: Arc<RwLock<HeroPickingViewModel>>) -> Window {
        let window = Window::builder()
            .title("Hero Stats (Minimized)")
            .decorated(false)
            .resizable(false)
            .modal(false)
            .default_width(110)
            .default_height(36)
            .build();

        // Initialize layer shell for Wayland overlay support
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-hero-picking-minimized");

        // Don't reserve exclusive space
        window.set_exclusive_zone(-1);

        // No keyboard focus needed
        window.set_keyboard_mode(KeyboardMode::None);

        // Position on the top-left of the screen (same as main panel)
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Bottom, false);
        window.set_anchor(Edge::Right, false);

        // Margin from edges
        window.set_margin(Edge::Top, 80);
        window.set_margin(Edge::Left, 20);

        window.add_css_class("restore-button-window");

        // Create restore button content
        let button_box = GtkBox::new(Orientation::Horizontal, 6);
        button_box.add_css_class("restore-button-container");

        let icon_label = Label::new(Some("\u{25A1}")); // □ square
        icon_label.add_css_class("restore-button-icon");
        button_box.append(&icon_label);

        let text_label = Label::new(Some("Heroes"));
        text_label.add_css_class("restore-button-text");
        button_box.append(&text_label);

        // Make the button clickable
        let click_controller = gtk4::GestureClick::new();
        click_controller.connect_released(move |_, _, _, _| {
            if let Ok(mut vm) = viewmodel.write() {
                vm.restore();
            }
        });
        button_box.add_controller(click_controller);

        window.set_child(Some(&button_box));

        // Apply CSS for restore button
        Self::apply_restore_button_css(&window);

        // Start hidden
        window.set_visible(false);

        window
    }

    /// Apply CSS styling for the restore button window.
    fn apply_restore_button_css(window: &Window) {
        let css = CssProvider::new();
        css.load_from_string(
            r#"
            .restore-button-window {
                background-color: transparent;
            }

            .restore-button-container {
                background-color: rgba(20, 20, 30, 0.95);
                border-radius: 6px;
                padding: 6px 12px;
                cursor: pointer;
            }

            .restore-button-container:hover {
                background-color: rgba(40, 40, 60, 0.98);
            }

            .restore-button-icon {
                color: #888888;
                font-size: 14px;
            }

            .restore-button-text {
                color: #cccccc;
                font-size: 12px;
                font-weight: 500;
            }
            "#,
        );

        gtk4::style_context_add_provider_for_display(
            &WidgetExt::display(window),
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    /// Show the hero picking window.
    ///
    /// Shows either the full panel or the minimized restore button,
    /// depending on the current minimized state.
    pub fn show(&self) {
        let is_minimized = self
            .viewmodel
            .read()
            .map(|vm| vm.is_minimized())
            .unwrap_or(false);

        if is_minimized {
            self.window.set_visible(false);
            self.restore_button_window.set_visible(true);
        } else {
            self.window.set_visible(true);
            self.restore_button_window.set_visible(false);
        }
    }

    /// Hide the hero picking window (hides both panel and restore button).
    pub fn hide(&self) {
        self.window.set_visible(false);
        self.restore_button_window.set_visible(false);
    }

    /// Check if the window is visible (either panel or restore button).
    pub fn is_visible(&self) -> bool {
        self.window.is_visible() || self.restore_button_window.is_visible()
    }

    /// Set the minimized state and immediately update window visibility.
    ///
    /// This both updates the viewmodel's minimized state and immediately
    /// shows/hides the appropriate windows (main panel or restore button).
    pub fn set_minimized(&self, minimized: bool) {
        if let Ok(mut vm) = self.viewmodel.write() {
            vm.set_minimized(minimized);
            
            // Check if we should be visible at all
            let is_visible = vm.is_visible();
            
            if is_visible {
                if minimized {
                    self.window.set_visible(false);
                    self.restore_button_window.set_visible(true);
                } else {
                    self.window.set_visible(true);
                    self.restore_button_window.set_visible(false);
                }
            }
        }
    }

    /// Update position based on Hearthstone window geometry.
    ///
    /// Positions the hero picking panel at the top-left of the game window.
    ///
    /// # Arguments
    /// * `game_x` - X coordinate of the game window
    /// * `game_y` - Y coordinate of the game window
    /// * `game_width` - Width of the game window (unused, kept for consistency)
    /// * `game_height` - Height of the game window (unused, kept for consistency)
    pub fn update_geometry(&self, game_x: i32, game_y: i32, _game_width: u32, _game_height: u32) {
        tracing::debug!(
            "Updating hero picking position for game window at ({}, {})",
            game_x,
            game_y,
        );

        // Get display - use default display since window may not have a surface yet
        let Some(display) = gdk4::Display::default() else {
            tracing::debug!("No default display available");
            return;
        };
        let monitors = display.monitors();

        // Find the monitor that contains the game window's top-left corner
        for i in 0..monitors.n_items() {
            if let Some(item) = monitors.item(i)
                && let Ok(monitor) = item.downcast::<gdk4::Monitor>()
            {
                let mon_geom = monitor.geometry();

                // Check if game window's top-left is on this monitor
                if game_x >= mon_geom.x()
                    && game_x < mon_geom.x() + mon_geom.width()
                    && game_y >= mon_geom.y()
                    && game_y < mon_geom.y() + mon_geom.height()
                {
                    // Calculate margins relative to monitor edges
                    // Position at top-left of the game window, slightly inward
                    let margin_left = game_x - mon_geom.x() + 20; // 20px inside game window from left
                    let margin_top = game_y - mon_geom.y() + 80; // 80px down from top (below hero portraits)

                    tracing::debug!(
                        "Setting hero picking to monitor {} with margins (top={}, left={})",
                        i,
                        margin_top,
                        margin_left
                    );

                    // Update main panel window
                    self.window.set_monitor(&monitor);
                    self.window.set_margin(Edge::Top, margin_top);
                    self.window.set_margin(Edge::Left, margin_left);

                    // Update restore button window to same position
                    self.restore_button_window.set_monitor(&monitor);
                    self.restore_button_window.set_margin(Edge::Top, margin_top);
                    self.restore_button_window.set_margin(Edge::Left, margin_left);
                    return;
                }
            }
        }

        // Fallback: use absolute margins if we can't find the right monitor
        tracing::debug!("Could not find monitor for game window, using absolute margins");
        self.window.set_margin(Edge::Top, 80);
        self.window.set_margin(Edge::Left, 20);
        self.restore_button_window.set_margin(Edge::Top, 80);
        self.restore_button_window.set_margin(Edge::Left, 20);
    }

    /// Compute a simple hash of the viewmodel state for change detection.
    fn compute_state_hash(viewmodel: &Arc<RwLock<HeroPickingViewModel>>) -> u64 {
        let Ok(vm) = viewmodel.read() else {
            return 0;
        };

        // Simple hash based on key state elements
        let mut hash: u64 = 0;
        hash = hash.wrapping_add(vm.choice_count() as u64);
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(vm.loading_state() as u64);
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(if vm.is_visible() { 1 } else { 0 });
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(if vm.has_stats() { 1 } else { 0 });
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(if vm.has_guides() { 1 } else { 0 });
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(if vm.has_error() { 1 } else { 0 });
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(if vm.is_minimized() { 1 } else { 0 });

        // Include stats and guides in hash
        for choice in vm.choices() {
            if let Some(ref stats) = choice.stats {
                hash = hash.wrapping_mul(31).wrapping_add(stats.tier as u64);
                hash = hash
                    .wrapping_mul(31)
                    .wrapping_add((stats.avg_placement * 100.0) as u64);
            }
            if choice.guide.is_some() {
                hash = hash.wrapping_mul(31).wrapping_add(1);
            }
        }

        hash
    }

    /// Update the content box with current viewmodel state.
    fn update_content(content_box: &GtkBox, viewmodel: &Arc<RwLock<HeroPickingViewModel>>) {
        // Clear existing children
        while let Some(child) = content_box.first_child() {
            content_box.remove(&child);
        }

        let Ok(vm) = viewmodel.read() else {
            return;
        };

        match vm.loading_state() {
            LoadingState::Idle => {
                // Nothing to show
            }
            LoadingState::Loading => {
                Self::show_loading_state(content_box);
            }
            LoadingState::Loaded => {
                Self::show_hero_stats(content_box, &vm);
            }
            LoadingState::Error => {
                Self::show_error_state(content_box, vm.error_message());
            }
        }
    }

    /// Show loading state indicator.
    fn show_loading_state(content_box: &GtkBox) {
        let loading_label = Label::new(Some("Loading stats..."));
        loading_label.add_css_class("hero-picking-loading");
        content_box.append(&loading_label);
    }

    /// Show error state with message.
    fn show_error_state(content_box: &GtkBox, error_message: Option<&str>) {
        let message = error_message.unwrap_or("Stats unavailable");
        let error_label = Label::new(Some(message));
        error_label.add_css_class("hero-picking-error");
        content_box.append(&error_label);
    }

    /// Show hero statistics.
    fn show_hero_stats(content_box: &GtkBox, vm: &HeroPickingViewModel) {
        for choice in vm.choices() {
            let row = Self::create_hero_row(choice);
            content_box.append(&row);
        }
    }

    /// Create a row widget for a single hero choice.
    fn create_hero_row(choice: &crate::ui::hero_picking_viewmodel::HeroChoiceDisplay) -> GtkBox {
        let row = GtkBox::new(Orientation::Vertical, 2);
        row.add_css_class("hero-row");

        // Header row with name and stats/indicator
        let header = GtkBox::new(Orientation::Horizontal, 8);
        header.add_css_class("hero-header");

        if let Some(ref stats) = choice.stats {
            // Tier badge
            let tier_label = Label::new(Some(&format!("[{}]", stats.tier_letter())));
            tier_label.add_css_class("hero-tier");
            tier_label.add_css_class(stats.tier_css_class());
            tier_label.set_width_chars(3);
            header.append(&tier_label);

            // Hero name (truncated if needed)
            let name = if choice.name.len() > 12 {
                format!("{}...", &choice.name[..12])
            } else {
                choice.name.clone()
            };
            let name_label = Label::new(Some(&name));
            name_label.add_css_class("hero-name");
            name_label.set_hexpand(true);
            name_label.set_xalign(0.0);
            name_label.set_width_chars(14);
            header.append(&name_label);

            // Average placement
            let avg_label = Label::new(Some(&format!("{} avg", stats.avg_placement_str())));
            avg_label.add_css_class("hero-avg");
            avg_label.set_width_chars(8);
            header.append(&avg_label);
        } else {
            // No tier stats - just show hero name
            let name_label = Label::new(Some(&choice.name));
            name_label.add_css_class("hero-name");
            name_label.set_hexpand(true);
            name_label.set_xalign(0.0);
            header.append(&name_label);

            // Indicator if guide is available
            if choice.guide.is_some() {
                let guide_indicator = Label::new(Some("[Guide]"));
                guide_indicator.add_css_class("hero-guide-indicator");
                header.append(&guide_indicator);
            } else {
                let no_info = Label::new(Some("--"));
                no_info.add_css_class("hero-no-stats");
                header.append(&no_info);
            }
        }

        row.append(&header);

        // Guide text (if available and no stats)
        if choice.stats.is_none()
            && let Some(ref guide) = choice.guide
        {
            let guide_label = Label::new(Some(guide));
            guide_label.add_css_class("hero-guide-text");
            guide_label.set_xalign(0.0);
            guide_label.set_wrap(true);
            guide_label.set_wrap_mode(gtk4::pango::WrapMode::Word);
            guide_label.set_max_width_chars(50);
            row.append(&guide_label);
        }

        row
    }

    /// Apply CSS styling for the hero picking window.
    fn apply_css(window: &Window) {
        let css = CssProvider::new();
        css.load_from_string(
            r#"
            .hero-picking-window {
                background-color: transparent;
            }

            .hero-picking-panel {
                background-color: rgba(20, 20, 30, 0.85);
                border-radius: 8px;
                padding: 8px;
                min-width: 320px;
                max-width: 400px;
            }

            .hero-picking-header-row {
                padding: 4px 8px;
                margin-bottom: 4px;
            }

            .hero-picking-header {
                color: #ffffff;
                font-weight: bold;
                font-size: 14px;
            }

            .minimize-button {
                color: #888888;
                font-size: 16px;
                font-weight: bold;
                padding: 0 6px;
                cursor: pointer;
            }

            .minimize-button:hover {
                color: #ffffff;
            }

            .hero-picking-content {
                padding: 0 4px;
            }

            .hero-picking-loading {
                color: #aaaaaa;
                font-style: italic;
                padding: 8px;
            }

            .hero-picking-error {
                color: #ff6666;
                padding: 8px;
            }

            .hero-row {
                padding: 2px 4px;
            }

            .hero-tier {
                font-weight: bold;
                font-family: monospace;
            }

            .tier-s {
                color: #ffd700;
            }

            .tier-a {
                color: #44ff44;
            }

            .tier-b {
                color: #4488ff;
            }

            .tier-c {
                color: #ff9944;
            }

            .tier-d {
                color: #ff4444;
            }

            .hero-name {
                color: #ffffff;
            }

            .hero-avg {
                color: #cccccc;
                font-size: 12px;
            }

            .hero-no-stats {
                color: #666666;
            }

            .hero-guide-indicator {
                color: #88ccff;
                font-size: 11px;
            }

            .hero-guide-text {
                color: #aaaaaa;
                font-size: 11px;
                padding-left: 4px;
                margin-top: 2px;
            }

            .hero-header {
                padding: 2px 0;
            }
            "#,
        );

        gtk4::style_context_add_provider_for_display(
            &WidgetExt::display(window),
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}
