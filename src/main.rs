//! Battlegrounds Tracker - Main Entry Point
//!
//! A native Linux application for tracking Hearthstone Battlegrounds games.
//!
//! Architecture:
//! - GTK4 runs on the main thread (owns the glib main loop)
//! - Tokio runtime runs on a background thread for async log processing
//! - UI updates are sent via async-channel from tokio to GTK4

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use anyhow::Result;
use gtk4::glib;
use gtk4::prelude::*;
use tracing::{debug, info, warn};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use battlegrounds_tracker::LogEvent;
use battlegrounds_tracker::core::game_state::{BgPhase, BgPlayer, GameState};
use battlegrounds_tracker::core::game_tag::GameTag;
use battlegrounds_tracker::data::cards::CardDatabase;
use battlegrounds_tracker::services::api::hsreplay::HSReplayClient;
use battlegrounds_tracker::services::log_parser::{HeroChoice, LogParser};
use battlegrounds_tracker::services::log_watcher::LogWatcher;

use battlegrounds_tracker::services::screen_capture::{BoardRegion, ScreenCapture, ScreenshotStorage};
use battlegrounds_tracker::services::window_detector::{
    WindowDetector, WindowDetectorEvent, is_hearthstone_running,
};
use battlegrounds_tracker::ui::panels::opponent_board_popup::OpponentBoardPopup;
use battlegrounds_tracker::ui::panels::opponent_list::{OpponentInfo, OpponentListWindow};
use battlegrounds_tracker::ui::hero_picking_viewmodel::HeroStatsDisplay;
use battlegrounds_tracker::ui::panels::hero_picking::HeroPickingPanel;
use battlegrounds_tracker::ui::panels::turn_counter::TurnCounterPanel;
use battlegrounds_tracker::ui::{
    BgTrackerApp, GameViewModel, HeroPickingViewModel, OverlayManager, PanelContainer,
    PanelPosition, UiMessage,
};
use std::sync::RwLock;

