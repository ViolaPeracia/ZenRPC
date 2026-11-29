use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use zenrpc::config::{AppConfig, PLACEHOLDER_CLIENT_ID};
use zenrpc::detector::{ActiveWindow, WindowDetector};
use zenrpc::engine::{
    ConnectionStatus, EngineCommand, LOCAL_POLL_INTERVAL_SECS, PresenceEngine, spawn_engine,
    truncate_utf8,
};
use zenrpc::rpc::{
    ActivityPayload, RpcClient, RpcError, friendly_ipc_error, sanitize_discord_field,
};

#[derive(Debug, Default)]
struct MockRpcState {
    connected: bool,
    connect_calls: Vec<String>,
    activities: Vec<ActivityPayload>,
    clear_calls: usize,
    close_calls: usize,
    fail_next_connect: bool,
    fail_next_set_activity: bool,
}

#[derive(Clone, Default)]
struct MockRpc {
    state: Arc<Mutex<MockRpcState>>,
}

impl MockRpc {
    fn new() -> (Self, Arc<Mutex<MockRpcState>>) {
        let state = Arc::new(Mutex::new(MockRpcState::default()));
        (
            Self {
                state: Arc::clone(&state),
            },
            state,
        )
    }
}

impl RpcClient for MockRpc {
    fn connect(&mut self, client_id: &str) -> Result<(), RpcError> {
        let mut s = self.state.lock().expect("mock rpc lock");
        s.connect_calls.push(client_id.to_string());
        if s.fail_next_connect {
            s.fail_next_connect = false;
            s.connected = false;
            return Err(RpcError::Ipc("simulated connect failure".to_string()));
        }
        s.connected = true;
        Ok(())
    }

    fn set_activity(&mut self, payload: &ActivityPayload) -> Result<(), RpcError> {
        let mut s = self.state.lock().expect("mock rpc lock");
        if !s.connected {
            return Err(RpcError::NotConnected);
        }
        if s.fail_next_set_activity {
            s.fail_next_set_activity = false;
            s.connected = false;
            return Err(RpcError::Ipc("simulated broken pipe".to_string()));
        }
        s.activities.push(payload.clone());
        Ok(())
    }

    fn clear_activity(&mut self) -> Result<(), RpcError> {
        let mut s = self.state.lock().expect("mock rpc lock");
        s.clear_calls += 1;
        Ok(())
    }

    fn close(&mut self) {
        let mut s = self.state.lock().expect("mock rpc lock");
        s.close_calls += 1;
        s.connected = false;
    }

    fn is_connected(&self) -> bool {
        self.state.lock().expect("mock rpc lock").connected
    }
}

#[derive(Clone, Default)]
struct MockDetector {
    current: Arc<Mutex<Option<ActiveWindow>>>,
}

impl MockDetector {
    fn new(initial: Option<ActiveWindow>) -> (Self, Arc<Mutex<Option<ActiveWindow>>>) {
        let current = Arc::new(Mutex::new(initial));
        (
            Self {
                current: Arc::clone(&current),
            },
            current,
        )
    }
}

impl WindowDetector for MockDetector {
    fn active_window(&mut self) -> Option<ActiveWindow> {
        self.current.lock().expect("mock detector lock").clone()
    }
}

fn configured_app(client_id: &str) -> AppConfig {
    AppConfig {
        client_id: client_id.to_string(),
        ..AppConfig::default()
    }
}

#[test]
fn truncate_utf8_preserves_multibyte_boundaries_for_vietnamese_cjk_and_emoji() {
    let vietnamese = "Đang lập trình ứng dụng ZenRPC bằng tiếng Việt với dấu đầy đủ — thử nghiệm cắt chuỗi UTF-8 an toàn cho Discord Rich Presence!";
    assert!(vietnamese.len() > 128);
    let cut_vi = truncate_utf8(vietnamese, 128);
    assert!(cut_vi.len() <= 128);
    assert!(vietnamese.starts_with(cut_vi));
    assert!(!cut_vi.is_empty());

    let cjk = "日本語テスト文字列".repeat(10);
    let cut_cjk = truncate_utf8(&cjk, 10);
    assert!(cut_cjk.len() <= 10);
    assert_eq!(cut_cjk, "日本語");

    let emoji = "🦀🚀✨".repeat(20);
    let cut_emoji = truncate_utf8(&emoji, 10);
    assert!(cut_emoji.len() <= 10);
    assert_eq!(cut_emoji, "🦀🚀");
}

