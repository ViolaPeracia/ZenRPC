# `v1.1` Polish, Windows Shell Filtering, CJK Fonts & Expanded Catalog Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Resolve all live-testing feedback on branch `v1.1` by filtering Windows shell/`explorer.exe` noise, adding runtime Windows CJK/symbol fallback fonts, generalizing Custom Status hints, enriching privacy-safe `INFO` logs, embedding privacy-safe built-in browser Title Rules, expanding the 512×512 PNG asset & app catalog (~30 new icons), adding 1-click `Export art assets` + `zenrpc-art-assets.zip`, and updating Windows-only CI triggers.

**Architecture:** Keep zero new third-party Rust crates. Filter Windows shell windows at the detector boundary (`src/detector/windows.rs`), load existing Windows system fonts dynamically in `src/gui/theme.rs`, embed `data/default_title_rules.json` alongside `data/default_mappings.json` behind `MappingCatalog` with a `"browser"` alias and browser-level `hide_title` inheritance, expand `assets/art_assets/` with `SOURCES.md` provenance + `export_embedded_art_assets`, and keep `.github/workflows/{ci,release}.yml` strictly `windows-latest`.

**Tech Stack:** Rust (edition 2024), `windows` (`0.62`), `eframe`/`egui` (`0.37`), `serde`/`serde_json`, `tracing`, `image` (`0.25`), GitHub Actions (`windows-latest`).

**Spec:** [docs/superpowers/specs/2026-12-02-v1-1-polish-and-catalog-design.md](../specs/2026-12-02-v1-1-polish-and-catalog-design.md)

## Global Constraints

- Zero new third-party dependencies in `Cargo.toml`.
- Keep CI strictly Windows-only (`windows-latest`); Linux/macOS CI and Linux CJK bundling belong to Milestone `R5`.
- Never dump built-in `default_mappings.json` or `default_title_rules.json` into `config.json`.
- Never modify existing attribution rows in `assets/art_assets/SOURCES.md` (append only) and never touch `LICENSE`.
- Never log raw `window_title` or `client_id` in `zenrpc.log`.
- Anti-slop UI (`AGENTS.md` §4): 2 flat elevation levels (`#141518` -> `#1E1F22`), `1px` `#2D3036` borders, neutral `#26282D` controls, zero emojis, `700×480` min-size safe.
- Verification gate: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, `cargo build --release`.

## Review Focus

1. **Per-browser `hide_title: true` bypass prevention:** When a user has `firefox.exe` with `hide_title: true` in `custom_mappings`, matching a built-in rule like YouTube (`hide_title: false`) must STILL inherit `hide_title: true` so tab titles never leak (pinned in Task 5).
2. **`"browser"` alias false positives in non-browsers:** Editing a file named `youtube_player.rs` or `github_api.rs` in `Code.exe` must NEVER match a built-in `"browser"` Title Rule (pinned in Task 5).
3. **Windows `.ttc` font collection loading safety:** Loading `YuGothR.ttc` / `msyh.ttc` / `malgun.ttf` / `seguisym.ttf` must never panic if a font file is missing or unreadable, and must render Vietnamese + Japanese Kanji (`思い出の森`) + Korean (`방구석`) cleanly in `egui` (pinned in Task 3).
4. **Idle/AFK `INFO` log spam:** Sitting idle for 5 minutes must emit the idle `INFO` log **once** on entry (not every 2-second poll tick) and emit resume **once** when activity returns (pinned in Task 2).
5. **Catalog & PNG asset integrity:** Every `"icon"` referenced in both `data/default_mappings.json` and `data/default_title_rules.json` must exist as a valid 512×512 RGBA PNG in `assets/art_assets/`, be registered in `EMBEDDED_ICON_KEYS`, and have an attribution row in `assets/art_assets/SOURCES.md` (pinned in Tasks 4 & 5).

---

### Task 1: Windows Shell & `explorer.exe` Filtering