fn main() -> glib::ExitCode {
    // Initialize logging to both stdout and file
    let logs_dir = std::path::Path::new("logs");
    if !logs_dir.exists() {
        let _ = std::fs::create_dir_all(logs_dir);
    }

    let log_file = File::create("logs/tracker.log").expect("Failed to create log file");

    // Create a layer for stdout
    let stdout_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_thread_ids(false)
        .with_file(false)
        .with_line_number(false)
        .with_writer(std::io::stdout);

    // Create a layer for the log file
    let file_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_thread_ids(false)
        .with_file(false)
        .with_line_number(false)
        .with_ansi(false) // No ANSI colors in file
        .with_writer(log_file);

    tracing_subscriber::registry()
        .with(tracing_subscriber::filter::LevelFilter::DEBUG)
        .with(stdout_layer)
        .with(file_layer)
        .init();

    info!("Battlegrounds Tracker starting...");

    // Determine log path from args or use default
    let log_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(LogWatcher::default_log_path);

    info!("Will watch log file: {:?}", log_path);

    // Create shared viewmodels
    let viewmodel = Arc::new(GameViewModel::new());
    let hero_picking_viewmodel = Arc::new(RwLock::new(HeroPickingViewModel::new()));

    // Create async channel for UI updates
    let (tx, rx) = battlegrounds_tracker::ui::viewmodel::create_ui_channel();

    // Clone tx for window detector
    let window_tx = tx.clone();

    // Spawn tokio runtime on a background thread
    let _bg_thread = thread::spawn(move || {
        // Create a new tokio runtime for this thread
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("Failed to create tokio runtime");

        rt.block_on(async move {
            // Spawn window detector as independent task
            let window_detector = WindowDetector::new();
            let window_rx = window_detector.watch();

            // Forward window detector events to UI channel (runs independently)
            let window_tx_clone = window_tx.clone();
            let window_forwarder = tokio::spawn(async move {
                while let Ok(event) = window_rx.recv().await {
                    let ui_message = match event {
                        WindowDetectorEvent::HearthstoneRunning => UiMessage::HearthstoneRunning,
                        WindowDetectorEvent::HearthstoneStopped => UiMessage::HearthstoneStopped,
                        WindowDetectorEvent::GeometryChanged(geometry) => {
                            UiMessage::GeometryChanged(geometry)
                        }
                        WindowDetectorEvent::GeometryLost => UiMessage::GeometryLost,
                    };
                    if window_tx_clone.send(ui_message).await.is_err() {
                        break; // UI channel closed
                    }
                }
                debug!("Window detector forwarding loop ended");
            });

            // Run log watcher as independent task
            let log_watcher = tokio::spawn(async move {
                if let Err(e) = run_log_watcher(log_path, tx).await {
                    warn!("Log watcher error: {}", e);
                }
            });

            // Wait for both tasks to complete (they should run indefinitely)
            let (window_result, log_result) = tokio::join!(window_forwarder, log_watcher);
            if let Err(e) = window_result {
                warn!("Window forwarder task panicked: {}", e);
            }
            if let Err(e) = log_result {
                warn!("Log watcher task panicked: {}", e);
            }
            debug!("Background tasks ended");
        });
    });

    // Create and run the GTK4 application
    let app = BgTrackerApp::new();

    // Clone viewmodel for startup handler
    let startup_viewmodel = Arc::clone(&viewmodel);

    // Store the hold guard to keep the application alive
    // Using a thread-local because the guard needs to live for the app's lifetime
    thread_local! {
        static HOLD_GUARD: std::cell::RefCell<Option<gtk4::gio::ApplicationHoldGuard>> =
            const { std::cell::RefCell::new(None) };
    }

    app.connect_startup(move |gtk_app| {
        info!("GTK4 application startup");
        // Load CSS for panels
        load_panel_css();
        // Viewmodel is ready
        debug!("Viewmodel initialized: turn={}", startup_viewmodel.turn());

        // Keep the application running even when no windows are open.
        // This is essential for our use case where the overlay is hidden
        // when Hearthstone is not running, but we still want to monitor
        // for when it starts.
        let guard = gtk_app.hold();
        HOLD_GUARD.with(|g| {
            *g.borrow_mut() = Some(guard);
        });
    });

    // Clone viewmodels for activate handler
    let activate_viewmodel = Arc::clone(&viewmodel);
    let activate_hero_vm = Arc::clone(&hero_picking_viewmodel);

    app.connect_activate(move |gtk_app| {
        info!("GTK4 application activate");

        // Create overlay manager (uses destroy/recreate strategy for reliability)
        let overlay_manager = match OverlayManager::new(gtk_app) {
            Some(m) => std::rc::Rc::new(m),
            None => {
                warn!("Could not create overlay (requires Wayland). Running in headless mode.");
                return;
            }
        };

        // Clone viewmodels for the child builder closure
        let builder_viewmodel = Arc::clone(&activate_viewmodel);
        let builder_hero_vm = Arc::clone(&activate_hero_vm);

        // Set up the child builder that creates panel container on demand
        overlay_manager.set_child_builder(move || {
            // Create panel container
            let mut panel_container = PanelContainer::new();

            // Create and register turn counter panel (top-right corner)
            let turn_panel = TurnCounterPanel::new(Arc::clone(&builder_viewmodel));
            panel_container.register(turn_panel, PanelPosition::TopRight);

            // Create and register hero picking panel (top-left corner)
            let hero_panel = HeroPickingPanel::new(Arc::clone(&builder_hero_vm));
            panel_container.register(hero_panel, PanelPosition::TopLeft);

            // Return the container widget
            // Note: We need to store the container somewhere to keep it alive
            // and allow updates. Using a static/thread-local for now.
            panel_container.widget().clone().upcast()
        });

        // BG-only overlay visibility state tracking
        // Overlay is only shown when BOTH conditions are true:
        // 1. Hearthstone is running (hs_running)
        // 2. A Battlegrounds game is active (bg_active)
        // This prevents the overlay from appearing in menus and non-BG game modes.
        let hs_running_initial = is_hearthstone_running();
        info!(
            "Initial state: Hearthstone {}",
            if hs_running_initial { "running" } else { "not running" }
        );
        // Overlay starts hidden - will be shown when BG game starts (via CatchupComplete or GameStarted)

        // Clone for the message handler closure
        let handler_viewmodel = Arc::clone(&activate_viewmodel);
        let handler_hero_vm = Arc::clone(&activate_hero_vm);
        let handler_overlay = std::rc::Rc::clone(&overlay_manager);

        // Set up message receiver in the glib main context
        let rx_clone = rx.clone();
        glib::spawn_future_local(async move {
            // State tracking for BG-only overlay visibility
            let mut hs_running = hs_running_initial;
            let mut bg_active = false;

            // Screenshot capture infrastructure for opponent board tracking
            // Using Rc<RefCell<>> to allow delayed captures via glib::timeout
            use std::cell::RefCell;
            use std::rc::Rc;
            let screenshot_storage: Rc<RefCell<Option<ScreenshotStorage>>> = Rc::new(RefCell::new(None));
            let current_geometry: Rc<RefCell<Option<battlegrounds_tracker::services::x11_geometry::WindowGeometry>>> = Rc::new(RefCell::new(None));
            
            // Opponent board popup and list window for hover-to-view screenshots
            let opponent_popup = Rc::new(OpponentBoardPopup::new());
            let opponent_list = Rc::new(OpponentListWindow::new());
            
            // Wire up hover callback: when hovering over opponent in list, show popup
            {
                let popup_clone = Rc::clone(&opponent_popup);
                opponent_list.set_hover_callback(move |hover_info, x, y| {
                    match hover_info {
                        Some((opp, screenshot_path, screenshot_turn)) => {
                            debug!("Opponent list hover: {} at ({}, {})", opp.display_name, x, y);
                            popup_clone.show(
                                &opp.display_name,
                                screenshot_path.map(|p| p.as_path()),
                                screenshot_turn,
                                x,
                                y,
                            );
                        }
                        None => {
                            popup_clone.hide();
                        }
                    }
                });
            }
            


            while let Ok(message) = rx_clone.recv().await {
                debug!("UI received message: {:?}", message);

                // Handle overlay visibility and geometry based on Hearthstone + BG state
                match &message {
                    UiMessage::HearthstoneRunning => {
                        hs_running = true;
                        info!("Hearthstone detected");
                        // Only show overlay if BG game is already active (mid-game tracker start)
                        if bg_active {
                            info!("BG game active - showing overlay");
                            handler_overlay.show();
                        } else {
                            info!("Waiting for BG game to start");
                        }
                    }
                    UiMessage::HearthstoneStopped => {
                        info!("Hearthstone stopped - hiding overlay");
                        hs_running = false;
                        bg_active = false; // Game can't be active if HS stopped
                        handler_overlay.hide();
                        // Hide popup and opponent list
                        opponent_popup.hide();
                        opponent_list.hide();
                        opponent_list.clear();
                    }
                    UiMessage::GeometryChanged(geometry) => {
                        debug!(
                            "Hearthstone window geometry: x={}, y={}, {}x{}",
                            geometry.x, geometry.y, geometry.width, geometry.height
                        );
                        // Always update geometry (even when hidden) so it's ready when we show
                        handler_overlay.update_geometry(Some(*geometry));
                        // Track geometry for screenshot capture
                        *current_geometry.borrow_mut() = Some(*geometry);
                        // Update opponent list position to match game window
                        opponent_list.update_geometry(
                            geometry.x,
                            geometry.y,
                            geometry.width,
                            geometry.height,
                        );
                    }
                    UiMessage::GeometryLost => {
                        debug!("Hearthstone window geometry lost");
                        // Fall back to full-screen mode when geometry is unavailable
                        handler_overlay.update_geometry(None);
                        *current_geometry.borrow_mut() = None;
                    }
                    UiMessage::HeroChoicesAvailable { choices } => {
                        info!("UI: Hero choices available ({} heroes)", choices.len());
                        if let Ok(mut vm) = handler_hero_vm.write() {
                            vm.set_choices(choices.clone());
                        }
                    }
                    UiMessage::HeroStatsLoaded { stats } => {
                        info!("UI: Hero stats loaded ({} entries)", stats.len());
                        if let Ok(mut vm) = handler_hero_vm.write() {
                            vm.set_stats(stats.clone());
                            vm.sort_by_placement();
                        }
                    }
                    UiMessage::HeroGuidesLoaded { guides } => {
                        info!("UI: Hero guides loaded ({} entries)", guides.len());
                        if let Ok(mut vm) = handler_hero_vm.write() {
                            vm.set_guides(guides.clone());
                        }
                    }
                    UiMessage::HeroDbfIdsResolved {
                        card_id_to_dbf_id,
                    } => {
                        info!(
                            "UI: Hero DBF IDs resolved ({} entries)",
                            card_id_to_dbf_id.len()
                        );
                        if let Ok(mut vm) = handler_hero_vm.write() {
                            // Set DBF IDs on choices by card_id lookup
                            for (card_id, dbf_id) in card_id_to_dbf_id {
                                vm.set_dbf_id_for_card(card_id, *dbf_id);
                            }
                        }
                    }
                    UiMessage::HeroStatsError { message } => {
                        warn!("UI: Hero stats error: {}", message);
                        if let Ok(mut vm) = handler_hero_vm.write() {
                            vm.set_error(message.clone());
                        }
                    }
                    UiMessage::HeroSelected { entity_id, card_id } => {
                        info!("UI: Hero selected - {} (entity={})", card_id, entity_id);
                        if let Ok(mut vm) = handler_hero_vm.write() {
                            vm.clear();
                        }
                    }
                    UiMessage::GameStarted => {
                        info!("BG game started");
                        bg_active = true;
                        if hs_running {
                            info!("Showing overlay for BG game");
                            handler_overlay.show();
                        }
                        // Initialize screenshot storage for this game session
                        let game_id = ScreenshotStorage::generate_game_id();
                        match ScreenshotStorage::new(&game_id) {
                            Ok(storage) => {
                                info!("Screenshot storage initialized: {}", storage.game_dir().display());
                                *screenshot_storage.borrow_mut() = Some(storage);
                            }
                            Err(e) => {
                                warn!("Failed to create screenshot storage: {}", e);
                                *screenshot_storage.borrow_mut() = None;
                            }
                        }
                    }
                    UiMessage::GameEnded => {
                        info!("BG game ended - hiding overlay");
                        bg_active = false;
                        handler_overlay.hide();
                        // Clean up screenshot storage (Drop will remove temp files)
                        if screenshot_storage.borrow().is_some() {
                            info!("Cleaning up screenshot storage");
                            *screenshot_storage.borrow_mut() = None;
                        }
                        // Hide popup and opponent list
                        opponent_popup.hide();
                        opponent_list.hide();
                        opponent_list.clear();
                    }
                    UiMessage::CatchupComplete { turn, is_game_active } => {
                        info!(
                            "Catchup complete: turn={}, game_active={}",
                            turn, is_game_active
                        );
                        if *is_game_active {
                            bg_active = true;
                            if hs_running {
                                info!("Mid-game start detected - showing overlay");
                                handler_overlay.show();
                            }
                            // Initialize screenshot storage for mid-game catchup
                            if screenshot_storage.borrow().is_none() {
                                let game_id = ScreenshotStorage::generate_game_id();
                                match ScreenshotStorage::new(&game_id) {
                                    Ok(storage) => {
                                        info!("Screenshot storage initialized (catchup): {}", storage.game_dir().display());
                                        *screenshot_storage.borrow_mut() = Some(storage);
                                    }
                                    Err(e) => {
                                        warn!("Failed to create screenshot storage: {}", e);
                                    }
                                }
                            }
                        }
                        // If not game_active, overlay stays hidden
                    }
                    UiMessage::CaptureOpponentBoard { player_id, turn } => {
                        // Capture screenshot of opponent's board after a delay
                        // The delay allows the combat animation to settle and show the opponent's board
                        let storage_clone = Rc::clone(&screenshot_storage);
                        let geometry_clone = Rc::clone(&current_geometry);
                        let opponent_list_clone = Rc::clone(&opponent_list);
                        let player_id = *player_id;
                        let turn = *turn;
                        
                        info!("Scheduling screenshot capture for opponent {} in 4 seconds", player_id);
                        
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(4000),
                            move || {
                                let geometry_guard = geometry_clone.borrow();
                                let mut storage_guard = storage_clone.borrow_mut();
                                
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
                                        Ok(image) => {
                                            match storage.save_opponent_board(player_id, &image, turn) {
                                                Ok(path) => {
                                                    info!("Saved opponent {} screenshot to {}", player_id, path.display());
                                                    // Update the opponent list so hover shows the screenshot
                                                    opponent_list_clone.update_screenshot(player_id, path, turn);
                                                }
                                                Err(e) => {
                                                    warn!("Failed to save opponent {} screenshot: {}", player_id, e);
                                                }
                                            }
                                        }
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
                        );
                    }
                    UiMessage::OpponentListUpdated { player_numbers, player_names } => {
                        debug!("Opponent list updated: {:?}", player_numbers);
                        
                        // Update the opponent list window with new opponent data
                        let storage_guard = screenshot_storage.borrow();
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
                                    .map(|s| (s.get_opponent_board_path(player_num), s.get_capture_turn(player_num)))
                                    .unwrap_or((None, None));
                                
                                OpponentInfo {
                                    player_number: player_num,
                                    display_name: name,
                                    hero_card_id: None, // TODO: Track hero card IDs
                                    screenshot_path,
                                    screenshot_turn,
                                    leaderboard_place: (idx + 1) as i32, // Position in list (1-indexed)
                                    is_eliminated: false, // TODO: Track elimination state
                                }
                            })
                            .collect();
                        drop(storage_guard); // Release borrow before calling update_opponents
                        
                        opponent_list.update_opponents(opponents);
                        
                        // Show the list window if we have opponents and game is active
                        if !player_numbers.is_empty() && bg_active {
                            opponent_list.show();
                        }
                    }
                    UiMessage::OpponentHoverEnter { player_id, cursor_x, cursor_y } => {
                        // Direct hover event (from tokio-based detector if we switch to it)
                        debug!("Hover enter event: player {} at ({}, {})", player_id, cursor_x, cursor_y);
                    }
                    UiMessage::OpponentHoverLeave => {
                        // Direct hover event (from tokio-based detector if we switch to it)
                        debug!("Hover leave event");
                    }
                    _ => {}
                }

                // Update viewmodel
                handler_viewmodel.handle_message(&message);

                // Note: Panels use a periodic timer to sync with the viewmodel.
                // This approach handles overlay recreation gracefully since each
                // panel instance creates its own timer on construction.
            }
            debug!("UI message channel closed");
        });
    });

    app.connect_shutdown(|_app| {
        info!("GTK4 application shutdown");
    });

    // Run the GTK4 main loop
    app.run()
}

