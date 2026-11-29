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
