use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use image::{ImageBuffer, Rgba};
use tempfile::tempdir;

use zenrpc::config::{
    AppConfig, AppMapping, DEFAULT_PRIVATE_STATUS_TEXT, MAX_INTERVAL_SECS, PLACEHOLDER_CLIENT_ID,
    PresenceActivityType, PresenceButton, TitleRule,
};
use zenrpc::gui::dashboard::{
    elapsed_secs_from_start, format_elapsed_duration, validate_manual_status,
};
use zenrpc::gui::icons::{
    EMBEDDED_ICON_KEYS, IconSource, MAX_CUSTOM_ICON_BYTES, PNG_MAGIC, embedded_icon_bytes,
    export_embedded_art_assets, import_custom_icon_png, monogram_initials, resolve_icon_source,
    validate_png_dimensions,
};
use zenrpc::gui::mappings::{
    MappingFilter, active_title_rules_count, apply_mapping_edit, apply_title_rule_edit,
    build_mapping_rows, derive_icon_key_from_process, filter_mapping_rows, paginate_slice,
    remove_title_rule, toggle_builtin_title_rules,
};
use zenrpc::gui::save_config_safely;
use zenrpc::gui::settings::{AutostartBackend, SettingsForm, persist_settings_with_autostart};
use zenrpc::gui::theme;
use zenrpc::mappings::MappingCatalog;

fn create_valid_test_png(path: &Path) {
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(16, 16, Rgba([0x58, 0x65, 0xF2, 0xFF]));
    img.save_with_format(path, image::ImageFormat::Png)
        .expect("should encode valid 16x16 PNG fixture");
}

#[test]
fn embedded_icons_cover_all_89_art_assets() {
    assert_eq!(
        EMBEDDED_ICON_KEYS.len(),
        89,
        "expected exactly 89 embedded built-in icons"
    );

    let assets_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("art_assets");
    let sources_md = fs::read_to_string(assets_dir.join("SOURCES.md"))
        .expect("assets/art_assets/SOURCES.md should be readable");
    let mut disk_keys = BTreeSet::new();
    for entry in fs::read_dir(&assets_dir).expect("assets/art_assets should be readable") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) == Some("png")
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        {
            disk_keys.insert(stem.to_string());
        }
    }

    let embedded_keys: BTreeSet<String> = EMBEDDED_ICON_KEYS
        .iter()
        .map(|k| (*k).to_string())
        .collect();
    assert_eq!(
        embedded_keys, disk_keys,
        "embedded icon table must match every PNG in assets/art_assets"
    );

    for key in EMBEDDED_ICON_KEYS {
        let bytes = embedded_icon_bytes(key)
            .unwrap_or_else(|| panic!("missing embedded bytes for key '{key}'"));
        assert!(
            bytes.starts_with(&PNG_MAGIC),
            "embedded asset '{key}' must have valid PNG magic bytes"
        );
        let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .unwrap_or_else(|e| panic!("embedded asset '{key}' failed to decode as PNG: {e}"));
        assert_eq!(
            (img.width(), img.height()),
            (512, 512),
            "embedded asset '{key}.png' must be 512x512"
        );
        assert_eq!(
            img.color(),
            image::ColorType::Rgba8,
            "embedded asset '{key}.png' must be RGBA8"
        );
        assert!(
            sources_md.contains(&format!("| `{key}` |")),
            "assets/art_assets/SOURCES.md is missing attribution row for '{key}'"
        );
    }
}

#[test]
fn icon_resolution_follows_three_tier_order() {
    let dir = tempdir().expect("tempdir");
    let icons_dir = dir.path().join("icons");
    fs::create_dir_all(&icons_dir).expect("create icons dir");

    // Tier 2: embedded PNG resolves when no user override exists (case-insensitive).
    assert_eq!(
        resolve_icon_source(&icons_dir, Some("VSCode"), "Visual Studio Code"),
        IconSource::Embedded("vscode")
    );

    // Tier 1: user PNG in <icons_dir>/<key>.png overrides embedded PNG.
    let user_override = icons_dir.join("vscode.png");
    create_valid_test_png(&user_override);
    assert_eq!(
        resolve_icon_source(&icons_dir, Some("vscode"), "Visual Studio Code"),
        IconSource::UserFile(user_override)
    );

    // Tier 3: missing key, None, or traversal key falls back to monogram initials.
    assert_eq!(
        resolve_icon_source(&icons_dir, Some("nonexistent_app"), "My Custom Tool"),
        IconSource::Monogram("MC".to_string())
    );
    assert_eq!(
        resolve_icon_source(&icons_dir, None, "Zalo"),
        IconSource::Monogram("ZA".to_string())
    );
    assert_eq!(
        resolve_icon_source(&icons_dir, Some("../vscode"), "Ghi chú"),
        IconSource::Monogram("GC".to_string())
    );
}

#[test]
fn monogram_initials_handles_unicode_and_edge_cases() {
    assert_eq!(monogram_initials("Visual Studio Code"), "VS");
    assert_eq!(monogram_initials("Zalo"), "ZA");
    assert_eq!(monogram_initials("Ghi chú"), "GC");
    assert_eq!(monogram_initials("   "), "?");
    assert_eq!(monogram_initials("x"), "X");
}

