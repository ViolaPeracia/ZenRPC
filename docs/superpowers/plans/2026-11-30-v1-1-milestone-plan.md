# Milestone `v1.1` Master Implementation Plan (`#16`, `#17`, `#37`, `#33`)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver all four issues of Milestone `v1.1` (`#16` Privacy Filtering, `#17` Rotating File Logging, `#37` Smart Detection, `#33` Richer Presence) on branch `v1.1` with zero new external crates and full backward compatibility with `v1.0.0-rust`.

**Architecture:** Execute in four independent, shippable waves on top of a unified `AppConfig` schema (`src/config.rs`), unified `PresenceEngine` precedence hierarchy (`Paused > Private Mode > Manual Status > Locked > Idle Timeout > Blacklist > Title Rules > Auto` in `src/engine.rs`), and channel-only GUI/tray updates (`src/tray.rs`, `src/gui/*`).

**Tech Stack:** Rust (edition 2024), `serde`/`serde_json`, `crossbeam-channel`, `discord-rich-presence` (`1.1.0`), `tracing`/`tracing-subscriber` (`0.3`), `windows` (`0.62`), `eframe`/`egui` (`0.37`), `tray-icon` (`0.27`).

**Specs:**
- Master spec: [docs/superpowers/specs/2026-11-30-v1-1-milestone-design.md](../specs/2026-11-30-v1-1-milestone-design.md)
- Detailed Wave 1 (`#16`) spec & step plan: [2026-11-30-privacy-filtering-design.md](../specs/2026-11-30-privacy-filtering-design.md), [2026-11-30-privacy-filtering.md](2026-11-30-privacy-filtering.md)

## Global Constraints

- Zero new third-party dependencies in `Cargo.toml` (only add `"Win32_UI_Input_KeyboardAndMouse"` and `"Win32_System_SystemInformation"` to existing `windows = "0.62"`).
- Single-owner RPC actor: only `src/engine.rs` owns `Box<dyn RpcClient>` and `Box<dyn WindowDetector>`.
- Backward compatibility: `v1.0.0-rust` `config.json` files deserialize cleanly with `#[serde(default)]`; default/false/empty optional fields on `AppMapping` are omitted on serialization.
- Config & path safety: atomic saves only, never overwrite corrupt JSON, sanitize icon keys (`[a-zA-Z0-9_-]`), validate button URLs strictly to `https://`, and keep zero `.unwrap()`/`.expect()` on runtime inputs or I/O.
- Win32 FFI safety: every `unsafe` block requires a `// SAFETY:` comment and RAII handle cleanup.
- Anti-slop UI: 2 flat elevation levels (`#141518` -> `#1E1F22`), `1px` `#2D3036` hairline borders, neutral `#26282D` controls, zero emojis, `700×480` min-size safe.
- Verification gate after every wave: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`.

## Review Focus

1. **Multibyte UTF-8 & invalid field lengths across privacy/buttons/status:** 1-char or `> 128`-byte `private_status_text`, `> 32`-byte button labels, and non-`https://` (`javascript:`, `http://`, whitespace) button URLs must be rejected or sanitized safely without splitting UTF-8 char boundaries (Tasks 1, 5, 11).
2. **State precedence collisions across `Private Mode`, `Manual Status`, `Locked`, `Idle`, and `Blacklist`:** `Private Mode` must mask `Manual Status` and `Locked` without losing them; `ApplyConfig` blacklisting a `Locked` target must disengage lock immediately; `Idle Timeout` must not wipe explicit `Manual Status` or `Locked` (Tasks 3, 9, 12).
3. **Log rotation failure & startup ordering (`#17`):** Unwritable log directory or missing permissions must never panic or block ZenRPC startup, and `load_config` must run before `init_logging` so startup/runtime errors reach `zenrpc.log` (Tasks 6, 7).
4. **32-bit `GetLastInputInfo` tick wraparound & `ApplicationFrameHost.exe` edge cases (`#37`):** `dwTime` wraparound after 49.7 days uptime must use `wrapping_sub`, and UWP child lookup must never leak handles or return a zero/self PID (Task 9).
5. **Title-rule timer resets (`#37`):** Switching from Chrome `YouTube` to Chrome `GitHub` via distinct `title_rules` must reset `start_unix`, whereas switching between two non-matching Chrome tabs must preserve the continuous Chrome session timer (Task 8).

