//! Screenshot capture service for opponent board tracking.
//!
//! Uses the `xcap` crate to capture screen regions when combat starts,
//! saving opponent board screenshots for later display in the hover popup.

use anyhow::{Context, Result};
use image::RgbaImage;
use std::path::Path;
use tracing::{debug, info};

/// Represents a region of the screen to capture.
#[derive(Debug, Clone, Copy)]
pub struct BoardRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl BoardRegion {
    /// Creates a new board region with the specified bounds.
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Calculates the opponent board region based on window geometry.
    ///
    /// The opponent's board is located in the upper portion of the game window.
    /// Reference coordinates are for 1920x1080 and scaled proportionally.
    pub fn calculate_opponent_board_region(
        window_x: i32,
        window_y: i32,
        window_width: u32,
        window_height: u32,
    ) -> Self {
        // Reference coordinates at 1920x1080 (to be measured in-game)
        // The opponent's board occupies roughly the top-center of the screen
        // These values will need calibration with actual game screenshots
        const REF_WIDTH: f64 = 1920.0;
        const REF_HEIGHT: f64 = 1080.0;

        // Opponent board region at 1920x1080 (calibrated from actual gameplay)
        // The opponent's minions appear in the upper-center of the board during combat
        // Adjusted to capture the opponent's minion row with stats visible
        const REF_BOARD_X: f64 = 463.0;
        const REF_BOARD_Y: f64 = 310.0;
        const REF_BOARD_WIDTH: f64 = 995.0;
        const REF_BOARD_HEIGHT: f64 = 202.0;

        // Scale factors
        let scale_x = window_width as f64 / REF_WIDTH;
        let scale_y = window_height as f64 / REF_HEIGHT;

        // Scaled coordinates
        let board_x = window_x + (REF_BOARD_X * scale_x) as i32;
        let board_y = window_y + (REF_BOARD_Y * scale_y) as i32;
        let board_width = (REF_BOARD_WIDTH * scale_x) as u32;
        let board_height = (REF_BOARD_HEIGHT * scale_y) as u32;

        Self {
            x: board_x,
            y: board_y,
            width: board_width,
            height: board_height,
        }
    }
}

/// Service for capturing screenshots of the game screen.
pub struct ScreenCapture {
    // No state needed for now, xcap captures directly from the display
}

impl ScreenCapture {
    /// Creates a new ScreenCapture instance.
    pub fn new() -> Self {
        Self {}
    }

    /// Captures a region of the screen and returns the image data.
    ///
    /// # Arguments
    /// * `region` - The screen region to capture
    ///
    /// # Returns
    /// The captured image as an RgbaImage, or an error if capture fails.
    ///
    /// # Errors
    /// Returns an error if monitor enumeration fails, no monitors are found,
    /// screen capture fails, or the crop region is invalid.
    #[must_use = "capture result should be saved or processed"]
    pub fn capture_region(&self, region: &BoardRegion) -> Result<RgbaImage> {
        use xcap::Monitor;

        debug!(
            "Capturing region: x={}, y={}, w={}, h={}",
            region.x, region.y, region.width, region.height
        );

        // Get all monitors
        let monitors = Monitor::all().context("Failed to enumerate monitors")?;

        // Find the monitor containing our capture region
        // For simplicity, use the primary monitor (first one) for now
        let monitor = monitors.into_iter().next().context("No monitors found")?;

        // Capture the entire monitor
        let full_screenshot = monitor
            .capture_image()
            .context("Failed to capture monitor")?;

        // Convert to RgbaImage
        let full_image: RgbaImage = full_screenshot;

        // Calculate crop coordinates relative to monitor
        // Note: region coordinates are absolute screen coordinates
        let monitor_x = monitor.x().unwrap_or(0);
        let monitor_y = monitor.y().unwrap_or(0);

        let crop_x = (region.x - monitor_x).max(0) as u32;
        let crop_y = (region.y - monitor_y).max(0) as u32;

        // Ensure we don't crop outside the image bounds
        let crop_width = region.width.min(full_image.width().saturating_sub(crop_x));
        let crop_height = region
            .height
            .min(full_image.height().saturating_sub(crop_y));

        if crop_width == 0 || crop_height == 0 {
            anyhow::bail!("Invalid crop region: would result in empty image");
        }

        // Crop the image to the desired region
        let cropped =
            image::imageops::crop_imm(&full_image, crop_x, crop_y, crop_width, crop_height)
                .to_image();

        info!(
            "Captured screenshot: {}x{} pixels",
            cropped.width(),
            cropped.height()
        );

        Ok(cropped)
    }

