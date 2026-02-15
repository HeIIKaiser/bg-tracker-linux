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

        // Opponent board region at 1920x1080 (approximate, needs calibration)
        // Board spans roughly from x=400 to x=1520, y=100 to y=400
        const REF_BOARD_X: f64 = 400.0;
        const REF_BOARD_Y: f64 = 100.0;
        const REF_BOARD_WIDTH: f64 = 1120.0;
        const REF_BOARD_HEIGHT: f64 = 300.0;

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

        // Should be close to reference values
        assert_eq!(region.x, 400);
        assert_eq!(region.y, 100);
        assert_eq!(region.width, 1120);
        assert_eq!(region.height, 300);
    }

    #[test]
    fn test_board_region_scaling_720p() {
        // At 1280x720 (2/3 scale)
        let region = BoardRegion::calculate_opponent_board_region(0, 0, 1280, 720);

        // Should be scaled proportionally
        let expected_x = (400.0 * 1280.0 / 1920.0) as i32;
        let expected_y = (100.0 * 720.0 / 1080.0) as i32;
        let expected_width = (1120.0 * 1280.0 / 1920.0) as u32;
        let expected_height = (300.0 * 720.0 / 1080.0) as u32;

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
        assert_eq!(region.x, 100 + 400);
        assert_eq!(region.y, 50 + 100);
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
}