**Files:**
- Modify: `src/detector/mod.rs` (`pub fn is_ignored_windows_shell`)
- Modify: `src/detector/windows.rs` (read `GetClassNameW` in `window_from_hwnd`, return `None` when ignored)
- Modify: `data/default_mappings.json` (remove `"explorer.exe"` entry; keep `"nautilus"` and `assets/art_assets/explorer.png`)
- Modify: `src/lib.rs`, `tests/mappings_tests.rs`, `tests/gui_tests.rs` (update rule count `151 -> 150` temporarily until Task 4 expands it)
- Test: `tests/detector_tests.rs`

**Interfaces:**
- Produces: `pub fn is_ignored_windows_shell(process_name: &str, class_name: &str) -> bool`

- [ ] **Step 1: Write failing tests in `tests/detector_tests.rs`**

```rust
#[test]
fn windows_shell_chrome_and_explorer_are_ignored_while_real_apps_pass() {
    for (proc_name, class_name) in [
        ("explorer.exe", "CabinetWClass"),
        ("Explorer.EXE", "XamlExplorerHostIslandWindow"),
        ("explorer.exe", "MultitaskingViewFrame"),
        ("explorer.exe", "Progman"),
        ("explorer.exe", "WorkerW"),
        ("explorer.exe", "Shell_TrayWnd"),
        ("ShellExperienceHost.exe", "Windows.UI.Core.CoreWindow"),
        ("StartMenuExperienceHost.exe", "Windows.UI.Core.CoreWindow"),
        ("SearchHost.exe", "Windows.UI.Core.CoreWindow"),
        ("LockApp.exe", "Windows.UI.Core.CoreWindow"),
        ("TextInputHost.exe", "Windows.UI.Core.CoreWindow"),
        ("AnyHost.exe", "ForegroundStaging"),
    ] {
        assert!(
            is_ignored_windows_shell(proc_name, class_name),
            "expected ({proc_name}, {class_name}) to be ignored"
        );
    }

    for (proc_name, class_name) in [
        ("Code.exe", "Chrome_WidgetWin_1"),
        ("firefox.exe", "MozillaWindowClass"),
        ("CalculatorApp.exe", "ApplicationFrameWindow"),
    ] {
        assert!(
            !is_ignored_windows_shell(proc_name, class_name),
            "expected ({proc_name}, {class_name}) to remain tracked"
        );
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --test detector_tests`
Expected: FAIL (`is_ignored_windows_shell` not found).

- [ ] **Step 3: Implement `is_ignored_windows_shell` and wire `window_from_hwnd`**

