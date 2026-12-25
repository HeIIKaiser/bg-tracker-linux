//! Services for external interactions.
//!
//! This module contains services for log file watching,
//! parsing, window detection, and API integrations.

pub mod api;
pub mod card_art;
pub mod game_history;
pub mod game_recap;
pub mod timewarp_seen;
pub mod history_import;
pub mod game_id;
pub mod hover_detector;
pub mod hs_memory;
pub mod leaderboard;
pub mod minion_pool;
pub mod mmr;
pub mod log_parser;
pub mod log_watcher;
pub mod odds_track;
pub mod opponent_board;
pub mod sim_mapper;
pub mod session;
pub mod simulator;
pub mod tier_history;
pub mod updater;
pub mod window_detector;
pub mod x11_geometry;
