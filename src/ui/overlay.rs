//! Overlay window implementation using gtk4-layer-shell for Wayland.
//!
//! Creates a transparent, click-through overlay window that displays
//! on top of the game without capturing input.

use gdk4::prelude::SurfaceExt;
use gtk4::prelude::*;
use gtk4::{ApplicationWindow, CssProvider};
use gtk4_layer_shell::{Edge, Layer, LayerShell};

/// Transparent overlay window for displaying panels on top of the game.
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
