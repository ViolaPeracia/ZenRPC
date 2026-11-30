#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use clap::Parser;
use crossbeam_channel::{Sender, unbounded};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use zenrpc::config::{AppConfig, load_config, logs_dir_for_config, resolve_config_path};
use zenrpc::detector::default_detector;
use zenrpc::engine::{EngineCommand, UpdateCallback, spawn_engine};
use zenrpc::gui::{GuiLaunchOptions, RepaintSlot};
use zenrpc::logging::{DEFAULT_LOG_BACKUP_COUNT, DEFAULT_LOG_MAX_BYTES, RotatingFileWriter};
use zenrpc::platform::{
    CliArgs, LaunchMode, SingleInstanceGuard, SingleInstanceStatus, attach_parent_console,
    canonicalize_config_path, current_exe_dir,
};
use zenrpc::rpc::DiscordRpcClient;
use zenrpc::tray::{UiCommand, run_tray_only_loop};

struct CtrlShutdownTargets {
    engine_tx: Sender<EngineCommand>,
    ui_tx: Option<Sender<UiCommand>>,
}

static CTRL_SHUTDOWN_TARGETS: OnceLock<Mutex<Option<CtrlShutdownTargets>>> = OnceLock::new();
static CTRL_SHUTDOWN_SENT: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_COMPLETE: AtomicBool = AtomicBool::new(false);

fn init_logging(log_to_file: bool, logs_dir: &Path) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("zenrpc=info"));
    let console_layer = tracing_subscriber::fmt::layer()
        .compact()
        .with_target(false);

    let (file_writer, file_open_err) = if log_to_file {
        match RotatingFileWriter::open(
            logs_dir,
            "zenrpc.log",
            DEFAULT_LOG_MAX_BYTES,
            DEFAULT_LOG_BACKUP_COUNT,
        ) {
            Ok(writer) => (Some(writer), None),
            Err(err) => (None, Some(err)),
        }
    } else {
        (None, None)
    };

    let file_layer = file_writer.map(|writer| {
        tracing_subscriber::fmt::layer()
            .compact()
            .with_target(false)
            .with_ansi(false)
            .with_writer(writer)
    });

    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(console_layer)
        .with(file_layer)
        .try_init();

    if let Some(err) = file_open_err {
        tracing::warn!(
            dir = %logs_dir.display(),
            error = %err,
            "failed to open rotating log file; continuing with console logging only"
        );
    }
}

fn trigger_console_shutdown() {
    if CTRL_SHUTDOWN_SENT.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(lock) = CTRL_SHUTDOWN_TARGETS.get()
        && let Ok(guard) = lock.lock()
        && let Some(targets) = guard.as_ref()
    {
        if let Some(ui_tx) = &targets.ui_tx {
            let _ = ui_tx.send(UiCommand::Quit);
        }
        let _ = targets.engine_tx.send(EngineCommand::Shutdown);
    }
}

#[cfg(windows)]
unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> windows::core::BOOL {
    use windows::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
    };

    match ctrl_type {
        CTRL_C_EVENT | CTRL_BREAK_EVENT => {
            trigger_console_shutdown();
            windows::core::BOOL::from(true)
        }
        CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT => {
            trigger_console_shutdown();
            // Briefly wait for the engine/tray cleanup to clear Discord presence before Windows
            // terminates the process.
            let deadline = Instant::now() + Duration::from_secs(1);
            while !SHUTDOWN_COMPLETE.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            windows::core::BOOL::from(true)
        }
        _ => windows::core::BOOL::from(false),
    }
}

#[cfg(windows)]
struct ConsoleCtrlGuard;

#[cfg(windows)]
impl ConsoleCtrlGuard {
    fn install(engine_tx: Sender<EngineCommand>, ui_tx: Option<Sender<UiCommand>>) -> Self {
        use windows::Win32::System::Console::SetConsoleCtrlHandler;

        CTRL_SHUTDOWN_SENT.store(false, Ordering::SeqCst);
        SHUTDOWN_COMPLETE.store(false, Ordering::Release);
        let slot = CTRL_SHUTDOWN_TARGETS.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(CtrlShutdownTargets { engine_tx, ui_tx });
        }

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

        SHUTDOWN_COMPLETE.store(true, Ordering::Release);
        if let Some(slot) = CTRL_SHUTDOWN_TARGETS.get()
            && let Ok(mut guard) = slot.lock()
        {
            *guard = None;
        }
        // SAFETY: Unregisters the exact handler previously passed to `SetConsoleCtrlHandler`.
        let _ = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), false) };
    }
}

fn build_repaint_callback(repaint_slot: &RepaintSlot) -> UpdateCallback {
    let slot = Arc::clone(repaint_slot);
    Arc::new(move || {
        if let Ok(guard) = slot.lock()
            && let Some(ctx) = guard.as_ref()
        {
            ctx.request_repaint();
        }
    })
}