    /// Saves an image to a file in PNG format.
    ///
    /// # Arguments
    /// * `image` - The image to save
    /// * `path` - The destination file path
    ///
    /// # Errors
    /// Returns an error if the directory cannot be created or the file cannot be written.
    pub fn save_screenshot(image: &RgbaImage, path: &Path) -> Result<()> {
        // Ensure parent directory exists
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).context("Failed to create screenshot directory")?;
        }

        image
            .save(path)
            .context("Failed to save screenshot as PNG")?;

        debug!("Saved screenshot to {}", path.display());
        Ok(())
    }
}

impl Default for ScreenCapture {
    fn default() -> Self {
        Self::new()
    }
}

/// Storage manager for per-game opponent board screenshots.
///
/// Creates a temporary directory for each game session to store screenshots,
/// and provides methods to save and retrieve screenshots by player ID.
/// Screenshots are automatically cleaned up when the storage is dropped.
#[derive(Debug)]
pub struct ScreenshotStorage {
    /// Base directory for this game's screenshots.
    game_dir: std::path::PathBuf,
    /// Maps player ID to the turn number when their screenshot was captured.
    /// Capacity 8 matches the maximum number of opponents in Battlegrounds.
    capture_turns: std::collections::HashMap<i32, u32>,
}

impl ScreenshotStorage {
    /// Creates a new screenshot storage for a game session.
    ///
    /// # Arguments
    /// * `game_id` - A unique identifier for this game (e.g., timestamp or game ID from logs).
    ///
    /// # Returns
    /// A new ScreenshotStorage, or an error if the directory cannot be created.
    ///
    /// # Errors
    /// Returns an error if the temporary directory cannot be created.
    pub fn new(game_id: &str) -> Result<Self> {
        let base_dir = std::env::temp_dir()
            .join("battlegrounds-tracker")
            .join("screenshots");
        let game_dir = base_dir.join(game_id);

        std::fs::create_dir_all(&game_dir).with_context(|| {
            format!(
                "Failed to create screenshot directory: {}",
                game_dir.display()
            )
        })?;

        info!("Created screenshot storage at {}", game_dir.display());

        // Battlegrounds has 8 players, so pre-allocate for 7 opponents
        Ok(Self {
            game_dir,
            capture_turns: std::collections::HashMap::with_capacity(7),
        })
    }

    /// Generates a unique game ID based on the current timestamp.
    #[must_use]
    pub fn generate_game_id() -> String {
        use std::time::{SystemTime, UNIX_EPOCH};

        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);

        format!("game_{}", timestamp)
    }

    /// Saves an opponent's board screenshot.
    ///
    /// # Arguments
    /// * `player_id` - The opponent's player ID.
    /// * `image` - The screenshot image data.
    /// * `turn` - The turn number when the screenshot was captured.
    ///
    /// # Returns
    /// The path where the screenshot was saved.
    ///
    /// # Errors
    /// Returns an error if the screenshot cannot be saved.
    pub fn save_opponent_board(
        &mut self,
        player_id: i32,
        image: &RgbaImage,
        turn: u32,
    ) -> Result<std::path::PathBuf> {
        let filename = format!("opponent_{}.png", player_id);
        let path = self.game_dir.join(&filename);

        ScreenCapture::save_screenshot(image, &path)?;
        self.capture_turns.insert(player_id, turn);

        info!(
            "Saved opponent {} board screenshot (turn {}) to {}",
            player_id,
            turn,
            path.display()
        );

        Ok(path)
    }

    /// Gets the path to an opponent's board screenshot, if it exists.
    ///
    /// # Arguments
    /// * `player_id` - The opponent's player ID.
    ///
    /// # Returns
    /// The path to the screenshot file if it exists, or None.
    #[must_use]
    pub fn get_opponent_board_path(&self, player_id: i32) -> Option<std::path::PathBuf> {
        let filename = format!("opponent_{}.png", player_id);
        let path = self.game_dir.join(&filename);

        if path.exists() {
            Some(path)
        } else {
            None
        }
    }

    /// Gets the turn number when an opponent's screenshot was captured.
    ///
    /// # Arguments
    /// * `player_id` - The opponent's player ID.
    ///
    /// # Returns
    /// The turn number, or None if no screenshot exists for this player.
    #[must_use]
    pub fn get_capture_turn(&self, player_id: i32) -> Option<u32> {
        self.capture_turns.get(&player_id).copied()
    }

    /// Cleans up all screenshots and removes the game directory.
    ///
    /// This is called automatically when the storage is dropped,
    /// but can be called manually for explicit cleanup.
    pub fn cleanup(&mut self) {
        if self.game_dir.exists() {
            if let Err(e) = std::fs::remove_dir_all(&self.game_dir) {
                debug!(
                    "Failed to clean up screenshot directory {}: {}",
                    self.game_dir.display(),
                    e
                );
            } else {
                debug!(
                    "Cleaned up screenshot directory {}",
                    self.game_dir.display()
                );
            }
        }
        self.capture_turns.clear();
    }

    /// Returns the path to the game's screenshot directory.
    #[must_use]
    pub fn game_dir(&self) -> &std::path::Path {
        &self.game_dir
    }
}

