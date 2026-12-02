# ZenRPC — Privacy Filtering (`#16`) Design Specification

- **Date:** 2026-11-30
- **Issue:** `#16` (`[Cross-platform] Privacy filtering`)
- **Milestone:** `v1.1 — Privacy, Smart Detection & Richer Presence`
- **Branch:** `v1.1`
- **Status:** Ready for Review — Pending User Approval

---

## 1. Intent & Why

ZenRPC detects whatever window is currently focused and broadcasts its application name and window title to Discord Rich Presence. Users regularly switch to sensitive applications (password managers, banking portals, private chats, internal dashboards) or want a one-click way to mask what they are doing without disconnecting Discord or wiping their session timer.

This feature adds strictly local, zero-telemetry privacy controls across configuration, the presence actor engine, system tray, and native `egui` GUI so users can:
1. Never broadcast blacklisted applications (`exclude_processes`).
2. Hide sensitive window titles on specific apps (`hide_title`) while keeping app recognition intact.
3. Toggle **Private Mode** from the Dashboard or System Tray to broadcast a clean generic status (e.g., `"Working privately"`) instead of going completely blank.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- **Process blacklist (`exclude_processes`):** Case-insensitive, `.exe`-agnostic process exclusion list stored in `config.json`. Focusing a blacklisted process clears Discord activity immediately and never records the process as a lock fallback.
- **Per-app title hiding (`hide_title`):** Optional flag on `AppMapping` that suppresses `window_title` in both Discord `state` and the Dashboard preview even when global `show_window_title` is enabled.
- **Private Mode:** One-click toggle in the Dashboard and System Tray that overrides active/locked detection, keeps the Discord IPC connection and session timer running, and broadcasts `private_status_text` (default `"Working privately"`) with no app name, icon, or window title.
- **Backward compatibility:** Existing `v1.0.0-rust` `config.json` files deserialize cleanly without new required fields and without polluting `custom_mappings`.
- **100% offline testability:** All config, matching, engine, and GUI state behavior verified via offline unit/integration tests using `MockDetector` and `MockRpc`.

### Non-Goals (`#16`)
- Title-based pattern matching / regex filtering (tracked in `#37`).
- Global hotkeys for Private Mode (tracked in `#35`).
- Manual / preset rich status selector with custom icons/buttons (tracked in `#33`).
- Rotating file logging (tracked in `#17`).

### Anti-Goals
- Sending any placeholder or "private" activity when a **blacklisted** process is focused (blacklisted apps must clear presence completely so no signal leaks).
- Letting `Lock app` accidentally lock onto a blacklisted process via `last_non_self`.
- Adding new Cargo dependencies or violating the anti-AI-slop rules in `AGENTS.md` (no emojis, no rainbow buttons, no card-in-card nesting).

---

## 3. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
| :--- | :--- | :--- | :--- |
| **1. Minimal Clear-Everything** | Both `exclude_processes` and `Private Mode` call `clear_activity()`, Settings uses one raw comma-separated string. | Smallest diff, but Private Mode leaves Discord blank with no status context and comma-separated editing feels cramped. | Rejected by user ("too minimal and extreme"). |
| **2. Hybrid Intentional Privacy (Selected)** | **Blacklist** clears Discord activity completely (`clear_activity`); **Private Mode** keeps IPC alive and broadcasts configurable `private_status_text` (default `"Working privately"`); Settings adds a dedicated **Privacy** section with structured Add/Remove process list + `"Add active"` shortcut. | Slightly more state/UI than Approach 1 (~150 extra LOC), while satisfying both strict blacklist non-broadcasting and rich, intentional Private Mode UX. | **Selected** (User picked Approach 2 + Option A for blacklist). |

---

## 4. Technical Design

### 4.1 Configuration Schema (`src/config.rs`)

Add fields with `#[serde(default)]` to preserve full compatibility with `v1.0.0-rust` configs:

1. Constant:
   - `pub const DEFAULT_PRIVATE_STATUS_TEXT: &str = "Working privately";`
2. On `AppMapping`:
   - `#[serde(default, skip_serializing_if = "is_false")] pub hide_title: bool`
   - Helper `fn is_false(v: &bool) -> bool { !*v }` keeps serialized `custom_mappings` clean when `hide_title` is `false`.
