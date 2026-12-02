# ZenRPC Architecture (`v1.1.0`)

This document describes the architecture of the native Rust implementation (`v1.1.0`).

---

## 1. High-Level Concurrency Model

ZenRPC separates Discord IPC, OS window detection, the system tray, and the native GUI into strict ownership boundaries with zero shared mutable OS handles:

```text
┌──────────────────────────────┐       EngineCommand        ┌─────────────────────────────────┐
│  Main Thread (eframe / egui) │ ─────────────────────────► │  PresenceEngine (Worker Thread) │
│  - Activity / Mappings /     │                            │  - Owns Box<dyn RpcClient>      │
│    Settings views            │ ◄───────────────────────── │  - Owns Box<dyn WindowDetector> │
│  - Reads EngineSnapshot      │   Arc<RwLock<Snapshot>>    │  - 2s local poll / 15s+ IPC     │
└──────────────▲───────────────┘   + request_repaint()      │  - recv_timeout() wakeup loop   │
               │ UiCommand                                  └───────────────▲─────────────────┘
               │ (ShowWindow, Quit)                                         │ EngineCommand
┌──────────────┴───────────────┐                                            │ (ToggleRpc,
│  System Tray (tray-icon)     │ ───────────────────────────────────────────┘  ToggleLock,
│  - Dynamic Blurple/Red icon  │                                               TogglePrivateMode,
│  - Never touches GUI widgets │                                               SetManualStatus,
└──────────────────────────────┘                                               Reload, Quit)
```

### Key Properties
- **Single-owner RPC actor:** Only `src/engine.rs` owns `Box<dyn RpcClient>` and `Box<dyn WindowDetector>`. GUI and tray send typed `EngineCommand` messages over `crossbeam-channel` and read immutable `EngineSnapshot` clones.
- **Unified state precedence:** `PresenceEngine` evaluates modes in strict top-to-bottom order: `Paused` (`!rpc_enabled`) > `Private Mode` (masks active/manual/locked without destroying them in memory, skips polling, broadcasts `private_status_text`) > `Manual / Custom Status` > `Locked` > `Idle Timeout` (`idle_timeout_secs` via `GetLastInputInfo`, exempting foreground windows classified as `Watching`; does not inspect OS media play/pause state) > `Blacklist` (`exclude_processes`) > `Title Rules` > `Automatic Foreground Detection`.
- **Decoupled polling vs. Discord rate limit:** `PresenceEngine` polls `WindowDetector` every `LOCAL_POLL_INTERVAL_SECS` (`2s`) while active so the dashboard preview and `session_start_unix` stay accurate when switching apps (or distinct `title_rules` within the same app), while rate-limiting outbound `rpc.set_activity` pushes to `>= config.update_interval` (`15..=86_400s`).
- **Immediate command wakeup & clean shutdown:** Commands wake `recv_timeout()` immediately; `EngineCommand::Shutdown` clears activity and closes the Discord IPC pipe before the process exits (including Ctrl+C / terminal close in `--tray` and `--headless` via `ConsoleCtrlGuard`).
- **WYSIWYG preview & friendly errors:** `EngineSnapshot.window_title` respects `config.show_window_title && !resolved.hide_title`, and `src/rpc.rs` translates raw socket/pipe errors into plain status messages.

---

## 2. Configuration, Logging & Autostart Safety (`src/config.rs`, `src/logging.rs`, `src/platform.rs`, `src/gui/settings.rs`)

Resolution priority:
1. `--config <path>` CLI argument (canonicalized to an absolute path at startup so autostart works regardless of login working directory).
2. Portable mode: `<exe_dir>/config.json`, if that file already exists.
3. Standard OS config directory (`directories::ProjectDirs`): `%APPDATA%\ZenRPC\config.json` on Windows.

Safety guarantees:
- First run writes a minimal `config.json` with `"custom_mappings": {}` (built-in defaults remain embedded in the binary).
- `client_id` deserializes from JSON string, integer, or null without panicking; usable Discord Client IDs are validated as 17–20 ASCII digits (legacy `YOUR_CLIENT_ID_HERE` normalizes cleanly to blank in Settings).
- Timing and privacy bounds normalize cleanly in `AppConfig::normalized()`: `update_interval` in `15..=86_400`, `reconnect_delay` in `5..=86_400`, non-zero `idle_timeout_secs` in `60..=86_400`, `exclude_processes` normalized via `normalize_lookup_key`, `private_status_text` falling back to `"Working privately"` if blank/invalid, and button URLs restricted to `https://` (`<= 512` bytes) with max 2 buttons (`2..=32`-byte labels).
- Atomic saves write via a shared `write_bytes_atomic` helper (sibling temp file + replace). Corrupt existing JSON is never overwritten; in GUI mode, a persistent red banner across all tabs warns the user until fixed and reloaded.
- **Opt-in rotating file logging (`src/logging.rs`):** Startup resolves and loads `config.json` before `init_logging`, writing non-ANSI logs to `<config_dir>/logs/zenrpc.log` when `log_to_file` is enabled (`1 MiB` max per file, `2` rotated backups) and degrading silently on unwritable paths.
- Windows Registry autostart (`HKCU\...\Run\ZenRPC`) reads real Registry state on startup, preserves canonicalized `--config "<path>"`, checks config integrity before writing Registry, and rolls back the prior Registry value if `config.json` fails to save.

