//! Log file watcher service.
//!
//! Watches the Hearthstone Power.log file for changes and
//! emits new lines as they are written.

use std::fs;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use thiserror::Error;
use tokio::fs::File;
use tokio::io::{AsyncBufReadExt, AsyncSeekExt, BufReader, SeekFrom};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

/// Size of chunks for backward file scanning (64KB).
const BACKWARD_SCAN_CHUNK_SIZE: usize = 64 * 1024;

/// Errors that can occur while watching logs.
#[derive(Debug, Error)]
pub enum LogWatcherError {
    #[error("Failed to watch file: {0}")]
    WatchError(#[from] notify::Error),

    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),

    #[error("Log file not found: {0}")]
    FileNotFound(PathBuf),

    #[error("Channel closed")]
    ChannelClosed,
}

/// Result type for log watcher operations.
pub type Result<T> = std::result::Result<T, LogWatcherError>;

/// Watches a log file and emits new lines.
pub struct LogWatcher {
    path: PathBuf,
}

impl LogWatcher {
    /// Creates a new log watcher for the given file path.
    #[must_use]
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    /// Returns the default Hearthstone log path for Linux.
    ///
    /// Searches known installation paths (Bottles, Steam/Proton) for Hearthstone
    /// log directories and returns the `Power.log` file from the newest session folder.
    ///
    /// Falls back to a static path if no installation is found.
    #[must_use]
    pub fn default_log_path() -> PathBuf {
        // Try each known base path
        for base_path in Self::get_logs_base_paths() {
            if base_path.exists() {
                debug!("Found Hearthstone Logs directory: {:?}", base_path);

                // Look for the newest session folder
                if let Some(session_folder) = Self::find_newest_log_folder(&base_path) {
                    let power_log = session_folder.join("Power.log");
                    info!("Using log file: {:?}", power_log);
                    return power_log;
                }

                // No session folders found, return base path with Power.log
                // (file may be created later when game starts)
                let power_log = base_path.join("Power.log");
                info!("No session folders found, using base path: {:?}", power_log);
                return power_log;
            }
        }

        // Fallback to legacy static path
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home".into());
        let fallback = PathBuf::from(home)
            .join(".local/share/Steam/steamapps/compatdata/477160/pfx/drive_c/users/steamuser/AppData/Local/Blizzard/Hearthstone/Logs/Power.log");
        warn!(
            "No Hearthstone installation found, using fallback: {:?}",
            fallback
        );
        fallback
    }

    /// Returns a list of known Hearthstone Logs directory paths for Linux.
    ///
    /// Checks in order:
    /// 1. Bottles (Flatpak) installation
    /// 2. Steam/Proton installation
    #[must_use]
    pub fn get_logs_base_paths() -> Vec<PathBuf> {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home".into());
        let home_path = PathBuf::from(&home);

        vec![
            // Bottles (Flatpak) - check first as it's the user's current setup
            home_path.join(".var/app/com.usebottles.bottles/data/bottles/bottles/Blizz/drive_c/Program Files (x86)/Hearthstone/Logs"),
            // Steam/Proton
            home_path.join(".local/share/Steam/steamapps/compatdata/477160/pfx/drive_c/users/steamuser/AppData/Local/Blizzard/Hearthstone/Logs"),
        ]
    }

