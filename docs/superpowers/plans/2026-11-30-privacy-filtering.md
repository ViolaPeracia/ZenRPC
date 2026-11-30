# Privacy Filtering (`#16`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement local privacy filtering (`exclude_processes` blacklist, per-app `hide_title`, and Private Mode with configurable `private_status_text`) across config, mapping catalog, presence engine, system tray, and native `egui` GUI.

**Architecture:** Extend `AppConfig` and `AppMapping` with backward-compatible `#[serde(default)]` fields normalized in one place (`src/config.rs`), propagate `hide_title` through `MappingCatalog::resolve` (`src/mappings.rs`), enforce strict precedence (`Paused > Private Mode > Locked > Blacklist > Normal`) inside the single-owner `PresenceEngine` actor (`src/engine.rs`), and expose controls cleanly via channel-only commands in `SystemTrayController` (`src/tray.rs`) and `src/gui/*`.

**Tech Stack:** Rust (edition 2024), `serde`/`serde_json`, `crossbeam-channel`, `eframe`/`egui` (`0.37`), `tray-icon` (`0.27`), offline integration tests in `tests/`.

**Spec:** [docs/superpowers/specs/2026-11-30-privacy-filtering-design.md](../specs/2026-11-30-privacy-filtering-design.md)

## Global Constraints

