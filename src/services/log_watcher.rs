//! Log file watcher service.
//!
//! Watches the Hearthstone Power.log file for changes and
//! emits new lines as they are written.

use std::fs;
use std::path::{Path, PathBuf};

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use thiserror::Error;
use tokio::fs::File;
use tokio::io::{AsyncBufReadExt, AsyncSeekExt, BufReader, SeekFrom};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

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
        warn!("No Hearthstone installation found, using fallback: {:?}", fallback);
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

        // If file exists, start reading from the end
        let mut file_pos = if path.exists() {
            let metadata = tokio::fs::metadata(&path).await?;
            metadata.len()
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
        matches!(
            event.kind,
            EventKind::Modify(_) | EventKind::Create(_)
        ) && event.paths.iter().any(|p| p == target_path)
    }

    async fn read_new_lines(
        path: &Path,
        start_pos: u64,
        tx: &mpsc::Sender<String>,
    ) -> Result<u64> {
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
        assert!(paths.iter().any(|p| p.to_string_lossy().contains("bottles")));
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
        assert_eq!(newest.file_name().unwrap(), "Hearthstone_2026_02_09_13_00_03");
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
        let timeout = tokio::time::timeout(
            tokio::time::Duration::from_secs(2),
            async {
                let mut lines = Vec::new();
                while let Ok(Some(line)) = tokio::time::timeout(
                    tokio::time::Duration::from_millis(500),
                    rx.recv()
                ).await {
                    lines.push(line);
                    if lines.len() >= 2 {
                        break;
                    }
                }
                lines
            }
        ).await;

        assert!(timeout.is_ok());
        let lines = timeout.unwrap();
        assert!(lines.iter().any(|l| l.contains("New line")));
    }
}
