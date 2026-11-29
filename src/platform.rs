//! Platform integration: CLI flags, single-instance guard, Win32 focus, autostart, and file opener.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::Parser;
use crossbeam_channel::Sender;

use crate::tray::UiCommand;

/// Selected application launch mode from CLI flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    Gui,
    Minimized,
    Tray,
    Headless,
}

/// Command-line arguments for ZenRPC.
#[derive(Debug, Clone, PartialEq, Eq, Parser)]
#[command(
    name = "zenrpc",
    version,
    about = "Lightweight desktop utility broadcasting active window context to Discord Rich Presence"
)]
pub struct CliArgs {
    /// Launch the native Dashboard alongside the system tray (default).
    #[arg(long, group = "launch_mode")]
    pub gui: bool,

    /// Start the Dashboard hidden in the system tray.
    #[arg(long, group = "launch_mode")]
    pub minimized: bool,

    /// Run in pure system-tray mode without initializing the GUI.
    #[arg(long, group = "launch_mode")]
    pub tray: bool,

    /// Run as a pure background daemon without GUI or system tray.
    #[arg(long, group = "launch_mode")]
    pub headless: bool,

    /// Use a custom configuration file path instead of the default location.
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,
}

impl CliArgs {
    /// Returns the resolved launch mode, defaulting to [`LaunchMode::Gui`].
    pub fn mode(&self) -> LaunchMode {
        if self.minimized {
            LaunchMode::Minimized
        } else if self.tray {
            LaunchMode::Tray
        } else if self.headless {
            LaunchMode::Headless
        } else {
            LaunchMode::Gui
        }
    }
}

/// Parses CLI arguments from an arbitrary iterator (for deterministic testing).
pub fn parse_cli_from<I, T>(iter: I) -> Result<CliArgs, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    CliArgs::try_parse_from(iter)
}

/// Best-effort attaches stdout/stderr to the parent terminal console on Windows.
///
/// Useful when built with `windows_subsystem = "windows"` so `--help` and `--headless`
/// still print output when launched from an existing console.
pub fn attach_parent_console() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // SAFETY: `ATTACH_PARENT_PROCESS` is a sentinel PID accepted by `AttachConsole`.
        // Failure (e.g. when launched from Explorer with no parent console) is benign.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

/// Strips the Windows verbatim path prefix (`\\?\`) if present.
fn strip_verbatim_prefix(path: &Path) -> String {
    let raw = path.to_string_lossy();
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string()
}

/// Resolves a `--config` override path into a canonical absolute path (stripping `\\?\`)
/// so Windows autostart commands work reliably regardless of login working directory.
pub fn canonicalize_config_path(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        return PathBuf::new();
    }
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| {
        if let (Some(parent), Some(file_name)) = (path.parent(), path.file_name())
            && !parent.as_os_str().is_empty()
            && let Ok(canon_parent) = std::fs::canonicalize(parent)
        {
            return canon_parent.join(file_name);
        }
        if path.is_relative()
            && let Ok(cwd) = std::env::current_dir()
        {
            let joined = cwd.join(path);
            if let Ok(canon) = std::fs::canonicalize(&joined) {
                return canon;
            }
            if let (Some(parent), Some(file_name)) = (joined.parent(), joined.file_name())
                && let Ok(canon_parent) = std::fs::canonicalize(parent)
            {
                return canon_parent.join(file_name);
            }
            return joined;
        }
        path.to_path_buf()
    });
    PathBuf::from(strip_verbatim_prefix(&resolved))
}

