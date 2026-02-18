//! Data management modules for card database, game data, and persistence.

pub mod cards;
pub mod config;
pub mod database;

pub use cards::{CardDatabase, CardInfo};
pub use config::Config;
pub use database::{Database, GameRecord, Session, SessionStats};
