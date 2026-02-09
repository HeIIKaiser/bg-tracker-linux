//! Window detection service for detecting when Hearthstone is running.
//!
//! Scans `/proc/*/cmdline` to find Wine/Proton processes running Hearthstone.exe
//! and emits state change events to control overlay visibility.

use std::fs;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use tokio::time;
use tracing::{debug, info, trace, warn};

/// State of Hearthstone process detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HearthstoneState {
    /// Hearthstone process is running.
    Running,
    /// Hearthstone process is not running.
    Stopped,
}

/// Events emitted by the WindowDetector when Hearthstone state changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowDetectorEvent {
    /// Hearthstone process started running.
    HearthstoneRunning,
    /// Hearthstone process stopped.
    HearthstoneStopped,
}

/// Default polling interval for process detection (2 seconds).
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// WindowDetector monitors for Hearthstone process and emits state change events.
pub struct WindowDetector {
    poll_interval: Duration,
}

impl WindowDetector {
    /// Create a new WindowDetector with default polling interval.
    pub fn new() -> Self {
        Self {
            poll_interval: DEFAULT_POLL_INTERVAL,
        }
    }

    /// Create a new WindowDetector with custom polling interval.
    pub fn with_interval(interval: Duration) -> Self {
        Self {
            poll_interval: interval,
        }
    }

    /// Start watching for Hearthstone process and return a channel receiver for events.
    ///
    /// Events are only emitted when state changes (Running -> Stopped or Stopped -> Running).
    /// The initial state is checked immediately on startup.
    pub fn watch(&self) -> Receiver<WindowDetectorEvent> {
        let (tx, rx) = async_channel::unbounded();
        let interval = self.poll_interval;

        tokio::spawn(async move {
            Self::run_detection_loop(tx, interval).await;
        });

        rx
    }

    /// Internal detection loop that polls for Hearthstone process.
    async fn run_detection_loop(tx: Sender<WindowDetectorEvent>, interval: Duration) {
        let mut current_state = HearthstoneState::Stopped;

        // Initial check
        let initial_running = is_hearthstone_running();
        if initial_running {
            current_state = HearthstoneState::Running;
            info!("Initial state: Hearthstone is running");
            if tx.send(WindowDetectorEvent::HearthstoneRunning).await.is_err() {
                return; // Receiver dropped
            }
        } else {
            info!("Initial state: Hearthstone is not running");
            if tx.send(WindowDetectorEvent::HearthstoneStopped).await.is_err() {
                return;
            }
        }

        // Polling loop
        let mut poll_timer = time::interval(interval);
        poll_timer.tick().await; // Skip first immediate tick (we already checked above)

        loop {
            poll_timer.tick().await;

            let is_running = is_hearthstone_running();
            let new_state = if is_running {
                HearthstoneState::Running
            } else {
                HearthstoneState::Stopped
            };

            // Only emit event on state change
            if new_state != current_state {
                let event = match new_state {
                    HearthstoneState::Running => {
                        info!("Hearthstone started");
                        WindowDetectorEvent::HearthstoneRunning
                    }
                    HearthstoneState::Stopped => {
                        info!("Hearthstone stopped");
                        WindowDetectorEvent::HearthstoneStopped
                    }
                };

                if tx.send(event).await.is_err() {
                    break; // Receiver dropped
                }

                current_state = new_state;
            } else {
                trace!("Hearthstone state unchanged: {:?}", current_state);
            }
        }

        debug!("Window detector loop ended");
    }
}

impl Default for WindowDetector {
    fn default() -> Self {
        Self::new()
    }
}

/// Check if Hearthstone is running by scanning /proc/*/cmdline.
///
/// Searches for processes with "Hearthstone.exe" in their command line,
/// which is how Wine/Proton processes appear on Linux.
pub fn is_hearthstone_running() -> bool {
    is_hearthstone_running_in_proc("/proc")
}

