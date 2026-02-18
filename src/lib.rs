//! Battlegrounds Tracker for Linux
//!
//! A native Linux application for tracking Hearthstone Battlegrounds games.
//! Parses Power.log to track game state and provide overlay information.

pub mod controller;
pub mod core;
pub mod data;
pub mod services;
pub mod ui;
pub mod utils;

// Re-export commonly used types
pub use controller::{GameController, StateChange};
pub use core::entity::{Entity, EntityManager};
pub use core::game_state::{BgPhase, GameState};
pub use core::game_tag::GameTag;
pub use data::cards::{CardDatabase, CardInfo};
pub use data::config::Config;
pub use data::database::{Database, GameRecord, Session, SessionStats};
pub use services::log_parser::{LogEvent, LogParser};
pub use services::log_watcher::LogWatcher;
pub use services::window_detector::{WindowDetector, WindowDetectorEvent};
