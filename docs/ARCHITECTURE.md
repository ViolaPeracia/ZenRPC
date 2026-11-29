# ZenRPC Architecture (`v1.0.0-rust`)

This document describes the target architecture of the Rust rewrite on branch `v1-rust`.

---

## 1. High-Level Concurrency Model

ZenRPC separates Discord IPC, OS window detection, the system tray, and the native GUI into clean ownership boundaries with zero shared mutable OS handles:

```text
┌──────────────────────────────┐       EngineCommand        ┌─────────────────────────────────┐
│  Main Thread (eframe / egui) │ ─────────────────────────► │  PresenceEngine (Worker Thread) │
│  - Activity / Mappings /     │                            │  - Owns Box<dyn RpcClient>      │
│    Settings views            │ ◄───────────────────────── │  - Owns Box<dyn WindowDetector> │
│  - Reads EngineSnapshot      │   Arc<RwLock<Snapshot>>    │  - Per-app timer & lock state   │
└──────────────▲───────────────┘   + request_repaint()      │  - recv_timeout() wakeup loop   │
               │ UiCommand                                  └───────────────▲─────────────────┘
               │ (ShowWindow, Quit)                                         │ EngineCommand
┌──────────────┴───────────────┐                                            │ (ToggleRpc,
│  System Tray (tray-icon)     │ ───────────────────────────────────────────┘  ToggleLock,
│  - Dynamic Blurple/Red icon  │                                               Reload, Quit)
│  - Never touches GUI widgets │
└──────────────────────────────┘
```

### Why This Matters
- **Zero thread-safety crashes:** Tray callbacks never touch UI widgets or Discord sockets directly; they only send typed messages over `crossbeam-channel`.
- **Immediate command response:** `PresenceEngine` waits with `recv_timeout(interval)` instead of `sleep()`, so Lock, Pause, Reload, and Shutdown react immediately without waiting up to 15–120 seconds.
- **Clean shutdown:** Quitting sends `EngineCommand::Shutdown` and joins the engine thread before process exit, ensuring `rpc.clear()` and `rpc.close()` complete before termination.

---

## 2. Configuration & Path Resolution (`src/config.rs`)

Resolution priority:
1. `--config <path>` CLI argument, if supplied.
2. Portable mode: `<exe_dir>/config.json`, if that file already exists.
3. Standard OS config directory (`directories::ProjectDirs`): `%APPDATA%\ZenRPC\config.json` on Windows.

Safety guarantees:
- First run writes a minimal `config.json` with `"custom_mappings": {}` (built-in defaults remain embedded in the binary).
- `client_id` deserializes from JSON string, integer, or null without crashing.
- `update_interval` clamps to `>= 15` (Discord rate limit); `reconnect_delay` clamps to `>= 5`.
- Saves write to a sibling temporary file and atomically rename. Corrupt existing JSON returns a visible error instead of overwriting the file with `{}`.

---

## 3. Application Matching & 3-Tier Preview Icons (`src/mappings.rs`, `src/gui/icons.rs`)

### Process Resolution Priority
1. User `custom_mappings` (case-insensitive, `.exe`-stripped).
2. Built-in embedded catalog (`data/default_mappings.json`, 152 rules across 59 icon keys).
3. Prefix fallbacks (`gimp-`/`gimp_`, `discordptb`/`discord-ptb`).
4. Unrecognized fallback: `Using <clean_proc>` with no `large_image`.

When loading a legacy Python `v0.2.1` `config.json` containing unmodified copies of built-in rules, identical entries are classified as `[Default]` rather than `[Custom]`.

### 3-Tier Local Preview Icon Pipeline
Discord itself loads icons from the user's Discord Developer Portal using the `icon_key` string. For the local ZenRPC Dashboard preview:
1. **User icons folder:** `<config_dir>/icons/<sanitized_key>.png` (supports custom user apps and overriding built-in preview icons via `Import PNG` or dropping files in the folder). Keys are restricted to `[a-zA-Z0-9_-]` to prevent path traversal.
2. **Embedded built-in PNGs:** All 59 icons from `assets/art_assets/` compiled into `zenrpc.exe`.
3. **Generated monogram tile:** Clean rounded initials badge when no PNG is present.

---

## 4. Platform Detection & Launch Modes (`src/detector/`, `src/platform.rs`)

- **Windows (`src/detector/windows.rs`):** Uses the `windows` crate (`GetForegroundWindow`, `GetWindowTextW`, `GetWindowThreadProcessId`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `QueryFullProcessImageNameW`). Returns `ActiveWindow { pid, process_name, title }`.
- **Lock-to-self guard:** If `active.pid == std::process::id()`, `ToggleLock` locks onto the previously tracked non-ZenRPC application instead of `zenrpc.exe`.
- **Windows release subsystem:** Release builds use `windows_subsystem = "windows"` so double-clicking or autostarting never flashes a black terminal window; `--help` / `--headless` attach best-effort to the parent console.
- **Single-instance guard:** One instance per resolved config path via a Windows named mutex; relaunching signals the running instance to show and focus its dashboard.
- **Linux (`R5`):** Drops into `src/detector/linux.rs` behind the same `WindowDetector` trait using `x11rb`, `/proc`, and Wayland compositor IPC (Niri, Hyprland, Sway).