1. In `src/detector/mod.rs`: implement `pub fn is_ignored_windows_shell(process_name: &str, class_name: &str) -> bool` checking normalized lowercase process name against `["explorer.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe", "searchhost.exe", "searchapp.exe", "lockapp.exe", "textinputhost.exe"]` and exact class name against `["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland", "MultitaskingViewFrame", "XamlExplorerHostIslandWindow", "ForegroundStaging", "TaskListThumbnailWnd"]`.
2. In `src/detector/windows.rs`: add helper `read_window_class(hwnd: HWND) -> String` using `GetClassNameW` (with `// SAFETY:` comment), call it in `window_from_hwnd`, and return `None` if `is_ignored_windows_shell(&process_name, &class_name)`.
3. Remove `"explorer.exe"` from `data/default_mappings.json` (keeping `"nautilus"` and `explorer.png`), updating the `151` count assertion in `src/lib.rs` (and `tests/mappings_tests.rs` if hardcoded).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --all-targets`
Expected: PASS.

- [ ] **Step 5: Commit Task 1**

```bash
git add src/detector/mod.rs src/detector/windows.rs data/default_mappings.json src/lib.rs tests/detector_tests.rs tests/mappings_tests.rs
git commit -m "fix(detector): ignore Windows shell chrome and explorer.exe noise"
```

---

### Task 2: Privacy-Safe `INFO` Transition Logging & General Custom Status Hints

**Files:**
- Modify: `src/engine.rs` (`logged_idle_timeout: bool` + concise `tracing::info!` on Idle enter/exit, Private Mode, Custom Status, Lock/Unlock, Reload config — zero window titles or `client_id`)
- Modify: `src/gui/dashboard.rs:190-240` (replace dev-centric placeholders with general hints)
- Test: `tests/engine_tests.rs`

**Interfaces:**
- Consumes: existing `PresenceEngine` state machine
- Produces: deduplicated idle entry/exit tracking (`logged_idle_timeout`) and general end-user Custom Status hints.

- [ ] **Step 1: Implement transition logging & general placeholders**

1. In `src/engine.rs`:
   - Add `logged_idle_timeout: bool` to `PresenceEngine` (default `false`).
   - When `idle_timeout_secs > 0 && idle >= idle_timeout_secs` in `resolve_active_target`: if `!self.logged_idle_timeout`, log `tracing::info!(idle_secs = idle, timeout_secs = self.config.idle_timeout_secs, "entered idle state; cleared Discord presence")` and set `self.logged_idle_timeout = true`. When not idle and `self.logged_idle_timeout` is true, log `tracing::info!("resumed activity from idle state")` and reset `self.logged_idle_timeout = false`.
   - Emit concise `tracing::info!` on: `TogglePrivateMode` (enabled/disabled), `SetManualStatus` (enabled/cleared — log `activity_type` only, never sensitive text), `ToggleLock` (locked `process = ...` / unlocked), `ReloadConfig` success (`"reloaded configuration from disk"`).
2. In `src/gui/dashboard.rs`:
   - Change Custom Status modal hints: Icon key `"e.g. spotify"`, Activity detail `"e.g. Studying or working"`, Secondary line `"e.g. Taking a short break"`, and ensure button hints are general (`"e.g. Website"` / `"https://example.com"`).

- [ ] **Step 2: Verify with tests & clippy**

Run: `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets`
Expected: PASS.

- [ ] **Step 3: Commit Task 2**

```bash
git add src/engine.rs src/gui/dashboard.rs
git commit -m "feat(logging,gui): log engine state transitions safely and generalize Custom Status hints"
```

---

### Task 3: Windows CJK & Unicode Symbol Runtime Fallback Fonts

**Files:**
- Modify: `src/gui/theme.rs:85-120` (add `#[cfg(windows)] fn load_windows_fallback_fonts`)
- Test: `tests/gui_tests.rs`

**Interfaces:**
- Consumes: `std::env::var_os("WINDIR")`, `egui::FontData::from_owned`
- Produces: `theme::install_fonts` registering Windows CJK/symbol system fonts as fallbacks after `BeVietnamPro` on Windows (`0` bytes added to binary).

- [ ] **Step 1: Write failing / verification test in `tests/gui_tests.rs`**

Add a test verifying `theme::install_fonts(&ctx)` succeeds and lays out Vietnamese, Japanese Kanji/Hiragana (`思い出の森`), Korean (`방구석`), and Unicode symbols (`♪ ★ 【】`) cleanly in `egui`:

```rust
#[test]
fn theme_fonts_layout_vietnamese_cjk_and_symbols_offline() {
    let ctx = egui::Context::default();
    zenrpc::gui::theme::install_fonts(&ctx);
    zenrpc::gui::theme::apply_theme(&ctx);

    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.label("Zalo - Hưng | Snowpoint Lounge - 思い出の森 | 방구석 ♪ ★ 【Test】");
    });
}
```

- [ ] **Step 2: Implement `load_windows_fallback_fonts` in `src/gui/theme.rs`**

1. Under `#[cfg(windows)]`: resolve fonts dir from `WINDIR` env var + `"Fonts"` (fallback `C:\Windows\Fonts`).
2. Load at most one available font file per fallback group (never panicking if missing or unreadable; setting `FontData::from_owned(bytes)` with `index: 0`):
   - Group 1 (Chinese/Japanese CJK): `["YuGothR.ttc", "msyh.ttc", "simsun.ttc"]`
   - Group 2 (Korean Hangul): `["malgun.ttf"]`
   - Group 3 (Rare Unicode symbols): `["seguisym.ttf"]`
   - Group 4 (Emoji/symbol fallback): `["seguiemj.ttf"]`
