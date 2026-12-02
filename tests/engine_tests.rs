use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use zenrpc::config::{
    AppConfig, AppMapping, DEFAULT_PRIVATE_STATUS_TEXT, PLACEHOLDER_CLIENT_ID,
    PresenceActivityType, PresenceButton, TitleRule,
};
use zenrpc::detector::{ActiveWindow, ForegroundWindow, WindowDetector};
use zenrpc::engine::{
    ConnectionStatus, EngineCommand, LOCAL_POLL_INTERVAL_SECS, ManualStatus, PresenceEngine,
    spawn_engine, truncate_utf8,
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

type SharedWindowSlot = Arc<Mutex<Option<ActiveWindow>>>;
type SharedIdleSlot = Arc<Mutex<Option<u64>>>;

#[derive(Clone, Default)]
struct MockDetector {
    current: SharedWindowSlot,
    calls: Arc<AtomicUsize>,
    idle_secs: SharedIdleSlot,
}

impl MockDetector {
    fn new(initial: Option<ActiveWindow>) -> (Self, SharedWindowSlot) {
        let (det, current, _calls) = Self::new_with_counter(initial);
        (det, current)
    }

    fn new_with_counter(
        initial: Option<ActiveWindow>,
    ) -> (Self, SharedWindowSlot, Arc<AtomicUsize>) {
        let current = Arc::new(Mutex::new(initial));
        let calls = Arc::new(AtomicUsize::new(0));
        let idle_secs = Arc::new(Mutex::new(None));
        (
            Self {
                current: Arc::clone(&current),
                calls: Arc::clone(&calls),
                idle_secs,
            },
            current,
            calls,
        )
    }

    fn new_with_idle(
        initial: Option<ActiveWindow>,
        initial_idle: Option<u64>,
    ) -> (Self, SharedWindowSlot, SharedIdleSlot) {
        let current = Arc::new(Mutex::new(initial));
        let calls = Arc::new(AtomicUsize::new(0));
        let idle_secs = Arc::new(Mutex::new(initial_idle));
        (
            Self {
                current: Arc::clone(&current),
                calls,
                idle_secs: Arc::clone(&idle_secs),
            },
            current,
            idle_secs,
        )
    }
}

impl WindowDetector for MockDetector {
    fn active_window(&mut self) -> Option<ActiveWindow> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.current.lock().expect("mock detector lock").clone()
    }

    fn idle_secs(&mut self) -> Option<u64> {
        *self.idle_secs.lock().expect("mock idle lock")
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

#[test]
fn blacklisted_process_clears_presence_even_with_clear_on_idle_false_and_blocks_lock_fallback() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 1001,
        process_name: "Code.exe".to_string(),
        title: "engine.rs".to_string(),
    }));

    let mut cfg = configured_app("111111111111111111");
    cfg.clear_on_idle = false;
    cfg.exclude_processes = vec!["1Password.EXE".to_string()];

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(70_000);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );
    assert_eq!(rpc_state.lock().expect("lock").activities.len(), 1);

    // Switch to blacklisted process -> clears Discord activity even though clear_on_idle is false.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 1002,
        process_name: "1Password.exe".to_string(),
        title: "Vault - Personal".to_string(),
    });
    engine.tick_at(70_020);
    assert_eq!(engine.snapshot().current_process, None);
    assert_eq!(engine.snapshot().app_name, None);
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);

    // Focusing ZenRPC itself afterwards must stay cleared (must not revive Code.exe or 1Password).
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: std::process::id(),
        process_name: "zenrpc.exe".to_string(),
        title: "ZenRPC".to_string(),
    });
    engine.tick_at(70_040);
    assert_eq!(engine.snapshot().current_process, None);
    assert_eq!(rpc_state.lock().expect("lock").activities.len(), 1);

    // Trigger ToggleLock while focusing 1Password.exe -> must never lock onto 1Password.exe;
    // falls back to prior safe last_non_self (Code.exe).
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 1002,
        process_name: "1Password.exe".to_string(),
        title: "Vault - Personal".to_string(),
    });
    engine.handle_command_at(EngineCommand::ToggleLock, 70_060);
    assert!(engine.snapshot().locked);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );

    // Unlock while still on 1Password.exe -> clears again.
    engine.handle_command_at(EngineCommand::ToggleLock, 70_080);
    assert!(!engine.snapshot().locked);
    assert_eq!(engine.snapshot().current_process, None);

    // Switch back to Code.exe -> resumes broadcasting normally.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 1001,
        process_name: "Code.exe".to_string(),
        title: "engine.rs".to_string(),
    });
    engine.tick_at(70_100);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );
    assert_eq!(engine.snapshot().session_start_unix, Some(70_100));

    // Fresh engine starting directly on a blacklisted app: ToggleLock must NOT lock onto it.
    let (rpc2, _rpc_state2) = MockRpc::new();
    let (detector2, _det_slot2) = MockDetector::new(Some(ActiveWindow {
        pid: 2002,
        process_name: "1Password.exe".to_string(),
        title: "Vault".to_string(),
    }));
    let mut cfg2 = configured_app("111111111111111111");
    cfg2.exclude_processes = vec!["1password".to_string()];
    let mut engine2 = PresenceEngine::new(
        cfg2,
        PathBuf::from("config.json"),
        Box::new(detector2),
        Box::new(rpc2),
        None,
    );
    engine2.tick_at(71_000);
    engine2.handle_command_at(EngineCommand::ToggleLock, 71_005);
    assert!(!engine2.snapshot().locked);
    assert_eq!(engine2.snapshot().current_process, None);
}