#[test]
fn import_custom_icon_validates_and_copies_valid_png() {
    let dir = tempdir().expect("tempdir");
    let src = dir.path().join("source.png");
    let icons_dir = dir.path().join("icons");
    create_valid_test_png(&src);

    let dest = import_custom_icon_png(&src, &icons_dir, "my_custom-app")
        .expect("valid PNG should import cleanly");
    assert_eq!(dest, icons_dir.join("my_custom-app.png"));
    assert!(dest.is_file());
    let imported_bytes = fs::read(&dest).expect("read imported icon");
    assert!(imported_bytes.starts_with(&PNG_MAGIC));
}

#[test]
fn import_custom_icon_rejects_path_traversal_keys() {
    let dir = tempdir().expect("tempdir");
    let src = dir.path().join("source.png");
    let icons_dir = dir.path().join("icons");
    create_valid_test_png(&src);

    for bad_key in ["", "   ", "../evil", "..\\secret", "a/b", "a\\b", "foo.png"] {
        let err = import_custom_icon_png(&src, &icons_dir, bad_key)
            .expect_err(&format!("expected key '{bad_key}' to be rejected"));
        assert!(!err.is_empty());
    }

    assert!(
        !dir.path().join("evil.png").exists(),
        "must never write outside icons_dir"
    );
}

#[test]
fn import_custom_icon_rejects_non_png_magic_and_corrupt_payload() {
    let dir = tempdir().expect("tempdir");
    let icons_dir = dir.path().join("icons");

    let fake_png = dir.path().join("fake.png");
    fs::write(&fake_png, b"not a png at all").expect("write fake file");
    let err = import_custom_icon_png(&fake_png, &icons_dir, "fake_app")
        .expect_err("non-PNG magic bytes must be rejected");
    assert!(err.contains("PNG"), "unexpected error: {err}");

    let corrupt_png = dir.path().join("corrupt.png");
    let mut bad_bytes = PNG_MAGIC.to_vec();
    bad_bytes.extend_from_slice(b"corrupted-ihdr-chunk");
    fs::write(&corrupt_png, &bad_bytes).expect("write corrupt png");
    let err = import_custom_icon_png(&corrupt_png, &icons_dir, "corrupt_app")
        .expect_err("corrupt PNG payload must be rejected");
    assert!(
        err.contains("PNG header") || err.contains("decoded"),
        "unexpected error: {err}"
    );
}

#[test]
fn validate_png_dimensions_rejects_oversized_ihdr_without_decoding_pixels() {
    // Minimal 33-byte PNG signature + IHDR chunk claiming 11,000 x 11,000 pixels (zero IDAT payload).
    let mut header = Vec::with_capacity(33);
    header.extend_from_slice(&PNG_MAGIC);
    header.extend_from_slice(&13u32.to_be_bytes()); // IHDR length
    header.extend_from_slice(b"IHDR");
    header.extend_from_slice(&11_000u32.to_be_bytes()); // width
    header.extend_from_slice(&11_000u32.to_be_bytes()); // height
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    header.extend_from_slice(&0xce2f_9a8au32.to_be_bytes()); // valid CRC32 for the IHDR above
    // Minimal 0-byte IDAT chunk header so the PNG header parser stops before any pixel decode.
    header.extend_from_slice(&0u32.to_be_bytes());
    header.extend_from_slice(b"IDAT");
    header.extend_from_slice(&0x35af_061eu32.to_be_bytes()); // CRC32("IDAT")

    let err = validate_png_dimensions(&header)
        .expect_err("PNG header claiming 11000x11000 must be rejected before pixel allocation");
    assert!(err.contains("4096"), "unexpected error: {err}");
}

#[test]
fn import_custom_icon_rejects_oversized_file() {
    let dir = tempdir().expect("tempdir");
    let icons_dir = dir.path().join("icons");
    let big_file = dir.path().join("huge.png");

    let mut oversized = vec![0u8; (MAX_CUSTOM_ICON_BYTES as usize) + 16];
    oversized[..PNG_MAGIC.len()].copy_from_slice(&PNG_MAGIC);
    fs::write(&big_file, &oversized).expect("write oversized file");

    let err = import_custom_icon_png(&big_file, &icons_dir, "big_app")
        .expect_err("file over 4 MB must be rejected");
    assert!(err.contains("4 MB"), "unexpected error: {err}");
}

