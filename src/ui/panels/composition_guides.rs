//! Composition guides window displaying Battlegrounds composition strategies.
//!
//! Shows tier-grouped composition guides (Murlocs, Mechs, Dragons, etc.)
//! with strategic information from HSReplay.
//!
//! This is a standalone interactive window (not embedded in the click-through overlay)
//! so users can scroll and click to expand composition details.

use crate::ui::composition_viewmodel::{CompositionGuidesViewModel, CompositionLoadingState};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, CssProvider, Label, Orientation, ScrolledWindow, Window};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::Duration;

/// Panel ID for the composition guides panel.
pub const COMPOSITION_GUIDES_PANEL_ID: &str = "composition_guides";

/// Update interval for the composition guides panel (in milliseconds).
const UPDATE_INTERVAL_MS: u64 = 250;

/// Standalone window displaying composition guides.
///
/// Uses layer-shell to appear above the game window. Unlike the main overlay,
/// this window is NOT click-through - users can scroll and click to expand guides.
///
/// Supports minimize/restore functionality:
/// - Full panel view (default): Shows all composition guides
/// - Minimized view: Shows a small restore button at bottom of screen
pub struct CompositionGuidesWindow {
    /// The main panel window showing full guides
    window: Window,
    /// Content box for the main panel
    content_box: GtkBox,
    /// The minimized restore button window
    restore_button_window: Window,
    /// Shared viewmodel
    viewmodel: Arc<RwLock<CompositionGuidesViewModel>>,
    /// Hash for detecting content changes in main panel
    last_update_hash: Rc<Cell<u64>>,
    /// Hash for detecting minimized state changes (used in closure, hence allow dead_code)
    #[allow(dead_code)]
    last_minimized_hash: Rc<Cell<bool>>,
}

impl CompositionGuidesWindow {
    /// Create a new composition guides window.
    ///
    /// The window starts hidden and should be shown when guides are loaded.
    pub fn new(viewmodel: Arc<RwLock<CompositionGuidesViewModel>>) -> Self {
        let window = Window::builder()
            .title("Composition Guides")
            .decorated(false)
            .resizable(false)
            .modal(false)
            .default_width(400)
            .default_height(500)
            .build();

        // Initialize layer shell for Wayland overlay support
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-compositions");

        // Don't reserve exclusive space
        window.set_exclusive_zone(-1);

        // No keyboard focus needed (but mouse/scroll will work)
        window.set_keyboard_mode(KeyboardMode::None);

        // Position on the bottom-right of the screen
        window.set_anchor(Edge::Top, false);
        window.set_anchor(Edge::Left, false);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Right, true);

        // Margin from edges
        window.set_margin(Edge::Bottom, 20);
        window.set_margin(Edge::Right, 20);

        window.add_css_class("composition-guides-window");

        // Main container
        let container = GtkBox::new(Orientation::Vertical, 0);
        container.add_css_class("composition-guides-panel");

        // Add fixed header row with title and minimize button (outside scroll area)
        let header_row = GtkBox::new(Orientation::Horizontal, 8);
        header_row.add_css_class("composition-guides-header-row");

        let header = Label::new(Some("Composition Guides"));
        header.add_css_class("composition-guides-header");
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

        // Create scrolled window for content (below the fixed header)
        // Use External policy to hide scrollbar completely while keeping scroll functionality
        // This prevents the scrollbar from absorbing clicks
        let scrolled = ScrolledWindow::new();
        scrolled.set_hscrollbar_policy(gtk4::PolicyType::External);
        scrolled.set_vscrollbar_policy(gtk4::PolicyType::External);
        scrolled.set_min_content_height(200);
        scrolled.set_max_content_height(450);
        scrolled.set_propagate_natural_height(true);
        scrolled.set_vexpand(true);

        // Create content box for composition entries (scrollable)
        let content_box = GtkBox::new(Orientation::Vertical, 4);
        content_box.add_css_class("composition-guides-content");
        scrolled.set_child(Some(&content_box));
        container.append(&scrolled);