#[test]
fn apply_config_disengages_locked_and_active_when_newly_blacklisted() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 3001,
        process_name: "Code.exe".to_string(),
        title: "secret.rs".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(72_000);
    engine.handle_command_at(EngineCommand::ToggleLock, 72_005);
    assert!(engine.snapshot().locked);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );

    // Apply config blacklisting "code" -> must disengage lock, clear current_app, and clear RPC immediately.
    let mut next_cfg = configured_app("111111111111111111");
    next_cfg.exclude_processes = vec!["code".to_string()];
    engine.handle_command_at(EngineCommand::ApplyConfig(next_cfg), 72_010);

    let snap = engine.snapshot();
    assert!(!snap.locked, "newly blacklisted locked app must unlock");
    assert_eq!(snap.current_process, None);
    assert_eq!(snap.app_name, None);
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);

    // Focusing ZenRPC afterwards and pressing ToggleLock must not revive the cleared last_non_self.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: std::process::id(),
        process_name: "zenrpc.exe".to_string(),
        title: "ZenRPC".to_string(),
    });
    engine.handle_command_at(EngineCommand::ToggleLock, 72_015);
    assert!(!engine.snapshot().locked);
}

#[test]
fn per_app_hide_title_suppresses_state_and_preview_only_for_that_app() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 4001,
        process_name: "chrome.exe".to_string(),
        title: "My Bank Portal - Account Balance".to_string(),
    }));

    let mut custom = BTreeMap::new();
    custom.insert(
        "chrome.exe".to_string(),
        AppMapping {
            name: "Google Chrome".to_string(),
            icon: "chrome".to_string(),
            detail: "Browsing".to_string(),
            hide_title: true,
            ..AppMapping::default()
        },
    );
    let mut cfg = configured_app("111111111111111111");
    cfg.show_window_title = true;
    cfg.custom_mappings = custom;

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(73_000);
    let snap = engine.snapshot();
    assert_eq!(snap.app_name.as_deref(), Some("Google Chrome"));
    assert_eq!(snap.detail.as_deref(), Some("Browsing"));
    assert_eq!(snap.icon_key.as_deref(), Some("chrome"));
    assert_eq!(snap.window_title, None);

    {
        let s = rpc_state.lock().expect("lock");
        let payload = s.activities.last().expect("chrome payload");
        assert_eq!(payload.details, "Browsing");
        assert_eq!(payload.state, None);
        assert_eq!(payload.large_image.as_deref(), Some("chrome"));
        assert_eq!(payload.large_text.as_deref(), Some("Google Chrome"));
    }

    // Switching to another app without hide_title still shows its window title normally.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 4002,
        process_name: "Code.exe".to_string(),
        title: "engine.rs - ZenRPC".to_string(),
    });
    engine.tick_at(73_020);
    assert_eq!(
        engine.snapshot().window_title.as_deref(),
        Some("engine.rs - ZenRPC")
    );
    assert_eq!(
        rpc_state
            .lock()
            .expect("lock")
            .activities
            .last()
            .and_then(|a| a.state.as_deref()),
        Some("engine.rs - ZenRPC")
    );
}