- Single-owner RPC actor: only `src/engine.rs` owns `Box<dyn RpcClient>` and `Box<dyn WindowDetector>`; GUI and tray communicate strictly via `EngineCommand` and read `EngineSnapshot`.
- Backward compatibility: existing `v1.0.0-rust` `config.json` files lacking new fields must deserialize cleanly; `hide_title: false` must be skipped during serialization so `custom_mappings` stays clean.
- Config safety: never dump defaults into `config.json`, save atomically, and never overwrite corrupt JSON.
- Zero `.unwrap()` / `.expect()` on runtime inputs, file I/O, or IPC payloads.
- Anti-slop UI (`src/gui/*`): 2 flat elevation levels (`#141518` -> `#1E1F22`), `1px` `#2D3036` hairline borders, neutral `#26282D` secondary buttons, zero emojis, `32px` control heights, and `700×480` minimum viewport safety.
- Verification gate: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --all-targets` (100% offline, no Discord or display required) plus `cargo build --release` at completion.

## Review Focus

1. **Invalid / multibyte `private_status_text`:** Empty, 1-char (`"x"`), or `> 128` UTF-8 byte Vietnamese/emoji strings must fall back safely in `AppConfig::normalized()`, be rejected cleanly by `SettingsForm::parse_and_validate()` when invalid, and truncate cleanly on char boundaries when building `ActivityPayload` (pinned in Task 1, Task 3, Task 5).
2. **Case / `.exe` variants and duplicates in `exclude_processes`:** Entries such as `["1Password.EXE", "1password", "  keepassxc.exe "]` must deduplicate to `["1password", "keepassxc"]` and match `"1password.exe"` / `"KeePassXC.exe"` uniformly (pinned in Task 1, Task 3).
3. **Focusing ZenRPC (`self_pid`) after a blacklisted app or exiting Private Mode from Dashboard:** `self_pid` must never revive a cleared blacklisted app or leak the pre-private window on Dashboard exit (pinned in Task 3).
4. **Live config update (`ApplyConfig` / `ReloadConfig`) blacklisting the active or locked app:** Must immediately clear `current_app`, disengage `locked_target`, and drop matching `last_non_self` without waiting for a window switch (pinned in Task 3).
5. **Toggling `Private Mode` while `Paused` (`rpc_enabled = false`) and resuming later:** Must retain `private_mode` without connecting while paused, then broadcast `private_status_text` immediately on `ToggleRpc` resume (pinned in Task 3).

---

### Task 1: Configuration Schema, Normalization & Caller Compatibility

**Files:**
- Modify: `src/config.rs:30-175`
- Modify: `src/mappings.rs:65-67` (make `normalize_lookup_key` `pub`)
- Modify: `src/gui/mappings.rs:993-997`, `src/gui/settings.rs:270-279` (add `..Default::default()` / preserve new `AppConfig` fields so crate compiles)
- Test: `tests/config_tests.rs:190-243`, `tests/mappings_tests.rs`, `tests/gui_tests.rs` (update struct literals cleanly)

**Interfaces:**
- Consumes: `crate::mappings::normalize_lookup_key(raw: &str) -> String`, `crate::rpc::DISCORD_MIN_FIELD_CHARS`
- Produces:
  - `pub const DEFAULT_PRIVATE_STATUS_TEXT: &str = "Working privately";`
  - `AppMapping { name: String, icon: String, detail: String, #[serde(default, skip_serializing_if = "is_false")] pub hide_title: bool }`
  - `AppConfig { ..., #[serde(default = "default_private_status_text")] pub private_status_text: String, #[serde(default)] pub exclude_processes: Vec<String> }`
  - `pub fn normalize_process_list(entries: &[String]) -> Vec<String>`
  - `pub fn AppConfig::is_process_excluded(&self, proc_name: &str) -> bool`

- [ ] **Step 1: Write failing tests in `tests/config_tests.rs`**

Add tests checking backward-compatible deserialization, `hide_title: false` omission on serialization, `normalize_process_list` deduplication/normalization, `is_process_excluded` matching, and `private_status_text` fallback:

```rust
#[test]
fn privacy_fields_default_on_v1_config_and_omit_false_hide_title() {
    let dir = TempDir::new().expect("temp dir");
    let path = dir.path().join("v1_config.json");
    fs::write(
        &path,
        r#"{
            "client_id": "123456789012345678",
            "custom_mappings": {
                "mytool.exe": { "name": "My Tool", "icon": "mytool", "detail": "Building" }
            }
        }"#,
    )
    .expect("write v1 config");

    let loaded = load_config(&path).expect("load v1 config");
    assert_eq!(loaded.private_status_text, DEFAULT_PRIVATE_STATUS_TEXT);
    assert!(loaded.exclude_processes.is_empty());
    assert!(!loaded.custom_mappings["mytool.exe"].hide_title);

    save_config_atomic(&loaded, &path).expect("resave config");
    let raw = fs::read_to_string(&path).expect("read saved config");
    assert!(
        !raw.contains("hide_title"),
        "hide_title=false must be omitted from serialized JSON: {raw}"
    );
}

#[test]
fn exclude_processes_and_private_status_text_normalize_safely() {
    let cfg = AppConfig {
        private_status_text: "  a ".to_string(),
        exclude_processes: vec![
            "1Password.EXE".to_string(),
            "  1password ".to_string(),
            "   ".to_string(),
            "KeePassXC.exe".to_string(),
        ],
        ..AppConfig::default()
    }
    .normalized();

    assert_eq!(cfg.private_status_text, DEFAULT_PRIVATE_STATUS_TEXT);
    assert_eq!(cfg.exclude_processes, vec!["1password", "keepassxc"]);
    assert!(cfg.is_process_excluded("1Password.exe"));
    assert!(cfg.is_process_excluded("keepassxc"));
    assert!(!cfg.is_process_excluded("Code.exe"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test config_tests`
Expected: FAIL (missing `DEFAULT_PRIVATE_STATUS_TEXT`, `hide_title`, `private_status_text`, `exclude_processes`, `is_process_excluded`).

- [ ] **Step 3: Implement schema & normalization in `src/config.rs` and expose `normalize_lookup_key` in `src/mappings.rs`**

1. Make `pub fn normalize_lookup_key(raw: &str) -> String` public in `src/mappings.rs`.
2. In `src/config.rs`:
   - Define `pub const DEFAULT_PRIVATE_STATUS_TEXT: &str = "Working privately";` and `fn default_private_status_text() -> String` + `fn is_false(v: &bool) -> bool`.
   - Add `#[serde(default, skip_serializing_if = "is_false")] pub hide_title: bool` to `AppMapping`.
   - Add `#[serde(default = "default_private_status_text")] pub private_status_text: String` and `#[serde(default)] pub exclude_processes: Vec<String>` to `AppConfig`, updating `AppConfig::default()`.
   - Implement `pub fn normalize_process_list(entries: &[String]) -> Vec<String>` using `normalize_lookup_key`, dropping empty strings and deduplicating while preserving first-seen order.
   - Update `AppConfig::normalized()`: trim `private_status_text` (falling back to `DEFAULT_PRIVATE_STATUS_TEXT` when `trimmed.chars().count() < 2`), and normalize `self.exclude_processes = normalize_process_list(&self.exclude_processes)`.
   - Implement `pub fn is_process_excluded(&self, proc_name: &str) -> bool` comparing `normalize_lookup_key(proc_name)` against `self.exclude_processes` (using `.iter().any(|entry| entry == &key)` after checking `!key.is_empty()`).
3. Update existing struct literals to use `..AppMapping::default()` / `..base.clone()` / `..AppConfig::default()` in `src/gui/mappings.rs`, `src/gui/settings.rs`, `tests/config_tests.rs`, `tests/mappings_tests.rs`, and `tests/gui_tests.rs`.

- [ ] **Step 4: Run tests to verify everything compiles and passes**

Run: `cargo test --all-targets`
Expected: PASS (all existing tests + 2 new config tests pass).

- [ ] **Step 5: Commit Task 1**

```bash
git add src/config.rs src/mappings.rs src/gui/mappings.rs src/gui/settings.rs tests/config_tests.rs tests/mappings_tests.rs tests/gui_tests.rs
git commit -m "feat(config): add privacy filtering fields and normalization (#16)"
```

---

### Task 2: Per-App `hide_title` Propagation in `MappingCatalog`

**Files:**
- Modify: `src/mappings.rs:11-89, 170-220`
- Test: `tests/mappings_tests.rs`

**Interfaces:**
- Consumes: `AppMapping::hide_title` (Task 1)
- Produces: `ResolvedApp { pub name: String, pub detail: String, pub icon: Option<String>, pub is_custom: bool, pub hide_title: bool }`

- [ ] **Step 1: Write failing test in `tests/mappings_tests.rs`**

Update `ResolvedApp` assertions in `tests/mappings_tests.rs` to include `hide_title: false` where appropriate and add:

```rust
#[test]
fn per_app_hide_title_propagates_and_differentiates_builtin_override() {
    let mut user = BTreeMap::new();
    let override_mapping = AppMapping {
        name: "Google Chrome".to_string(),
        icon: "chrome".to_string(),
        detail: "Browsing".to_string(),
        hide_title: true,
    };
    user.insert("chrome.exe".to_string(), override_mapping.clone());

    let catalog = MappingCatalog::new(&user);
    assert!(
        !catalog.matches_builtin_default("chrome.exe", &override_mapping),
        "hide_title=true must count as a distinct custom override over built-in chrome.exe"
    );
    let resolved = catalog.resolve("CHROME.EXE");
    assert!(resolved.is_custom);
    assert!(resolved.hide_title);

    let default_code = catalog.resolve("Code.exe");
    assert!(!default_code.is_custom);
    assert!(!default_code.hide_title);
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test mappings_tests`
Expected: FAIL (`ResolvedApp` has no field `hide_title`).

- [ ] **Step 3: Add `pub hide_title: bool` to `ResolvedApp` in `src/mappings.rs`**

Update `ResolvedApp`, `build_resolved` (`hide_title: mapping.hide_title`), and the GIMP / Discord PTB / unrecognized fallback literals (`hide_title: false`).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --test mappings_tests`
Expected: PASS.

- [ ] **Step 5: Commit Task 2**

```bash
git add src/mappings.rs tests/mappings_tests.rs
git commit -m "feat(mappings): propagate per-app hide_title through MappingCatalog (#16)"
```

---

### Task 3: Privacy State Machine in `PresenceEngine`

**Files:**
- Modify: `src/engine.rs:27-625`
- Test: `tests/engine_tests.rs`

**Interfaces:**
- Consumes: `AppConfig::private_status_text`, `AppConfig::is_process_excluded`, `ResolvedApp::hide_title`
- Produces:
  - `EngineCommand::TogglePrivateMode`
  - `EngineSnapshot { ..., pub private_mode: bool }`

- [ ] **Step 1: Write failing tests in `tests/engine_tests.rs`**

Add 6 focused tests covering every rule + Review Focus edge case:
1. `blacklisted_process_clears_presence_even_with_clear_on_idle_false_and_blocks_lock_fallback`:
   - Normal app `Code.exe` active → switch to `1Password.exe` (`exclude_processes: ["1password"]`, `clear_on_idle: false`) → `clear_activity` called, `snapshot.current_process == None`.
   - Switch to `zenrpc` self PID (`std::process::id()`) → stays cleared (does NOT revive `1Password.exe` or `Code.exe`).
   - Trigger `ToggleLock` while focusing `1Password.exe` (when no safe `last_non_self` remains, or keeping prior safe `last_non_self`) → never locks onto `1Password.exe`.
   - Switch back to `Code.exe` → resumes broadcasting `Code.exe`.
2. `apply_config_disengages_locked_and_active_when_newly_blacklisted`:
   - Focus `Code.exe` and `ToggleLock` → `ApplyConfig` with `exclude_processes: ["code"]` → `snapshot.locked == false`, `snapshot.current_process == None`, `clear_activity` called.
3. `per_app_hide_title_suppresses_state_and_preview_only_for_that_app`:
   - `chrome.exe` custom mapping with `hide_title: true`, `show_window_title: true` → `ActivityPayload.state == None` and `snapshot.window_title == None`, while `details == "Browsing"` and `large_image == Some("chrome")`.
4. `private_mode_masks_presence_and_resets_safely_on_dashboard_vs_tray_exit`:
   - Focus `Code.exe`, lock or stay unlocked, send `TogglePrivateMode` (ON) → `rpc.is_connected()` stays `true`, payload has `details == "Working privately"`, `state == None`, `large_image == None`, `large_text == None`; `snapshot` has `private_mode: true`, `app_name: Some("Private Mode")`, `current_process: None`, `window_title: None`.
   - Change detector to `1Password.exe` during Private Mode → ignored (`detector.active_window()` skipped), payload remains `"Working privately"`.
   - Send `ToggleLock` during Private Mode → no-op (`locked` remains unchanged).
   - Switch detector to `self_pid` (`std::process::id()`), send `TogglePrivateMode` (OFF) → when unlocked, stays idle (`current_process: None`, `clear_activity` called) without leaking pre-private `Code.exe`.
   - Switch detector to `vlc.exe`, turn Private Mode ON then OFF → immediately detects `vlc.exe` with fresh `start_timestamp`.
5. `private_mode_preserves_existing_lock_across_enter_and_exit`:
   - Focus `Code.exe`, `ToggleLock` → `TogglePrivateMode` (ON) → `snapshot.locked == true && snapshot.private_mode == true`, Discord gets `"Working privately"`; `TogglePrivateMode` (OFF) → resumes locked `Code.exe`.
6. `private_mode_toggled_while_paused_applies_on_resume`:
   - `ToggleRpc` (pause) → `TogglePrivateMode` (ON, stays `Paused` without connecting) → `ToggleRpc` (resume) → connects and broadcasts `"Working privately"`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test engine_tests`
Expected: FAIL (`EngineCommand::TogglePrivateMode` and `EngineSnapshot::private_mode` do not exist).

- [ ] **Step 3: Implement privacy filtering and Private Mode in `src/engine.rs`**

1. Add `TogglePrivateMode` to `EngineCommand`, `pub private_mode: bool` to `EngineSnapshot`, and `private_mode: bool` + `private_session_start_unix: Option<i64>` to `PresenceEngine`.
2. In `handle_command_at`:
   - `TogglePrivateMode`: toggle `self.private_mode`.
     - Turning ON: `self.private_session_start_unix = Some(now_unix); self.last_rpc_push_unix = None; self.current_app = None; self.current_resolved = None; self.last_non_self = None; self.sync_rpc(now_unix); self.publish_snapshot();`
     - Turning OFF: `self.private_session_start_unix = None; self.last_rpc_push_unix = None; self.tick_at(now_unix);`
   - `ToggleLock`: if `self.private_mode`, return `true` immediately as a no-op.
3. In `tick_at`: if `self.private_mode`, skip `resolve_active_target` and `update_display_state` (keep `current_app: None`, `current_resolved: None`), run `self.sync_rpc(now_unix)` and `self.publish_snapshot()`.
4. In `apply_config`: after updating `self.config` and `self.catalog`:
   - If `self.locked_target.as_ref().is_some_and(|t| self.config.is_process_excluded(&t.process_name))` → `self.locked = false; self.locked_target = None;`
   - If `self.last_non_self.as_ref().is_some_and(|t| self.config.is_process_excluded(&t.process_name))` → `self.last_non_self = None;`
   - If `self.current_app.as_ref().is_some_and(|t| self.config.is_process_excluded(&t.process_name))` → `self.current_app = None; self.current_resolved = None;`
5. In `engage_lock`: treat `self.config.is_process_excluded(&win.process_name)` like `win.pid == self_pid` (fall back to `self.last_non_self.clone()`).
6. In `resolve_active_target`: when `win.pid != self_pid && self.config.is_process_excluded(&win.process_name)`, return `None` without touching `self.last_non_self`.
7. In `build_activity_payload` & `current_snapshot`:
   - When `self.private_mode`:
     - `build_activity_payload` returns `ActivityPayload { details: truncate_utf8(&self.config.private_status_text, DISCORD_MAX_FIELD_BYTES).to_string(), state: None, large_image: None, large_text: None, start_timestamp: self.private_session_start_unix.unwrap_or(0) }`.
     - `current_snapshot` sets `private_mode: true`, `app_name: Some("Private Mode".to_string())`, `detail: Some(self.config.private_status_text.clone())`, `window_title: None`, `current_process: None`, `icon_key: None`, `is_custom_mapping: false`, `session_start_unix: self.private_session_start_unix`.
   - When `!self.private_mode`: compute `expose_title = self.config.show_window_title && !resolved.hide_title` for both `ActivityPayload.state` and `EngineSnapshot.window_title`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --test engine_tests`
Expected: PASS.

- [ ] **Step 5: Commit Task 3**

```bash
git add src/engine.rs tests/engine_tests.rs
git commit -m "feat(engine): enforce blacklist, per-app hide_title, and Private Mode (#16)"
```

---

### Task 4: System Tray & Activity Dashboard Private Mode Controls

**Files:**
- Modify: `src/tray.rs:77-278`
- Modify: `src/gui/dashboard.rs:14-314`
- Modify: `src/gui/mod.rs:290-310, 463-502`
- Test: `tests/cli_tests.rs:220-250`

**Interfaces:**
- Consumes: `EngineCommand::TogglePrivateMode`, `EngineSnapshot::private_mode` (Task 3)
- Produces:
  - `pub fn private_toggle_label(snapshot: &EngineSnapshot) -> &'static str`
  - `DashboardAction::TogglePrivateMode`

- [ ] **Step 1: Write failing tests in `tests/cli_tests.rs`**

Extend `tray_tooltip_and_menu_labels_reflect_snapshot_state` in `tests/cli_tests.rs`:

```rust
    let private = EngineSnapshot {
        status: ConnectionStatus::Connected,
        rpc_enabled: true,
        locked: true,
        private_mode: true,
        app_name: Some("Private Mode".to_string()),
        ..EngineSnapshot::default()
    };
    assert_eq!(tray_tooltip_for_snapshot(&private), "ZenRPC [Private]");
    assert_eq!(private_toggle_label(&private), "Disable Private Mode");
    assert_eq!(lock_toggle_label(&private), "Unlock");
    assert_eq!(private_toggle_label(&active), "Enable Private Mode");
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test cli_tests`
Expected: FAIL (`private_toggle_label` does not exist).

- [ ] **Step 3: Implement Tray & Dashboard Private Mode integration**

1. **`src/tray.rs`:**
   - Add `pub fn private_toggle_label(snapshot: &EngineSnapshot) -> &'static str` (`"Disable Private Mode"` when `snapshot.private_mode`, else `"Enable Private Mode"`).
   - Update `tray_tooltip_for_snapshot`: Paused → `"ZenRPC (Paused)"`, Private Mode → `"ZenRPC [Private]"`, Locked → `"ZenRPC [Locked]"`, else `"ZenRPC"`.
   - Update `lock_toggle_label`: if `snapshot.locked && snapshot.private_mode`, return `"Unlock".to_string()`.
   - Add `toggle_private_item: MenuItem` + `last_private_label: String` to `SystemTrayController`, sync both text and `self.toggle_lock_item.set_enabled(!snapshot.private_mode)` (plus track `last_lock_enabled` so we don't spam OS menu calls every tick), and emit `EngineCommand::TogglePrivateMode` on click.
2. **`src/gui/dashboard.rs`:**
   - Add `DashboardAction::TogglePrivateMode`.
   - When `snapshot.private_mode && snapshot.rpc_enabled && snapshot.status != ConnectionStatus::Unconfigured`, render `icons.paint_app_logo(ui, 72.0, 10)`, heading `"Private mode"`, detail `snapshot.detail` (default `"Working privately"`), elapsed timer, and muted note `"Active window details hidden."` (hiding the `Process: ...` metadata footer).
   - In the action bar: disable Lock button while `snapshot.private_mode`, and add a neutral `Private mode` / `Exit private` button using `theme::secondary_button`.
3. **`src/gui/mod.rs`:**
   - In `render_top_bar`, show a muted amber `"Private"` label when `snapshot.private_mode`.
   - Handle `DashboardAction::TogglePrivateMode` by clearing `self.dashboard_note` and sending `EngineCommand::TogglePrivateMode`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --all-targets`
Expected: PASS.

- [ ] **Step 5: Commit Task 4**

```bash
git add src/tray.rs src/gui/dashboard.rs src/gui/mod.rs tests/cli_tests.rs
git commit -m "feat(tray,gui): add Private Mode toggle to system tray and Activity tab (#16)"
```

---

### Task 5: Mappings `hide_title` Toggle, Settings `Privacy` Section & Final Verification

**Files:**
- Modify: `src/gui/mappings.rs:180-214, 475-490, 800-850, 970-1019`
- Modify: `src/gui/settings.rs:179-290, 408-425`
- Modify: `src/gui/mod.rs:515-525` (pass `snapshot.current_process.as_deref()` into `SettingsForm::show`)
- Test: `tests/gui_tests.rs`

**Interfaces:**
- Consumes: `crate::config::normalize_process_list`, `crate::config::DEFAULT_PRIVATE_STATUS_TEXT`, `crate::mappings::normalize_lookup_key`, `AppMapping::hide_title` (Task 1)
- Produces:
  - `apply_mapping_edit(..., hide_title: bool, ...) -> Result<(AppConfig, String, bool), String>`
  - `SettingsForm` fields `private_status_text: String`, `exclude_processes: Vec<String>`, `exclude_input: String` + `add_excluded_process(&mut self, raw: &str) -> bool` + `remove_excluded_process(&mut self, index: usize)`

- [ ] **Step 1: Write failing tests in `tests/gui_tests.rs`**

Update existing `apply_mapping_edit` test calls to pass `false` for `hide_title` and add:

```rust
#[test]
fn mapping_hide_title_toggles_custom_override_and_reverts_cleanly() {
    let catalog = MappingCatalog::new(&BTreeMap::new());
    let base = AppConfig::default();

    let (hidden_cfg, _, reverted_hidden) = apply_mapping_edit(
        None,
        "Code.exe",
        "Visual Studio Code",
        "vscode",
        "Editing code",
        true,
        &base,
        &catalog,
    )
    .expect("hide_title=true on built-in must succeed");
    assert!(!reverted_hidden);
    assert!(hidden_cfg.custom_mappings["Code.exe"].hide_title);

    let (reverted_cfg, _, reverted_back) = apply_mapping_edit(
        Some("Code.exe"),
        "Code.exe",
        "Visual Studio Code",
        "vscode",
        "Editing code",
        false,
        &hidden_cfg,
        &catalog,
    )
    .expect("unchecking hide_title reverts to built-in default");
    assert!(reverted_back);
    assert!(reverted_cfg.custom_mappings.is_empty());
}

#[test]
fn settings_privacy_validation_and_blacklist_helpers_work_offline() {
    let base = AppConfig::default();
    let mut form = SettingsForm::from_config(&base);

    assert!(form.add_excluded_process("1Password.EXE"));
    assert!(!form.add_excluded_process("1password"));
    assert!(!form.add_excluded_process("   "));
    assert_eq!(form.exclude_processes, vec!["1password"]);
    assert!(form.has_unsaved_changes(&base));

    form.private_status_text = "x".to_string();
    assert!(form.parse_and_validate(&base).is_err());

    form.private_status_text = "x".repeat(129);
    assert!(form.parse_and_validate(&base).is_err());

    form.private_status_text = "đ".repeat(65); // 130 UTF-8 bytes
    assert!(form.parse_and_validate(&base).is_err());

    form.private_status_text = "  ".to_string();
    let saved = form
        .parse_and_validate(&base)
        .expect("blank private status resets to default");
    assert_eq!(saved.private_status_text, DEFAULT_PRIVATE_STATUS_TEXT);
    assert_eq!(saved.exclude_processes, vec!["1password"]);

    form.remove_excluded_process(0);
    assert!(form.exclude_processes.is_empty());
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test gui_tests`
Expected: FAIL (`apply_mapping_edit` signature mismatch and missing `SettingsForm` fields/methods).

- [ ] **Step 3: Implement UI updates in `src/gui/mappings.rs`, `src/gui/settings.rs`, and `src/gui/mod.rs`**

1. **`src/gui/mappings.rs`:**
   - Add `hide_title: bool` to `MappingModalState` (initialized in `new_empty` / `from_row`), render a flat `"Hide window title"` toggle row below `Activity detail` with muted hint `"Omit active window title even when global title sharing is on."`, pass `form.hide_title` to `apply_mapping_edit`, and append muted `" (Title hidden)"` in `col_detail` when `row.mapping.hide_title` is true.
   - Update `apply_mapping_edit` to accept `hide_title: bool`.
2. **`src/gui/settings.rs` & `src/gui/mod.rs`:**
   - Add `pub private_status_text: String`, `pub exclude_processes: Vec<String>`, and `pub exclude_input: String` to `SettingsForm`.
   - Implement `add_excluded_process(&mut self, raw: &str) -> bool` (normalizing via `normalize_lookup_key`, ignoring empty or already-present entries) and `remove_excluded_process(&mut self, index: usize)`.
   - Update `has_unsaved_changes` and `parse_and_validate` (trim `private_status_text`, fall back to `DEFAULT_PRIVATE_STATUS_TEXT` when empty, reject `< 2` chars or `> 128` UTF-8 bytes with clear error; pass normalized `exclude_processes`). Also normalize `self.private_status_text` & `self.exclude_processes` from `saved` after a successful save.
   - Update `SettingsForm::show` to accept `active_process: Option<&str>` (passed from `snapshot.current_process.as_deref()` in `src/gui/mod.rs`) and render a hairline-separated **Privacy** section between **Behavior** and **Window & startup**:
     - `Private mode status` row (`TextEdit` width `250.0`).
     - `Excluded processes` input (`TextEdit` + `"Add"` + `"Add active"` secondary buttons) and flat list of excluded process rows with `"Remove"` red link buttons.

- [ ] **Step 4: Run full Verification Gate + Release build**

Run all checks fresh:
```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release
```
Expected: All commands exit `0` with zero warnings and all tests passing.

- [ ] **Step 5: Commit Task 5**

```bash
git add src/gui/mappings.rs src/gui/settings.rs src/gui/mod.rs tests/gui_tests.rs
git commit -m "feat(gui): add per-app hide_title and Settings Privacy controls (#16)"
```
