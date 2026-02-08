//! Log file watcher service.
//!
//! Watches the Hearthstone Power.log file for changes and
//! emits new lines as they are written.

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

    /// Returns the default Hearthstone log path for Linux (Steam/Proton).
    ///
    /// Falls back to `/home` if the `HOME` environment variable is not set.
    #[must_use]
    pub fn default_log_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home".into());
        PathBuf::from(home)
            .join(".local/share/Steam/steamapps/compatdata/477160/pfx/drive_c/users/steamuser/AppData/Local/Blizzard/Hearthstone/Logs/Power.log")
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

        loop {
            line.clear();
            let bytes_read = reader.read_line(&mut line).await?;

            if bytes_read == 0 {
                break;
            }

            current_pos += bytes_read as u64;

            // Only send complete lines
            if line.ends_with('\n') {
                let trimmed = line.trim_end().to_string();
                if !trimmed.is_empty()
                    && tx.send(trimmed).await.is_err() {
                        return Err(LogWatcherError::ChannelClosed);
                    }
            }
        }

        Ok(current_pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_default_log_path() {
        let path = LogWatcher::default_log_path();
        assert!(path.to_string_lossy().contains("Power.log"));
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
