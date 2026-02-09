//! Overlay window implementation using gtk4-layer-shell for Wayland.
//!
//! Creates a transparent, click-through overlay window that displays
//! on top of the game without capturing input.
//!
//! # Visibility Strategy
//!
//! Due to known issues with gtk4-layer-shell where `set_visible()` can cause
//! segfaults and surface mapping issues after multiple show/hide cycles
//! (see: https://github.com/wmww/gtk4-layer-shell/issues/23),
//! we use a **destroy and recreate** strategy instead of toggling visibility.
//!
//! When hiding: The window is destroyed via `close()`
//! When showing: A new window is created from scratch
//!
//! This approach is more reliable on Wayland and avoids the problematic
//! GTK surface state management.

use gdk4::prelude::SurfaceExt;
use gtk4::prelude::*;
use gtk4::{ApplicationWindow, CssProvider};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use std::cell::RefCell;
use std::rc::Rc;

/// Manages overlay window lifecycle with destroy/recreate strategy.
///
/// This manager handles the complexities of showing/hiding gtk4-layer-shell
/// windows reliably by destroying and recreating them rather than toggling
/// visibility, which has known issues with Wayland surfaces.
pub struct OverlayManager {
    app: gtk4::Application,
    inner: Rc<RefCell<OverlayManagerInner>>,
}

struct OverlayManagerInner {
    window: Option<ApplicationWindow>,
    child_builder: Option<Box<dyn Fn() -> gtk4::Widget>>,
    is_wayland: bool,
}

impl OverlayManager {
    /// Create a new overlay manager for the given application.
    ///
    /// Returns `None` if not running on a Wayland session.
    pub fn new(app: &gtk4::Application) -> Option<Self> {
        if !Self::is_wayland_session() {
            tracing::warn!("Not running on Wayland - overlay requires Wayland session");
            return None;
        }

        Some(Self {
            app: app.clone(),
            inner: Rc::new(RefCell::new(OverlayManagerInner {
                window: None,
                child_builder: None,
                is_wayland: true,
            })),
        })
    }

    /// Check if running on a Wayland session.
    fn is_wayland_session() -> bool {
        std::env::var("WAYLAND_DISPLAY").is_ok()
            || std::env::var("XDG_SESSION_TYPE")
                .map(|s| s == "wayland")
                .unwrap_or(false)
    }

    /// Set a builder function that creates the child widget.
    ///
    /// This builder is called each time the overlay is shown to create
    /// a fresh widget tree. The builder should return the root widget
    /// to display in the overlay.
    pub fn set_child_builder<F>(&self, builder: F)
    where
        F: Fn() -> gtk4::Widget + 'static,
    {
        let mut inner = self.inner.borrow_mut();
        inner.child_builder = Some(Box::new(builder));
    }

    /// Show the overlay window.
    ///
    /// If the window doesn't exist, creates a new one.
    /// If it already exists, this is a no-op.
    pub fn show(&self) {
        let mut inner = self.inner.borrow_mut();

        if !inner.is_wayland {
            tracing::debug!("Not on Wayland, skipping overlay show");
            return;
        }

        if inner.window.is_some() {
            tracing::debug!("Overlay already visible");
            return;
        }

        tracing::info!("Creating new overlay window");

        let window = Self::create_layer_shell_window(&self.app);

        // Set child if builder is configured
        if let Some(ref builder) = inner.child_builder {
            let child = builder();
            window.set_child(Some(&child));
        }

        window.present();
        inner.window = Some(window);

        tracing::debug!("Overlay window created and presented");
    }

    /// Hide the overlay window.
    ///
    /// Destroys the window completely. A new window will be created
    /// on the next `show()` call.
    pub fn hide(&self) {
        let mut inner = self.inner.borrow_mut();

        if let Some(window) = inner.window.take() {
            tracing::info!("Destroying overlay window");
            window.close();
            tracing::debug!("Overlay window destroyed");
        } else {
            tracing::debug!("Overlay already hidden");
        }
    }

    /// Check if the overlay is currently visible.
    pub fn is_visible(&self) -> bool {
        self.inner.borrow().window.is_some()
    }

    /// Create a new layer-shell window with all the proper configuration.
    fn create_layer_shell_window(app: &gtk4::Application) -> ApplicationWindow {
        let window = ApplicationWindow::builder()
            .application(app)
            .title("Battlegrounds Tracker Overlay")
            .decorated(false)
            .build();

        // Initialize layer shell
        window.init_layer_shell();

        // Set layer to overlay (on top of everything)
        window.set_layer(Layer::Overlay);

        // Anchor to all edges to cover the full screen
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, true);

