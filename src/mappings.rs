//! Embedded built-in application mapping catalog and user-override-first resolver.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use crate::config::{
    AppMapping, PresenceActivityType, PresenceButton, TitleRule, sanitize_presence_buttons,
};
use crate::rpc::{DISCORD_MAX_FIELD_BYTES, sanitize_discord_field};
use crate::{DEFAULT_MAPPINGS_JSON, DEFAULT_TITLE_RULES_JSON};

static BUILTIN_DEFAULTS: OnceLock<BTreeMap<String, AppMapping>> = OnceLock::new();
static BUILTIN_TITLE_RULES: OnceLock<Vec<TitleRule>> = OnceLock::new();
static BUILTIN_NORMALIZED_TITLE_RULES: OnceLock<Vec<NormalizedTitleRule>> = OnceLock::new();

/// Resolved application metadata for Discord Rich Presence and GUI preview.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResolvedApp {
    pub name: String,
    pub detail: String,
    pub icon: Option<String>,
    pub is_custom: bool,
    pub hide_title: bool,
    pub activity_type: PresenceActivityType,
    pub small_image: Option<String>,
    pub small_text: Option<String>,
    pub buttons: Vec<PresenceButton>,
}

#[derive(Debug, Clone)]
struct NormalizedTitleRule {
    process: String,
    title_contains_lower: String,
    mapping: AppMapping,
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
    title_rules: Vec<NormalizedTitleRule>,
    use_builtin_title_rules: bool,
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

fn load_builtin_title_rules() -> &'static Vec<TitleRule> {
    BUILTIN_TITLE_RULES.get_or_init(|| match serde_json::from_str(DEFAULT_TITLE_RULES_JSON) {
        Ok(rules) => rules,
        Err(err) => {
            tracing::error!(error = %err, "failed to parse embedded default_title_rules.json");
            Vec::new()
        }
    })
}

fn load_builtin_normalized_title_rules() -> &'static Vec<NormalizedTitleRule> {
    BUILTIN_NORMALIZED_TITLE_RULES.get_or_init(|| normalize_title_rules(load_builtin_title_rules()))
}

fn is_known_browser_key(norm: &str) -> bool {
    matches!(
        norm,
        "chrome"
            | "google-chrome"
            | "firefox"
            | "msedge"
            | "edge"
            | "brave"
            | "opera"
            | "opera_gx"
            | "vivaldi"
            | "arc"
            | "zen"
            | "zen-bin"
            | "zen-browser"
            | "chromium"
            | "chromium-browser"
            | "tor"
            | "tor-browser"
            | "epiphany"
            | "epiphany-browser"
    )
}

/// Returns `true` when `norm` represents a known desktop web browser targeted by `"browser"`
/// title rules (accepting either already-normalized keys like `"firefox"` or executable names
/// like `"Firefox.exe"`).
pub fn is_known_browser_process(norm: &str) -> bool {
    is_known_browser_key(&normalize_lookup_key(norm))
}

fn normalize_title_rules(title_rules: &[TitleRule]) -> Vec<NormalizedTitleRule> {
    title_rules
        .iter()
        .filter_map(|rule| {
            let proc_trimmed = rule.process.trim();
            let process = if proc_trimmed == "*" {
                "*".to_string()
            } else if proc_trimmed.eq_ignore_ascii_case("browser") {
                "browser".to_string()
            } else {
                normalize_lookup_key(proc_trimmed)
            };
            let title_contains_lower = rule.title_contains.trim().to_lowercase();
            if process.is_empty() || title_contains_lower.is_empty() {
                return None;
            }
            Some(NormalizedTitleRule {
                process,
                title_contains_lower,
                mapping: AppMapping {
                    name: rule.name.clone(),
                    icon: rule.icon.clone(),
                    detail: rule.detail.clone(),
                    hide_title: rule.hide_title,
                    activity_type: rule.activity_type,
                    small_image: rule.small_image.clone(),
                    small_text: rule.small_text.clone(),
                    buttons: rule.buttons.clone(),
                },
            })
        })
        .collect()
}