3. Append loaded font keys to `FontFamily::Proportional` and `FontFamily::Name(FONT_SEMIBOLD)` *after* `be_vietnam_pro_*` (and before `egui`'s default fallback fonts or after `be_vietnam_pro_*` so Latin/Vietnamese always use Be Vietnam Pro while CJK/symbols fall back to Windows fonts).

- [ ] **Step 3: Run tests to verify pass**

Run: `cargo test --test gui_tests`
Expected: PASS (note: also verify `msyh.ttc` / `YuGothR.ttc` loads cleanly without `ab_glyph` parse failure — if a `.ttc` triggers any issue in `egui`, validate bytes before inserting or prefer `.ttf` / check `egui` glyph coverage directly in the test!).

- [ ] **Step 4: Commit Task 3**

```bash
git add src/gui/theme.rs tests/gui_tests.rs
git commit -m "feat(gui): load Windows CJK and Unicode symbol fallback fonts at runtime"
```

---

### Task 4: Expand Curated Art Asset Pack (~30 PNGs), `SOURCES.md`, `default_mappings.json` & Embedded Icons

**Files:**
- Create: ~30 normalized 512×512 RGBA PNGs in `assets/art_assets/`:
  - Web apps (18): `youtube.png`, `github.png`, `twitch.png`, `netflix.png`, `reddit.png`, `chatgpt.png`, `claude.png`, `soundcloud.png`, `bilibili.png`, `googledocs.png`, `gmail.png`, `canva.png`, `stackoverflow.png`, `leetcode.png`, `facebook.png`, `messenger.png`, `x.png`, `mal.png`
  - Desktop apps (12): `calculator.png`, `postman.png`, `docker.png`, `davinci.png`, `premiere.png`, `aftereffects.png`, `capcut.png`, `epicgames.png`, `riot.png`, `whatsapp.png`, `zoom.png`, `antigravity.png`
- Modify: `assets/art_assets/SOURCES.md` (APPEND provenance rows only — NEVER modify existing 59 rows)
- Modify: `src/gui/icons.rs` (add all 30 keys to `define_embedded_icons!`)
- Modify: `data/default_mappings.json` (add process rules for the 12 new desktop apps + common UWP/Windows executables like `CalculatorApp.exe`, `WindowsTerminal.exe`, `Postman.exe`, `Docker Desktop.exe`, `Resolve.exe`, `Adobe Premiere Pro.exe`, `AfterFX.exe`, `CapCut.exe`, `EpicGamesLauncher.exe`, `RiotClientUx.exe`, `WhatsApp.exe`, `Zoom.exe`, `Antigravity.exe`, etc.)
- Modify: `src/lib.rs`, `tests/mappings_tests.rs`, `tests/gui_tests.rs` (update exact rule/icon counts and assert every embedded PNG is valid 512×512 RGBA)

**Interfaces:**
- Produces: 89 embedded 512×512 RGBA PNGs in `EMBEDDED_ICON_KEYS` (`59 + 30`), updated `data/default_mappings.json`, and appended `assets/art_assets/SOURCES.md`.

- [ ] **Step 1: Fetch, normalize to 512×512 RGBA PNG, and verify all 30 new art assets**

Source crisp official/permissive PNG/SVG icons from `walkxcode/dashboard-icons`, `pheralb/svgl`, Simple Icons, or Wikimedia Commons; normalize every PNG to exact `512×512` 32-bit RGBA (`PNG_MAGIC` valid, transparent background preserved, optimized compression) and append accurate provenance entries to `assets/art_assets/SOURCES.md`.

- [ ] **Step 2: Register icons in `src/gui/icons.rs` and add desktop app rules to `data/default_mappings.json`**

Add all 30 keys alphabetically to `define_embedded_icons!` in `src/gui/icons.rs` and add the new Windows/cross-platform desktop rules to `data/default_mappings.json`.

- [ ] **Step 3: Update count & integrity assertions in `src/lib.rs`, `tests/mappings_tests.rs`, and `tests/gui_tests.rs`**

Ensure unit tests assert exact rule count, exact `EMBEDDED_ICON_KEYS.len()` (89), and that every icon key in `default_mappings.json` exists in `assets/art_assets/<key>.png` with valid PNG signature and `512×512` dimensions.

- [ ] **Step 4: Run tests & clippy**

Run: `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets`
Expected: PASS.

- [ ] **Step 5: Commit Task 4**

```bash
git add assets/art_assets/ src/gui/icons.rs data/default_mappings.json src/lib.rs tests/mappings_tests.rs tests/gui_tests.rs
git commit -m "feat(assets,mappings): add 30 curated 512x512 icons and expand desktop app catalog"
```

---

### Task 5: Privacy-Safe Built-In Browser Title Rules (`data/default_title_rules.json`)

**Files:**
- Create: `data/default_title_rules.json`
- Modify: `src/lib.rs` (`pub const DEFAULT_TITLE_RULES_JSON: &str = include_str!("../data/default_title_rules.json");` + integrity test verifying every icon key exists in `EMBEDDED_ICON_KEYS`)
- Modify: `src/config.rs` (`AppConfig::use_builtin_title_rules: bool`, default `true`)
- Modify: `src/mappings.rs` (`"browser"` alias matching, `builtin_title_rules()`, `with_title_rules_and_builtins`, browser `hide_title` inheritance for built-in rules)
- Modify: `src/engine.rs` (build catalog using `config.use_builtin_title_rules`)
- Test: `tests/config_tests.rs`, `tests/mappings_tests.rs`, `tests/engine_tests.rs`

**Interfaces:**
- Consumes: `EMBEDDED_ICON_KEYS` (Task 4), `TitleRule`
- Produces:
  - `pub const DEFAULT_TITLE_RULES_JSON: &str`
  - `AppConfig::use_builtin_title_rules: bool` (default `true`)
  - `pub fn is_known_browser_process(normalized_proc: &str) -> bool`
  - `pub fn MappingCatalog::with_title_rules_and_builtins(user_mappings: &BTreeMap<String, AppMapping>, user_title_rules: &[TitleRule], use_builtin_title_rules: bool) -> Self`
  - `pub fn MappingCatalog::builtin_title_rules(&self) -> &[TitleRule]`

- [ ] **Step 1: Write failing tests in `tests/mappings_tests.rs`, `tests/engine_tests.rs`, and `tests/config_tests.rs`**

1. `tests/config_tests.rs`: `use_builtin_title_rules` defaults to `true` on legacy `v1.0.0`/`v1.1.0` JSON lacking the field, and persists `false` cleanly.
2. `tests/mappings_tests.rs`:
   - `builtin_browser_title_rules_match_browsers_and_never_hijack_code_editors`:
     - `firefox.exe` + `"Snowpoint Lounge - 思い出の森 - YouTube"` → `YouTube` (`Watching`, `icon: Some("youtube")`, `hide_title: false`).
     - `chrome.exe` + `"Inbox (5) - Gmail"` → `Gmail` (`icon: Some("gmail")`, `hide_title: true`).
     - `Code.exe` + `"youtube_player.rs - ZenRPC"` → `Visual Studio Code` (NOT YouTube!).
   - `builtin_title_rule_inherits_browser_hide_title_from_custom_mappings`:
     - User sets `firefox.exe` with `hide_title: true` in `custom_mappings`; resolving `firefox.exe` + `"Lo-fi - YouTube"` via built-in rule STILL produces `resolved.hide_title == true`.
   - `user_title_rule_overrides_builtin_and_disable_flag_turns_off_builtins`:
     - User custom rule for `firefox` + `"YouTube"` wins over built-in; `use_builtin_title_rules = false` falls back to `Firefox`.
3. `tests/engine_tests.rs`:
   - `builtin_title_rules_reset_timer_across_web_apps_and_hide_sensitive_titles`:
     - `firefox.exe` `"Video - YouTube"` at `t=1000` (`Watching`, title shown) → `firefox.exe` `"Secret Prompt - ChatGPT"` at `t=1020` (`start_timestamp == 1020`, `state == None`, `snapshot.window_title == None`).

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test --test config_tests --test mappings_tests --test engine_tests`
Expected: FAIL.

- [ ] **Step 3: Create `data/default_title_rules.json` and implement catalog + engine integration**

1. Create `data/default_title_rules.json` (~22 `"browser"` rules):
   - **Privacy-safe (`hide_title: true`):** `Gmail`, `Messenger`, `Facebook`, `ChatGPT`, `Claude`, `Google Docs`, `Google Sheets`, `Google Slides`, `Notion`, `Discord` (web).
   - **Public / Media / Dev (`hide_title: false`):** `YouTube` (`watching`), `Twitch` (`watching`), `Netflix` (`watching`), `Bilibili` (`watching`), `SoundCloud` (`listening`), `Spotify` (web, `listening`), `GitHub`, `Figma`, `Canva`, `Stack Overflow`, `LeetCode`, `Reddit`, `MyAnimeList`, `X`.
2. Add `DEFAULT_TITLE_RULES_JSON` + integrity unit test in `src/lib.rs` (asserting valid JSON, non-empty fields, and every `"icon"` key exists in `EMBEDDED_ICON_KEYS`).
3. Add `#[serde(default = "default_true")] pub use_builtin_title_rules: bool` to `AppConfig` (`src/config.rs`).
4. In `src/mappings.rs`:
   - Add `pub fn is_known_browser_process(norm: &str) -> bool` matching `["chrome", "google-chrome", "firefox", "msedge", "edge", "brave", "opera", "vivaldi", "arc", "zen", "chromium", "tor", "epiphany"]`.
   - Update `TitleRule` normalization in `src/config.rs` to preserve `"browser"` alongside `"*"`.
   - Load `DEFAULT_TITLE_RULES_JSON` via `OnceLock<Vec<TitleRule>>`.
   - In `resolve_with_title`: check user `title_rules` first (`Some(i)`), then built-in rules if enabled (`Some(user_len + j)`) while OR-ing `hide_title` with any matching `user_lower`/`user_norm` browser mapping's `hide_title`.
5. Update `src/engine.rs` and `src/gui/mod.rs` to construct `MappingCatalog` via `with_title_rules_and_builtins(&cfg.custom_mappings, &cfg.title_rules, cfg.use_builtin_title_rules)`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --all-targets`
Expected: PASS.

- [ ] **Step 5: Commit Task 5**

```bash
git add data/default_title_rules.json src/lib.rs src/config.rs src/mappings.rs src/engine.rs src/gui/mod.rs tests/config_tests.rs tests/mappings_tests.rs tests/engine_tests.rs
git commit -m "feat(mappings): add privacy-safe built-in browser title rules with browser hide_title inheritance"
```

---

### Task 6: Built-In Title Rules UI Toggle & 1-Click `Export art assets`

**Files:**
- Modify: `src/gui/icons.rs` (`pub fn export_embedded_art_assets(dest_dir: &Path) -> Result<usize, String>`)
- Modify: `src/gui/mappings.rs` (`Enable built-in web rules` toggle + collapsible read-only built-in rules list in `Title rules` modal; toolbar active rule count)
- Modify: `src/gui/settings.rs` (`Export art assets` link/button exporting embedded PNGs to `<config_dir>/discord_art_assets/` and opening the folder; sync `use_builtin_title_rules` preservation in `parse_and_validate`)
- Test: `tests/gui_tests.rs`

**Interfaces:**
- Consumes: `EMBEDDED_ICON_KEYS`, `embedded_icon_bytes`, `MappingCatalog::builtin_title_rules`, `AppConfig::use_builtin_title_rules`
- Produces: `pub fn export_embedded_art_assets(dest_dir: &Path) -> Result<usize, String>`

- [ ] **Step 1: Write failing tests in `tests/gui_tests.rs`**

```rust
#[test]
fn export_embedded_art_assets_writes_all_valid_pngs() {
    let dir = tempdir().expect("tempdir");
    let export_dir = dir.path().join("discord_art_assets");
    let count = export_embedded_art_assets(&export_dir).expect("export embedded assets");
    assert_eq!(count, EMBEDDED_ICON_KEYS.len());

    for key in ["youtube", "github", "vscode", "firefox", "calculator"] {
        let png = export_dir.join(format!("{key}.png"));
        assert!(png.is_file(), "missing exported {key}.png");
        let bytes = fs::read(&png).expect("read exported png");
        assert!(bytes.starts_with(&PNG_MAGIC));
    }
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --test gui_tests`
Expected: FAIL (`export_embedded_art_assets` not found).

- [ ] **Step 3: Implement `export_embedded_art_assets`, Settings export button, and `Title rules` modal built-in section**

1. In `src/gui/icons.rs`: implement `pub fn export_embedded_art_assets(dest_dir: &Path) -> Result<usize, String>` creating `dest_dir` and writing each `<key>.png` via `write_bytes_atomic` (skipping writes when existing file bytes already match, returning total count).
2. In `src/gui/settings.rs`: add a quiet `"Export art assets"` link/button (e.g., in the **Discord** section or footer alongside `Open icons folder` so it stays clean within `700×480`!) that calls `export_embedded_art_assets(&config_dir.join("discord_art_assets"))`, opens the folder via `platform::open_path_externally`, and shows `"Exported N PNGs to discord_art_assets/."` in `self.feedback`.
3. In `src/gui/mappings.rs`:
   - In `Title rules` modal: add top toggle `"Enable built-in web rules"` (bound to `config.use_builtin_title_rules`, saved atomically via `save_config_safely`) and a flat collapsible `"Built-in web rules (N)"` list showing each built-in rule's match text, display name, and `(Title hidden)` badge when `rule.hide_title`.
   - Update toolbar button `Title rules (N)` to show total active rules (`config.title_rules.len() + if config.use_builtin_title_rules { catalog.builtin_title_rules().len() } else { 0 }`).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets`
Expected: PASS.

- [ ] **Step 5: Commit Task 6**

```bash
git add src/gui/icons.rs src/gui/mappings.rs src/gui/settings.rs tests/gui_tests.rs
git commit -m "feat(gui): add built-in web rules toggle and 1-click Export art assets"
```

---

### Task 7: Windows-Only CI Branch Fix, `zenrpc-art-assets.zip` Release Packaging, Docs Sync & Full Release Verification

**Files:**
- Modify: `.github/workflows/ci.yml` (branches `main` + `v*`, keep strictly `windows-latest`)
- Modify: `.github/workflows/release.yml` (package `dist/zenrpc-art-assets.zip` + SHA-256 checksum alongside `zenrpc-windows-x64.exe` & `.zip`)
- Modify: `README.md`, `docs/ARCHITECTURE.md`, `docs/DEVELOPMENT.md`, `AGENTS.md` (sync icon/rule counts, built-in title rules, `Export art assets` & `zenrpc-art-assets.zip`, Windows shell filtering, runtime CJK fallback fonts)

- [ ] **Step 1: Update `.github/workflows/ci.yml` and `.github/workflows/release.yml`**

1. In `ci.yml`: replace `v1-rust` with `v*` under both `push.branches` and `pull_request.branches`; confirm `windows-latest` is the sole job.
2. In `release.yml`: stage `assets/art_assets/*.png` and `assets/art_assets/SOURCES.md` into `dist/art_assets_stage`, compress to `dist/zenrpc-art-assets.zip`, include `zenrpc-art-assets.zip` in `SHA256SUMS.txt`, `upload-artifact`, and `action-gh-release`.

- [ ] **Step 2: Sync `README.md`, `docs/ARCHITECTURE.md`, `docs/DEVELOPMENT.md`, and `AGENTS.md`**

Update counts (89 embedded PNG assets, desktop + built-in web title rules), document the 1-click **Export art assets** button & `zenrpc-art-assets.zip` release download for Discord Developer Portal, note Windows shell/`explorer.exe` filtering, and note Windows runtime CJK/symbol fallback fonts.

- [ ] **Step 3: Run Full Verification Gate & Release Build**

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release
```
Expected: All 4 commands exit `0` with zero warnings and all offline tests passing; record new release `zenrpc.exe` binary size.

- [ ] **Step 4: Commit Task 7**

```bash
git add .github/workflows/ci.yml .github/workflows/release.yml README.md docs/ARCHITECTURE.md docs/DEVELOPMENT.md AGENTS.md docs/superpowers/specs/2026-12-02-v1-1-polish-and-catalog-design.md docs/superpowers/plans/2026-12-02-v1-1-polish-and-catalog.md
git commit -m "chore(ci,release,docs): package art-assets zip, target v* Windows CI, and sync v1.1 docs"
```
