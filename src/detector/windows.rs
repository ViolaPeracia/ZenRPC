//! Native Win32 active foreground window and process detector.

use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, HWND, LPARAM};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId,
};
use windows::core::{BOOL, PWSTR};

use super::{
    ActiveWindow, ForegroundWindow, WindowDetector, WindowsShellKind, classify_windows_shell,
    compute_idle_secs_from_ticks, decode_utf16_lossy, extract_executable_name,
    normalize_window_title,
};

/// Upper bound on UTF-16 code units read from a window title to guard against
/// pathological allocations from misbehaving windows.
const MAX_WINDOW_TITLE_CHARS: usize = 4096;

/// Initial UTF-16 buffer capacity for `QueryFullProcessImageNameW`.
const INITIAL_PATH_CAPACITY: usize = 1024;

/// Maximum UTF-16 buffer capacity for Windows extended-length process paths.
const MAX_PROCESS_PATH_CAPACITY: usize = 32_768;

/// RAII wrapper around an owned Win32 process `HANDLE` that always calls `CloseHandle` on drop.
struct ProcessHandle(HANDLE);

impl ProcessHandle {
    fn open_query_limited(pid: u32) -> Option<Self> {
        if pid == 0 {
            return None;
        }

        // SAFETY: `pid` is non-zero and we request only `PROCESS_QUERY_LIMITED_INFORMATION`
        // without handle inheritance. If `OpenProcess` succeeds with a valid handle,
        // ownership transfers to `ProcessHandle` so `CloseHandle` runs in `Drop`.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        if handle.is_invalid() {
            return None;
        }

        Some(Self(handle))
    }

    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is an exclusively owned valid handle opened by `OpenProcess`
            // and has not been closed previously.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

/// Native Windows implementation of [`WindowDetector`] using Win32 APIs.
#[derive(Debug, Default)]
pub struct WindowsDetector;

impl WindowsDetector {
    /// Creates a new native Windows foreground window detector.
    pub fn new() -> Self {
        Self
    }
}

impl WindowDetector for WindowsDetector {
    fn active_window(&mut self) -> Option<ActiveWindow> {
        match self.poll_foreground() {
            ForegroundWindow::Active(win) => Some(win),
            ForegroundWindow::TransientShell | ForegroundWindow::None => None,
        }
    }

    fn poll_foreground(&mut self) -> ForegroundWindow {
        // SAFETY: `GetForegroundWindow` takes no pointers or preconditions and returns
        // either a foreground `HWND` or a null handle when no window is focused.
        let hwnd = unsafe { GetForegroundWindow() };
        window_state_from_hwnd(hwnd)
    }

    fn idle_secs(&mut self) -> Option<u64> {
        let mut info = LASTINPUTINFO {
            cbSize: u32::try_from(std::mem::size_of::<LASTINPUTINFO>()).ok()?,
            dwTime: 0,
        };
        // SAFETY: `info.cbSize` is initialized to `size_of::<LASTINPUTINFO>()` and
        // `&mut info` is a valid, aligned writable struct pointer for `GetLastInputInfo`.
        let ok = unsafe { GetLastInputInfo(&mut info) }.as_bool();
        if !ok {
            return None;
        }
        // SAFETY: `GetTickCount64` takes no pointers and has no preconditions.
        let now_tick_ms = unsafe { GetTickCount64() };
        Some(compute_idle_secs_from_ticks(now_tick_ms, info.dwTime))
    }
}

struct UwpChildSearch {
    host_pid: u32,
    core_window_pid: Option<u32>,
    first_distinct_pid: Option<u32>,
}

unsafe extern "system" fn uwp_child_enum_proc(child_hwnd: HWND, lparam: LPARAM) -> BOOL {
    if lparam.0 == 0 {
        return BOOL::from(false);
    }
    // SAFETY: `lparam` was constructed from `&mut UwpChildSearch` in `resolve_uwp_child_pid`,
    // which stays alive and unaliased for the synchronous duration of `EnumChildWindows`.
    let state = unsafe { &mut *(lparam.0 as *mut UwpChildSearch) };
    let Some(child_pid) = read_window_pid(child_hwnd) else {
        return BOOL::from(true);
    };
    if child_pid == state.host_pid {
        return BOOL::from(true);
    }

    state.first_distinct_pid.get_or_insert(child_pid);

    if read_window_class(child_hwnd) == "Windows.UI.Core.CoreWindow" {
        state.core_window_pid = Some(child_pid);
        return BOOL::from(false);
    }

    BOOL::from(true)
}

fn resolve_uwp_child_pid(host_hwnd: HWND, host_pid: u32) -> Option<u32> {
    if host_hwnd.is_invalid() || host_pid == 0 {
        return None;
    }
    let mut state = UwpChildSearch {
        host_pid,
        core_window_pid: None,
        first_distinct_pid: None,
    };
    let lparam = LPARAM(&mut state as *mut UwpChildSearch as isize);
    // SAFETY: `host_hwnd` is a valid foreground window handle, `uwp_child_enum_proc`
    // matches `WNDENUMPROC`, and `state` outlives the synchronous `EnumChildWindows` call.
    let _ = unsafe { EnumChildWindows(Some(host_hwnd), Some(uwp_child_enum_proc), lparam) };
    state.core_window_pid.or(state.first_distinct_pid)
}