---

## 3. Application Matching & 3-Tier Preview Icons (`src/mappings.rs`, `src/gui/icons.rs`)

### Process & Title Resolution Priority
1. User `title_rules` (first rule where normalized process, `"browser"` alias, or `"*"` matches and `title_contains` matches case-insensitively).
2. Built-in privacy-safe browser title rules (`data/default_title_rules.json`, 24 separator-qualified rules, active when `use_builtin_title_rules` is `true`; inspectable in the `Title rules` modal and inherits `hide_title` from any matching user `custom_mappings` browser entry).
3. User `custom_mappings` (case-insensitive, `.exe`-stripped).
4. Built-in embedded catalog (`data/default_mappings.json`, 170 rules across 89 embedded icon keys).
5. Prefix fallbacks (`gimp-`/`gimp_`, `discordptb`/`discord-ptb`).
6. Unrecognized fallback: `Using <clean_proc>` with no `large_image`.

Each resolved app carries `hide_title`, `activity_type` (`playing`, `listening`, `watching`, `competing`), optional `small_image`/`small_text`, and up to 2 validated `https://` buttons. In the Mappings UI, cross-platform duplicate stems (such as `firefox` and `firefox.exe`) collapse to one host-OS row, and saving a mapping identical to a built-in default leaves `custom_mappings` clean.

### 3-Tier Local Preview Icon Pipeline
Discord renders Rich Presence icons from the user's Discord Developer Portal using the `icon_key` string. For the local ZenRPC dashboard preview:
1. **User icons folder:** `<config_dir>/icons/<sanitized_key>.png` (imported via **Import PNG** or placed manually). Keys are restricted to `[a-zA-Z0-9_-]`; files are checked for PNG magic bytes, `<= 4 MB` size, and `1..=4096` IHDR dimensions **before** pixel decoding.
2. **Embedded built-in PNGs:** All 89 icons from `assets/art_assets/` compiled into `zenrpc.exe`. Users can also click **Export art assets** in Settings to write all 89 PNGs to `<config_dir>/discord_art_assets/` (or download `zenrpc-art-assets.zip` from GitHub Releases) for Discord Developer Portal upload.
3. **Generated monogram tile:** Rounded initials badge when no PNG is present (and the bundled ZenRPC logo `assets/logo/zenrpc-icon.png` on the First Run card).

Decoded textures are cached in `IconStore` so repaints do not `stat()` the filesystem each frame.

---

## 4. Platform Detection, Fonts, Branding & Launch Modes (`src/detector/`, `src/gui/theme.rs`, `src/platform.rs`, `build.rs`)

- **Windows detector (`src/detector/windows.rs`):** Uses the `windows` crate (`GetForegroundWindow`, `GetWindowTextW`, `GetWindowThreadProcessId`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `QueryFullProcessImageNameW`), resolves UWP / Store apps hosted under `ApplicationFrameHost.exe` via `EnumChildWindows` + `GetClassNameW`, classifies shell handles via `classify_windows_shell` / `WindowDetector::poll_foreground` (`ForegroundWindow`) so `WindowsShellKind::TransientChrome` (Alt+Tab `MultitaskingViewFrame`/`XamlExplorerHostIslandWindow`, taskbar, Start, Search, `explorer.exe`) holds the currently tracked app while `WindowsShellKind::DesktopOrLock` (`Progman`, `WorkerW`, `LockApp.exe`) clears on `clear_on_idle`, and computes AFK duration via `GetLastInputInfo` + `GetTickCount64` with wraparound-safe 32-bit subtraction.
- **Runtime CJK & symbol fallback fonts (`src/gui/theme.rs`):** Loads bundled Be Vietnam Pro (Regular + SemiBold) for Latin/Vietnamese, then appends existing Windows system fonts from `%WINDIR%\Fonts\` (`YuGothR.ttc`/`msyh.ttc`/`simsun.ttc`, `malgun.ttf`, `seguisym.ttf`, `seguiemj.ttf`) at runtime in GUI mode with zero binary size increase and zero `--tray`/`--headless` RAM impact.
- **Lock-to-self & idle guard:** Focusing `zenrpc.exe` keeps the currently tracked app without reviving a previously cleared idle or blacklisted app; `ToggleLock` locks onto `last_non_self` rather than `zenrpc.exe` and skips blacklisted processes.
- **Windows release subsystem & embedded icon:** Release builds use `windows_subsystem = "windows"` and embed `assets/logo/zenrpc.ico` via `build.rs` (`winresource`). `--minimized` enforces hidden startup via `platform::hide_own_window`, and waking restores/focuses via `platform::restore_and_focus_own_window`.
- **Unified single-instance guard:** Enforced across all four launch modes (`Gui`, `Minimized`, `Tray`, `Headless`) per canonicalized config path via a Windows named mutex and optional GUI wake event.
- **Linux (`R5`):** Drops into `src/detector/linux.rs` behind the same `WindowDetector` trait using `x11rb`, `/proc`, and Wayland compositor IPC (Niri, Hyprland, Sway).
