//! Composition guides panel displaying Battlegrounds composition strategies.
//!
//! Shows tier-grouped composition guides (Murlocs, Mechs, Dragons, etc.)
//! with strategic information from HSReplay.

use crate::ui::composition_viewmodel::{CompositionGuidesViewModel, CompositionLoadingState};
use crate::ui::panel::Panel;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, CssProvider, Label, Orientation, ScrolledWindow, Widget};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::Duration;

/// Panel ID for the composition guides panel.
pub const COMPOSITION_GUIDES_PANEL_ID: &str = "composition_guides";

/// Update interval for the composition guides panel (in milliseconds).
const UPDATE_INTERVAL_MS: u64 = 250;

/// Panel displaying composition guides.
pub struct CompositionGuidesPanel {
    container: GtkBox,
    content_box: GtkBox,
    viewmodel: Arc<RwLock<CompositionGuidesViewModel>>,
    last_update_hash: Cell<u64>,
}

impl CompositionGuidesPanel {
    /// Create a new composition guides panel.
    pub fn new(viewmodel: Arc<RwLock<CompositionGuidesViewModel>>) -> Self {
        let container = GtkBox::new(Orientation::Vertical, 0);
        container.add_css_class("panel");
        container.add_css_class("composition-guides-panel");

        // Create scrolled window for content
        let scrolled = ScrolledWindow::new();
        scrolled.set_hscrollbar_policy(gtk4::PolicyType::Never);
        scrolled.set_vscrollbar_policy(gtk4::PolicyType::Automatic);
        scrolled.set_min_content_height(200);
        scrolled.set_max_content_height(500);

        // Create content box for composition entries
        let content_box = GtkBox::new(Orientation::Vertical, 4);
        content_box.add_css_class("composition-guides-content");
        scrolled.set_child(Some(&content_box));
        container.append(&scrolled);

        // Apply custom CSS for the composition guides panel
        Self::apply_css(&container);

        // Initialize with current viewmodel state
        let initial_hash = Self::compute_state_hash(&viewmodel);
        Self::update_content(&content_box, &viewmodel);

        // Set initial visibility based on viewmodel state
        let visible = viewmodel.read().map(|vm| vm.is_visible()).unwrap_or(false);
        container.set_visible(visible);

        // Set up periodic update timer to sync with viewmodel changes
        let content_box_clone = content_box.clone();
        let viewmodel_clone = Arc::clone(&viewmodel);
        let container_weak = container.downgrade();
        let last_hash = Cell::new(initial_hash);

        glib::timeout_add_local(Duration::from_millis(UPDATE_INTERVAL_MS), move || {
            // Check if the widget still exists
            let Some(container) = container_weak.upgrade() else {
                return glib::ControlFlow::Break;
            };

            // Additional check: if container has no parent, it's been removed
            if container.parent().is_none() {
                return glib::ControlFlow::Break;
            }

            // Check if state has changed
            let current_hash = Self::compute_state_hash(&viewmodel_clone);
            if current_hash != last_hash.get() {
                Self::update_content(&content_box_clone, &viewmodel_clone);
                last_hash.set(current_hash);

                // Update visibility
                let visible = viewmodel_clone
                    .read()
                    .map(|vm| vm.is_visible())
                    .unwrap_or(false);
                container.set_visible(visible);
            }

            glib::ControlFlow::Continue
        });

        Self {
            container,
            content_box,
            viewmodel,
            last_update_hash: Cell::new(initial_hash),
        }
    }

    /// Compute a simple hash of the viewmodel state for change detection.
    fn compute_state_hash(viewmodel: &Arc<RwLock<CompositionGuidesViewModel>>) -> u64 {
        let Ok(vm) = viewmodel.read() else {
            return 0;
        };

        // Simple hash based on key state elements
        let mut hash: u64 = 0;
        hash = hash.wrapping_add(vm.guide_count() as u64);
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(vm.loading_state() as u64);
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(if vm.is_visible() { 1 } else { 0 });
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(if vm.has_error() { 1 } else { 0 });
        hash = hash
            .wrapping_mul(31)
            .wrapping_add(vm.expanded_id().unwrap_or(0) as u64);

        hash
    }

    /// Update the content box with current viewmodel state.
    fn update_content(content_box: &GtkBox, viewmodel: &Arc<RwLock<CompositionGuidesViewModel>>) {
        // Clear existing children
        while let Some(child) = content_box.first_child() {
            content_box.remove(&child);
        }

        let Ok(vm) = viewmodel.read() else {
            return;
        };

        // Add header
        let header = Label::new(Some("Composition Guides"));
        header.add_css_class("composition-guides-header");
        content_box.append(&header);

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

    /// Apply CSS styling for the composition guides panel.
    fn apply_css(widget: &GtkBox) {
        let css = CssProvider::new();
        css.load_from_string(
            r#"
            .composition-guides-panel {
                background-color: rgba(20, 20, 30, 0.90);
                border-radius: 8px;
                padding: 8px;
                min-width: 350px;
                max-width: 450px;
            }

            .composition-guides-header {
                color: #ffffff;
                font-weight: bold;
                font-size: 14px;
                margin-bottom: 8px;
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
            &widget.display(),
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

impl Panel for CompositionGuidesPanel {
    fn id(&self) -> &str {
        COMPOSITION_GUIDES_PANEL_ID
    }

    fn widget(&self) -> &Widget {
        self.container.upcast_ref()
    }

    fn update(&self) {
        let current_hash = Self::compute_state_hash(&self.viewmodel);

        // Only update if state changed
        if current_hash != self.last_update_hash.get() {
            Self::update_content(&self.content_box, &self.viewmodel);
            self.last_update_hash.set(current_hash);
        }

        // Update visibility
        let visible = self
            .viewmodel
            .read()
            .map(|vm| vm.is_visible())
            .unwrap_or(false);
        self.container.set_visible(visible);
    }
}

/// CSS for composition guides panel (exported for use in main app).
pub fn composition_guides_css() -> &'static str {
    r#"
    .composition-guides-panel {
        background-color: rgba(20, 20, 30, 0.90);
        border-radius: 8px;
        padding: 8px;
        min-width: 350px;
        max-width: 450px;
    }
    "#
}
