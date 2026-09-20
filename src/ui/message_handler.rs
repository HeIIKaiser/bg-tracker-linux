//! UI Message Handler for routing UiCommand messages to appropriate components.
//!
//! This module extracts the message handling logic from main.rs into a testable,
//! single-responsibility struct. The `UiMessageHandler` receives UiCommand messages
//! from the background thread and dispatches them to the appropriate UI components.
//!
//! Architecture:
//! ```text
//! Tokio Runtime (background)
//!         │
//!         │ async_channel
//!         ▼
//! UiMessageHandler (GTK main thread)
//!         │
//!    ┌────┴────┬────────┬──────────┬──────────┐
//!    ▼         ▼        ▼          ▼          ▼
//! Overlay  HeroWindow  Control  Opponent  Composition
//!                       Bar      List      Window
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, RwLock};

use tracing::{debug, info, warn};

use crate::services::screen_capture::{BoardRegion, ScreenCapture, ScreenshotStorage};
use crate::services::x11_geometry::WindowGeometry;
use crate::ui::panels::CompositionGuidesWindow;
use crate::ui::panels::control_bar::ControlBarWindow;
use crate::ui::panels::hero_picking_window::HeroPickingWindow;
use crate::ui::panels::odds_panel::OddsPanelWindow;
use crate::ui::panels::opponent_board_popup::OpponentBoardPopup;
use crate::ui::panels::opponent_list::{OpponentInfo, OpponentListWindow};
use crate::ui::{
    CompositionCommand, CompositionGuidesViewModel, GameCommand, GameViewModel, HeroPickingCommand,
    HeroPickingViewModel, OddsCommand, OddsViewModel, OpponentCommand, OverlayManager, UiCommand,
    WindowCommand,
};

/// Handles all UiCommand message routing to UI components.
///
/// This struct encapsulates all the state and logic previously spread across
/// the large async closure in main.rs. It provides:
///
/// - Clean separation of concerns (one handler method per command category)
/// - Testable design (state and dependencies are explicit)
/// - Reduced cognitive load (main.rs orchestrates, handler handles)
///
/// # State Management
///
/// The handler tracks two visibility states:
/// - `hs_running`: Whether Hearthstone process is running
/// - `bg_active`: Whether a Battlegrounds game is active
///
/// The overlay is shown only when BOTH conditions are true.
pub struct UiMessageHandler {
    // UI Components
    overlay: Rc<OverlayManager>,
    hero_window: Rc<HeroPickingWindow>,
    composition_window: Rc<CompositionGuidesWindow>,
    control_bar: Rc<ControlBarWindow>,
    opponent_list: Rc<OpponentListWindow>,
    opponent_popup: Rc<OpponentBoardPopup>,
    odds_window: Rc<OddsPanelWindow>,

    // ViewModels
    game_viewmodel: Arc<GameViewModel>,
    hero_viewmodel: Arc<RwLock<HeroPickingViewModel>>,
    composition_viewmodel: Arc<RwLock<CompositionGuidesViewModel>>,
    odds_viewmodel: Arc<RwLock<OddsViewModel>>,

    // Screenshot infrastructure
    screenshot_storage: Rc<RefCell<Option<ScreenshotStorage>>>,
    current_geometry: Rc<RefCell<Option<WindowGeometry>>>,

    // Visibility state
    hs_running: Cell<bool>,
    bg_active: Cell<bool>,
}