fn main() -> ExitCode {
    // Attach to parent terminal before clap parses so `--help`, `--version`, and `--headless`
    // print cleanly even in release builds using `windows_subsystem = "windows"`.
    attach_parent_console();

    let cli = CliArgs::parse();
    let mode = cli.mode();

    let exe_dir = current_exe_dir();
    let custom_config_override = cli.config.as_deref().map(canonicalize_config_path);
    let config_path = resolve_config_path(custom_config_override.as_deref(), &exe_dir);

    let (cfg, raw_config_error, startup_config_error) = match load_config(&config_path) {
        Ok(cfg) => (cfg, None, None),
        Err(err) => {
            let err_str = err.to_string();
            match mode {
                LaunchMode::Headless | LaunchMode::Tray => {
                    init_logging(false, &logs_dir_for_config(&config_path));
                    tracing::error!(
                        path = %config_path.display(),
                        error = %err_str,
                        "failed to load configuration"
                    );
                    eprintln!(
                        "Error loading config '{}': {err_str}",
                        config_path.display()
                    );
                    return ExitCode::FAILURE;
                }
                LaunchMode::Gui | LaunchMode::Minimized => {
                    // Never overwrite a corrupt config.json on disk; fall back to defaults in
                    // memory and surface the exact error in the GUI immediately.
                    (
                        AppConfig::default(),
                        Some(err_str.clone()),
                        Some(format!(
                            "Could not load '{}': {err_str}. Using defaults without overwriting the file.",
                            config_path.display()
                        )),
                    )
                }
            }
        }
    };

    let logs_dir = logs_dir_for_config(&config_path);
    init_logging(cfg.log_to_file, &logs_dir);
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        ?mode,
        config = %config_path.display(),
        log_to_file = cfg.log_to_file,
        "starting ZenRPC"
    );
    if let Some(err_str) = raw_config_error {
        tracing::error!(
            path = %config_path.display(),
            error = %err_str,
            "failed to load configuration"
        );
    }

    let (ui_tx, ui_rx) = unbounded::<UiCommand>();
    let repaint_slot: RepaintSlot = Arc::new(Mutex::new(None));
    let on_update = matches!(mode, LaunchMode::Gui | LaunchMode::Minimized)
        .then(|| build_repaint_callback(&repaint_slot));

    // Enforce single-instance per config path consistently across ALL launch modes so two
    // engines never fight over the same Discord IPC pipe or config.json.
    let wake_tx = matches!(mode, LaunchMode::Gui | LaunchMode::Minimized).then(|| ui_tx.clone());
    let _instance_guard = match SingleInstanceGuard::acquire(
        &config_path,
        wake_tx,
        on_update.clone(),
    ) {
        Ok(SingleInstanceStatus::Acquired(guard)) => Some(guard),
        Ok(SingleInstanceStatus::AlreadyRunning { signaled_gui }) => {
            if signaled_gui {
                tracing::info!(
                    config = %config_path.display(),
                    "ZenRPC is already running for this config; brought existing dashboard to front"
                );
            } else {
                let msg = format!(
                    "ZenRPC is already running for '{}' in tray or headless mode. Exit the running instance before starting another mode.",
                    config_path.display()
                );
                tracing::info!("{msg}");
                eprintln!("{msg}");
            }
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            tracing::warn!(error = %err, "single-instance guard unavailable; continuing");
            None
        }
    };

    let (engine, engine_join) = spawn_engine(
        cfg.clone(),
        config_path.clone(),
        default_detector(),
        Box::new(DiscordRpcClient::new()),
        on_update,
    );

    let run_result = match mode {
        LaunchMode::Headless => {
            #[cfg(windows)]
            let _ctrl_guard = ConsoleCtrlGuard::install(engine.cmd_tx.clone(), None);

            tracing::info!("running in headless mode; press Ctrl+C to stop");
            let res = engine_join
                .join()
                .map_err(|_| "presence engine thread terminated unexpectedly".to_string());
            SHUTDOWN_COMPLETE.store(true, Ordering::Release);
            return match res {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    tracing::error!(error = %err, "headless mode exited with error");
                    ExitCode::FAILURE
                }
            };
        }
        LaunchMode::Tray => {
            #[cfg(windows)]
            let _ctrl_guard = ConsoleCtrlGuard::install(engine.cmd_tx.clone(), Some(ui_tx.clone()));

            let res = run_tray_only_loop(engine.clone(), config_path, ui_tx, ui_rx);
            let _ = engine.send(EngineCommand::Shutdown);
            if let Err(err) = engine_join.join() {
                tracing::error!(?err, "presence engine thread panicked during shutdown");
            }
            SHUTDOWN_COMPLETE.store(true, Ordering::Release);
            res
        }
        LaunchMode::Gui | LaunchMode::Minimized => {
            let res = zenrpc::gui::run_gui(GuiLaunchOptions {
                start_minimized: mode == LaunchMode::Minimized,
                initial_config: cfg,
                config_path,
                custom_config_override,
                startup_config_error,
                engine: engine.clone(),
                ui_tx,
                ui_rx,
                repaint_slot,
            });
            let _ = engine.send(EngineCommand::Shutdown);
            if let Err(err) = engine_join.join() {
                tracing::error!(?err, "presence engine thread panicked during shutdown");
            }
            res
        }
    };

    if let Err(err) = run_result {
        tracing::error!(error = %err, "ZenRPC exited with error");
        eprintln!("ZenRPC error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
