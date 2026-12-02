//! Single-owner actor presence engine, commands, immutable snapshots, and UTF-8 helpers.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{RecvTimeoutError, Sender, unbounded};

use crate::config::{
    AppConfig, PresenceActivityType, PresenceButton, load_config, sanitize_presence_buttons,
};
use crate::detector::{ForegroundWindow, WindowDetector};
use crate::mappings::{MappingCatalog, ResolvedApp, normalize_lookup_key, sanitize_icon_key};
use crate::rpc::{ActivityPayload, DISCORD_MAX_FIELD_BYTES, RpcClient, sanitize_discord_field};

/// User-defined manual / custom Discord Rich Presence override.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ManualStatus {
    pub name: String,
    pub detail: String,
    pub state: Option<String>,
    pub icon_key: Option<String>,
    pub activity_type: PresenceActivityType,
    pub buttons: Vec<PresenceButton>,
}

/// High-level connection and runtime status reported by the presence engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionStatus {
    #[default]
    Disconnected,
    Unconfigured,
    Connected,
    Reconnecting,
    Paused,
}

/// Commands delivered from the GUI, system tray, or signal handlers to the engine actor.
#[derive(Debug, Clone)]
pub enum EngineCommand {
    ToggleRpc,
    ToggleLock,
    TogglePrivateMode,
    SetManualStatus(Option<ManualStatus>),
    ReloadConfig,
    ApplyConfig(AppConfig),
    Shutdown,
}

/// Immutable state snapshot published by the presence engine for GUI and tray readers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EngineSnapshot {
    pub status: ConnectionStatus,
    pub rpc_enabled: bool,
    pub locked: bool,
    pub private_mode: bool,
    pub manual_mode: bool,
    pub activity_type: PresenceActivityType,
    pub connected: bool,
    pub current_process: Option<String>,
    pub app_name: Option<String>,
    pub detail: Option<String>,
    pub window_title: Option<String>,
    pub icon_key: Option<String>,
    pub is_custom_mapping: bool,
    pub session_start_unix: Option<i64>,
    pub last_error: Option<String>,
    pub config_version: u64,
    pub reload_seq: u64,
    pub last_reload_error: Option<String>,
}

/// Thread-safe handle used by GUI and tray code to communicate with the engine actor.
#[derive(Clone)]
pub struct EngineHandle {
    pub cmd_tx: Sender<EngineCommand>,
    pub snapshot: Arc<RwLock<EngineSnapshot>>,
}

impl EngineHandle {
    /// Sends a command to the engine actor.
    #[allow(clippy::result_large_err)]
    pub fn send(
        &self,
        cmd: EngineCommand,
    ) -> Result<(), crossbeam_channel::SendError<EngineCommand>> {
        self.cmd_tx.send(cmd)
    }