#[test]
fn discord_field_sanitization_truncates_and_omits_one_char_state() {
    assert_eq!(sanitize_discord_field("", 128), None);
    assert_eq!(sanitize_discord_field("   ", 128), None);
    assert_eq!(sanitize_discord_field("x", 128), None);
    assert_eq!(sanitize_discord_field("  a  ", 128), None);
    assert_eq!(sanitize_discord_field("ab", 128), Some("ab"));

    let long_viet = "Tiếng Việt ".repeat(20);
    let sanitized = sanitize_discord_field(&long_viet, 128).expect("non-empty");
    assert!(sanitized.len() <= 128);
}

#[test]
fn per_app_timer_preserves_on_title_change_and_resets_on_app_switch() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 1001,
        process_name: "Code.exe".to_string(),
        title: "engine.rs - ZenRPC".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(1_000);
    let snap1 = engine.snapshot();
    assert_eq!(snap1.status, ConnectionStatus::Connected);
    assert_eq!(snap1.app_name.as_deref(), Some("Visual Studio Code"));
    assert_eq!(snap1.window_title.as_deref(), Some("engine.rs - ZenRPC"));
    assert_eq!(snap1.session_start_unix, Some(1_000));

    // Change only window title within same process -> timer must be preserved.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 1001,
        process_name: "Code.exe".to_string(),
        title: "rpc.rs - ZenRPC".to_string(),
    });
    engine.tick_at(1_045);
    let snap2 = engine.snapshot();
    assert_eq!(snap2.window_title.as_deref(), Some("rpc.rs - ZenRPC"));
    assert_eq!(snap2.session_start_unix, Some(1_000));

    // Switch to a different application -> timer must reset to new timestamp.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 2002,
        process_name: "firefox.exe".to_string(),
        title: "Rust Docs".to_string(),
    });
    engine.tick_at(1_100);
    let snap3 = engine.snapshot();
    assert_eq!(snap3.app_name.as_deref(), Some("Firefox"));
    assert_eq!(snap3.session_start_unix, Some(1_100));

    let activities = &rpc_state.lock().expect("lock").activities;
    assert_eq!(activities.len(), 3);
    assert_eq!(activities[0].start_timestamp, 1_000);
    assert_eq!(activities[1].start_timestamp, 1_000);
    assert_eq!(activities[1].state.as_deref(), Some("rpc.rs - ZenRPC"));
    assert_eq!(activities[2].start_timestamp, 1_100);
}

#[test]
fn lock_to_self_guard_locks_previous_non_self_app_when_zenrpc_is_focused() {
    let (rpc, _rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 4242,
        process_name: "Code.exe".to_string(),
        title: "main.rs".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(2_000);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );

    // User clicks into ZenRPC's own dashboard window.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: std::process::id(),
        process_name: "zenrpc.exe".to_string(),
        title: "ZenRPC".to_string(),
    });
    engine.tick_at(2_015);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe"),
        "focusing ZenRPC itself must not overwrite tracked work app"
    );

    // User clicks "Lock app" while ZenRPC is foreground.
    engine.handle_command_at(EngineCommand::ToggleLock, 2_020);
    let locked_snap = engine.snapshot();
    assert!(locked_snap.locked);
    assert_eq!(locked_snap.current_process.as_deref(), Some("Code.exe"));
    assert_eq!(locked_snap.app_name.as_deref(), Some("Visual Studio Code"));
    assert_eq!(locked_snap.session_start_unix, Some(2_000));

    // Switching to another app while locked must keep the locked app.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 9999,
        process_name: "notepad.exe".to_string(),
        title: "notes.txt".to_string(),
    });
    engine.tick_at(2_060);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );
    assert!(engine.snapshot().locked);

    // Unlock resumes tracking foreground app.
    engine.handle_command_at(EngineCommand::ToggleLock, 2_080);
    let unlocked_snap = engine.snapshot();
    assert!(!unlocked_snap.locked);
    assert_eq!(
        unlocked_snap.current_process.as_deref(),
        Some("notepad.exe")
    );
    assert_eq!(unlocked_snap.session_start_unix, Some(2_080));
}

