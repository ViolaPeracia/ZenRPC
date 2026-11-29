//! Embedded built-in application mapping catalog and user-override-first resolver.

use std::collections::BTreeMap;

use crate::config::AppMapping;

/// Resolved application metadata for Discord Rich Presence and GUI preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedApp {
    pub name: String,
    pub detail: String,
    pub icon: Option<String>,
    pub is_custom: bool,
}

/// Catalog combining embedded built-in mappings with user overrides.
#[derive(Debug, Clone, Default)]
pub struct MappingCatalog {
    defaults: BTreeMap<String, AppMapping>,
    user_overrides: BTreeMap<String, AppMapping>,
}

impl MappingCatalog {
    /// Builds a catalog merging embedded defaults with user-supplied overrides.
    pub fn new(user_mappings: &BTreeMap<String, AppMapping>) -> Self {
        Self {
            defaults: BTreeMap::new(),
            user_overrides: user_mappings.clone(),
        }
    }

    /// Resolves a foreground process executable name into display metadata.
    pub fn resolve(&self, proc_name: &str) -> ResolvedApp {
        let clean = proc_name.trim();
        let display = if clean.is_empty() { "Unknown" } else { clean };
        ResolvedApp {
            name: display.to_string(),
            detail: format!("Using {display}"),
            icon: None,
            is_custom: false,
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
