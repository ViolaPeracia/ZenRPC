# ZenRPC Architecture (`v1.0.0-rust`)

This document describes the architecture of the native Rust implementation on branch `main` (`v1.0.0-rust`).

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
│  - Dynamic Blurple/Red icon  │                                               Reload, Quit)
│  - Never touches GUI widgets │
└──────────────────────────────┘
```

### Key Properties
- **Single-owner RPC actor:** Only `src/engine.rs` owns `Box<dyn RpcClient>` and `Box<dyn WindowDetector>`. GUI and tray send typed `EngineCommand` messages over `crossbeam-channel` and read immutable `EngineSnapshot` clones.
- **Decoupled polling vs. Discord rate limit:** `PresenceEngine` polls `WindowDetector` every `LOCAL_POLL_INTERVAL_SECS` (`2s`) while active so the dashboard preview and `session_start_unix` stay accurate when switching apps, while rate-limiting outbound `rpc.set_activity` pushes to `>= config.update_interval` (`15..=86_400s`).
- **Immediate command wakeup & clean shutdown:** Commands wake `recv_timeout()` immediately; `EngineCommand::Shutdown` clears activity and closes the Discord IPC pipe before the process exits (including Ctrl+C / terminal close in `--tray` and `--headless` via `ConsoleCtrlGuard`).
- **WYSIWYG preview & friendly errors:** `EngineSnapshot.window_title` respects `config.show_window_title`, and `src/rpc.rs` translates raw socket/pipe errors into plain status messages.

---

## 2. Configuration & Autostart Safety (`src/config.rs`, `src/platform.rs`, `src/gui/settings.rs`)

Resolution priority:
1. `--config <path>` CLI argument (canonicalized to an absolute path at startup so autostart works regardless of login working directory).
2. Portable mode: `<exe_dir>/config.json`, if that file already exists.
3. Standard OS config directory (`directories::ProjectDirs`): `%APPDATA%\ZenRPC\config.json` on Windows.

Safety guarantees:
- First run writes a minimal `config.json` with `"custom_mappings": {}` (built-in defaults remain embedded in the binary).
- `client_id` deserializes from JSON string, integer, or null without panicking; usable Discord Client IDs are validated as 17–20 ASCII digits (legacy `YOUR_CLIENT_ID_HERE` normalizes cleanly to blank in Settings).
- `update_interval` clamps to `15..=86_400`; `reconnect_delay` clamps to `5..=86_400`; engine timers use saturating arithmetic and recover cleanly from backward wall-clock jumps.
- Atomic saves write via a shared `write_bytes_atomic` helper (sibling temp file + replace). Corrupt existing JSON is never overwritten; in GUI mode, a persistent red banner across all tabs warns the user until fixed and reloaded.
- Windows Registry autostart (`HKCU\...\Run\ZenRPC`) reads real Registry state on startup, preserves canonicalized `--config "<path>"`, checks config integrity before writing Registry, and rolls back the prior Registry value if `config.json` fails to save.

---

## 3. Application Matching & 3-Tier Preview Icons (`src/mappings.rs`, `src/gui/icons.rs`)

### Process Resolution Priority
1. User `custom_mappings` (case-insensitive, `.exe`-stripped).
2. Built-in embedded catalog (`data/default_mappings.json`, 151 rules across 59 icon keys).
3. Prefix fallbacks (`gimp-`/`gimp_`, `discordptb`/`discord-ptb`).
4. Unrecognized fallback: `Using <clean_proc>` with no `large_image`.

In the Mappings UI, cross-platform duplicate stems (such as `firefox` and `firefox.exe`) collapse to one host-OS row (109 rows on Windows), and saving a mapping identical to a built-in default leaves `custom_mappings` clean.

### 3-Tier Local Preview Icon Pipeline
Discord renders Rich Presence icons from the user's Discord Developer Portal using the `icon_key` string. For the local ZenRPC dashboard preview:
1. **User icons folder:** `<config_dir>/icons/<sanitized_key>.png` (imported via **Import PNG** or placed manually). Keys are restricted to `[a-zA-Z0-9_-]`; files are checked for PNG magic bytes, `<= 4 MB` size, and `1..=4096` IHDR dimensions **before** pixel decoding.
2. **Embedded built-in PNGs:** All 59 icons from `assets/art_assets/` compiled into `zenrpc.exe`.
3. **Generated monogram tile:** Rounded initials badge when no PNG is present (and the bundled ZenRPC logo `assets/logo/zenrpc-icon.png` on the First Run card).

Decoded textures are cached in `IconStore` so repaints do not `stat()` the filesystem each frame.

---

## 4. Platform Detection, Branding & Launch Modes (`src/detector/`, `src/platform.rs`, `build.rs`)

- **Windows detector (`src/detector/windows.rs`):** Uses the `windows` crate (`GetForegroundWindow`, `GetWindowTextW`, `GetWindowThreadProcessId`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `QueryFullProcessImageNameW`).
- **Lock-to-self & idle guard:** Focusing `zenrpc.exe` keeps the currently tracked app without reviving a previously cleared idle app; `ToggleLock` locks onto `last_non_self` rather than `zenrpc.exe`.
- **Windows release subsystem & embedded icon:** Release builds use `windows_subsystem = "windows"` and embed `assets/logo/zenrpc.ico` via `build.rs` (`winresource`). `--minimized` enforces hidden startup via `platform::hide_own_window`, and waking restores/focuses via `platform::restore_and_focus_own_window`.
- **Unified single-instance guard:** Enforced across all four launch modes (`Gui`, `Minimized`, `Tray`, `Headless`) per canonicalized config path via a Windows named mutex and optional GUI wake event.
- **Linux (`R5`):** Drops into `src/detector/linux.rs` behind the same `WindowDetector` trait using `x11rb`, `/proc`, and Wayland compositor IPC (Niri, Hyprland, Sway).