#[test]
fn live_client_id_change_via_apply_config_reconnects_immediately() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 555,
        process_name: "Code.exe".to_string(),
        title: "lib.rs".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(3_000);
    assert_eq!(
        rpc_state.lock().expect("lock").connect_calls,
        vec!["111111111111111111"]
    );

    engine.handle_command_at(
        EngineCommand::ApplyConfig(configured_app("222222222222222222")),
        3_010,
    );

    let s = rpc_state.lock().expect("lock");
    assert_eq!(
        s.connect_calls,
        vec!["111111111111111111", "222222222222222222"]
    );
    assert!(
        s.close_calls >= 1,
        "old RPC client must be closed before reconnect"
    );
    assert!(s.connected);
    drop(s);

    let snap = engine.snapshot();
    assert_eq!(snap.status, ConnectionStatus::Connected);
    assert_eq!(snap.config_version, 1);
}

#[test]
fn unconfigured_and_placeholder_client_id_never_connect_and_report_unconfigured() {
    for raw_id in ["", "   ", PLACEHOLDER_CLIENT_ID] {
        let (rpc, rpc_state) = MockRpc::new();
        let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
            pid: 777,
            process_name: "Code.exe".to_string(),
            title: "app.rs".to_string(),
        }));

        let mut engine = PresenceEngine::new(
            configured_app(raw_id),
            PathBuf::from("config.json"),
            Box::new(detector),
            Box::new(rpc),
            None,
        );

        engine.tick_at(4_000);
        engine.tick_at(4_015);

        let snap = engine.snapshot();
        assert_eq!(
            snap.status,
            ConnectionStatus::Unconfigured,
            "for '{raw_id}'"
        );
        assert!(!snap.connected);
        assert!(
            rpc_state.lock().expect("lock").connect_calls.is_empty(),
            "must never call connect for unconfigured client_id '{raw_id}'"
        );
    }
}

#[test]
fn idle_clears_presence_when_enabled_and_recovers_with_fresh_timer() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 800,
        process_name: "Code.exe".to_string(),
        title: "work.rs".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(5_000);
    assert_eq!(engine.snapshot().session_start_unix, Some(5_000));

    // Become idle (no foreground window).
    *det_slot.lock().expect("lock") = None;
    engine.tick_at(5_020);
    assert_eq!(engine.snapshot().current_process, None);
    assert_eq!(engine.snapshot().session_start_unix, None);
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);

    // Stay idle -> must not spam clear_activity on subsequent ticks.
    engine.tick_at(5_040);
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);

    // App returns -> fresh timer & activity restored.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 800,
        process_name: "Code.exe".to_string(),
        title: "work.rs".to_string(),
    });
    engine.tick_at(5_100);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );
    assert_eq!(engine.snapshot().session_start_unix, Some(5_100));
}

#[test]
fn toggle_rpc_pauses_clears_closes_and_resumes_cleanly() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 900,
        process_name: "Spotify.exe".to_string(),
        title: "Lo-Fi Beats".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(6_000);
    assert_eq!(engine.snapshot().status, ConnectionStatus::Connected);

    // Pause RPC
    engine.handle_command_at(EngineCommand::ToggleRpc, 6_010);
    let paused = engine.snapshot();
    assert_eq!(paused.status, ConnectionStatus::Paused);
    assert!(!paused.rpc_enabled);
    assert!(!paused.connected);
    {
        let s = rpc_state.lock().expect("lock");
        assert_eq!(s.clear_calls, 1);
        assert_eq!(s.close_calls, 1);
    }

    // Resume RPC
    engine.handle_command_at(EngineCommand::ToggleRpc, 6_020);
    let resumed = engine.snapshot();
    assert_eq!(resumed.status, ConnectionStatus::Connected);
    assert!(resumed.rpc_enabled);
    assert!(resumed.connected);
    assert_eq!(rpc_state.lock().expect("lock").connect_calls.len(), 2);
}

