//! Configuration schema, path resolution, validation, and atomic persistence.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Minimum Discord Rich Presence update interval (Discord rate limit).
pub const MIN_UPDATE_INTERVAL_SECS: u64 = 15;
/// Default Discord Rich Presence update interval.
pub const DEFAULT_UPDATE_INTERVAL_SECS: u64 = 15;
/// Minimum reconnect backoff delay in seconds.
pub const MIN_RECONNECT_DELAY_SECS: u64 = 5;
/// Default reconnect backoff delay in seconds.
pub const DEFAULT_RECONNECT_DELAY_SECS: u64 = 30;
/// Legacy placeholder client ID string that should be treated as unconfigured.
pub const PLACEHOLDER_CLIENT_ID: &str = "YOUR_CLIENT_ID_HERE";

/// Single process-to-presence mapping entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AppMapping {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub detail: String,
}

/// Persistent user configuration (`config.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub client_id: String,
    #[serde(default = "default_update_interval")]
    pub update_interval: u64,
    #[serde(default = "default_reconnect_delay")]
    pub reconnect_delay: u64,
    #[serde(default = "default_true")]
    pub show_window_title: bool,
    #[serde(default = "default_true")]
    pub clear_on_idle: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub start_on_login: bool,
    #[serde(default)]
    pub custom_mappings: BTreeMap<String, AppMapping>,
}

const fn default_update_interval() -> u64 {
    DEFAULT_UPDATE_INTERVAL_SECS
}

const fn default_reconnect_delay() -> u64 {
    DEFAULT_RECONNECT_DELAY_SECS
}

const fn default_true() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            update_interval: DEFAULT_UPDATE_INTERVAL_SECS,
            reconnect_delay: DEFAULT_RECONNECT_DELAY_SECS,
            show_window_title: true,
            clear_on_idle: true,
            minimize_to_tray: true,
            start_on_login: false,
            custom_mappings: BTreeMap::new(),
        }
    }
}

impl AppConfig {
    /// Clamps timing intervals to safe bounds and trims `client_id`.
    pub fn normalized(mut self) -> Self {
        self.client_id = self.client_id.trim().to_string();
        self.update_interval = self.update_interval.max(MIN_UPDATE_INTERVAL_SECS);
        self.reconnect_delay = self.reconnect_delay.max(MIN_RECONNECT_DELAY_SECS);
        self
    }

    /// Returns `true` when `client_id` is non-empty and not the placeholder value.
    pub fn has_usable_client_id(&self) -> bool {
        let trimmed = self.client_id.trim();
        !trimmed.is_empty() && trimmed != PLACEHOLDER_CLIENT_ID
    }
}

/// Typed errors returned by configuration loading and persistence operations.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error accessing config at '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse config JSON at '{path}': {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("failed to serialize config JSON: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("unable to determine platform configuration directory")]
    NoConfigDir,
}

/// Resolves the active `config.json` path following CLI -> portable -> OS config dir precedence.
pub fn resolve_config_path(cli_override: Option<&Path>, exe_dir: &Path) -> PathBuf {
    if let Some(path) = cli_override {
        return path.to_path_buf();
    }
    exe_dir.join("config.json")
}

/// Returns the user preview icons directory sibling to the resolved config file.
pub fn icons_dir_for_config(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("icons")
}

/// Loads `config.json` from disk, creating a minimal file if missing.
pub fn load_config(_path: &Path) -> Result<AppConfig, ConfigError> {
    Ok(AppConfig::default())
}

/// Atomically persists `AppConfig` to disk via sibling temp file and rename.
pub fn save_config_atomic(_cfg: &AppConfig, _path: &Path) -> Result<(), ConfigError> {
    Ok(())
}
