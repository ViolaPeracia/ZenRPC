//! Configuration schema, path resolution, validation, and atomic persistence.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use directories::ProjectDirs;
use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::mappings::normalize_lookup_key;
use crate::rpc::{DISCORD_MAX_FIELD_BYTES, sanitize_discord_field};

/// Maximum UTF-8 byte length for a Discord Rich Presence button label.
pub const DISCORD_MAX_BUTTON_LABEL_BYTES: usize = 32;
/// Maximum UTF-8 byte length for a Discord Rich Presence button URL.
pub const DISCORD_MAX_BUTTON_URL_BYTES: usize = 512;
/// Maximum number of clickable buttons per Discord Rich Presence activity.
pub const DISCORD_MAX_BUTTONS: usize = 2;

/// Minimum Discord Rich Presence update interval (Discord rate limit).
pub const MIN_UPDATE_INTERVAL_SECS: u64 = 15;
/// Default Discord Rich Presence update interval.
pub const DEFAULT_UPDATE_INTERVAL_SECS: u64 = 15;
/// Minimum reconnect backoff delay in seconds.
pub const MIN_RECONNECT_DELAY_SECS: u64 = 5;
/// Default reconnect backoff delay in seconds.
pub const DEFAULT_RECONNECT_DELAY_SECS: u64 = 30;
/// Maximum allowed timing interval (24 hours) to prevent overflow in timestamp arithmetic.
pub const MAX_INTERVAL_SECS: u64 = 86_400;
/// Minimum non-zero AFK idle timeout in seconds.
pub const MIN_IDLE_TIMEOUT_SECS: u64 = 60;
/// Legacy placeholder client ID string that should be treated as unconfigured.
pub const PLACEHOLDER_CLIENT_ID: &str = "YOUR_CLIENT_ID_HERE";
/// Default Discord Rich Presence details shown while Private Mode is enabled.
pub const DEFAULT_PRIVATE_STATUS_TEXT: &str = "Working privately";

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Discord Rich Presence activity verb shown before the application name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PresenceActivityType {
    #[default]
    Playing,
    Listening,
    Watching,
    Competing,
}

/// Clickable HTTPS button attached to a Discord Rich Presence activity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PresenceButton {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub url: String,
}

/// Single process-to-presence mapping entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AppMapping {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hide_title: bool,
    #[serde(default, skip_serializing_if = "is_default_activity_type")]
    pub activity_type: PresenceActivityType,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub small_image: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub small_text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<PresenceButton>,
}

/// Title-based override rule matching `(process, title_contains)` before process mappings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TitleRule {
    #[serde(default)]
    pub process: String,
    #[serde(default)]
    pub title_contains: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hide_title: bool,
    #[serde(default, skip_serializing_if = "is_default_activity_type")]
    pub activity_type: PresenceActivityType,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub small_image: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub small_text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<PresenceButton>,
}

/// Persistent user configuration (`config.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default, deserialize_with = "deserialize_client_id")]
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
    pub log_to_file: bool,
    #[serde(default)]
    pub idle_timeout_secs: u64,
    #[serde(
        default = "default_private_status_text",
        deserialize_with = "deserialize_private_status_text"
    )]
    pub private_status_text: String,
    #[serde(default, deserialize_with = "deserialize_exclude_processes")]
    pub exclude_processes: Vec<String>,
    #[serde(default = "default_true")]
    pub use_builtin_title_rules: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub title_rules: Vec<TitleRule>,
    #[serde(default, deserialize_with = "deserialize_custom_mappings")]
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

fn default_private_status_text() -> String {
    DEFAULT_PRIVATE_STATUS_TEXT.to_string()
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(v: &bool) -> bool {
    !*v
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_default_activity_type(v: &PresenceActivityType) -> bool {
    matches!(v, PresenceActivityType::Playing)
}

/// Validates that a Discord Rich Presence button URL uses `https://` with a non-empty host,
/// no whitespace or control characters, and fits Discord's 512-byte limit.
pub fn is_valid_https_button_url(url: &str) -> bool {
    let trimmed = url.trim();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return false;
    };
    if trimmed.len() > DISCORD_MAX_BUTTON_URL_BYTES
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or("");
    !host.is_empty()
}

/// Sanitizes and caps Rich Presence buttons to at most 2 valid HTTPS entries.
pub fn sanitize_presence_buttons(buttons: &[PresenceButton]) -> Vec<PresenceButton> {
    let mut out = Vec::with_capacity(DISCORD_MAX_BUTTONS);
    for btn in buttons {
        if out.len() >= DISCORD_MAX_BUTTONS {
            break;
        }
        let Some(label) = sanitize_discord_field(&btn.label, DISCORD_MAX_BUTTON_LABEL_BYTES) else {
            continue;
        };
        let url = btn.url.trim();
        if !is_valid_https_button_url(url) {
            continue;
        }
        out.push(PresenceButton {
            label: label.to_string(),
            url: url.to_string(),
        });
    }
    out
}

fn deserialize_client_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    struct ClientIdVisitor;

    impl<'de> Visitor<'de> for ClientIdVisitor {
        type Value = String;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a string, integer, or null Discord client_id")
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(value.trim().to_string())
        }

        fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(value.trim().to_string())
        }

        fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(value.to_string())
        }

        fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(value.to_string())
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(String::new())
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(String::new())
        }
    }

    deserializer.deserialize_any(ClientIdVisitor)
}

fn deserialize_private_status_text<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_else(default_private_status_text))
}