#[test]
fn corrupt_reload_config_preserves_active_config_and_sets_last_error() {
    let dir = TempDir::new().expect("temp dir");
    let cfg_path = dir.path().join("config.json");
    fs::write(&cfg_path, "{ invalid json").expect("write corrupt config");

    let (rpc, rpc_state) = MockRpc::new();
    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 901,
        process_name: "Code.exe".to_string(),
        title: "test.rs".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        cfg_path,
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(7_000);
    assert_eq!(engine.snapshot().status, ConnectionStatus::Connected);

    engine.handle_command_at(EngineCommand::ReloadConfig, 7_010);
    let snap = engine.snapshot();
    assert_eq!(snap.reload_seq, 1, "failed reload must advance reload_seq");
    assert!(
        snap.last_reload_error.is_some(),
        "failed reload must populate last_reload_error"
    );
    assert!(
        snap.last_error.is_some(),
        "corrupt ReloadConfig must report error in snapshot.last_error"
    );
    assert_eq!(
        snap.status,
        ConnectionStatus::Connected,
        "corrupt ReloadConfig must preserve active working config and connection"
    );
    assert_eq!(rpc_state.lock().expect("lock").connect_calls.len(), 1);
}

#[test]
fn reconnect_backoff_waits_for_reconnect_delay_then_recovers() {
    let (rpc, rpc_state) = MockRpc::new();
    rpc_state.lock().expect("lock").fail_next_connect = true;

    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 902,
        process_name: "Code.exe".to_string(),
        title: "backoff.rs".to_string(),
    }));

    let mut cfg = configured_app("111111111111111111");
    cfg.reconnect_delay = 10;

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(8_000);
    assert_eq!(engine.snapshot().status, ConnectionStatus::Reconnecting);
    assert_eq!(rpc_state.lock().expect("lock").connect_calls.len(), 1);

    // Before reconnect_delay elapses -> should NOT retry yet.
    engine.tick_at(8_005);
    assert_eq!(rpc_state.lock().expect("lock").connect_calls.len(), 1);

    // Once reconnect_delay elapses -> retries and connects.
    engine.tick_at(8_010);
    assert_eq!(engine.snapshot().status, ConnectionStatus::Connected);
    assert_eq!(rpc_state.lock().expect("lock").connect_calls.len(), 2);
}

#[test]
fn spawn_engine_wakes_immediately_invokes_on_update_and_shutdown_clears_and_closes() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 1234,
        process_name: "Code.exe".to_string(),
        title: "main.rs".to_string(),
    }));

    let updates = Arc::new(AtomicUsize::new(0));
    let updates_cb = Arc::clone(&updates);

    let (handle, join) = spawn_engine(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        Some(Arc::new(move || {
            updates_cb.fetch_add(1, Ordering::SeqCst);
        })),
    );

    // Wait briefly for initial tick on startup.
    let deadline = Instant::now() + Duration::from_secs(2);
    while handle.snapshot().status != ConnectionStatus::Connected && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(handle.snapshot().status, ConnectionStatus::Connected);
    assert!(updates.load(Ordering::SeqCst) >= 1);

    // Shutdown must wake immediately (not wait 15s update_interval) and clear + close RPC.
    let start = Instant::now();
    handle.send(EngineCommand::Shutdown).expect("send shutdown");
    join.join().expect("engine thread joins cleanly");
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "Shutdown must wake engine thread immediately"
    );

    let s = rpc_state.lock().expect("lock");
    assert!(
        s.clear_calls >= 1,
        "Shutdown must call rpc.clear_activity()"
    );
    assert!(s.close_calls >= 1, "Shutdown must call rpc.close()");
    assert!(!s.connected);
}

