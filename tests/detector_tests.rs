use zenrpc::detector::{
    ActiveWindow, WindowDetector, WindowsShellKind, classify_windows_shell,
    compute_idle_secs_from_ticks, decode_utf16_lossy, default_detector, extract_executable_name,
    is_ignored_windows_shell, normalize_window_title,
};

#[test]
fn decode_utf16_lossy_handles_ascii_and_stops_at_first_nul() {
    let raw: Vec<u16> = "Code.exe\0ignored_garbage".encode_utf16().collect();
    assert_eq!(decode_utf16_lossy(&raw), "Code.exe");
}

#[test]
fn decode_utf16_lossy_handles_empty_and_nul_only_buffers() {
    assert_eq!(decode_utf16_lossy(&[]), "");
    assert_eq!(decode_utf16_lossy(&[0, 0, 0]), "");
}

#[test]
fn decode_utf16_lossy_preserves_vietnamese_cjk_and_emoji() {
    let sample = "ZenRPC — Tiếng Việt 日本語 中文 🦀🚀";
    let encoded: Vec<u16> = sample.encode_utf16().collect();
    assert_eq!(decode_utf16_lossy(&encoded), sample);
}

#[test]
fn decode_utf16_lossy_replaces_unpaired_surrogate_without_panicking() {
    let raw = [b'A' as u16, 0xD800, b'B' as u16, 0];
    assert_eq!(decode_utf16_lossy(&raw), "A\u{FFFD}B");
}

#[test]
fn normalize_window_title_trims_outer_whitespace_only() {
    assert_eq!(
        normalize_window_title("  main.rs - ZenRPC  \t\r\n"),
        "main.rs - ZenRPC"
    );
    assert_eq!(normalize_window_title("   \t\n  "), "");
    assert_eq!(normalize_window_title(""), "");
    assert_eq!(
        normalize_window_title("  Báo cáo — 日本語 🦀  "),
        "Báo cáo — 日本語 🦀"
    );
}

#[test]
fn extract_executable_name_parses_win32_nt_unc_and_posix_paths() {
    assert_eq!(
        extract_executable_name(r"C:\Program Files\Microsoft VS Code\Code.exe"),
        Some("Code.exe".to_string())
    );
    assert_eq!(
        extract_executable_name(r"\\?\C:\Users\Admin\AppData\Local\ZenRPC\zenrpc.exe"),
        Some("zenrpc.exe".to_string())
    );
    assert_eq!(
        extract_executable_name(r"\Device\HarddiskVolume3\Windows\System32\notepad.exe"),
        Some("notepad.exe".to_string())
    );
    assert_eq!(
        extract_executable_name(r"\\fileserver\shared\my tool.exe"),
        Some("my tool.exe".to_string())
    );
    assert_eq!(
        extract_executable_name("/usr/bin/firefox"),
        Some("firefox".to_string())
    );
    assert_eq!(
        extract_executable_name("Discord.exe"),
        Some("Discord.exe".to_string())
    );
    assert_eq!(
        extract_executable_name("C:\\Apps\\app.exe\0trailing_junk"),
        Some("app.exe".to_string())
    );
}

#[test]
fn extract_executable_name_preserves_unicode_basename() {
    assert_eq!(
        extract_executable_name(r"C:\Người dùng\日本語\ứng_dụng.exe"),
        Some("ứng_dụng.exe".to_string())
    );
}

