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

#[cfg(test)]
mod tests {
    use super::DEFAULT_MAPPINGS_JSON;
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
}