fn window_state_from_hwnd(hwnd: HWND) -> ForegroundWindow {
    if hwnd.is_invalid() {
        return ForegroundWindow::None;
    }

    let Some(mut pid) = read_window_pid(hwnd) else {
        return ForegroundWindow::None;
    };
    let Some(mut process_name) = process_name_for_pid(pid) else {
        return ForegroundWindow::None;
    };
    if process_name.eq_ignore_ascii_case("ApplicationFrameHost.exe")
        && let Some(child_pid) = resolve_uwp_child_pid(hwnd, pid)
        && let Some(child_name) = process_name_for_pid(child_pid)
    {
        pid = child_pid;
        process_name = child_name;
    }
    let class_name = read_window_class(hwnd);
    match classify_windows_shell(&process_name, &class_name) {
        WindowsShellKind::DesktopOrLock => return ForegroundWindow::None,
        WindowsShellKind::TransientChrome => return ForegroundWindow::TransientShell,
        WindowsShellKind::App => {}
    }
    let title = read_window_title(hwnd);

    ForegroundWindow::Active(ActiveWindow {
        pid,
        process_name,
        title,
    })
}

fn read_window_class(hwnd: HWND) -> String {
    if hwnd.is_invalid() {
        return String::new();
    }

    // Per Win32 WNDCLASSEXW documentation, the maximum class name length is 256 UTF-16 code units.
    let mut class_buf = [0u16; 256];
    // SAFETY: `hwnd` is non-null and `class_buf` is a live mutable UTF-16 slice.
    // `GetClassNameW` writes at most `class_buf.len()` code units (including NUL)
    // and returns the number of code units copied excluding NUL, or 0 on error.
    let copied = unsafe { GetClassNameW(hwnd, &mut class_buf) };
    let Ok(len) = usize::try_from(copied) else {
        return String::new();
    };
    if len == 0 {
        return String::new();
    }

    let used = len.min(class_buf.len());
    decode_utf16_lossy(&class_buf[..used])
}

fn read_window_pid(hwnd: HWND) -> Option<u32> {
    if hwnd.is_invalid() {
        return None;
    }

    let mut pid: u32 = 0;
    // SAFETY: `hwnd` is non-null and `&mut pid` is a valid, aligned writable `u32`
    // for the duration of the call. `GetWindowThreadProcessId` returns 0 if `hwnd`
    // is invalid or has already been destroyed.
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if thread_id == 0 || pid == 0 {
        return None;
    }

    Some(pid)
}

fn read_window_title(hwnd: HWND) -> String {
    if hwnd.is_invalid() {
        return String::new();
    }

    // SAFETY: `hwnd` is non-null; `GetWindowTextLengthW` safely returns 0 if the
    // window has no title or was closed between calls.
    let raw_len = unsafe { GetWindowTextLengthW(hwnd) };
    let Ok(len) = usize::try_from(raw_len) else {
        return String::new();
    };
    if len == 0 {
        return String::new();
    }

    let capped_len = len.min(MAX_WINDOW_TITLE_CHARS);
    // Reserve one extra UTF-16 code unit for the NUL terminator.
    let mut buf = vec![0u16; capped_len + 1];

    // SAFETY: `buf` is a live mutable UTF-16 slice with capacity `capped_len + 1`.
    // `GetWindowTextW` writes at most `buf.len()` code units (including NUL) and
    // returns the number of code units copied excluding NUL, or 0 on error/empty.
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
    let Ok(copied_len) = usize::try_from(copied) else {
        return String::new();
    };
    if copied_len == 0 {
        return String::new();
    }

    let used = copied_len.min(buf.len());
    let decoded = decode_utf16_lossy(&buf[..used]);
    normalize_window_title(&decoded)
}

/// Resolves the executable filename (e.g. `"Code.exe"`) for a given Windows PID.
///
/// Returns `None` if `pid == 0`, access is denied, the process has exited, or the
/// executable image path has no valid filename component.
pub fn process_name_for_pid(pid: u32) -> Option<String> {
    let handle = ProcessHandle::open_query_limited(pid)?;
    let mut buf = vec![0u16; INITIAL_PATH_CAPACITY];

    loop {
        let mut size = u32::try_from(buf.len()).ok()?;
        // SAFETY: `handle.raw()` is a valid process handle opened with
        // `PROCESS_QUERY_LIMITED_INFORMATION`, `buf` is a live mutable UTF-16 buffer
        // of length `size`, and `&mut size` is a valid writable `u32` pointer.
        let result = unsafe {
            QueryFullProcessImageNameW(
                handle.raw(),
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
        };

        match result {
            Ok(()) => {
                let written = usize::try_from(size).ok()?.min(buf.len());
                let full_path = decode_utf16_lossy(&buf[..written]);
                return extract_executable_name(&full_path);
            }
            Err(err)
                if err.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult()
                    && buf.len() < MAX_PROCESS_PATH_CAPACITY =>
            {
                let next_len = buf.len().saturating_mul(2).min(MAX_PROCESS_PATH_CAPACITY);
                buf.resize(next_len, 0);
            }
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_hwnd_returns_none_and_empty_title() {
        let null_hwnd = HWND(std::ptr::null_mut());
        assert_eq!(read_window_pid(null_hwnd), None);
        assert_eq!(read_window_class(null_hwnd), "");
        assert_eq!(read_window_title(null_hwnd), "");
        assert_eq!(window_state_from_hwnd(null_hwnd), ForegroundWindow::None);
    }

    #[test]
    fn invalid_or_zero_pid_returns_none() {
        assert_eq!(process_name_for_pid(0), None);
        assert_eq!(process_name_for_pid(u32::MAX), None);
    }
}
