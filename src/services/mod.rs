//! Services for external interactions.
//!
//! This module contains services for log file watching,
//! parsing, window detection, and API integrations.

pub mod api;
pub mod card_art;
pub mod hover_detector;
pub mod log_parser;
pub mod log_watcher;
pub mod opponent_board;
pub mod screen_capture;
pub mod sim_mapper;
pub mod simulator;
pub mod window_detector;
pub mod x11_geometry;
