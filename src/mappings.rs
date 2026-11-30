//! Embedded built-in application mapping catalog and user-override-first resolver.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use crate::DEFAULT_MAPPINGS_JSON;
use crate::config::AppMapping;

static BUILTIN_DEFAULTS: OnceLock<BTreeMap<String, AppMapping>> = OnceLock::new();

/// Resolved application metadata for Discord Rich Presence and GUI preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedApp {
    pub name: String,
    pub detail: String,
    pub icon: Option<String>,
    pub is_custom: bool,
    pub hide_title: bool,
}

/// Catalog combining embedded built-in mappings with user overrides.
#[derive(Debug, Clone, Default)]
pub struct MappingCatalog {
    defaults: BTreeMap<String, AppMapping>,
    defaults_lower: HashMap<String, AppMapping>,
    defaults_norm: HashMap<String, AppMapping>,
    user_overrides: BTreeMap<String, AppMapping>,
    user_lower: HashMap<String, AppMapping>,
    user_norm: HashMap<String, AppMapping>,
}

fn load_builtin_defaults() -> &'static BTreeMap<String, AppMapping> {
    BUILTIN_DEFAULTS.get_or_init(|| match serde_json::from_str(DEFAULT_MAPPINGS_JSON) {
        Ok(map) => map,
        Err(err) => {
            tracing::error!(error = %err, "failed to parse embedded default_mappings.json");
            BTreeMap::new()
        }
    })
}

fn has_exe_suffix(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".exe")
}

/// Strips a trailing ASCII case-insensitive `.exe` suffix and outer whitespace.
pub fn strip_exe_suffix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if has_exe_suffix(trimmed) {
        trimmed[..trimmed.len() - 4].trim()
    } else {
        trimmed
    }
}

fn clean_process_name(raw: &str) -> String {
    let stripped = strip_exe_suffix(raw);
    if stripped.is_empty() {
        "Unknown".to_string()
    } else {
        stripped.to_string()
    }
}

/// Normalizes a process name for case-insensitive, `.exe`-agnostic lookups.
pub fn normalize_lookup_key(raw: &str) -> String {
    strip_exe_suffix(raw).to_ascii_lowercase()
}

fn build_resolved(mapping: &AppMapping, clean_proc: &str, is_custom: bool) -> ResolvedApp {
    let name = if mapping.name.trim().is_empty() {
        clean_proc.to_string()
    } else {
        mapping.name.trim().to_string()
    };
    let detail = if mapping.detail.trim().is_empty() {
        format!("Using {name}")
    } else {
        mapping.detail.trim().to_string()
    };
    let icon = sanitize_icon_key(&mapping.icon);

    ResolvedApp {
        name,
        detail,
        icon,
        is_custom,
        hide_title: mapping.hide_title,
    }
}

impl MappingCatalog {
    /// Builds a catalog merging embedded defaults with user-supplied overrides.
    ///
    /// Legacy `v0.2.1` entries identical to a built-in default are excluded from
    /// [`MappingCatalog::effective_user_overrides`] so they remain classified as defaults.
    pub fn new(user_mappings: &BTreeMap<String, AppMapping>) -> Self {
        let defaults = load_builtin_defaults().clone();

        let mut defaults_lower = HashMap::with_capacity(defaults.len());
        let mut defaults_norm = HashMap::with_capacity(defaults.len());
        for (key, mapping) in &defaults {
            let trimmed_key = key.trim();
            defaults_lower.insert(trimmed_key.to_ascii_lowercase(), mapping.clone());
            let norm = normalize_lookup_key(trimmed_key);
            if !norm.is_empty()
                && (has_exe_suffix(trimmed_key) || !defaults_norm.contains_key(&norm))
            {
                defaults_norm.insert(norm, mapping.clone());
            }
        }

        let mut user_overrides = BTreeMap::new();
        let mut user_lower = HashMap::new();
        let mut user_norm = HashMap::new();

        for (key, mapping) in user_mappings {
            let trimmed_key = key.trim();
            if trimmed_key.is_empty() {
                continue;
            }
            let lower_key = trimmed_key.to_ascii_lowercase();

            if defaults_lower
                .get(&lower_key)
                .is_some_and(|builtin| builtin == mapping)
            {
                continue;
            }

            user_overrides.insert(trimmed_key.to_string(), mapping.clone());
            user_lower.insert(lower_key, mapping.clone());
            let norm = normalize_lookup_key(trimmed_key);
            if !norm.is_empty() && (has_exe_suffix(trimmed_key) || !user_norm.contains_key(&norm)) {
                user_norm.insert(norm, mapping.clone());
            }
        }

        Self {
            defaults,
            defaults_lower,
            defaults_norm,
            user_overrides,
            user_lower,
            user_norm,
        }
    }

    /// Resolves a foreground process executable name into display metadata.
    pub fn resolve(&self, proc_name: &str) -> ResolvedApp {
        let clean = clean_process_name(proc_name);
        let lower = proc_name.trim().to_ascii_lowercase();
        let norm = normalize_lookup_key(proc_name);

        if !norm.is_empty() {
            if let Some(mapping) = self
                .user_lower
                .get(&lower)
                .or_else(|| self.user_norm.get(&norm))
            {
                return build_resolved(mapping, &clean, true);
            }

            if let Some(mapping) = self
                .defaults_lower
                .get(&lower)
                .or_else(|| self.defaults_norm.get(&norm))
            {
                return build_resolved(mapping, &clean, false);
            }

            if norm.starts_with("gimp-") || norm.starts_with("gimp_") {
                if let Some(gimp) = self.defaults_lower.get("gimp") {
                    return build_resolved(gimp, &clean, false);
                }
                return ResolvedApp {
                    name: "GIMP".to_string(),
                    detail: "Editing image".to_string(),
                    icon: Some("gimp".to_string()),
                    is_custom: false,
                    hide_title: false,
                };
            }

            if norm.starts_with("discordptb")
                || norm.starts_with("discord-ptb")
                || norm.starts_with("discord_ptb")
            {
                return ResolvedApp {
                    name: "Discord PTB".to_string(),
                    detail: "Chatting".to_string(),
                    icon: Some("discord".to_string()),
                    is_custom: false,
                    hide_title: false,
                };
            }
        }

        ResolvedApp {
            name: clean.clone(),
            detail: format!("Using {clean}"),
            icon: None,
            is_custom: false,
            hide_title: false,
        }
    }

    /// Returns only the user mappings that differ from built-in defaults.
    pub fn effective_user_overrides(&self) -> BTreeMap<String, AppMapping> {
        self.user_overrides.clone()
    }

    /// Returns the embedded built-in application mapping catalog.
    pub fn builtin_defaults(&self) -> &BTreeMap<String, AppMapping> {
        &self.defaults
    }

    /// Returns `true` when `(key, mapping)` matches a built-in default entry verbatim.
    pub fn matches_builtin_default(&self, key: &str, mapping: &AppMapping) -> bool {
        let lower_key = key.trim().to_ascii_lowercase();
        self.defaults_lower
            .get(&lower_key)
            .is_some_and(|builtin| builtin == mapping)
    }
}

/// Sanitizes an icon asset key to `[a-zA-Z0-9_-]`, rejecting path traversal or empty values.
pub fn sanitize_icon_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}
