//! Single-owner actor presence engine, commands, immutable snapshots, and UTF-8 helpers.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};

use crossbeam_channel::{Sender, unbounded};

use crate::config::AppConfig;
use crate::detector::WindowDetector;
use crate::rpc::RpcClient;

/// High-level connection and runtime status reported by the presence engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionStatus {
    #[default]
    Disconnected,
    Unconfigured,
    Connecting,
    Connected,
    Reconnecting,
    Paused,
}

/// Commands delivered from the GUI, system tray, or signal handlers to the engine actor.
#[derive(Debug, Clone)]
pub enum EngineCommand {
    ToggleRpc,
    ToggleLock,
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
}

/// Thread-safe handle used by GUI and tray code to communicate with the engine actor.
#[derive(Clone)]
pub struct EngineHandle {
    pub cmd_tx: Sender<EngineCommand>,
    pub snapshot: Arc<RwLock<EngineSnapshot>>,
}

impl EngineHandle {
    /// Sends a command to the engine actor.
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

/// Spawns the presence engine actor thread.
pub fn spawn_engine(
    _config: AppConfig,
    _config_path: PathBuf,
    _detector: Box<dyn WindowDetector>,
    _rpc: Box<dyn RpcClient>,
    _on_update: Option<UpdateCallback>,
) -> (EngineHandle, JoinHandle<()>) {
    let (cmd_tx, cmd_rx) = unbounded();
    let snapshot = Arc::new(RwLock::new(EngineSnapshot {
        rpc_enabled: true,
        ..EngineSnapshot::default()
    }));
    let handle = EngineHandle {
        cmd_tx,
        snapshot: Arc::clone(&snapshot),
    };

    let join = thread::spawn(move || {
        while let Ok(cmd) = cmd_rx.recv() {
            if matches!(cmd, EngineCommand::Shutdown) {
                break;
            }
        }
    });

    (handle, join)
}