#[test]
fn mappings_search_filter_and_pagination_behave_accurately() {
    let mut user_mappings = BTreeMap::new();
    user_mappings.insert(
        "code.exe".to_string(),
        AppMapping {
            name: "My VS Code".to_string(),
            icon: "vscode".to_string(),
            detail: "Hacking ZenRPC".to_string(),
            ..AppMapping::default()
        },
    );
    user_mappings.insert(
        "custom_tool.exe".to_string(),
        AppMapping {
            name: "Custom Tool".to_string(),
            icon: "custom_tool".to_string(),
            detail: "Building widgets".to_string(),
            ..AppMapping::default()
        },
    );

    let catalog = MappingCatalog::new(&user_mappings);
    let all_rows = build_mapping_rows(&catalog);

    // User override "code.exe" replaces built-in "Code.exe" without duplicate entries.
    let code_rows: Vec<_> = all_rows
        .iter()
        .filter(|r| r.process_key.eq_ignore_ascii_case("code.exe"))
        .collect();
    assert_eq!(code_rows.len(), 1);
    assert!(code_rows[0].is_custom);
    assert_eq!(code_rows[0].mapping.name, "My VS Code");

    let custom_only = filter_mapping_rows(&all_rows, "", MappingFilter::Custom);
    assert_eq!(custom_only.len(), 2);

    let default_only = filter_mapping_rows(&all_rows, "", MappingFilter::Default);
    assert!(default_only.iter().all(|r| !r.is_custom));
    assert_eq!(default_only.len() + custom_only.len(), all_rows.len());

    let query_hits = filter_mapping_rows(&all_rows, "zenrpc", MappingFilter::All);
    assert_eq!(query_hits.len(), 1);
    assert_eq!(query_hits[0].process_key, "code.exe");

    // Cross-platform pairs (`firefox` & `firefox.exe`) deduplicate into one row per stem.
    let firefox_rows: Vec<_> = all_rows
        .iter()
        .filter(|r| {
            r.process_key.eq_ignore_ascii_case("firefox")
                || r.process_key.eq_ignore_ascii_case("firefox.exe")
        })
        .collect();
    assert_eq!(
        firefox_rows.len(),
        1,
        "platform duplicate stems must collapse to a single row: {firefox_rows:?}"
    );
    #[cfg(windows)]
    assert_eq!(firefox_rows[0].process_key, "firefox.exe");

    // Extensionless custom override ("notepad") must supersede built-in "notepad.exe".
    let mut notepad_override = BTreeMap::new();
    notepad_override.insert(
        "notepad".to_string(),
        AppMapping {
            name: "My Notes".to_string(),
            icon: "notepad".to_string(),
            detail: "Writing".to_string(),
            ..AppMapping::default()
        },
    );
    let notepad_rows: Vec<_> = build_mapping_rows(&MappingCatalog::new(&notepad_override))
        .into_iter()
        .filter(|r| {
            r.process_key.eq_ignore_ascii_case("notepad")
                || r.process_key.eq_ignore_ascii_case("notepad.exe")
        })
        .collect();
    assert_eq!(notepad_rows.len(), 1);
    assert!(notepad_rows[0].is_custom);
    assert_eq!(notepad_rows[0].process_key, "notepad");

    // Pagination checks: normal page, final partial page, out-of-bounds clamp, empty list.
    let items: Vec<usize> = (0..23).collect();
    let (p0, idx0, total) = paginate_slice(&items, 0, 10);
    assert_eq!((p0.len(), idx0, total), (10, 0, 3));
    let (p2, idx2, _) = paginate_slice(&items, 99, 10);
    assert_eq!((p2, idx2), (&[20, 21, 22][..], 2));

    let empty: Vec<usize> = Vec::new();
    let (pe, idxe, totale) = paginate_slice(&empty, 5, 10);
    assert!(pe.is_empty());
    assert_eq!((idxe, totale), (0, 1));
}

#[test]
fn elapsed_timer_formatting_and_calculation() {
    assert_eq!(format_elapsed_duration(0), "00:00");
    assert_eq!(format_elapsed_duration(45), "00:45");
    assert_eq!(format_elapsed_duration(252), "04:12");
    assert_eq!(format_elapsed_duration(3600), "01:00:00");
    assert_eq!(format_elapsed_duration(3909), "01:05:09");

    assert_eq!(elapsed_secs_from_start(Some(1000), 1045), Some(45));
    assert_eq!(elapsed_secs_from_start(Some(1050), 1000), Some(0));
    assert_eq!(elapsed_secs_from_start(None, 1000), None);
}

