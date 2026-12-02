# ZenRPC — Milestone `v1.1` Master Design Specification

- **Date:** 2026-11-30
- **Milestone:** `#12` — `v1.1 — Privacy, Smart Detection & Richer Presence`
- **Issues Covered:** `#16` (Privacy Filtering), `#17` (Rotating File Logging), `#37` (Smart Detection), `#33` (Richer Presence)
- **Branch:** `v1.1`
- **Target Release:** `v1.1.0`
- **Detailed Sub-Spec (`#16`):** [2026-11-30-privacy-filtering-design.md](2026-11-30-privacy-filtering-design.md)
- **Status:** Proposed — Ready for Review

---

## 1. Intent & Architectural Strategy

Milestone `v1.1` upgrades ZenRPC from basic process-name Rich Presence (`v1.0.0-rust`) into a daily-usable, privacy-safe, smarter Windows desktop utility while preserving every core invariant:
- **Zero new third-party crates:** Reuses installed `discord-rich-presence 1.1.0` (`ActivityType`, `Button`, `small_image`/`small_text`), `tracing-subscriber 0.3` + `std::fs` (size-rotating file writer), and `windows 0.62` (adding only 2 feature flags: `Win32_UI_Input_KeyboardAndMouse`, `Win32_System_SystemInformation`).
- **100% backward-compatible `config.json`:** Every new field uses `#[serde(default)]` and omits default/empty values where helpful so `v1.0.0-rust` configs load cleanly without migration.
- **Single-owner actor architecture:** All state transitions live in `src/engine.rs`; GUI and tray remain strictly channel-driven.
- **Anti-slop UI:** Keeps the existing 3-tab (`Activity` / `Mappings` / `Settings`) matte dark layout (`700×480` min viewport), zero emojis, no card-in-card nesting, no rainbow buttons.

---

## 2. Unified PresenceEngine Precedence Hierarchy

All four `v1.1` features share one deterministic top-to-bottom precedence order inside `src/engine.rs`:

1. **Paused (`!rpc_enabled`):** Disconnect and clear Discord IPC (`ConnectionStatus::Paused`). Toggling Private Mode or Manual Status while paused updates state without connecting and takes effect upon resume.
2. **Private Mode (`private_mode == true`, `#16`):** Overrides Manual Status, Locked, Idle, and Blacklist without deleting `locked_target` or `manual_status` in memory. Skips foreground polling, clears `current_app` & `last_non_self`, ignores `ToggleLock`, keeps IPC connected, and broadcasts `private_status_text` (`state: None`, `large_image: None`, `buttons: []`).
3. **Manual / Custom Status (`manual_status.is_some()`, `#33`):** Overrides Locked, Idle, and Auto-detection. Broadcasts the user-specified activity (details, optional state, optional icon, `activity_type`, optional buttons) with its own `start_unix` until explicitly cleared.
4. **Locked (`locked == true`):** Holds `locked_target` (immune to focusing blacklisted apps and keyboard/mouse idle timeout). Disengaged automatically if `ApplyConfig`/`ReloadConfig` adds `locked_target`'s process to `exclude_processes`.
5. **Real Idle / AFK (`idle_timeout_secs > 0 && detector.idle_secs() >= idle_timeout_secs`, `#37`):** Clears Discord activity and sets `current_app = None` so returning from AFK begins a fresh session timer.
6. **Automatic Foreground Detection:**
   - `win.pid == self_pid` → keep `current_app` (never revive cleared idle/blacklisted app).
   - `config.is_process_excluded(&win.process_name)` (`#16`) → clear activity immediately (independent of `clear_on_idle`), never save to `last_non_self`.
   - `None` → clear if `config.clear_on_idle`, else retain `current_app`.
   - Active window → resolve via `MappingCatalog::resolve_with_title(&win.process_name, &win.title)` (`#37`):
     1. User `title_rules` (first matching rule where normalized process matches and `title_contains` matches case-insensitively).
     2. User `custom_mappings` (case/extension-agnostic).
     3. Built-in defaults (`data/default_mappings.json`).
     4. Prefix fallbacks (`gimp-*`, `discordptb*`) → clean process name fallback.
   - **Session timer identity:** Track `(normalized_proc, Option<usize /* matched title_rule_idx */>)` so switching tabs across different title rules (e.g., Chrome `YouTube` → Chrome `GitHub`) resets `start_unix`, while switching between unmatched Chrome tabs keeps the continuous Chrome timer.

---

## 3. Wave-by-Wave Technical Design

