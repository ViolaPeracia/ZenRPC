# ZenRPC Rust Migration (`v1.0.0-rust`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use the installed `executing-plans` skill to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Execute **R0** first; wait for explicit go-ahead before implementing **R1–R5**.

**Goal:** Migrate ZenRPC from Python `v0.2.1` to a standalone, single-binary native Rust desktop application for Windows (`v1.0.0-rust`) on branch `v1-rust`, with full parity, zero AI-slop native `egui` UI, extensible custom app icons, AI-agent repo setup (`AGENTS.md`), CI/CD, and a clean follow-up path for Linux (`R5`).

**Architecture:** Single Cargo crate with a dedicated actor thread (`PresenceEngine`) owning `Box<dyn RpcClient>` and `Box<dyn WindowDetector>`, communicating with the `eframe`/`egui` main thread and Windows system tray strictly through typed `crossbeam-channel` commands and immutable `EngineSnapshot` values. Built-in mappings (`data/default_mappings.json`) and 59 preview icons (`assets/art_assets/`) are embedded at compile time while user custom mappings and custom PNG icons live in `<config_dir>/config.json` and `<config_dir>/icons/`.

**Tech Stack:** Rust stable (`cargo` 1.100+), `clap`, `serde`, `serde_json`, `directories`, `crossbeam-channel`, `tracing`, `discord-rich-presence`, `eframe`/`egui`, `image`, `tray-icon`, `muda`, `open`, `rfd`, `windows` (Win32 APIs).

**Spec:** [docs/superpowers/specs/2026-11-29-rust-migration-design.md](../specs/2026-11-29-rust-migration-design.md)

## Global Constraints