#[test]
fn private_mode_masks_presence_and_resets_safely_on_dashboard_vs_tray_exit() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot, det_calls) = MockDetector::new_with_counter(Some(ActiveWindow {
        pid: 5001,
        process_name: "Code.exe".to_string(),
        title: "secret-project".to_string(),
    }));

    let mut engine = PresenceEngine::new(
        configured_app("111111111111111111"),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(74_000);
    assert_eq!(rpc_state.lock().expect("lock").activities.len(), 1);
    let calls_before_private = det_calls.load(Ordering::SeqCst);

    // Turn Private Mode ON.
    engine.handle_command_at(EngineCommand::TogglePrivateMode, 74_005);
    let snap = engine.snapshot();
    assert!(snap.private_mode);
    assert!(!snap.locked);
    assert!(snap.connected);
    assert_eq!(snap.app_name.as_deref(), Some("Private Mode"));
    assert_eq!(snap.detail.as_deref(), Some(DEFAULT_PRIVATE_STATUS_TEXT));
    assert_eq!(snap.current_process, None);
    assert_eq!(snap.window_title, None);
    assert_eq!(snap.icon_key, None);
    assert!(!snap.is_custom_mapping);
    assert_eq!(snap.session_start_unix, Some(74_005));

    {
        let s = rpc_state.lock().expect("lock");
        assert!(s.connected);
        let payload = s.activities.last().expect("private payload");
        assert_eq!(payload.details, DEFAULT_PRIVATE_STATUS_TEXT);
        assert_eq!(payload.state, None);
        assert_eq!(payload.large_image, None);
        assert_eq!(payload.large_text, None);
        assert_eq!(payload.start_timestamp, 74_005);
    }

    // Focusing another app (even a blacklisted one) during Private Mode must NOT poll detector.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 5002,
        process_name: "1Password.exe".to_string(),
        title: "Passwords".to_string(),
    });
    engine.tick_at(74_025);
    assert_eq!(
        det_calls.load(Ordering::SeqCst),
        calls_before_private,
        "detector.active_window() must be skipped while Private Mode is active"
    );
    assert_eq!(engine.snapshot().app_name.as_deref(), Some("Private Mode"));

    // ToggleLock during Private Mode must be a no-op.
    engine.handle_command_at(EngineCommand::ToggleLock, 74_030);
    assert!(!engine.snapshot().locked);
    assert_eq!(det_calls.load(Ordering::SeqCst), calls_before_private);

    // Exit Private Mode from ZenRPC Dashboard (self_pid): must stay idle and clear activity,
    // never leaking pre-private Code.exe.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: std::process::id(),
        process_name: "zenrpc.exe".to_string(),
        title: "ZenRPC".to_string(),
    });
    engine.handle_command_at(EngineCommand::TogglePrivateMode, 74_040);
    let exited_dash = engine.snapshot();
    assert!(!exited_dash.private_mode);
    assert_eq!(exited_dash.current_process, None);
    assert_eq!(exited_dash.app_name, None);
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);

    // Turn Private Mode ON then OFF from System Tray while VLC is focused -> detects VLC immediately
    // with a fresh start_timestamp.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 5003,
        process_name: "vlc.exe".to_string(),
        title: "Lecture.mp4".to_string(),
    });
    engine.handle_command_at(EngineCommand::TogglePrivateMode, 74_050);
    assert!(engine.snapshot().private_mode);
    engine.handle_command_at(EngineCommand::TogglePrivateMode, 74_060);
    let exited_tray = engine.snapshot();
    assert!(!exited_tray.private_mode);
    assert_eq!(exited_tray.current_process.as_deref(), Some("vlc.exe"));
    assert_eq!(exited_tray.session_start_unix, Some(74_060));
    assert_eq!(
        rpc_state
            .lock()
            .expect("lock")
            .activities
            .last()
            .map(|a| a.start_timestamp),
        Some(74_060)
    );
}

#[test]
fn private_mode_preserves_existing_lock_across_enter_and_exit() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 6001,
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

    engine.tick_at(75_000);
    engine.handle_command_at(EngineCommand::ToggleLock, 75_005);
    assert!(engine.snapshot().locked);

    // Enter Private Mode while locked -> Private Mode overrides Discord payload, locked remains true.
    engine.handle_command_at(EngineCommand::TogglePrivateMode, 75_010);
    let in_private = engine.snapshot();
    assert!(in_private.private_mode);
    assert!(in_private.locked);
    assert_eq!(in_private.app_name.as_deref(), Some("Private Mode"));
    assert_eq!(
        rpc_state
            .lock()
            .expect("lock")
            .activities
            .last()
            .map(|a| a.details.as_str()),
        Some(DEFAULT_PRIVATE_STATUS_TEXT)
    );

    // ToggleLock while in Private Mode must NOT unlock.
    engine.handle_command_at(EngineCommand::ToggleLock, 75_015);
    assert!(engine.snapshot().locked);

    // Switch foreground window to Notepad, then exit Private Mode -> resumes locked Code.exe.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 6002,
        process_name: "notepad.exe".to_string(),
        title: "scratch.txt".to_string(),
    });
    engine.handle_command_at(EngineCommand::TogglePrivateMode, 75_020);
    let resumed = engine.snapshot();
    assert!(!resumed.private_mode);
    assert!(resumed.locked);
    assert_eq!(resumed.current_process.as_deref(), Some("Code.exe"));
    assert_eq!(resumed.session_start_unix, Some(75_000));
    assert_eq!(
        rpc_state
            .lock()
            .expect("lock")
            .activities
            .last()
            .and_then(|a| a.large_text.as_deref()),
        Some("Visual Studio Code")
    );
}

