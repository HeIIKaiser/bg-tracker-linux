//! SQLite database for session tracking and game persistence.
//!
//! Stores game records and session statistics using SQLite with WAL mode
//! for crash recovery. Database is stored at `$XDG_DATA_HOME/battlegrounds-tracker/tracker.db`.

use std::path::PathBuf;

use directories::ProjectDirs;
use rusqlite::{Connection, Result as SqliteResult};
use tracing::{debug, info};

/// A game record stored in the database.
#[derive(Debug, Clone)]
pub struct GameRecord {
    /// Auto-generated primary key.
    pub id: i64,
    /// Session this game belongs to.
    pub session_id: i64,
    /// Hero card ID (e.g., "BG_Hero_Hooktusk").
    pub hero_card_id: String,
    /// Final placement (1-8).
    pub placement: i32,
    /// Game duration in seconds (optional).
    pub duration_secs: Option<i64>,
    /// When the game was played (ISO8601).
    pub played_at: String,
}

/// A session record stored in the database.
#[derive(Debug, Clone)]
pub struct Session {
    /// Auto-generated primary key.
    pub id: i64,
    /// When the session started (ISO8601).
    pub started_at: String,
    /// When the session ended (ISO8601), None if still active.
    pub ended_at: Option<String>,
    /// Optional user notes.
    pub notes: Option<String>,
}

/// Aggregate statistics for a session.
#[derive(Debug, Clone, Default)]
pub struct SessionStats {
    /// Number of games played.
    pub games_played: u32,
    /// Sum of all placements (for calculating average).
    pub total_placement: u32,
    /// Number of games finishing in top 4.
    pub top4_count: u32,
    /// Number of first-place finishes.
    pub first_place_count: u32,
}

/// SQLite database wrapper for session tracking.
pub struct Database {
    conn: Connection,
}