/// Check if Hearthstone is running, allowing custom proc path for testing.
fn is_hearthstone_running_in_proc(proc_path: &str) -> bool {
    let proc_dir = match fs::read_dir(proc_path) {
        Ok(dir) => dir,
        Err(e) => {
            warn!("Failed to read {}: {}", proc_path, e);
            return false;
        }
    };

    for entry in proc_dir.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();

        // Only check numeric directories (PIDs)
        if !name_str.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }

        let cmdline_path = entry.path().join("cmdline");
        if let Ok(cmdline) = fs::read(&cmdline_path) {
            // cmdline contains null-separated arguments
            // Check if "Hearthstone.exe" appears anywhere (case-insensitive)
            let cmdline_str = String::from_utf8_lossy(&cmdline);
            if cmdline_str.to_lowercase().contains("hearthstone.exe") {
                debug!("Found Hearthstone process: {}", name_str);
                return true;
            }
        }
        // Silently skip processes we can't read (permission denied, process exited, etc.)
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, File};
    use std::io::Write;
    use std::path::Path;
    use tempfile::TempDir;

    /// Create a mock /proc structure for testing.
    fn create_mock_proc(temp_dir: &Path, entries: &[(&str, &[u8])]) {
        for (pid, cmdline) in entries {
            let pid_dir = temp_dir.join(pid);
            create_dir_all(&pid_dir).expect("Failed to create mock PID dir");
            let cmdline_path = pid_dir.join("cmdline");
            let mut file = File::create(cmdline_path).expect("Failed to create cmdline file");
            file.write_all(cmdline).expect("Failed to write cmdline");
        }
    }

    #[test]
    fn test_is_hearthstone_running_returns_true_when_process_found() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");

        // Mock a Hearthstone process running via Wine
        create_mock_proc(
            temp_dir.path(),
            &[(
                "12345",
                b"C:\\Program Files (x86)\\Hearthstone\\Hearthstone.exe\0-launch\0-uid\0hs_beta\0",
            )],
        );

        let result = is_hearthstone_running_in_proc(temp_dir.path().to_str().unwrap());
        assert!(result, "Should detect Hearthstone.exe in cmdline");
    }

    #[test]
    fn test_is_hearthstone_running_returns_false_when_no_process() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");

        // Mock some other processes
        create_mock_proc(
            temp_dir.path(),
            &[
                ("1234", b"some_other_process\0--arg1\0"),
                ("5678", b"/usr/bin/firefox\0--new-window\0"),
            ],
        );

        let result = is_hearthstone_running_in_proc(temp_dir.path().to_str().unwrap());
        assert!(!result, "Should not detect Hearthstone when not running");
    }

    #[test]
    fn test_is_hearthstone_running_case_insensitive() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");

        // Test with different case
        create_mock_proc(
            temp_dir.path(),
            &[(
                "12345",
                b"C:\\Games\\HEARTHSTONE\\HEARTHSTONE.EXE\0",
            )],
        );

        let result = is_hearthstone_running_in_proc(temp_dir.path().to_str().unwrap());
        assert!(result, "Should detect Hearthstone.exe case-insensitively");
    }

    #[test]
    fn test_is_hearthstone_running_skips_non_numeric_dirs() {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");

        // Create non-PID directories that shouldn't be scanned
        let self_dir = temp_dir.path().join("self");
        create_dir_all(&self_dir).expect("Failed to create self dir");

        // Also create a valid PID with Hearthstone
        create_mock_proc(
            temp_dir.path(),
            &[(
                "99999",
                b"Hearthstone.exe\0",
            )],
        );

        let result = is_hearthstone_running_in_proc(temp_dir.path().to_str().unwrap());
        assert!(result, "Should find Hearthstone while skipping non-PID dirs");
    }

    #[test]
    fn test_hearthstone_state_eq() {
        assert_eq!(HearthstoneState::Running, HearthstoneState::Running);
        assert_eq!(HearthstoneState::Stopped, HearthstoneState::Stopped);
        assert_ne!(HearthstoneState::Running, HearthstoneState::Stopped);
    }

    #[test]
    fn test_window_detector_event_eq() {
        assert_eq!(
            WindowDetectorEvent::HearthstoneRunning,
            WindowDetectorEvent::HearthstoneRunning
        );
        assert_eq!(
            WindowDetectorEvent::HearthstoneStopped,
            WindowDetectorEvent::HearthstoneStopped
        );
        assert_ne!(
            WindowDetectorEvent::HearthstoneRunning,
            WindowDetectorEvent::HearthstoneStopped
        );
    }
}