---

## Wave 1 — `#16` Privacy Filtering (Tasks 1–5)

Execute Tasks 1–5 from [docs/superpowers/plans/2026-11-30-privacy-filtering.md](2026-11-30-privacy-filtering.md) verbatim:

- [ ] **Task 1:** Configuration schema & normalization (`DEFAULT_PRIVATE_STATUS_TEXT`, `AppMapping::hide_title`, `AppConfig::{private_status_text, exclude_processes}`, `normalize_process_list`, `is_process_excluded`) — `src/config.rs`, `src/mappings.rs`, `tests/config_tests.rs`.
- [ ] **Task 2:** Per-app `hide_title` propagation in `MappingCatalog` / `ResolvedApp` — `src/mappings.rs`, `tests/mappings_tests.rs`.
- [ ] **Task 3:** Privacy state machine in `PresenceEngine` (`TogglePrivateMode`, blacklist clear & lock guard, `apply_config` blacklist cleanup, per-app title suppression) — `src/engine.rs`, `tests/engine_tests.rs`.
- [ ] **Task 4:** System Tray & Activity Dashboard Private Mode controls (disabling Lock in Tray & Dashboard while Private Mode is active) — `src/tray.rs`, `src/gui/dashboard.rs`, `src/gui/mod.rs`, `tests/cli_tests.rs`.
- [ ] **Task 5:** Mappings `hide_title` toggle & Settings **Privacy** section (`Private mode status`, `Excluded processes` Add / Add active / Remove) — `src/gui/mappings.rs`, `src/gui/settings.rs`, `src/gui/mod.rs`, `tests/gui_tests.rs`.

**Wave 1 Gate:** `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets`.

---

## Wave 2 — `#17` Persistent Rotating File Logging (Tasks 6–7)

### Task 6: Config Field & Size-Rotating `std::fs` Log Writer

**Files:**
- Create: `src/logging.rs`
- Modify: `src/lib.rs` (export `pub mod logging;`)
- Modify: `src/config.rs` (`log_to_file: bool`, `logs_dir_for_config`)
- Test: `tests/config_tests.rs`

**Interfaces:**
- Consumes: `std::fs`, `std::io::Write`, `tracing_subscriber::fmt::MakeWriter`
- Produces:
  - `AppConfig::log_to_file: bool` (default `false`)
  - `pub fn logs_dir_for_config(config_path: &Path) -> PathBuf`
  - `pub const DEFAULT_LOG_MAX_BYTES: u64 = 1_048_576;`
  - `pub const DEFAULT_LOG_BACKUP_COUNT: usize = 2;`
  - `pub struct RotatingFileWriter` (implements `Clone`, `std::io::Write`, and `tracing_subscriber::fmt::MakeWriter<'_>`)
  - `pub fn RotatingFileWriter::open(dir: &Path, file_name: &str, max_bytes: u64, backups: usize) -> std::io::Result<Self>`

- [ ] **Step 1: Write failing tests in `tests/config_tests.rs`**

```rust
#[test]
fn rotating_file_writer_rotates_on_byte_limit_and_caps_backup_count() {
    let dir = TempDir::new().expect("temp dir");
    let mut writer = RotatingFileWriter::open(dir.path(), "zenrpc.log", 32, 2)
        .expect("open rotating writer");

    for i in 0..6 {
        writeln!(writer, "entry-{i:02}-payload-bytes").expect("write log line");
    }
    writer.flush().expect("flush");

    assert!(dir.path().join("zenrpc.log").is_file());
    assert!(dir.path().join("zenrpc.log.1").is_file());
    assert!(dir.path().join("zenrpc.log.2").is_file());
    assert!(!dir.path().join("zenrpc.log.3").exists());
}

#[test]
fn log_to_file_defaults_false_and_logs_dir_is_sibling_to_config() {
    let cfg = AppConfig::default();
    assert!(!cfg.log_to_file);
    assert_eq!(
        logs_dir_for_config(Path::new("C:/ZenRPC/config.json")),
        PathBuf::from("C:/ZenRPC/logs")
    );
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test config_tests`
Expected: FAIL (`logging` module, `RotatingFileWriter`, `log_to_file`, `logs_dir_for_config` missing).

