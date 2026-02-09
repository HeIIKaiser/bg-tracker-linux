//! Battlegrounds Tracker - Main Entry Point
//!
//! A native Linux application for tracking Hearthstone Battlegrounds games.
//!
//! Architecture:
//! - GTK4 runs on the main thread (owns the glib main loop)
//! - Tokio runtime runs on a background thread for async log processing
//! - UI updates are sent via async-channel from tokio to GTK4

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use anyhow::Result;
use gtk4::glib;
use tracing::{debug, info, warn, Level};
use tracing_subscriber::FmtSubscriber;

use battlegrounds_tracker::core::game_state::{BgPhase, BgPlayer, GameState};
use battlegrounds_tracker::core::game_tag::GameTag;
use battlegrounds_tracker::services::log_parser::LogParser;
use battlegrounds_tracker::services::log_watcher::LogWatcher;
use battlegrounds_tracker::ui::panels::turn_counter::TurnCounterPanel;
use battlegrounds_tracker::ui::{
    BgTrackerApp, GameViewModel, OverlayWindow, PanelContainer, UiMessage,
};
use battlegrounds_tracker::LogEvent;

fn main() -> glib::ExitCode {
    // Initialize logging
    FmtSubscriber::builder()
        .with_max_level(Level::DEBUG)
        .with_target(false)
        .with_thread_ids(false)
        .with_file(false)
        .with_line_number(false)
        .init();

    info!("Battlegrounds Tracker starting...");

    // Determine log path from args or use default
    let log_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(LogWatcher::default_log_path);

    info!("Will watch log file: {:?}", log_path);

    // Create shared viewmodel
    let viewmodel = Arc::new(GameViewModel::new());

    // Create async channel for UI updates
    let (tx, rx) = battlegrounds_tracker::ui::viewmodel::create_ui_channel();

    // Spawn tokio runtime on a background thread
    let _bg_thread = thread::spawn(move || {
        // Create a new tokio runtime for this thread
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("Failed to create tokio runtime");

        rt.block_on(async move {
            if let Err(e) = run_log_watcher(log_path, tx).await {
                warn!("Log watcher error: {}", e);
            }
        });
    });

    // Create and run the GTK4 application
    let app = BgTrackerApp::new();

    // Clone viewmodel for startup handler
    let startup_viewmodel = Arc::clone(&viewmodel);

    app.connect_startup(move |_app| {
        info!("GTK4 application startup");
        // Load CSS for panels
        load_panel_css();
        // Viewmodel is ready
        debug!("Viewmodel initialized: turn={}", startup_viewmodel.turn());
    });

    // Clone viewmodel for activate handler
    let activate_viewmodel = Arc::clone(&viewmodel);

    app.connect_activate(move |gtk_app| {
        info!("GTK4 application activate");

        // Create overlay window (only on Wayland)
        let overlay = match OverlayWindow::new(gtk_app) {
            Some(o) => o,
            None => {
                warn!("Could not create overlay (requires Wayland). Running in headless mode.");
                return;
            }
        };

        // Create panel container
        let mut panel_container = PanelContainer::new();

        // Create and register turn counter panel
        let turn_panel = TurnCounterPanel::new(Arc::clone(&activate_viewmodel));
        // Position in top-right area (will be adjusted based on screen)
        panel_container.register(turn_panel, 50.0, 50.0);

        // Set panel container as overlay child
        overlay.set_child(Some(panel_container.widget()));

        // Show the overlay
        overlay.show();
        info!("Overlay window displayed");

        // Clone for the message handler closure
        let handler_viewmodel = Arc::clone(&activate_viewmodel);

        // Set up message receiver in the glib main context
        let rx_clone = rx.clone();
        glib::spawn_future_local(async move {
            while let Ok(message) = rx_clone.recv().await {
                debug!("UI received message: {:?}", message);

                // Update viewmodel
                handler_viewmodel.handle_message(&message);

                // Update all panels
                panel_container.update_all();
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
    let css = gtk4::CssProvider::new();
    css.load_from_string(
        r"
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
        ",
    );

    gtk4::style_context_add_provider_for_display(
        &gtk4::gdk::Display::default().expect("Could not get default display"),
        &css,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// Run the log watcher on the tokio runtime.
async fn run_log_watcher(
    log_path: PathBuf,
    tx: async_channel::Sender<UiMessage>,
) -> Result<()> {
    info!("Starting log watcher for: {:?}", log_path);

    // Create components
    let watcher = LogWatcher::new(&log_path);
    let mut parser = LogParser::new();
    let mut game_state = GameState::new();

    // Start watching
    let mut rx = watcher.watch().await?;

    info!("Watching for log changes... Press Ctrl+C to exit.");

    let mut lines_received = 0u64;
    let mut events_parsed = 0u64;
    let mut last_report = std::time::Instant::now();

    while let Some(line) = rx.recv().await {
        // Check for catchup complete marker
        if line == LogWatcher::CATCHUP_COMPLETE_MARKER {
            info!("Catchup complete - current state: turn={}, is_bg={}, phase={:?}",
                game_state.bg_turn(),
                game_state.is_battlegrounds(),
                game_state.phase()
            );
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
            handle_event(&mut game_state, event, &tx);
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

            // Notify UI of game start
            let _ = ui_tx.send_blocking(UiMessage::GameStarted);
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
                | GameTag::PlayerLeaderboardPlace => {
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
                    // 5 = MAIN_READY
                    // etc.
                    info!(
                        "Step={} (current phase: {:?}, turn: {}, bg_turn: {})",
                        value,
                        state.phase(),
                        state.turn(),
                        state.bg_turn()
                    );
                    if value == 1 && state.turn() == 0 {
                        state.set_phase(BgPhase::HeroSelection);
                        info!("Phase: Hero Selection (Step=BEGIN_MULLIGAN detected)");
                        let _ = ui_tx.send_blocking(UiMessage::HeroSelectionStarted);
                    }
                }
                GameTag::CurrentPlayer => {
                    info!(
                        "CurrentPlayer={} for entity {} (phase: {:?}, bg_turn: {})",
                        value,
                        entity_id,
                        state.phase(),
                        state.bg_turn()
                    );
                    if state.phase() == BgPhase::HeroSelection && value > 0 {
                        // Transitioning out of hero selection into first recruit phase
                        state.set_phase(BgPhase::Recruit);
                        let bg_turn = state.increment_bg_turn();
                        info!("Phase: Recruit (Turn {}) - first recruit after hero selection", bg_turn);
                        // Safety: bg_turn starts at 0 and only increments, so it's always >= 0
                        // and fits in u32. Using expect() since negative turn would be a bug.
                        let ui_turn = u32::try_from(bg_turn)
                            .expect("bg_turn should never be negative");
                        let _ = ui_tx.send_blocking(UiMessage::TurnChanged(ui_turn));
                        let _ = ui_tx.send_blocking(UiMessage::RecruitStarted);
                    }
                }
                GameTag::PlayerLeaderboardPlace => {
                    // Only log significant placements (1st place or eliminated 5-8)
                    // and only for local player to reduce spam
                    if let Some(local_id) = state.local_player_id()
                        && entity_id == local_id
                        && (value == 1 || value >= 5)
                    {
                        info!("Your placement: {}", value);

                        // Game ended if placement is set
                        if value >= 5 || value == 1 {
                            let _ = ui_tx.send_blocking(UiMessage::GameEnded);
                        }
                    }
                }
                GameTag::BoardVisualState => {
                    // Board visual state changes indicate phase transitions
                    // 1 = Shop/Recruit phase, 2 = Combat phase
                    info!(
                        "BoardVisualState={} (current phase: {:?}, bg_turn: {})",
                        value,
                        state.phase(),
                        state.bg_turn()
                    );
                    if value == 2 && state.phase() != BgPhase::Combat {
                        state.set_phase(BgPhase::Combat);
                        info!("Phase: Combat (Turn {})", state.bg_turn());
                        let _ = ui_tx.send_blocking(UiMessage::CombatStarted);
                    } else if value == 1 && state.phase() == BgPhase::Combat {
                        // Transitioning from combat back to recruit = new BG turn
                        state.set_phase(BgPhase::Recruit);
                        let bg_turn = state.increment_bg_turn();
                        info!("Phase: Recruit (Turn {})", bg_turn);
                        // Safety: bg_turn starts at 0 and only increments, so it's always >= 0
                        // and fits in u32. Using expect() since negative turn would be a bug.
                        let ui_turn = u32::try_from(bg_turn)
                            .expect("bg_turn should never be negative");
                        let _ = ui_tx.send_blocking(UiMessage::TurnChanged(ui_turn));
                        let _ = ui_tx.send_blocking(UiMessage::RecruitStarted);
                    } else if value == 1 {
                        // Log when we see BoardVisualState=1 but don't increment
                        // (helps diagnose if it's coming at unexpected times)
                        info!(
                            "BoardVisualState=1 but phase is {:?}, not incrementing turn",
                            state.phase()
                        );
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
                    cid.contains("BaconShop") || cid.contains("TB_BaconShop") || cid.starts_with("BG")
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
            if is_bg_hero
                && let Some(controller_id) = controller
            {
                // Only link heroes that are in PLAY zone (zone == 1) or for player 1 initially
                // During hero selection, heroes may not be in PLAY yet
                let in_play = zone == Some(1);
                let is_local_player = controller_id == 1;

                if in_play || is_local_player {
                    // Find the player with matching controller/player_id
                    // In BG, player entities have entity_id = controller_id + 1
                    // (GameEntity=1, Player1=2, Player2=3, etc.)
                    let player_entity_id = controller_id + 1;
                    if let Some(player) = state.player_by_entity_mut(player_entity_id) {
                        player.hero_entity_id = Some(entity_id);
                        player.hero_card_id = card_id.clone();
                        info!(
                            "Linked hero {} (id={}) to {} (entity {})",
                            card_id.as_deref().unwrap_or("unknown"),
                            entity_id,
                            player.name,
                            player.entity_id
                        );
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
        } => {
            info!("Player {}: entity_id={}", player_id, entity_id);

            // Create a BgPlayer for this player
            let player_name = if name.is_empty() {
                format!("Player {}", player_id)
            } else {
                name
            };

            let mut player = BgPlayer {
                entity_id,
                name: player_name,
                ..Default::default()
            };

            // Mark as local player if player_id is 1 (typically the local player)
            // This heuristic may need refinement based on actual log patterns
            if player_id == 1 {
                player.is_local = true;
                state.set_local_player_id(entity_id);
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

        LogEvent::Unknown(_) => {
            // Ignore unknown events
        }
    }
}