#[test]
fn settings_validation_enforces_minimums_and_preserves_large_intervals() {
    let base = AppConfig::default();

    let mut form = SettingsForm::from_config(&base);
    form.update_interval_text = "300".to_string();
    form.reconnect_delay_text = "180".to_string();
    let parsed = form
        .parse_and_validate(&base)
        .expect("values above 120s must be preserved");
    assert_eq!(parsed.update_interval, 300);
    assert_eq!(parsed.reconnect_delay, 180);

    form.update_interval_text = "14".to_string();
    assert!(
        form.parse_and_validate(&base).is_err(),
        "update_interval < 15s must fail validation"
    );

    form.update_interval_text = "15".to_string();
    form.reconnect_delay_text = "4".to_string();
    assert!(
        form.parse_and_validate(&base).is_err(),
        "reconnect_delay < 5s must fail validation"
    );

    form.update_interval_text = (MAX_INTERVAL_SECS + 1).to_string();
    form.reconnect_delay_text = "10".to_string();
    assert!(
        form.parse_and_validate(&base).is_err(),
        "update_interval above MAX_INTERVAL_SECS must fail validation"
    );

    form.update_interval_text = "15".to_string();
    form.reconnect_delay_text = (MAX_INTERVAL_SECS + 1).to_string();
    assert!(
        form.parse_and_validate(&base).is_err(),
        "reconnect_delay above MAX_INTERVAL_SECS must fail validation"
    );

    // Client ID validation: allow empty or 17-20 digits; reject usernames / short numbers.
    form.reconnect_delay_text = "10".to_string();
    form.client_id = "my_discord_username".to_string();
    assert!(
        form.parse_and_validate(&base).is_err(),
        "non-numeric Client ID must fail validation"
    );
    form.client_id = "12345".to_string();
    assert!(
        form.parse_and_validate(&base).is_err(),
        "short numeric Client ID must fail validation"
    );
    form.client_id = "123456789012345678".to_string();
    assert!(form.has_unsaved_changes(&base));
    let valid_cfg = form
        .parse_and_validate(&base)
        .expect("18-digit Snowflake Client ID should validate");
    assert_eq!(valid_cfg.client_id, "123456789012345678");

    // Legacy Python config with YOUR_CLIENT_ID_HERE must not block saving other settings.
    let legacy_cfg = AppConfig {
        client_id: PLACEHOLDER_CLIENT_ID.to_string(),
        ..AppConfig::default()
    };
    let legacy_form = SettingsForm::from_config(&legacy_cfg);
    assert_eq!(legacy_form.client_id, "");
    assert!(
        !legacy_form.has_unsaved_changes(&legacy_cfg),
        "legacy placeholder should not trigger false unsaved changes"
    );
    let mut pasted_placeholder = SettingsForm::from_config(&legacy_cfg);
    pasted_placeholder.client_id = PLACEHOLDER_CLIENT_ID.to_string();
    let saved_legacy = pasted_placeholder
        .parse_and_validate(&legacy_cfg)
        .expect("legacy placeholder must normalize to blank instead of blocking Save");
    assert_eq!(saved_legacy.client_id, "");
}

#[test]
fn mapping_edit_helpers_handle_mixed_case_exe_and_skip_redundant_default_copies() {
    assert_eq!(
        derive_icon_key_from_process("MyTool.Exe").as_deref(),
        Some("mytool")
    );
    assert_eq!(
        derive_icon_key_from_process("Visual Studio.EXE").as_deref(),
        Some("visual_studio")
    );

    let catalog = MappingCatalog::new(&BTreeMap::new());
    let base = AppConfig::default();

    // Saving an unchanged built-in default ("Code.exe") must not insert a redundant custom_mappings entry.
    let (unchanged_cfg, saved_key, reverted) = apply_mapping_edit(
        None,
        "Code.exe",
        "Visual Studio Code",
        "vscode",
        "Editing code",
        false,
        PresenceActivityType::Playing,
        "",
        "",
        &[],
        &base,
        &catalog,
    )
    .expect("unchanged built-in default should validate cleanly");
    assert_eq!(saved_key, "Code.exe");
    assert!(reverted);
    assert!(
        unchanged_cfg.custom_mappings.is_empty(),
        "must not write an identical built-in default into custom_mappings"
    );

    // Saving a real override inserts into custom_mappings; renaming removes the old key case-insensitively.
    let (custom_cfg, _, reverted_custom) = apply_mapping_edit(
        None,
        "Code.exe",
        "VS Code Insiders",
        "vscode",
        "Shipping Rust",
        false,
        PresenceActivityType::Playing,
        "",
        "",
        &[],
        &base,
        &catalog,
    )
    .expect("custom override should succeed");
    assert!(!reverted_custom);
    assert!(custom_cfg.custom_mappings.contains_key("Code.exe"));

    let (renamed_cfg, _, _) = apply_mapping_edit(
        Some("code.exe"),
        "CodeInsiders.exe",
        "VS Code Insiders",
        "vscode",
        "Shipping Rust",
        false,
        PresenceActivityType::Playing,
        "",
        "",
        &[],
        &custom_cfg,
        &catalog,
    )
    .expect("renaming custom override should succeed");
    assert!(!renamed_cfg.custom_mappings.contains_key("Code.exe"));
    assert!(renamed_cfg.custom_mappings.contains_key("CodeInsiders.exe"));
}

#[test]
fn mapping_hide_title_toggles_custom_override_and_reverts_cleanly() {
    let catalog = MappingCatalog::new(&BTreeMap::new());
    let base = AppConfig::default();

    let (hidden_cfg, _, reverted_hidden) = apply_mapping_edit(
        None,
        "Code.exe",
        "Visual Studio Code",
        "vscode",
        "Editing code",
        true,
        PresenceActivityType::Playing,
        "",
        "",
        &[],
        &base,
        &catalog,
    )
    .expect("hide_title=true on built-in must succeed");
    assert!(!reverted_hidden);
    assert!(hidden_cfg.custom_mappings["Code.exe"].hide_title);

    let (reverted_cfg, _, reverted_back) = apply_mapping_edit(
        Some("Code.exe"),
        "Code.exe",
        "Visual Studio Code",
        "vscode",
        "Editing code",
        false,
        PresenceActivityType::Playing,
        "",
        "",
        &[],
        &hidden_cfg,
        &catalog,
    )
    .expect("unchecking hide_title reverts to built-in default");
    assert!(reverted_back);
    assert!(reverted_cfg.custom_mappings.is_empty());
}