    /// Reads a cloned copy of the latest engine snapshot without panicking on lock poisoning.
    pub fn snapshot(&self) -> EngineSnapshot {
        self.snapshot
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Optional callback invoked when the engine publishes a changed [`EngineSnapshot`].
pub type UpdateCallback = Arc<dyn Fn() + Send + Sync>;

/// Truncates `s` to at most `max_bytes` bytes without splitting a UTF-8 character boundary.
pub fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
struct TrackedApp {
    process_name: String,
    title: String,
    matched_rule_idx: Option<usize>,
    start_unix: i64,
}

/// Single-owner presence engine state machine.
///
/// Owns `Box<dyn WindowDetector>` and `Box<dyn RpcClient>` exclusively on one thread.
pub struct PresenceEngine {
    config: AppConfig,
    config_path: PathBuf,
    catalog: MappingCatalog,
    detector: Box<dyn WindowDetector>,
    rpc: Box<dyn RpcClient>,
    on_update: Option<UpdateCallback>,
    shared_snapshot: Arc<RwLock<EngineSnapshot>>,
    last_published: EngineSnapshot,
    status: ConnectionStatus,
    rpc_enabled: bool,
    locked: bool,
    locked_target: Option<TrackedApp>,
    private_mode: bool,
    private_session_start_unix: Option<i64>,
    manual_status: Option<(ManualStatus, i64)>,
    last_non_self: Option<TrackedApp>,
    current_app: Option<TrackedApp>,
    current_resolved: Option<ResolvedApp>,
    last_sent_payload: Option<ActivityPayload>,
    last_rpc_push_unix: Option<i64>,
    cleared_for_idle: bool,
    logged_unconfigured: bool,
    logged_idle_timeout: bool,
    next_reconnect_unix: Option<i64>,
    last_error: Option<String>,
    config_version: u64,
    reload_seq: u64,
    last_reload_error: Option<String>,
}

/// Local foreground-window polling interval (seconds), decoupled from Discord's 15s IPC rate limit
/// so the dashboard preview and session timer update responsively when switching applications.
pub const LOCAL_POLL_INTERVAL_SECS: u64 = 2;

impl PresenceEngine {
    /// Creates a new engine instance owning `detector` and `rpc`.
    pub fn new(
        config: AppConfig,
        config_path: PathBuf,
        detector: Box<dyn WindowDetector>,
        rpc: Box<dyn RpcClient>,
        on_update: Option<UpdateCallback>,
    ) -> Self {
        let shared = Arc::new(RwLock::new(EngineSnapshot {
            rpc_enabled: true,
            ..EngineSnapshot::default()
        }));
        Self::new_with_shared_snapshot(config, config_path, detector, rpc, on_update, shared)
    }

    fn new_with_shared_snapshot(
        config: AppConfig,
        config_path: PathBuf,
        detector: Box<dyn WindowDetector>,
        rpc: Box<dyn RpcClient>,
        on_update: Option<UpdateCallback>,
        shared_snapshot: Arc<RwLock<EngineSnapshot>>,
    ) -> Self {
        let config = config.normalized();
        let catalog = MappingCatalog::with_title_rules_and_builtins(
            &config.custom_mappings,
            &config.title_rules,
            config.use_builtin_title_rules,
        );
        let initial = EngineSnapshot {
            rpc_enabled: true,
            ..EngineSnapshot::default()
        };
        if let Ok(mut guard) = shared_snapshot.write() {
            *guard = initial.clone();
        }
        Self {
            config,
            config_path,
            catalog,
            detector,
            rpc,
            on_update,
            shared_snapshot,
            last_published: initial,
            status: ConnectionStatus::Disconnected,
            rpc_enabled: true,
            locked: false,
            locked_target: None,
            private_mode: false,
            private_session_start_unix: None,
            manual_status: None,
            last_non_self: None,
            current_app: None,
            current_resolved: None,
            last_sent_payload: None,
            last_rpc_push_unix: None,
            cleared_for_idle: false,
            logged_unconfigured: false,
            logged_idle_timeout: false,
            next_reconnect_unix: None,
            last_error: None,
            config_version: 0,
            reload_seq: 0,
            last_reload_error: None,
        }
    }

    /// Returns a cloned copy of the latest engine snapshot.
    pub fn snapshot(&self) -> EngineSnapshot {
        self.shared_snapshot
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Executes one poll/sync cycle using the current wall-clock timestamp.
    pub fn tick(&mut self) {
        self.tick_at(unix_now());
    }

    /// Executes one poll/sync cycle at an explicit Unix timestamp (seconds).
    pub fn tick_at(&mut self, now_unix: i64) {
        if !self.private_mode && self.manual_status.is_none() {
            let active_target = self.resolve_active_target(now_unix);
            self.update_display_state(active_target);
        }
        self.sync_rpc(now_unix);
        self.publish_snapshot();
    }

    /// Handles an [`EngineCommand`] using the current wall-clock timestamp.
    ///
    /// Returns `false` when the engine should shut down and exit its actor loop.
    pub fn handle_command(&mut self, cmd: EngineCommand) -> bool {
        self.handle_command_at(cmd, unix_now())
    }

    /// Handles an [`EngineCommand`] at an explicit Unix timestamp (seconds).
    ///
    /// Returns `false` when the engine should shut down and exit its actor loop.
    pub fn handle_command_at(&mut self, cmd: EngineCommand, now_unix: i64) -> bool {
        match cmd {
            EngineCommand::ToggleRpc => {
                if self.rpc_enabled {
                    self.rpc_enabled = false;
                    self.disconnect_and_clear();
                    self.status = ConnectionStatus::Paused;
                    self.last_error = None;
                    self.publish_snapshot();
                } else {
                    self.rpc_enabled = true;
                    self.next_reconnect_unix = None;
                    self.last_sent_payload = None;
                    self.tick_at(now_unix);
                }
                true
            }
            EngineCommand::ToggleLock => {
                if self.private_mode {
                    return true;
                }
                self.last_rpc_push_unix = None;
                if self.locked {
                    self.locked = false;
                    self.locked_target = None;
                    tracing::info!("unlocked presence");
                    self.tick_at(now_unix);
                } else {
                    self.engage_lock(now_unix);
                    let target = self.locked_target.clone();
                    if let Some(ref tracked) = target {
                        tracing::info!(process = %tracked.process_name, "locked presence onto app");
                        self.update_display_state(target);
                        self.sync_rpc(now_unix);
                        self.publish_snapshot();
                    }
                }
                true
            }
            EngineCommand::TogglePrivateMode => {
                self.private_mode = !self.private_mode;
                self.last_rpc_push_unix = None;
                if self.private_mode {
                    tracing::info!("Private Mode enabled");
                    self.private_session_start_unix = Some(now_unix);
                    self.current_app = None;
                    self.current_resolved = None;
                    self.last_non_self = None;
                    self.sync_rpc(now_unix);
                    self.publish_snapshot();
                } else {
                    tracing::info!("Private Mode disabled");
                    self.private_session_start_unix = None;
                    self.tick_at(now_unix);
                }
                true
            }
            EngineCommand::SetManualStatus(status_opt) => {
                self.last_rpc_push_unix = None;
                if let Some(status) = status_opt {
                    tracing::info!(
                        activity_type = ?status.activity_type,
                        "Custom status enabled"
                    );
                    self.manual_status = Some((status, now_unix));
                    if !self.private_mode {
                        self.sync_rpc(now_unix);
                    }
                    self.publish_snapshot();
                } else {
                    tracing::info!("Custom status cleared");
                    self.manual_status = None;
                    if self.private_mode {
                        self.publish_snapshot();
                    } else {
                        self.tick_at(now_unix);
                    }
                }
                true
            }
            EngineCommand::ReloadConfig => {
                self.reload_seq = self.reload_seq.saturating_add(1);
                match load_config(&self.config_path) {
                    Ok(new_cfg) => {
                        tracing::info!("reloaded configuration from disk");
                        self.last_reload_error = None;
                        self.apply_config(new_cfg, now_unix);
                    }
                    Err(err) => {
                        let err_msg = err.to_string();
                        tracing::error!(
                            path = %self.config_path.display(),
                            error = %err_msg,
                            "failed to reload config.json; keeping active configuration"
                        );
                        self.last_reload_error = Some(err_msg.clone());
                        self.last_error = Some(err_msg);
                        self.publish_snapshot();
                    }
                }
                true
            }
            EngineCommand::ApplyConfig(new_cfg) => {
                self.apply_config(new_cfg, now_unix);
                true
            }
            EngineCommand::Shutdown => {
                self.disconnect_and_clear();
                self.status = ConnectionStatus::Disconnected;
                self.publish_snapshot();
                false
            }
        }
    }

    /// Computes how long the actor loop should wait before the next automatic tick.
    ///
    /// Local window detection polls every [`LOCAL_POLL_INTERVAL_SECS`] seconds while active so the
    /// dashboard and session start timestamp stay accurate; outbound Discord `set_activity` calls
    /// remain rate-limited to `config.update_interval` seconds inside `sync_rpc`.
    pub fn next_poll_delay(&self, now_unix: i64) -> Duration {
        let base = if self.rpc_enabled {
            Duration::from_secs(LOCAL_POLL_INTERVAL_SECS.min(self.config.update_interval))
        } else {
            Duration::from_secs(self.config.update_interval)
        };
        if self.rpc_enabled
            && self.config.has_usable_client_id()
            && !self.rpc.is_connected()
            && let Some(next_retry) = self.next_reconnect_unix
        {
            let remaining = next_retry.saturating_sub(now_unix).max(1) as u64;
            return base.min(Duration::from_secs(remaining));
        }
        base
    }

    fn apply_config(&mut self, new_cfg: AppConfig, now_unix: i64) {
        let new_cfg = new_cfg.normalized();
        let client_id_changed = self.config.client_id != new_cfg.client_id;

        self.config = new_cfg;
        self.catalog = MappingCatalog::with_title_rules_and_builtins(
            &self.config.custom_mappings,
            &self.config.title_rules,
            self.config.use_builtin_title_rules,
        );
        self.config_version = self.config_version.saturating_add(1);
        self.last_error = None;
        self.last_sent_payload = None;
        self.last_rpc_push_unix = None;

        if self
            .locked_target
            .as_ref()
            .is_some_and(|t| self.config.is_process_excluded(&t.process_name))
        {
            self.locked = false;
            self.locked_target = None;
        }
        if self
            .last_non_self
            .as_ref()
            .is_some_and(|t| self.config.is_process_excluded(&t.process_name))
        {
            self.last_non_self = None;
        }
        if self
            .current_app
            .as_ref()
            .is_some_and(|t| self.config.is_process_excluded(&t.process_name))
        {
            self.current_app = None;
            self.current_resolved = None;
        }

        if client_id_changed {
            self.logged_unconfigured = false;
            self.next_reconnect_unix = None;
            self.disconnect_and_clear();
        }

        self.tick_at(now_unix);
    }

    fn engage_lock(&mut self, now_unix: i64) {
        let self_pid = std::process::id();
        let target = match self.detector.active_window() {
            Some(win)
                if win.pid != self_pid && !self.config.is_process_excluded(&win.process_name) =>
            {
                let (_, next_rule_idx) = self
                    .catalog
                    .resolve_with_title(&win.process_name, &win.title);
                let next_norm = normalize_lookup_key(&win.process_name);
                let start_unix = self
                    .current_app
                    .as_ref()
                    .filter(|cur| {
                        normalize_lookup_key(&cur.process_name) == next_norm
                            && cur.matched_rule_idx == next_rule_idx
                    })
                    .map(|cur| cur.start_unix)
                    .unwrap_or(now_unix);
                let tracked = TrackedApp {
                    process_name: win.process_name,
                    title: win.title,
                    matched_rule_idx: next_rule_idx,
                    start_unix,
                };
                self.last_non_self = Some(tracked.clone());
                Some(tracked)
            }
            _ => {
                // Lock-to-self & blacklist guard: never lock onto ZenRPC or an excluded app;
                // fall back to the last tracked non-self, non-excluded work app.
                self.last_non_self
                    .as_ref()
                    .filter(|t| !self.config.is_process_excluded(&t.process_name))
                    .cloned()
            }
        };

        if let Some(tracked) = target {
            self.locked = true;
            self.locked_target = Some(tracked);
        } else {
            tracing::info!("lock skipped: no non-ZenRPC application has been tracked yet");
        }
    }

    fn enter_idle_timeout(&mut self, idle: u64) -> Option<TrackedApp> {
        if !self.logged_idle_timeout {
            tracing::info!(
                idle_secs = idle,
                timeout_secs = self.config.idle_timeout_secs,
                "entered idle state; cleared Discord presence"
            );
            self.logged_idle_timeout = true;
        }
        None
    }

    fn note_activity_if_resumed(&mut self, idle_hit: Option<u64>) {
        if idle_hit.is_none() && self.logged_idle_timeout {
            tracing::info!("resumed activity from idle state");
            self.logged_idle_timeout = false;
        }
    }

    fn resolve_active_target(&mut self, now_unix: i64) -> Option<TrackedApp> {
        if self.locked {
            return self.locked_target.clone();
        }

        let idle_hit = if self.config.idle_timeout_secs > 0 {
            self.detector
                .idle_secs()
                .filter(|&idle| idle >= self.config.idle_timeout_secs)
        } else {
            None
        };

        let self_pid = std::process::id();
        match self.detector.poll_foreground() {
            ForegroundWindow::Active(win) if win.pid == self_pid => {
                if let Some(idle) = idle_hit {
                    return self.enter_idle_timeout(idle);
                }
                self.note_activity_if_resumed(idle_hit);
                // Keep showing the currently tracked non-ZenRPC app while ZenRPC is focused,
                // without reviving a previously cleared idle or blacklisted app.
                self.current_app.clone()
            }
            ForegroundWindow::TransientShell => {
                if let Some(idle) = idle_hit {
                    return self.enter_idle_timeout(idle);
                }
                self.note_activity_if_resumed(idle_hit);
                // Hold the currently tracked app during transient OS overlays (Alt+Tab,
                // Start, Taskbar, Explorer) without reviving an already-cleared idle app.
                self.current_app.clone()
            }
            ForegroundWindow::Active(win) if self.config.is_process_excluded(&win.process_name) => {
                self.note_activity_if_resumed(idle_hit);
                // Blacklisted process: clear presence immediately (independent of clear_on_idle)
                // and never record it in `last_non_self`.
                None
            }
            ForegroundWindow::Active(win) => {
                let (resolved, next_rule_idx) = self
                    .catalog
                    .resolve_with_title(&win.process_name, &win.title);
                if let Some(idle) = idle_hit
                    && resolved.activity_type != PresenceActivityType::Watching
                {
                    return self.enter_idle_timeout(idle);
                }
                if idle_hit.is_none() && self.logged_idle_timeout {
                    tracing::info!("resumed activity from idle state");
                    self.logged_idle_timeout = false;
                }

                let next_norm = normalize_lookup_key(&win.process_name);
                let start_unix = self
                    .current_app
                    .as_ref()
                    .filter(|cur| {
                        normalize_lookup_key(&cur.process_name) == next_norm
                            && cur.matched_rule_idx == next_rule_idx
                    })
                    .map(|cur| cur.start_unix)
                    .unwrap_or(now_unix);
                let tracked = TrackedApp {
                    process_name: win.process_name,
                    title: win.title,
                    matched_rule_idx: next_rule_idx,
                    start_unix,
                };
                self.last_non_self = Some(tracked.clone());
                Some(tracked)
            }
            ForegroundWindow::None => {
                if let Some(idle) = idle_hit {
                    return self.enter_idle_timeout(idle);
                }
                self.note_activity_if_resumed(idle_hit);
                if self.config.clear_on_idle {
                    None
                } else {
                    self.current_app.clone()
                }
            }
        }
    }

    fn update_display_state(&mut self, target: Option<TrackedApp>) {
        match target {
            Some(app) => {
                let (resolved, _) = self
                    .catalog
                    .resolve_with_title(&app.process_name, &app.title);
                self.current_app = Some(app);
                self.current_resolved = Some(resolved);
            }
            None => {
                self.current_app = None;
                self.current_resolved = None;
            }
        }
    }

    fn sync_rpc(&mut self, now_unix: i64) {
        if !self.rpc_enabled {
            self.status = ConnectionStatus::Paused;
            return;
        }

        if !self.config.has_usable_client_id() {
            if self.rpc.is_connected() {
                self.disconnect_and_clear();
            }
            self.status = ConnectionStatus::Unconfigured;
            if !self.logged_unconfigured {
                tracing::warn!(
                    "Discord client_id is empty or placeholder; waiting for configuration"
                );
                self.logged_unconfigured = true;
            }
            return;
        }

        self.logged_unconfigured = false;

        let reconnect_delay_i64 = i64::try_from(self.config.reconnect_delay).unwrap_or(i64::MAX);

        if !self.rpc.is_connected() {
            let max_allowed_retry = now_unix.saturating_add(reconnect_delay_i64);
            if let Some(next_retry) = self.next_reconnect_unix
                && next_retry > max_allowed_retry
            {
                // Clamp backward wall-clock jumps (e.g. NTP sync) so reconnects never stall.
                self.next_reconnect_unix = Some(max_allowed_retry);
            }

            let ready = self.next_reconnect_unix.is_none_or(|t| now_unix >= t);
            if !ready {
                self.status = ConnectionStatus::Reconnecting;
                return;
            }

            match self.rpc.connect(&self.config.client_id) {
                Ok(()) => {
                    self.status = ConnectionStatus::Connected;
                    self.last_error = None;
                    self.next_reconnect_unix = None;
                    self.cleared_for_idle = false;
                    self.last_sent_payload = None;
                    self.last_rpc_push_unix = None;
                    tracing::info!("connected to Discord IPC");
                }
                Err(err) => {
                    let msg = err.to_string();
                    tracing::warn!(
                        error = %msg,
                        reconnect_delay = self.config.reconnect_delay,
                        "Discord IPC connection failed; scheduling reconnect"
                    );
                    self.status = ConnectionStatus::Reconnecting;
                    self.last_error = Some(msg);
                    self.next_reconnect_unix = Some(now_unix.saturating_add(reconnect_delay_i64));
                    return;
                }
            }
        }

        self.status = ConnectionStatus::Connected;

        if let Some(payload) = self.build_activity_payload() {
            self.cleared_for_idle = false;
            if let Some(last_push) = self.last_rpc_push_unix
                && last_push > now_unix
            {
                // Recover cleanly if the system wall clock jumps backward.
                self.last_rpc_push_unix = None;
            }
            let min_push_gap = i64::try_from(self.config.update_interval).unwrap_or(i64::MAX);
            let push_allowed = self
                .last_rpc_push_unix
                .is_none_or(|last| now_unix.saturating_sub(last) >= min_push_gap);

            if push_allowed && self.last_sent_payload.as_ref() != Some(&payload) {
                match self.rpc.set_activity(&payload) {
                    Ok(()) => {
                        self.last_sent_payload = Some(payload);
                        self.last_rpc_push_unix = Some(now_unix);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        tracing::warn!(error = %msg, "Discord IPC set_activity failed");
                        self.rpc.close();
                        self.status = ConnectionStatus::Reconnecting;
                        self.last_error = Some(msg);
                        self.last_sent_payload = None;
                        self.last_rpc_push_unix = None;
                        self.next_reconnect_unix =
                            Some(now_unix.saturating_add(reconnect_delay_i64));
                    }
                }
            }
        } else if !self.cleared_for_idle {
            match self.rpc.clear_activity() {
                Ok(()) => {
                    self.cleared_for_idle = true;
                    self.last_sent_payload = None;
                    self.last_rpc_push_unix = None;
                }
                Err(err) => {
                    let msg = err.to_string();
                    tracing::warn!(error = %msg, "Discord IPC clear_activity failed");
                    self.rpc.close();
                    self.status = ConnectionStatus::Reconnecting;
                    self.last_error = Some(msg);
                    self.last_sent_payload = None;
                    self.last_rpc_push_unix = None;
                    self.next_reconnect_unix = Some(now_unix.saturating_add(reconnect_delay_i64));
                }
            }
        }
    }

    fn build_activity_payload(&self) -> Option<ActivityPayload> {
        if self.private_mode {
            let details = truncate_utf8(&self.config.private_status_text, DISCORD_MAX_FIELD_BYTES)
                .to_string();
            return Some(ActivityPayload {
                details,
                start_timestamp: self.private_session_start_unix.unwrap_or(0),
                ..ActivityPayload::default()
            });
        }

        if let Some((manual, start_unix)) = &self.manual_status {
            let raw_details = if manual.detail.trim().is_empty() {
                manual.name.as_str()
            } else {
                manual.detail.as_str()
            };
            let details = truncate_utf8(raw_details.trim(), DISCORD_MAX_FIELD_BYTES).to_string();
            let state = manual
                .state
                .as_deref()
                .and_then(|s| sanitize_discord_field(s, DISCORD_MAX_FIELD_BYTES))
                .map(str::to_string);
            let large_image = manual.icon_key.as_deref().and_then(sanitize_icon_key);
            let large_text =
                sanitize_discord_field(&manual.name, DISCORD_MAX_FIELD_BYTES).map(str::to_string);
            let buttons = sanitize_presence_buttons(&manual.buttons);

            return Some(ActivityPayload {
                details,
                state,
                large_image,
                large_text,
                small_image: None,
                small_text: None,
                activity_type: manual.activity_type,
                buttons,
                start_timestamp: *start_unix,
            });
        }

        let app = self.current_app.as_ref()?;
        let resolved = self.current_resolved.as_ref()?;

        let details = truncate_utf8(&resolved.detail, DISCORD_MAX_FIELD_BYTES).to_string();
        let expose_title = self.config.show_window_title && !resolved.hide_title;
        let state = if expose_title {
            sanitize_discord_field(&app.title, DISCORD_MAX_FIELD_BYTES).map(str::to_string)
        } else {
            None
        };
        let large_text =
            sanitize_discord_field(&resolved.name, DISCORD_MAX_FIELD_BYTES).map(str::to_string);

        Some(ActivityPayload {
            details,
            state,
            large_image: resolved.icon.clone(),
            large_text,
            small_image: resolved.small_image.clone(),
            small_text: resolved.small_text.clone(),
            activity_type: resolved.activity_type,
            buttons: resolved.buttons.clone(),
            start_timestamp: app.start_unix,
        })
    }

    fn disconnect_and_clear(&mut self) {
        if self.rpc.is_connected() {
            let _ = self.rpc.clear_activity();
        }
        self.rpc.close();
        self.last_sent_payload = None;
        self.last_rpc_push_unix = None;
        self.cleared_for_idle = false;
    }

    fn current_snapshot(&self) -> EngineSnapshot {
        if self.private_mode {
            return EngineSnapshot {
                status: self.status,
                rpc_enabled: self.rpc_enabled,
                locked: self.locked,
                private_mode: true,
                manual_mode: self.manual_status.is_some(),
                activity_type: PresenceActivityType::Playing,
                connected: self.rpc.is_connected(),
                current_process: None,
                app_name: Some("Private Mode".to_string()),
                detail: Some(self.config.private_status_text.clone()),
                window_title: None,
                icon_key: None,
                is_custom_mapping: false,
                session_start_unix: self.private_session_start_unix,
                last_error: self.last_error.clone(),
                config_version: self.config_version,
                reload_seq: self.reload_seq,
                last_reload_error: self.last_reload_error.clone(),
            };
        }

        if let Some((manual, start_unix)) = &self.manual_status {
            let app_name = if manual.name.trim().is_empty() {
                "Custom Status".to_string()
            } else {
                manual.name.trim().to_string()
            };
            let detail = if manual.detail.trim().is_empty() {
                app_name.clone()
            } else {
                manual.detail.trim().to_string()
            };
            let window_title = manual
                .state
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let icon_key = manual.icon_key.as_deref().and_then(sanitize_icon_key);

            return EngineSnapshot {
                status: self.status,
                rpc_enabled: self.rpc_enabled,
                locked: self.locked,
                private_mode: false,
                manual_mode: true,
                activity_type: manual.activity_type,
                connected: self.rpc.is_connected(),
                current_process: None,
                app_name: Some(app_name),
                detail: Some(detail),
                window_title,
                icon_key,
                is_custom_mapping: false,
                session_start_unix: Some(*start_unix),
                last_error: self.last_error.clone(),
                config_version: self.config_version,
                reload_seq: self.reload_seq,
                last_reload_error: self.last_reload_error.clone(),
            };
        }

        let hide_title = self
            .current_resolved
            .as_ref()
            .is_some_and(|res| res.hide_title);
        let expose_title = self.config.show_window_title && !hide_title;

        let (current_process, window_title, session_start_unix) = match &self.current_app {
            Some(app) => (
                Some(app.process_name.clone()),
                if !expose_title || app.title.trim().is_empty() {
                    None
                } else {
                    Some(app.title.clone())
                },
                Some(app.start_unix),
            ),
            None => (None, None, None),
        };

        let (app_name, detail, icon_key, is_custom_mapping, activity_type) =
            match &self.current_resolved {
                Some(res) => (
                    Some(res.name.clone()),
                    Some(res.detail.clone()),
                    res.icon.clone(),
                    res.is_custom,
                    res.activity_type,
                ),
                None => (None, None, None, false, PresenceActivityType::Playing),
            };

        EngineSnapshot {
            status: self.status,
            rpc_enabled: self.rpc_enabled,
            locked: self.locked,
            private_mode: false,
            manual_mode: false,
            activity_type,
            connected: self.rpc.is_connected(),
            current_process,
            app_name,
            detail,
            window_title,
            icon_key,
            is_custom_mapping,
            session_start_unix,
            last_error: self.last_error.clone(),
            config_version: self.config_version,
            reload_seq: self.reload_seq,
            last_reload_error: self.last_reload_error.clone(),
        }
    }

    fn publish_snapshot(&mut self) {
        let next = self.current_snapshot();
        if next != self.last_published {
            {
                let mut guard = self
                    .shared_snapshot
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = next.clone();
            }
            self.last_published = next;
            if let Some(cb) = &self.on_update {
                cb();
            }
        }
    }
}

/// Spawns the presence engine actor thread.
pub fn spawn_engine(
    config: AppConfig,
    config_path: PathBuf,
    detector: Box<dyn WindowDetector>,
    rpc: Box<dyn RpcClient>,
    on_update: Option<UpdateCallback>,
) -> (EngineHandle, JoinHandle<()>) {
    let (cmd_tx, cmd_rx) = unbounded();
    let shared_snapshot = Arc::new(RwLock::new(EngineSnapshot {
        rpc_enabled: true,
        ..EngineSnapshot::default()
    }));
    let handle = EngineHandle {
        cmd_tx,
        snapshot: Arc::clone(&shared_snapshot),
    };

    let join = thread::spawn(move || {
        let mut engine = PresenceEngine::new_with_shared_snapshot(
            config,
            config_path,
            detector,
            rpc,
            on_update,
            shared_snapshot,
        );

        engine.tick();

        loop {
            let wait = engine.next_poll_delay(unix_now());
            match cmd_rx.recv_timeout(wait) {
                Ok(cmd) => {
                    if !engine.handle_command(cmd) {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    engine.tick();
                }
                Err(RecvTimeoutError::Disconnected) => {
                    engine.handle_command(EngineCommand::Shutdown);
                    break;
                }
            }
        }
    });

    (handle, join)
}