    /// Finds the byte position of the most recent CREATE_GAME marker in the log file.
    ///
    /// Scans backward from EOF in chunks to efficiently locate the latest game start
    /// without reading the entire file. Returns the byte position at the start of the
    /// line containing CREATE_GAME, or None if no game is found.
    ///
    /// # Arguments
    /// * `path` - Path to the Power.log file
    ///
    /// # Returns
    /// * `Ok(Some(position))` - Byte position of the latest CREATE_GAME line start
    /// * `Ok(None)` - No CREATE_GAME found in the file
    /// * `Err(_)` - IO error occurred
    pub fn find_latest_game_position(path: &Path) -> std::io::Result<Option<u64>> {
        if !path.exists() {
            debug!("Log file does not exist: {:?}", path);
            return Ok(None);
        }

        let mut file = std::fs::File::open(path)?;
        let file_size = file.metadata()?.len();

        if file_size == 0 {
            debug!("Log file is empty");
            return Ok(None);
        }

        // Pattern we're looking for
        const PATTERN: &[u8] = b"CREATE_GAME";

        // Buffer for reading chunks, plus overlap for pattern spanning boundaries
        let mut buffer = vec![0u8; BACKWARD_SCAN_CHUNK_SIZE + PATTERN.len()];
        let mut overlap = Vec::new();

        // Track the last found position (we want the latest/closest to EOF)
        let mut last_found_position: Option<u64> = None;

        // Scan backward in chunks
        let mut chunk_end = file_size;

        while chunk_end > 0 {
            let chunk_start = chunk_end.saturating_sub(BACKWARD_SCAN_CHUNK_SIZE as u64);
            let chunk_len = (chunk_end - chunk_start) as usize;

            // Read the chunk
            file.seek(std::io::SeekFrom::Start(chunk_start))?;
            let _bytes_to_read = chunk_len + overlap.len().min(PATTERN.len() - 1);
            let read_len = chunk_len.min(buffer.len());
            file.read_exact(&mut buffer[..read_len])?;

            // Combine with overlap from previous chunk (which was closer to EOF)
            let search_data: Vec<u8> = if overlap.is_empty() {
                buffer[..read_len].to_vec()
            } else {
                let mut combined = buffer[..read_len].to_vec();
                combined.extend_from_slice(&overlap);
                combined
            };

            // Search for CREATE_GAME pattern (find last occurrence in this chunk)
            if let Some(rel_pos) = Self::find_pattern_reverse(&search_data, PATTERN) {
                // Found! Now find the start of this line
                let absolute_pos = chunk_start + rel_pos as u64;
                let line_start = Self::find_line_start(&mut file, absolute_pos)?;

                // Since we're scanning backward, the first match we find is the latest
                if last_found_position.is_none() {
                    last_found_position = Some(line_start);
                    debug!(
                        "Found CREATE_GAME at byte position {} (line starts at {})",
                        absolute_pos, line_start
                    );
                    // We found the latest one, no need to continue scanning
                    break;
                }
            }

            // Save overlap for next iteration (start of current chunk)
            overlap = buffer[..PATTERN.len().saturating_sub(1).min(read_len)].to_vec();

            chunk_end = chunk_start;
        }

        Ok(last_found_position)
    }

    /// Find the last occurrence of a pattern in a byte slice.
    fn find_pattern_reverse(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        if needle.is_empty() || haystack.len() < needle.len() {
            return None;
        }

        // Search from end to beginning
        for i in (0..=haystack.len() - needle.len()).rev() {
            if &haystack[i..i + needle.len()] == needle {
                return Some(i);
            }
        }
        None
    }

    /// Find the start of the line containing the given byte position.
    fn find_line_start(file: &mut std::fs::File, pos: u64) -> std::io::Result<u64> {
        if pos == 0 {
            return Ok(0);
        }

        // Read backward to find the previous newline
        let search_start = pos.saturating_sub(1024);
        let search_len = (pos - search_start) as usize;

        file.seek(std::io::SeekFrom::Start(search_start))?;
        let mut buf = vec![0u8; search_len];
        file.read_exact(&mut buf)?;

        // Find the last newline before our position
        for i in (0..buf.len()).rev() {
            if buf[i] == b'\n' {
                return Ok(search_start + i as u64 + 1);
            }
        }

        // No newline found, line starts at the beginning of our search or file start
        Ok(search_start)
    }