#[test]
fn settings_privacy_validation_and_blacklist_helpers_work_offline() {
    let base = AppConfig::default();
    let mut form = SettingsForm::from_config(&base);

    assert!(form.add_excluded_process("1Password.EXE"));
    assert!(!form.add_excluded_process("1password"));
    assert!(!form.add_excluded_process("   "));
    assert_eq!(form.exclude_processes, vec!["1password"]);
    assert!(form.has_unsaved_changes(&base));

    form.private_status_text = "x".to_string();
    assert!(form.parse_and_validate(&base).is_err());

    form.private_status_text = "x".repeat(129);
    assert!(form.parse_and_validate(&base).is_err());

    form.private_status_text = "đ".repeat(65); // 130 UTF-8 bytes
    assert!(form.parse_and_validate(&base).is_err());

    form.private_status_text = "  ".to_string();
    let saved = form
        .parse_and_validate(&base)
        .expect("blank private status resets to default");
    assert_eq!(saved.private_status_text, DEFAULT_PRIVATE_STATUS_TEXT);
    assert_eq!(saved.exclude_processes, vec!["1password"]);

    form.remove_excluded_process(0);
    assert!(form.exclude_processes.is_empty());
}

#[test]
fn settings_form_tracks_log_to_file_dirty_state_and_persists() {
    let base = AppConfig::default();
    let mut form = SettingsForm::from_config(&base);
    assert!(!form.log_to_file);
    assert!(!form.has_unsaved_changes(&base));

    form.log_to_file = true;
    assert!(form.has_unsaved_changes(&base));
    let parsed = form.parse_and_validate(&base).expect("valid settings");
    assert!(parsed.log_to_file);
}

#[test]
fn settings_idle_timeout_validation_allows_zero_and_enforces_min_60() {
    let base = AppConfig::default();
    let mut form = SettingsForm::from_config(&base);
    assert_eq!(form.idle_timeout_text, "0");

    form.idle_timeout_text = "0".to_string();
    assert_eq!(
        form.parse_and_validate(&base)
            .expect("0 disables idle timeout")
            .idle_timeout_secs,
        0
    );

    form.idle_timeout_text = "30".to_string();
    assert!(form.parse_and_validate(&base).is_err());

    form.idle_timeout_text = "60".to_string();
    assert!(form.has_unsaved_changes(&base));
    assert_eq!(
        form.parse_and_validate(&base)
            .expect("60s minimum must pass")
            .idle_timeout_secs,
        60
    );

    form.idle_timeout_text = (MAX_INTERVAL_SECS + 1).to_string();
    assert!(form.parse_and_validate(&base).is_err());
}

#[test]
fn apply_title_rule_edit_validates_required_fields_and_icon_key() {
    let base = AppConfig::default();

    assert!(
        apply_title_rule_edit(
            None, "   ", "youtube", "YouTube", "youtube", "Watching", false, &base
        )
        .is_err()
    );
    assert!(
        apply_title_rule_edit(
            None,
            "chrome.exe",
            "   ",
            "YouTube",
            "youtube",
            "Watching",
            false,
            &base
        )
        .is_err()
    );
    assert!(
        apply_title_rule_edit(
            None,
            "chrome.exe",
            "youtube",
            "YouTube",
            "../bad",
            "Watching",
            false,
            &base
        )
        .is_err()
    );

    let added = apply_title_rule_edit(
        None,
        "Chrome.exe",
        "YouTube",
        "YouTube",
        "youtube",
        "Watching video",
        true,
        &base,
    )
    .expect("valid title rule should succeed");
    assert_eq!(
        added.title_rules,
        vec![TitleRule {
            process: "chrome".to_string(),
            title_contains: "YouTube".to_string(),
            name: "YouTube".to_string(),
            icon: "youtube".to_string(),
            detail: "Watching video".to_string(),
            hide_title: true,
            ..TitleRule::default()
        }]
    );

    let updated = apply_title_rule_edit(
        Some(0),
        "*",
        "GitHub",
        "GitHub",
        "github",
        "Reviewing PR",
        false,
        &added,
    )
    .expect("editing existing title rule should succeed");
    assert_eq!(updated.title_rules.len(), 1);
    assert_eq!(updated.title_rules[0].process, "*");
    assert_eq!(updated.title_rules[0].title_contains, "GitHub");

    // Editing an existing TitleRule preserves its rich presence fields.
    let mut rich_cfg = updated.clone();
    rich_cfg.title_rules[0].activity_type = PresenceActivityType::Watching;
    rich_cfg.title_rules[0].small_image = "zen".to_string();
    rich_cfg.title_rules[0].small_text = "Focus".to_string();
    rich_cfg.title_rules[0].buttons = vec![PresenceButton {
        label: "Repo".to_string(),
        url: "https://github.com/ViolaPeracia/ZenRPC".to_string(),
    }];
    let preserved = apply_title_rule_edit(
        Some(0),
        "*",
        "GitHub",
        "GitHub",
        "github",
        "Reviewing PRs",
        false,
        &rich_cfg,
    )
    .expect("editing rich title rule should preserve extra fields");
    assert_eq!(
        preserved.title_rules[0].activity_type,
        PresenceActivityType::Watching
    );
    assert_eq!(preserved.title_rules[0].small_image, "zen");
    assert_eq!(preserved.title_rules[0].small_text, "Focus");
    assert_eq!(preserved.title_rules[0].buttons.len(), 1);

    let removed = remove_title_rule(0, &preserved);
    assert!(removed.title_rules.is_empty());
}