#[test]
fn private_mode_toggled_while_paused_applies_on_resume() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 7001,
        process_name: "Code.exe".to_string(),
        title: "paused.rs".to_string(),
    }));

    let mut cfg = configured_app("111111111111111111");
    cfg.private_status_text = "In a meeting".to_string();

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    // Pause before connecting.
    engine.handle_command_at(EngineCommand::ToggleRpc, 76_000);
    assert_eq!(engine.snapshot().status, ConnectionStatus::Paused);
    assert!(rpc_state.lock().expect("lock").connect_calls.is_empty());

    // Toggle Private Mode ON while paused -> stays Paused and does NOT connect.
    engine.handle_command_at(EngineCommand::TogglePrivateMode, 76_010);
    let paused_private = engine.snapshot();
    assert_eq!(paused_private.status, ConnectionStatus::Paused);
    assert!(!paused_private.rpc_enabled);
    assert!(paused_private.private_mode);
    assert!(rpc_state.lock().expect("lock").connect_calls.is_empty());

    // Resume RPC -> connects and broadcasts the configured private status text immediately.
    engine.handle_command_at(EngineCommand::ToggleRpc, 76_020);
    let resumed = engine.snapshot();
    assert_eq!(resumed.status, ConnectionStatus::Connected);
    assert!(resumed.rpc_enabled);
    assert!(resumed.private_mode);
    assert_eq!(resumed.detail.as_deref(), Some("In a meeting"));
    let s = rpc_state.lock().expect("lock");
    assert_eq!(s.connect_calls.len(), 1);
    let payload = s.activities.last().expect("private payload on resume");
    assert_eq!(payload.details, "In a meeting");
    assert_eq!(payload.state, None);
    assert_eq!(payload.large_image, None);
}

#[test]
fn title_rule_transition_inside_same_browser_resets_session_timer_while_unmatched_tabs_keep_timer()
{
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 8001,
        process_name: "chrome.exe".to_string(),
        title: "YouTube - Song".to_string(),
    }));

    let mut cfg = configured_app("111111111111111111");
    cfg.title_rules = vec![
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
            process: "chrome.exe".to_string(),
            title_contains: "github".to_string(),
            name: "GitHub".to_string(),
            icon: "github".to_string(),
            detail: "Reviewing code".to_string(),
            hide_title: false,
            ..TitleRule::default()
        },
    ];

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    // 1. First title rule matches YouTube at t = 1000.
    engine.tick_at(1_000);
    let snap1 = engine.snapshot();
    assert_eq!(snap1.app_name.as_deref(), Some("YouTube"));
    assert_eq!(snap1.detail.as_deref(), Some("Watching video"));
    assert_eq!(snap1.session_start_unix, Some(1_000));
    {
        let s = rpc_state.lock().expect("lock");
        let last = s.activities.last().expect("youtube activity");
        assert_eq!(last.details, "Watching video");
        assert_eq!(last.start_timestamp, 1_000);
    }

    // 2. Switching to a second title rule (GitHub) inside Chrome resets start_timestamp to 1020.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 8001,
        process_name: "chrome.exe".to_string(),
        title: "GitHub - ZenRPC".to_string(),
    });
    engine.tick_at(1_020);
    let snap2 = engine.snapshot();
    assert_eq!(snap2.app_name.as_deref(), Some("GitHub"));
    assert_eq!(snap2.detail.as_deref(), Some("Reviewing code"));
    assert_eq!(snap2.session_start_unix, Some(1_020));
    {
        let s = rpc_state.lock().expect("lock");
        let last = s.activities.last().expect("github activity");
        assert_eq!(last.details, "Reviewing code");
        assert_eq!(last.start_timestamp, 1_020);
    }

    // 3. Switching to an unmatched Chrome tab resets start_timestamp to 1040.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 8001,
        process_name: "chrome.exe".to_string(),
        title: "Docs Page 1".to_string(),
    });
    engine.tick_at(1_040);
    let snap3 = engine.snapshot();
    assert_eq!(snap3.app_name.as_deref(), Some("Google Chrome"));
    assert_eq!(snap3.session_start_unix, Some(1_040));

    // 4. Switching to another unmatched Chrome tab keeps continuous start_timestamp == 1040.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 8001,
        process_name: "chrome.exe".to_string(),
        title: "Docs Page 2".to_string(),
    });
    engine.tick_at(1_060);
    let snap4 = engine.snapshot();
    assert_eq!(snap4.app_name.as_deref(), Some("Google Chrome"));
    assert_eq!(snap4.session_start_unix, Some(1_040));
    assert_eq!(
        rpc_state
            .lock()
            .expect("lock")
            .activities
            .last()
            .map(|a| a.start_timestamp),
        Some(1_040)
    );
}