3. On `AppConfig`:
   - `#[serde(default = "default_private_status_text")] pub private_status_text: String`
   - `#[serde(default)] pub exclude_processes: Vec<String>`
4. Normalization in `AppConfig::normalized()`:
   - Trim `private_status_text`; if empty or shorter than `DISCORD_MIN_FIELD_CHARS` (2 Unicode chars), fall back to `DEFAULT_PRIVATE_STATUS_TEXT`.
   - Normalize `exclude_processes`: normalize each entry with `crate::mappings::normalize_lookup_key` (trimmed, `.exe`-stripped, ASCII lowercase), drop empty entries, and deduplicate while preserving order.
5. Add helper `pub fn normalize_process_list(entries: &[String]) -> Vec<String>` (reused by both `AppConfig::normalized()` and `SettingsForm`) and `pub fn is_process_excluded(&self, proc_name: &str) -> bool` on `AppConfig`.

### 4.2 Mapping Resolution (`src/mappings.rs`)

1. Add `pub hide_title: bool` to `ResolvedApp`.
2. Update `build_resolved` to copy `mapping.hide_title` into `ResolvedApp.hide_title`. Fallback cases (GIMP prefix, Discord PTB prefix, unrecognized fallback) set `hide_title: false`.
3. `MappingCatalog::matches_builtin_default` already compares `builtin == mapping` via `AppMapping`'s `PartialEq`. Because built-in entries default to `hide_title: false`, checking `hide_title` on a built-in app causes `matches_builtin_default` to return `false` (saving it cleanly in `custom_mappings`), and unchecking it later reverts cleanly to the built-in default.

### 4.3 Presence Engine State Machine (`src/engine.rs`)