- **Target release tag & version:** `v1.0.0-rust` (Windows x64 first; Linux deferred to Milestone `R5`).
- **Branching:** Keep `main` on Python `v0.2.1`, back up to `legacy/python` + tag `v0.2.1-python`, develop all Rust code on `v1-rust`, merge `v1-rust -> main` only at `R4`.
- **Single binary & zero external runtime deps:** No Python, no Node/WebView, no `xdotool`, no external assets required next to `zenrpc.exe` for built-in previews.
- **No `CLAUDE.md`:** `AGENTS.md` is the sole AI-agent handbook at repo root.
- **Concurrency safety:** Only `src/engine.rs` owns `RpcClient`; UI and tray never touch Discord IPC or mutate each other directly.
- **Zero `.unwrap()` / `.expect()` on runtime inputs or IPC payloads**; every `unsafe` Win32 FFI block requires an explicit `// SAFETY:` comment.
- **UI/UX Anti-AI-Slop:** No emoji in UI chrome, no marketing filler copy, no neon gradients/glows, no card-in-card nesting, no multi-colored button rows, strict 4px/8px grid, Vietnamese-capable bundled font, tabular numerals on timer.
- **Verification gate:** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` must all pass with fresh output before completing any task.

## Review Focus

1. **Path traversal via custom `icon_key`:** A crafted `config.json` with `"icon": "../../Windows/win"` or `"..\\secret"` must never read or write outside `<config_dir>/icons/`; `icons.rs` must allow only safe filename characters `[a-zA-Z0-9_-]` and fall back to a monogram badge on invalid keys.
2. **Corrupt JSON on disk when saving from GUI:** If `config.json` exists with invalid JSON, saving settings or mappings must surface an error and refuse to overwrite the file with `{}`.
3. **Unquoted numeric or null `client_id` in `config.json`:** `"client_id": 123456789012345678` must deserialize cleanly to `"123456789012345678"` without crashing the worker thread, and placeholder `"YOUR_CLIENT_ID_HERE"` must not spam logs every second.
4. **Clicking "Lock app" inside the GUI dashboard:** When foreground window PID equals `std::process::id()`, `ToggleLock` must lock onto the previously tracked non-ZenRPC app rather than `zenrpc.exe`.
5. **User override precedence & legacy `v0.2.1` `config.json`:** A user override `"code.exe"` or `"code"` must beat built-in `"Code.exe"` on Windows, and unmodified copies of built-in defaults in an old Python `config.json` must display as `[Default]`, not `[Custom]`.

---

## Skill Reference Map (Per Milestone & Issue)

| Milestone / Issue | Recommended Skills (notation: `name [skill]`) |
| :--- | :--- |
| **R0.1** Repo Backup, Rust Crate & CI | `systems-polyglot-engineering [skill]`, `github-pr-ci-audit [skill]`, `verification-before-completion [skill]` |
| **R0.2** `AGENTS.md`, Issue Templates & Docs | `doc-coauthoring [skill]`, `beautify-github-readme [skill]`, `deslop [skill]` |
| **R1.1** Config System & Atomic Save | `test-driven-development [skill]`, `security-and-hardening [skill]`, `systems-polyglot-engineering [skill]` |
| **R1.2** Embedded Catalog & Matcher | `test-driven-development [skill]`, `ponytail [skill]` |
| **R1.3** Actor `PresenceEngine` & Discord IPC | `test-driven-development [skill]`, `systems-polyglot-engineering [skill]`, `ponytail [skill]` |
| **R2.1** Windows Win32 Detector | `systems-polyglot-engineering [skill]`, `test-driven-development [skill]`, `security-and-hardening [skill]` |
| **R3.1** CLI, Single-Instance, Autostart & Tray | `systems-polyglot-engineering [skill]`, `security-and-hardening [skill]`, `ponytail [skill]` |
| **R3.2** Native `egui` Dashboard & Custom Icons | `frontend-design [skill]`, `ui-ux-pro-max [skill]`, `security-and-hardening [skill]`, `ponytail [skill]` |
| **R4.1** Packaging, Verification & `main` Cutover | `verification-before-completion [skill]`, `code-review-and-quality [skill]`, `finishing-a-development-branch [skill]` |
| **R5.1** Linux Port (Follow-up) | `systems-polyglot-engineering [skill]`, `test-driven-development [skill]`, `verification-before-completion [skill]` |

---

## Milestone R0 — Repo Setup, AI Agents & Docs *(Execute Now)*

### Task R0.1: Backup Python `v0.2.1`, Create `v1-rust`, Initialize Rust Crate & CI
- **Skills:** `systems-polyglot-engineering [skill]`, `github-pr-ci-audit [skill]`, `verification-before-completion [skill]`
- **Files:**
  - Create: `Cargo.toml`, `rust-toolchain.toml`, `src/lib.rs`, `src/main.rs`, `data/default_mappings.json`, `.github/workflows/ci.yml`
  - Modify: `.gitignore`
  - Remove (on `v1-rust` only): `app/`, `main.py`, `tests/`, `requirements.txt`, `pytest.ini`, `config.example.json`, `install.bat`, `install.sh`, `run.bat`, `run.sh`, `zenrpc.desktop`
- **Interfaces:**
  - Produces: compilable `zenrpc` Rust crate (`src/lib.rs` + `src/main.rs`), embedded `data/default_mappings.json` (144 entries migrated verbatim from Python `app/config.py`), green `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`.

- [ ] **Step 1:** Create GitHub milestones (`R0`–`R5`) and issues (`R0.1`–`R5.1`) via `gh` CLI; update existing open issues `#15`, `#18`, `#21` to point to `R5` / `R4`.
- [ ] **Step 2:** Create local backup branch `legacy/python` and tag `v0.2.1-python` at current `main` HEAD; switch to new branch `v1-rust`.
- [ ] **Step 3:** Extract all 144 built-in mappings from `app/config.py` into `data/default_mappings.json` (verified equal to Python `DEFAULT_CONFIG["custom_mappings"]`), then remove legacy Python files on `v1-rust` while preserving `LICENSE`, `assets/art_assets/`, and `docs/superpowers/`.
- [ ] **Step 4:** Create `rust-toolchain.toml`, `Cargo.toml` (with strict `[lints.clippy]` and release profile `lto = true`, `strip = true`, `codegen-units = 1`), updated `.gitignore`, minimal compiling `src/lib.rs` & `src/main.rs` (including a smoke test verifying `data/default_mappings.json` has 144 rules and all 59 asset PNGs exist), and `.github/workflows/ci.yml`.
- [ ] **Step 5:** Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`. Expected: all 3 exit 0 with 0 warnings and passing smoke tests.

### Task R0.2: Add AI-Agent Setup (`AGENTS.md`), Issue Templates & Rust Docs
- **Skills:** `doc-coauthoring [skill]`, `beautify-github-readme [skill]`, `deslop [skill]`
- **Files:**
  - Create: `AGENTS.md`, `.github/ISSUE_TEMPLATE/bug_report.md`, `.github/ISSUE_TEMPLATE/feature_request.md`, `docs/ARCHITECTURE.md`
  - Modify: `README.md`, `docs/DEVELOPMENT.md`, `docs/ROADMAP.md`
- **Interfaces:**
  - Produces: complete repository guidance for AI agents and human contributors with zero `CLAUDE.md` duplication and explicit UI anti-slop rules.

- [ ] **Step 1:** Write `AGENTS.md` covering project scope (`v1.0.0-rust`, Windows-first), module map, trait boundaries, concurrency invariants, UI anti-slop rules, security/path-sanitization rules, verification commands, skill recommendations per area, and "do not touch" files.
- [ ] **Step 2:** Create `.github/ISSUE_TEMPLATE/bug_report.md` and `.github/ISSUE_TEMPLATE/feature_request.md`.
- [ ] **Step 3:** Write `docs/ARCHITECTURE.md` (actor concurrency diagram, channel contracts, 3-tier icon resolution, config resolution order, Win32 detector pipeline).
- [ ] **Step 4:** Rewrite `README.md`, `docs/DEVELOPMENT.md`, and `docs/ROADMAP.md` for Rust `v1.0.0-rust` (preserving Python milestone history in `ROADMAP.md`, removing stale Python setup noise on `v1-rust`).
- [ ] **Step 5:** Re-run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` to confirm clean state.