        window.set_child(Some(&container));

        // Apply custom CSS
        Self::apply_css(&window);

        // Initialize with current viewmodel state
        let initial_hash = Self::compute_state_hash(&viewmodel);
        Self::update_content(&content_box, &viewmodel);

        // Window starts hidden - will be shown by main.rs when BG game starts
        window.set_visible(false);

        let last_update_hash = Rc::new(Cell::new(initial_hash));

        // Create the minimized restore button window
        let restore_button_window = Self::create_restore_button_window(Arc::clone(&viewmodel));

        let last_minimized_hash = Rc::new(Cell::new(false));

        // Set up periodic update timer to sync content with viewmodel changes
        // Note: Visibility is controlled externally via show()/hide(), not by viewmodel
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
    fn create_restore_button_window(viewmodel: Arc<RwLock<CompositionGuidesViewModel>>) -> Window {
        let window = Window::builder()
            .title("Composition Guides (Minimized)")
            .decorated(false)
            .resizable(false)
            .modal(false)
            .default_width(120)
            .default_height(36)
            .build();

        // Initialize layer shell for Wayland overlay support
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("battlegrounds-tracker-compositions-minimized");

        // Don't reserve exclusive space
        window.set_exclusive_zone(-1);

        // No keyboard focus needed
        window.set_keyboard_mode(KeyboardMode::None);

        // Position on the bottom-right of the screen (same as main panel)
        window.set_anchor(Edge::Top, false);
        window.set_anchor(Edge::Left, false);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Right, true);

        // Margin from edges
        window.set_margin(Edge::Bottom, 20);
        window.set_margin(Edge::Right, 20);

        window.add_css_class("restore-button-window");

        // Create restore button content
        let button_box = GtkBox::new(Orientation::Horizontal, 6);
        button_box.add_css_class("restore-button-container");

        let icon_label = Label::new(Some("▢"));
        icon_label.add_css_class("restore-button-icon");
        button_box.append(&icon_label);

        let text_label = Label::new(Some("Guides"));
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

    /// Show the composition guides window.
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

    /// Hide the composition guides window (hides both panel and restore button).
    pub fn hide(&self) {
        self.window.set_visible(false);
        self.restore_button_window.set_visible(false);
    }

    /// Check if the window is visible (either panel or restore button).
    pub fn is_visible(&self) -> bool {
        self.window.is_visible() || self.restore_button_window.is_visible()
    }

    /// Toggle window visibility.
    pub fn toggle_visibility(&self) {
        if self.is_visible() {
            self.hide();
        } else {
            self.show();
        }
    }