1. **`EngineCommand`:** Add `TogglePrivateMode`.
2. **`EngineSnapshot`:** Add `pub private_mode: bool`.
3. **Internal fields on `PresenceEngine`:**
   - `private_mode: bool` (transient session toggle, starts `false` — intentionally not persisted across restarts so users don't forget it on, or wait: transient toggle matches `rpc_enabled` and `locked`).
   - `private_session_start_unix: Option<i64>` (recorded when Private Mode is turned on, cleared when turned off).
4. **Precedence Rules & State Transitions (strict top-to-bottom):**
   1. **Paused (`!self.rpc_enabled`):** Disconnects/clears Discord RPC, status `ConnectionStatus::Paused`. Private Mode state can still be toggled while paused; it takes effect when resumed.
   2. **Private Mode (`self.private_mode`):** Overrides both `locked` and `exclude_processes` without destroying `self.locked` or `self.locked_target` in memory:
      - **On entering Private Mode (`TogglePrivateMode` -> `true`):** Set `private_session_start_unix = Some(now_unix)`, reset `last_rpc_push_unix = None`, clear `current_app`, `current_resolved`, and `last_non_self` (while keeping `locked` and `locked_target` intact if already locked), and skip foreground-window polling (`detector.active_window()`) for as long as `private_mode` stays `true`.
      - **On exiting Private Mode (`TogglePrivateMode` -> `false`):** Clear `private_session_start_unix`, reset `last_rpc_push_unix = None`, and run `tick_at(now_unix)` immediately. If `locked` was active prior to Private Mode, `locked_target` resumes; otherwise, exiting from the System Tray immediately picks up the focused work window with a fresh timer, while exiting from the ZenRPC Dashboard (`win.pid == self_pid`) stays safely idle (`None`) until the user focuses another window.
      - **While Private Mode is active:**
        - `EngineCommand::ToggleLock` is a no-op (consistent with disabled Lock controls in Dashboard and Tray).
        - `sync_rpc` remains connected and sends `ActivityPayload { details: config.private_status_text, state: None, large_image: None, large_text: None, start_timestamp: private_session_start_unix }`.
        - `current_snapshot()` reports `private_mode: true`, `locked: self.locked`, `app_name: Some("Private Mode")`, `detail: Some(config.private_status_text)`, `window_title: None`, `current_process: None`, `icon_key: None`, `is_custom_mapping: false`, `session_start_unix: self.private_session_start_unix`.
   3. **Locked (`self.locked`):** Continues tracking `self.locked_target` even if the user briefly switches to a blacklisted process.
      - *Guard in `engage_lock`:* If the currently focused process is in `config.exclude_processes`, treat it like `self_pid` — never lock onto a blacklisted process; fall back to `last_non_self`.
      - *Guard in `apply_config`:* If `locked_target` matches a newly added entry in `config.exclude_processes`, disengage lock (`locked = false`, `locked_target = None`) and clear `last_non_self` if it matches as well, so newly blacklisted apps stop broadcasting immediately. Also clear `current_app` / `current_resolved` if `current_app` matches `exclude_processes`.
   4. **Normal Active Window Detection:**
      - If `win.pid == self_pid`: keep `self.current_app` (existing behavior).
      - If `self.config.is_process_excluded(&win.process_name)`: return `None` from `resolve_active_target` (independent of `clear_on_idle`), do **not** update `self.last_non_self`, and let `sync_rpc` call `clear_activity()`.
      - Otherwise resolve via `self.catalog.resolve(&win.process_name)` and update `last_non_self` and `current_app`.
   5. **Per-App Title Suppression:**
      - Both `build_activity_payload()` and `current_snapshot()` show `window_title` / `state` **only** when `self.config.show_window_title && !resolved.hide_title`.

### 4.4 System Tray (`src/tray.rs`)

1. Add `toggle_private_item: MenuItem` between `toggle_lock_item` and the separator.
2. Helper `pub fn private_toggle_label(snapshot: &EngineSnapshot) -> &'static str` returning `"Disable Private Mode"` / `"Enable Private Mode"`.
3. Update `tray_tooltip_for_snapshot(snapshot)`:
   - Paused → `"ZenRPC (Paused)"`
   - Private Mode (while active) → `"ZenRPC [Private]"`
   - Locked → `"ZenRPC [Locked]"`
   - Otherwise → `"ZenRPC"`
4. Handle `toggle_private_item` click by sending `EngineCommand::TogglePrivateMode`.
5. Mirror the Dashboard lock restriction: disable `toggle_lock_item` (`set_enabled(!snapshot.private_mode)`) while `snapshot.private_mode` is true, and update `lock_toggle_label(snapshot)` so it returns `"Unlock"` instead of `"Unlock (Private Mode)"` when `snapshot.private_mode && snapshot.locked`.
6. Keep existing Blurple/Red tray icon color driven by `snapshot.locked` so tray icon generation stays uniform.

### 4.5 Native GUI (`src/gui/`)

Follow all `AGENTS.md` Section 4 anti-slop rules (2 flat surfaces `#141518`/`#1E1F22`, `1px` `#2D3036` borders, neutral `#26282D` secondary buttons, `32px` control height, zero emojis).

1. **Top Bar (`src/gui/mod.rs`):**
   - When `snapshot.private_mode` is true, render a quiet `"Private"` indicator in `theme::STATUS_AMBER` alongside (or before) `"Locked"` on the right of the top bar.
2. **Activity Tab (`src/gui/dashboard.rs` & `src/gui/mod.rs`):**
   - Add `DashboardAction::TogglePrivateMode` wired to `EngineCommand::TogglePrivateMode`.
   - When `snapshot.private_mode && snapshot.rpc_enabled && snapshot.status != ConnectionStatus::Unconfigured`:
     - Presence card shows `icons.paint_app_logo(ui, 72.0, 10)`, heading `"Private mode"`, detail `snapshot.detail` (e.g., `"Working privately"`), the elapsed timer (if `session_start_unix` is present), and muted helper line `"Active window details hidden."` (hiding process metadata footer).
   - Action bar remains a single calm row (`700px` min-width safe):
     - `Pause RPC` / `Resume RPC`
     - `Lock app` / `Unlock` (disabled while `snapshot.private_mode` is active or no process is available)
     - `Private mode` (neutral secondary when off; subtle active label `"Exit private"` when on)
     - `Reload config`
     - Right-aligned `Hide to tray`
3. **Mappings Tab (`src/gui/mappings.rs`):**
   - In `MappingModalState`: add `hide_title: bool`, rendered as `theme::toggle_switch` or flat checkbox row `"Hide window title"` with muted hint `"Omit window title for this app even when global title sharing is enabled."`
   - In table `col_detail` (or `col_source`): when `row.mapping.hide_title` is true, display a subtle muted suffix `" (Title hidden)"` without adding a 6th table column.
   - Update `apply_mapping_edit` to accept `hide_title: bool`.
4. **Settings Tab (`src/gui/settings.rs`):**
   - Pass `active_process: Option<&str>` (sourced from `snapshot.current_process.as_deref()`) into `SettingsForm::show` so Settings can offer `"Add active"` without owning engine state.
   - Add a hairline-separated **Privacy** section between **Behavior** and **Window & startup**:
     - `Private mode status`: `setting_row` with `TextEdit` (`desired_width(250.0)`, `hint_text("Working privately")`) and helper `"Shown on Discord while Private mode is active (2–128 chars)."`. Validation rejects 1-character non-empty strings or strings > 128 UTF-8 bytes; empty resets to `"Working privately"` or prompts clearly — specifically: require `>= 2` chars after trim (with blank defaulting to `"Working privately"` only on config load, or Settings explicitly defaulting blank to `"Working privately"`? Let's validate in `parse_and_validate`: if trimmed is empty, use `DEFAULT_PRIVATE_STATUS_TEXT`; if 1 char or > 128 bytes, return clear error!).
     - `Excluded processes`: input row (`TextEdit` with `hint_text("e.g. 1password.exe or keepassxc")` + `"Add"` secondary button + `"Add active"` secondary button enabled when `active_process.is_some()`), followed by compact flat rows for each normalized entry in `exclude_processes` with a `"Remove"` red link button (`theme::quiet_link_button(..., theme::STATUS_RED)`).
   - Include `private_status_text` and `exclude_processes` in `SettingsForm::has_unsaved_changes` and `parse_and_validate`.

---

## 5. Testing Strategy (100% Offline)

- **`tests/config_tests.rs`:**
  - Backward-compatible deserialization of `v1.0.0-rust` `config.json` lacking `private_status_text`, `exclude_processes`, and `hide_title` (defaults applied; `hide_title: false` omitted on serialization).
  - Normalization and deduplication of `exclude_processes` (`"1Password.exe"` + `"1password"` -> `["1password"]`).
  - Fallback of blank/1-char `private_status_text` in `AppConfig::normalized()`.
- **`tests/mappings_tests.rs`:**
  - `ResolvedApp.hide_title` propagation for custom overrides and `matches_builtin_default` returning `false` when `hide_title == true`.
- **`tests/engine_tests.rs`:**
  - Blacklisted process clears Discord activity immediately (even when `clear_on_idle == false`), never populates `last_non_self`, and cannot be locked onto via `ToggleLock`.
  - Switching from a blacklisted process back to a normal process resumes presence cleanly.
  - Reloading/applying config with a newly blacklisted process clears `current_app` and disengages `locked_target` if it matches.
  - Per-app `hide_title == true` suppresses `ActivityPayload.state` and `EngineSnapshot.window_title` while preserving `details`, `large_image`, and `app_name`.
  - `TogglePrivateMode` overrides `locked` (preserving `locked`/`locked_target` across enter/exit while ignoring `ToggleLock` during Private Mode), skips `detector.active_window()` and clears `current_app`/`last_non_self` on enter, broadcasts `private_status_text` with `state: None` and `large_image: None`, hides real `current_process`/`window_title` in `EngineSnapshot`, and when toggled off resumes `locked_target` or detects the live window fresh (staying idle if triggered from ZenRPC `self_pid`).
- **`tests/cli_tests.rs`:**
  - `tray_tooltip_for_snapshot`, `private_toggle_label`, and `lock_toggle_label` (confirming `"Unlock"` rather than `"Unlock (Private Mode)"`) for Private Mode vs Locked vs Paused states.
- **`tests/gui_tests.rs`:**
  - `apply_mapping_edit` with `hide_title: true` on a built-in app creates a custom override, and reverting `hide_title: false` removes the redundant custom entry.
  - `SettingsForm` validation, dirty detection (`has_unsaved_changes`), and add/remove normalized `exclude_processes` behavior.

---

## 6. Left to the Implementer

- Exact widget pixel widths in `src/gui/settings.rs` and `src/gui/dashboard.rs` within the `700×480` minimum viewport budget (`cargo test` + `cargo clippy --all-targets -- -D warnings` + `cargo build --release`).
- Exact helper method names internal to `SettingsForm` for adding/removing blacklist entries.