#[test]
fn real_idle_timeout_clears_auto_presence_and_resets_timer_on_return_but_respects_lock() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, _det_slot, idle_slot) = MockDetector::new_with_idle(
        Some(ActiveWindow {
            pid: 9001,
            process_name: "Code.exe".to_string(),
            title: "idle.rs".to_string(),
        }),
        Some(0),
    );

    let mut cfg = configured_app("111111111111111111");
    cfg.idle_timeout_secs = 60;
    cfg.clear_on_idle = false;

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(1_000);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );
    assert_eq!(engine.snapshot().session_start_unix, Some(1_000));

    // Reaching idle_timeout_secs clears presence even if clear_on_idle is false.
    *idle_slot.lock().expect("lock") = Some(60);
    engine.tick_at(1_065);
    assert_eq!(engine.snapshot().current_process, None);
    assert_eq!(engine.snapshot().session_start_unix, None);
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);

    // User returns -> broadcasts Code.exe with a fresh start_timestamp == 1070.
    *idle_slot.lock().expect("lock") = Some(0);
    engine.tick_at(1_070);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );
    assert_eq!(engine.snapshot().session_start_unix, Some(1_070));

    // Lock app -> idle timeout must NOT clear locked_target.
    engine.handle_command_at(EngineCommand::ToggleLock, 1_075);
    assert!(engine.snapshot().locked);
    *idle_slot.lock().expect("lock") = Some(120);
    engine.tick_at(1_200);
    assert!(engine.snapshot().locked);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);
}

#[test]
fn rich_presence_fields_propagate_from_mapping_to_activity_payload_and_cap_two_buttons() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 9101,
        process_name: "vlc.exe".to_string(),
        title: "RustConf Talk".to_string(),
    }));

    let mut cfg = configured_app("111111111111111111");
    cfg.custom_mappings.insert(
        "vlc.exe".to_string(),
        AppMapping {
            name: "VLC Media Player".to_string(),
            icon: "vlc".to_string(),
            detail: "Watching talk".to_string(),
            activity_type: PresenceActivityType::Watching,
            small_image: "zen".to_string(),
            small_text: "Focus".to_string(),
            buttons: vec![
                PresenceButton {
                    label: "Unsafe".to_string(),
                    url: "http://example.com".to_string(),
                },
                PresenceButton {
                    label: "đ".repeat(20), // 40 UTF-8 bytes -> truncated to <= 32 bytes
                    url: "https://github.com/ViolaPeracia/ZenRPC".to_string(),
                },
                PresenceButton {
                    label: "Docs".to_string(),
                    url: "https://docs.rs".to_string(),
                },
                PresenceButton {
                    label: "Extra".to_string(),
                    url: "https://rust-lang.org".to_string(),
                },
            ],
            ..AppMapping::default()
        },
    );

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(80_000);
    let s = rpc_state.lock().expect("lock");
    let payload = s.activities.last().expect("vlc payload");
    assert_eq!(payload.activity_type, PresenceActivityType::Watching);
    assert_eq!(payload.small_image.as_deref(), Some("zen"));
    assert_eq!(payload.small_text.as_deref(), Some("Focus"));
    assert_eq!(payload.buttons.len(), 2);
    assert_eq!(payload.buttons[0].label, "đ".repeat(16));
    assert!(payload.buttons[0].label.len() <= 32);
    assert_eq!(
        payload.buttons[0].url,
        "https://github.com/ViolaPeracia/ZenRPC"
    );
    assert_eq!(payload.buttons[1].label, "Docs");
    assert_eq!(payload.buttons[1].url, "https://docs.rs");
}

#[test]
fn manual_status_overrides_detector_and_idle_until_cleared() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot, idle_slot) = MockDetector::new_with_idle(
        Some(ActiveWindow {
            pid: 9201,
            process_name: "Code.exe".to_string(),
            title: "main.rs".to_string(),
        }),
        Some(0),
    );

    let mut cfg = configured_app("111111111111111111");
    cfg.idle_timeout_secs = 60;

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    engine.tick_at(81_000);
    assert_eq!(
        engine.snapshot().current_process.as_deref(),
        Some("Code.exe")
    );

    // Set Manual Status -> overrides foreground detector and idle timeout.
    engine.handle_command_at(
        EngineCommand::SetManualStatus(Some(ManualStatus {
            name: "Deep Focus".to_string(),
            detail: "Designing v1.1".to_string(),
            state: Some("No notifications".to_string()),
            icon_key: Some("zen".to_string()),
            activity_type: PresenceActivityType::Listening,
            buttons: vec![PresenceButton {
                label: "GitHub".to_string(),
                url: "https://github.com/ViolaPeracia/ZenRPC".to_string(),
            }],
        })),
        81_010,
    );

    let snap = engine.snapshot();
    assert!(snap.manual_mode);
    assert_eq!(snap.activity_type, PresenceActivityType::Listening);
    assert_eq!(snap.app_name.as_deref(), Some("Deep Focus"));
    assert_eq!(snap.detail.as_deref(), Some("Designing v1.1"));
    assert_eq!(snap.window_title.as_deref(), Some("No notifications"));
    assert_eq!(snap.icon_key.as_deref(), Some("zen"));
    assert_eq!(snap.session_start_unix, Some(81_010));

    // Switch foreground window AND exceed idle_timeout_secs -> Manual Status must hold.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 9202,
        process_name: "firefox.exe".to_string(),
        title: "Docs".to_string(),
    });
    *idle_slot.lock().expect("lock") = Some(120);
    engine.tick_at(81_100);

    let held = engine.snapshot();
    assert!(held.manual_mode);
    assert_eq!(held.app_name.as_deref(), Some("Deep Focus"));
    assert_eq!(held.session_start_unix, Some(81_010));

    {
        let s = rpc_state.lock().expect("lock");
        let payload = s.activities.last().expect("manual payload");
        assert_eq!(payload.details, "Designing v1.1");
        assert_eq!(payload.state.as_deref(), Some("No notifications"));
        assert_eq!(payload.large_image.as_deref(), Some("zen"));
        assert_eq!(payload.activity_type, PresenceActivityType::Listening);
        assert_eq!(payload.buttons.len(), 1);
        assert_eq!(payload.start_timestamp, 81_010);
    }

    // Clear Manual Status (with idle reset to 0) -> returns to active window detection.
    *idle_slot.lock().expect("lock") = Some(0);
    engine.handle_command_at(EngineCommand::SetManualStatus(None), 81_120);
    let cleared = engine.snapshot();
    assert!(!cleared.manual_mode);
    assert_eq!(cleared.activity_type, PresenceActivityType::Playing);
    assert_eq!(cleared.current_process.as_deref(), Some("firefox.exe"));
    assert_eq!(cleared.session_start_unix, Some(81_120));
}