#[test]
fn extract_executable_name_rejects_empty_directories_and_invalid_segments() {
    assert_eq!(extract_executable_name(""), None);
    assert_eq!(extract_executable_name("   \t\n "), None);
    assert_eq!(extract_executable_name("\0\0"), None);
    assert_eq!(extract_executable_name(r"C:\"), None);
    assert_eq!(extract_executable_name(r"C:"), None);
    assert_eq!(extract_executable_name(r"\\?\C:\"), None);
    assert_eq!(extract_executable_name(r"C:\Windows\System32\"), None);
    assert_eq!(extract_executable_name("/usr/bin/"), None);
    assert_eq!(extract_executable_name("."), None);
    assert_eq!(extract_executable_name(".."), None);
    assert_eq!(extract_executable_name(r"C:\Windows\.."), None);
    assert_eq!(extract_executable_name(r"C:\Windows\."), None);
}

#[test]
fn default_detector_is_send_and_smoke_runs_without_panicking() {
    fn assert_send<T: Send>() {}
    assert_send::<Box<dyn WindowDetector>>();
    assert_send::<ActiveWindow>();

    let mut detector = default_detector();
    if let Some(window) = detector.active_window() {
        assert_ne!(window.pid, 0, "detected window must have non-zero PID");
        assert!(
            !window.process_name.is_empty(),
            "detected window must have non-empty process_name"
        );
        assert!(
            !window.process_name.contains('\\') && !window.process_name.contains('/'),
            "process_name must be a bare executable filename, got {:?}",
            window.process_name
        );
        assert_eq!(
            window.title,
            window.title.trim(),
            "window title must be whitespace-trimmed"
        );
    }
}

#[cfg(windows)]
#[test]
fn windows_process_name_for_pid_rejects_zero_and_resolves_current_process() {
    use zenrpc::detector::windows::process_name_for_pid;

    assert_eq!(process_name_for_pid(0), None);

    let current_pid = std::process::id();
    let detected = process_name_for_pid(current_pid)
        .expect("current test process executable should be queryable");
    let expected = std::env::current_exe()
        .expect("current_exe should succeed")
        .file_name()
        .and_then(|n| n.to_str())
        .expect("current_exe should have UTF-8 file name")
        .to_string();

    assert!(
        detected.eq_ignore_ascii_case(&expected),
        "expected process name {expected:?}, got {detected:?}"
    );
}

#[test]
fn idle_tick_calculation_handles_normal_and_u32_wraparound() {
    assert_eq!(compute_idle_secs_from_ticks(120_000, 60_000), 60);
    assert_eq!(compute_idle_secs_from_ticks(60_500, 60_000), 0);

    // Wraparound across u32::MAX (49.7-day uptime):
    // last_input = u32::MAX - 5_000, now_tick_ms = u32::MAX + 5_001 -> elapsed = 10_000ms -> 10s.
    let now_wrapped = u64::from(u32::MAX) + 5_001;
    let last_input = u32::MAX - 5_000;
    assert_eq!(compute_idle_secs_from_ticks(now_wrapped, last_input), 10);
}

#[test]
fn windows_shell_chrome_and_explorer_are_ignored_while_real_apps_pass() {
    for (proc_name, class_name) in [
        ("explorer.exe", "CabinetWClass"),
        ("Explorer.EXE", "XamlExplorerHostIslandWindow"),
        ("explorer.exe", "MultitaskingViewFrame"),
        ("explorer.exe", "Progman"),
        ("explorer.exe", "WorkerW"),
        ("explorer.exe", "Shell_TrayWnd"),
        ("ShellExperienceHost.exe", "Windows.UI.Core.CoreWindow"),
        ("StartMenuExperienceHost.exe", "Windows.UI.Core.CoreWindow"),
        ("SearchHost.exe", "Windows.UI.Core.CoreWindow"),
        ("SearchApp.exe", "Windows.UI.Core.CoreWindow"),
        ("LockApp.exe", "Windows.UI.Core.CoreWindow"),
        ("TextInputHost.exe", "Windows.UI.Core.CoreWindow"),
        ("AnyHost.exe", "Shell_SecondaryTrayWnd"),
        ("AnyHost.exe", "NotifyIconOverflowWindow"),
        ("AnyHost.exe", "TopLevelWindowForOverflowXamlIsland"),
        ("AnyHost.exe", "ForegroundStaging"),
        ("AnyHost.exe", "TaskListThumbnailWnd"),
    ] {
        assert!(
            is_ignored_windows_shell(proc_name, class_name),
            "expected ({proc_name}, {class_name}) to be ignored"
        );
    }

    for (proc_name, class_name) in [
        ("Code.exe", "Chrome_WidgetWin_1"),
        ("firefox.exe", "MozillaWindowClass"),
        ("CalculatorApp.exe", "ApplicationFrameWindow"),
    ] {
        assert!(
            !is_ignored_windows_shell(proc_name, class_name),
            "expected ({proc_name}, {class_name}) to remain tracked"
        );
    }
}

#[test]
fn windows_shell_classification_separates_desktop_and_lock_from_transient_chrome() {
    for (proc_name, class_name) in [
        ("explorer.exe", "Progman"),
        ("explorer.exe", "WorkerW"),
        ("LockApp.exe", "Windows.UI.Core.CoreWindow"),
    ] {
        assert_eq!(
            classify_windows_shell(proc_name, class_name),
            WindowsShellKind::DesktopOrLock,
            "expected ({proc_name}, {class_name}) to classify as DesktopOrLock"
        );
    }

    for (proc_name, class_name) in [
        ("explorer.exe", "XamlExplorerHostIslandWindow"),
        ("explorer.exe", "MultitaskingViewFrame"),
        ("explorer.exe", "CabinetWClass"),
        ("explorer.exe", "Shell_TrayWnd"),
        ("StartMenuExperienceHost.exe", "Windows.UI.Core.CoreWindow"),
        ("SearchHost.exe", "Windows.UI.Core.CoreWindow"),
    ] {
        assert_eq!(
            classify_windows_shell(proc_name, class_name),
            WindowsShellKind::TransientChrome,
            "expected ({proc_name}, {class_name}) to classify as TransientChrome"
        );
    }

    assert_eq!(
        classify_windows_shell("Code.exe", "Chrome_WidgetWin_1"),
        WindowsShellKind::App
    );
}