- [ ] **Step 3: Implement `src/logging.rs`, `src/config.rs`, and `src/lib.rs`**

1. In `src/config.rs`: add `#[serde(default)] pub log_to_file: bool` to `AppConfig` and `pub fn logs_dir_for_config(config_path: &Path) -> PathBuf`.
2. In `src/logging.rs`: implement `RotatingFileWriter` backed by `Arc<Mutex<RotatingInner>>`:
   - Creates `dir` via `fs::create_dir_all`, opens `<dir>/<file_name>` in append mode, tracks current byte length.
   - Before writing `buf`, if `current_len + buf.len() > max_bytes && current_len > 0`, flushes/closes file, removes oldest backup `.<backups>`, shifts `.(k-1)` → `.k` down to `.1`, renames active file to `.1`, and opens a fresh active file.
   - Implements `MakeWriter<'_>` returning a cloned handle so `tracing_subscriber::fmt::layer().with_ansi(false).with_writer(writer)` works cleanly with zero extra crates.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --all-targets`
Expected: PASS.

- [ ] **Step 5: Commit Task 6**

```bash
git add src/logging.rs src/lib.rs src/config.rs tests/config_tests.rs
git commit -m "feat(logging): add opt-in config flag and size-rotating file writer (#17)"
```

---

### Task 7: Startup Logger Wiring (`src/main.rs`) & Settings Toggle (`src/gui/settings.rs`)

**Files:**
- Modify: `src/main.rs:32-40, 138-180`
- Modify: `src/gui/settings.rs:180-285, 412-505`
- Test: `tests/gui_tests.rs`

**Interfaces:**
- Consumes: `zenrpc::config::{AppConfig::log_to_file, logs_dir_for_config}`, `zenrpc::logging::{RotatingFileWriter, DEFAULT_LOG_MAX_BYTES, DEFAULT_LOG_BACKUP_COUNT}`
- Produces: `SettingsForm::log_to_file: bool`, startup `init_logging(log_to_file: bool, logs_dir: &Path)`

- [ ] **Step 1: Write failing test in `tests/gui_tests.rs`**

```rust
#[test]
fn settings_form_tracks_log_to_file_dirty_state_and_persists() {
    let base = AppConfig::default();
    let mut form = SettingsForm::from_config(&base);
    assert!(!form.log_to_file);
    assert!(!form.has_unsaved_changes(&base));

    form.log_to_file = true;
    assert!(form.has_unsaved_changes(&base));
    let parsed = form.parse_and_validate(&base).expect("valid settings");
    assert!(parsed.log_to_file);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test gui_tests`
Expected: FAIL (`SettingsForm` has no field `log_to_file`).

- [ ] **Step 3: Wire startup logging and Settings UI**

1. **`src/main.rs`:**
   - Move `resolve_config_path` and `load_config` *before* `init_logging(cfg.log_to_file, &logs_dir_for_config(&config_path))` (preserve the exact `Headless`/`Tray` exit vs `Gui`/`Minimized` fallback behavior; log any startup config error immediately after `init_logging` returns).
   - Compose `tracing_subscriber::registry().with(filter).with(console_layer)` and optionally `.with(file_layer)` when `log_to_file` is true and `RotatingFileWriter::open(...)` succeeds; on `Err(err)`, log a warning to console and continue without panicking.
2. **`src/gui/settings.rs`:**
   - Add `pub log_to_file: bool` to `SettingsForm`, include in `from_config_with_autostart`, `has_unsaved_changes`, and `parse_and_validate`.
   - Under **Window & startup**, add toggle row `"Write rotating log file"` with muted hint `"Applies on next launch (max 1 MB, 2 backups)."`
   - In the Settings sticky footer right links, add `"Open logs folder"` using `logs_dir_for_config(config_path)` (creating dir if needed and calling `platform::open_path_externally`).

- [ ] **Step 4: Run Wave 2 verification gate**

Run: `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets`
Expected: PASS (exit 0, zero warnings).

- [ ] **Step 5: Commit Task 7**

```bash
git add src/main.rs src/gui/settings.rs tests/gui_tests.rs
git commit -m "feat(logging,gui): wire rotating file logs at startup and add Settings toggle (#17)"
```

---

## Wave 3 — `#37` Smart Detection: Title Rules, Windows UWP & Real Idle/AFK (Tasks 8–10)

### Task 8: `TitleRule` Schema, `MappingCatalog::resolve_with_title` & Timer Identity

**Files:**
- Modify: `src/config.rs` (`TitleRule`, `AppConfig::title_rules`)
- Modify: `src/mappings.rs` (`MappingCatalog::new_with_title_rules`, `resolve_with_title`)
- Modify: `src/engine.rs` (store `matched_rule_idx: Option<usize>` on `TrackedApp`, reset timer when `(normalized_proc, matched_rule_idx)` changes)
- Test: `tests/mappings_tests.rs`, `tests/engine_tests.rs`

**Interfaces:**
- Consumes: `crate::mappings::normalize_lookup_key`, `crate::mappings::sanitize_icon_key`
- Produces:
  - `pub struct TitleRule { pub process: String, pub title_contains: String, pub name: String, pub icon: String, pub detail: String, #[serde(default, skip_serializing_if = "is_false")] pub hide_title: bool }`
  - `AppConfig::title_rules: Vec<TitleRule>`
  - `pub fn MappingCatalog::with_title_rules(user_mappings: &BTreeMap<String, AppMapping>, title_rules: &[TitleRule]) -> Self`
  - `pub fn MappingCatalog::resolve_with_title(&self, proc_name: &str, title: &str) -> (ResolvedApp, Option<usize>)`

- [ ] **Step 1: Write failing tests in `tests/mappings_tests.rs` and `tests/engine_tests.rs`**

1. In `tests/mappings_tests.rs`:
   - `title_rule_matches_case_insensitively_before_process_mapping`: Chrome with `"Lo-fi Hip Hop - YouTube"` resolves via `TitleRule { process: "chrome.exe", title_contains: "youtube", name: "YouTube", icon: "youtube", detail: "Watching video", hide_title: false }` returning `Some(0)`; Chrome with `"Rust Docs"` falls back to built-in `"Google Chrome"` returning `None`; wildcard `process: "*"` matches any executable.
2. In `tests/engine_tests.rs`:
   - `title_rule_transition_inside_same_browser_resets_session_timer_while_unmatched_tabs_keep_timer`:
     - `chrome.exe` `"YouTube - Song"` at `t = 1000` → `start_timestamp == 1000`, `details == "Watching video"`.
     - `chrome.exe` `"GitHub - ZenRPC"` (2nd title rule) at `t = 1020` → `start_timestamp == 1020`, `details == "Reviewing code"`.
     - `chrome.exe` `"Docs Page 1"` (unmatched) at `t = 1040` → `start_timestamp == 1040`, then `"Docs Page 2"` (also unmatched) at `t = 1060` → `start_timestamp == 1040` (continuous).

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test mappings_tests --test engine_tests`
Expected: FAIL (`TitleRule`, `with_title_rules`, `resolve_with_title` missing).

- [ ] **Step 3: Implement `TitleRule`, `resolve_with_title`, and engine timer identity**

1. Add `TitleRule` and `AppConfig::title_rules` in `src/config.rs`; normalize `rule.process` (`"*"` or `normalize_lookup_key`), trim `title_contains`, and drop rules with empty `process` or empty `title_contains` in `AppConfig::normalized()`.
2. In `src/mappings.rs`: store normalized `title_rules` inside `MappingCatalog`, add `with_title_rules` (keeping `MappingCatalog::new` calling `with_title_rules(user_mappings, &[])` for zero caller churn), and implement `resolve_with_title(proc_name, title) -> (ResolvedApp, Option<usize>)` using case-insensitive substring matching (`shortcut: substring title match only, upgrade to glob/regex if complex patterns are requested`).
3. In `src/engine.rs`: initialize `self.catalog` via `MappingCatalog::with_title_rules(&self.config.custom_mappings, &self.config.title_rules)`, add `matched_rule_idx: Option<usize>` to `TrackedApp`, and compare both `normalize_lookup_key(&cur.process_name) == normalize_lookup_key(&win.process_name)` and `cur.matched_rule_idx == next_rule_idx` when preserving `start_unix`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --all-targets`
Expected: PASS.

- [ ] **Step 5: Commit Task 8**

```bash
git add src/config.rs src/mappings.rs src/engine.rs tests/mappings_tests.rs tests/engine_tests.rs
git commit -m "feat(mappings,engine): add title-based matching rules with per-rule session timers (#37)"
```

---

### Task 9: Windows UWP Resolution & Real Idle/AFK Detection (`GetLastInputInfo`)

**Files:**
- Modify: `Cargo.toml:27-35` (add `"Win32_UI_Input_KeyboardAndMouse"`, `"Win32_System_SystemInformation"`)
- Modify: `src/config.rs` (`MIN_IDLE_TIMEOUT_SECS = 60`, `AppConfig::idle_timeout_secs: u64`)
- Modify: `src/detector/mod.rs` (`WindowDetector::idle_secs` default method)
- Modify: `src/detector/windows.rs` (UWP `ApplicationFrameHost.exe` child lookup + `GetLastInputInfo` + `GetTickCount64` with wraparound helper)
- Modify: `src/engine.rs` (apply `idle_timeout_secs` in `resolve_active_target` when `!locked`)
- Test: `tests/detector_tests.rs`, `tests/engine_tests.rs`, `tests/config_tests.rs`

**Interfaces:**
- Consumes: `WindowDetector::idle_secs(&mut self) -> Option<u64>`, `AppConfig::idle_timeout_secs`
- Produces:
  - `pub const MIN_IDLE_TIMEOUT_SECS: u64 = 60;`
  - `pub fn compute_idle_secs_from_ticks(now_tick_ms: u64, last_input_tick_ms: u32) -> u64` (pure unit-testable helper in `src/detector/windows.rs` or `src/detector/mod.rs`)

- [ ] **Step 1: Write failing tests in `tests/detector_tests.rs`, `tests/config_tests.rs`, and `tests/engine_tests.rs`**

1. In `tests/detector_tests.rs`:
   - `idle_tick_calculation_handles_normal_and_u32_wraparound`:
     - `compute_idle_secs_from_ticks(120_000, 60_000) == 60`
     - Wraparound across `u32::MAX`: `now_tick_ms = u64::from(u32::MAX) + 5_001` (`last_input = u32::MAX - 5_000`) → `10` seconds.
2. In `tests/config_tests.rs`:
   - `idle_timeout_secs` keeps `0` as disabled and clamps non-zero values to `60..=86_400`.
3. In `tests/engine_tests.rs`:
   - `real_idle_timeout_clears_auto_presence_and_resets_timer_on_return_but_respects_lock`:
     - Override `MockDetector::idle_secs()` to return a controllable `Option<u64>`.
     - With `idle_timeout_secs = 60`: active `Code.exe` at `t = 1000` → at `t = 1065` with `idle_secs = Some(60)` → `clear_activity` called, `current_process == None`.
     - Input resumes (`idle_secs = Some(0)`) at `t = 1070` → `Code.exe` broadcasts again with fresh `start_timestamp == 1070`.
     - When `locked == true`, `idle_secs = Some(120)` does **not** clear `locked_target`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test detector_tests --test config_tests --test engine_tests`
Expected: FAIL (`compute_idle_secs_from_ticks`, `idle_secs`, `idle_timeout_secs` missing).

- [ ] **Step 3: Implement UWP lookup, `GetLastInputInfo`, and engine idle timeout**

1. Add `"Win32_UI_Input_KeyboardAndMouse"` and `"Win32_System_SystemInformation"` to `[target.'cfg(windows)'.dependencies].windows.features` in `Cargo.toml`.
2. Add `pub const MIN_IDLE_TIMEOUT_SECS: u64 = 60;` and `#[serde(default)] pub idle_timeout_secs: u64` to `AppConfig` (`normalized()` leaves `0` as `0` and clamps `>= 1` into `MIN_IDLE_TIMEOUT_SECS..=MAX_INTERVAL_SECS`).
3. Add `fn idle_secs(&mut self) -> Option<u64> { None }` and `pub fn compute_idle_secs_from_ticks(now_tick_ms: u64, last_input_tick_ms: u32) -> u64` in `src/detector/mod.rs`.
4. In `src/detector/windows.rs`:
   - In `window_from_hwnd`: if `process_name.eq_ignore_ascii_case("ApplicationFrameHost.exe")`, run `resolve_uwp_child_pid(hwnd, pid)` using `EnumChildWindows` + `GetClassNameW` + `GetWindowThreadProcessId` (preferring class `Windows.UI.Core.CoreWindow` with `child_pid != host_pid && child_pid != 0`, falling back to first distinct child PID) and resolve via `process_name_for_pid(child_pid)` with explicit `// SAFETY:` comments.
   - Implement `WindowsDetector::idle_secs(&mut self)` using `GetLastInputInfo` + `GetTickCount64` → `compute_idle_secs_from_ticks`.
5. In `src/engine.rs`: in `resolve_active_target` (only when `!self.locked`), if `self.config.idle_timeout_secs > 0 && self.detector.idle_secs().is_some_and(|s| s >= self.config.idle_timeout_secs)`, return `None`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --all-targets`
Expected: PASS.

- [ ] **Step 5: Commit Task 9**

```bash
git add Cargo.toml src/config.rs src/detector/mod.rs src/detector/windows.rs src/engine.rs tests/config_tests.rs tests/detector_tests.rs tests/engine_tests.rs
git commit -m "feat(detector,engine): resolve Windows UWP apps and add GetLastInputInfo idle timeout (#37)"
```

---

### Task 10: Smart Detection GUI (`Idle timeout` in Settings & `Title rules` Editor in Mappings)

**Files:**
- Modify: `src/gui/settings.rs` (`idle_timeout_text`, validation `0` or `60..=86_400`, Behavior row)
- Modify: `src/gui/mappings.rs` (compact `"Title rules"` modal/editor button in toolbar for adding/editing/removing `TitleRule` entries safely via `save_config_safely`)
- Test: `tests/gui_tests.rs`

**Interfaces:**
- Consumes: `AppConfig::{idle_timeout_secs, title_rules}`, `MIN_IDLE_TIMEOUT_SECS`, `TitleRule`
- Produces: `SettingsForm::idle_timeout_text`, `pub fn apply_title_rule_edit(...) -> Result<AppConfig, String>`

- [ ] **Step 1: Write failing tests in `tests/gui_tests.rs`**

1. `settings_idle_timeout_validation_allows_zero_and_enforces_min_60`:
   - `"0"` → `Ok(0)`, `"30"` → `Err`, `"60"` → `Ok(60)`, `"86401"` → `Err`.
2. `apply_title_rule_edit_validates_required_fields_and_icon_key`:
   - Rejects empty `process`, empty `title_contains`, or hostile icon key (`"../bad"`).
   - Appends / updates / removes `TitleRule` cleanly.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test gui_tests`
Expected: FAIL.

- [ ] **Step 3: Implement Settings idle timeout row and Mappings `"Title rules"` modal**

1. In `src/gui/settings.rs`: add `pub idle_timeout_text: String` to `SettingsForm`, validate `0` or `MIN_IDLE_TIMEOUT_SECS..=MAX_INTERVAL_SECS`, and add `"Idle timeout (seconds)"` row under **Behavior**.
2. In `src/gui/mappings.rs`: add `"Title rules (N)"` secondary button next to `"Add mapping"` opening a clean flat modal listing `config.title_rules` with Add/Remove controls backed by `apply_title_rule_edit` and `save_config_safely` (preserving corrupt-config protection).

- [ ] **Step 4: Run Wave 3 verification gate**

Run: `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets`
Expected: PASS (exit 0, zero warnings).

- [ ] **Step 5: Commit Task 10**

```bash
git add src/gui/settings.rs src/gui/mappings.rs tests/gui_tests.rs
git commit -m "feat(gui): add Idle timeout setting and Title rules editor (#37)"
```

---

## Wave 4 — `#33` Richer Presence: `ActivityType`, `small_image`, Buttons & Manual Status (Tasks 11–13)

### Task 11: Richer Activity Schema, Strict URL Validation & Discord IPC Mapping

**Files:**
- Modify: `src/config.rs` (`PresenceActivityType`, `PresenceButton`, `is_valid_https_button_url`, optional fields on `AppMapping` & `TitleRule`)
- Modify: `src/mappings.rs` (propagate `activity_type`, `small_image`, `small_text`, `buttons` into `ResolvedApp`)
- Modify: `src/rpc.rs` (extend `ActivityPayload` and map into `activity::ActivityType`, `Assets::{small_image, small_text}`, `activity::Button`)
- Test: `tests/config_tests.rs`, `tests/mappings_tests.rs`, `tests/engine_tests.rs`

**Interfaces:**
- Consumes: `discord_rich_presence::activity::{ActivityType, Button}`, `sanitize_icon_key`, `sanitize_discord_field`
- Produces:
  - `pub enum PresenceActivityType { Playing, Listening, Watching, Competing }`
  - `pub struct PresenceButton { pub label: String, pub url: String }`
  - `pub fn is_valid_https_button_url(url: &str) -> bool`
  - Extended `ActivityPayload { details, state, large_image, large_text, small_image, small_text, activity_type, buttons, start_timestamp }`

- [ ] **Step 1: Write failing tests in `tests/config_tests.rs` and `tests/engine_tests.rs`**

1. `button_url_validation_accepts_https_and_rejects_unsafe_schemes`:
   - Accepts `"https://github.com/ViolaPeracia/ZenRPC"`.
   - Rejects `"http://example.com"`, `"javascript:alert(1)"`, `"https://"`, `"https://exa mple.com"`, `> 512`-byte URLs.
2. `rich_presence_fields_propagate_from_mapping_to_activity_payload_and_cap_two_buttons`:
   - Mapping with `Watching`, `small_image: "zen"`, `small_text: "Focus"`, and 3 buttons (1 invalid `http://`, 2 valid `https://`, plus extra) produces `ActivityPayload` with `Watching`, `small_image: Some("zen")`, `small_text: Some("Focus")`, and at most 2 valid `https://` buttons with UTF-8-safe labels (`<= 32` bytes).

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test config_tests --test engine_tests`
Expected: FAIL.

- [ ] **Step 3: Implement richer schema, sanitization, and `DiscordRpcClient::set_activity` mapping**

1. Add `PresenceActivityType`, `PresenceButton`, `is_valid_https_button_url`, and optional fields on `AppMapping` & `TitleRule` (with `skip_serializing_if` so defaults stay omitted in JSON).
2. Propagate sanitized `activity_type`, `small_image` (via `sanitize_icon_key`), `small_text`, and validated `buttons` (capped at 2) through `ResolvedApp` (`src/mappings.rs`) and `ActivityPayload` (`src/rpc.rs`).
3. In `DiscordRpcClient::set_activity` (`src/rpc.rs`): attach `.activity_type(...)`, `.small_image(...)` / `.small_text(...)` on `activity::Assets`, and `.buttons(...)` when non-empty.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --all-targets`
Expected: PASS.

- [ ] **Step 5: Commit Task 11**

```bash
git add src/config.rs src/mappings.rs src/rpc.rs src/engine.rs tests/config_tests.rs tests/mappings_tests.rs tests/engine_tests.rs
git commit -m "feat(rpc,config): add ActivityType, small_image, and validated HTTPS buttons (#33)"
```

---

### Task 12: Manual / Custom Status Mode in `PresenceEngine`

**Files:**
- Modify: `src/engine.rs` (`ManualStatus`, `EngineCommand::SetManualStatus`, `EngineSnapshot::{manual_mode, activity_type}`)
- Test: `tests/engine_tests.rs`

**Interfaces:**
- Consumes: `PresenceActivityType`, `PresenceButton`, `ActivityPayload` (Task 11)
- Produces:
  - `pub struct ManualStatus { pub name: String, pub detail: String, pub state: Option<String>, pub icon_key: Option<String>, pub activity_type: PresenceActivityType, pub buttons: Vec<PresenceButton> }`
  - `EngineCommand::SetManualStatus(Option<ManualStatus>)`
  - `EngineSnapshot::{manual_mode: bool, activity_type: PresenceActivityType}`

- [ ] **Step 1: Write failing tests in `tests/engine_tests.rs`**

1. `manual_status_overrides_detector_and_idle_until_cleared`:
   - `SetManualStatus(Some(...))` broadcasts manual `details`/`state`/`icon`/`activity_type`/`buttons` and keeps its own `start_unix` even when foreground window switches or `idle_secs >= idle_timeout_secs`.
   - `SetManualStatus(None)` returns cleanly to active window detection (or `locked_target` if previously locked).
2. `private_mode_overrides_manual_status_and_restores_it_on_exit`:
   - Enable Manual Status → `TogglePrivateMode` (ON) → Discord shows `"Working privately"`, `snapshot.private_mode == true`.
   - `TogglePrivateMode` (OFF) → resumes Manual Status with its original timestamp.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test engine_tests`
Expected: FAIL.

- [ ] **Step 3: Implement `ManualStatus` inside `PresenceEngine` (`src/engine.rs`)**

Store `manual_status: Option<(ManualStatus, i64)>` on `PresenceEngine`, handle `EngineCommand::SetManualStatus`, enforce precedence (`Paused > Private Mode > Manual Status > Locked > Idle > Auto`), and expose `manual_mode` + `activity_type` in `EngineSnapshot`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --test engine_tests`
Expected: PASS.

- [ ] **Step 5: Commit Task 12**

```bash
git add src/engine.rs tests/engine_tests.rs
git commit -m "feat(engine): add Manual/Custom Status mode with unified precedence (#33)"
```

---

### Task 13: Richer Presence GUI, Tray Polish, Docs Sync & Full Release Verification

**Files:**
- Modify: `src/gui/mappings.rs` (`Activity type` selector + collapsible `Advanced (small icon & buttons)` section in Mapping modal)
- Modify: `src/gui/dashboard.rs`, `src/gui/mod.rs` (`Custom status` button + compact modal on Activity tab; activity-type prefix label on preview card)
- Modify: `src/tray.rs` (show `"Clear Custom Status"` or tooltip `"ZenRPC [Custom]"` when `manual_mode` is active)
- Modify: `Cargo.toml` (`version = "1.1.0"`), `docs/ROADMAP.md`, `docs/ARCHITECTURE.md`, `README.md`
- Test: `tests/gui_tests.rs`, `tests/cli_tests.rs`

**Interfaces:**
- Consumes: `ManualStatus`, `EngineCommand::SetManualStatus`, `EngineSnapshot::{manual_mode, activity_type}`, `PresenceActivityType`, `PresenceButton`
- Produces: Complete `v1.1.0` desktop utility passing all verification gates.

- [ ] **Step 1: Write failing tests in `tests/gui_tests.rs` and `tests/cli_tests.rs`**

1. `tests/gui_tests.rs`: `apply_mapping_edit` persists `activity_type`, `small_image`, `small_text`, and validated `buttons`, rejecting invalid button URLs cleanly; `validate_manual_status` trims and validates inputs.
2. `tests/cli_tests.rs`: `tray_tooltip_for_snapshot` reports `"ZenRPC [Custom]"` when `manual_mode && !private_mode`.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test gui_tests --test cli_tests`
Expected: FAIL.

- [ ] **Step 3: Implement GUI, Tray, and `v1.1.0` documentation updates**

1. Update Mapping modal (`src/gui/mappings.rs`) with `Activity type` selector and a flat collapsible `"Advanced (small icon & buttons)"` block (max 2 button rows with clear URL error messages).
2. Add `"Custom status"` button + modal on Activity tab (`src/gui/dashboard.rs`, `src/gui/mod.rs`) dispatching `EngineCommand::SetManualStatus`.
3. Update `src/tray.rs` tooltip (`"ZenRPC [Custom]"`) and optional `"Clear Custom Status"` menu state.
4. Bump `Cargo.toml` version to `"1.1.0"` and update `docs/ROADMAP.md` (check off `#16`, `#17`, `#37`, `#33`), `docs/ARCHITECTURE.md`, and `README.md`.

- [ ] **Step 4: Run Full Verification Gate & Release Build**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release
```
Expected: All 4 commands exit `0` with zero warnings and zero test failures.

- [ ] **Step 5: Commit Task 13**

```bash
git add Cargo.toml src/gui/mappings.rs src/gui/dashboard.rs src/gui/mod.rs src/tray.rs tests/gui_tests.rs tests/cli_tests.rs docs/ROADMAP.md docs/ARCHITECTURE.md README.md
git commit -m "feat(gui,tray): add richer presence UI, Custom Status, and v1.1.0 docs (#33)"
```