fn rule_matches_process(rule_process: &str, norm: &str) -> bool {
    if rule_process == "*" {
        true
    } else if rule_process == "browser" {
        !norm.is_empty() && is_known_browser_key(norm)
    } else {
        !norm.is_empty() && rule_process == norm
    }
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
    let small_image = sanitize_icon_key(&mapping.small_image);
    let small_text =
        sanitize_discord_field(&mapping.small_text, DISCORD_MAX_FIELD_BYTES).map(str::to_string);
    let buttons = sanitize_presence_buttons(&mapping.buttons);

    ResolvedApp {
        name,
        detail,
        icon,
        is_custom,
        hide_title: mapping.hide_title,
        activity_type: mapping.activity_type,
        small_image,
        small_text,
        buttons,
    }
}

impl MappingCatalog {
    /// Builds a catalog merging embedded defaults with user-supplied overrides.
    ///
    /// Legacy `v0.2.1` entries identical to a built-in default are excluded from
    /// [`MappingCatalog::effective_user_overrides`] so they remain classified as defaults.
    pub fn new(user_mappings: &BTreeMap<String, AppMapping>) -> Self {
        Self::with_title_rules(user_mappings, &[])
    }

    /// Builds a catalog merging embedded defaults, user process overrides, and user title rules
    /// (without built-in browser title rules enabled).
    pub fn with_title_rules(
        user_mappings: &BTreeMap<String, AppMapping>,
        title_rules: &[TitleRule],
    ) -> Self {
        Self::with_title_rules_and_builtins(user_mappings, title_rules, false)
    }

    /// Builds a catalog merging embedded defaults, user process overrides, user title rules,
    /// and optionally the embedded privacy-safe built-in browser title rules.
    pub fn with_title_rules_and_builtins(
        user_mappings: &BTreeMap<String, AppMapping>,
        user_title_rules: &[TitleRule],
        use_builtin_title_rules: bool,
    ) -> Self {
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

        let normalized_rules = normalize_title_rules(user_title_rules);

        Self {
            defaults,
            defaults_lower,
            defaults_norm,
            user_overrides,
            user_lower,
            user_norm,
            title_rules: normalized_rules,
            use_builtin_title_rules,
        }
    }

    /// Resolves `(proc_name, title)`, checking user `title_rules` first, then built-in browser
    /// title rules (when enabled, inheriting any user per-browser `hide_title: true`), and
    /// finally falling back to [`MappingCatalog::resolve`]. Returns the resolved metadata and
    /// the matched rule index.
    pub fn resolve_with_title(&self, proc_name: &str, title: &str) -> (ResolvedApp, Option<usize>) {
        if !self.title_rules.is_empty() || self.use_builtin_title_rules {
            let norm = normalize_lookup_key(proc_name);
            let title_lower = title.to_lowercase();
            let clean = clean_process_name(proc_name);

            for (idx, rule) in self.title_rules.iter().enumerate() {
                if rule_matches_process(&rule.process, &norm)
                    && title_lower.contains(&rule.title_contains_lower)
                {
                    return (build_resolved(&rule.mapping, &clean, true), Some(idx));
                }
            }

            if self.use_builtin_title_rules {
                let builtin_rules = load_builtin_normalized_title_rules();
                let user_len = self.title_rules.len();
                for (j, rule) in builtin_rules.iter().enumerate() {
                    if rule_matches_process(&rule.process, &norm)
                        && title_lower.contains(&rule.title_contains_lower)
                    {
                        let mut resolved = build_resolved(&rule.mapping, &clean, false);
                        if !resolved.hide_title && !norm.is_empty() {
                            let lower = proc_name.trim().to_ascii_lowercase();
                            let browser_hides_title = self
                                .user_lower
                                .get(&lower)
                                .or_else(|| self.user_norm.get(&norm))
                                .is_some_and(|m| m.hide_title);
                            resolved.hide_title |= browser_hides_title;
                        }
                        return (resolved, Some(user_len + j));
                    }
                }
            }
        }

        (self.resolve(proc_name), None)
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
                    ..ResolvedApp::default()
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
                    ..ResolvedApp::default()
                };
            }
        }

        ResolvedApp {
            name: clean.clone(),
            detail: format!("Using {clean}"),
            ..ResolvedApp::default()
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

    /// Returns the embedded privacy-safe built-in browser title rules.
    pub fn builtin_title_rules(&self) -> &[TitleRule] {
        load_builtin_title_rules().as_slice()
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