#[test]
fn valid_reload_config_reconnects_on_new_client_id_and_applies_show_window_title() {
    let dir = TempDir::new().expect("temp dir");
    let cfg_path = dir.path().join("config.json");
    fs::write(
        &cfg_path,
        r#"{
            "client_id": "999999999999999999",
            "show_window_title": false
        }"#,
    )
    .expect("write updated config");

    let (rpc, rpc_state) = MockRpc::new();
    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 333,
        process_name: "Code.exe".to_string(),
        title: "secret-repo".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        cfg_path,
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(9_000);
    engine.handle_command_at(EngineCommand::ReloadConfig, 9_010);

    let s = rpc_state.lock().expect("lock");
    assert_eq!(
        s.connect_calls,
        vec!["111111111111111111", "999999999999999999"]
    );
    let last_activity = s.activities.last().expect("activity after reload");
    assert_eq!(
        last_activity.state, None,
        "show_window_title=false must omit state in ActivityPayload"
    );
    drop(s);
    assert_eq!(
        engine.snapshot().window_title,
        None,
        "show_window_title=false must also omit window_title in EngineSnapshot preview"
    );
}

#[test]
fn broken_pipe_on_set_activity_transitions_to_reconnecting_and_recovers() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 444,
        process_name: "Code.exe".to_string(),
        title: "file1.rs".to_string(),
    }));

    let mut cfg = configured_app("111111111111111111");
    cfg.reconnect_delay = 5;

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(10_000);
    assert_eq!(engine.snapshot().status, ConnectionStatus::Connected);

    // Simulate broken pipe on next update.
    rpc_state.lock().expect("lock").fail_next_set_activity = true;
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 444,
        process_name: "Code.exe".to_string(),
        title: "file2.rs".to_string(),
    });
    engine.tick_at(10_015);
    assert_eq!(engine.snapshot().status, ConnectionStatus::Reconnecting);
    assert!(!engine.snapshot().connected);

    // After reconnect_delay -> reconnects and pushes activity again.
    engine.tick_at(10_020);
    assert_eq!(engine.snapshot().status, ConnectionStatus::Connected);
    assert!(engine.snapshot().connected);
    assert_eq!(rpc_state.lock().expect("lock").connect_calls.len(), 2);
}

#[test]
fn lock_skipped_when_only_zenrpc_itself_has_been_focused() {
    let (rpc, _rpc_state) = MockRpc::new();
    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: std::process::id(),
        process_name: "zenrpc.exe".to_string(),
        title: "ZenRPC".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(11_000);
    engine.handle_command_at(EngineCommand::ToggleLock, 11_005);
    assert!(
        !engine.snapshot().locked,
        "must never lock onto zenrpc.exe when no non-self app has been tracked"
    );
}

#[test]
fn focusing_zenrpc_while_idle_does_not_revive_previous_app() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 4242,
        process_name: "Code.exe".to_string(),
        title: "engine.rs".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    // Track VS Code initially.
    engine.tick_at(12_000);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );
    assert_eq!(rpc_state.lock().expect("lock").activities.len(), 1);

    // Go idle -> clears Discord activity and current_app.
    *det_slot.lock().expect("lock") = None;
    engine.tick_at(12_020);
    assert_eq!(engine.snapshot().current_process, None);
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);

    // Open ZenRPC dashboard while still idle -> must remain idle and NOT revive Code.exe.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: std::process::id(),
        process_name: "zenrpc.exe".to_string(),
        title: "ZenRPC".to_string(),
    });
    engine.tick_at(12_600);
    assert_eq!(
        engine.snapshot().current_process,
        None,
        "focusing ZenRPC while idle must not resurrect a previously cleared app"
    );
    assert_eq!(
        rpc_state.lock().expect("lock").activities.len(),
        1,
        "no stale set_activity call should be sent when opening ZenRPC while idle"
    );
}

