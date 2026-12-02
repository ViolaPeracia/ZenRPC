use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use image::GenericImageView;
use zenrpc::DEFAULT_MAPPINGS_JSON;
use zenrpc::config::{AppMapping, PresenceActivityType, TitleRule};
use zenrpc::gui::icons::EMBEDDED_ICON_KEYS;
use zenrpc::mappings::{MappingCatalog, ResolvedApp, is_known_browser_process, sanitize_icon_key};

#[test]
fn embedded_catalog_parses_all_170_rules_and_all_71_pngs_are_512x512_rgba() {
    let catalog = MappingCatalog::new(&BTreeMap::new());
    let defaults = catalog.builtin_defaults();
    assert_eq!(
        defaults.len(),
        170,
        "expected 170 built-in rules parsed from data/default_mappings.json"
    );

    let icons: BTreeSet<&str> = defaults
        .values()
        .map(|m| m.icon.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(icons.len(), 71, "expected 71 unique built-in icon keys");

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

#[test]
fn builtin_browser_title_rules_match_browsers_and_never_hijack_code_editors() {
    for browser in [
        "chrome",
        "google-chrome",
        "firefox",
        "msedge",
        "edge",
        "brave",
        "opera",
        "vivaldi",
        "arc",
        "zen",
        "chromium",
        "tor",
        "epiphany",
        "Firefox.EXE",
        "msedge.exe",
    ] {
        assert!(
            is_known_browser_process(browser),
            "expected '{browser}' to be recognized as a known browser"
        );
    }

    for non_browser in ["code", "Code.exe", "notepad.exe", "spotify.exe", ""] {
        assert!(
            !is_known_browser_process(non_browser),
            "expected '{non_browser}' NOT to be recognized as a browser"
        );
    }

    let catalog = MappingCatalog::with_title_rules_and_builtins(&BTreeMap::new(), &[], true);
    let builtins = catalog.builtin_title_rules();
    assert_eq!(
        builtins.len(),
        24,
        "expected 24 built-in browser title rules"
    );
    for rule in builtins {
        assert!(
            EMBEDDED_ICON_KEYS.contains(&rule.icon.as_str()),
            "built-in title rule '{}' icon '{}' must exist in EMBEDDED_ICON_KEYS",
            rule.name,
            rule.icon
        );
    }

    let (yt, yt_idx) =
        catalog.resolve_with_title("firefox.exe", "Snowpoint Lounge - 思い出の森 - YouTube");
    assert!(yt_idx.is_some());
    assert_eq!(yt.name, "YouTube");
    assert_eq!(yt.icon.as_deref(), Some("youtube"));
    assert_eq!(yt.activity_type, PresenceActivityType::Watching);
    assert!(!yt.hide_title);
    assert!(!yt.is_custom);

    let (gmail, gmail_idx) = catalog.resolve_with_title("chrome.exe", "Inbox (5) - Gmail");
    assert!(gmail_idx.is_some());
    assert_eq!(gmail.name, "Gmail");
    assert_eq!(gmail.icon.as_deref(), Some("gmail"));
    assert!(gmail.hide_title);
    assert!(!gmail.is_custom);

    // Privacy-sensitive built-in rules take precedence over public ones when a private tab
    // mentions a public brand (e.g., a GitHub notification email inside Gmail or Discord #github).
    let (gmail_gh, _) = catalog.resolve_with_title(
        "msedge.exe",
        "[GitHub] Security alert - user@gmail.com - Gmail",
    );
    assert_eq!(gmail_gh.name, "Gmail");
    assert!(gmail_gh.hide_title);

    let (discord_gh, _) =
        catalog.resolve_with_title("firefox.exe", "Discord | #github | DevServer");
    assert_eq!(discord_gh.name, "Discord");
    assert!(discord_gh.hide_title);

    // GitHub repos and YouTube videos mentioning Discord/Claude/ChatGPT must NOT be hijacked.
    let (gh_discord, _) = catalog.resolve_with_title(
        "firefox.exe",
        "GitHub - ViolaPeracia/ZenRPC: Lightweight Rust Discord Rich Presence",
    );
    assert_eq!(gh_discord.name, "GitHub");
    assert_eq!(gh_discord.icon.as_deref(), Some("github"));
    assert!(!gh_discord.hide_title);

    let (gh_claude, _) = catalog.resolve_with_title(
        "firefox.exe",
        "GitHub - anthropics/claude-code: Claude Code",
    );
    assert_eq!(gh_claude.name, "GitHub");

    let (yt_mixed, _) =
        catalog.resolve_with_title("firefox.exe", "How to use ChatGPT and Discord - YouTube");
    assert_eq!(yt_mixed.name, "YouTube");
    assert_eq!(yt_mixed.activity_type, PresenceActivityType::Watching);

    let (messenger, _) = catalog.resolve_with_title("chrome.exe", "Messenger — Google Chrome");
    assert_eq!(messenger.name, "Messenger");
    assert!(messenger.hide_title);

    let (facebook, _) = catalog.resolve_with_title("chrome.exe", "Facebook — Google Chrome");
    assert_eq!(facebook.name, "Facebook");
    assert!(facebook.hide_title);

    // Listening activity type for SoundCloud / Spotify Web.
    let (sc, _) = catalog.resolve_with_title("zen.exe", "Ambient Mix on SoundCloud");
    assert_eq!(sc.name, "SoundCloud");
    assert_eq!(sc.icon.as_deref(), Some("soundcloud"));
    assert_eq!(sc.activity_type, PresenceActivityType::Listening);
    assert!(!sc.hide_title);

    // Non-browsers (like VS Code editing youtube_player.rs or github_api.rs) must NEVER be hijacked.
    let (code_yt, code_yt_idx) = catalog.resolve_with_title(
        "Code.exe",
        "youtube_player.rs - YouTube - Visual Studio Code",
    );
    assert_eq!(code_yt_idx, None);
    assert_eq!(code_yt.name, "Visual Studio Code");

    let (code_gh, code_gh_idx) = catalog.resolve_with_title("Code.exe", "github_api.rs - ZenRPC");
    assert_eq!(code_gh_idx, None);
    assert_eq!(code_gh.name, "Visual Studio Code");
}

#[test]
fn builtin_title_rule_inherits_browser_hide_title_from_custom_mappings() {
    let mut user = BTreeMap::new();
    user.insert(
        "firefox.exe".to_string(),
        AppMapping {
            name: "Firefox".to_string(),
            icon: "firefox".to_string(),
            detail: "Browsing".to_string(),
            hide_title: true,
            ..AppMapping::default()
        },
    );
    user.insert(
        "chrome".to_string(),
        AppMapping {
            name: "Google Chrome".to_string(),
            icon: "chrome".to_string(),
            detail: "Browsing".to_string(),
            hide_title: true,
            ..AppMapping::default()
        },
    );

    let catalog = MappingCatalog::with_title_rules_and_builtins(&user, &[], true);

    let (ff_yt, ff_idx) = catalog.resolve_with_title("firefox.exe", "Lo-fi Beats - YouTube");
    assert!(ff_idx.is_some());
    assert_eq!(ff_yt.name, "YouTube");
    assert!(
        ff_yt.hide_title,
        "built-in YouTube rule must inherit hide_title=true from user's firefox.exe override"
    );

    let (chrome_yt, chrome_idx) = catalog.resolve_with_title("CHROME.EXE", "Rust Conf - YouTube");
    assert!(chrome_idx.is_some());
    assert_eq!(chrome_yt.name, "YouTube");
    assert!(
        chrome_yt.hide_title,
        "built-in YouTube rule must inherit hide_title=true via normalized browser lookup"
    );

    // Other browsers without a custom hide_title override remain unaffected.
    let (edge_yt, _) = catalog.resolve_with_title("msedge.exe", "Rust Conf - YouTube");
    assert_eq!(edge_yt.name, "YouTube");
    assert!(!edge_yt.hide_title);
}

#[test]
fn user_title_rule_overrides_builtin_and_disable_flag_turns_off_builtins() {
    let mut user = BTreeMap::new();
    user.insert(
        "firefox.exe".to_string(),
        AppMapping {
            name: "Firefox".to_string(),
            icon: "firefox".to_string(),
            detail: "Browsing".to_string(),
            hide_title: true,
            ..AppMapping::default()
        },
    );

    let user_rules = vec![TitleRule {
        process: "firefox".to_string(),
        title_contains: "YouTube".to_string(),
        name: "My YouTube".to_string(),
        icon: "youtube".to_string(),
        detail: "Custom watching".to_string(),
        hide_title: false,
        activity_type: PresenceActivityType::Watching,
        ..TitleRule::default()
    }];

    let catalog_enabled = MappingCatalog::with_title_rules_and_builtins(&user, &user_rules, true);
    let (custom_yt, custom_idx) =
        catalog_enabled.resolve_with_title("firefox.exe", "Music Video - YouTube");
    assert_eq!(custom_idx, Some(0));
    assert_eq!(custom_yt.name, "My YouTube");
    assert_eq!(custom_yt.detail, "Custom watching");
    assert!(custom_yt.is_custom);
    assert!(
        !custom_yt.hide_title,
        "explicit user title rule controls its own hide_title"
    );

    // Unmatched user rule still hits built-in rules when enabled, with distinct index >= user_rules.len().
    let (builtin_gh, builtin_idx) =
        catalog_enabled.resolve_with_title("firefox.exe", "ZenRPC - GitHub");
    assert!(builtin_idx.is_some_and(|i| i >= user_rules.len()));
    assert_eq!(builtin_gh.name, "GitHub");
    assert!(!builtin_gh.is_custom);
    assert!(builtin_gh.hide_title);

    // Disabling built-in title rules turns them off cleanly.
    let catalog_disabled =
        MappingCatalog::with_title_rules_and_builtins(&BTreeMap::new(), &[], false);
    let (ff, ff_idx) = catalog_disabled.resolve_with_title("firefox.exe", "Music Video - YouTube");
    assert_eq!(ff_idx, None);
    assert_eq!(ff.name, "Firefox");
    assert!(!ff.is_custom);
}