/// Formats the Windows Run-key command line (`"<exe_path>" --minimized [--config "<path>"]`)
/// with safe quoting, converting relative `--config` paths to absolute paths.
pub fn format_autostart_command(exe_path: &Path, custom_config: Option<&Path>) -> String {
    let cleaned_exe = strip_verbatim_prefix(exe_path);
    match custom_config {
        Some(cfg_path) if !cfg_path.as_os_str().is_empty() => {
            let abs_cfg = if cfg_path.is_relative() {
                canonicalize_config_path(cfg_path)
            } else {
                PathBuf::from(strip_verbatim_prefix(cfg_path))
            };
            let cleaned_cfg = strip_verbatim_prefix(&abs_cfg);
            format!("\"{cleaned_exe}\" --minimized --config \"{cleaned_cfg}\"")
        }
        _ => format!("\"{cleaned_exe}\" --minimized"),
    }
}

/// Deterministic FNV-1a 64-bit hash used to scope single-instance Win32 object names.
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn normalized_config_hash(config_path: &Path) -> u64 {
    let resolved = std::fs::canonicalize(config_path).unwrap_or_else(|_| {
        if let Some(parent) = config_path.parent()
            && let Some(file_name) = config_path.file_name()
            && let Ok(canon_parent) = std::fs::canonicalize(parent)
        {
            return canon_parent.join(file_name);
        }
        config_path.to_path_buf()
    });

    let raw = resolved.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);

    #[cfg(windows)]
    let normalized = stripped.replace('/', "\\").to_ascii_lowercase();
    #[cfg(not(windows))]
    let normalized = stripped.to_string();

    fnv1a_64(normalized.as_bytes())
}

/// Computes the deterministic session-local mutex name scoped to a resolved config path.
pub fn mutex_name_for_config(config_path: &Path) -> String {
    format!(
        "Local\\ZenRPC_Mutex_{:016x}",
        normalized_config_hash(config_path)
    )
}

/// Computes the deterministic session-local wake-event name scoped to a resolved config path.
pub fn wake_event_name_for_config(config_path: &Path) -> String {
    format!(
        "Local\\ZenRPC_Wake_{:016x}",
        normalized_config_hash(config_path)
    )
}

/// Result of attempting to acquire the single-instance lock for a config path.
pub enum SingleInstanceStatus {
    Acquired(SingleInstanceGuard),
    /// Another instance is already running for this config path.
    /// `signaled_gui` is `true` when the primary instance accepted a dashboard wake signal.
    AlreadyRunning {
        signaled_gui: bool,
    },
}

/// Optional callback invoked when another instance signals the wake event.
pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

/// RAII guard holding the per-config single-instance mutex and optional wake-up listener.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    _inner: win32::WinSingleInstance,
}

impl SingleInstanceGuard {
    /// Attempts to acquire the single-instance mutex scoped to `config_path`.
    ///
    /// If another ZenRPC instance is already running for the same config path, attempts
    /// to signal its wake event (when running in GUI mode) and returns
    /// [`SingleInstanceStatus::AlreadyRunning`].
    pub fn acquire(
        config_path: &Path,
        wake_tx: Option<Sender<UiCommand>>,
        on_wake: Option<WakeCallback>,
    ) -> Result<SingleInstanceStatus, String> {
        #[cfg(windows)]
        {
            match win32::WinSingleInstance::acquire(config_path, wake_tx, on_wake)? {
                win32::AcquireResult::Acquired(_inner) => {
                    Ok(SingleInstanceStatus::Acquired(Self { _inner }))
                }
                win32::AcquireResult::AlreadyRunning { signaled_gui } => {
                    Ok(SingleInstanceStatus::AlreadyRunning { signaled_gui })
                }
            }
        }

        #[cfg(not(windows))]
        {
            let _ = (config_path, wake_tx, on_wake);
            Ok(SingleInstanceStatus::Acquired(Self {}))
        }
    }
}

/// Opens a file or directory using the operating system's default handler.
pub fn open_path_externally(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("Cannot open an empty path".to_string());
    }
    open::that(path).map_err(|err| format!("Failed to open '{}': {err}", path.display()))
}

/// Opens an HTTPS URL in the user's default browser.
pub fn open_https_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") || trimmed.chars().any(char::is_control) {
        return Err("Only clean https:// URLs can be opened externally.".to_string());
    }
    open::that(trimmed).map_err(|err| format!("Failed to open browser: {err}"))
}

