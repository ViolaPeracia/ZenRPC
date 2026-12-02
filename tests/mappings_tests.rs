use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use image::GenericImageView;
use zenrpc::DEFAULT_MAPPINGS_JSON;
use zenrpc::config::{AppMapping, TitleRule};
use zenrpc::mappings::{MappingCatalog, ResolvedApp, sanitize_icon_key};

#[test]
fn embedded_catalog_parses_all_150_rules_and_all_59_pngs_are_512x512_rgba() {
    let catalog = MappingCatalog::new(&BTreeMap::new());
    let defaults = catalog.builtin_defaults();
    assert_eq!(
        defaults.len(),
        150,
        "expected 150 built-in rules parsed from data/default_mappings.json"
    );

    let icons: BTreeSet<&str> = defaults
        .values()
        .map(|m| m.icon.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(icons.len(), 59, "expected 59 unique built-in icon keys");

    let assets_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("art_assets");

    for icon in &icons {
        assert_eq!(
            sanitize_icon_key(icon).as_deref(),
            Some(*icon),
            "built-in icon key '{icon}' must pass sanitize_icon_key"
        );
        let png_path = assets_dir.join(format!("{icon}.png"));
        assert!(png_path.is_file(), "missing PNG asset for '{icon}'");

        let img = image::open(&png_path)
            .unwrap_or_else(|e| panic!("failed to decode '{}': {e}", png_path.display()));
        assert_eq!(
            img.dimensions(),
            (512, 512),
            "art asset '{icon}.png' must be 512x512"
        );
        assert_eq!(
            img.color(),
            image::ColorType::Rgba8,
            "art asset '{icon}.png' must be RGBA8"
        );
    }
}

#[test]
fn sanitize_icon_key_allows_safe_keys_and_rejects_traversal() {
    assert_eq!(sanitize_icon_key("vscode").as_deref(), Some("vscode"));
    assert_eq!(
        sanitize_icon_key("  My_Custom-Icon_01  ").as_deref(),
        Some("My_Custom-Icon_01")
    );

    for bad in [
        "",
        "   ",
        "../secret",
        "..\\secret",
        "a/b",
        "a\\b",
        "icon.png",
        "my icon",
        "icon:1",
        "..",
        ".",
    ] {
        assert_eq!(
            sanitize_icon_key(bad),
            None,
            "sanitize_icon_key should reject '{bad}'"
        );
    }
}

#[test]
fn user_override_beats_builtin_regardless_of_case_or_exe_suffix() {
    let mut user = BTreeMap::new();
    user.insert(
        "code".to_string(),
        AppMapping {
            name: "VS Code Custom".to_string(),
            icon: "custom_vscode".to_string(),
            detail: "Shipping Rust".to_string(),
            ..AppMapping::default()
        },
    );

    let catalog = MappingCatalog::new(&user);
    assert_eq!(
        catalog.resolve("Code.exe"),
        ResolvedApp {
            name: "VS Code Custom".to_string(),
            detail: "Shipping Rust".to_string(),
            icon: Some("custom_vscode".to_string()),
            is_custom: true,
            ..ResolvedApp::default()
        }
    );

    let mut user_exe = BTreeMap::new();
    user_exe.insert(
        "code.exe".to_string(),
        AppMapping {
            name: "VS Code Exe Custom".to_string(),
            icon: "vscode".to_string(),
            detail: "Debugging".to_string(),
            ..AppMapping::default()
        },
    );
    let catalog_exe = MappingCatalog::new(&user_exe);
    assert_eq!(
        catalog_exe.resolve("CODE.EXE"),
        ResolvedApp {
            name: "VS Code Exe Custom".to_string(),
            detail: "Debugging".to_string(),
            icon: Some("vscode".to_string()),
            is_custom: true,
            ..ResolvedApp::default()
        }
    );
}

#[test]
fn legacy_v021_config_with_unmodified_defaults_classified_as_default() {
    let mut legacy_user: BTreeMap<String, AppMapping> =
        serde_json::from_str(DEFAULT_MAPPINGS_JSON).expect("parse default mappings");
    legacy_user.insert(
        "MyCustomApp.exe".to_string(),
        AppMapping {
            name: "My Custom App".to_string(),
            icon: "my_custom".to_string(),
            detail: "Working".to_string(),
            ..AppMapping::default()
        },
    );

    let catalog = MappingCatalog::new(&legacy_user);
    let effective = catalog.effective_user_overrides();
    assert_eq!(
        effective.len(),
        1,
        "unmodified legacy copies of built-in defaults must not be treated as custom"
    );
    assert!(effective.contains_key("MyCustomApp.exe"));

    let vscode = catalog.resolve("Code.exe");
    assert_eq!(vscode.name, "Visual Studio Code");
    assert_eq!(vscode.detail, "Editing code");
    assert_eq!(vscode.icon.as_deref(), Some("vscode"));
    assert!(!vscode.is_custom);

    let custom = catalog.resolve("mycustomapp.exe");
    assert_eq!(custom.name, "My Custom App");
    assert!(custom.is_custom);
}

#[test]
fn prefix_fallbacks_resolve_gimp_and_discord_ptb_variants() {
    let catalog = MappingCatalog::new(&BTreeMap::new());

    let gimp_dash = catalog.resolve("gimp-2.10.exe");
    assert_eq!(gimp_dash.name, "GIMP");
    assert_eq!(gimp_dash.icon.as_deref(), Some("gimp"));
    assert_eq!(gimp_dash.detail, "Editing image");
    assert!(!gimp_dash.is_custom);

    let gimp_under = catalog.resolve("gimp_2.99");
    assert_eq!(gimp_under.name, "GIMP");
    assert_eq!(gimp_under.icon.as_deref(), Some("gimp"));

    for proc_name in ["DiscordPTB.exe", "discordptb-beta.exe", "discord_ptb.exe"] {
        let resolved = catalog.resolve(proc_name);
        assert_eq!(resolved.name, "Discord PTB", "for {proc_name}");
        assert_eq!(resolved.icon.as_deref(), Some("discord"), "for {proc_name}");
        assert!(!resolved.is_custom, "for {proc_name}");
    }
}

#[test]
fn blank_name_and_detail_fallback_cleanly_and_sanitize_hostile_icon() {
    let mut user = BTreeMap::new();
    user.insert(
        "MyTool.exe".to_string(),
        AppMapping {
            name: "   ".to_string(),
            icon: "../../Windows/win".to_string(),
            detail: "".to_string(),
            ..AppMapping::default()
        },
    );

    let catalog = MappingCatalog::new(&user);
    assert_eq!(
        catalog.resolve("MyTool.exe"),
        ResolvedApp {
            name: "MyTool".to_string(),
            detail: "Using MyTool".to_string(),
            icon: None,
            is_custom: true,
            ..ResolvedApp::default()
        }
    );
}

#[test]
fn unrecognized_process_falls_back_to_clean_name() {
    let catalog = MappingCatalog::new(&BTreeMap::new());
    assert_eq!(
        catalog.resolve("UnknownUtility.exe"),
        ResolvedApp {
            name: "UnknownUtility".to_string(),
            detail: "Using UnknownUtility".to_string(),
            ..ResolvedApp::default()
        }
    );
    assert_eq!(
        catalog.resolve("   "),
        ResolvedApp {
            name: "Unknown".to_string(),
            detail: "Using Unknown".to_string(),
            ..ResolvedApp::default()
        }
    );
}

#[test]
fn per_app_hide_title_propagates_and_differentiates_builtin_override() {
    let mut user = BTreeMap::new();
    let override_mapping = AppMapping {
        name: "Google Chrome".to_string(),
        icon: "chrome".to_string(),
        detail: "Browsing".to_string(),
        hide_title: true,
        ..AppMapping::default()
    };
    user.insert("chrome.exe".to_string(), override_mapping.clone());

    let catalog = MappingCatalog::new(&user);
    assert!(
        !catalog.matches_builtin_default("chrome.exe", &override_mapping),
        "hide_title=true must count as a distinct custom override over built-in chrome.exe"
    );
    let resolved = catalog.resolve("CHROME.EXE");
    assert!(resolved.is_custom);
    assert!(resolved.hide_title);

    let default_code = catalog.resolve("Code.exe");
    assert!(!default_code.is_custom);
    assert!(!default_code.hide_title);
}

#[test]
fn title_rule_matches_case_insensitively_before_process_mapping() {
    let rules = vec![
        TitleRule {
            process: "chrome.exe".to_string(),
            title_contains: "youtube".to_string(),
            name: "YouTube".to_string(),
            icon: "youtube".to_string(),
            detail: "Watching video".to_string(),
            hide_title: false,
            ..TitleRule::default()
        },
        TitleRule {
            process: "*".to_string(),
            title_contains: "pull request".to_string(),
            name: "Code Review".to_string(),
            icon: "github".to_string(),
            detail: "Reviewing PR".to_string(),
            hide_title: true,
            ..TitleRule::default()
        },
    ];
    let catalog = MappingCatalog::with_title_rules(&BTreeMap::new(), &rules);

    let (yt, yt_idx) = catalog.resolve_with_title("CHROME.EXE", "Lo-fi Hip Hop - YouTube");
    assert_eq!(yt_idx, Some(0));
    assert_eq!(yt.name, "YouTube");
    assert_eq!(yt.detail, "Watching video");
    assert_eq!(yt.icon.as_deref(), Some("youtube"));
    assert!(yt.is_custom);
    assert!(!yt.hide_title);

    // Non-matching Chrome title falls back to built-in Google Chrome mapping.
    let (chrome, chrome_idx) = catalog.resolve_with_title("chrome.exe", "Rust Docs");
    assert_eq!(chrome_idx, None);
    assert_eq!(chrome.name, "Google Chrome");
    assert!(!chrome.is_custom);

    // Wildcard process "*" matches any executable.
    let (pr, pr_idx) = catalog.resolve_with_title("firefox.exe", "ZenRPC Pull Request #42");
    assert_eq!(pr_idx, Some(1));
    assert_eq!(pr.name, "Code Review");
    assert_eq!(pr.detail, "Reviewing PR");
    assert!(pr.is_custom);
    assert!(pr.hide_title);
}
