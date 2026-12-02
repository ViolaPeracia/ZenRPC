use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use zenrpc::config::{
    AppConfig, AppMapping, ConfigError, DEFAULT_PRIVATE_STATUS_TEXT, DEFAULT_RECONNECT_DELAY_SECS,
    DEFAULT_UPDATE_INTERVAL_SECS, MAX_INTERVAL_SECS, MIN_IDLE_TIMEOUT_SECS,
    MIN_RECONNECT_DELAY_SECS, MIN_UPDATE_INTERVAL_SECS, PLACEHOLDER_CLIENT_ID,
    PresenceActivityType, PresenceButton, icons_dir_for_config, is_valid_discord_client_id,
    is_valid_https_button_url, load_config, logs_dir_for_config, normalize_process_list,
    resolve_config_path, save_config_atomic,
};
use zenrpc::logging::RotatingFileWriter;

#[test]
fn resolve_config_path_prefers_cli_override_over_portable_and_os_dir() {
    let dir = TempDir::new().expect("temp dir");
    let portable = dir.path().join("config.json");
    fs::write(&portable, "{}").expect("write portable config");

    let cli_path = dir.path().join("custom.json");
    let resolved = resolve_config_path(Some(&cli_path), dir.path());
    assert_eq!(resolved, cli_path);
}

#[test]
fn resolve_config_path_uses_portable_when_config_exists_next_to_exe() {
    let dir = TempDir::new().expect("temp dir");
    let portable = dir.path().join("config.json");
    fs::write(&portable, "{}").expect("write portable config");

    let resolved = resolve_config_path(None, dir.path());
    assert_eq!(resolved, portable);
}

#[test]
fn resolve_config_path_falls_back_to_os_config_dir_when_not_portable() {
    let dir = TempDir::new().expect("temp dir");
    let resolved = resolve_config_path(None, dir.path());

    assert_ne!(
        resolved,
        dir.path().join("config.json"),
        "non-portable mode should resolve to standard OS config directory"
    );
    assert_eq!(
        resolved.file_name().and_then(|n| n.to_str()),
        Some("config.json")
    );
    let expected = directories::ProjectDirs::from("", "", "ZenRPC")
        .map(|d| d.config_dir().join("config.json"))
        .expect("ProjectDirs should resolve on desktop OS");
    assert_eq!(resolved, expected);
}

#[test]
fn icons_dir_for_config_is_sibling_icons_folder() {
    let cfg_path = Path::new("C:/ZenRPC/config.json");
    assert_eq!(
        icons_dir_for_config(cfg_path),
        PathBuf::from("C:/ZenRPC/icons")
    );

    let relative_cfg = Path::new("config.json");
    assert_eq!(icons_dir_for_config(relative_cfg), PathBuf::from("icons"));
}

#[test]
fn load_config_creates_minimal_default_file_with_empty_custom_mappings_when_missing() {
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("nested").join("config.json");
    assert!(!path.exists());

    let cfg = load_config(&path).expect("load_config should create missing config");
    assert!(path.is_file(), "config.json should be created on disk");
    assert_eq!(cfg.client_id, "");
    assert_eq!(cfg.update_interval, DEFAULT_UPDATE_INTERVAL_SECS);
    assert_eq!(cfg.reconnect_delay, DEFAULT_RECONNECT_DELAY_SECS);
    assert!(cfg.show_window_title);
    assert!(cfg.clear_on_idle);
    assert!(cfg.minimize_to_tray);
    assert!(!cfg.start_on_login);
    assert!(cfg.custom_mappings.is_empty());

    let raw = fs::read_to_string(&path).expect("read written config");
    let value: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    assert_eq!(
        value["custom_mappings"],
        serde_json::json!({}),
        "must never dump built-in defaults into user config.json"
    );
}

