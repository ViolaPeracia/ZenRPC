//! ZenRPC core library.
//!
//! Exposes configuration, application mapping resolution, active-window detection,
//! Discord IPC client abstractions, and the actor-based presence engine.

pub mod config;
pub mod detector;
pub mod engine;
pub mod gui;
pub mod logging;
pub mod mappings;
pub mod platform;
pub mod rpc;
pub mod tray;

/// Embedded single source of truth for built-in application recognition rules.
pub const DEFAULT_MAPPINGS_JSON: &str = include_str!("../data/default_mappings.json");

/// Embedded single source of truth for privacy-safe built-in browser title rules.
pub const DEFAULT_TITLE_RULES_JSON: &str = include_str!("../data/default_title_rules.json");

#[cfg(test)]
mod tests {
    use super::{DEFAULT_MAPPINGS_JSON, DEFAULT_TITLE_RULES_JSON};
    use crate::config::TitleRule;
    use crate::gui::icons::EMBEDDED_ICON_KEYS;
    use std::collections::BTreeSet;
    use std::path::Path;

    #[test]
    fn embedded_default_mappings_has_expected_rules_and_matching_png_assets() {
        let mut icons = BTreeSet::new();
        let mut rule_count = 0usize;

        for line in DEFAULT_MAPPINGS_JSON.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("\"icon\": \"")
                && let Some(icon_key) = rest.strip_suffix("\",")
            {
                icons.insert(icon_key.to_string());
                rule_count += 1;
            }
        }

        assert_eq!(
            rule_count, 170,
            "expected 170 built-in mapping rules in data/default_mappings.json"
        );
        assert_eq!(
            icons.len(),
            71,
            "expected 71 unique Discord icon keys in data/default_mappings.json"
        );

        let assets_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("art_assets");
        assert!(
            assets_dir.is_dir(),
            "assets/art_assets directory must exist"
        );

        for icon in &icons {
            let png = assets_dir.join(format!("{icon}.png"));
            assert!(png.is_file(), "missing art asset PNG for icon key '{icon}'");
            let bytes = std::fs::read(&png).expect("art asset PNG should be readable");
            assert!(
                bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
                "art asset '{icon}.png' is not a valid PNG"
            );
        }
    }

    #[test]
    fn embedded_default_title_rules_are_valid_privacy_safe_and_match_embedded_icons() {
        let rules: Vec<TitleRule> = serde_json::from_str(DEFAULT_TITLE_RULES_JSON)
            .expect("data/default_title_rules.json must parse into Vec<TitleRule>");
        assert_eq!(
            rules.len(),
            24,
            "expected 24 built-in browser title rules in data/default_title_rules.json"
        );

        let privacy_sensitive: BTreeSet<&str> = [
            "Gmail",
            "Messenger",
            "Facebook",
            "ChatGPT",
            "Claude",
            "Google Docs",
            "Google Sheets",
            "Google Slides",
            "Notion",
            "Discord",
        ]
        .into_iter()
        .collect();

        let mut seen_privacy = BTreeSet::new();
        for rule in &rules {
            assert_eq!(
                rule.process.trim(),
                "browser",
                "built-in title rule '{}' must scope to the 'browser' alias",
                rule.name
            );
            assert!(
                !rule.title_contains.trim().is_empty(),
                "built-in title rule '{}' must have non-empty title_contains",
                rule.name
            );
            assert!(
                !rule.name.trim().is_empty(),
                "built-in title rule must have non-empty name"
            );
            assert!(
                !rule.detail.trim().is_empty(),
                "built-in title rule '{}' must have non-empty detail",
                rule.name
            );
            assert!(
                !rule.icon.trim().is_empty(),
                "built-in title rule '{}' must have non-empty icon",
                rule.name
            );
            assert!(
                EMBEDDED_ICON_KEYS.contains(&rule.icon.as_str()),
                "built-in title rule '{}' icon '{}' must exist in EMBEDDED_ICON_KEYS",
                rule.name,
                rule.icon
            );
            if privacy_sensitive.contains(rule.name.as_str()) {
                assert!(
                    rule.hide_title,
                    "privacy-sensitive built-in rule '{}' must default to hide_title=true",
                    rule.name
                );
                seen_privacy.insert(rule.name.as_str());
            }
        }

        assert_eq!(
            seen_privacy.len(),
            privacy_sensitive.len(),
            "all privacy-sensitive built-in rules must be present"
        );
    }
}