### Wave 1 — `#16` Privacy Filtering
Fully specified in [2026-11-30-privacy-filtering-design.md](2026-11-30-privacy-filtering-design.md):
- `AppConfig`: `private_status_text` (default `"Working privately"`), `exclude_processes: Vec<String>` (normalized via `normalize_lookup_key`).
- `AppMapping`: `hide_title: bool` (`skip_serializing_if = "is_false"`).
- `PresenceEngine`: `TogglePrivateMode`, blacklist clear + lock guard, per-app title hiding.
- Tray & GUI: Private Mode toggle on Dashboard + Tray (disabling Lock while active), `Hide window title` in Mapping modal, **Privacy** section in Settings with Add / Add active / Remove.

### Wave 2 — `#17` Persistent Rotating File Logging
- **Config (`src/config.rs`):**
  - `#[serde(default)] pub log_to_file: bool` (opt-in, default `false`).
  - `pub fn logs_dir_for_config(config_path: &Path) -> PathBuf` (`<config_dir>/logs`).
- **Rotating Writer (`src/logging.rs`, ~60 lines, zero new crates):**
  - `RotatingFileWriter` implementing `std::io::Write` wrapped in `Arc<Mutex<...>>` + `MakeWriter` for `tracing-subscriber`.
  - Default cap: `1 MiB` (`1_048_576` bytes) per file, `2` rotated backups (`zenrpc.log` → `zenrpc.log.1` → `zenrpc.log.2`).
  - Uses `OpenOptions::new().create(true).append(true)`; on rotation error or unwritable path, degrades silently without panicking.
- **Startup Order (`src/main.rs`):**
  - Resolve `config_path` and run `load_config(&config_path)` *before* `init_logging(cfg.log_to_file, &logs_dir)` so file logging captures startup errors and early IPC events cleanly in `--minimized`, `--tray`, and `--headless` modes.
  - Use `tracing_subscriber::registry()` with console fmt layer + optional non-ANSI file fmt layer (`with_ansi(false)`).
- **GUI (`src/gui/settings.rs`):**
  - Under **Window & startup** (or **Diagnostics** sub-row): toggle `"Write rotating log file"` (helper: `"Takes effect after restarting ZenRPC. Max 1 MB × 2 backups."`) + quiet link `"Open logs folder"` in the Settings footer alongside `"Open icons folder"` and `"Open config folder"`.

### Wave 3 — `#37` Smart Detection (Title Rules, Windows UWP, Real Idle/AFK)
- **Title-Based Rules (`src/config.rs`, `src/mappings.rs`):**
  - New struct `TitleRule`:
    ```rust
    pub struct TitleRule {
        pub process: String,        // normalized via normalize_lookup_key (or "*" for any app)
        pub title_contains: String, // case-insensitive substring match (no regex crate -> zero ReDoS)
        pub name: String,
        pub icon: String,
        pub detail: String,
        #[serde(default, skip_serializing_if = "is_false")]
        pub hide_title: bool,
        // Extended cleanly in Wave 4 with activity_type / small_image / buttons
    }
    ```
  - `AppConfig`: `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub title_rules: Vec<TitleRule>`.
  - `MappingCatalog::resolve_with_title(&self, proc_name: &str, title: &str) -> (ResolvedApp, Option<usize>)`: checks `title_rules` first, then falls back to `resolve(proc_name)`.
  - `shortcut: substring title match only (case-insensitive), upgrade to glob/regex only if users need complex patterns`.
- **Windows UWP / Store App Resolution (`src/detector/windows.rs`):**
  - When `process_name.eq_ignore_ascii_case("ApplicationFrameHost.exe")`, call `EnumChildWindows(hwnd, ...)` (already in `Win32_UI_WindowsAndMessaging`) to find a child window whose PID differs from the frame host PID (preferring class `Windows.UI.Core.CoreWindow`), then resolve that child PID via existing `process_name_for_pid(child_pid)`.
  - Fall back safely to `ApplicationFrameHost.exe` if no distinct child PID is found. Every `unsafe` block carries an explicit `// SAFETY:` comment and closes handles via RAII.