#[test]
fn load_config_accepts_numeric_string_and_null_client_id() {
    let dir = TempDir::new().expect("temp dir");

    let numeric_path = dir.path().join("numeric.json");
    fs::write(&numeric_path, r#"{ "client_id": 123456789012345678 }"#).expect("write");
    let cfg_num = load_config(&numeric_path).expect("numeric client_id");
    assert_eq!(cfg_num.client_id, "123456789012345678");
    assert!(cfg_num.has_usable_client_id());

    let string_path = dir.path().join("string.json");
    fs::write(&string_path, r#"{ "client_id": "  987654321098765432  " }"#).expect("write");
    let cfg_str = load_config(&string_path).expect("string client_id");
    assert_eq!(cfg_str.client_id, "987654321098765432");
    assert!(cfg_str.has_usable_client_id());

    let null_path = dir.path().join("null.json");
    fs::write(&null_path, r#"{ "client_id": null }"#).expect("write");
    let cfg_null = load_config(&null_path).expect("null client_id");
    assert_eq!(cfg_null.client_id, "");
    assert!(!cfg_null.has_usable_client_id());

    let placeholder_path = dir.path().join("placeholder.json");
    fs::write(
        &placeholder_path,
        format!(r#"{{ "client_id": "{PLACEHOLDER_CLIENT_ID}" }}"#),
    )
    .expect("write");
    let cfg_ph = load_config(&placeholder_path).expect("placeholder client_id");
    assert!(!cfg_ph.has_usable_client_id());

    // Strict Discord Snowflake ID validation (17-20 ASCII digits).
    assert!(is_valid_discord_client_id("12345678901234567"));
    assert!(is_valid_discord_client_id("12345678901234567890"));
    for bad in [
        "",
        "   ",
        "my_discord_username",
        "12345",
        "1234567890123456",
        "123456789012345678901",
        "12345678901234567a",
        PLACEHOLDER_CLIENT_ID,
    ] {
        assert!(
            !is_valid_discord_client_id(bad),
            "expected '{bad}' to be rejected as invalid Discord Client ID"
        );
    }
}

#[test]
fn load_config_clamps_update_interval_and_reconnect_delay() {
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("clamped.json");
    fs::write(
        &path,
        r#"{ "client_id": "12345", "update_interval": 3, "reconnect_delay": 1 }"#,
    )
    .expect("write");

    let cfg = load_config(&path).expect("load clamped config");
    assert_eq!(cfg.update_interval, MIN_UPDATE_INTERVAL_SECS);
    assert_eq!(cfg.reconnect_delay, MIN_RECONNECT_DELAY_SECS);

    let huge_path = dir.path().join("huge.json");
    fs::write(
        &huge_path,
        r#"{ "client_id": "12345", "update_interval": 18446744073709551615, "reconnect_delay": 9223372036854775807 }"#,
    )
    .expect("write huge intervals");

    let huge_cfg = load_config(&huge_path).expect("load huge interval config");
    assert_eq!(huge_cfg.update_interval, MAX_INTERVAL_SECS);
    assert_eq!(huge_cfg.reconnect_delay, MAX_INTERVAL_SECS);
}

#[test]
fn load_config_returns_parse_error_and_preserves_corrupt_file() {
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("corrupt.json");
    let corrupt_contents = "{ \"client_id\": \"123\", broken json";
    fs::write(&path, corrupt_contents).expect("write corrupt config");

    let err = load_config(&path).expect_err("corrupt JSON must return Err");
    assert!(
        matches!(err, ConfigError::Parse { .. }),
        "expected ConfigError::Parse, got {err:?}"
    );

    let after = fs::read_to_string(&path).expect("corrupt file should remain intact");
    assert_eq!(
        after, corrupt_contents,
        "corrupt config.json must never be overwritten"
    );
}

#[test]
fn save_config_atomic_replaces_existing_file_and_leaves_no_temp_files() {
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("config.json");

    let initial = AppConfig {
        client_id: "111111111111111111".to_string(),
        update_interval: 20,
        reconnect_delay: 10,
        ..AppConfig::default()
    };
    save_config_atomic(&initial, &path).expect("initial save");

    let mut custom = BTreeMap::new();
    custom.insert(
        "mytool.exe".to_string(),
        AppMapping {
            name: "My Tool".to_string(),
            icon: "mytool".to_string(),
            detail: "Building".to_string(),
            ..AppMapping::default()
        },
    );
    let updated = AppConfig {
        client_id: "  222222222222222222  ".to_string(),
        update_interval: 5,
        reconnect_delay: 2,
        show_window_title: false,
        clear_on_idle: false,
        minimize_to_tray: false,
        start_on_login: true,
        custom_mappings: custom,
        ..AppConfig::default()
    };
    save_config_atomic(&updated, &path).expect("atomic overwrite");

    let reloaded = load_config(&path).expect("reload updated config");
    assert_eq!(reloaded.client_id, "222222222222222222");
    assert_eq!(reloaded.update_interval, MIN_UPDATE_INTERVAL_SECS);
    assert_eq!(reloaded.reconnect_delay, MIN_RECONNECT_DELAY_SECS);
    assert!(!reloaded.show_window_title);
    assert!(!reloaded.clear_on_idle);
    assert!(!reloaded.minimize_to_tray);
    assert!(reloaded.start_on_login);
    assert_eq!(reloaded.custom_mappings.len(), 1);
    assert_eq!(reloaded.custom_mappings["mytool.exe"].name, "My Tool");

    let entries: Vec<_> = fs::read_dir(dir.path())
        .expect("read dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(
        entries.len(),
        1,
        "atomic save must not leave temporary files behind: {entries:?}"
    );
}

#[test]
fn privacy_fields_default_on_v1_config_and_omit_false_hide_title() {
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("v1_config.json");
    fs::write(
        &path,
        r#"{
            "client_id": "123456789012345678",
            "custom_mappings": {
                "mytool.exe": { "name": "My Tool", "icon": "mytool", "detail": "Building" }
            }
        }"#,
    )
    .expect("write v1 config");

    let loaded = load_config(&path).expect("load v1 config");
    assert_eq!(loaded.private_status_text, DEFAULT_PRIVATE_STATUS_TEXT);
    assert!(loaded.exclude_processes.is_empty());
    assert!(!loaded.custom_mappings["mytool.exe"].hide_title);

    save_config_atomic(&loaded, &path).expect("resave config");
    let raw = fs::read_to_string(&path).expect("read saved config");
    assert!(
        !raw.contains("hide_title"),
        "hide_title=false must be omitted from serialized JSON: {raw}"
    );
}

#[test]
fn exclude_processes_and_private_status_text_normalize_safely() {
    let cfg = AppConfig {
        private_status_text: "  a ".to_string(),
        exclude_processes: vec![
            "1Password.EXE".to_string(),
            "  1password ".to_string(),
            "   ".to_string(),
            "KeePassXC.exe".to_string(),
        ],
        ..AppConfig::default()
    }
    .normalized();

    assert_eq!(cfg.private_status_text, DEFAULT_PRIVATE_STATUS_TEXT);
    assert_eq!(cfg.exclude_processes, vec!["1password", "keepassxc"]);
    assert!(cfg.is_process_excluded("1Password.exe"));
    assert!(cfg.is_process_excluded("keepassxc"));
    assert!(!cfg.is_process_excluded("Code.exe"));
    assert!(!cfg.is_process_excluded("   "));

    assert_eq!(
        normalize_process_list(&[
            "  FOO.EXE ".to_string(),
            "foo".to_string(),
            ".exe".to_string(),
            "Bar".to_string(),
        ]),
        vec!["foo", "bar"]
    );

    // Empty and > 128 UTF-8 byte multibyte strings normalize cleanly on UTF-8 char boundaries.
    let blank_cfg = AppConfig {
        private_status_text: "   ".to_string(),
        ..AppConfig::default()
    }
    .normalized();
    assert_eq!(blank_cfg.private_status_text, DEFAULT_PRIVATE_STATUS_TEXT);

    let long_vi_cfg = AppConfig {
        private_status_text: "đ".repeat(65), // 130 UTF-8 bytes
        ..AppConfig::default()
    }
    .normalized();
    assert!(long_vi_cfg.private_status_text.len() <= 128);
    assert_eq!(long_vi_cfg.private_status_text, "đ".repeat(64));
}

#[test]
fn rotating_file_writer_rotates_on_byte_limit_and_caps_backup_count() {
    let dir = TempDir::new().expect("temp dir");
    let mut writer =
        RotatingFileWriter::open(dir.path(), "zenrpc.log", 32, 2).expect("open rotating writer");

    for i in 0..6 {
        writeln!(writer, "entry-{i:02}-payload-bytes").expect("write log line");
    }
    writer.flush().expect("flush");

    assert!(dir.path().join("zenrpc.log").is_file());
    assert!(dir.path().join("zenrpc.log.1").is_file());
    assert!(dir.path().join("zenrpc.log.2").is_file());
    assert!(!dir.path().join("zenrpc.log.3").exists());
}

#[test]
fn log_to_file_defaults_false_and_logs_dir_is_sibling_to_config() {
    let cfg = AppConfig::default();
    assert!(!cfg.log_to_file);
    assert_eq!(
        logs_dir_for_config(Path::new("C:/ZenRPC/config.json")),
        PathBuf::from("C:/ZenRPC/logs")
    );
}

#[test]
fn idle_timeout_secs_keeps_zero_and_clamps_nonzero_bounds() {
    let disabled = AppConfig {
        idle_timeout_secs: 0,
        ..AppConfig::default()
    }
    .normalized();
    assert_eq!(disabled.idle_timeout_secs, 0);

    let too_small = AppConfig {
        idle_timeout_secs: 15,
        ..AppConfig::default()
    }
    .normalized();
    assert_eq!(too_small.idle_timeout_secs, MIN_IDLE_TIMEOUT_SECS);

    let too_large = AppConfig {
        idle_timeout_secs: MAX_INTERVAL_SECS + 100,
        ..AppConfig::default()
    }
    .normalized();
    assert_eq!(too_large.idle_timeout_secs, MAX_INTERVAL_SECS);
}

#[test]
fn button_url_validation_accepts_https_and_rejects_unsafe_schemes() {
    assert!(is_valid_https_button_url(
        "https://github.com/ViolaPeracia/ZenRPC"
    ));

    for bad in [
        "",
        "http://example.com",
        "javascript:alert(1)",
        "https://",
        "https://exa mple.com",
        "https://example.com/\nfoo",
    ] {
        assert!(
            !is_valid_https_button_url(bad),
            "expected '{bad}' to be rejected"
        );
    }

    let over_512 = format!("https://example.com/{}", "a".repeat(500));
    assert!(over_512.len() > 512);
    assert!(!is_valid_https_button_url(&over_512));

    // Default activity_type and empty buttons/small_image are omitted from serialized JSON.
    let mut cfg = AppConfig::default();
    cfg.custom_mappings.insert(
        "vlc.exe".to_string(),
        AppMapping {
            name: "VLC".to_string(),
            icon: "vlc".to_string(),
            detail: "Watching".to_string(),
            activity_type: PresenceActivityType::default(),
            small_image: String::new(),
            small_text: String::new(),
            buttons: vec![PresenceButton {
                label: "Repo".to_string(),
                url: "https://github.com/ViolaPeracia/ZenRPC".to_string(),
            }],
            ..AppMapping::default()
        },
    );
    let json = serde_json::to_string(&cfg).expect("serialize");
    assert!(!json.contains("activity_type"));
    assert!(!json.contains("small_image"));
    assert!(json.contains("buttons"));
}

#[test]
fn use_builtin_title_rules_defaults_true_on_legacy_config_and_persists_false() {
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("legacy_config.json");
    fs::write(
        &path,
        r#"{
            "client_id": "123456789012345678",
            "title_rules": [
                {
                    "process": " Browser ",
                    "title_contains": " Custom Web ",
                    "name": "Custom Web",
                    "icon": "chrome",
                    "detail": "Browsing"
                },
                {
                    "process": " * ",
                    "title_contains": "Global",
                    "name": "Global",
                    "icon": "chrome",
                    "detail": "Working"
                }
            ]
        }"#,
    )
    .expect("write legacy config");

    let loaded = load_config(&path).expect("load legacy config");
    assert!(
        loaded.use_builtin_title_rules,
        "legacy configs without use_builtin_title_rules must default to true"
    );
    assert_eq!(loaded.title_rules.len(), 2);
    assert_eq!(loaded.title_rules[0].process, "browser");
    assert_eq!(loaded.title_rules[0].title_contains, "Custom Web");
    assert_eq!(loaded.title_rules[1].process, "*");

    let mut disabled = loaded;
    disabled.use_builtin_title_rules = false;
    save_config_atomic(&disabled, &path).expect("save disabled config");

    let reloaded = load_config(&path).expect("reload disabled config");
    assert!(
        !reloaded.use_builtin_title_rules,
        "use_builtin_title_rules=false must persist across save/load"
    );
}