/// Enables or disables launch-on-login autostart (`--minimized`) for the current user.
///
/// When `custom_config` is `Some`, preserves `--config "<path>"` in the HKCU Run value.
pub fn set_autostart(
    enabled: bool,
    exe_path: &Path,
    custom_config: Option<&Path>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::set_autostart(enabled, exe_path, custom_config)
    }

    #[cfg(not(windows))]
    {
        let _ = (enabled, exe_path, custom_config);
        Err("Autostart is only implemented on Windows in v1.0.0-rust".to_string())
    }
}

/// Checks whether launch-on-login autostart is currently enabled.
pub fn is_autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        win32::is_autostart_enabled()
    }

    #[cfg(not(windows))]
    {
        false
    }
}

/// Reads the raw Windows Run-key command string for ZenRPC, if present.
pub fn read_autostart_command() -> Option<String> {
    #[cfg(windows)]
    {
        win32::read_autostart_command()
    }

    #[cfg(not(windows))]
    {
        None
    }
}

/// Restores the Windows Run-key command to a previously captured value (or deletes it if `None`).
///
/// Used to roll back Registry modifications if persisting `config.json` fails afterward.
pub fn restore_autostart_command(previous: Option<&str>) -> Result<(), String> {
    #[cfg(windows)]
    {
        win32::restore_autostart_command(previous)
    }

    #[cfg(not(windows))]
    {
        let _ = previous;
        Ok(())
    }
}

/// Brings a native top-level window handle to the foreground on Windows.
pub fn restore_and_focus_window(hwnd: isize) {
    #[cfg(windows)]
    win32::restore_and_focus_window(hwnd);

    #[cfg(not(windows))]
    {
        let _ = hwnd;
    }
}

/// Finds this process's top-level window matching `title` and brings it to the foreground.
pub fn restore_and_focus_own_window(title: &str) {
    #[cfg(windows)]
    win32::restore_and_focus_own_window(title);

    #[cfg(not(windows))]
    {
        let _ = title;
    }
}

/// Finds this process's top-level window matching `title` and hides it (used for `--minimized`
/// startup on Windows where `winit`/`eframe` may show the viewport after initial creation).
pub fn hide_own_window(title: &str) -> bool {
    #[cfg(windows)]
    {
        win32::hide_own_window(title)
    }

    #[cfg(not(windows))]
    {
        let _ = title;
        false
    }
}

