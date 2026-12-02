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

/// Platform detector interface owned by the presence engine actor.
pub trait WindowDetector: Send {
    /// Returns the currently focused window, or `None` when idle or unavailable.
    fn active_window(&mut self) -> Option<ActiveWindow>;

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

/// Windows shell host processes that represent desktop/taskbar/search/lock-screen
/// chrome rather than user applications.
const IGNORED_WINDOWS_SHELL_PROCESSES: &[&str] = &[
    "explorer.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "lockapp.exe",
    "textinputhost.exe",
];

/// Win32 window classes belonging to Windows shell overlays (desktop, taskbar,
/// system tray overflow, Alt+Tab switcher, and foreground staging).
const IGNORED_WINDOWS_SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "MultitaskingViewFrame",
    "XamlExplorerHostIslandWindow",
    "ForegroundStaging",
    "TaskListThumbnailWnd",
];

/// Returns `true` when `(process_name, class_name)` identifies Windows desktop or
/// shell chrome (`explorer.exe`, Start/Search/Lock/Task Switching overlays) that
/// should be ignored rather than broadcast as a Discord activity.
pub fn is_ignored_windows_shell(process_name: &str, class_name: &str) -> bool {
    let proc_trimmed = process_name.trim();
    if IGNORED_WINDOWS_SHELL_PROCESSES
        .iter()
        .any(|ignored| proc_trimmed.eq_ignore_ascii_case(ignored))
    {
        return true;
    }

    let class_trimmed = class_name.trim();
    IGNORED_WINDOWS_SHELL_CLASSES.contains(&class_trimmed)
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
