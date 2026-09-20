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
use battlegrounds_tracker::controller::{GameController, StateChange};
use battlegrounds_tracker::data::cards::CardDatabase;
use battlegrounds_tracker::data::config::Config;
use battlegrounds_tracker::services::api::hsreplay::HSReplayClient;
use battlegrounds_tracker::services::log_parser::{HeroChoice, LogParser};
use battlegrounds_tracker::services::log_watcher::LogWatcher;

use battlegrounds_tracker::services::screen_capture::ScreenshotStorage;
use battlegrounds_tracker::services::sim_mapper::{DEFAULT_SIMS, build_battle_input};
use battlegrounds_tracker::services::simulator::SimulatorService;
use battlegrounds_tracker::services::window_detector::{
    WindowDetector, WindowDetectorEvent, is_hearthstone_running,
};
use battlegrounds_tracker::ui::hero_picking_viewmodel::HeroStatsDisplay;
use battlegrounds_tracker::ui::panels::hero_picking_window::HeroPickingWindow;
use battlegrounds_tracker::ui::panels::opponent_board_popup::OpponentBoardPopup;
use battlegrounds_tracker::ui::panels::opponent_list::OpponentListWindow;
// Note: TurnCounterPanel is no longer used - turn counter moved to ControlBarWindow
use battlegrounds_tracker::ui::panels::control_bar::{ActiveGuide, ControlBarWindow};
use battlegrounds_tracker::ui::panels::odds_panel::OddsPanelWindow;
use battlegrounds_tracker::ui::theme;
use battlegrounds_tracker::ui::{
    BgTrackerApp, CompositionCommand, CompositionGuidesViewModel, GameCommand, GameViewModel,
    HeroPickingCommand, HeroPickingViewModel, OddsCommand, OddsViewModel, OpponentCommand,
    OverlayManager, PanelContainer, UiCommand, UiMessageHandler, WindowCommand,
};
// Type alias for backward compatibility
use battlegrounds_tracker::ui::UiMessage;
use std::sync::RwLock;

/// Handle to the persistent simulator sidecar, shared by all combat-phase
/// simulation tasks. Locks are only held while issuing work to the sidecar;
/// nothing else holds the guard across an await.
async fn run_simulation_task(
    simulator: Arc<tokio::sync::Mutex<SimulatorService>>,
    input: serde_json::Value,
    opponent_name: String,
    ui_tx: async_channel::Sender<UiMessage>,
) {
    let outcome = {
        let mut sidecar = simulator.lock().await;
        sidecar.simulate(input, DEFAULT_SIMS).await
    };
    match outcome {
        Ok(o) => {
            info!(
                "Combat odds vs {}: W {:.1}% / T {:.1}% / L {:.1}% ({} sims)",
                opponent_name, o.won_percent, o.tied_percent, o.lost_percent, DEFAULT_SIMS
            );
            let _ = ui_tx.send_blocking(UiCommand::Odds(OddsCommand::Computed {
                opponent_name,
                win_pct: o.won_percent,
                tie_pct: o.tied_percent,
                loss_pct: o.lost_percent,
                sims: DEFAULT_SIMS,
            }));
        }
        Err(e) => {
            // Setup failures (no node / unusable sidecar) surface a visible
            // message; transient failures hide the panel silently for this
            // combat (tickets 03/05 error policy).
            if e.is_setup_failure() {
                warn!("Odds setup failure: {e}");
                let _ = ui_tx.send_blocking(UiCommand::Odds(OddsCommand::SetupFailed {
                    message: "Install Node.js for combat odds".to_string(),
                }));
            } else {
                warn!("Skipping combat simulation vs {opponent_name}: {e}");
                let _ = ui_tx.send_blocking(UiCommand::Odds(OddsCommand::TransientFailed {
                    opponent_name,
                }));
            }
        }
    }
}

