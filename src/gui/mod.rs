//! Native eframe/egui desktop dashboard (implemented in R3.2).

use std::path::PathBuf;

use crossbeam_channel::Receiver;

use crate::config::AppConfig;
use crate::engine::EngineHandle;
use crate::tray::UiCommand;

/// Launches the native egui/eframe dashboard.
pub fn run_gui(
    _start_minimized: bool,
    _initial_config: AppConfig,
    _config_path: PathBuf,
    _engine: EngineHandle,
    _ui_rx: Receiver<UiCommand>,
) -> Result<(), String> {
    Ok(())
}