impl Database {
    /// Creates or opens the database at the XDG data directory.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be created or opened.
    pub fn new() -> SqliteResult<Self> {
        let db_path = Self::database_path();

        // Ensure parent directory exists
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                rusqlite::Error::InvalidPath(
                    format!("Failed to create data directory: {}", e).into(),
                )
            })?;
        }

        info!("Opening database at: {}", db_path.display());
        let conn = Connection::open(&db_path)?;

        let mut db = Self { conn };
        db.initialize_schema()?;
        db.enable_wal_mode()?;

        Ok(db)
    }

    /// Creates an in-memory database for testing.
    #[cfg(test)]
    pub fn new_in_memory() -> SqliteResult<Self> {
        let conn = Connection::open_in_memory()?;
        let mut db = Self { conn };
        db.initialize_schema()?;
        Ok(db)
    }

    /// Returns the path to the database file.
    pub fn database_path() -> PathBuf {
        if let Some(proj_dirs) = ProjectDirs::from("", "", "battlegrounds-tracker") {
            proj_dirs.data_dir().join("tracker.db")
        } else {
            // Fallback to home directory
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("battlegrounds-tracker")
                .join("tracker.db")
        }
    }

    /// Initializes the database schema if not present.
    fn initialize_schema(&mut self) -> SqliteResult<()> {
        debug!("Initializing database schema");

        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS sessions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                started_at TEXT NOT NULL,
                ended_at TEXT,
                notes TEXT
            );

            CREATE TABLE IF NOT EXISTS games (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id INTEGER NOT NULL,
                hero_card_id TEXT NOT NULL,
                placement INTEGER NOT NULL CHECK (placement >= 1 AND placement <= 8),
                duration_secs INTEGER,
                played_at TEXT NOT NULL,
                FOREIGN KEY (session_id) REFERENCES sessions(id)
            );

            CREATE INDEX IF NOT EXISTS idx_games_session ON games(session_id);
            CREATE INDEX IF NOT EXISTS idx_games_played_at ON games(played_at);
            "#,
        )?;

        Ok(())
    }

    /// Enables WAL mode for better crash recovery.
    fn enable_wal_mode(&self) -> SqliteResult<()> {
        debug!("Enabling WAL mode");
        self.conn.pragma_update(None, "journal_mode", "WAL")?;
        Ok(())
    }

    /// Gets the current active session, or creates a new one if none exists.
    pub fn get_or_create_session(&self) -> SqliteResult<Session> {
        // Try to find an active session (ended_at is NULL)
        let result = self.conn.query_row(
            "SELECT id, started_at, ended_at, notes FROM sessions WHERE ended_at IS NULL ORDER BY id DESC LIMIT 1",
            [],
            |row| {
                Ok(Session {
                    id: row.get(0)?,
                    started_at: row.get(1)?,
                    ended_at: row.get(2)?,
                    notes: row.get(3)?,
                })
            },
        );

        match result {
            Ok(session) => {
                debug!("Found active session: {}", session.id);
                Ok(session)
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                debug!("No active session found, creating new one");
                self.create_session()
            }
            Err(e) => Err(e),
        }
    }

    /// Creates a new session.
    pub fn create_session(&self) -> SqliteResult<Session> {
        let now = chrono::Utc::now().to_rfc3339();

        self.conn
            .execute("INSERT INTO sessions (started_at) VALUES (?1)", [&now])?;

        let id = self.conn.last_insert_rowid();
        info!("Created new session: {}", id);

        Ok(Session {
            id,
            started_at: now,
            ended_at: None,
            notes: None,
        })
    }

    /// Ends the specified session by setting its ended_at timestamp.
    pub fn end_session(&self, session_id: i64) -> SqliteResult<()> {
        let now = chrono::Utc::now().to_rfc3339();

        self.conn.execute(
            "UPDATE sessions SET ended_at = ?1 WHERE id = ?2",
            rusqlite::params![now, session_id],
        )?;

        info!("Ended session: {}", session_id);
        Ok(())
    }

    /// Records a completed game.
    pub fn record_game(
        &self,
        session_id: i64,
        hero_card_id: &str,
        placement: i32,
        duration_secs: Option<u64>,
    ) -> SqliteResult<GameRecord> {
        let now = chrono::Utc::now().to_rfc3339();
        let duration = duration_secs.map(|d| d as i64);

        self.conn.execute(
            "INSERT INTO games (session_id, hero_card_id, placement, duration_secs, played_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![session_id, hero_card_id, placement, duration, now],
        )?;

        let id = self.conn.last_insert_rowid();
        info!(
            "Recorded game: session={}, hero={}, placement={}",
            session_id, hero_card_id, placement
        );

        Ok(GameRecord {
            id,
            session_id,
            hero_card_id: hero_card_id.to_string(),
            placement,
            duration_secs: duration,
            played_at: now,
        })
    }

    /// Gets all games for a session, ordered by played_at descending.
    pub fn get_games_for_session(&self, session_id: i64) -> SqliteResult<Vec<GameRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, session_id, hero_card_id, placement, duration_secs, played_at 
             FROM games WHERE session_id = ?1 ORDER BY played_at DESC",
        )?;

        let games = stmt.query_map([session_id], |row| {
            Ok(GameRecord {
                id: row.get(0)?,
                session_id: row.get(1)?,
                hero_card_id: row.get(2)?,
                placement: row.get(3)?,
                duration_secs: row.get(4)?,
                played_at: row.get(5)?,
            })
        })?;

        games.collect()
    }

    /// Gets aggregate statistics for a session.
    pub fn get_session_stats(&self, session_id: i64) -> SqliteResult<SessionStats> {
        let result = self.conn.query_row(
            r#"
            SELECT 
                COUNT(*) as games_played,
                COALESCE(SUM(placement), 0) as total_placement,
                COALESCE(SUM(CASE WHEN placement <= 4 THEN 1 ELSE 0 END), 0) as top4_count,
                COALESCE(SUM(CASE WHEN placement = 1 THEN 1 ELSE 0 END), 0) as first_place_count
            FROM games 
            WHERE session_id = ?1
            "#,
            [session_id],
            |row| {
                Ok(SessionStats {
                    games_played: row.get::<_, i64>(0)? as u32,
                    total_placement: row.get::<_, i64>(1)? as u32,
                    top4_count: row.get::<_, i64>(2)? as u32,
                    first_place_count: row.get::<_, i64>(3)? as u32,
                })
            },
        );

        match result {
            Ok(stats) => Ok(stats),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(SessionStats::default()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_database_initialization() {
        let db = Database::new_in_memory().expect("Failed to create in-memory database");

        // Verify tables exist by trying to query them
        let session_count: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))
            .expect("sessions table should exist");
        assert_eq!(session_count, 0);

        let game_count: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM games", [], |row| row.get(0))
            .expect("games table should exist");
        assert_eq!(game_count, 0);
    }

    #[test]
    fn test_create_session() {
        let db = Database::new_in_memory().expect("Failed to create database");

        let session = db.create_session().expect("Failed to create session");

        assert_eq!(session.id, 1);
        assert!(session.ended_at.is_none());
        assert!(session.notes.is_none());
    }

    #[test]
    fn test_get_or_create_session_creates_when_empty() {
        let db = Database::new_in_memory().expect("Failed to create database");

        let session = db
            .get_or_create_session()
            .expect("Failed to get/create session");

        assert_eq!(session.id, 1);
        assert!(session.ended_at.is_none());
    }

    #[test]
    fn test_get_or_create_session_returns_existing() {
        let db = Database::new_in_memory().expect("Failed to create database");

        let session1 = db.create_session().expect("Failed to create session");
        let session2 = db.get_or_create_session().expect("Failed to get session");

        assert_eq!(session1.id, session2.id);
    }

    #[test]
    fn test_get_or_create_session_after_ending() {
        let db = Database::new_in_memory().expect("Failed to create database");

        let session1 = db.create_session().expect("Failed to create session");
        db.end_session(session1.id).expect("Failed to end session");

        let session2 = db
            .get_or_create_session()
            .expect("Failed to get/create session");

        assert_ne!(session1.id, session2.id);
        assert_eq!(session2.id, 2);
    }

    #[test]
    fn test_record_game() {
        let db = Database::new_in_memory().expect("Failed to create database");
        let session = db.create_session().expect("Failed to create session");

        let game = db
            .record_game(session.id, "BG_Hero_Hooktusk", 2, Some(900))
            .expect("Failed to record game");

        assert_eq!(game.session_id, session.id);
        assert_eq!(game.hero_card_id, "BG_Hero_Hooktusk");
        assert_eq!(game.placement, 2);
        assert_eq!(game.duration_secs, Some(900));
    }

    #[test]
    fn test_get_games_for_session() {
        let db = Database::new_in_memory().expect("Failed to create database");
        let session = db.create_session().expect("Failed to create session");

        db.record_game(session.id, "BG_Hero_Hooktusk", 2, None)
            .unwrap();
        db.record_game(session.id, "BG_Hero_Finley", 1, None)
            .unwrap();
        db.record_game(session.id, "BG_Hero_Ragnaros", 5, None)
            .unwrap();

        let games = db
            .get_games_for_session(session.id)
            .expect("Failed to get games");

        assert_eq!(games.len(), 3);
        // Should be ordered by played_at descending (most recent first)
        assert_eq!(games[0].hero_card_id, "BG_Hero_Ragnaros");
    }

    #[test]
    fn test_get_session_stats() {
        let db = Database::new_in_memory().expect("Failed to create database");
        let session = db.create_session().expect("Failed to create session");

        db.record_game(session.id, "Hero1", 1, None).unwrap();
        db.record_game(session.id, "Hero2", 2, None).unwrap();
        db.record_game(session.id, "Hero3", 5, None).unwrap();
        db.record_game(session.id, "Hero4", 3, None).unwrap();

        let stats = db
            .get_session_stats(session.id)
            .expect("Failed to get stats");

        assert_eq!(stats.games_played, 4);
        assert_eq!(stats.total_placement, 11); // 1+2+5+3
        assert_eq!(stats.top4_count, 3); // placements 1, 2, 3
        assert_eq!(stats.first_place_count, 1);
    }

    #[test]
    fn test_get_session_stats_empty() {
        let db = Database::new_in_memory().expect("Failed to create database");
        let session = db.create_session().expect("Failed to create session");

        let stats = db
            .get_session_stats(session.id)
            .expect("Failed to get stats");

        assert_eq!(stats.games_played, 0);
        assert_eq!(stats.total_placement, 0);
        assert_eq!(stats.top4_count, 0);
        assert_eq!(stats.first_place_count, 0);
    }

    #[test]
    fn test_placement_constraint() {
        let db = Database::new_in_memory().expect("Failed to create database");
        let session = db.create_session().expect("Failed to create session");

        // Placement 0 should fail
        let result = db.record_game(session.id, "Hero", 0, None);
        assert!(result.is_err());

        // Placement 9 should fail
        let result = db.record_game(session.id, "Hero", 9, None);
        assert!(result.is_err());

        // Placement 1 should succeed
        let result = db.record_game(session.id, "Hero", 1, None);
        assert!(result.is_ok());

        // Placement 8 should succeed
        let result = db.record_game(session.id, "Hero", 8, None);
        assert!(result.is_ok());
    }
}
