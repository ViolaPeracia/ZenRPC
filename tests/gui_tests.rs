use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use image::{ImageBuffer, Rgba};
use tempfile::tempdir;

use zenrpc::config::{AppConfig, AppMapping, MAX_INTERVAL_SECS, PLACEHOLDER_CLIENT_ID};
use zenrpc::gui::dashboard::{elapsed_secs_from_start, format_elapsed_duration};
use zenrpc::gui::icons::{
    EMBEDDED_ICON_KEYS, IconSource, MAX_CUSTOM_ICON_BYTES, PNG_MAGIC, embedded_icon_bytes,
    import_custom_icon_png, monogram_initials, resolve_icon_source, validate_png_dimensions,
};
use zenrpc::gui::mappings::{
    MappingFilter, apply_mapping_edit, build_mapping_rows, derive_icon_key_from_process,
    filter_mapping_rows, paginate_slice,
};
use zenrpc::gui::save_config_safely;
use zenrpc::gui::settings::SettingsForm;
use zenrpc::gui::theme;
use zenrpc::mappings::MappingCatalog;

fn create_valid_test_png(path: &Path) {
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(16, 16, Rgba([0x58, 0x65, 0xF2, 0xFF]));
    img.save_with_format(path, image::ImageFormat::Png)
        .expect("should encode valid 16x16 PNG fixture");
}

#[test]
fn embedded_icons_cover_all_59_art_assets() {
    assert_eq!(
        EMBEDDED_ICON_KEYS.len(),
        59,
        "expected exactly 59 embedded built-in icons"
    );

    let assets_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("art_assets");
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
        },
    );
    user_mappings.insert(
        "custom_tool.exe".to_string(),
        AppMapping {
            name: "Custom Tool".to_string(),
            icon: "custom_tool".to_string(),
            detail: "Building widgets".to_string(),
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
        &custom_cfg,
        &catalog,
    )
    .expect("renaming custom override should succeed");
    assert!(!renamed_cfg.custom_mappings.contains_key("Code.exe"));
    assert!(renamed_cfg.custom_mappings.contains_key("CodeInsiders.exe"));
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