- **Real Idle / AFK Detection (`Cargo.toml`, `src/detector/mod.rs`, `src/detector/windows.rs`, `src/config.rs`, `src/engine.rs`, `src/gui/settings.rs`):**
  - Add `"Win32_UI_Input_KeyboardAndMouse"` and `"Win32_System_SystemInformation"` to existing `windows = "0.62"` features.
  - Add default method on `WindowDetector`: `fn idle_secs(&mut self) -> Option<u64> { None }` (zero breaking changes for `NoopDetector` or existing `MockDetector`s).
  - Windows implementation uses `GetLastInputInfo` + `GetTickCount64` (handling 32-bit `dwTime` wraparound safely using `(GetTickCount64() as u32).wrapping_sub(info.dwTime) / 1000`).
  - `AppConfig`: `#[serde(default)] pub idle_timeout_secs: u64` (`0` = disabled by default; when non-zero, clamped to `60..=86_400` in `normalized()`).
  - Settings **Behavior** section: `"Idle timeout (seconds)"` input (`0 = disabled`, helper `"Clear presence after inactivity (0 to disable, min 60s)."`).
- **Title Rules UI (`src/gui/mappings.rs`):**
  - Keep existing 3 tabs; add a compact `"Title rules"` segmented filter / toggle button in Mappings toolbar (or compact collapsible section / modal button `"Title rules (N)"`) so users can add/edit/remove `TitleRule` entries from the GUI without bloating the main 5-column table.

### Wave 4 — `#33` Richer Presence (`ActivityType`, `small_image`, Buttons & Manual Status)
- **Config & Validation (`src/config.rs`, `src/rpc.rs`):**
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)] #[serde(rename_all = "lowercase")] pub enum PresenceActivityType { #[default] Playing, Listening, Watching, Competing }`.
  - `pub struct PresenceButton { pub label: String, pub url: String }` — strict validation helper `pub fn is_valid_https_button_url(url: &str) -> bool`: must start with `https://`, contain a non-empty host with no whitespace/control chars, and fit Discord's `<= 512` byte URL limit; label sanitized to `2..=32` UTF-8 bytes; max `2` buttons per activity.
  - Optional fields on `AppMapping` (and `TitleRule`):
    - `#[serde(default, skip_serializing_if = "is_default_activity_type")] pub activity_type: PresenceActivityType`
    - `#[serde(default, skip_serializing_if = "String::is_empty")] pub small_image: String`
    - `#[serde(default, skip_serializing_if = "String::is_empty")] pub small_text: String`
    - `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub buttons: Vec<PresenceButton>`
  - Extend `ActivityPayload` (`src/rpc.rs`) and `DiscordRpcClient::set_activity`: map `PresenceActivityType` → `activity::ActivityType`, pass `small_image` (via `sanitize_icon_key`) + `small_text` (via `sanitize_discord_field`), and pass up to 2 validated `activity::Button::new(label, url)`.
- **Manual / Custom Status (`src/engine.rs`, `src/gui/dashboard.rs`, `src/tray.rs`):**
  - Struct `pub struct ManualStatus { pub name: String, pub detail: String, pub state: Option<String>, pub icon_key: Option<String>, pub activity_type: PresenceActivityType, pub buttons: Vec<PresenceButton> }`.
  - `EngineCommand::SetManualStatus(Option<ManualStatus>)`, `EngineSnapshot::manual_mode: bool` + `EngineSnapshot::activity_type: PresenceActivityType`.
  - Dashboard Activity tab: compact `"Custom status"` button/modal (edit heading/detail/optional state/icon key/activity type; `"Clear custom status"` when active). Tray shows `"Clear Custom Status"` when active.
- **Mapping Modal (`src/gui/mappings.rs`):**
  - Add `Activity type` selector (`Playing` / `Listening` / `Watching` / `Competing`) in the Mapping modal, plus a compact collapsible `"Advanced (small icon & buttons)"` section so the default modal stays clean and fits within `700×480`.

---

## 4. Verification & Release Gate (`v1.1.0`)

Before tagging `v1.1.0` / merging `v1.1` → `main`:
1. `cargo fmt --all -- --check` — exit `0`.
2. `cargo clippy --all-targets -- -D warnings` — exit `0`, zero warnings.
3. `cargo test --all-targets` — 100% offline tests passing across all 4 waves.
4. `cargo build --release` — verify single stripped `zenrpc.exe` builds cleanly with zero regressions.
5. Manual Windows smoke test: UWP app (`Calculator`/`Terminal`), `GetLastInputInfo` idle clear, rotating `zenrpc.log`, Discord IPC live preview (`ActivityType`, `small_image`, buttons, Private Mode, Manual Status).
6. Update `Cargo.toml` version (`1.1.0`) and `docs/ROADMAP.md` / `docs/ARCHITECTURE.md` / `README.md`.
