use std::path::{Path, PathBuf};

use zenrpc::engine::{ConnectionStatus, EngineSnapshot};
use zenrpc::platform::{
    LaunchMode, format_autostart_command, mutex_name_for_config, parse_cli_from,
    restore_and_focus_window,
};
use zenrpc::tray::{
    generate_tray_icon_rgba, lock_toggle_label, private_toggle_label, rpc_toggle_label,
    tray_tooltip_for_snapshot,
};

#[test]
fn cli_defaults_to_gui_mode_with_no_config_override() {
    let args = parse_cli_from(["zenrpc"]).expect("empty args should parse");
    assert_eq!(args.mode(), LaunchMode::Gui);
    assert_eq!(args.config, None);
}

#[test]
fn cli_parses_each_launch_mode_and_config_path() {
    let gui = parse_cli_from(["zenrpc", "--gui"]).expect("--gui should parse");
    assert_eq!(gui.mode(), LaunchMode::Gui);

    let minimized = parse_cli_from(["zenrpc", "--minimized", "--config", r"C:\Zen\cfg.json"])
        .expect("--minimized with --config should parse");
    assert_eq!(minimized.mode(), LaunchMode::Minimized);
    assert_eq!(minimized.config, Some(PathBuf::from(r"C:\Zen\cfg.json")));

    let tray = parse_cli_from(["zenrpc", "--tray"]).expect("--tray should parse");
    assert_eq!(tray.mode(), LaunchMode::Tray);

    let headless = parse_cli_from(["zenrpc", "--headless", "--config", "portable.json"])
        .expect("--headless with --config should parse");
    assert_eq!(headless.mode(), LaunchMode::Headless);
    assert_eq!(headless.config, Some(PathBuf::from("portable.json")));
}

#[test]
fn cli_rejects_mutually_exclusive_launch_modes() {
    assert!(parse_cli_from(["zenrpc", "--gui", "--tray"]).is_err());
    assert!(parse_cli_from(["zenrpc", "--minimized", "--headless"]).is_err());
    assert!(parse_cli_from(["zenrpc", "--tray", "--headless"]).is_err());
    assert!(parse_cli_from(["zenrpc", "--gui", "--minimized"]).is_err());
}

#[test]
fn format_autostart_command_quotes_paths_with_spaces_and_strips_verbatim_prefix() {
    let spaced = Path::new(r"C:\Program Files\ZenRPC\zenrpc.exe");
    assert_eq!(
        format_autostart_command(spaced, None),
        "\"C:\\Program Files\\ZenRPC\\zenrpc.exe\" --minimized"
    );

    let verbatim = Path::new(r"\\?\C:\Users\Admin\ZenRPC\zenrpc.exe");
    assert_eq!(
        format_autostart_command(verbatim, None),
        "\"C:\\Users\\Admin\\ZenRPC\\zenrpc.exe\" --minimized"
    );

    let custom_cfg = Path::new(r"\\?\D:\My Configs\work profile.json");
    assert_eq!(
        format_autostart_command(spaced, Some(custom_cfg)),
        "\"C:\\Program Files\\ZenRPC\\zenrpc.exe\" --minimized --config \"D:\\My Configs\\work profile.json\""
    );

    // Relative --config paths must be resolved to an absolute path for Windows login autostart.
    let relative_cfg = Path::new("portable.json");
    let rel_cmd = format_autostart_command(spaced, Some(relative_cfg));
    let expected_suffix = "portable.json\"";
    assert!(rel_cmd.ends_with(expected_suffix), "cmd={rel_cmd}");
    let extracted_cfg = rel_cmd
        .split("--config \"")
        .nth(1)
        .and_then(|s| s.strip_suffix('"'))
        .expect("autostart command should include quoted --config path");
    assert!(
        Path::new(extracted_cfg).is_absolute(),
        "autostart --config path must be absolute, got '{extracted_cfg}'"
    );
}