#[test]
fn apply_mapping_edit_persists_rich_presence_fields_and_rejects_invalid_buttons() {
    let catalog = MappingCatalog::new(&BTreeMap::new());
    let base = AppConfig::default();

    // Rejects non-https button URL cleanly.
    let bad_url = apply_mapping_edit(
        None,
        "vlc.exe",
        "VLC",
        "vlc",
        "Watching movie",
        false,
        PresenceActivityType::Watching,
        "zen",
        "Relaxing",
        &[PresenceButton {
            label: "Stream".to_string(),
            url: "http://example.com".to_string(),
        }],
        &base,
        &catalog,
    );
    assert!(bad_url.is_err());

    // Rejects hostile small_image key cleanly.
    let bad_small = apply_mapping_edit(
        None,
        "vlc.exe",
        "VLC",
        "vlc",
        "Watching movie",
        false,
        PresenceActivityType::Watching,
        "../evil",
        "",
        &[],
        &base,
        &catalog,
    );
    assert!(bad_small.is_err());

    // Accepts valid Watching activity type, small icon, and validated HTTPS button.
    let (rich_cfg, _, reverted) = apply_mapping_edit(
        None,
        "vlc.exe",
        "VLC",
        "vlc",
        "Watching movie",
        false,
        PresenceActivityType::Watching,
        "  zen  ",
        "  Focus  ",
        &[PresenceButton {
            label: "  Docs  ".to_string(),
            url: "  https://github.com/ViolaPeracia/ZenRPC ".to_string(),
        }],
        &base,
        &catalog,
    )
    .expect("valid rich presence fields should succeed");
    assert!(!reverted);
    let saved = &rich_cfg.custom_mappings["vlc.exe"];
    assert_eq!(saved.activity_type, PresenceActivityType::Watching);
    assert_eq!(saved.small_image, "zen");
    assert_eq!(saved.small_text, "Focus");
    assert_eq!(
        saved.buttons,
        vec![PresenceButton {
            label: "Docs".to_string(),
            url: "https://github.com/ViolaPeracia/ZenRPC".to_string(),
        }]
    );
}

#[test]
fn validate_manual_status_trims_and_validates_inputs() {
    assert!(
        validate_manual_status("  ", "  ", "", "", PresenceActivityType::Playing, &[]).is_err(),
        "empty title and detail must fail"
    );
    assert!(
        validate_manual_status(
            "Focus",
            "Deep work",
            "",
            "../bad",
            PresenceActivityType::Playing,
            &[]
        )
        .is_err(),
        "traversal icon key must fail"
    );
    assert!(
        validate_manual_status(
            "Focus",
            "Deep work",
            "",
            "zen",
            PresenceActivityType::Listening,
            &[PresenceButton {
                label: "Open".to_string(),
                url: "javascript:alert(1)".to_string(),
            }]
        )
        .is_err(),
        "non-https button URL must fail"
    );

    let valid = validate_manual_status(
        "  Study Session  ",
        "  Reading Rustonomicon  ",
        "  Chapter 3  ",
        "  books  ",
        PresenceActivityType::Watching,
        &[PresenceButton {
            label: "  Repo  ".to_string(),
            url: " https://github.com/ViolaPeracia/ZenRPC ".to_string(),
        }],
    )
    .expect("valid manual status must succeed");
    assert_eq!(valid.name, "Study Session");
    assert_eq!(valid.detail, "Reading Rustonomicon");
    assert_eq!(valid.state.as_deref(), Some("Chapter 3"));
    assert_eq!(valid.icon_key.as_deref(), Some("books"));
    assert_eq!(valid.activity_type, PresenceActivityType::Watching);
    assert_eq!(valid.buttons.len(), 1);
}

#[test]
fn save_config_safely_refuses_to_overwrite_corrupt_json() {
    let dir = tempdir().expect("tempdir");
    let cfg_path = dir.path().join("config.json");
    let corrupt_content = "{ invalid json";
    fs::write(&cfg_path, corrupt_content).expect("write corrupt config");

    let err = save_config_safely(&AppConfig::default(), &cfg_path)
        .expect_err("must refuse to overwrite corrupt config.json");
    assert!(err.contains("invalid JSON"), "unexpected error: {err}");
    assert_eq!(
        fs::read_to_string(&cfg_path).expect("read config after failed save"),
        corrupt_content,
        "corrupt config.json must remain untouched"
    );
}

#[test]
fn theme_fonts_and_window_icon_initialize_offline() {
    let ctx = egui::Context::default();
    theme::install_fonts(&ctx);
    theme::apply_theme(&ctx);

    let icon = theme::app_window_icon();
    assert_eq!(icon.width, 32);
    assert_eq!(icon.height, 32);
    assert_eq!(icon.rgba.len(), 32 * 32 * 4);
}