fn deserialize_exclude_processes<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<Vec<String>>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_custom_mappings<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, AppMapping>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<BTreeMap<String, AppMapping>>::deserialize(deserializer)?.unwrap_or_default())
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
            log_to_file: false,
            idle_timeout_secs: 0,
            private_status_text: default_private_status_text(),
            exclude_processes: Vec::new(),
            use_builtin_title_rules: true,
            title_rules: Vec::new(),
            custom_mappings: BTreeMap::new(),
        }
    }
}

/// Normalizes a process exclusion list (trimmed, `.exe`-stripped, lowercase, deduplicated in order).
pub fn normalize_process_list(entries: &[String]) -> Vec<String> {
    let mut seen = HashSet::with_capacity(entries.len());
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let key = normalize_lookup_key(entry);
        if !key.is_empty() && seen.insert(key.clone()) {
            out.push(key);
        }
    }
    out
}

impl AppConfig {
    /// Clamps timing intervals to safe bounds, trims `client_id`, and normalizes privacy settings.
    pub fn normalized(mut self) -> Self {
        self.client_id = self.client_id.trim().to_string();
        self.update_interval = self
            .update_interval
            .clamp(MIN_UPDATE_INTERVAL_SECS, MAX_INTERVAL_SECS);
        self.reconnect_delay = self
            .reconnect_delay
            .clamp(MIN_RECONNECT_DELAY_SECS, MAX_INTERVAL_SECS);
        if self.idle_timeout_secs > 0 {
            self.idle_timeout_secs = self
                .idle_timeout_secs
                .clamp(MIN_IDLE_TIMEOUT_SECS, MAX_INTERVAL_SECS);
        }
        self.private_status_text =
            sanitize_discord_field(&self.private_status_text, DISCORD_MAX_FIELD_BYTES)
                .map(str::to_string)
                .unwrap_or_else(default_private_status_text);
        self.exclude_processes = normalize_process_list(&self.exclude_processes);
        self.title_rules = self
            .title_rules
            .into_iter()
            .filter_map(|mut rule| {
                let proc_trimmed = rule.process.trim();
                rule.process = if proc_trimmed == "*" {
                    "*".to_string()
                } else if proc_trimmed.eq_ignore_ascii_case("browser") {
                    "browser".to_string()
                } else {
                    normalize_lookup_key(proc_trimmed)
                };
                rule.title_contains = rule.title_contains.trim().to_string();
                if rule.process.is_empty() || rule.title_contains.is_empty() {
                    None
                } else {
                    Some(rule)
                }
            })
            .collect();
        self
    }

    /// Returns `true` when `proc_name` matches an entry in `exclude_processes`.
    pub fn is_process_excluded(&self, proc_name: &str) -> bool {
        let key = normalize_lookup_key(proc_name);
        !key.is_empty()
            && self
                .exclude_processes
                .iter()
                .any(|entry| normalize_lookup_key(entry) == key)
    }

    /// Returns `true` when `client_id` is a valid Discord Application Snowflake ID (17–20 digits).
    pub fn has_usable_client_id(&self) -> bool {
        is_valid_discord_client_id(&self.client_id)
    }
}

/// Validates whether `raw` is a well-formed Discord Application Client ID (17–20 ASCII digits).
pub fn is_valid_discord_client_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == PLACEHOLDER_CLIENT_ID {
        return false;
    }
    (17..=20).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_digit())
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
}

/// Resolves the active `config.json` path following CLI -> portable -> OS config dir precedence.
pub fn resolve_config_path(cli_override: Option<&Path>, exe_dir: &Path) -> PathBuf {
    if let Some(path) = cli_override {
        return path.to_path_buf();
    }

    let portable = exe_dir.join("config.json");
    if portable.is_file() {
        return portable;
    }

    ProjectDirs::from("", "", "ZenRPC")
        .map(|dirs| dirs.config_dir().join("config.json"))
        .unwrap_or(portable)
}

/// Returns the user preview icons directory sibling to the resolved config file.
pub fn icons_dir_for_config(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("icons")
}

/// Returns the rotating log directory sibling to the resolved config file.
pub fn logs_dir_for_config(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("logs")
}

/// Loads `config.json` from disk, creating a minimal file if missing.
pub fn load_config(path: &Path) -> Result<AppConfig, ConfigError> {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let cfg = AppConfig::default();
            save_config_atomic(&cfg, path)?;
            return Ok(cfg);
        }
        Err(source) => {
            return Err(ConfigError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };

    let content = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let parsed: AppConfig = serde_json::from_str(content).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(parsed.normalized())
}

/// Atomically writes `bytes` to `path` via a sibling temporary file, `sync_all`, and rename.
pub fn write_bytes_atomic(path: &Path, bytes: &[u8], temp_prefix: &str) -> std::io::Result<()> {
    let parent = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)?;

    let (tmp_path, mut tmp_file) = create_sibling_temp_file(parent, temp_prefix)?;

    let write_result = tmp_file.write_all(bytes).and_then(|()| tmp_file.sync_all());
    // Close the file handle before renaming (required on Windows).
    drop(tmp_file);

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

/// Atomically persists `AppConfig` to disk via sibling temp file and rename.
pub fn save_config_atomic(cfg: &AppConfig, path: &Path) -> Result<(), ConfigError> {
    let normalized = cfg.clone().normalized();
    let mut json = serde_json::to_string_pretty(&normalized)?;
    json.push('\n');

    write_bytes_atomic(path, json.as_bytes(), ".zenrpc-config").map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn create_sibling_temp_file(parent: &Path, prefix: &str) -> std::io::Result<(PathBuf, fs::File)> {
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!("{prefix}.{pid}.{seq}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }

    Err(std::io::Error::new(
        ErrorKind::AlreadyExists,
        "failed to allocate unique temporary file",
    ))
}
