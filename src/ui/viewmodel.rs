//! ViewModel infrastructure for cross-thread UI updates.
//!
//! Provides a message-based system for updating the UI from the
//! background log processing thread.

use async_channel::{Receiver, Sender};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::services::log_parser::HeroChoice;
use crate::services::x11_geometry::WindowGeometry;
use crate::ui::hero_picking_viewmodel::HeroStatsDisplay;

/// Messages sent from the log processing thread to update the UI.
#[derive(Debug, Clone)]
pub enum UiMessage {
    /// Turn number has changed.
    TurnChanged(u32),
    /// A new game has started.
    GameStarted {
        /// Unique identifier for this game, derived from log timestamp.
        /// Used for screenshot storage persistence across tracker restarts.
        game_id: String,
    },
    /// The current game has ended.
    GameEnded,
    /// Hero selection phase started with hero choices.
    HeroSelectionStarted,
    /// Combat phase started.
    CombatStarted,
    /// Recruit phase started.
    RecruitStarted,
    /// Capture screenshot of opponent's board at combat start.
    CaptureOpponentBoard {
        /// The opponent player's ID whose board should be captured.
        player_id: i32,
        /// Current turn number when capture was triggered.
        turn: u32,
    },
    /// Cursor entered an opponent portrait in the leaderboard.
    OpponentHoverEnter {
        /// The opponent player's ID.
        player_id: i32,
        /// Cursor X position (screen coordinates).
        cursor_x: i32,
        /// Cursor Y position (screen coordinates).
        cursor_y: i32,
    },
    /// Cursor left all opponent portraits.
    OpponentHoverLeave,
    /// Mid-game catchup has completed.
    /// Sent after all historical events have been processed and before tail mode begins.
    CatchupComplete {
        /// Current turn number after catchup (0 if no game active).
        turn: u32,
        /// Whether a game is currently active after catchup.
        is_game_active: bool,
        /// Game ID for screenshot storage persistence (if game is active).
        /// Derived from CREATE_GAME log timestamp during catchup.
        game_id: Option<String>,
    },
    /// Hearthstone process started running.
    HearthstoneRunning,
    /// Hearthstone process stopped.
    HearthstoneStopped,
    /// Hearthstone window geometry changed.
    GeometryChanged(WindowGeometry),
    /// Hearthstone window geometry lost (window closed but process may still run).
    GeometryLost,
    /// Hero choices are available (hero selection phase).
    HeroChoicesAvailable {
        /// Available hero choices
        choices: Vec<HeroChoice>,
    },
    /// Hero stats loaded from API.
    HeroStatsLoaded {
        /// Stats by DBF ID
        stats: Vec<(i32, HeroStatsDisplay)>,
    },
    /// Hero guides loaded from API.
    HeroGuidesLoaded {
        /// Guides by DBF ID
        guides: Vec<(i32, String)>,
    },
    /// Opponent list updated (for hover detection).
    /// Sent when leaderboard order changes or players are eliminated.
    OpponentListUpdated {
        /// Player numbers in leaderboard order (1-8), excluding local player.
        player_numbers: Vec<i32>,
        /// Player names keyed by player number.
        player_names: std::collections::HashMap<i32, String>,
    },
    /// DBF IDs resolved for hero choices.
    /// Sent before stats/guides to allow matching by DBF ID.
    HeroDbfIdsResolved {
        /// Card ID to DBF ID mapping
        card_id_to_dbf_id: Vec<(String, i32)>,
    },
    /// Hero stats loading failed.
    HeroStatsError {
        /// Error message
        message: String,
    },
    /// A hero was selected (hero selection complete).
    HeroSelected {
        /// Entity ID of selected hero
        entity_id: u32,
        /// Card ID of selected hero
        card_id: String,
    },
    /// A game result was recorded to the session.
    /// Sent after successfully recording a game to the database.
    GameRecorded {
        /// The placement achieved (1-8)
        placement: i32,
        /// Hero card ID used in the game
        hero_card_id: Option<String>,
        /// Duration of the game in seconds
        duration_secs: Option<u64>,
    },
}

/// Shared game state for UI display.
///
/// Uses atomic operations for thread-safe access without locks.
#[derive(Debug)]
pub struct GameViewModel {
    /// Current turn number (0 if no game active).
    turn: AtomicU32,
    /// Whether a game is currently active.
    is_game_active: AtomicBool,
}

impl GameViewModel {
    /// Create a new game view model.
    pub fn new() -> Self {
        Self {
            turn: AtomicU32::new(0),
            is_game_active: AtomicBool::new(false),
        }
    }

    /// Get the current turn number.
    pub fn turn(&self) -> u32 {
        self.turn.load(Ordering::Relaxed)
    }

