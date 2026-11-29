//! Platform integration: CLI flags, single-instance guard, Win32 focus, autostart, and file opener.

use std::path::{Path, PathBuf};

/// Selected application launch mode from CLI flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    Gui,
    Minimized,
    Tray,
    Headless,
}

/// Opens a file or directory using the operating system's default handler.
pub fn open_path_externally(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Enables or disables launch-on-login autostart (`--minimized`) for the current user.
pub fn set_autostart(_enabled: bool, _exe_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Checks whether launch-on-login autostart is currently enabled.
pub fn is_autostart_enabled() -> bool {
    false
}

/// Brings a native top-level window handle to the foreground on Windows.
pub fn restore_and_focus_window(_hwnd: isize) {}

/// Resolves the directory containing the current executable.
pub fn current_exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}