#[test]
fn private_mode_overrides_manual_status_and_restores_it_on_exit() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, _det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 9301,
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

    engine.handle_command_at(
        EngineCommand::SetManualStatus(Some(ManualStatus {
            name: "Writing Spec".to_string(),
            detail: "Milestone v1.1".to_string(),
            state: None,
            icon_key: None,
            activity_type: PresenceActivityType::Watching,
            buttons: Vec::new(),
        })),
        82_000,
    );
    assert!(engine.snapshot().manual_mode);

    // Enter Private Mode -> masks Manual Status without deleting it.
    engine.handle_command_at(EngineCommand::TogglePrivateMode, 82_010);
    let in_private = engine.snapshot();
    assert!(in_private.private_mode);
    assert!(in_private.manual_mode);
    assert_eq!(in_private.app_name.as_deref(), Some("Private Mode"));
    assert_eq!(in_private.activity_type, PresenceActivityType::Playing);
    assert_eq!(
        rpc_state
            .lock()
            .expect("lock")
            .activities
            .last()
            .map(|a| a.details.as_str()),
        Some(DEFAULT_PRIVATE_STATUS_TEXT)
    );

    // Exit Private Mode -> restores Manual Status with its original timestamp (82_000).
    engine.handle_command_at(EngineCommand::TogglePrivateMode, 82_020);
    let restored = engine.snapshot();
    assert!(!restored.private_mode);
    assert!(restored.manual_mode);
    assert_eq!(restored.app_name.as_deref(), Some("Writing Spec"));
    assert_eq!(restored.detail.as_deref(), Some("Milestone v1.1"));
    assert_eq!(restored.activity_type, PresenceActivityType::Watching);
    assert_eq!(restored.session_start_unix, Some(82_000));
}