---

## Milestone R1 — Core Config, Mappings & Engine *(Planned — Implement After R0 Approval)*

### Task R1.1: Configuration System (`src/config.rs`)
- **Skills:** `test-driven-development [skill]`, `security-and-hardening [skill]`, `systems-polyglot-engineering [skill]`
- **Files:** Create `src/config.rs`, modify `src/lib.rs`, test `tests/config_tests.rs`
- **Interfaces:**
  - Produces: `pub struct AppConfig`, `pub struct AppMapping`, `pub enum ConfigError`, `pub fn resolve_config_path(cli_override: Option<&Path>, exe_dir: &Path) -> PathBuf`, `pub fn icons_dir_for_config(config_path: &Path) -> PathBuf`, `pub fn load_config(path: &Path) -> Result<AppConfig, ConfigError>`, `pub fn save_config_atomic(cfg: &AppConfig, path: &Path) -> Result<(), ConfigError>`
- [ ] **Step 1:** Write failing tests covering: path resolution order (`--config` > portable `<exe_dir>/config.json` > `%APPDATA%\ZenRPC\config.json`), numeric & string & null `client_id` deserialization, clamping `update_interval < 15 -> 15` and `reconnect_delay < 5 -> 5`, missing file creates minimal config with empty `custom_mappings`, corrupt JSON returns `Err(ConfigError::Parse)` (never overwrites with `{}`), atomic save replaces existing file cleanly.
- [ ] **Step 2:** Run `cargo test --test config_tests` -> FAIL.
- [ ] **Step 3:** Implement `src/config.rs` with custom `serde` deserializer for `client_id` and sibling temp-file + rename atomic write.
- [ ] **Step 4:** Run `cargo test --test config_tests && cargo clippy --all-targets -- -D warnings` -> PASS.

### Task R1.2: Embedded Default Catalog & Matcher (`src/mappings.rs`)
- **Skills:** `test-driven-development [skill]`, `ponytail [skill]`
- **Files:** Create `src/mappings.rs`, modify `src/lib.rs`, test `tests/mappings_tests.rs`
- **Interfaces:**
  - Consumes: `AppMapping` from `src/config.rs`, `data/default_mappings.json`
  - Produces: `pub struct ResolvedApp { pub name: String, pub detail: String, pub icon: Option<String>, pub is_custom: bool }`, `pub struct MappingCatalog`, `MappingCatalog::new(user_mappings: &BTreeMap<String, AppMapping>)`, `MappingCatalog::resolve(&self, proc_name: &str) -> ResolvedApp`, `MappingCatalog::effective_user_overrides(&self) -> BTreeMap<String, AppMapping>`, `pub fn sanitize_icon_key(raw: &str) -> Option<String>`