impl UiMessageHandler {
    /// Create a new message handler with all required dependencies.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        overlay: Rc<OverlayManager>,
        hero_window: Rc<HeroPickingWindow>,
        composition_window: Rc<CompositionGuidesWindow>,
        control_bar: Rc<ControlBarWindow>,
        opponent_list: Rc<OpponentListWindow>,
        opponent_popup: Rc<OpponentBoardPopup>,
        odds_window: Rc<OddsPanelWindow>,
        game_viewmodel: Arc<GameViewModel>,
        hero_viewmodel: Arc<RwLock<HeroPickingViewModel>>,
        composition_viewmodel: Arc<RwLock<CompositionGuidesViewModel>>,
        odds_viewmodel: Arc<RwLock<OddsViewModel>>,
        screenshot_storage: Rc<RefCell<Option<ScreenshotStorage>>>,
        current_geometry: Rc<RefCell<Option<WindowGeometry>>>,
        hs_running_initial: bool,
    ) -> Self {
        Self {
            overlay,
            hero_window,
            composition_window,
            control_bar,
            opponent_list,
            opponent_popup,
            odds_window,
            game_viewmodel,
            hero_viewmodel,
            composition_viewmodel,
            odds_viewmodel,
            screenshot_storage,
            current_geometry,
            hs_running: Cell::new(hs_running_initial),
            bg_active: Cell::new(false),
        }
    }

    /// Handle a UI command by dispatching to the appropriate handler method.
    ///
    /// This is the main entry point called from the glib message loop.
    pub fn handle(&self, message: UiCommand) {
        debug!("UiMessageHandler received: {:?}", message);

        match &message {
            UiCommand::Window(cmd) => self.handle_window(cmd),
            UiCommand::HeroPicking(cmd) => self.handle_hero_picking(cmd),
            UiCommand::Game(cmd) => self.handle_game(cmd),
            UiCommand::Opponent(cmd) => self.handle_opponent(cmd),
            UiCommand::Composition(cmd) => self.handle_composition(cmd),
            UiCommand::Odds(cmd) => self.handle_odds(cmd),
        }

        // Update the game viewmodel with the message
        self.game_viewmodel.handle_message(&message);
    }

    /// Handle window-related commands (Hearthstone process and geometry).
    fn handle_window(&self, cmd: &WindowCommand) {
        match cmd {
            WindowCommand::HearthstoneRunning => {
                self.hs_running.set(true);
                info!("Hearthstone detected");

                // Only show overlay if BG game is already active (mid-game tracker start)
                if self.bg_active.get() {
                    info!("BG game active - showing overlay");
                    self.overlay.show();
                } else {
                    info!("Waiting for BG game to start");
                }
            }
            WindowCommand::HearthstoneStopped => {
                info!("Hearthstone stopped - hiding overlay");
                self.hs_running.set(false);
                self.bg_active.set(false);
                self.overlay.hide();
                self.control_bar.hide();
                self.update_odds_gate();
                self.odds_window.hide();

                // Hide all UI elements
                self.opponent_popup.hide();
                self.opponent_list.hide();
                self.opponent_list.clear();
                self.hero_window.hide();
                self.composition_window.hide();
                self.odds_window.hide();
                if let Ok(mut vm) = self.odds_viewmodel.write() {
                    vm.on_game_ended();
                }
            }
            WindowCommand::GeometryChanged(geometry) => {
                debug!(
                    "Hearthstone window geometry: x={}, y={}, {}x{}",
                    geometry.x, geometry.y, geometry.width, geometry.height
                );

                // Always update geometry (even when hidden) so it's ready when we show
                self.overlay.update_geometry(Some(*geometry));

                // Track geometry for screenshot capture
                *self.current_geometry.borrow_mut() = Some(*geometry);

                // Update all window positions to match game window
                self.opponent_list.update_geometry(
                    geometry.x,
                    geometry.y,
                    geometry.width,
                    geometry.height,
                );
                self.composition_window.update_geometry(
                    geometry.x,
                    geometry.y,
                    geometry.width,
                    geometry.height,
                );
                self.hero_window.update_geometry(
                    geometry.x,
                    geometry.y,
                    geometry.width,
                    geometry.height,
                );
                self.control_bar.update_geometry(
                    geometry.x,
                    geometry.y,
                    geometry.width,
                    geometry.height,
                );
                self.opponent_popup.set_game_geometry(
                    geometry.x,
                    geometry.y,
                    geometry.width,
                    geometry.height,
                );
                self.odds_window.update_geometry(
                    geometry.x,
                    geometry.y,
                    geometry.width,
                    geometry.height,
                );
            }
            WindowCommand::GeometryLost => {
                debug!("Hearthstone window geometry lost");
                self.overlay.update_geometry(None);
                *self.current_geometry.borrow_mut() = None;
            }
        }
    }

    /// Handle hero picking commands.
    fn handle_hero_picking(&self, cmd: &HeroPickingCommand) {
        match cmd {
            HeroPickingCommand::ChoicesAvailable { choices } => {
                info!("UI: Hero choices available ({} heroes)", choices.len());
                if let Ok(mut vm) = self.hero_viewmodel.write() {
                    vm.set_choices(choices.clone());
                }
            }
            HeroPickingCommand::StatsLoaded { stats } => {
                info!("UI: Hero stats loaded ({} entries)", stats.len());
                if let Ok(mut vm) = self.hero_viewmodel.write() {
                    vm.set_stats(stats.clone());
                    vm.sort_by_placement();
                }
            }
            HeroPickingCommand::GuidesLoaded { guides } => {
                info!("UI: Hero guides loaded ({} entries)", guides.len());
                if let Ok(mut vm) = self.hero_viewmodel.write() {
                    vm.set_guides(guides.clone());
                }
            }
            HeroPickingCommand::DbfIdsResolved { card_id_to_dbf_id } => {
                info!(
                    "UI: Hero DBF IDs resolved ({} entries)",
                    card_id_to_dbf_id.len()
                );
                if let Ok(mut vm) = self.hero_viewmodel.write() {
                    for (card_id, dbf_id) in card_id_to_dbf_id {
                        vm.set_dbf_id_for_card(card_id, *dbf_id);
                    }
                }
            }
            HeroPickingCommand::StatsError { message } => {
                warn!("UI: Hero stats error: {}", message);
                if let Ok(mut vm) = self.hero_viewmodel.write() {
                    vm.set_error(message.clone());
                }
            }
            HeroPickingCommand::Selected { entity_id, card_id } => {
                info!("UI: Hero selected - {} (entity={})", card_id, entity_id);
                if let Ok(mut vm) = self.hero_viewmodel.write() {
                    if vm.is_loading() {
                        info!("UI: Hero selected while loading, marking for delayed selection");
                        vm.on_hero_selected_pending(card_id);
                    } else if vm.on_hero_selected(card_id) {
                        info!("UI: Hero guide updated to show selected hero");
                    } else {
                        warn!("UI: Selected hero {} not found in choices", card_id);
                        vm.clear();
                    }
                }
            }
        }
    }

    /// Handle game lifecycle commands.
    fn handle_game(&self, cmd: &GameCommand) {
        match cmd {
            GameCommand::Started { game_id } => {
                info!("BG game started (game_id={})", game_id);
                self.bg_active.set(true);

                // Reset control bar to default (no guide visible until user toggles)
                self.control_bar.reset_to_default();

                if self.hs_running.get() {
                    info!("Showing overlay for BG game");
                    self.overlay.show();
                    self.control_bar.show();
                }

                // Reset odds panel for the new game
                if let Ok(mut vm) = self.odds_viewmodel.write() {
                    vm.on_game_started();
                }
                if self.hs_running.get() {
                    self.odds_window.show();
                }

                // Initialize screenshot storage for this game session
                if self.screenshot_storage.borrow().is_none() {
                    match ScreenshotStorage::new(game_id) {
                        Ok(storage) => {
                            info!(
                                "Screenshot storage initialized: {}",
                                storage.game_dir().display()
                            );
                            *self.screenshot_storage.borrow_mut() = Some(storage);
                        }
                        Err(e) => {
                            warn!("Failed to create screenshot storage: {}", e);
                        }
                    }
                } else {
                    debug!(
                        "Screenshot storage already initialized, skipping (game_id={})",
                        game_id
                    );
                }
            }
            GameCommand::Ended => {
                info!("BG game ended - hiding overlay");
                self.bg_active.set(false);
                self.overlay.hide();
                self.control_bar.hide();

                // Clean up screenshot storage
                if let Some(mut storage) = self.screenshot_storage.borrow_mut().take() {
                    info!("Cleaning up screenshot storage");
                    storage.cleanup();
                }

                // Hide all game-related UI
                self.opponent_popup.hide();
                self.opponent_list.hide();
                self.opponent_list.clear();
                self.hero_window.hide();
                if let Ok(mut vm) = self.hero_viewmodel.write() {
                    vm.clear();
                }
                self.composition_window.hide();
                self.odds_window.hide();
                if let Ok(mut vm) = self.odds_viewmodel.write() {
                    vm.on_game_ended();
                }
            }
            GameCommand::CatchupComplete {
                turn,
                is_game_active,
                game_id,
            } => {
                info!(
                    "Catchup complete: turn={}, game_active={}, game_id={:?}",
                    turn, is_game_active, game_id
                );

                if *is_game_active {
                    self.bg_active.set(true);
                    self.control_bar.reset_to_default();

                    if self.hs_running.get() {
                        info!("Mid-game start detected - showing overlay");
                        self.overlay.show();
                        self.control_bar.show();
                    }

                    // Mid-game start: set odds phase without assuming combat
                    if let Ok(mut vm) = self.odds_viewmodel.write() {
                        vm.on_game_started();
                    }
                    if self.hs_running.get() {
                        self.odds_window.show();
                    }

                    // Initialize screenshot storage for mid-game catchup
                    if self.screenshot_storage.borrow().is_none() {
                        let storage_game_id = game_id
                            .clone()
                            .unwrap_or_else(ScreenshotStorage::generate_game_id);
                        match ScreenshotStorage::new(&storage_game_id) {
                            Ok(storage) => {
                                info!(
                                    "Screenshot storage initialized (catchup): {}",
                                    storage.game_dir().display()
                                );
                                *self.screenshot_storage.borrow_mut() = Some(storage);
                            }
                            Err(e) => {
                                warn!("Failed to create screenshot storage: {}", e);
                            }
                        }
                    }
                }
            }
            GameCommand::TurnChanged(_) | GameCommand::HeroSelectionStarted => {
                // These are handled by GameViewModel::handle_message
            }
            GameCommand::CombatStarted => {
                if let Ok(mut vm) = self.odds_viewmodel.write() {
                    vm.on_combat_started();
                }
            }
            GameCommand::RecruitStarted => {
                if let Ok(mut vm) = self.odds_viewmodel.write() {
                    vm.on_recruit_started();
                }
            }
        }
    }

    /// Handle combat odds commands.
    fn handle_odds(&self, cmd: &OddsCommand) {
        match cmd {
            OddsCommand::Computed {
                opponent_name,
                win_pct,
                tie_pct,
                loss_pct,
                sims,
            } => {
                info!(
                    "UI: Odds computed vs {}: W {:.1}% / T {:.1}% / L {:.1}% ({} sims)",
                    opponent_name, win_pct, tie_pct, loss_pct, sims
                );
                if let Ok(mut vm) = self.odds_viewmodel.write() {
                    vm.set_result(opponent_name, *win_pct, *tie_pct, *loss_pct, *sims);
                }
            }
            OddsCommand::TransientFailed { .. } => {
                // Silent hide for transient sidecar/mapper failures (ticket 05)
                debug!("UI: Odds transient failure - hiding panel for this combat");
                if let Ok(mut vm) = self.odds_viewmodel.write() {
                    vm.set_transient_failed();
                }
                self.odds_window.hide();
            }
            OddsCommand::SetupFailed { message } => {
                // Surfaced once, not once per combat: skip duplicates.
                if let Ok(vm) = self.odds_viewmodel.read()
                    && vm.is_setup_error()
                {
                    return;
                }
                warn!("UI: Odds setup failure: {}", message);
                if let Ok(mut vm) = self.odds_viewmodel.write() {
                    vm.set_setup_error(message);
                }
            }
        }
    }

    /// Handle opponent tracking commands.
    fn handle_opponent(&self, cmd: &OpponentCommand) {
        match cmd {
            OpponentCommand::CaptureBoard { player_id, turn } => {
                let storage_clone = Rc::clone(&self.screenshot_storage);
                let geometry_clone = Rc::clone(&self.current_geometry);
                let opponent_list_clone = Rc::clone(&self.opponent_list);
                let player_id = *player_id;
                let turn = *turn;

                info!(
                    "Scheduling screenshot capture for opponent {} in 4 seconds",
                    player_id
                );

                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(4000),
                    move || {
                        Self::capture_opponent_board(
                            storage_clone,
                            geometry_clone,
                            opponent_list_clone,
                            player_id,
                            turn,
                        );
                    },
                );
            }
            OpponentCommand::ListUpdated {
                player_numbers,
                player_names,
            } => {
                debug!("Opponent list updated: {:?}", player_numbers);

                let storage_guard = self.screenshot_storage.borrow();
                let opponents: Vec<OpponentInfo> = player_numbers
                    .iter()
                    .enumerate()
                    .map(|(idx, &player_num)| {
                        let name = player_names
                            .get(&player_num)
                            .cloned()
                            .unwrap_or_else(|| format!("Player {}", player_num));

                        let (screenshot_path, screenshot_turn) = storage_guard
                            .as_ref()
                            .map(|s| {
                                (
                                    s.get_opponent_board_path(player_num),
                                    s.get_capture_turn(player_num),
                                )
                            })
                            .unwrap_or((None, None));

                        OpponentInfo {
                            player_number: player_num,
                            display_name: name,
                            hero_card_id: None,
                            screenshot_path,
                            screenshot_turn,
                            leaderboard_place: (idx + 1) as i32,
                            is_eliminated: false,
                        }
                    })
                    .collect();
                drop(storage_guard);

                self.opponent_list.update_opponents(opponents);

                if !player_numbers.is_empty() && self.bg_active.get() {
                    self.opponent_list.show();
                }
            }
            OpponentCommand::HoverEnter {
                player_id,
                cursor_x,
                cursor_y,
            } => {
                debug!(
                    "Hover enter event: player {} at ({}, {})",
                    player_id, cursor_x, cursor_y
                );
            }
            OpponentCommand::HoverLeave => {
                debug!("Hover leave event");
            }
        }
    }

    /// Handle composition guide commands.
    fn handle_composition(&self, cmd: &CompositionCommand) {
        match cmd {
            CompositionCommand::GuidesLoaded { guides } => {
                info!("UI: Composition guides loaded ({} entries)", guides.len());
                if let Ok(mut vm) = self.composition_viewmodel.write() {
                    vm.set_guides(guides.clone());
                }
            }
            CompositionCommand::LoadError { message } => {
                warn!("UI: Composition guides error: {}", message);
                if let Ok(mut vm) = self.composition_viewmodel.write() {
                    vm.set_error(message.clone());
                }
            }
            CompositionCommand::ToggleVisibility => {
                if let Ok(mut vm) = self.composition_viewmodel.write() {
                    vm.toggle_visibility();
                }
            }
            CompositionCommand::ToggleExpanded { id } => {
                if let Ok(mut vm) = self.composition_viewmodel.write() {
                    vm.toggle_expanded(*id);
                }
            }
        }
    }

    /// Capture a screenshot of an opponent's board.
    ///
    /// This is called from a glib timeout after combat starts.
    fn capture_opponent_board(
        storage: Rc<RefCell<Option<ScreenshotStorage>>>,
        geometry: Rc<RefCell<Option<WindowGeometry>>>,
        opponent_list: Rc<OpponentListWindow>,
        player_id: i32,
        turn: u32,
    ) {
        let geometry_guard = geometry.borrow();
        let mut storage_guard = storage.borrow_mut();

        if let (Some(storage), Some(geometry)) = (storage_guard.as_mut(), geometry_guard.as_ref()) {
            let region = BoardRegion::calculate_opponent_board_region(
                geometry.x,
                geometry.y,
                geometry.width,
                geometry.height,
            );
            info!(
                "Capturing opponent {} board: region ({},{}) {}x{}",
                player_id, region.x, region.y, region.width, region.height
            );

            let screen_capture = ScreenCapture::new();
            match screen_capture.capture_region(&region) {
                Ok(image) => match storage.save_opponent_board(player_id, &image, turn) {
                    Ok(path) => {
                        info!(
                            "Saved opponent {} screenshot to {}",
                            player_id,
                            path.display()
                        );
                        opponent_list.update_screenshot(player_id, path, turn);
                    }
                    Err(e) => {
                        warn!("Failed to save opponent {} screenshot: {}", player_id, e);
                    }
                },
                Err(e) => {
                    warn!("Failed to capture opponent {} board: {}", player_id, e);
                }
            }
        } else {
            if storage_guard.is_none() {
                warn!("Screenshot capture requested but storage not initialized");
            }
            if geometry_guard.is_none() {
                warn!("Screenshot capture requested but window geometry unknown");
            }
        }
    }

    /// Get whether Hearthstone is currently running.
    pub fn is_hs_running(&self) -> bool {
        self.hs_running.get()
    }

    /// Update the odds viewmodel's overlay gate (Hearthstone running AND BG
    /// game active). Called from every place that sets `hs_running`/`bg_active`
    /// so the panel's visibility polling uses one consistent gate (Fix 5).
    fn update_odds_gate(&self) {
        let overlay_visible = self.hs_running.get() && self.bg_active.get();
        if let Ok(mut vm) = self.odds_viewmodel.write() {
            vm.set_overlay_visible(overlay_visible);
        }
    }

    /// Get whether a BG game is currently active.
    pub fn is_bg_active(&self) -> bool {
        self.bg_active.get()
    }

    /// Get access to the screenshot storage (for polling timers).
    pub fn screenshot_storage(&self) -> &Rc<RefCell<Option<ScreenshotStorage>>> {
        &self.screenshot_storage
    }

    /// Get access to the opponent list window (for polling timers).
    pub fn opponent_list(&self) -> &Rc<OpponentListWindow> {
        &self.opponent_list
    }

    /// Get access to the opponent popup (for polling timers).
    pub fn opponent_popup(&self) -> &Rc<OpponentBoardPopup> {
        &self.opponent_popup
    }

    /// Get access to the control bar (for polling timers).
    pub fn control_bar(&self) -> &Rc<ControlBarWindow> {
        &self.control_bar
    }

    /// Get access to the hero window (for polling timers).
    pub fn hero_window(&self) -> &Rc<HeroPickingWindow> {
        &self.hero_window
    }

    /// Get access to the composition window (for polling timers).
    pub fn composition_window(&self) -> &Rc<CompositionGuidesWindow> {
        &self.composition_window
    }

    /// Get access to the odds window (for polling timers / tests).
    pub fn odds_window(&self) -> &Rc<OddsPanelWindow> {
        &self.odds_window
    }
}
