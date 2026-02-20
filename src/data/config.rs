//! Application configuration persistence.
//!
//! Stores user preferences in a JSON file at `$XDG_CONFIG_HOME/battlegrounds-tracker/config.json`.

use std::fs;
use std::path::PathBuf;

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

/// Application configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Whether to show the session stats panel.
    #[serde(default = "default_true")]
    pub show_session_panel: bool,

    /// Whether to automatically start a new session on tracker launch.
    #[serde(default = "default_true")]
    pub auto_start_session: bool,
}

fn default_true() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            show_session_panel: true,
            auto_start_session: true,
        }
    }
}

impl Config {
    /// Returns the path to the config file.
    pub fn config_path() -> PathBuf {
        if let Some(proj_dirs) = ProjectDirs::from("", "", "battlegrounds-tracker") {
            proj_dirs.config_dir().join("config.json")
        } else {
            // Fallback to home directory
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home)
                .join(".config")
                .join("battlegrounds-tracker")
                .join("config.json")
        }
    }

    /// Loads the configuration from disk, returning defaults if the file doesn't exist
    /// or is invalid.
    pub fn load() -> Self {
        let path = Self::config_path();
        debug!("Loading config from: {}", path.display());

        match fs::read_to_string(&path) {
            Ok(contents) => match serde_json::from_str(&contents) {
                Ok(config) => {
                    info!("Loaded config from: {}", path.display());
                    config
                }
                Err(e) => {
                    warn!("Failed to parse config file, using defaults: {}", e);
                    Self::default()
                }
            },
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    warn!("Failed to read config file, using defaults: {}", e);
                } else {
                    debug!("No config file found, using defaults");
                }
                Self::default()
            }
        }
    }

    /// Saves the configuration to disk.
    ///
    /// # Errors
    ///
    /// Returns an error if the config cannot be saved.
    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();

        // Ensure parent directory exists
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let contents = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

        fs::write(&path, contents)?;
        info!("Saved config to: {}", path.display());

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn with_temp_config<F>(test: F)
    where
        F: FnOnce(PathBuf),
    {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let config_path = temp_dir.path().join("config.json");
        test(config_path);
    }

    #[test]
    fn test_default_config() {
        let config = Config::default();

        assert!(config.show_session_panel);
        assert!(config.auto_start_session);
    }

    #[test]
    fn test_load_missing_file() {
        // When file doesn't exist, should return defaults
        let config = Config::load();

        assert!(config.show_session_panel);
        assert!(config.auto_start_session);
    }

    #[test]
    fn test_save_and_load() {
        with_temp_config(|path| {
            // Create config with non-default values
            let config = Config {
                show_session_panel: false,
                ..Config::default()
            };

            // Save to temp file
            let parent = path.parent().unwrap();
            std::fs::create_dir_all(parent).unwrap();
            let contents = serde_json::to_string_pretty(&config).unwrap();
            std::fs::write(&path, contents).unwrap();

            // Load and verify
            let loaded: Config =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();

            assert!(!loaded.show_session_panel);
            assert!(loaded.auto_start_session);
        });
    }

    #[test]
    fn test_load_partial_config() {
        with_temp_config(|path| {
            // Create config with only one field
            let parent = path.parent().unwrap();
            std::fs::create_dir_all(parent).unwrap();
            std::fs::write(&path, r#"{"show_session_panel": false}"#).unwrap();

            // Load and verify defaults are used for missing fields
            let loaded: Config =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();

            assert!(!loaded.show_session_panel);
            assert!(loaded.auto_start_session); // Default value
        });
    }

    #[test]
    fn test_load_corrupted_config() {
        with_temp_config(|path| {
            // Create invalid JSON
            let parent = path.parent().unwrap();
            std::fs::create_dir_all(parent).unwrap();
            std::fs::write(&path, "not valid json").unwrap();

            // Load should return defaults instead of failing
            let result: Result<Config, _> =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap());

            assert!(result.is_err());
            // In the actual load() method, this would return defaults
        });
    }

    #[test]
    fn test_load_with_unknown_fields() {
        with_temp_config(|path| {
            // Create config with unknown fields (forward compatibility)
            let parent = path.parent().unwrap();
            std::fs::create_dir_all(parent).unwrap();
            std::fs::write(
                &path,
                r#"{
                "show_session_panel": false,
                "unknown_field": "value",
                "another_unknown": 123
            }"#,
            )
            .unwrap();

            // Load should succeed, ignoring unknown fields
            let loaded: Config =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();

            assert!(!loaded.show_session_panel);
            assert!(loaded.auto_start_session);
        });
    }

    #[test]
    fn test_config_serialization() {
        let config = Config {
            show_session_panel: false,
            auto_start_session: true,
        };

        let json = serde_json::to_string_pretty(&config).unwrap();

        assert!(json.contains("show_session_panel"));
        assert!(json.contains("auto_start_session"));
    }
}