/// Resolves the directory containing the current executable.
pub fn current_exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;
    use std::path::Path;
    use std::thread::{self, JoinHandle};

    use crossbeam_channel::Sender;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError,
        HANDLE, HWND, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW,
    };
    use windows::Win32::System::Threading::{
        AttachThreadInput, CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, GetCurrentThreadId,
        INFINITE, OpenEventW, SetEvent, WaitForMultipleObjects,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, FindWindowW, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
        IsWindow, IsWindowVisible, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    };
    use windows::core::PCWSTR;

    use super::{
        WakeCallback, format_autostart_command, mutex_name_for_config, wake_event_name_for_config,
    };
    use crate::tray::UiCommand;

    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_VALUE_NAME: &str = "ZenRPC";

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct OwnedHandle(HANDLE);

    impl OwnedHandle {
        fn raw(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: `self.0` is an exclusively owned valid Win32 kernel handle
                // closed once on drop.
                let _ = unsafe { CloseHandle(self.0) };
            }
        }
    }

    struct OwnedRegKey(HKEY);

    impl Drop for OwnedRegKey {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: `self.0` was opened or created by `RegOpenKeyExW`/`RegCreateKeyExW`
                // and is closed once on drop.
                let _ = unsafe { RegCloseKey(self.0) };
            }
        }
    }

    struct ThreadInputAttachment {
        from: u32,
        to: u32,
        attached: bool,
    }

    impl ThreadInputAttachment {
        fn attach(from: u32, to: u32) -> Self {
            if from == 0 || to == 0 || from == to {
                return Self {
                    from,
                    to,
                    attached: false,
                };
            }
            // SAFETY: Both thread IDs are non-zero distinct Win32 thread IDs.
            // `Drop` guarantees a matching detach whenever `attached` is true.
            let attached = unsafe { AttachThreadInput(from, to, true) }.as_bool();
            Self { from, to, attached }
        }
    }

    impl Drop for ThreadInputAttachment {
        fn drop(&mut self) {
            if self.attached {
                // SAFETY: Matches the prior successful `AttachThreadInput(from, to, true)`.
                let _ = unsafe { AttachThreadInput(self.from, self.to, false) };
            }
        }
    }

    pub(super) enum AcquireResult {
        Acquired(WinSingleInstance),
        AlreadyRunning { signaled_gui: bool },
    }

    pub(super) struct WinSingleInstance {
        listener: Option<JoinHandle<()>>,
        stop_event: Option<OwnedHandle>,
        _wake_event: Option<OwnedHandle>,
        _mutex: OwnedHandle,
    }

    impl WinSingleInstance {
        pub(super) fn acquire(
            config_path: &Path,
            wake_tx: Option<Sender<UiCommand>>,
            on_wake: Option<WakeCallback>,
        ) -> Result<AcquireResult, String> {
            let mutex_wide = to_wide_null(&mutex_name_for_config(config_path));
            let wake_wide = to_wide_null(&wake_event_name_for_config(config_path));

            // SAFETY: `mutex_wide` is a NUL-terminated UTF-16 string valid for the call.
            // Ownership of the returned handle immediately transfers to `OwnedHandle`.
            let raw_mutex = unsafe { CreateMutexW(None, false, PCWSTR(mutex_wide.as_ptr())) }
                .map_err(|err| format!("CreateMutexW failed: {err}"))?;
            // SAFETY: Immediately queries thread-local error state set by `CreateMutexW`.
            let last_err = unsafe { GetLastError() };
            let mutex = OwnedHandle(raw_mutex);

            if last_err == ERROR_ALREADY_EXISTS {
                let signaled_gui = signal_existing_instance(&wake_wide);
                return Ok(AcquireResult::AlreadyRunning { signaled_gui });
            }

            let mut wake_event: Option<OwnedHandle> = None;
            let mut stop_event: Option<OwnedHandle> = None;
            let mut listener: Option<JoinHandle<()>> = None;

            if let Some(tx) = wake_tx {
                // SAFETY: `wake_wide` is NUL-terminated UTF-16; handle is owned by `OwnedHandle`.
                let created_wake =
                    unsafe { CreateEventW(None, false, false, PCWSTR(wake_wide.as_ptr())) }
                        .ok()
                        .filter(|h| !h.is_invalid())
                        .map(OwnedHandle);

                // SAFETY: Creating an unnamed manual-reset event takes no string pointer;
                // returned handle is owned by `OwnedHandle`.
                let created_stop = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
                    .ok()
                    .filter(|h| !h.is_invalid())
                    .map(OwnedHandle);

                if let (Some(w_ev), Some(s_ev)) = (created_wake, created_stop) {
                    let stop_raw = s_ev.raw().0 as usize;
                    let wake_raw = w_ev.raw().0 as usize;

                    let join = thread::Builder::new()
                        .name("zenrpc-instance-wake".to_string())
                        .spawn(move || {
                            let handles = [
                                HANDLE(stop_raw as *mut c_void),
                                HANDLE(wake_raw as *mut c_void),
                            ];
                            loop {
                                // SAFETY: Both handles remain live until `WinSingleInstance::drop`
                                // signals `stop_event` and joins this thread before closing them.
                                let waited =
                                    unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                                if waited == WAIT_OBJECT_0 {
                                    break;
                                } else if waited.0 == WAIT_OBJECT_0.0 + 1 {
                                    if tx.send(UiCommand::ShowWindow).is_err() {
                                        break;
                                    }
                                    if let Some(cb) = &on_wake {
                                        cb();
                                    }
                                } else {
                                    break;
                                }
                            }
                        })
                        .ok();

                    if join.is_some() {
                        listener = join;
                        stop_event = Some(s_ev);
                        wake_event = Some(w_ev);
                    }
                }
            }

            Ok(AcquireResult::Acquired(Self {
                listener,
                stop_event,
                _wake_event: wake_event,
                _mutex: mutex,
            }))
        }
    }

    impl Drop for WinSingleInstance {
        fn drop(&mut self) {
            if let Some(stop) = &self.stop_event {
                // SAFETY: `stop` is a valid manual-reset event handle still owned by `self`.
                let _ = unsafe { SetEvent(stop.raw()) };
            }
            if let Some(join) = self.listener.take() {
                let _ = join.join();
            }
            // `_wake_event`, `stop_event`, and `_mutex` drop after the listener thread exits.
        }
    }

    fn signal_existing_instance(wake_wide: &[u16]) -> bool {
        // SAFETY: `wake_wide` is a NUL-terminated UTF-16 string; if the primary instance
        // created the named event, we signal it and close the handle via `OwnedHandle`.
        if let Ok(raw) =
            unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wake_wide.as_ptr())) }
            && !raw.is_invalid()
        {
            let ev = OwnedHandle(raw);
            // SAFETY: `ev` is a valid event handle opened with `EVENT_MODIFY_STATE`.
            let _ = unsafe { SetEvent(ev.raw()) };
            return true;
        }
        false
    }

    fn find_own_window(title: &str) -> Option<HWND> {
        if title.is_empty() || title.contains('\0') {
            return None;
        }
        let title_wide = to_wide_null(title);
        // SAFETY: `title_wide` is a NUL-terminated UTF-16 string valid for the call.
        let hwnd = unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title_wide.as_ptr())) }.ok()?;
        if hwnd.is_invalid() {
            return None;
        }
        let mut owner_pid = 0u32;
        // SAFETY: `hwnd` is non-null and `&mut owner_pid` is valid writable memory.
        let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner_pid)) };
        (owner_pid == std::process::id()).then_some(hwnd)
    }

    pub(super) fn restore_and_focus_own_window(title: &str) {
        if let Some(hwnd) = find_own_window(title) {
            restore_and_focus_window(hwnd.0 as isize);
        }
    }

    pub(super) fn hide_own_window(title: &str) -> bool {
        let Some(hwnd) = find_own_window(title) else {
            return false;
        };
        // SAFETY: `hwnd` was returned by `FindWindowW` and verified to belong to this process.
        if unsafe { IsWindowVisible(hwnd) }.as_bool() {
            // SAFETY: `hwnd` is a valid window owned by this process.
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            return true;
        }
        false
    }

    pub(super) fn restore_and_focus_window(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let target = HWND(hwnd as *mut c_void);

        // SAFETY: `IsWindow` safely validates whether `target` refers to an existing window.
        if !unsafe { IsWindow(Some(target)) }.as_bool() {
            return;
        }

        // SAFETY: `target` was validated by `IsWindow`.
        let show_cmd = if unsafe { IsIconic(target) }.as_bool() {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        // SAFETY: `target` is a valid window handle.
        let _ = unsafe { ShowWindow(target, show_cmd) };

        // SAFETY: `GetForegroundWindow` and `GetCurrentThreadId` require no pointers.
        let fg = unsafe { GetForegroundWindow() };
        let current_tid = unsafe { GetCurrentThreadId() };
        let fg_tid = if fg.is_invalid() {
            0
        } else {
            // SAFETY: `fg` is non-null and `lpdwprocessid` is `None`.
            unsafe { GetWindowThreadProcessId(fg, None) }
        };

        let _attach_guard = ThreadInputAttachment::attach(fg_tid, current_tid);

        // SAFETY: `target` is a valid window handle.
        let _ = unsafe { BringWindowToTop(target) };
        let _ = unsafe { SetForegroundWindow(target) };
    }

    pub(super) fn set_autostart(
        enabled: bool,
        exe_path: &Path,
        custom_config: Option<&Path>,
    ) -> Result<(), String> {
        let subkey_wide = to_wide_null(RUN_SUBKEY);
        let value_wide = to_wide_null(RUN_VALUE_NAME);

        if enabled {
            if exe_path.as_os_str().is_empty() {
                return Err("Executable path cannot be empty".to_string());
            }
            if exe_path.to_string_lossy().contains('"')
                || custom_config.is_some_and(|p| p.to_string_lossy().contains('"'))
            {
                return Err("Autostart paths cannot contain quote characters".to_string());
            }
            let cmd = format_autostart_command(exe_path, custom_config);
            if cmd.contains('\0') {
                return Err("Autostart command contains invalid NUL character".to_string());
            }

            let mut hkey = HKEY::default();
            // SAFETY: `subkey_wide` is NUL-terminated UTF-16 and `&mut hkey` is writable.
            // Returned key handle is wrapped immediately in `OwnedRegKey`.
            let status = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey_wide.as_ptr()),
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    None,
                    &mut hkey,
                    None,
                )
            };
            if status != ERROR_SUCCESS {
                return Err(format!("RegCreateKeyExW failed with error {}", status.0));
            }
            let key = OwnedRegKey(hkey);

            let cmd_bytes: Vec<u8> = to_wide_null(&cmd)
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect();

            // SAFETY: `key.0` is an open HKCU key with `KEY_SET_VALUE`, `value_wide` is
            // NUL-terminated UTF-16, and `cmd_bytes` contains NUL-terminated UTF-16LE bytes.
            let set_status = unsafe {
                RegSetValueExW(
                    key.0,
                    PCWSTR(value_wide.as_ptr()),
                    None,
                    REG_SZ,
                    Some(&cmd_bytes),
                )
            };
            if set_status != ERROR_SUCCESS {
                return Err(format!("RegSetValueExW failed with error {}", set_status.0));
            }
            Ok(())
        } else {
            let mut hkey = HKEY::default();
            // SAFETY: `subkey_wide` is NUL-terminated UTF-16 and `&mut hkey` is writable.
            let status = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey_wide.as_ptr()),
                    None,
                    KEY_SET_VALUE,
                    &mut hkey,
                )
            };
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            if status != ERROR_SUCCESS {
                return Err(format!("RegOpenKeyExW failed with error {}", status.0));
            }
            let key = OwnedRegKey(hkey);

            // SAFETY: `key.0` is open with `KEY_SET_VALUE` and `value_wide` is NUL-terminated.
            let del_status = unsafe { RegDeleteValueW(key.0, PCWSTR(value_wide.as_ptr())) };
            if del_status == ERROR_SUCCESS || del_status == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(format!(
                    "RegDeleteValueW failed with error {}",
                    del_status.0
                ))
            }
        }
    }

    pub(super) fn restore_autostart_command(previous: Option<&str>) -> Result<(), String> {
        let subkey_wide = to_wide_null(RUN_SUBKEY);
        let value_wide = to_wide_null(RUN_VALUE_NAME);

        match previous {
            Some(cmd) => {
                if cmd.contains('\0') {
                    return Err("Autostart command contains invalid NUL character".to_string());
                }
                let mut hkey = HKEY::default();
                // SAFETY: `subkey_wide` is NUL-terminated UTF-16 and `&mut hkey` is writable.
                let status = unsafe {
                    RegCreateKeyExW(
                        HKEY_CURRENT_USER,
                        PCWSTR(subkey_wide.as_ptr()),
                        None,
                        PCWSTR::null(),
                        REG_OPTION_NON_VOLATILE,
                        KEY_SET_VALUE,
                        None,
                        &mut hkey,
                        None,
                    )
                };
                if status != ERROR_SUCCESS {
                    return Err(format!("RegCreateKeyExW failed with error {}", status.0));
                }
                let key = OwnedRegKey(hkey);

                let cmd_bytes: Vec<u8> = to_wide_null(cmd)
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect();

                // SAFETY: `key.0` is open with `KEY_SET_VALUE`, `value_wide` is NUL-terminated,
                // and `cmd_bytes` contains NUL-terminated UTF-16LE bytes.
                let set_status = unsafe {
                    RegSetValueExW(
                        key.0,
                        PCWSTR(value_wide.as_ptr()),
                        None,
                        REG_SZ,
                        Some(&cmd_bytes),
                    )
                };
                if set_status != ERROR_SUCCESS {
                    return Err(format!("RegSetValueExW failed with error {}", set_status.0));
                }
                Ok(())
            }
            None => {
                let mut hkey = HKEY::default();
                // SAFETY: `subkey_wide` is NUL-terminated UTF-16 and `&mut hkey` is writable.
                let status = unsafe {
                    RegOpenKeyExW(
                        HKEY_CURRENT_USER,
                        PCWSTR(subkey_wide.as_ptr()),
                        None,
                        KEY_SET_VALUE,
                        &mut hkey,
                    )
                };
                if status == ERROR_FILE_NOT_FOUND {
                    return Ok(());
                }
                if status != ERROR_SUCCESS {
                    return Err(format!("RegOpenKeyExW failed with error {}", status.0));
                }
                let key = OwnedRegKey(hkey);

                // SAFETY: `key.0` is open with `KEY_SET_VALUE` and `value_wide` is NUL-terminated.
                let del_status = unsafe { RegDeleteValueW(key.0, PCWSTR(value_wide.as_ptr())) };
                if del_status == ERROR_SUCCESS || del_status == ERROR_FILE_NOT_FOUND {
                    Ok(())
                } else {
                    Err(format!(
                        "RegDeleteValueW failed with error {}",
                        del_status.0
                    ))
                }
            }
        }
    }

    pub(super) fn read_autostart_command() -> Option<String> {
        let subkey_wide = to_wide_null(RUN_SUBKEY);
        let value_wide = to_wide_null(RUN_VALUE_NAME);
        let mut hkey = HKEY::default();

        // SAFETY: `subkey_wide` is NUL-terminated UTF-16 and `&mut hkey` is writable.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey_wide.as_ptr()),
                None,
                KEY_QUERY_VALUE,
                &mut hkey,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let key = OwnedRegKey(hkey);

        let mut value_type = REG_VALUE_TYPE::default();
        let mut size_bytes: u32 = 0;

        // SAFETY: `key.0` is open with `KEY_QUERY_VALUE`, `value_wide` is NUL-terminated,
        // and querying with `lpdata = None` only writes the type and required byte length.
        let query_len = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(value_wide.as_ptr()),
                None,
                Some(&mut value_type),
                None,
                Some(&mut size_bytes),
            )
        };
        if query_len != ERROR_SUCCESS || value_type != REG_SZ || size_bytes < 2 {
            return None;
        }

        let mut buf = vec![0u8; size_bytes as usize];
        // SAFETY: `buf` has length `size_bytes` and is writable for `RegQueryValueExW`.
        let query_data = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(value_wide.as_ptr()),
                None,
                Some(&mut value_type),
                Some(buf.as_mut_ptr()),
                Some(&mut size_bytes),
            )
        };
        if query_data != ERROR_SUCCESS || value_type != REG_SZ {
            return None;
        }

        let valid_len = (size_bytes as usize).min(buf.len());
        let wide: Vec<u16> = buf[..valid_len]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .take_while(|&ch| ch != 0)
            .collect();
        let decoded = String::from_utf16_lossy(&wide);
        (!decoded.is_empty()).then_some(decoded)
    }

    pub(super) fn is_autostart_enabled() -> bool {
        read_autostart_command().is_some()
    }
}