#[test]
fn reconnect_backoff_clamps_extreme_delay_and_backward_clock_jump() {
    let (rpc, rpc_state) = MockRpc::new();
    rpc_state.lock().expect("lock").fail_next_connect = true;

    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 5150,
        process_name: "Code.exe".to_string(),
        title: "clock.rs".to_string(),
    }));

    let mut cfg = configured_app("111111111111111111");
    // Extreme delay must be clamped by normalized() and never overflow or spam.
    cfg.reconnect_delay = u64::MAX;

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(20_000);
    assert_eq!(engine.snapshot().status, ConnectionStatus::Reconnecting);
    assert_eq!(rpc_state.lock().expect("lock").connect_calls.len(), 1);

    // Immediate next second must NOT spam reconnect (would fail if overflow wrapped negative).
    engine.tick_at(20_001);
    assert_eq!(rpc_state.lock().expect("lock").connect_calls.len(), 1);

    // Backward NTP clock jump test with a fresh engine and 10s reconnect_delay.
    let (rpc2, rpc_state2) = MockRpc::new();
    rpc_state2.lock().expect("lock").fail_next_connect = true;
    let (detector2, _det_slot2) = MockDetector::new(Some(ActiveWindow {
        pid: 5151,
        process_name: "Code.exe".to_string(),
        title: "clock.rs".to_string(),
    }));
    let mut normal_cfg = configured_app("111111111111111111");
    normal_cfg.reconnect_delay = 10;
    let mut engine2 = PresenceEngine::new(
        normal_cfg,
        PathBuf::from("config.json"),
        Box::new(detector2),
        Box::new(rpc2),
        None,
    );

    // Initial connect fails at t=50_000 -> schedules retry at t=50_010.
    engine2.tick_at(50_000);
    assert_eq!(engine2.snapshot().status, ConnectionStatus::Reconnecting);
    assert_eq!(rpc_state2.lock().expect("lock").connect_calls.len(), 1);

    // Wall clock jumps backward from 50_000 to 40_000 -> next_reconnect_unix must clamp to 40_010.
    engine2.tick_at(40_000);
    assert_eq!(rpc_state2.lock().expect("lock").connect_calls.len(), 1);

    // 10s later (t=40_010) -> retries and connects instead of stalling until t=50_010.
    engine2.tick_at(40_010);
    assert_eq!(engine2.snapshot().status, ConnectionStatus::Connected);
    assert_eq!(rpc_state2.lock().expect("lock").connect_calls.len(), 2);
}

#[test]
fn fast_local_polling_updates_snapshot_immediately_while_respecting_discord_rate_limit() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 7001,
        process_name: "Code.exe".to_string(),
        title: "engine.rs".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    // Local poll delay must stay fast (2s) even though update_interval is 15s.
    assert_eq!(
        engine.next_poll_delay(60_000),
        Duration::from_secs(LOCAL_POLL_INTERVAL_SECS)
    );

    engine.tick_at(60_000);
    assert_eq!(rpc_state.lock().expect("lock").activities.len(), 1);

    // Switch app 2 seconds later -> snapshot and start_unix update immediately,
    // while outbound Discord set_activity waits for the 15s rate limit.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 7002,
        process_name: "firefox.exe".to_string(),
        title: "Docs".to_string(),
    });
    engine.tick_at(60_002);
    let snap = engine.snapshot();
    assert_eq!(snap.app_name.as_deref(), Some("Firefox"));
    assert_eq!(snap.session_start_unix, Some(60_002));
    assert_eq!(
        rpc_state.lock().expect("lock").activities.len(),
        1,
        "Discord set_activity must stay rate-limited to update_interval"
    );

    // Once update_interval (15s) has elapsed -> pushes Firefox with accurate 60_002 timestamp.
    engine.tick_at(60_015);
    let s = rpc_state.lock().expect("lock");
    assert_eq!(s.activities.len(), 2);
    assert_eq!(s.activities[1].start_timestamp, 60_002);
    assert_eq!(s.activities[1].large_text.as_deref(), Some("Firefox"));
}

#[test]
fn friendly_ipc_error_translates_raw_socket_errors() {
    let not_running = friendly_ipc_error("failed to connect to IPC socket");
    assert!(
        not_running.contains("Discord desktop app is not running"),
        "unexpected message: {not_running}"
    );
    let broken = friendly_ipc_error("The pipe is being closed. (os error 232)");
    assert!(
        broken.contains("Lost connection to Discord"),
        "unexpected message: {broken}"
    );
}