    /// Update position based on Hearthstone window geometry.
    ///
    /// Positions the composition guides on the bottom-right of the game window.
    ///
    /// # Arguments
    /// * `game_x` - X coordinate of the game window
    /// * `game_y` - Y coordinate of the game window
    /// * `game_width` - Width of the game window
    /// * `game_height` - Height of the game window
    pub fn update_geometry(&self, game_x: i32, game_y: i32, game_width: u32, game_height: u32) {
        tracing::debug!(
            "Updating composition guides position for game window at ({}, {}) size {}x{}",
            game_x,
            game_y,
            game_width,
            game_height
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
                    // Position at bottom-right of the game window, slightly inward
                    let game_right = game_x + game_width as i32;
                    let game_bottom = game_y + game_height as i32;
                    let monitor_right = mon_geom.x() + mon_geom.width();
                    let monitor_bottom = mon_geom.y() + mon_geom.height();
                    let margin_right = monitor_right - game_right + 20; // 20px inside game window from right
                    let margin_bottom = monitor_bottom - game_bottom + 20; // 20px inside game window from bottom

                    tracing::debug!(
                        "Setting composition guides to monitor {} with margins (bottom={}, right={})",
                        i,
                        margin_bottom,
                        margin_right
                    );

                    // Update main panel window
                    self.window.set_monitor(&monitor);
                    self.window.set_margin(Edge::Bottom, margin_bottom);
                    self.window.set_margin(Edge::Right, margin_right);

                    // Update restore button window to same position
                    self.restore_button_window.set_monitor(&monitor);
                    self.restore_button_window
                        .set_margin(Edge::Bottom, margin_bottom);
                    self.restore_button_window
                        .set_margin(Edge::Right, margin_right);
                    return;
                }
            }
        }

        // Fallback: use absolute margins if we can't find the right monitor
        tracing::debug!("Could not find monitor for game window, using absolute margins");
        self.window.set_margin(Edge::Bottom, 20);
        self.window.set_margin(Edge::Right, 20);
        self.restore_button_window.set_margin(Edge::Bottom, 20);
        self.restore_button_window.set_margin(Edge::Right, 20);
    }

    /// Force update the window content (does not affect visibility).
    pub fn update(&self) {
        let current_hash = Self::compute_state_hash(&self.viewmodel);

        // Only update if state changed
        if current_hash != self.last_update_hash.get() {
            Self::update_content(&self.content_box, &self.viewmodel);
            self.last_update_hash.set(current_hash);
        }
    }

    /// Compute a simple hash of the viewmodel state for change detection.
    /// Note: Visibility is not included as it's controlled externally.
    fn compute_state_hash(viewmodel: &Arc<RwLock<CompositionGuidesViewModel>>) -> u64 {
        let Ok(vm) = viewmodel.read() else {
            return 0;
        };

        // Simple hash based on key content elements (not visibility)
        let mut hash: u64 = 0;
        hash = hash.wrapping_add(vm.guide_count() as u64);
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(vm.loading_state() as u64);
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(if vm.has_error() { 1 } else { 0 });
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(vm.expanded_id().unwrap_or(0) as u64);
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(if vm.is_minimized() { 1 } else { 0 });

        hash
    }

    /// Update the content box with current viewmodel state.
    /// Note: The header with minimize button is fixed outside the scroll area,
    /// so this only updates the scrollable content (guides list).
    fn update_content(content_box: &GtkBox, viewmodel: &Arc<RwLock<CompositionGuidesViewModel>>) {
        // Clear existing children
        while let Some(child) = content_box.first_child() {
            content_box.remove(&child);
        }

        let Ok(vm) = viewmodel.read() else {
            return;
        };

        match vm.loading_state() {
            CompositionLoadingState::Idle => {
                Self::show_idle_state(content_box);
            }
            CompositionLoadingState::Loading => {
                Self::show_loading_state(content_box);
            }
            CompositionLoadingState::Loaded => {
                Self::show_guides(content_box, &vm, Arc::clone(viewmodel));
            }
            CompositionLoadingState::Error => {
                Self::show_error_state(content_box, vm.error_message());
            }
        }
    }

    /// Show idle state (not yet loaded).
    fn show_idle_state(content_box: &GtkBox) {
        let idle_label = Label::new(Some("Guides not loaded"));
        idle_label.add_css_class("composition-guides-idle");
        content_box.append(&idle_label);
    }

    /// Show loading state indicator.
    fn show_loading_state(content_box: &GtkBox) {
        let loading_label = Label::new(Some("Loading guides..."));
        loading_label.add_css_class("composition-guides-loading");
        content_box.append(&loading_label);
    }

    /// Show error state with message.
    fn show_error_state(content_box: &GtkBox, error_message: Option<&str>) {
        let message = error_message.unwrap_or("Failed to load guides");
        let error_label = Label::new(Some(message));
        error_label.add_css_class("composition-guides-error");
        content_box.append(&error_label);
    }

    /// Show composition guides grouped by tier.
    fn show_guides(
        content_box: &GtkBox,
        vm: &CompositionGuidesViewModel,
        viewmodel: Arc<RwLock<CompositionGuidesViewModel>>,
    ) {
        if !vm.has_guides() {
            let empty_label = Label::new(Some("No guides available"));
            empty_label.add_css_class("composition-guides-empty");
            content_box.append(&empty_label);
            return;
        }

        // Show tier groups
        for tier_group in vm.tier_groups() {
            // Tier header
            let tier_header = GtkBox::new(Orientation::Horizontal, 4);
            tier_header.add_css_class("tier-header");

            let tier_badge = Label::new(Some(&format!("{} Tier", tier_group.tier_letter)));
            tier_badge.add_css_class("tier-badge");
            tier_badge.add_css_class(tier_group.tier_css_class());
            tier_header.append(&tier_badge);

            let count_label = Label::new(Some(&format!("({})", tier_group.compositions.len())));
            count_label.add_css_class("tier-count");
            tier_header.append(&count_label);

            content_box.append(&tier_header);

            // Compositions in this tier
            for comp in &tier_group.compositions {
                let row = Self::create_composition_row(
                    comp,
                    vm.is_expanded(comp.id),
                    Arc::clone(&viewmodel),
                );
                content_box.append(&row);
            }
        }
    }

    /// Create a row widget for a single composition.
    fn create_composition_row(
        comp: &crate::ui::composition_viewmodel::CompositionGuideDisplay,
        is_expanded: bool,
        viewmodel: Arc<RwLock<CompositionGuidesViewModel>>,
    ) -> GtkBox {
        let row = GtkBox::new(Orientation::Vertical, 2);
        row.add_css_class("composition-row");
        if is_expanded {
            row.add_css_class("expanded");
        }

        // Header row (clickable)
        let header = GtkBox::new(Orientation::Horizontal, 8);
        header.add_css_class("composition-header");

        // Tier badge
        let tier_label = Label::new(Some(&format!("[{}]", comp.tier_letter)));
        tier_label.add_css_class("composition-tier");
        tier_label.add_css_class(comp.tier_css_class());
        tier_label.set_width_chars(3);
        header.append(&tier_label);

        // Composition name
        let name_label = Label::new(Some(&comp.name));
        name_label.add_css_class("composition-name");
        name_label.set_hexpand(true);
        name_label.set_xalign(0.0);
        header.append(&name_label);

        // Tribe
        let tribe_label = Label::new(Some(&comp.tribe));
        tribe_label.add_css_class("composition-tribe");
        header.append(&tribe_label);

        // Difficulty
        let diff_label = Label::new(Some(&comp.difficulty));
        diff_label.add_css_class("composition-difficulty");
        diff_label.add_css_class(&format!("difficulty-{}", comp.difficulty.to_lowercase()));
        header.append(&diff_label);

        // Expand indicator
        let expand_indicator = Label::new(Some(if is_expanded { "▼" } else { "▶" }));
        expand_indicator.add_css_class("expand-indicator");
        header.append(&expand_indicator);

        row.append(&header);

        // Make header clickable
        let click_controller = gtk4::GestureClick::new();
        let comp_id = comp.id;
        click_controller.connect_released(move |_, _, _, _| {
            if let Ok(mut vm) = viewmodel.write() {
                vm.toggle_expanded(comp_id);
            }
        });
        header.add_controller(click_controller);

        // Expanded content (if expanded)
        if is_expanded {
            let details = GtkBox::new(Orientation::Vertical, 4);
            details.add_css_class("composition-details");

            // Summary
            if !comp.summary.is_empty() {
                let summary_label = Label::new(Some(&comp.summary));
                summary_label.add_css_class("composition-summary");
                summary_label.set_xalign(0.0);
                summary_label.set_wrap(true);
                summary_label.set_wrap_mode(gtk4::pango::WrapMode::Word);
                details.append(&summary_label);
            }

            // How to play
            if !comp.how_to_play.is_empty() {
                let section = Self::create_section("How to Play", &comp.how_to_play);
                details.append(&section);
            }

            // When to commit
            if !comp.when_to_commit.is_empty() {
                let section = Self::create_section("When to Commit", &comp.when_to_commit);
                details.append(&section);
            }

            // Common enablers
            if !comp.common_enablers.is_empty() {
                let section = Self::create_section("Enablers", &comp.common_enablers);
                details.append(&section);
            }

            row.append(&details);
        }

        row
    }

    /// Create a section with title and content.
    fn create_section(title: &str, content: &str) -> GtkBox {
        let section = GtkBox::new(Orientation::Vertical, 2);
        section.add_css_class("guide-section");

        let title_label = Label::new(Some(title));
        title_label.add_css_class("section-title");
        title_label.set_xalign(0.0);
        section.append(&title_label);

        let content_label = Label::new(Some(content));
        content_label.add_css_class("section-content");
        content_label.set_xalign(0.0);
        content_label.set_wrap(true);
        content_label.set_wrap_mode(gtk4::pango::WrapMode::Word);
        content_label.set_max_width_chars(60);
        section.append(&content_label);

        section
    }

    /// Apply CSS styling for the composition guides window.
    fn apply_css(window: &Window) {
        let css = CssProvider::new();
        css.load_from_string(
            r#"
            .composition-guides-window {
                background-color: transparent;
            }

            .composition-guides-panel {
                background-color: rgba(20, 20, 30, 0.95);
                border-radius: 8px;
                padding: 8px;
                min-width: 380px;
                max-width: 450px;
            }

            .composition-guides-header-row {
                margin-bottom: 8px;
            }

            .composition-guides-header {
                color: #ffffff;
                font-weight: bold;
                font-size: 14px;
            }

            .minimize-button {
                color: #888888;
                font-size: 16px;
                font-weight: bold;
                padding: 2px 8px;
                border-radius: 4px;
                background-color: rgba(255, 255, 255, 0.05);
            }

            .minimize-button:hover {
                color: #ffffff;
                background-color: rgba(255, 255, 255, 0.15);
            }

            .composition-guides-loading,
            .composition-guides-idle {
                color: #aaaaaa;
                font-style: italic;
            }

            .composition-guides-error {
                color: #ff6666;
            }

            .composition-guides-empty {
                color: #888888;
            }

            .tier-header {
                margin-top: 8px;
                margin-bottom: 4px;
                padding: 2px 4px;
                border-bottom: 1px solid rgba(255, 255, 255, 0.1);
            }

            .tier-badge {
                font-weight: bold;
                font-size: 13px;
            }

            .tier-count {
                color: #888888;
                font-size: 11px;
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

            .composition-row {
                padding: 4px 8px;
                margin: 2px 0;
                border-radius: 4px;
                background-color: rgba(255, 255, 255, 0.03);
            }

            .composition-row:hover {
                background-color: rgba(255, 255, 255, 0.08);
            }

            .composition-row.expanded {
                background-color: rgba(255, 255, 255, 0.06);
            }

            .composition-header {
                padding: 2px 0;
                cursor: pointer;
            }

            .composition-tier {
                font-weight: bold;
                font-family: monospace;
            }

            .composition-name {
                color: #ffffff;
                font-weight: 500;
            }

            .composition-tribe {
                color: #88aacc;
                font-size: 11px;
            }

            .composition-difficulty {
                font-size: 10px;
                padding: 1px 4px;
                border-radius: 3px;
            }

            .difficulty-easy {
                color: #44ff44;
                background-color: rgba(68, 255, 68, 0.1);
            }

            .difficulty-medium {
                color: #ffaa00;
                background-color: rgba(255, 170, 0, 0.1);
            }

            .difficulty-hard {
                color: #ff4444;
                background-color: rgba(255, 68, 68, 0.1);
            }

            .expand-indicator {
                color: #666666;
                font-size: 10px;
            }

            .composition-details {
                padding: 8px 4px 4px 12px;
                border-left: 2px solid rgba(255, 255, 255, 0.1);
                margin-left: 8px;
                margin-top: 4px;
            }

            .composition-summary {
                color: #cccccc;
                font-size: 12px;
                margin-bottom: 8px;
            }

            .guide-section {
                margin-bottom: 6px;
            }

            .section-title {
                color: #aaaacc;
                font-weight: 600;
                font-size: 11px;
                text-transform: uppercase;
            }

            .section-content {
                color: #bbbbbb;
                font-size: 11px;
                padding-left: 4px;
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
