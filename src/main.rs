#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use clap::Parser;
use crossbeam_channel::{Sender, unbounded};
use tracing_subscriber::EnvFilter;

use zenrpc::config::{AppConfig, load_config, resolve_config_path};
use zenrpc::detector::default_detector;
use zenrpc::engine::{EngineCommand, spawn_engine};
use zenrpc::platform::{
    CliArgs, LaunchMode, SingleInstanceGuard, SingleInstanceStatus, attach_parent_console,
};
use zenrpc::rpc::DiscordRpcClient;
use zenrpc::tray::{UiCommand, run_tray_only_loop};

static HEADLESS_SHUTDOWN_TX: OnceLock<Mutex<Option<Sender<EngineCommand>>>> = OnceLock::new();
static HEADLESS_SHUTDOWN_SENT: AtomicBool = AtomicBool::new(false);

fn init_logging() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("zenrpc=info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .compact()
        .with_target(false)
        .try_init();
}

fn current_exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn trigger_headless_shutdown() {
    if HEADLESS_SHUTDOWN_SENT.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(lock) = HEADLESS_SHUTDOWN_TX.get()
        && let Ok(guard) = lock.lock()
        && let Some(tx) = guard.as_ref()
    {
        let _ = tx.send(EngineCommand::Shutdown);
    }
}

#[cfg(windows)]
unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> windows::core::BOOL {
    use windows::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
    };

    match ctrl_type {
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
        | CTRL_SHUTDOWN_EVENT => {
            trigger_headless_shutdown();
            windows::core::BOOL::from(true)
        }
        _ => windows::core::BOOL::from(false),
    }
}

#[cfg(windows)]
struct ConsoleCtrlGuard;

#[cfg(windows)]
impl ConsoleCtrlGuard {
    fn install() -> Self {
        use windows::Win32::System::Console::SetConsoleCtrlHandler;

        // SAFETY: `console_ctrl_handler` matches the Win32 `PHANDLER_ROUTINE` ABI, uses only
        // thread-safe atomics/channels, and is unregistered on Drop before process exit.
        if let Err(err) = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), true) } {
            tracing::warn!(error = %err, "failed to install Windows console Ctrl handler");
        }
        Self
    }
}

#[cfg(windows)]
impl Drop for ConsoleCtrlGuard {
    fn drop(&mut self) {
        use windows::Win32::System::Console::SetConsoleCtrlHandler;

        // SAFETY: Unregisters the exact handler previously passed to `SetConsoleCtrlHandler`.
        let _ = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), false) };
    }
}

fn run_headless(shutdown_tx: Sender<EngineCommand>, engine_join: std::thread::JoinHandle<()>) {
    HEADLESS_SHUTDOWN_SENT.store(false, Ordering::SeqCst);
    let slot = HEADLESS_SHUTDOWN_TX.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(shutdown_tx);
    }

    #[cfg(windows)]
    let _ctrl_guard = ConsoleCtrlGuard::install();

    tracing::info!("running in headless mode; press Ctrl+C to stop");
    if let Err(err) = engine_join.join() {
        tracing::error!(?err, "presence engine thread terminated unexpectedly");
    }

    if let Ok(mut guard) = slot.lock() {
        *guard = None;
    }
}

fn main() -> ExitCode {
    // Attach to parent terminal before clap parses so `--help`, `--version`, and `--headless`
    // print cleanly even in release builds using `windows_subsystem = "windows"`.
    attach_parent_console();

    let cli = CliArgs::parse();
    let mode = cli.mode();
    init_logging();

    let exe_dir = current_exe_dir();
    let config_path = resolve_config_path(cli.config.as_deref(), &exe_dir);
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        ?mode,
        config = %config_path.display(),
        "starting ZenRPC"
    );

    let cfg = match load_config(&config_path) {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::error!(
                path = %config_path.display(),
                error = %err,
                "failed to load configuration"
            );
            match mode {
                LaunchMode::Headless | LaunchMode::Tray => {
                    eprintln!("Error loading config '{}': {err}", config_path.display());
                    return ExitCode::FAILURE;
                }
                LaunchMode::Gui | LaunchMode::Minimized => {
                    // Never overwrite a corrupt config.json on disk; fall back to defaults in memory.
                    AppConfig::default()
                }
            }
        }
    };

    let (ui_tx, ui_rx) = unbounded::<UiCommand>();

    let _instance_guard = match mode {
        LaunchMode::Gui | LaunchMode::Minimized | LaunchMode::Tray => {
            let wake_tx =
                matches!(mode, LaunchMode::Gui | LaunchMode::Minimized).then(|| ui_tx.clone());
            match SingleInstanceGuard::acquire(&config_path, wake_tx) {
                Ok(SingleInstanceStatus::Acquired(guard)) => Some(guard),
                Ok(SingleInstanceStatus::AlreadyRunning) => {
                    tracing::info!(
                        config = %config_path.display(),
                        "ZenRPC is already running for this config; signaled existing instance"
                    );
                    return ExitCode::SUCCESS;
                }
                Err(err) => {
                    tracing::warn!(error = %err, "single-instance guard unavailable; continuing");
                    None
                }
            }
        }
        LaunchMode::Headless => None,
    };

    let (engine, engine_join) = spawn_engine(
        cfg.clone(),
        config_path.clone(),
        default_detector(),
        Box::new(DiscordRpcClient::new()),
        None,
    );

    let run_result = match mode {
        LaunchMode::Headless => {
            run_headless(engine.cmd_tx.clone(), engine_join);
            return ExitCode::SUCCESS;
        }
        LaunchMode::Tray => run_tray_only_loop(engine.clone(), config_path),
        LaunchMode::Gui | LaunchMode::Minimized => zenrpc::gui::run_gui(
            mode == LaunchMode::Minimized,
            cfg,
            config_path,
            engine.clone(),
            ui_tx,
            ui_rx,
        ),
    };

    let _ = engine.send(EngineCommand::Shutdown);
    if let Err(err) = engine_join.join() {
        tracing::error!(?err, "presence engine thread panicked during shutdown");
    }

    if let Err(err) = run_result {
        tracing::error!(error = %err, "ZenRPC exited with error");
        eprintln!("ZenRPC error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