#[test]
fn mutex_name_for_config_scopes_by_config_path() {
    let tmp = tempfile::tempdir().expect("tempdir should succeed");
    let cfg_a = tmp.path().join("alpha.json");
    let cfg_b = tmp.path().join("beta.json");

    let name_a1 = mutex_name_for_config(&cfg_a);
    let name_a2 = mutex_name_for_config(&cfg_a);
    let name_b = mutex_name_for_config(&cfg_b);

    assert_eq!(name_a1, name_a2);
    assert_ne!(name_a1, name_b);
    assert!(name_a1.starts_with("Local\\ZenRPC_Mutex_"));

    #[cfg(windows)]
    {
        let upper = PathBuf::from(cfg_a.to_string_lossy().to_uppercase());
        assert_eq!(
            mutex_name_for_config(&cfg_a),
            mutex_name_for_config(&upper),
            "Windows mutex scoping must be case-insensitive"
        );
    }

    // Relative non-existent filename must hash identically to cwd.join(filename).
    let rel_name = Path::new("nonexistent_zenrpc_mutex_probe.json");
    let abs_from_cwd = std::env::current_dir()
        .expect("cwd should resolve")
        .join(rel_name);
    assert_eq!(
        mutex_name_for_config(rel_name),
        mutex_name_for_config(&abs_from_cwd),
        "relative non-existent config path must resolve via cwd consistently"
    );
}

#[test]
fn restore_and_focus_window_ignores_null_hwnd() {
    restore_and_focus_window(0);
}

#[cfg(windows)]
#[test]
fn single_instance_guard_enforces_exclusivity_per_config_and_signals_wake() {
    use std::sync::Arc;
    use std::time::Duration;
    use zenrpc::platform::{SingleInstanceGuard, SingleInstanceStatus};
    use zenrpc::tray::UiCommand;

    let tmp = tempfile::tempdir().expect("tempdir should succeed");
    let cfg_a = tmp.path().join("instance_a.json");
    let cfg_b = tmp.path().join("instance_b.json");

    let (wake_tx, wake_rx) = crossbeam_channel::unbounded();
    let (cb_tx, cb_rx) = crossbeam_channel::unbounded();

    let guard_a = match SingleInstanceGuard::acquire(
        &cfg_a,
        Some(wake_tx),
        Some(Arc::new(move || {
            let _ = cb_tx.send(());
        })),
    )
    .expect("first acquire for cfg_a should succeed")
    {
        SingleInstanceStatus::Acquired(guard) => guard,
        SingleInstanceStatus::AlreadyRunning { .. } => {
            panic!("first acquire for fresh temp path must not report AlreadyRunning")
        }
    };

    // Different config path (simulating tray/headless with no GUI wake listener) must run concurrently.
    let guard_b = match SingleInstanceGuard::acquire(&cfg_b, None, None)
        .expect("acquire for distinct cfg_b should succeed")
    {
        SingleInstanceStatus::Acquired(guard) => guard,
        SingleInstanceStatus::AlreadyRunning { .. } => {
            panic!("distinct config path must not conflict with cfg_a")
        }
    };

    // Second acquire for GUI cfg_a must report AlreadyRunning { signaled_gui: true } and wake it.
    let second_a = SingleInstanceGuard::acquire(&cfg_a, None, None)
        .expect("second acquire should not return an OS error");
    assert!(matches!(
        second_a,
        SingleInstanceStatus::AlreadyRunning { signaled_gui: true }
    ));

    let cmd = wake_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("primary instance should receive ShowWindow wake command");
    assert_eq!(cmd, UiCommand::ShowWindow);
    cb_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("on_wake callback must fire when secondary instance wakes GUI");

    // Second acquire for tray/headless cfg_b must report AlreadyRunning { signaled_gui: false }.
    let second_b = SingleInstanceGuard::acquire(&cfg_b, None, None)
        .expect("second acquire for tray/headless config should not fail");
    assert!(matches!(
        second_b,
        SingleInstanceStatus::AlreadyRunning {
            signaled_gui: false
        }
    ));

    drop(guard_b);
    drop(guard_a);

    // After dropping guard_a, re-acquiring cfg_a should succeed cleanly.
    let reacquired = SingleInstanceGuard::acquire(&cfg_a, None, None)
        .expect("re-acquire after drop should succeed");
    assert!(matches!(reacquired, SingleInstanceStatus::Acquired(_)));
}