    /// Set the current turn number.
    pub fn set_turn(&self, turn: u32) {
        self.turn.store(turn, Ordering::Relaxed);
    }

    /// Check if a game is currently active.
    pub fn is_game_active(&self) -> bool {
        self.is_game_active.load(Ordering::Relaxed)
    }

    /// Set the game active state.
    pub fn set_game_active(&self, active: bool) {
        self.is_game_active.store(active, Ordering::Relaxed);
    }

    /// Process a UI message and update state accordingly.
    pub fn handle_message(&self, message: &UiMessage) {
        match message {
            UiMessage::TurnChanged(turn) => {
                self.set_turn(*turn);
            }
            UiMessage::GameStarted { .. } => {
                self.set_game_active(true);
                self.set_turn(0);
            }
            UiMessage::GameEnded => {
                self.set_game_active(false);
            }
            UiMessage::HeroSelectionStarted
            | UiMessage::CombatStarted
            | UiMessage::RecruitStarted
            | UiMessage::CaptureOpponentBoard { .. }
            | UiMessage::OpponentHoverEnter { .. }
            | UiMessage::OpponentHoverLeave => {
                // Phase changes, screenshot capture, and hover events don't affect current state fields
                // These are handled by their respective UI components
            }
            UiMessage::HearthstoneRunning
            | UiMessage::HearthstoneStopped
            | UiMessage::GeometryChanged(_)
            | UiMessage::GeometryLost => {
                // Window visibility and geometry are handled directly in main.rs
                // These don't affect the game viewmodel state
            }
            UiMessage::HeroChoicesAvailable { .. }
            | UiMessage::HeroStatsLoaded { .. }
            | UiMessage::HeroGuidesLoaded { .. }
            | UiMessage::HeroDbfIdsResolved { .. }
            | UiMessage::HeroStatsError { .. }
            | UiMessage::HeroSelected { .. }
            | UiMessage::OpponentListUpdated { .. }
            | UiMessage::GameRecorded { .. } => {
                // Hero picking events are handled by HeroPickingViewModel
                // Opponent list updates are handled by hover detection code
                // Game recorded events are handled by SessionViewModel
                // These don't affect the basic game viewmodel state
            }
            UiMessage::CatchupComplete {
                turn,
                is_game_active,
                game_id: _,
            } => {
                self.set_turn(*turn);
                self.set_game_active(*is_game_active);
            }
        }
    }
}

impl Default for GameViewModel {
    fn default() -> Self {
        Self::new()
    }
}

/// Create an async channel for sending UI messages from background threads.
///
/// Uses a bounded channel with capacity of 1000 messages to provide backpressure
/// during rapid log parsing (e.g., catchup mode). If the channel fills up,
/// senders will block until the GTK main loop processes messages.
///
/// Returns a tuple of (Sender, Receiver) where:
/// - Sender can be cloned and sent to background threads
/// - Receiver should be consumed in the glib main context using spawn_future_local
pub fn create_ui_channel() -> (Sender<UiMessage>, Receiver<UiMessage>) {
    async_channel::bounded(1000)
}

/// Handle for sending UI messages from background threads.
#[derive(Clone)]
pub struct UiSender {
    sender: Sender<UiMessage>,
}

impl UiSender {
    /// Create a new UI sender from an async-channel Sender.
    pub fn new(sender: Sender<UiMessage>) -> Self {
        Self { sender }
    }

    /// Send a UI message.
    ///
    /// Returns an error if the receiver has been dropped.
    pub fn send(&self, message: UiMessage) -> Result<(), async_channel::SendError<UiMessage>> {
        self.sender.send_blocking(message)
    }

    /// Send a turn changed message.
    pub fn send_turn_changed(&self, turn: u32) -> Result<(), async_channel::SendError<UiMessage>> {
        self.send(UiMessage::TurnChanged(turn))
    }

    /// Send a game started message.
    pub fn send_game_started(
        &self,
        game_id: String,
    ) -> Result<(), async_channel::SendError<UiMessage>> {
        self.send(UiMessage::GameStarted { game_id })
    }

    /// Send a game ended message.
    pub fn send_game_ended(&self) -> Result<(), async_channel::SendError<UiMessage>> {
        self.send(UiMessage::GameEnded)
    }

    /// Send a catchup complete message.
    pub fn send_catchup_complete(
        &self,
        turn: u32,
        is_game_active: bool,
        game_id: Option<String>,
    ) -> Result<(), async_channel::SendError<UiMessage>> {
        self.send(UiMessage::CatchupComplete {
            turn,
            is_game_active,
            game_id,
        })
    }
}