        // Don't reserve any exclusive space
        window.set_exclusive_zone(-1);

        // Enable keyboard interactivity: None means no keyboard focus
        window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::None);

        // Apply transparent CSS
        Self::apply_transparent_style(&window);

        // Set up click-through behavior after window is realized
        window.connect_realize(|win| {
            Self::make_click_through(win);
        });

        window
    }

    /// Make the window click-through by setting an empty input region.
    fn make_click_through(window: &ApplicationWindow) {
        if let Some(surface) = window.surface() {
            let empty_region = cairo::Region::create();
            surface.set_input_region(&empty_region);
            tracing::debug!("Set empty input region for click-through");
        } else {
            tracing::warn!("Could not get surface for click-through setup");
        }
    }

    /// Apply CSS for transparent background.
    fn apply_transparent_style(window: &ApplicationWindow) {
        let css = CssProvider::new();
        css.load_from_string(
            r"
            window {
                background-color: transparent;
            }
            ",
        );

        gtk4::style_context_add_provider_for_display(
            &WidgetExt::display(window),
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

// Legacy OverlayWindow struct for backwards compatibility during transition
// TODO: Remove this once main.rs is fully migrated to OverlayManager

/// Transparent overlay window for displaying panels on top of the game.
///
/// **DEPRECATED**: Use `OverlayManager` instead for reliable show/hide behavior.
pub struct OverlayWindow {
    window: ApplicationWindow,
}

impl OverlayWindow {
    /// Create a new overlay window for the given application.
    ///
    /// Returns `None` if not running on a Wayland session.
    pub fn new(app: &gtk4::Application) -> Option<Self> {
        // Check for Wayland session
        if !Self::is_wayland_session() {
            tracing::warn!("Not running on Wayland - overlay requires Wayland session");
            return None;
        }

        let window = ApplicationWindow::builder()
            .application(app)
            .title("Battlegrounds Tracker Overlay")
            .decorated(false)
            .build();

        // Initialize layer shell
        window.init_layer_shell();

        // Set layer to overlay (on top of everything)
        window.set_layer(Layer::Overlay);

        // Anchor to all edges to cover the full screen
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, true);

        // Don't reserve any exclusive space
        window.set_exclusive_zone(-1);

        // Enable keyboard interactivity: None means no keyboard focus
        window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::None);

        // Apply transparent CSS
        Self::apply_transparent_style(&window);

        // Set up click-through behavior after window is realized
        // We need to set an empty input region so clicks pass through
        window.connect_realize(|win| {
            Self::make_click_through(win);
        });

        Some(Self { window })
    }

    /// Check if running on a Wayland session.
    fn is_wayland_session() -> bool {
        std::env::var("WAYLAND_DISPLAY").is_ok()
            || std::env::var("XDG_SESSION_TYPE")
                .map(|s| s == "wayland")
                .unwrap_or(false)
    }

    /// Make the window click-through by setting an empty input region.
    ///
    /// This must be called after the window is realized so we have access
    /// to the underlying GDK surface.
    fn make_click_through(window: &ApplicationWindow) {
        if let Some(surface) = window.surface() {
            // Create an empty region - no area will receive input
            let empty_region = cairo::Region::create();
            surface.set_input_region(&empty_region);
            tracing::debug!("Set empty input region for click-through");
        } else {
            tracing::warn!("Could not get surface for click-through setup");
        }
    }

    /// Apply CSS for transparent background.
    fn apply_transparent_style(window: &ApplicationWindow) {
        let css = CssProvider::new();
        css.load_from_string(
            r"
            window {
                background-color: transparent;
            }
            ",
        );

        gtk4::style_context_add_provider_for_display(
            &WidgetExt::display(window),
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    /// Get a reference to the underlying window.
    pub fn window(&self) -> &ApplicationWindow {
        &self.window
    }

    /// Show the overlay window.
    pub fn show(&self) {
        self.window.present();
    }

    /// Hide the overlay window.
    pub fn hide(&self) {
        self.window.set_visible(false);
    }

    /// Set the child widget for the overlay.
    pub fn set_child(&self, child: Option<&impl IsA<gtk4::Widget>>) {
        self.window.set_child(child);
    }
}