- [ ] **Step 1:** Write failing tests covering: all 144 built-in rules, user override `"code.exe"` / `"code"` beating built-in `"Code.exe"`, legacy `v0.2.1` config with unmodified copies classified as default (not custom), `gimp-2.10.exe` and `DiscordPTB.exe` prefix rules, blank display name fallback producing `"Using <clean_proc>"`, `sanitize_icon_key` rejecting `"../evil"`, `"a/b"`, `"a\\b"`, empty strings, and asset integrity check verifying all 59 PNGs in `assets/art_assets/` are valid 512×512 RGBA.
- [ ] **Step 2:** Run `cargo test --test mappings_tests` -> FAIL.
- [ ] **Step 3:** Implement `src/mappings.rs` embedding `include_str!("../data/default_mappings.json")`.
- [ ] **Step 4:** Run `cargo test --test mappings_tests && cargo clippy --all-targets -- -D warnings` -> PASS.

### Task R1.3: Actor `PresenceEngine` & `RpcClient` (`src/rpc.rs`, `src/engine.rs`)
- **Skills:** `test-driven-development [skill]`, `systems-polyglot-engineering [skill]`, `ponytail [skill]`
- **Files:** Create `src/rpc.rs`, `src/engine.rs`, modify `src/lib.rs`, test `tests/engine_tests.rs`
- **Interfaces:**
  - Consumes: `AppConfig`, `MappingCatalog`, `WindowDetector`, `ActiveWindow`
  - Produces: `pub trait RpcClient: Send`, `pub struct DiscordRpcClient`, `pub enum EngineCommand { ToggleRpc, ToggleLock, ReloadConfig, ApplyConfig(AppConfig), Shutdown }`, `pub struct EngineSnapshot`, `pub struct EngineHandle { pub cmd_tx: Sender<EngineCommand>, pub snapshot: Arc<RwLock<EngineSnapshot>> }`, `pub fn truncate_utf8(s: &str, max_bytes: usize) -> &str`, `pub fn spawn_engine(...) -> (EngineHandle, JoinHandle<()>)`
- [ ] **Step 1:** Write failing offline tests with `MockRpc` and `MockDetector`: per-app timer reset on app switch & preservation on title change, UTF-8 truncation on Vietnamese/CJK/emoji at 128-byte boundary, lock-to-self guard (`pid == std::process::id()` locks previous tracked app), live reconnect when `client_id` changes via `ApplyConfig`/`ReloadConfig`, placeholder `client_id` logs once without per-second spam, idle clearing & recovery, immediate command wakeup & clean `Shutdown` calling `rpc.clear()` + `rpc.close()`.
- [ ] **Step 2:** Run `cargo test --test engine_tests` -> FAIL.
- [ ] **Step 3:** Implement `src/rpc.rs` (wrapping `discord-rich-presence`) and `src/engine.rs` (actor loop using `recv_timeout`).
- [ ] **Step 4:** Run `cargo test --test engine_tests && cargo clippy --all-targets -- -D warnings` -> PASS.

---

## Milestone R2 — Windows Native Detector

### Task R2.1: Win32 Active-Window & Process Detector (`src/detector/mod.rs`, `src/detector/windows.rs`)
- **Skills:** `systems-polyglot-engineering [skill]`, `test-driven-development [skill]`, `security-and-hardening [skill]`
- **Files:** Create `src/detector/mod.rs`, `src/detector/windows.rs`, modify `src/lib.rs`, test `tests/detector_tests.rs`
- **Interfaces:**
  - Produces: `pub struct ActiveWindow { pub pid: u32, pub process_name: String, pub title: String }`, `pub trait WindowDetector: Send`, `pub fn default_detector() -> Box<dyn WindowDetector>`