impl Drop for ScreenshotStorage {
    fn drop(&mut self) {
        self.cleanup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_board_region_new() {
        let region = BoardRegion::new(100, 200, 800, 600);
        assert_eq!(region.x, 100);
        assert_eq!(region.y, 200);
        assert_eq!(region.width, 800);
        assert_eq!(region.height, 600);
    }

    #[test]
    fn test_board_region_scaling_1080p() {
        // At native 1920x1080, should match reference coordinates
        let region = BoardRegion::calculate_opponent_board_region(0, 0, 1920, 1080);

        // Should be close to reference values (calibrated for actual minion positions)
        assert_eq!(region.x, 463);
        assert_eq!(region.y, 310);
        assert_eq!(region.width, 995);
        assert_eq!(region.height, 202);
    }

    #[test]
    fn test_board_region_scaling_720p() {
        // At 1280x720 (2/3 scale)
        let region = BoardRegion::calculate_opponent_board_region(0, 0, 1280, 720);

        // Should be scaled proportionally from reference coordinates
        let expected_x = (463.0 * 1280.0 / 1920.0) as i32;
        let expected_y = (310.0 * 720.0 / 1080.0) as i32;
        let expected_width = (995.0 * 1280.0 / 1920.0) as u32;
        let expected_height = (202.0 * 720.0 / 1080.0) as u32;

        assert_eq!(region.x, expected_x);
        assert_eq!(region.y, expected_y);
        assert_eq!(region.width, expected_width);
        assert_eq!(region.height, expected_height);
    }

    #[test]
    fn test_board_region_with_window_offset() {
        // Window positioned at (100, 50)
        let region = BoardRegion::calculate_opponent_board_region(100, 50, 1920, 1080);

        // Board position should include window offset
        assert_eq!(region.x, 100 + 463);
        assert_eq!(region.y, 50 + 310);
    }

    #[test]
    fn test_screen_capture_new() {
        let capture = ScreenCapture::new();
        // Just verify it can be created
        let _ = capture;
    }

    #[test]
    fn test_screen_capture_default() {
        let capture = ScreenCapture::default();
        let _ = capture;
    }

    // ScreenshotStorage tests

    #[test]
    fn test_screenshot_storage_generate_game_id() {
        let id1 = ScreenshotStorage::generate_game_id();
        let id2 = ScreenshotStorage::generate_game_id();

        // IDs should start with "game_"
        assert!(id1.starts_with("game_"));
        assert!(id2.starts_with("game_"));

        // IDs should be unique (different timestamps)
        // Note: in fast tests they might be the same millisecond, so just check format
        assert!(id1.len() > 5);
    }

    #[test]
    fn test_screenshot_storage_new_creates_directory() {
        let game_id = format!("test_game_{}", std::process::id());
        let storage = ScreenshotStorage::new(&game_id).expect("Should create storage");

        // Directory should exist
        assert!(storage.game_dir().exists());
        assert!(storage.game_dir().is_dir());

        // Cleanup happens on drop
    }

    #[test]
    fn test_screenshot_storage_save_and_retrieve() {
        let game_id = format!("test_save_{}", std::process::id());
        let mut storage = ScreenshotStorage::new(&game_id).expect("Should create storage");

        // Create a small test image (2x2 red pixels)
        let mut image = RgbaImage::new(2, 2);
        for pixel in image.pixels_mut() {
            *pixel = image::Rgba([255, 0, 0, 255]);
        }

        // Save for player 42 on turn 5
        let path = storage
            .save_opponent_board(42, &image, 5)
            .expect("Should save");

        // Verify path exists
        assert!(path.exists());
        assert!(path.to_string_lossy().contains("opponent_42.png"));

        // Verify retrieval by player ID
        let retrieved = storage.get_opponent_board_path(42);
        assert!(retrieved.is_some());
        assert_eq!(retrieved.unwrap(), path);

        // Verify turn tracking
        assert_eq!(storage.get_capture_turn(42), Some(5));
    }

    #[test]
    fn test_screenshot_storage_get_nonexistent_player() {
        let game_id = format!("test_nonexistent_{}", std::process::id());
        let storage = ScreenshotStorage::new(&game_id).expect("Should create storage");

        // No screenshot for player 999
        assert!(storage.get_opponent_board_path(999).is_none());
        assert!(storage.get_capture_turn(999).is_none());
    }

    #[test]
    fn test_screenshot_storage_overwrite_existing() {
        let game_id = format!("test_overwrite_{}", std::process::id());
        let mut storage = ScreenshotStorage::new(&game_id).expect("Should create storage");

        // Create two different test images
        let mut image1 = RgbaImage::new(2, 2);
        for pixel in image1.pixels_mut() {
            *pixel = image::Rgba([255, 0, 0, 255]); // Red
        }

        let mut image2 = RgbaImage::new(3, 3);
        for pixel in image2.pixels_mut() {
            *pixel = image::Rgba([0, 255, 0, 255]); // Green
        }

        // Save first on turn 3
        storage
            .save_opponent_board(10, &image1, 3)
            .expect("Should save first");
        assert_eq!(storage.get_capture_turn(10), Some(3));

        // Overwrite on turn 7
        storage
            .save_opponent_board(10, &image2, 7)
            .expect("Should save second");

        // Turn should be updated
        assert_eq!(storage.get_capture_turn(10), Some(7));

        // Path should still exist
        let path = storage.get_opponent_board_path(10);
        assert!(path.is_some());
    }

    #[test]
    fn test_screenshot_storage_cleanup() {
        let game_id = format!("test_cleanup_{}", std::process::id());
        let mut storage = ScreenshotStorage::new(&game_id).expect("Should create storage");
        let dir_path = storage.game_dir().to_path_buf();

        // Create a test image and save it
        let image = RgbaImage::new(1, 1);
        storage
            .save_opponent_board(1, &image, 1)
            .expect("Should save");

        // Verify directory exists before cleanup
        assert!(dir_path.exists());

        // Manual cleanup
        storage.cleanup();

        // Directory should be removed
        assert!(!dir_path.exists());

        // capture_turns should be cleared
        assert!(storage.get_capture_turn(1).is_none());
    }

    #[test]
    fn test_screenshot_storage_drop_cleans_up() {
        let game_id = format!("test_drop_{}", std::process::id());
        let dir_path;

        {
            let storage = ScreenshotStorage::new(&game_id).expect("Should create storage");
            dir_path = storage.game_dir().to_path_buf();
            assert!(dir_path.exists());
            // storage is dropped here
        }

        // Directory should be cleaned up after drop
        assert!(!dir_path.exists());
    }

    #[test]
    fn test_screenshot_storage_multiple_players() {
        let game_id = format!("test_multi_{}", std::process::id());
        let mut storage = ScreenshotStorage::new(&game_id).expect("Should create storage");

        let image = RgbaImage::new(1, 1);

        // Save screenshots for multiple players
        storage
            .save_opponent_board(1, &image, 2)
            .expect("Should save p1");
        storage
            .save_opponent_board(2, &image, 3)
            .expect("Should save p2");
        storage
            .save_opponent_board(3, &image, 4)
            .expect("Should save p3");

        // All should be retrievable
        assert!(storage.get_opponent_board_path(1).is_some());
        assert!(storage.get_opponent_board_path(2).is_some());
        assert!(storage.get_opponent_board_path(3).is_some());

        // Each has correct turn
        assert_eq!(storage.get_capture_turn(1), Some(2));
        assert_eq!(storage.get_capture_turn(2), Some(3));
        assert_eq!(storage.get_capture_turn(3), Some(4));
    }
}