#[test]
fn theme_fonts_layout_vietnamese_cjk_and_symbols_offline() {
    let ctx = egui::Context::default();
    theme::install_fonts(&ctx);
    theme::apply_theme(&ctx);

    let sample = "Zalo - Hưng | Snowpoint Lounge - 思い出の森 | 방구석 ♪ ★ 【Test】";
    let mut regular_rect = egui::Rect::NOTHING;
    let mut semibold_rect = egui::Rect::NOTHING;
    #[cfg(windows)]
    let mut missing_regular = Vec::new();
    #[cfg(windows)]
    let mut missing_semibold = Vec::new();

    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        regular_rect = ui.label(sample).rect;
        semibold_rect = ui
            .label(egui::RichText::new(sample).font(theme::semibold_font(15.0)))
            .rect;

        #[cfg(windows)]
        {
            let check_chars = [
                'ư', '思', 'い', '出', 'の', '森', '방', '구', '석', '♪', '★', '【', '】',
            ];
            ui.fonts_mut(|fonts| {
                let regular_id = theme::regular_font(13.0);
                let semibold_id = theme::semibold_font(15.0);
                for ch in check_chars {
                    if !fonts.has_glyph(&regular_id, ch) {
                        missing_regular.push(ch);
                    }
                    if !fonts.has_glyph(&semibold_id, ch) {
                        missing_semibold.push(ch);
                    }
                }
            });
        }
    });
    output.textures_delta.clear();

    assert!(regular_rect.width() > 0.0 && regular_rect.height() > 0.0);
    assert!(semibold_rect.width() > 0.0 && semibold_rect.height() > 0.0);
    #[cfg(windows)]
    {
        assert!(
            missing_regular.is_empty(),
            "missing glyphs in regular font chain: {missing_regular:?}"
        );
        assert!(
            missing_semibold.is_empty(),
            "missing glyphs in semibold font chain: {missing_semibold:?}"
        );
    }
}

#[derive(Default)]
struct MockAutostartBackend {
    current: Option<String>,
    desired: Option<String>,
    apply_calls: usize,
    restore_calls: Vec<Option<String>>,
    fail_apply: Option<String>,
    fail_restore: Option<String>,
}

impl AutostartBackend for MockAutostartBackend {
    fn read_command(&self) -> Option<String> {
        self.current.clone()
    }

    fn desired_command(&self, _custom_config: Option<&Path>) -> Option<String> {
        self.desired.clone()
    }

    fn apply(&mut self, enabled: bool, _custom_config: Option<&Path>) -> Result<(), String> {
        self.apply_calls += 1;
        if let Some(err) = &self.fail_apply {
            return Err(err.clone());
        }
        self.current = if enabled { self.desired.clone() } else { None };
        Ok(())
    }

    fn restore(&mut self, previous: Option<&str>) -> Result<(), String> {
        self.restore_calls.push(previous.map(str::to_string));
        if let Some(err) = &self.fail_restore {
            return Err(err.clone());
        }
        self.current = previous.map(str::to_string);
        Ok(())
    }

    fn is_enabled(&self) -> bool {
        self.current.is_some()
    }
}

#[test]
fn settings_save_rolls_back_registry_on_config_error_and_blocks_corrupt_or_unreloaded_startup() {
    let dir = tempdir().expect("tempdir");
    let valid_cfg_path = dir.path().join("config.json");
    fs::write(&valid_cfg_path, "{}").expect("write valid config");

    // 1. Save failure after modifying Registry must roll back to the exact previous Registry value.
    let mut backend = MockAutostartBackend {
        current: Some("\"C:\\Old\\zenrpc.exe\" --minimized".to_string()),
        desired: Some("\"C:\\New\\zenrpc.exe\" --minimized".to_string()),
        ..MockAutostartBackend::default()
    };
    let next_cfg = AppConfig {
        start_on_login: true,
        ..AppConfig::default()
    };
    let outcome = persist_settings_with_autostart(
        next_cfg.clone(),
        &valid_cfg_path,
        None,
        false,
        &mut backend,
        |_, _| Err("Access is denied".to_string()),
    );
    assert!(outcome.saved_config.is_none());
    assert!(outcome.is_error);
    assert_eq!(backend.apply_calls, 1);
    assert_eq!(
        backend.restore_calls,
        vec![Some("\"C:\\Old\\zenrpc.exe\" --minimized".to_string())]
    );
    assert_eq!(
        backend.current.as_deref(),
        Some("\"C:\\Old\\zenrpc.exe\" --minimized")
    );

    // 1b. If Registry rollback itself fails, surface a visible warning.
    let mut failing_rollback = MockAutostartBackend {
        current: None,
        desired: Some("\"C:\\New\\zenrpc.exe\" --minimized".to_string()),
        fail_restore: Some("Registry locked".to_string()),
        ..MockAutostartBackend::default()
    };
    let rb_outcome = persist_settings_with_autostart(
        next_cfg.clone(),
        &valid_cfg_path,
        None,
        false,
        &mut failing_rollback,
        |_, _| Err("Disk full".to_string()),
    );
    assert!(rb_outcome.is_error);
    assert!(
        rb_outcome.message.contains("Registry locked"),
        "expected rollback warning, got: {}",
        rb_outcome.message
    );

    // 2. Corrupt config.json on disk must fail BEFORE touching Registry.
    let corrupt_path = dir.path().join("corrupt.json");
    fs::write(&corrupt_path, "{ broken").expect("write corrupt config");
    let mut untouched_corrupt = MockAutostartBackend {
        desired: Some("\"C:\\New\\zenrpc.exe\" --minimized".to_string()),
        ..MockAutostartBackend::default()
    };
    let corrupt_outcome = persist_settings_with_autostart(
        next_cfg.clone(),
        &corrupt_path,
        None,
        false,
        &mut untouched_corrupt,
        save_config_safely,
    );
    assert!(corrupt_outcome.is_error);
    assert_eq!(
        untouched_corrupt.apply_calls, 0,
        "corrupt config must not touch Registry"
    );

    // 3. startup_config_blocked=true (repaired on disk but not yet reloaded) must block save
    //    and never overwrite repaired file or touch Registry.
    let mut untouched_blocked = MockAutostartBackend {
        desired: Some("\"C:\\New\\zenrpc.exe\" --minimized".to_string()),
        ..MockAutostartBackend::default()
    };
    let blocked_outcome = persist_settings_with_autostart(
        next_cfg.clone(),
        &valid_cfg_path,
        None,
        true,
        &mut untouched_blocked,
        save_config_safely,
    );
    assert!(blocked_outcome.is_error);
    assert!(blocked_outcome.message.contains("Reload config"));
    assert_eq!(untouched_blocked.apply_calls, 0);

    // 4. If desired_command() is None (e.g. current_exe() error), enabling start_on_login must
    //    still invoke apply() and report failure instead of silently succeeding.
    let mut broken_exe = MockAutostartBackend {
        current: None,
        desired: None,
        fail_apply: Some("could not resolve executable path".to_string()),
        ..MockAutostartBackend::default()
    };
    let exe_outcome = persist_settings_with_autostart(
        next_cfg,
        &valid_cfg_path,
        None,
        false,
        &mut broken_exe,
        |_, _| Ok(()),
    );
    assert_eq!(broken_exe.apply_calls, 1);
    assert!(exe_outcome.is_error);
    assert!(!exe_outcome.effective_autostart);
    assert!(exe_outcome.message.contains("autostart failed"));
}