- [ ] **Step 1:** Write failing unit tests for pure parsing/normalization helpers (UTF-16 buffer decoding, basename extraction from NT/Win32 paths, empty/whitespace title trimming, invalid `HWND`/`PID == 0` handling) plus a Windows integration smoke test verifying `default_detector().active_window()` never panics.
- [ ] **Step 2:** Run `cargo test --test detector_tests` -> FAIL.
- [ ] **Step 3:** Implement `src/detector/windows.rs` using `windows` crate (`GetForegroundWindow`, `GetWindowTextW`, `GetWindowThreadProcessId`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `QueryFullProcessImageNameW`), documenting every `unsafe` block with `// SAFETY:`.
- [ ] **Step 4:** Run `cargo test --test detector_tests && cargo clippy --all-targets -- -D warnings` -> PASS.

---

## Milestone R3 — CLI Modes, System Tray & Native `egui` GUI

### Task R3.1: CLI, Single-Instance Guard, Autostart & Windows System Tray (`src/main.rs`, `src/platform.rs`, `src/tray.rs`)
- **Skills:** `systems-polyglot-engineering [skill]`, `security-and-hardening [skill]`, `ponytail [skill]`
- **Files:** Create `src/platform.rs`, `src/tray.rs`, modify `src/main.rs`, test `tests/cli_tests.rs`
- **Interfaces:**
  - Consumes: `EngineHandle`, `EngineCommand`, `EngineSnapshot`, `AppConfig`
  - Produces: CLI parser (`--gui`, `--minimized`, `--tray`, `--headless`, `--config`), `SingleInstanceGuard`, `set_autostart(enabled: bool, exe_path: &Path)`, `open_path_externally(path: &Path)`, `restore_and_focus_window(hwnd: isize)`, `SystemTrayController` (Blurple active / Red locked icon, channel-based menu).
- [ ] **Step 1:** Write unit tests for CLI argument parsing (mutually exclusive modes, `--minimized`, `--config`), RGBA Blurple/Red tray icon generation pixels, and autostart registry command quoting.
- [ ] **Step 2:** Implement `src/platform.rs` (Windows named mutex + wake signal, HKCU `Run` key launching `--minimized`, `AttachConsole(ATTACH_PARENT_PROCESS)` best-effort for `--help`/`--headless`, `windows_subsystem = "windows"` in release).
- [ ] **Step 3:** Implement `src/tray.rs` (`tray-icon` + `muda`) updating icon color whenever `snapshot.locked` changes and forwarding all actions over channels.
- [ ] **Step 4:** Wire `--headless` and `--tray` modes in `src/main.rs` with clean `Ctrl+C` / quit shutdown; run `cargo test && cargo clippy --all-targets -- -D warnings`.

### Task R3.2: Native `egui`/`eframe` Dashboard & 3-Tier Custom Icons (`src/gui/*`)
- **Skills:** `frontend-design [skill]`, `ui-ux-pro-max [skill]`, `security-and-hardening [skill]`, `ponytail [skill]`
- **Files:** Create `assets/fonts/` (Vietnamese-capable Regular + SemiBold font), `src/gui/mod.rs`, `src/gui/theme.rs`, `src/gui/icons.rs`, `src/gui/dashboard.rs`, `src/gui/mappings.rs`, `src/gui/settings.rs`
- **Interfaces:**
  - Consumes: `EngineHandle`, `AppConfig`, `MappingCatalog`, `SystemTrayController`, `platform.rs`
  - Produces: `pub fn run_gui(start_minimized: bool, ...) -> Result<(), GuiError>`, `IconStore` (3-tier lookup: `<config_dir>/icons/<key>.png` -> 59 embedded PNGs -> monogram badge, plus validated PNG import with magic-byte + size cap check).