#[test]
fn idle_entry_and_resume_emit_deduplicated_privacy_safe_info_logs() {
    #[derive(Clone)]
    struct SharedLogWriter(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for SharedLogWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .expect("log buffer lock")
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let log_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let writer_buf = Arc::clone(&log_buf);
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(move || SharedLogWriter(Arc::clone(&writer_buf)))
        .finish();

    tracing::subscriber::with_default(subscriber, || {
        let (rpc, _rpc_state) = MockRpc::new();
        let (detector, _det_slot, idle_slot) = MockDetector::new_with_idle(
            Some(ActiveWindow {
                pid: 9401,
                process_name: "Code.exe".to_string(),
                title: "secret-repo-title.rs".to_string(),
            }),
            Some(0),
        );

        let mut cfg = configured_app("111111111111111111");
        cfg.idle_timeout_secs = 60;

        let mut engine = PresenceEngine::new(
            cfg,
            PathBuf::from("config.json"),
            Box::new(detector),
            Box::new(rpc),
            None,
        );

        engine.tick_at(1_000);
        assert_eq!(
            engine.snapshot().current_process.as_deref(),
            Some("Code.exe")
        );

        // Stay idle across multiple poll ticks -> must log idle entry only once.
        for (offset, idle) in [(60, 60), (62, 62), (120, 120), (300, 300)] {
            *idle_slot.lock().expect("lock") = Some(idle);
            engine.tick_at(1_000 + offset);
            assert_eq!(engine.snapshot().current_process, None);
        }

        // Resume activity across multiple ticks -> must log resume only once.
        *idle_slot.lock().expect("lock") = Some(0);
        engine.tick_at(1_310);
        assert_eq!(
            engine.snapshot().current_process.as_deref(),
            Some("Code.exe")
        );
        assert_eq!(engine.snapshot().session_start_unix, Some(1_310));
        engine.tick_at(1_312);

        // Enter idle a second time and resume again -> logs once per transition.
        *idle_slot.lock().expect("lock") = Some(65);
        engine.tick_at(1_400);
        engine.tick_at(1_402);
        *idle_slot.lock().expect("lock") = Some(0);
        engine.tick_at(1_410);
        assert_eq!(engine.snapshot().session_start_unix, Some(1_410));
    });

    let logs =
        String::from_utf8(log_buf.lock().expect("log buffer lock").clone()).expect("utf8 logs");
    assert_eq!(
        logs.matches("entered idle state; cleared Discord presence")
            .count(),
        2,
        "idle entry must be logged once per idle episode; logs:\n{logs}"
    );
    assert_eq!(
        logs.matches("resumed activity from idle state").count(),
        2,
        "idle resume must be logged once per resume episode; logs:\n{logs}"
    );
    assert!(
        !logs.contains("secret-repo-title.rs"),
        "raw window_title must never be logged; logs:\n{logs}"
    );
    assert!(
        !logs.contains("111111111111111111"),
        "client_id must never be logged; logs:\n{logs}"
    );
}

#[test]
fn builtin_title_rules_reset_timer_across_web_apps_and_hide_sensitive_titles() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot) = MockDetector::new(Some(ActiveWindow {
        pid: 9501,
        process_name: "firefox.exe".to_string(),
        title: "Snowpoint Lounge - YouTube".to_string(),
    }));

    let cfg = configured_app("111111111111111111");
    assert!(cfg.use_builtin_title_rules);

    let mut engine = PresenceEngine::new(
        cfg.clone(),
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    // 1. Built-in YouTube rule matches at t = 1000 (Watching, title visible).
    engine.tick_at(1_000);
    let snap1 = engine.snapshot();
    assert_eq!(snap1.app_name.as_deref(), Some("YouTube"));
    assert_eq!(snap1.icon_key.as_deref(), Some("youtube"));
    assert_eq!(snap1.activity_type, PresenceActivityType::Watching);
    assert_eq!(
        snap1.window_title.as_deref(),
        Some("Snowpoint Lounge - YouTube")
    );
    assert_eq!(snap1.session_start_unix, Some(1_000));
    assert!(!snap1.is_custom_mapping);
    {
        let s = rpc_state.lock().expect("lock");
        let last = s.activities.last().expect("youtube activity");
        assert_eq!(last.activity_type, PresenceActivityType::Watching);
        assert_eq!(last.state.as_deref(), Some("Snowpoint Lounge - YouTube"));
        assert_eq!(last.start_timestamp, 1_000);
    }

    // 2. Switching to ChatGPT inside the same browser resets start_timestamp to 1020 and hides title.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 9501,
        process_name: "firefox.exe".to_string(),
        title: "Secret Prompt - ChatGPT".to_string(),
    });
    engine.tick_at(1_020);
    let snap2 = engine.snapshot();
    assert_eq!(snap2.app_name.as_deref(), Some("ChatGPT"));
    assert_eq!(snap2.icon_key.as_deref(), Some("chatgpt"));
    assert_eq!(snap2.activity_type, PresenceActivityType::Playing);
    assert_eq!(snap2.window_title, None);
    assert_eq!(snap2.session_start_unix, Some(1_020));
    {
        let s = rpc_state.lock().expect("lock");
        let last = s.activities.last().expect("chatgpt activity");
        assert_eq!(last.state, None);
        assert_eq!(last.large_image.as_deref(), Some("chatgpt"));
        assert_eq!(last.start_timestamp, 1_020);
    }

    // 3. Switching to GitHub inside the same browser resets start_timestamp to 1040.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 9501,
        process_name: "firefox.exe".to_string(),
        title: "ViolaPeracia/ZenRPC - GitHub".to_string(),
    });
    engine.tick_at(1_040);
    let snap3 = engine.snapshot();
    assert_eq!(snap3.app_name.as_deref(), Some("GitHub"));
    assert_eq!(snap3.icon_key.as_deref(), Some("github"));
    assert_eq!(
        snap3.window_title.as_deref(),
        Some("ViolaPeracia/ZenRPC - GitHub")
    );
    assert_eq!(snap3.session_start_unix, Some(1_040));

    // 4. Disabling built-in title rules via ApplyConfig falls back to Firefox immediately.
    let mut disabled_cfg = cfg;
    disabled_cfg.use_builtin_title_rules = false;
    engine.handle_command_at(EngineCommand::ApplyConfig(disabled_cfg), 1_060);
    let snap4 = engine.snapshot();
    assert_eq!(snap4.app_name.as_deref(), Some("Firefox"));
    assert_eq!(snap4.icon_key.as_deref(), Some("firefox"));
    assert_eq!(snap4.activity_type, PresenceActivityType::Playing);
}