#[test]
fn export_embedded_art_assets_writes_all_valid_pngs() {
    let dir = tempdir().expect("tempdir");
    let export_dir = dir.path().join("discord_art_assets");
    let count = export_embedded_art_assets(&export_dir).expect("export embedded assets");
    assert_eq!(count, EMBEDDED_ICON_KEYS.len());

    for key in ["youtube", "github", "vscode", "firefox", "calculator"] {
        let png = export_dir.join(format!("{key}.png"));
        assert!(png.is_file(), "missing exported {key}.png");
        let bytes = fs::read(&png).expect("read exported png");
        assert!(bytes.starts_with(&PNG_MAGIC));
    }

    // Re-exporting when files already match should succeed and return the same total count.
    let second_count =
        export_embedded_art_assets(&export_dir).expect("re-export unchanged embedded assets");
    assert_eq!(second_count, EMBEDDED_ICON_KEYS.len());
}

#[test]
fn use_builtin_title_rules_persists_and_is_preserved_by_settings_form() {
    let dir = tempdir().expect("tempdir");
    let cfg_path = dir.path().join("config.json");

    let mut cfg = AppConfig::default();
    assert!(cfg.use_builtin_title_rules);
    let catalog = MappingCatalog::with_title_rules_and_builtins(
        &cfg.custom_mappings,
        &cfg.title_rules,
        cfg.use_builtin_title_rules,
    );
    let builtin_count = catalog.builtin_title_rules().len();
    assert!(builtin_count > 0);
    assert_eq!(active_title_rules_count(&cfg, &catalog), builtin_count);

    cfg = toggle_builtin_title_rules(false, &cfg);
    assert!(!cfg.use_builtin_title_rules);
    assert_eq!(active_title_rules_count(&cfg, &catalog), 0);

    cfg = apply_title_rule_edit(
        None,
        "chrome.exe",
        "Docs",
        "Docs",
        "googledocs",
        "Reading docs",
        false,
        &cfg,
    )
    .expect("valid custom rule");
    assert_eq!(active_title_rules_count(&cfg, &catalog), 1);

    save_config_safely(&cfg, &cfg_path).expect("save config with use_builtin_title_rules=false");
    let reloaded = zenrpc::config::load_config(&cfg_path).expect("reload saved config");
    assert!(!reloaded.use_builtin_title_rules);
    assert_eq!(reloaded.title_rules.len(), 1);

    // Editing unrelated Settings fields must preserve use_builtin_title_rules=false (and true).
    let mut form = SettingsForm::from_config(&reloaded);
    form.update_interval_text = "30".to_string();
    let from_settings = form
        .parse_and_validate(&reloaded)
        .expect("settings validation must preserve use_builtin_title_rules");
    assert!(!from_settings.use_builtin_title_rules);
    assert_eq!(from_settings.title_rules.len(), 1);

    let re_enabled = toggle_builtin_title_rules(true, &from_settings);
    assert!(re_enabled.use_builtin_title_rules);
    assert_eq!(
        active_title_rules_count(&re_enabled, &catalog),
        builtin_count + 1
    );
}