#[test]
fn generate_tray_icon_rgba_renders_blurple_active_and_red_locked_circles() {
    let pixel = |rgba: &[u8], width: u32, x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * width + x) * 4) as usize;
        [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
    };

    let (active_rgba, aw, ah) = generate_tray_icon_rgba(false);
    assert_eq!((aw, ah), (64, 64));
    assert_eq!(active_rgba.len(), (64 * 64 * 4) as usize);
    assert_eq!(pixel(&active_rgba, aw, 0, 0), [0, 0, 0, 0]);
    assert_eq!(pixel(&active_rgba, aw, 32, 32), [255, 255, 255, 255]);
    assert_eq!(pixel(&active_rgba, aw, 32, 14), [88, 101, 242, 255]);

    let (locked_rgba, lw, lh) = generate_tray_icon_rgba(true);
    assert_eq!((lw, lh), (64, 64));
    assert_eq!(locked_rgba.len(), (64 * 64 * 4) as usize);
    assert_eq!(pixel(&locked_rgba, lw, 0, 0), [0, 0, 0, 0]);
    assert_eq!(pixel(&locked_rgba, lw, 32, 32), [255, 255, 255, 255]);
    assert_eq!(pixel(&locked_rgba, lw, 32, 14), [218, 55, 60, 255]);
}

#[test]
fn tray_tooltip_and_menu_labels_reflect_snapshot_state() {
    let active = EngineSnapshot {
        status: ConnectionStatus::Connected,
        rpc_enabled: true,
        locked: false,
        ..EngineSnapshot::default()
    };
    assert_eq!(tray_tooltip_for_snapshot(&active), "ZenRPC");
    assert_eq!(rpc_toggle_label(&active), "Pause RPC");
    assert_eq!(lock_toggle_label(&active), "Lock app");

    let locked = EngineSnapshot {
        status: ConnectionStatus::Connected,
        rpc_enabled: true,
        locked: true,
        app_name: Some("Visual Studio Code".to_string()),
        ..EngineSnapshot::default()
    };
    assert_eq!(tray_tooltip_for_snapshot(&locked), "ZenRPC [Locked]");
    assert_eq!(lock_toggle_label(&locked), "Unlock (Visual Studio Code)");

    let paused = EngineSnapshot {
        status: ConnectionStatus::Paused,
        rpc_enabled: false,
        locked: false,
        ..EngineSnapshot::default()
    };
    assert_eq!(tray_tooltip_for_snapshot(&paused), "ZenRPC (Paused)");
    assert_eq!(rpc_toggle_label(&paused), "Resume RPC");

    let private = EngineSnapshot {
        status: ConnectionStatus::Connected,
        rpc_enabled: true,
        locked: true,
        private_mode: true,
        manual_mode: true,
        app_name: Some("Private Mode".to_string()),
        ..EngineSnapshot::default()
    };
    assert_eq!(tray_tooltip_for_snapshot(&private), "ZenRPC [Private]");
    assert_eq!(private_toggle_label(&private), "Disable Private Mode");
    assert_eq!(lock_toggle_label(&private), "Unlock");
    assert_eq!(private_toggle_label(&active), "Enable Private Mode");

    let custom = EngineSnapshot {
        status: ConnectionStatus::Connected,
        rpc_enabled: true,
        manual_mode: true,
        private_mode: false,
        app_name: Some("Focus Session".to_string()),
        ..EngineSnapshot::default()
    };
    assert_eq!(tray_tooltip_for_snapshot(&custom), "ZenRPC [Custom]");
}