fn main() -> glib::ExitCode {
    // Initialize logging to both stdout and file
    // Use ~/bglnx-tracker/logs/ so the log path is predictable regardless of CWD (e.g. AppImage)
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home".into());
    let logs_dir = PathBuf::from(home).join("bglnx-tracker").join("logs");
    if !logs_dir.exists() {
        let _ = std::fs::create_dir_all(&logs_dir);
    }

    let log_file = File::create(logs_dir.join("tracker.log")).expect("Failed to create log file");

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

    // Cleanup stale screenshot folders from previous sessions (e.g., tracker crash, system shutdown)
    let stale_cleaned = ScreenshotStorage::cleanup_stale_folders(24);
    if stale_cleaned > 0 {
        info!(
            "Cleaned up {} stale screenshot folders at startup",
            stale_cleaned
        );
    }

    // Determine log path from args or use default
    let log_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(LogWatcher::default_log_path);

    info!("Will watch log file: {:?}", log_path);

    // Load configuration
    let _config = Config::load();
    info!("Config loaded");

    // Create shared viewmodels
    let viewmodel = Arc::new(GameViewModel::new());
    let hero_picking_viewmodel = Arc::new(RwLock::new(HeroPickingViewModel::new()));
    let composition_viewmodel = Arc::new(RwLock::new(CompositionGuidesViewModel::new()));

    // Create async channel for UI updates
    let (tx, rx) = battlegrounds_tracker::ui::viewmodel::create_ui_channel();

    // Clone tx for window detector and composition fetch
    let window_tx = tx.clone();
    let composition_tx = tx.clone();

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
                        WindowDetectorEvent::HearthstoneRunning => {
                            UiCommand::Window(WindowCommand::HearthstoneRunning)
                        }
                        WindowDetectorEvent::HearthstoneStopped => {
                            UiCommand::Window(WindowCommand::HearthstoneStopped)
                        }
                        WindowDetectorEvent::GeometryChanged(geometry) => {
                            UiCommand::Window(WindowCommand::GeometryChanged(geometry))
                        }
                        WindowDetectorEvent::GeometryLost => {
                            UiCommand::Window(WindowCommand::GeometryLost)
                        }
                    };
                    if window_tx_clone.send(ui_message).await.is_err() {
                        break; // UI channel closed
                    }
                }
                debug!("Window detector forwarding loop ended");
            });

            // Fetch composition guides at startup (one-shot, no retry)
            let composition_fetcher = tokio::spawn(async move {
                info!("Fetching composition guides from HSReplay...");
                let client = HSReplayClient::new();
                match client.get_composition_guides("en").await {
                    Ok(guides) => {
                        info!("Fetched {} composition guides", guides.len());
                        let _ = composition_tx
                            .send(UiCommand::Composition(CompositionCommand::GuidesLoaded {
                                guides,
                            }))
                            .await;
                    }
                    Err(e) => {
                        warn!("Failed to fetch composition guides: {}", e);
                        let _ = composition_tx
                            .send(UiCommand::Composition(CompositionCommand::LoadError {
                                message: e.to_string(),
                            }))
                            .await;
                    }
                }
            });

            // Run log watcher as independent task
            let log_watcher = tokio::spawn(async move {
                if let Err(e) = run_log_watcher(log_path, tx).await {
                    warn!("Log watcher error: {}", e);
                }
            });

            // Wait for all tasks to complete (composition fetch finishes quickly, others run indefinitely)
            let (window_result, composition_result, log_result) =
                tokio::join!(window_forwarder, composition_fetcher, log_watcher);
            if let Err(e) = window_result {
                warn!("Window forwarder task panicked: {}", e);
            }
            if let Err(e) = composition_result {
                warn!("Composition fetcher task panicked: {}", e);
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
        // Load global theme CSS first (provides consistent base styling)
        if let Some(display) = gtk4::gdk::Display::default() {
            theme::load_global_theme(&display);
        }
        // Load additional CSS for panels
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
    let activate_composition_vm = Arc::clone(&composition_viewmodel);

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

        // Set up the child builder that creates panel container on demand
        // Note: The turn counter is now part of the control bar window (separate interactive layer)
        // The overlay is click-through and should only contain non-interactive elements
        overlay_manager.set_child_builder(move || {
            // Create panel container (currently empty - panels are separate windows)
            let panel_container = PanelContainer::new();

            // Note: Turn counter is now in ControlBarWindow (top-right, interactive)
            // Note: Hero picking panel is a separate interactive window
            // Note: Composition guides panel is a separate interactive window

            // Keep builder_viewmodel reference alive (may be used for future overlay panels)
            let _ = &builder_viewmodel;

            // Return the container widget
            panel_container.widget().clone().upcast()
        });

        // Create hero picking window (separate interactive window, not part of overlay)
        let hero_picking_window =
            std::rc::Rc::new(HeroPickingWindow::new(Arc::clone(&activate_hero_vm)));

        // Create composition guides window (separate interactive window, not part of overlay)
        use battlegrounds_tracker::ui::panels::CompositionGuidesWindow;
        let composition_window = std::rc::Rc::new(CompositionGuidesWindow::new(Arc::clone(
            &activate_composition_vm,
        )));

        // Create control bar window (turn counter + guide toggle buttons at top-right)
        let control_bar = std::rc::Rc::new(ControlBarWindow::new(Arc::clone(&activate_viewmodel)));

        // Create combat odds panel + viewmodel (bottom-right, ticket-03 spec)
        let odds_viewmodel = Arc::new(RwLock::new(OddsViewModel::new()));
        let odds_window = Rc::new(OddsPanelWindow::new(Arc::clone(&odds_viewmodel)));

        // BG-only overlay visibility state tracking
        // Overlay is only shown when BOTH conditions are true:
        // 1. Hearthstone is running (hs_running)
        // 2. A Battlegrounds game is active (bg_active)
        // This prevents the overlay from appearing in menus and non-BG game modes.
        let hs_running_initial = is_hearthstone_running();
        info!(
            "Initial state: Hearthstone {}",
            if hs_running_initial {
                "running"
            } else {
                "not running"
            }
        );
        // Overlay starts hidden - will be shown when BG game starts (via CatchupComplete or GameStarted)

        // Screenshot capture infrastructure for opponent board tracking
        // Using Rc<RefCell<>> to allow delayed captures via glib::timeout
        use std::cell::RefCell;
        use std::rc::Rc;
        let screenshot_storage: Rc<RefCell<Option<ScreenshotStorage>>> =
            Rc::new(RefCell::new(None));
        let current_geometry: Rc<
            RefCell<Option<battlegrounds_tracker::services::x11_geometry::WindowGeometry>>,
        > = Rc::new(RefCell::new(None));

        // Opponent board popup and list window for hover-to-view screenshots
        let opponent_popup = Rc::new(OpponentBoardPopup::new());
        let opponent_list = Rc::new(OpponentListWindow::new());

        // Wire up hover callback: when hovering over opponent in list, show popup
        {
            let popup_clone = Rc::clone(&opponent_popup);
            opponent_list.set_hover_callback(move |hover_info, x, y| match hover_info {
                Some((opp, screenshot_path, screenshot_turn)) => {
                    debug!(
                        "Opponent list hover: {} at ({}, {})",
                        opp.display_name, x, y
                    );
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
            });
        }

        // Create the message handler with all dependencies
        let message_handler = Rc::new(UiMessageHandler::new(
            Rc::clone(&overlay_manager),
            Rc::clone(&hero_picking_window),
            Rc::clone(&composition_window),
            Rc::clone(&control_bar),
            Rc::clone(&opponent_list),
            Rc::clone(&opponent_popup),
            Rc::clone(&odds_window),
            Arc::clone(&activate_viewmodel),
            Arc::clone(&activate_hero_vm),
            Arc::clone(&activate_composition_vm),
            Arc::clone(&odds_viewmodel),
            Rc::clone(&screenshot_storage),
            Rc::clone(&current_geometry),
            hs_running_initial,
        ));

        // Set up periodic polling for guide toggle state
        // This polls the control bar's active_guide() to switch between hero guide and composition guide
        {
            let control_bar_poll = Rc::clone(&control_bar);
            let hero_window_poll = Rc::clone(&hero_picking_window);
            let comp_window_poll = Rc::clone(&composition_window);
            let last_guide = Rc::new(std::cell::Cell::new(ActiveGuide::None));

            glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
                let current_guide = control_bar_poll.active_guide();

                // Only act on changes to avoid unnecessary show/hide calls
                if current_guide != last_guide.get() {
                    last_guide.set(current_guide);

                    match current_guide {
                        ActiveGuide::None => {
                            debug!("Hiding all guide panels");
                            hero_window_poll.hide();
                            comp_window_poll.hide();
                        }
                        ActiveGuide::HeroGuide => {
                            debug!("Switching to Hero Guide panel");
                            comp_window_poll.hide();
                            hero_window_poll.show();
                        }
                        ActiveGuide::CompositionGuide => {
                            debug!("Switching to Composition Guide panel");
                            hero_window_poll.hide();
                            comp_window_poll.show();
                        }
                    }
                }

                glib::ControlFlow::Continue
            });
        }

        // Set up periodic polling for opponents panel toggle state
        // This polls the control bar's opponents_panel_expanded() to control opponent list visibility
        {
            let control_bar_poll = Rc::clone(&control_bar);
            let opponent_list_poll = Rc::clone(&opponent_list);
            let last_expanded = Rc::new(std::cell::Cell::new(false));

            glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
                let current_expanded = control_bar_poll.opponents_panel_expanded();

                // Only act on changes to avoid unnecessary calls
                if current_expanded != last_expanded.get() {
                    last_expanded.set(current_expanded);
                    opponent_list_poll.set_expanded(current_expanded);
                }

                glib::ControlFlow::Continue
            });
        }

        // Set up message receiver in the glib main context
        let rx_clone = rx.clone();
        glib::spawn_future_local(async move {
            while let Ok(message) = rx_clone.recv().await {
                message_handler.handle(message);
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
    tx: async_channel::Sender<UiCommand>,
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
            .send(UiCommand::HeroPicking(HeroPickingCommand::StatsError {
                message: "Card database not available".to_string(),
            }))
            .await;
        return;
    }

    // Send DBF ID mapping to UI so it can match stats/guides to choices
    let _ = tx
        .send(UiCommand::HeroPicking(HeroPickingCommand::DbfIdsResolved {
            card_id_to_dbf_id: card_id_to_dbf_id.clone(),
        }))
        .await;

    let dbf_ids: Vec<i32> = card_id_to_dbf_id
        .iter()
        .map(|(_, dbf_id)| *dbf_id)
        .collect();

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

                        (
                            info.dbf_id,
                            HeroStatsDisplay::new(tier, avg_placement, pick_rate),
                        )
                    })
                    .collect();

                let _ = tx
                    .send(UiCommand::HeroPicking(HeroPickingCommand::StatsLoaded {
                        stats,
                    }))
                    .await;
            } else {
                // No stats available, send guides instead
                let guides: Vec<(i32, String)> = hero_infos
                    .iter()
                    .filter_map(|info| info.guide.as_ref().map(|g| (info.dbf_id, g.clone())))
                    .collect();

                if guides.is_empty() {
                    info!("No guides available for selected heroes");
                } else {
                    info!("Sending {} hero guides to UI", guides.len());
                }

                let _ = tx
                    .send(UiCommand::HeroPicking(HeroPickingCommand::GuidesLoaded {
                        guides,
                    }))
                    .await;
            }
        }
        Err(e) => {
            warn!("Failed to fetch hero info: {}", e);
            let _ = tx
                .send(UiCommand::HeroPicking(HeroPickingCommand::StatsError {
                    message: format!("API error: {}", e),
                }))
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

    // Use GameController instead of raw GameState
    // Start in catchup mode - switched to real-time when CATCHUP_COMPLETE_MARKER received
    let mut controller = GameController::new(true);

    // Initialize card database for CardID -> DBF ID lookups
    let mut card_db = CardDatabase::new();
    match card_db.load().await {
        Ok(()) => info!(
            "Card database loaded: {} cards ({} BG heroes)",
            card_db.len(),
            card_db.bg_heroes().count()
        ),
        Err(e) => warn!(
            "Failed to load card database: {} - hero stats will not work",
            e
        ),
    }
    let card_db = Arc::new(card_db);

    // Initialize HSReplay API client
    let hsreplay_client = Arc::new(HSReplayClient::new());

    // Start watching
    let mut rx = watcher.watch().await?;

    // Persistent simulator sidecar (lazy-spawned on first combat).
    use std::sync::Arc;
    let simulator: Arc<tokio::sync::Mutex<SimulatorService>> =
        Arc::new(tokio::sync::Mutex::new(SimulatorService::default()));

    info!("Watching for log changes... Press Ctrl+C to exit.");

    let mut lines_received = 0u64;
    let mut events_parsed = 0u64;
    let mut last_report = std::time::Instant::now();

    // Track game_id from CREATE_GAME log line for screenshot persistence
    let mut pending_game_id: Option<String> = None;

    while let Some(line) = rx.recv().await {
        // Check for catchup complete marker
        if line == LogWatcher::CATCHUP_COMPLETE_MARKER {
            info!(
                "Catchup complete - current state: turn={}, is_bg={}, phase={:?}",
                controller.state().bg_turn(),
                controller.state().is_battlegrounds(),
                controller.state().phase()
            );
            controller.set_catchup(false); // Switch to real-time mode
            // Send CatchupComplete to UI with current state and game_id for screenshot recovery
            let turn = u32::try_from(controller.state().bg_turn()).unwrap_or(0);
            let is_active = controller.state().phase().is_in_game();
            // Take pending_game_id - it was captured during catchup when CREATE_GAME was parsed
            let game_id = pending_game_id.take();
            info!("CatchupComplete with game_id: {:?}", game_id);
            let _ = tx.send_blocking(UiCommand::Game(GameCommand::CatchupComplete {
                turn,
                is_game_active: is_active,
                game_id,
            }));

            // If game is active, also send opponent list so it displays immediately after catchup
            if is_active {
                let player_numbers = controller.state().opponent_player_numbers_by_leaderboard();
                let player_names = controller.state().opponent_names();
                if !player_numbers.is_empty() {
                    info!(
                        "Sending OpponentListUpdated after catchup: {} opponents",
                        player_numbers.len()
                    );
                    let _ = tx.send_blocking(UiCommand::Opponent(OpponentCommand::ListUpdated {
                        player_numbers,
                        player_names,
                    }));
                }
            }
            continue;
        }

        lines_received += 1;

        // Debug: Log every 100th line to see what we're receiving
        if lines_received <= 5 || lines_received.is_multiple_of(100) {
            debug!("Line {}: {}", lines_received, &line[..line.len().min(120)]);
        }

        // Check for CREATE_GAME in raw log line to extract stable game_id
        // This happens before parsing so we have access to the raw timestamp
        if line.contains("CREATE_GAME") {
            let date = ScreenshotStorage::get_current_date();
            if let Some(game_id) = ScreenshotStorage::parse_game_id_from_log_timestamp(&line, &date)
            {
                info!("Parsed game_id from CREATE_GAME line: {}", game_id);
                pending_game_id = Some(game_id);
            } else {
                warn!("Failed to parse game_id from CREATE_GAME line, will use fallback");
            }
        }

        if let Some(event) = parser.parse_line(&line) {
            events_parsed += 1;

            // Process event through controller and dispatch state changes
            process_and_dispatch(
                &mut controller,
                event,
                &tx,
                Arc::clone(&card_db),
                Arc::clone(&hsreplay_client),
                &mut pending_game_id,
                Arc::clone(&simulator),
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

/// Process a log event through the GameController and dispatch resulting state changes to UI.
///
/// This function acts as an adapter between the GameController (which emits UI-neutral
/// StateChange events) and the UI layer (which expects UiMessage sends).
///
/// Special handling:
/// - `HeroChoicesAvailable`: Spawns async API fetch for hero stats
/// - `LocalPlayerIdentified`: Sets up HSReplay client with account IDs
/// - `CombatStarted`: Triggers screenshot capture (not during catchup)
/// - `GameStarted`: Uses pending_game_id if available for screenshot persistence
fn process_and_dispatch(
    controller: &mut GameController,
    event: LogEvent,
    ui_tx: &async_channel::Sender<UiMessage>,
    card_db: Arc<CardDatabase>,
    hsreplay_client: Arc<HSReplayClient>,
    pending_game_id: &mut Option<String>,
    simulator: Arc<tokio::sync::Mutex<SimulatorService>>,
) {
    use battlegrounds_tracker::services::log_parser::PlayerEvent;

    // Capture original event data we need before controller consumes it
    let hero_choices = match &event {
        LogEvent::Player(PlayerEvent::HeroChoicesAvailable { choices }) => Some(choices.clone()),
        _ => None,
    };

    // Create hero name resolver closure from CardDatabase
    let card_db_ref = Arc::clone(&card_db);
    let hero_name_resolver =
        move |card_id: &str| -> Option<String> { card_db_ref.hero_name(card_id).map(String::from) };

    // Process event through controller
    let state_changes = controller.process_event(event, Some(&hero_name_resolver));

    // Dispatch each state change to the UI
    for change in state_changes {
        match change {
            StateChange::GameStarted => {
                // Use the pending game_id from CREATE_GAME log line, or generate fallback
                let game_id = pending_game_id.take().unwrap_or_else(|| {
                    warn!("No pending game_id from log timestamp, using fallback");
                    ScreenshotStorage::generate_game_id()
                });
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::Started { game_id }));
            }

            StateChange::GameEnded {
                placement,
                hero_card_id,
                duration_secs,
            } => {
                info!(
                    "Game ended - placement: {:?}, hero: {:?}, duration: {:?}s",
                    placement, hero_card_id, duration_secs
                );

                // Send GameEnded to hide overlay
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::Ended));
            }

            StateChange::TurnAdvanced(turn) => {
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::TurnChanged(turn)));
            }

            StateChange::HeroSelectionStarted => {
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::HeroSelectionStarted));
            }

            StateChange::RecruitStarted => {
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::RecruitStarted));
            }

            StateChange::CombatStarted { next_opponent_id } => {
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::CombatStarted));

                // Trigger screenshot capture for opponent board
                // Only if we have the opponent ID and we're not in catchup mode
                if !controller.is_catchup()
                    && let Some(opponent_id) = next_opponent_id
                {
                    let turn = controller.state().bg_turn().max(0) as u32;
                    info!(
                        "Triggering screenshot capture for opponent {} (turn {})",
                        opponent_id, turn
                    );
                    let _ =
                        ui_tx.send_blocking(UiCommand::Opponent(OpponentCommand::CaptureBoard {
                            player_id: opponent_id,
                            turn,
                        }));

                    // Snapshot the game state for combat simulation. The
                    // controller state is exclusively owned here (no lock),
                    // so deep-copying the input JSON is the whole
                    // "snapshot" — no lock is held across the await below.
                    match build_battle_input(controller.state(), Some(opponent_id)) {
                        Ok(battle_input) => {
                            let opponent_name = controller
                                .state()
                                .player_by_number(opponent_id)
                                .map(|p| p.name.clone())
                                .filter(|n| !n.is_empty())
                                .unwrap_or_else(|| format!("player {opponent_id}"));
                            info!(
                                "Dispatching combat simulation vs {} (turn {})",
                                opponent_name, turn
                            );
                            tokio::spawn(run_simulation_task(
                                Arc::clone(&simulator),
                                battle_input,
                                opponent_name,
                                ui_tx.clone(),
                            ));
                        }
                        Err(e) => {
                            // Snapshot incomplete → transient failure: hide the
                            // odds panel for this combat, never block log
                            // processing (ticket 05 error policy).
                            debug!("Skipping combat simulation (turn {}): {e}", turn);
                            let _ = ui_tx.send_blocking(UiCommand::Odds(
                                OddsCommand::TransientFailed {
                                    opponent_name: String::new(),
                                },
                            ));
                        }
                    }
                }
            }

            StateChange::HeroChoicesAvailable { choices } => {
                let _ = ui_tx.send_blocking(UiCommand::HeroPicking(
                    HeroPickingCommand::ChoicesAvailable {
                        choices: choices.clone(),
                    },
                ));

                // Spawn async task to fetch hero stats from API
                let tx_clone = ui_tx.clone();
                let card_db_clone = Arc::clone(&card_db);
                let client_clone = Arc::clone(&hsreplay_client);
                tokio::spawn(async move {
                    fetch_hero_stats(choices, tx_clone, card_db_clone, client_clone).await;
                });
            }

            StateChange::HeroSelected { entity_id, card_id } => {
                let _ = ui_tx.send_blocking(UiCommand::HeroPicking(HeroPickingCommand::Selected {
                    entity_id,
                    card_id,
                }));
            }

            StateChange::OpponentListUpdated {
                player_numbers,
                player_names,
            } => {
                let _ = ui_tx.send_blocking(UiCommand::Opponent(OpponentCommand::ListUpdated {
                    player_numbers,
                    player_names,
                }));
            }

            StateChange::LocalPlayerIdentified {
                entity_id: _,
                account_hi,
                account_lo,
            } => {
                // Set up HSReplay client with account IDs for trial token activation
                let client_clone = Arc::clone(&hsreplay_client);
                tokio::spawn(async move {
                    client_clone.set_account_ids(account_hi, account_lo).await;
                });
            }

            StateChange::PlayerHealthChanged {
                player_number: _,
                health: _,
            } => {
                // Health changes are tracked in GameState but not currently sent to UI
                // This could be added to UiMessage if we want to display health overlays
            }
        }
    }

    // Special handling for HeroChoicesAvailable that needs the original choices
    // (This is handled above in the StateChange match, but kept here as comment for clarity)
    // The hero_choices capture above is now unused since we get choices from StateChange
    let _ = hero_choices; // Suppress unused warning
}
