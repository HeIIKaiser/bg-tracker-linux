//! GTK4 UI module for the Battlegrounds Tracker overlay system.
//!
//! This module provides:
//! - GTK4 application shell with GtkApplication lifecycle
//! - Wayland overlay window using gtk4-layer-shell
//! - Panel system for organizing UI components
//! - ViewModel infrastructure for cross-thread UI updates

pub mod app;
pub mod composition_viewmodel;
pub mod hero_picking_viewmodel;
pub mod overlay;
pub mod panel;
pub mod panels;
pub mod session_viewmodel;
pub mod viewmodel;

// Re-export main types
pub use app::BgTrackerApp;
pub use composition_viewmodel::{
    CompositionGuideDisplay, CompositionGuidesViewModel, CompositionLoadingState, TierGroup,
};
pub use hero_picking_viewmodel::{
    HeroChoiceDisplay, HeroPickingViewModel, HeroStatsDisplay, LoadingState,
};
pub use overlay::{OverlayManager, OverlayWindow};
pub use panel::{Panel, PanelContainer, PanelPosition};
pub use panels::HeroPickingPanel;
pub use session_viewmodel::SessionViewModel;
pub use viewmodel::{
    CompositionCommand, GameCommand, GameViewModel, HeroPickingCommand, OpponentCommand,
    SessionCommand, UiCommand, UiMessage, WindowCommand,
};