- [ ] **Step 1:** Write unit tests for `icons.rs` (3-tier resolution order, path traversal rejection, PNG magic-byte & size validation, monogram initial generation) and `mappings.rs` filter/pagination logic.
- [ ] **Step 2:** Implement `src/gui/theme.rs` strictly following Section 4.2 Anti-AI-Slop rules (flat matte palette `#141518` / `#1E1F22` / `#26282D`, 1px hairline borders, sentence-case headings, zero emojis, tabular numerals, bundled Vietnamese font).
- [ ] **Step 3:** Implement `dashboard.rs` (Live Discord Presence Card + calm single-row controls), `mappings.rs` (debounced search, `All/Custom/Default` filter, compact rows with 20×20 icon, Add/Edit modal with `Import PNG`), and `settings.rs` (hairline-separated sections + open config/icons folder links).
- [ ] **Step 4:** Wire hide-to-tray (`WM_CLOSE` -> hide when `minimize_to_tray` is enabled), single-instance restore, and `tray` `Show Dashboard` / `Quit` channel polling in `src/gui/mod.rs`.
- [ ] **Step 5:** Run `cargo test`, `cargo clippy --all-targets -- -D warnings`, and visually verify live Windows launch (`--gui`, `--minimized`, `--tray`, Vietnamese titles, Lock app, custom PNG import).

---

## Milestone R4 — Packaging, Verification & `v1.0.0-rust` Cutover

### Task R4.1: Release Workflow, Live Windows Verification & Merge `v1-rust -> main`
- **Skills:** `verification-before-completion [skill]`, `code-review-and-quality [skill]`, `finishing-a-development-branch [skill]`
- **Files:** Create `.github/workflows/release.yml`, update `docs/ROADMAP.md`
- [ ] **Step 1:** Add `.github/workflows/release.yml` building stripped Windows x64 `zenrpc.exe` + portable `.zip` + SHA256 checksum on `v*` tag push.
- [ ] **Step 2:** Run full release build (`cargo build --release`) and execute live Windows verification checklist (startup without console flash, Discord Rich Presence sync, timer reset/preserve, GUI Lock-to-self guard, custom PNG import, single-instance raise, autostart, clean shutdown, Working Set / Private Bytes RAM check).
- [ ] **Step 3:** Review full `v1-rust` diff against spec acceptance criteria (`github-pr-ci-audit [skill]`), confirm `legacy/python` & `v0.2.1-python` are backed up on remote, merge `v1-rust -> main`, and tag `v1.0.0-rust` (closing `#18`).

---

## Milestone R5 — Linux Port (Follow-up)

### Task R5.1: Native Linux Detector, Tray, Packaging & CI
- **Skills:** `systems-polyglot-engineering [skill]`, `test-driven-development [skill]`, `verification-before-completion [skill]`
- **Scope:** Implement `src/detector/linux.rs` (`x11rb` + `/proc` + Niri/Hyprland/Sway IPC, resolving `#15` & `#21`), Linux tray & autostart, `packaging/linux/zenrpc.desktop`, and Linux build/release jobs in `ci.yml` & `release.yml`.

---

## Cost-Efficient Swarm + `/goal` Execution Blueprint (R1 → R4)

Designed to finish the entire Windows `v1.0.0-rust` migration (`#25`–`#31`) autonomously with minimal token spend, zero `Cargo.toml` merge conflicts, and zero duplicate Rust compilations.

### Core Cost-Saving Rules
1. **Cap at 3 reusable workers (instead of 1 worker per issue):** Reuse `core-worker` and `win-worker` across Wave 1 → Wave 2 so they keep warm context instead of re-reading `AGENTS.md` and the spec from scratch.
2. **Coordinator pre-pins `Cargo.toml` + trait/type contracts once (Wave 0):** Only the coordinator edits `Cargo.toml` and `src/lib.rs`, preventing merge conflicts and preventing 3 workers from downloading/rebuilding `eframe` + `windows` separately.
3. **Share `CARGO_TARGET_DIR` across `workspace: "share"` worktrees:** Workers pass `CARGO_TARGET_DIR=<repo_root>/target` when running `cargo test` / `cargo clippy` so compiled crates are reused across worktrees instead of rebuilding from scratch (~3x faster, fewer polling turns).
4. **Disjoint file ownership per worker:** No two active workers ever touch the same file.
5. **Kill each worker immediately after landing its branch** into `v1-rust` so idle workers do not accumulate context.

### Execution Waves & File Ownership