#[test]
fn transient_shell_overlay_holds_active_app_while_desktop_clears_when_clear_on_idle() {
    struct ForegroundMockDetector {
        state: Arc<Mutex<ForegroundWindow>>,
        idle: Arc<Mutex<Option<u64>>>,
    }

    impl WindowDetector for ForegroundMockDetector {
        fn active_window(&mut self) -> Option<ActiveWindow> {
            match self.poll_foreground() {
                ForegroundWindow::Active(win) => Some(win),
                ForegroundWindow::TransientShell | ForegroundWindow::None => None,
            }
        }

        fn poll_foreground(&mut self) -> ForegroundWindow {
            self.state.lock().expect("foreground lock").clone()
        }

        fn idle_secs(&mut self) -> Option<u64> {
            *self.idle.lock().expect("idle lock")
        }
    }

    let fg_slot = Arc::new(Mutex::new(ForegroundWindow::Active(ActiveWindow {
        pid: 9601,
        process_name: "firefox.exe".to_string(),
        title: "Snowpoint Lounge - YouTube".to_string(),
    })));
    let idle_slot = Arc::new(Mutex::new(Some(0)));
    let detector = ForegroundMockDetector {
        state: Arc::clone(&fg_slot),
        idle: Arc::clone(&idle_slot),
    };
    let (rpc, rpc_state) = MockRpc::new();

    let mut cfg = configured_app("111111111111111111");
    cfg.clear_on_idle = true;

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    // 1. Track YouTube at t = 1000.
    engine.tick_at(1_000);
    assert_eq!(engine.snapshot().app_name.as_deref(), Some("YouTube"));
    assert_eq!(engine.snapshot().session_start_unix, Some(1_000));
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 0);

    // 2. User opens Alt+Tab / Taskbar / Explorer -> must hold YouTube and preserve timer.
    *fg_slot.lock().expect("lock") = ForegroundWindow::TransientShell;
    engine.tick_at(1_010);
    let during_alt_tab = engine.snapshot();
    assert_eq!(during_alt_tab.app_name.as_deref(), Some("YouTube"));
    assert_eq!(during_alt_tab.session_start_unix, Some(1_000));
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 0);

    // 3. Minimizing all windows to Desktop -> clears presence when clear_on_idle is true.
    *fg_slot.lock().expect("lock") = ForegroundWindow::None;
    engine.tick_at(1_020);
    assert_eq!(engine.snapshot().app_name, None);
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);

    // 4. Subsequent TransientShell must NOT revive the already-cleared app.
    *fg_slot.lock().expect("lock") = ForegroundWindow::TransientShell;
    engine.tick_at(1_030);
    assert_eq!(engine.snapshot().app_name, None);
}

#[test]
fn watching_media_exempt_from_idle_timeout_while_playing_apps_clear() {
    let (rpc, rpc_state) = MockRpc::new();
    let (detector, det_slot, idle_slot) = MockDetector::new_with_idle(
        Some(ActiveWindow {
            pid: 9701,
            process_name: "firefox.exe".to_string(),
            title: "Snowpoint Lounge - YouTube".to_string(),
        }),
        Some(0),
    );

    let mut cfg = configured_app("111111111111111111");
    cfg.idle_timeout_secs = 60;

    let mut engine = PresenceEngine::new(
        cfg,
        PathBuf::from("config.json"),
        Box::new(detector),
        Box::new(rpc),
        None,
    );

    // 1. Watching YouTube starts at t = 2000.
    engine.tick_at(2_000);
    assert_eq!(engine.snapshot().app_name.as_deref(), Some("YouTube"));
    assert_eq!(
        engine.snapshot().activity_type,
        PresenceActivityType::Watching
    );
    assert_eq!(engine.snapshot().session_start_unix, Some(2_000));

    // 2. Exceed idle_timeout_secs (120s >= 60s) while watching YouTube -> must stay live.
    *idle_slot.lock().expect("lock") = Some(120);
    engine.tick_at(2_120);
    let still_watching = engine.snapshot();
    assert_eq!(still_watching.app_name.as_deref(), Some("YouTube"));
    assert_eq!(still_watching.session_start_unix, Some(2_000));
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 0);

    // 3. Switch to GitHub (Playing) while still idle -> clears presence immediately.
    *det_slot.lock().expect("lock") = Some(ActiveWindow {
        pid: 9701,
        process_name: "firefox.exe".to_string(),
        title: "ViolaPeracia/ZenRPC - GitHub".to_string(),
    });
    engine.tick_at(2_130);
    assert_eq!(engine.snapshot().app_name, None);
    assert_eq!(rpc_state.lock().expect("lock").clear_calls, 1);
}
