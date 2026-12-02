//! Platform-abstracted active foreground window detection.

use std::path::Path;

#[cfg(windows)]
pub mod windows;

/// Information describing the currently focused desktop window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveWindow {
    pub pid: u32,
    pub process_name: String,
    pub title: String,
}

/// Classification of a foreground window handle for presence tracking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsShellKind {
    /// Normal user application window.
    App,
    /// Transient shell overlay or file chrome (Alt+Tab switcher, Taskbar, Start, Search, Explorer).
    TransientChrome,
    /// Desktop background (`Progman`/`WorkerW`) or Windows lock screen (`LockApp.exe`).
    DesktopOrLock,
}

/// Result of polling the current foreground window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForegroundWindow {
    /// A normal user application window is focused.
    Active(ActiveWindow),
    /// A transient OS shell overlay (Alt+Tab, Start, Taskbar, Explorer) is focused.
    TransientShell,
    /// No app is focused (Desktop, Lock screen, or unavailable handle).
    None,
}

/// Platform detector interface owned by the presence engine actor.
pub trait WindowDetector: Send {
    /// Returns the currently focused window, or `None` when idle or unavailable.
    fn active_window(&mut self) -> Option<ActiveWindow>;

    /// Polls the foreground state, distinguishing transient shell chrome from Desktop/Lock.
    fn poll_foreground(&mut self) -> ForegroundWindow {
        match self.active_window() {
            Some(win) => ForegroundWindow::Active(win),
            None => ForegroundWindow::None,
        }
    }

    /// Returns elapsed seconds since the last user input event, if supported.
    fn idle_secs(&mut self) -> Option<u64> {
        None
    }
}

/// Computes elapsed idle seconds from a 64-bit current tick count and a 32-bit
/// `GetLastInputInfo` tick timestamp, handling 49.7-day `u32` wraparound safely.
pub fn compute_idle_secs_from_ticks(now_tick_ms: u64, last_input_tick_ms: u32) -> u64 {
    let elapsed_ms = (now_tick_ms as u32).wrapping_sub(last_input_tick_ms);
    u64::from(elapsed_ms) / 1000
}

/// Decodes a UTF-16 slice lossily, stopping at the first NUL terminator if present.
///
/// Preserves valid Unicode (including Vietnamese diacritics, CJK, and emoji) and
/// replaces unpaired surrogates with U+FFFD without panicking.
pub fn decode_utf16_lossy(buf: &[u16]) -> String {
    let end = buf.iter().position(|&unit| unit == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Trims leading and trailing whitespace from a decoded window title.
///
/// Empty or whitespace-only titles normalize to `""`.
pub fn normalize_window_title(raw: &str) -> String {
    raw.trim().to_string()
}

/// Extracts the bare executable filename from a Win32, extended-length, NT device,
/// UNC, or POSIX-style image path.
///
/// Returns `None` for empty strings, directory paths ending in a separator,
/// drive prefixes, or special dot components (`.` / `..`).
pub fn extract_executable_name(full_path: &str) -> Option<String> {
    let trimmed = full_path.split('\0').next().unwrap_or("").trim();
    if trimmed.is_empty() || trimmed.ends_with('\\') || trimmed.ends_with('/') {
        return None;
    }

    // Split across both Win32 (`\`) and POSIX (`/`) separators so Win32/NT paths
    // parse identically on Windows and non-Windows hosts.
    let segment = trimmed
        .rsplit(['\\', '/'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;

    if matches!(segment, "." | "..") || (segment.len() == 2 && segment.as_bytes()[1] == b':') {
        return None;
    }

    let file_name = Path::new(segment).file_name()?.to_str()?.trim();
    if file_name.is_empty() {
        None
    } else {
        Some(file_name.to_string())
    }
}

/// Desktop and lock-screen classes/processes that represent true idle rather than transient chrome.
const DESKTOP_SHELL_CLASSES: &[&str] = &["Progman", "WorkerW"];

/// Windows shell host processes that represent transient taskbar/search/explorer
/// chrome rather than user applications.
const TRANSIENT_SHELL_PROCESSES: &[&str] = &[
    "explorer.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "textinputhost.exe",
];

/// Win32 window classes belonging to transient shell overlays (taskbar,
/// system tray overflow, Alt+Tab switcher, and foreground staging).
const TRANSIENT_SHELL_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "MultitaskingViewFrame",
    "XamlExplorerHostIslandWindow",
    "ForegroundStaging",
    "TaskListThumbnailWnd",
];

/// Classifies `(process_name, class_name)` into a user app, transient shell chrome,
/// or true desktop/lock screen (`Progman`/`WorkerW`/`LockApp.exe`).
pub fn classify_windows_shell(process_name: &str, class_name: &str) -> WindowsShellKind {
    let proc_trimmed = process_name.trim();
    let class_trimmed = class_name.trim();

    // Check Desktop/Lock FIRST because `Progman` and `WorkerW` are hosted by `explorer.exe`.
    if DESKTOP_SHELL_CLASSES.contains(&class_trimmed)
        || proc_trimmed.eq_ignore_ascii_case("lockapp.exe")
    {
        return WindowsShellKind::DesktopOrLock;
    }

    if TRANSIENT_SHELL_PROCESSES
        .iter()
        .any(|ignored| proc_trimmed.eq_ignore_ascii_case(ignored))
        || TRANSIENT_SHELL_CLASSES.contains(&class_trimmed)
    {
        return WindowsShellKind::TransientChrome;
    }

    WindowsShellKind::App
}

/// Returns `true` when `(process_name, class_name)` identifies Windows desktop or
/// shell chrome (`explorer.exe`, Start/Search/Lock/Task Switching overlays) that
/// should be ignored rather than broadcast as a Discord activity.
pub fn is_ignored_windows_shell(process_name: &str, class_name: &str) -> bool {
    classify_windows_shell(process_name, class_name) != WindowsShellKind::App
}

#[cfg(not(windows))]
struct NoopDetector;

#[cfg(not(windows))]
impl WindowDetector for NoopDetector {
    fn active_window(&mut self) -> Option<ActiveWindow> {
        None
    }
}

/// Constructs the default platform-native window detector.
pub fn default_detector() -> Box<dyn WindowDetector> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsDetector::new())
    }
    #[cfg(not(windows))]
    {
        Box::new(NoopDetector)
    }
}