| Wave | Owner / Worker | Workspace | Issues | Exclusive Files Owned | Skills to Load |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Wave 0** *(Prep)* | `coordinator` | main (`v1-rust`) | Prep | `Cargo.toml`, `Cargo.lock`, `src/lib.rs`, interface stubs (`src/config.rs`, `src/detector/mod.rs`, `src/engine.rs` signatures only) + pre-fetch/check crates | `systems-polyglot-engineering [skill]` |
| **Wave 1** *(Parallel × 2)* | `core-worker` | `share` | **#25 (R1.1)** + **#26 (R1.2)** | `src/config.rs`, `src/mappings.rs`, `tests/config_tests.rs`, `tests/mappings_tests.rs` | `test-driven-development [skill]`, `security-and-hardening [skill]`, `ponytail [skill]` |
| **Wave 1** *(Parallel × 2)* | `win-worker` | `share` | **#28 (R2.1)** | `src/detector/mod.rs`, `src/detector/windows.rs`, `tests/detector_tests.rs` | `systems-polyglot-engineering [skill]`, `test-driven-development [skill]`, `security-and-hardening [skill]` |
| **Sync 1** | `coordinator` | main (`v1-rust`) | Land Wave 1 | Merge `core-worker` + `win-worker` into `v1-rust`, run `cargo test`, commit `#25`, `#26`, `#28` | `verification-before-completion [skill]` |
| **Wave 2** *(Parallel × 3)* | `core-worker` *(reused)* | `share` | **#27 (R1.3)** | `src/rpc.rs`, `src/engine.rs`, `tests/engine_tests.rs` | `test-driven-development [skill]`, `systems-polyglot-engineering [skill]`, `ponytail [skill]` |
| **Wave 2** *(Parallel × 3)* | `win-worker` *(reused)* | `share` | **#29 (R3.1)** | `src/platform.rs`, `src/tray.rs`, `tests/cli_tests.rs` | `systems-polyglot-engineering [skill]`, `security-and-hardening [skill]`, `ponytail [skill]` |
| **Wave 2** *(Parallel × 3)* | `gui-worker` *(new)* | `share` | **#30 (R3.2)** | `assets/fonts/*`, `src/gui/*` (`mod.rs`, `theme.rs`, `icons.rs`, `dashboard.rs`, `mappings.rs`, `settings.rs`), `tests/gui_tests.rs` | `frontend-design [skill]`, `ui-ux-pro-max [skill]`, `security-and-hardening [skill]`, `ponytail [skill]` |
| **Sync 2 + Wave 3** | `coordinator` *(all 3 workers killed after merge)* | main (`v1-rust`) | Wire `src/main.rs` + **#31 (R4.1)** | `src/main.rs`, `src/lib.rs`, `.github/workflows/release.yml`, `docs/ROADMAP.md`, `README.md` | `verification-before-completion [skill]`, `code-review-and-quality [skill]`, `github-pr-ci-audit [skill]`, `finishing-a-development-branch [skill]` |

### Recommended Model Allocation (Cost vs. Quality)
- **`coordinator` & `gui-worker`:** Primary strong model (critical for integration correctness, anti-AI-slop UI quality, and final review).
- **`core-worker` & `win-worker`:** Balanced/fast coding model (or default model if quota allows) — Rust's compiler + `clippy -D warnings` + TDD tests provide an exact mechanical safety net.

### Done Criteria & User Notification Gate (`/goal`)
Before finishing and notifying the user, the coordinator MUST confirm fresh exit code `0` for:
1. `cargo fmt --all -- --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test --all-targets`
4. `cargo build --release` (recording `target/release/zenrpc.exe` size in MB)
5. Live Windows smoke check of `target/release/zenrpc.exe` (`--help`, `--headless`, `--gui`/`--minimized` startup + Working Set / Private Bytes measurement)
6. Update `docs/ROADMAP.md`, commit & push `v1-rust`, close completed issues (`#25`–`#30` on `v1-rust`; `#31` & `#18` + merge `v1-rust -> main` + tag `v1.0.0-rust` only when explicitly authorized in the user's `/goal` instruction), then send a concise completion report to the user.