/// Load CSS stylesheet for panel styling.
fn load_panel_css() {
    use battlegrounds_tracker::ui::panels::opponent_board_popup::OpponentBoardPopup;
    use battlegrounds_tracker::ui::panels::opponent_list::opponent_list_css;

    let css = gtk4::CssProvider::new();

    // Combine panel CSS with popup CSS and opponent list CSS
    let panel_css = r"
        .panel {
            background-color: rgba(0, 0, 0, 0.7);
            border-radius: 8px;
            padding: 8px 12px;
        }

        .turn-counter-panel {
            background-color: rgba(30, 30, 30, 0.85);
            border: 1px solid rgba(255, 255, 255, 0.2);
        }

        .turn-counter-label {
            color: #ffffff;
            font-size: 18px;
            font-weight: bold;
            font-family: monospace;
        }
        ";

    let popup_css = OpponentBoardPopup::apply_css();
    let opponent_css = opponent_list_css();
    let combined_css = format!("{}\n{}\n{}", panel_css, popup_css, opponent_css);

    css.load_from_string(&combined_css);

    gtk4::style_context_add_provider_for_display(
        &gtk4::gdk::Display::default().expect("Could not get default display"),
        &css,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// Fetch hero info from HSReplay API and send to UI.
///
/// Uses the public hero guides endpoint (no authentication required).
/// Note: Premium tier stats would require OAuth authentication which is
/// not currently implemented, so we use guides as a fallback.
async fn fetch_hero_stats(
    choices: Vec<HeroChoice>,
    tx: async_channel::Sender<UiMessage>,
    card_db: Arc<CardDatabase>,
    client: Arc<HSReplayClient>,
) {
    // Resolve CardIDs to base hero DBF IDs using the card database.
    // This handles skin variants by mapping them to their base hero.
    let card_id_to_dbf_id: Vec<(String, i32)> = choices
        .iter()
        .filter_map(|c| {
            card_db
                .get_base_hero_dbf_id(&c.card_id)
                .map(|dbf_id| (c.card_id.clone(), dbf_id))
        })
        .collect();

    if card_id_to_dbf_id.is_empty() {
        warn!("Could not resolve any hero card IDs to DBF IDs - card database may not be loaded");
        let _ = tx
            .send(UiMessage::HeroStatsError {
                message: "Card database not available".to_string(),
            })
            .await;
        return;
    }

    // Send DBF ID mapping to UI so it can match stats/guides to choices
    let _ = tx
        .send(UiMessage::HeroDbfIdsResolved {
            card_id_to_dbf_id: card_id_to_dbf_id.clone(),
        })
        .await;

    let dbf_ids: Vec<i32> = card_id_to_dbf_id.iter().map(|(_, dbf_id)| *dbf_id).collect();

    info!(
        "Fetching hero info for {} DBF IDs: {:?}",
        dbf_ids.len(),
        dbf_ids
    );

    // Call HSReplay public API (no auth required)
    match client.get_hero_info(&dbf_ids, "enUS").await {
        Ok(hero_infos) => {
            info!("Received info for {} heroes from API", hero_infos.len());

            // Check if we have any stats (premium) or just guides (public)
            let has_stats = hero_infos.iter().any(|info| info.tier.is_some());

            if has_stats {
                // Convert HeroInfo to (dbf_id, HeroStatsDisplay) pairs for stats
                let stats: Vec<(i32, HeroStatsDisplay)> = hero_infos
                    .iter()
                    .filter(|info| info.tier.is_some())
                    .map(|info| {
                        let tier = info.tier.unwrap_or(5);
                        let avg_placement = info.avg_placement.unwrap_or(5.0);
                        let pick_rate = info.pick_rate.unwrap_or(0.0) * 100.0;

                        (info.dbf_id, HeroStatsDisplay::new(tier, avg_placement, pick_rate))
                    })
                    .collect();

                let _ = tx.send(UiMessage::HeroStatsLoaded { stats }).await;
            } else {
                // No stats available, send guides instead
                let guides: Vec<(i32, String)> = hero_infos
                    .iter()
                    .filter_map(|info| {
                        info.guide.as_ref().map(|g| (info.dbf_id, g.clone()))
                    })
                    .collect();

                if guides.is_empty() {
                    info!("No guides available for selected heroes");
                } else {
                    info!("Sending {} hero guides to UI", guides.len());
                }

                let _ = tx.send(UiMessage::HeroGuidesLoaded { guides }).await;
            }
        }
        Err(e) => {
            warn!("Failed to fetch hero info: {}", e);
            let _ = tx
                .send(UiMessage::HeroStatsError {
                    message: format!("API error: {}", e),
                })
                .await;
        }
    }
}

/// Run the log watcher on the tokio runtime.
async fn run_log_watcher(log_path: PathBuf, tx: async_channel::Sender<UiMessage>) -> Result<()> {
    info!("Starting log watcher for: {:?}", log_path);

    // Create components
    let watcher = LogWatcher::new(&log_path);
    let mut parser = LogParser::new();
    let mut game_state = GameState::new();

    // Initialize card database for CardID -> DBF ID lookups
    let mut card_db = CardDatabase::new();
    match card_db.load().await {
        Ok(()) => info!(
            "Card database loaded: {} cards ({} BG heroes)",
            card_db.len(),
            card_db.bg_heroes().count()
        ),
        Err(e) => warn!("Failed to load card database: {} - hero stats will not work", e),
    }
    let card_db = Arc::new(card_db);

    // Initialize HSReplay API client
    let hsreplay_client = Arc::new(HSReplayClient::new());

    // Start watching
    let mut rx = watcher.watch().await?;

    info!("Watching for log changes... Press Ctrl+C to exit.");

    let mut lines_received = 0u64;
    let mut events_parsed = 0u64;
    let mut last_report = std::time::Instant::now();
    let mut is_catchup = true; // Start in catchup mode until we see the marker

    while let Some(line) = rx.recv().await {
        // Check for catchup complete marker
        if line == LogWatcher::CATCHUP_COMPLETE_MARKER {
            info!(
                "Catchup complete - current state: turn={}, is_bg={}, phase={:?}",
                game_state.bg_turn(),
                game_state.is_battlegrounds(),
                game_state.phase()
            );
            is_catchup = false; // Switch to real-time mode
            // Send CatchupComplete to UI with current state
            let turn = u32::try_from(game_state.bg_turn()).unwrap_or(0);
            let is_active = game_state.phase().is_in_game();
            let _ = tx.send_blocking(UiMessage::CatchupComplete {
                turn,
                is_game_active: is_active,
            });
            continue;
        }

        lines_received += 1;

        // Debug: Log every 100th line to see what we're receiving
        if lines_received <= 5 || lines_received.is_multiple_of(100) {
            debug!("Line {}: {}", lines_received, &line[..line.len().min(120)]);
        }

        if let Some(event) = parser.parse_line(&line) {
            events_parsed += 1;
            handle_event(
                &mut game_state,
                event,
                &tx,
                Arc::clone(&card_db),
                Arc::clone(&hsreplay_client),
                is_catchup,
            );
        }

        // Periodic stats report
        if last_report.elapsed().as_secs() >= 10 {
            debug!(
                "Stats: {} lines received, {} events parsed",
                lines_received, events_parsed
            );
            last_report = std::time::Instant::now();
        }
    }

    Ok(())
}

fn handle_event(
    state: &mut GameState,
    event: LogEvent,
    ui_tx: &async_channel::Sender<UiMessage>,
    card_db: Arc<CardDatabase>,
    hsreplay_client: Arc<HSReplayClient>,
    is_catchup: bool,
) {
    match event {
        LogEvent::CreateGame { game_entity_id } => {
            info!("=== NEW GAME STARTED (entity_id={}) ===", game_entity_id);
            info!(
                "Before reset: phase={:?}, bg_turn={}",
                state.phase(),
                state.bg_turn()
            );
            state.reset();
            state.set_game_entity_id(game_entity_id);
            info!(
                "After reset: phase={:?}, bg_turn={}",
                state.phase(),
                state.bg_turn()
            );

            // Notify UI of game start - only in real-time mode
            // During catchup, CatchupComplete will handle overlay visibility
            if !is_catchup {
                let _ = ui_tx.send_blocking(UiMessage::GameStarted);
            } else {
                debug!("Skipping GameStarted notification during catchup");
            }
        }

        LogEvent::TagChange {
            entity_id,
            tag,
            value,
        } => {
            // DEBUG: Log important tag changes at INFO level to diagnose issues
            match tag {
                GameTag::Turn
                | GameTag::Step
                | GameTag::CurrentPlayer
                | GameTag::BoardVisualState
                | GameTag::Damage
                | GameTag::Armor
                | GameTag::PlayerLeaderboardPlace
                | GameTag::NextOpponentPlayerId
                | GameTag::PlayerId => {
                    info!("[TAG] entity={} {:?}={}", entity_id, tag, value);
                }
                GameTag::Unknown(id) => {
                    // Log unknown tags with IDs that might be BG-related
                    if matches!(id, 89 | 478 | 20 | 23 | 44 | 292 | 2062 | 2128) {
                        info!("[TAG] entity={} Unknown({})={}", entity_id, id, value);
                    }
                }
                _ => {}
            }

            // Update entity tag
            let entity = state.entities_mut().get_or_create(entity_id);
            entity.set_tag(tag, value);

            // Handle game state changes
            match tag {
                GameTag::Turn => {
                    // Only update if turn actually changed (avoid duplicate events)
                    // Note: This is the raw Hearthstone TURN tag which counts each phase
                    // (recruit + combat) separately. For BG display, use bg_turn instead.
                    if value != state.turn() {
                        state.set_turn(value);
                        debug!("Raw turn tag: {}", value);
                    }
                }
                GameTag::Step => {
                    // Step values indicate game phase transitions
                    // 1 = BEGIN_MULLIGAN (Hero Selection in BG)
                    // 5 = MAIN_READY (fires multiple times, not reliable for turn counting)
                    // etc.
                    info!(
                        "Step={} (current phase: {:?}, turn: {}, bg_turn: {})",
                        value,
                        state.phase(),
                        state.turn(),
                        state.bg_turn()
                    );
                    if value == 1 && state.phase() == BgPhase::None {
                        // BEGIN_MULLIGAN = hero selection starts
                        state.set_phase(BgPhase::HeroSelection);
                        // Set turn to 1 immediately - the first shop/combat cycle is Turn 1
                        state.set_bg_turn(1);
                        info!("Phase: Hero Selection (Turn 1 begins)");
                        let _ = ui_tx.send_blocking(UiMessage::HeroSelectionStarted);
                        let _ = ui_tx.send_blocking(UiMessage::TurnChanged(1));
                    }
                }
                GameTag::CurrentPlayer => {
                    // CurrentPlayer changes happen frequently, only log at debug level
                    debug!(
                        "CurrentPlayer={} for entity {} (phase: {:?}, bg_turn: {})",
                        value,
                        entity_id,
                        state.phase(),
                        state.bg_turn()
                    );
                }
                GameTag::PlayerLeaderboardPlace => {
                    // PlayerLeaderboardPlace is set on HERO entities, not player entities.
                    // In BG, we track players by their hero entity since that's what has leaderboard positions.
                    
                    // Try to find existing player by hero entity
                    if let Some(player) = state.player_by_hero_entity_mut(entity_id) {
                        let old_place = player.leaderboard_place;
                        player.leaderboard_place = value;
                        
                        if old_place != value {
                            debug!(
                                "Player {} ({}) leaderboard position: {} -> {}",
                                player.player_number, player.name, old_place, value
                            );
                        }
                    } else {
                        // No player exists for this hero entity yet - create one
                        // This happens for opponent heroes in BG (they all have controller=12, the ghost)
                        // Use the hero entity_id as a unique player identifier
                        let player_number = entity_id; // Use hero entity ID as player number
                        
                        // Get the hero card ID and try to resolve it to a human-readable name
                        let hero_card_id = state.entities()
                            .get(entity_id)
                            .and_then(|e| e.card_id())
                            .map(String::from);
                        
                        // Resolve card ID to hero name using CardDatabase, fallback to card ID or entity ID
                        let hero_name = hero_card_id
                            .as_ref()
                            .and_then(|card_id| card_db.hero_name(card_id).map(String::from))
                            .or_else(|| hero_card_id.clone())
                            .unwrap_or_else(|| format!("Player {}", entity_id));
                        
                        debug!(
                            "Creating player for hero entity {} ({}) with leaderboard position {}",
                            entity_id, hero_name, value
                        );
                        
                        let player = BgPlayer {
                            entity_id: 0, // No player entity for opponents
                            player_number,
                            hero_entity_id: Some(entity_id),
                            hero_card_id,
                            name: hero_name,
                            leaderboard_place: value,
                            ..Default::default()
                        };
                        state.add_player(player);
                    }
                    
                    // Check if this hero belongs to the local player.
                    let is_local_player_hero = state
                        .local_player()
                        .and_then(|p| p.hero_entity_id)
                        == Some(entity_id);

                    // Game end detection:
                    // - PlayerLeaderboardPlace changes frequently during the game (1-8 rankings)
                    // - Placement 5-8 means eliminated (lost all health)
                    // - Placement 1 only means "winner" at the end, not during hero selection
                    // - We need to be past hero selection AND have played enough turns
                    //   to avoid false positives from position shuffling
                    // - Typically no one is eliminated before turn 5-6 (need to take enough damage)
                    let game_in_progress = state.phase() == BgPhase::Recruit
                        || state.phase() == BgPhase::Combat;
                    let past_early_game = state.bg_turn() >= 5;

                    // Eliminated (5th-8th place) - only valid after turn 5
                    // (earlier eliminations are very rare and likely false positives)
                    let is_eliminated = value >= 5 && past_early_game;
                    
                    // Winner (1st place) - only valid when game is well underway
                    // (turn 5+ to avoid false positives from position shuffling)
                    let is_winner = value == 1 && state.bg_turn() >= 5;

                    // Game end detection - only in real-time mode
                    // During catchup, leaderboard positions are historical data and don't
                    // indicate the current game state. We rely on the phase detection logic
                    // (Recruit/Combat based on BoardVisualState) to determine if a game is active.
                    if !is_catchup && is_local_player_hero && game_in_progress && (is_eliminated || is_winner) {
                        info!("Your final placement: {} (turn {})", value, state.bg_turn());

                        // Game ended - mark phase as GameOver
                        state.set_phase(BgPhase::GameOver);
                        let _ = ui_tx.send_blocking(UiMessage::GameEnded);
                    }
                    
                    // Send updated opponent list to UI for hover detection
                    // (Only if we have multiple players with positions assigned)
                    let opponents_with_positions: Vec<_> = state.players()
                        .iter()
                        .filter(|p| !p.is_local && p.leaderboard_place > 0)
                        .collect();
                    
                    debug!(
                        "Leaderboard update: {} opponents with positions (total players: {})",
                        opponents_with_positions.len(),
                        state.players().len()
                    );
                    
                    if opponents_with_positions.len() >= 2 {
                        let mut player_names = std::collections::HashMap::new();
                        for p in state.players() {
                            player_names.insert(p.player_number, p.name.clone());
                        }
                        let player_numbers = state.opponent_player_numbers_by_leaderboard();
                        
                        info!(
                            "Sending OpponentListUpdated: {} opponents in leaderboard order",
                            player_numbers.len()
                        );
                        
                        let _ = ui_tx.send_blocking(UiMessage::OpponentListUpdated {
                            player_numbers,
                            player_names,
                        });
                    }
                }
                GameTag::BoardVisualState => {
                    // Board visual state changes indicate phase transitions
                    // 1 = Shop/Recruit phase, 2 = Combat phase
                    if value == 2 && state.phase() != BgPhase::Combat {
                        // Entering combat phase - turn number stays the same
                        state.set_phase(BgPhase::Combat);
                        info!("Phase: Combat (Turn {})", state.bg_turn());
                        let _ = ui_tx.send_blocking(UiMessage::CombatStarted);

                        // Trigger opponent board screenshot capture if we know the opponent
                        // Skip during catchup - we don't want to screenshot historical combat phases
                        if !is_catchup {
                            if let Some(opponent_id) = state.next_opponent_id() {
                                let turn = u32::try_from(state.bg_turn())
                                    .expect("bg_turn should never be negative");
                                info!(
                                    "Triggering screenshot capture for opponent {} (turn {})",
                                    opponent_id, turn
                                );
                                let _ = ui_tx.send_blocking(UiMessage::CaptureOpponentBoard {
                                    player_id: opponent_id,
                                    turn,
                                });
                            }
                        } else {
                            debug!("Skipping screenshot capture during catchup");
                        }
                    } else if value == 1 && state.phase() == BgPhase::Combat {
                        // Combat ended, returning to recruit = increment turn
                        // Turn 1 shop → Turn 1 combat → Turn 2 shop → Turn 2 combat → etc.
                        let bg_turn = state.increment_bg_turn();
                        state.set_phase(BgPhase::Recruit);
                        info!("Phase: Recruit (Turn {})", bg_turn);
                        let ui_turn =
                            u32::try_from(bg_turn).expect("bg_turn should never be negative");
                        let _ = ui_tx.send_blocking(UiMessage::TurnChanged(ui_turn));
                        let _ = ui_tx.send_blocking(UiMessage::RecruitStarted);
                    } else if value == 1 && state.phase() == BgPhase::HeroSelection {
                        // First recruit phase after hero selection
                        // Turn is already 1 (set during BEGIN_MULLIGAN), just update phase
                        state.set_phase(BgPhase::Recruit);
                        info!("Phase: Recruit (Turn {}) - first shop", state.bg_turn());
                        let _ = ui_tx.send_blocking(UiMessage::RecruitStarted);
                    } else if value == 1 && state.phase() == BgPhase::GameOver {
                        // Recovery from false positive game end detection
                        // If we're getting BoardVisualState=1 while phase is GameOver,
                        // the game is actually still running - restore to Recruit phase
                        warn!("Recovering from GameOver state - game is still active!");
                        state.set_phase(BgPhase::Recruit);
                        info!("Phase: Recruit (Turn {}) - recovered from GameOver", state.bg_turn());
                        
                        // Re-show the overlay since we're back in game
                        if !is_catchup {
                            let _ = ui_tx.send_blocking(UiMessage::GameStarted);
                        }
                        let _ = ui_tx.send_blocking(UiMessage::RecruitStarted);
                    }
                }
                GameTag::Damage => {
                    // Check if this entity is a player's hero
                    if let Some(player) = state.player_by_hero_entity_mut(entity_id) {
                        let new_health = player.set_damage(value);
                        info!(
                            "{} took damage: {} (health: {})",
                            player.name, value, new_health
                        );
                    }
                }
                GameTag::Armor => {
                    // Check if this entity is a player's hero
                    if let Some(player) = state.player_by_hero_entity_mut(entity_id) {
                        let new_health = player.set_armor(value);
                        info!(
                            "{} armor changed: {} (health: {})",
                            player.name, value, new_health
                        );
                    }
                }
                GameTag::NextOpponentPlayerId => {
                    // Track the next opponent for screenshot capture at combat start.
                    // This tag is set on the local player's entity before combat begins.
                    if value > 0 {
                        state.set_next_opponent_id(value);
                        info!("Next opponent player ID: {}", value);
                    } else {
                        state.clear_next_opponent_id();
                    }
                }
                GameTag::PlayerId => {
                    // PLAYER_ID tag is set on hero entities in Battlegrounds.
                    // This maps the hero entity to its actual player number (1-8).
                    // We use this to fix the player_number on opponents so screenshots
                    // can be properly matched when hovering.
                    if value > 0 && value <= 8 {
                        // Find the player that has this entity as their hero
                        if let Some(player) = state.player_by_hero_entity_mut(entity_id) {
                            let old_number = player.player_number;
                            // Only update if the player_number was set incorrectly (using entity_id)
                            if old_number != value {
                                info!(
                                    "Fixing player_number for {} (hero_entity={}): {} -> {}",
                                    player.name, entity_id, old_number, value
                                );
                                player.player_number = value;
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        LogEvent::FullEntity {
            entity_id,
            card_id,
            tags,
        } => {
            // First: Check for Battlegrounds indicator (before borrowing entity)
            // BG heroes can have various prefixes:
            // - TB_BaconShop_HERO_* (classic)
            // - BG##_HERO_* (newer seasonal/expansion heroes)
            let is_bg_hero = card_id
                .as_ref()
                .map(|cid| {
                    (cid.starts_with("TB_BaconShop_HERO") || cid.starts_with("BG"))
                        && cid.contains("HERO")
                })
                .unwrap_or(false);

            let is_bg_card = card_id
                .as_ref()
                .map(|cid| {
                    cid.contains("BaconShop")
                        || cid.contains("TB_BaconShop")
                        || cid.starts_with("BG")
                })
                .unwrap_or(false);

            if is_bg_card && !state.is_battlegrounds() {
                state.set_battlegrounds(true);
                info!("Detected Battlegrounds game");
            }

            // Extract controller and zone tags to link hero to player
            let controller = tags
                .iter()
                .find(|(tag, _)| *tag == GameTag::Controller)
                .map(|(_, value)| *value);

            // Zone 1 = PLAY in Hearthstone
            let zone = tags
                .iter()
                .find(|(tag, _)| *tag == GameTag::Zone)
                .map(|(_, value)| *value);
            
            // Extract PLAYER_ID if present - this is the actual player number (1-8) for this hero
            let player_id_tag = tags
                .iter()
                .find(|(tag, _)| *tag == GameTag::PlayerId)
                .map(|(_, value)| *value);

            // Now we can safely borrow entity mutably
            let entity = state.entities_mut().get_or_create(entity_id);
            if let Some(ref cid) = card_id {
                entity.set_card_id(cid);
            }
            for (tag, value) in &tags {
                entity.set_tag(*tag, *value);
            }

            // Link hero entity to player if this is a BG hero in PLAY zone
            // Zone 1 = PLAY zone (active heroes)
            if is_bg_hero && let Some(controller_id) = controller {
                // Only link heroes that are in PLAY zone (zone == 1)
                // During hero selection, heroes may not be in PLAY yet
                let in_play = zone == Some(1);
                
                // Prefer PLAYER_ID tag for the actual player number, fall back to controller
                // PLAYER_ID is the real 1-8 player number used by NextOpponentPlayerId
                let actual_player_number = player_id_tag
                    .filter(|&id| id > 0 && id <= 8)
                    .unwrap_or(controller_id);

                if in_play {
                    // Find the player with matching player_number
                    // In BG, actual_player_number corresponds to player_number, not entity_id
                    if let Some(player) = state.player_by_number_mut(actual_player_number) {
                        player.hero_entity_id = Some(entity_id);
                        player.hero_card_id = card_id.clone();
                        info!(
                            "Linked hero {} (id={}) to {} (player_number={})",
                            card_id.as_deref().unwrap_or("unknown"),
                            entity_id,
                            player.name,
                            player.player_number
                        );
                    } else {
                        // Player not created yet - this can happen if heroes appear before Player events
                        // Create a placeholder player for this controller
                        debug!(
                            "Hero {} (id={}) has player_id {} but no player exists yet, creating placeholder",
                            card_id.as_deref().unwrap_or("unknown"),
                            entity_id,
                            actual_player_number
                        );
                        
                        // Resolve card ID to hero name using CardDatabase, fallback to player number
                        let hero_name = card_id
                            .as_ref()
                            .and_then(|cid| card_db.hero_name(cid).map(String::from))
                            .unwrap_or_else(|| format!("Player {}", actual_player_number));
                        
                        let player = BgPlayer {
                            entity_id: 0, // Unknown entity_id
                            player_number: actual_player_number,
                            hero_entity_id: Some(entity_id),
                            hero_card_id: card_id.clone(),
                            name: hero_name,
                            ..Default::default()
                        };
                        state.add_player(player);
                    }
                }
            }
        }

        LogEvent::ShowEntity {
            entity_id,
            card_id,
            tags,
        } => {
            let entity = state.entities_mut().get_or_create(entity_id);
            entity.set_card_id(&card_id);
            for (tag, value) in tags {
                entity.set_tag(tag, value);
            }
        }

        LogEvent::Player {
            entity_id,
            player_id,
            name,
            account_hi,
            account_lo,
        } => {
            info!("Player {}: entity_id={}, account_hi={:?}, account_lo={:?}", player_id, entity_id, account_hi, account_lo);

            // Create a BgPlayer for this player
            let player_name = if name.is_empty() {
                format!("Player {}", player_id)
            } else {
                name
            };

            let mut player = BgPlayer {
                entity_id,
                player_number: player_id,
                name: player_name,
                ..Default::default()
            };

            // Mark as local player if this player has real (non-zero) account IDs.
            // In Battlegrounds, the local player has actual Blizzard account IDs,
            // while ghost/AI players have account_hi=0, account_lo=0.
            let has_real_account = matches!(
                (account_hi, account_lo),
                (Some(hi), Some(lo)) if hi > 0 && lo > 0
            );

            if has_real_account {
                player.is_local = true;
                state.set_local_player_id(entity_id);
                info!(
                    "Local player identified: {} (entity={}, player_id={})",
                    player.name, entity_id, player_id
                );
                
                // Store account IDs for API authentication (trial tokens)
                if let (Some(hi), Some(lo)) = (account_hi, account_lo) {
                    state.set_account_ids(hi, lo);
                    info!("Local player account IDs stored: hi={}, lo={}", hi, lo);
                    
                    // Also send to HSReplayClient for trial token activation
                    let client_clone = Arc::clone(&hsreplay_client);
                    tokio::spawn(async move {
                        client_clone.set_account_ids(hi, lo).await;
                    });
                }
            }

            state.add_player(player);
        }

        LogEvent::BlockStart { .. } => {
            // Block tracking could be used for future features
            // Combat phase is now detected via BOARD_VISUAL_STATE tag
        }

        LogEvent::BlockEnd => {
            // Could track block nesting here
        }

        LogEvent::GameEntity { entity_id, tags } => {
            state.set_game_entity_id(entity_id);
            let entity = state.entities_mut().get_or_create(entity_id);
            for (tag, value) in tags {
                entity.set_tag(tag, value);
            }
        }

        LogEvent::HeroChoicesAvailable { choices } => {
            info!("=== HERO CHOICES AVAILABLE ({} heroes) ===", choices.len());
            for choice in &choices {
                info!(
                    "  - {} (entity={}, card_id={})",
                    choice.name, choice.entity_id, choice.card_id
                );
            }
            // Send to UI for display
            let _ = ui_tx.send_blocking(UiMessage::HeroChoicesAvailable {
                choices: choices.clone(),
            });

            // Spawn async task to fetch hero stats from API
            let tx_clone = ui_tx.clone();
            let card_db_clone = Arc::clone(&card_db);
            let client_clone = Arc::clone(&hsreplay_client);
            tokio::spawn(async move {
                fetch_hero_stats(choices, tx_clone, card_db_clone, client_clone).await;
            });
        }

        LogEvent::HeroSelected { entity_id, card_id } => {
            info!("=== HERO SELECTED: {} (entity={}) ===", card_id, entity_id);

            // Link the selected hero to the local player for game end detection.
            // IMPORTANT: Only link during HeroSelection phase!
            // The m_chosenEntities pattern fires many times during the game for various heroes,
            // but we only want to capture the actual hero selection at the start.
            // If we update hero_entity_id later, game end detection will check the wrong entity.
            if state.phase() == BgPhase::HeroSelection {
                if let Some(player) = state.local_player_mut() {
                    player.hero_entity_id = Some(entity_id);
                    player.hero_card_id = Some(card_id.clone());
                    info!(
                        "Linked hero {} (entity={}) to local player {}",
                        card_id, entity_id, player.name
                    );
                }
            } else {
                debug!(
                    "Ignoring HeroSelected outside HeroSelection phase (phase={:?})",
                    state.phase()
                );
            }

            // Send to UI to hide hero picking panel
            // Convert i32 EntityId to UiMessage (entity IDs are always positive)
            let entity_id_u32 = u32::try_from(entity_id).unwrap_or(0);
            let _ = ui_tx.send_blocking(UiMessage::HeroSelected {
                entity_id: entity_id_u32,
                card_id,
            });
        }

        LogEvent::Unknown(_) => {
            // Ignore unknown events
        }
    }
}