    /// Finds the newest Hearthstone session folder in the given Logs directory.
    ///
    /// Hearthstone creates a new folder for each game session with the naming pattern
    /// `Hearthstone_YYYY_MM_DD_HH_MM_SS`. This function returns the folder with the
    /// most recent filesystem modification time.
    ///
    /// Returns `None` if no session folders are found.
    #[must_use]
    pub fn find_newest_log_folder(logs_dir: &Path) -> Option<PathBuf> {
        let entries = match fs::read_dir(logs_dir) {
            Ok(entries) => entries,
            Err(e) => {
                warn!("Failed to read Logs directory {:?}: {}", logs_dir, e);
                return None;
            }
        };

        let mut session_folders: Vec<(PathBuf, std::time::SystemTime)> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                // Match Hearthstone_* folders
                name_str.starts_with("Hearthstone_") && entry.path().is_dir()
            })
            .filter_map(|entry| {
                let path = entry.path();
                let mtime = entry.metadata().ok()?.modified().ok()?;
                Some((path, mtime))
            })
            .collect();

        // Sort by modification time, newest first
        session_folders.sort_by(|a, b| b.1.cmp(&a.1));

        if let Some((newest_folder, _)) = session_folders.first() {
            debug!(
                "Found {} session folders, newest: {:?}",
                session_folders.len(),
                newest_folder
            );
            Some(newest_folder.clone())
        } else {
            debug!("No Hearthstone_* session folders found in {:?}", logs_dir);
            None
        }
    }

    /// Starts watching the log file and returns a receiver for new lines.
    ///
    /// This method spawns a background task that monitors the file for changes
    /// and sends new lines through the returned channel.
    pub async fn watch(&self) -> Result<mpsc::Receiver<String>> {
        let (tx, rx) = mpsc::channel(1000);
        let path = self.path.clone();

        // Check if file exists, wait for it if not
        if !path.exists() {
            info!("Log file not found, waiting for creation: {:?}", path);
        }

        tokio::spawn(async move {
            if let Err(e) = Self::watch_task(path, tx).await {
                error!("Log watcher error: {}", e);
            }
        });

        Ok(rx)
    }

    async fn watch_task(path: PathBuf, tx: mpsc::Sender<String>) -> Result<()> {
        // Set up file system watcher
        let (notify_tx, mut notify_rx) = mpsc::channel(100);

        let notify_tx_clone = notify_tx.clone();
        let mut watcher = RecommendedWatcher::new(
            move |res: std::result::Result<Event, notify::Error>| {
                if let Ok(event) = res {
                    let _ = notify_tx_clone.blocking_send(event);
                }
            },
            Config::default(),
        )?;

        // Watch the parent directory (in case file doesn't exist yet)
        // Safety: parent() only returns None for root paths, which shouldn't happen for log files
        let parent = path.parent().unwrap_or(Path::new("."));
        if parent.exists() {
            watcher.watch(parent, RecursiveMode::NonRecursive)?;
            debug!("Watching directory: {:?}", parent);
        }

        // Perform mid-game catchup: find the latest game and replay events
        let mut file_pos = if path.exists() {
            match Self::perform_catchup(&path, &tx).await {
                Ok(pos) => pos,
                Err(e) => {
                    warn!("Catchup failed, starting from end of file: {}", e);
                    let metadata = tokio::fs::metadata(&path).await?;
                    metadata.len()
                }
            }
        } else {
            0
        };

        info!("Starting log watch from position: {}", file_pos);

        loop {
            tokio::select! {
                Some(event) = notify_rx.recv() => {
                    if Self::is_relevant_event(&event, &path) {
                        file_pos = Self::read_new_lines(&path, file_pos, &tx).await?;
                    }
                }
                // Periodic check in case we miss events
                _ = tokio::time::sleep(tokio::time::Duration::from_secs(1)) => {
                    if path.exists() {
                        let metadata = tokio::fs::metadata(&path).await?;
                        if metadata.len() > file_pos {
                            debug!("Periodic check: file grew from {} to {}", file_pos, metadata.len());
                            file_pos = Self::read_new_lines(&path, file_pos, &tx).await?;
                        } else if metadata.len() < file_pos {
                            // File was truncated (new game session)
                            warn!("Log file truncated, resetting position");
                            file_pos = 0;
                        }
                    }
                }
            }
        }
    }

    fn is_relevant_event(event: &Event, target_path: &Path) -> bool {
        matches!(event.kind, EventKind::Modify(_) | EventKind::Create(_))
            && event.paths.iter().any(|p| p == target_path)
    }

    /// Special marker line sent after catchup completes.
    /// The consumer should check for this and send appropriate UI messages.
    pub const CATCHUP_COMPLETE_MARKER: &'static str = "###CATCHUP_COMPLETE###";

    /// Performs mid-game catchup by finding the latest game and replaying all events.
    ///
    /// Returns the file position after catchup (end of file) to continue tailing from.
    async fn perform_catchup(path: &Path, tx: &mpsc::Sender<String>) -> Result<u64> {
        // Find the latest CREATE_GAME position
        let catchup_start = match Self::find_latest_game_position(path) {
            Ok(Some(pos)) => {
                info!("Found game at position {}, performing catchup", pos);
                pos
            }
            Ok(None) => {
                info!("No game found in log, starting from end of file");
                // Send catchup complete even when no game found
                let _ = tx.send(Self::CATCHUP_COMPLETE_MARKER.to_string()).await;
                let metadata = tokio::fs::metadata(path).await?;
                return Ok(metadata.len());
            }
            Err(e) => {
                warn!("Error finding game position: {}, starting from end", e);
                // Send catchup complete even on error
                let _ = tx.send(Self::CATCHUP_COMPLETE_MARKER.to_string()).await;
                let metadata = tokio::fs::metadata(path).await?;
                return Ok(metadata.len());
            }
        };

        // Read all lines from the game start to EOF
        let final_pos = Self::read_from_position(path, catchup_start, tx).await?;
        info!(
            "Catchup complete: read from {} to {} ({} bytes)",
            catchup_start,
            final_pos,
            final_pos - catchup_start
        );

        // Signal catchup is complete
        let _ = tx.send(Self::CATCHUP_COMPLETE_MARKER.to_string()).await;

        Ok(final_pos)
    }

    /// Reads all lines from a given byte position to EOF.
    ///
    /// This is used during catchup to replay historical events.
    async fn read_from_position(
        path: &Path,
        start_pos: u64,
        tx: &mpsc::Sender<String>,
    ) -> Result<u64> {
        let file = File::open(path).await?;
        let mut reader = BufReader::with_capacity(64 * 1024, file);

        reader.seek(SeekFrom::Start(start_pos)).await?;

        let mut line = String::new();
        let mut current_pos = start_pos;
        let mut lines_read = 0u64;
        let mut lines_sent = 0u64;

        loop {
            line.clear();
            let bytes_read = reader.read_line(&mut line).await?;

            if bytes_read == 0 {
                break;
            }

            lines_read += 1;
            current_pos += bytes_read as u64;

            // Send all complete lines (including during catchup)
            if line.ends_with('\n') {
                let trimmed = line.trim_end().to_string();
                if !trimmed.is_empty() {
                    lines_sent += 1;
                    if tx.send(trimmed).await.is_err() {
                        return Err(LogWatcherError::ChannelClosed);
                    }
                }
            }
        }

        debug!(
            "Read {} lines from position {}, sent {} lines",
            lines_read, start_pos, lines_sent
        );

        Ok(current_pos)
    }

    async fn read_new_lines(path: &Path, start_pos: u64, tx: &mpsc::Sender<String>) -> Result<u64> {
        let file = File::open(path).await?;
        let mut reader = BufReader::new(file);

        reader.seek(SeekFrom::Start(start_pos)).await?;

        let mut line = String::new();
        let mut current_pos = start_pos;
        let mut lines_read = 0u64;
        let mut lines_sent = 0u64;

        loop {
            line.clear();
            let bytes_read = reader.read_line(&mut line).await?;

            if bytes_read == 0 {
                break;
            }

            lines_read += 1;
            current_pos += bytes_read as u64;

            // Only send complete lines
            if line.ends_with('\n') {
                let trimmed = line.trim_end().to_string();
                if !trimmed.is_empty() {
                    lines_sent += 1;
                    if tx.send(trimmed).await.is_err() {
                        return Err(LogWatcherError::ChannelClosed);
                    }
                }
            }
        }

        if lines_read > 0 {
            debug!(
                "Read {} lines, sent {} lines, new position: {}",
                lines_read, lines_sent, current_pos
            );
        }

        Ok(current_pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::{NamedTempFile, TempDir};

    #[test]
    fn test_default_log_path() {
        let path = LogWatcher::default_log_path();
        assert!(path.to_string_lossy().contains("Power.log"));
    }

    #[test]
    fn test_get_logs_base_paths_returns_known_paths() {
        let paths = LogWatcher::get_logs_base_paths();
        assert!(!paths.is_empty());
        // Should include Bottles path
        assert!(
            paths
                .iter()
                .any(|p| p.to_string_lossy().contains("bottles"))
        );
        // Should include Steam path
        assert!(paths.iter().any(|p| p.to_string_lossy().contains("Steam")));
    }

    #[test]
    fn test_find_newest_log_folder_with_multiple_sessions() {
        let temp_dir = TempDir::new().unwrap();
        let logs_dir = temp_dir.path();

        // Create several session folders with slight time differences
        let folder1 = logs_dir.join("Hearthstone_2026_02_08_13_50_41");
        let folder2 = logs_dir.join("Hearthstone_2026_02_08_19_13_01");
        let folder3 = logs_dir.join("Hearthstone_2026_02_09_13_00_03");

        fs::create_dir(&folder1).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
        fs::create_dir(&folder2).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
        fs::create_dir(&folder3).unwrap();

        // The newest folder (by mtime) should be folder3
        let result = LogWatcher::find_newest_log_folder(logs_dir);
        assert!(result.is_some());
        let newest = result.unwrap();
        assert_eq!(
            newest.file_name().unwrap(),
            "Hearthstone_2026_02_09_13_00_03"
        );
    }

    #[test]
    fn test_find_newest_log_folder_empty_directory() {
        let temp_dir = TempDir::new().unwrap();
        let result = LogWatcher::find_newest_log_folder(temp_dir.path());
        assert!(result.is_none());
    }

    #[test]
    fn test_find_newest_log_folder_ignores_non_hearthstone_folders() {
        let temp_dir = TempDir::new().unwrap();
        let logs_dir = temp_dir.path();

        // Create non-matching folders
        fs::create_dir(logs_dir.join("SomeOtherGame_2026_02_08")).unwrap();
        fs::create_dir(logs_dir.join("random_folder")).unwrap();

        // Create one matching folder
        fs::create_dir(logs_dir.join("Hearthstone_2026_02_08_10_00_00")).unwrap();

        let result = LogWatcher::find_newest_log_folder(logs_dir);
        assert!(result.is_some());
        assert_eq!(
            result.unwrap().file_name().unwrap(),
            "Hearthstone_2026_02_08_10_00_00"
        );
    }

    #[test]
    fn test_find_newest_log_folder_nonexistent_directory() {
        let result = LogWatcher::find_newest_log_folder(Path::new("/nonexistent/path"));
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn test_watch_new_lines() {
        // Create a temporary file
        let mut temp_file = NamedTempFile::new().unwrap();
        let path = temp_file.path().to_path_buf();

        // Write initial content
        writeln!(temp_file, "Initial line").unwrap();
        temp_file.flush().unwrap();

        let watcher = LogWatcher::new(&path);
        let mut rx = watcher.watch().await.unwrap();

        // Give the watcher time to start
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

        // Write new content
        writeln!(temp_file, "New line 1").unwrap();
        writeln!(temp_file, "New line 2").unwrap();
        temp_file.flush().unwrap();

        // Check that we receive the new lines
        let timeout = tokio::time::timeout(tokio::time::Duration::from_secs(2), async {
            let mut lines = Vec::new();
            while let Ok(Some(line)) =
                tokio::time::timeout(tokio::time::Duration::from_millis(500), rx.recv()).await
            {
                lines.push(line);
                if lines.len() >= 2 {
                    break;
                }
            }
            lines
        })
        .await;

        assert!(timeout.is_ok());
        let lines = timeout.unwrap();
        assert!(lines.iter().any(|l| l.contains("New line")));
    }
}

#[cfg(test)]
mod backtracking_tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_find_latest_game_position_single_game() {
        let mut temp_file = NamedTempFile::new().unwrap();
        writeln!(
            temp_file,
            "D 12:34:56.789 PowerTaskList.DebugPrintPower() - CREATE_GAME"
        )
        .unwrap();
        writeln!(
            temp_file,
            "D 12:34:56.790 PowerTaskList.DebugPrintPower() - GameEntity EntityID=1"
        )
        .unwrap();
        writeln!(
            temp_file,
            "D 12:34:56.791 PowerTaskList.DebugPrintPower() - TAG_CHANGE Entity=1 tag=TURN value=1"
        )
        .unwrap();
        temp_file.flush().unwrap();

        let result = LogWatcher::find_latest_game_position(temp_file.path());
        assert!(result.is_ok());
        let pos = result.unwrap();
        assert!(pos.is_some());
        assert_eq!(pos.unwrap(), 0); // CREATE_GAME is on the first line
    }

    #[test]
    fn test_find_latest_game_position_multiple_games() {
        let mut temp_file = NamedTempFile::new().unwrap();
        // First game
        writeln!(
            temp_file,
            "D 12:34:56.789 PowerTaskList.DebugPrintPower() - CREATE_GAME"
        )
        .unwrap();
        writeln!(
            temp_file,
            "D 12:34:56.790 PowerTaskList.DebugPrintPower() - GameEntity EntityID=1"
        )
        .unwrap();
        let first_game_end_pos = temp_file.as_file().metadata().unwrap().len();

        // Second game (this is the one we should find)
        writeln!(
            temp_file,
            "D 13:00:00.000 PowerTaskList.DebugPrintPower() - CREATE_GAME"
        )
        .unwrap();
        writeln!(
            temp_file,
            "D 13:00:00.001 PowerTaskList.DebugPrintPower() - GameEntity EntityID=1"
        )
        .unwrap();
        temp_file.flush().unwrap();

        let result = LogWatcher::find_latest_game_position(temp_file.path());
        assert!(result.is_ok());
        let pos = result.unwrap();
        assert!(pos.is_some());
        // Position should be at the second CREATE_GAME, not the first
        assert!(pos.unwrap() >= first_game_end_pos);
    }

    #[test]
    fn test_find_latest_game_position_no_game() {
        let mut temp_file = NamedTempFile::new().unwrap();
        writeln!(
            temp_file,
            "D 12:34:56.789 PowerTaskList.DebugPrintPower() - TAG_CHANGE Entity=1 tag=TURN value=1"
        )
        .unwrap();
        writeln!(
            temp_file,
            "D 12:34:56.790 PowerTaskList.DebugPrintPower() - BLOCK_END"
        )
        .unwrap();
        temp_file.flush().unwrap();

        let result = LogWatcher::find_latest_game_position(temp_file.path());
        assert!(result.is_ok());
        assert!(result.unwrap().is_none());
    }

    #[test]
    fn test_find_latest_game_position_empty_file() {
        let temp_file = NamedTempFile::new().unwrap();
        // Don't write anything - file is empty

        let result = LogWatcher::find_latest_game_position(temp_file.path());
        assert!(result.is_ok());
        assert!(result.unwrap().is_none());
    }

    #[test]
    fn test_find_latest_game_position_nonexistent_file() {
        let result =
            LogWatcher::find_latest_game_position(Path::new("/nonexistent/path/Power.log"));
        assert!(result.is_ok());
        assert!(result.unwrap().is_none());
    }

    #[test]
    fn test_find_latest_game_position_large_file() {
        let mut temp_file = NamedTempFile::new().unwrap();

        // Write lots of lines before the game (simulate old logs)
        for i in 0..1000 {
            writeln!(temp_file, "D 12:34:56.{:03} PowerTaskList.DebugPrintPower() - TAG_CHANGE Entity={} tag=ZONE value=PLAY", i, i).unwrap();
        }

        let create_game_pos = temp_file.as_file().metadata().unwrap().len();

        // Write CREATE_GAME near the end
        writeln!(
            temp_file,
            "D 12:35:00.000 PowerTaskList.DebugPrintPower() - CREATE_GAME"
        )
        .unwrap();
        writeln!(
            temp_file,
            "D 12:35:00.001 PowerTaskList.DebugPrintPower() - GameEntity EntityID=1"
        )
        .unwrap();

        // Write more lines after
        for i in 0..100 {
            writeln!(temp_file, "D 12:35:01.{:03} PowerTaskList.DebugPrintPower() - TAG_CHANGE Entity={} tag=TURN value={}", i, i, i).unwrap();
        }
        temp_file.flush().unwrap();

        let result = LogWatcher::find_latest_game_position(temp_file.path());
        assert!(result.is_ok());
        let pos = result.unwrap();
        assert!(pos.is_some());
        // Position should be near where we wrote CREATE_GAME
        assert_eq!(pos.unwrap(), create_game_pos);
    }

    #[test]
    fn test_find_pattern_reverse() {
        let haystack = b"hello CREATE_GAME world CREATE_GAME end";
        let needle = b"CREATE_GAME";

        let result = LogWatcher::find_pattern_reverse(haystack, needle);
        assert!(result.is_some());
        // Should find the LAST occurrence (at position 24: "hello " = 6, "CREATE_GAME world " = 18, total = 24)
        assert_eq!(result.unwrap(), 24);
    }

    #[test]
    fn test_find_pattern_reverse_not_found() {
        let haystack = b"hello world";
        let needle = b"CREATE_GAME";

        let result = LogWatcher::find_pattern_reverse(haystack, needle);
        assert!(result.is_none());
    }

    #[test]
    fn test_find_pattern_reverse_at_start() {
        let haystack = b"CREATE_GAME some more text";
        let needle = b"CREATE_GAME";

        let result = LogWatcher::find_pattern_reverse(haystack, needle);
        assert!(result.is_some());
        assert_eq!(result.unwrap(), 0);
    }

    #[test]
    fn test_find_pattern_reverse_at_end() {
        let haystack = b"some text CREATE_GAME";
        let needle = b"CREATE_GAME";

        let result = LogWatcher::find_pattern_reverse(haystack, needle);
        assert!(result.is_some());
        assert_eq!(result.unwrap(), 10);
    }
}
