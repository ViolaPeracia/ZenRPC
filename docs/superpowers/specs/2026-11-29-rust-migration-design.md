# ZenRPC — Rust Migration (Windows-First), Repo Setup & AI-Agent Workflow Design

- **Date:** 2026-11-29
- **Target Repository:** `ViolaPeracia/ZenRPC`
- **Target Version / Tag:** `v1.0.0-rust` (Windows-first native Rust release, migrating from Python `v0.2.1`)
- **Status:** Updated per Review — Pending Final Approval

---

## 1. Intent & Why

ZenRPC is a personal, lightweight desktop background utility that detects the active foreground window and broadcasts it to Discord Rich Presence.

The Python `v0.2.1` implementation requires installing Python, managing a `.venv`, and installing native wrappers (`pywin32`, `psutil`, `pystray`, `customtkinter`, `pypresence`). Mixing Tkinter's mainloop, `pystray`'s background thread, and `pypresence`'s internal `asyncio` event loop also caused thread-safety crashes and shutdown races.

**Goal of this migration:** Build a **single-binary native Rust desktop application for Windows first** (`v1.0.0-rust` — download `zenrpc.exe` and run, no Python required) that achieves full feature parity with `v0.2.1`, upgrades the UI/UX into a calm Discord-native dark utility, fixes all architectural flaws from the audit, and sets up the repository with clean AI-agent guidance, docs, CI, and GitHub issues. Linux support stays cleanly isolated behind platform traits so it can be added in a dedicated follow-up milestone without redesign.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
1. **Single standalone Windows binary (`zenrpc.exe`):** Zero Python or external runtime dependencies; built automatically on `v*` release tags (`v1.0.0-rust`) via GitHub Actions.
2. **Native Rust GUI + System Tray + Headless CLI:** Single-process `eframe`/`egui` dashboard with custom Discord-native dark theme + Windows system tray + CLI flags (`--gui`, `--minimized`, `--tray`, `--headless`, `--config <path>`).
3. **Full Parity + Extensible Custom Apps + Audit Bug Elimination:**
   - Single source of truth for all 144 built-in app rules (`data/default_mappings.json`, compiled into the binary via `include_str!`).
   - **Extensible icon pipeline for custom user apps:** 3-tier preview icon lookup (`<config_dir>/icons/<key>.png` user override/custom icons → 59 embedded built-in icons from `assets/art_assets/` → clean generated monogram badge), plus an "Import PNG / Open Icons Folder" action in Mapping Manager so users adding any new app get a real preview icon locally while uploading the same asset key to Discord Developer Portal.
   - Single-owner actor thread for `PresenceEngine` + Discord IPC (zero cross-thread socket or UI races).
   - Lock-to-self guard (clicking "Lock Current App" in the dashboard locks the last non-ZenRPC app instead of ZenRPC itself).
   - Clean separation of built-in defaults vs. user `custom_mappings`, case-insensitive & `.exe`-agnostic matching with user-override priority, atomic config saves, numeric/string `client_id` coercion, no silent wipe on invalid JSON, and live reconnect on `client_id` change.
   - Native Win32 window detection via the `windows` crate (no `psutil` or external helpers).
   - Single-instance enforcement (relaunching `zenrpc.exe` raises the existing dashboard window instead of spawning duplicate tray icons).
4. **Safe Branching & Archive Strategy:** Develop the entire Rust rewrite on branch `v1-rust` while keeping `main` intact on Python `v0.2.1`. Back up Python to branch `legacy/python` (and tag `v0.2.1-python`), then merge `v1-rust` into `main` once Windows `v1.0.0-rust` reaches parity.
5. **AI-Agent-Ready Repository Setup & GitHub Issue Plan:** Canonical `AGENTS.md` (no `CLAUDE.md`), rewritten `README.md` / `docs/ARCHITECTURE.md` / `docs/DEVELOPMENT.md` / `docs/ROADMAP.md`, GitHub issue templates, Windows CI (`ci.yml`), and GitHub Milestones/Issues (`R0`–`R5`).

### Non-Goals (`v1.0.0-rust`)
- **Linux implementation & Linux packaging in `v1.0.0-rust`:** Deferred to Milestone `R5 — Linux Port` (existing issues `#15` & `#21` stay tracked there; platform traits keep Linux easy to drop in later).
- **macOS support:** Out of scope (trait-ready, not built or tested).
- **Privacy filtering (`#16`) and persistent rotating file logging (`#17`):** Deferred to post-parity `v1.1` (existing issues remain open).
- **Web/Qt/Electron UI, databases, cloud sync, accounts, telemetry, or plugin systems:** Explicitly rejected per `ROADMAP.md` Section 10.

### Anti-Goals
- Flashing a black terminal window when double-clicking `zenrpc.exe` or starting on Windows login.
- Shipping `egui`'s default developer-tool gray look instead of a crafted desktop utility theme.
- Keeping Python and Rust code mixed together on the active branch (`v1-rust` starts clean with Rust only).
- Duplicating the 144 built-in app mappings across two files.
- Splitting into a multi-crate Cargo workspace before code size justifies it.

---

## 3. Approaches Considered

### 3.1 GUI Architecture
| Approach | Summary | Trade-offs | Decision |
| :--- | :--- | :--- | :--- |
| **A. Single-process native Rust GUI (`eframe`/`egui`) + Native Tray** | One `zenrpc.exe` running `eframe` on the main thread with custom `theme.rs`, `--minimized` for hidden startup, and `--tray` for pure tray-only mode (~5–10 MB RAM). | Keeps GPU context (~25–50 MB RAM) while hidden in `--gui`/`--minimized` mode; requires custom `egui::Visuals` + font styling instead of CSS. Simplest architecture, instant show/restore on Windows, zero WebView/Node dependencies, crisp custom visual polish achievable via `theme.rs`, stable API for AI agents. | **Selected** (User picked Native Rust GUI & Windows-first; single-process `eframe` chosen over `iced` for API stability and over multi-process daemon+GUI for simplicity on Windows). |
| **B. Daemon + On-Demand GUI Subprocess** | Background tray daemon spawns `zenrpc.exe --gui-window` on demand over local IPC. | Drops hidden RAM to ~5–10 MB and solves Wayland hide/reopen quirks, but adds local IPC + multi-process lifecycle complexity unnecessary for Windows-first `v1.0.0-rust`. | Rejected for `v1.0.0-rust` (can be revisited in `R5` if Linux Wayland requires it). |
| **C. Native Rust GUI (`iced`)** | Retained Elm-style native GUI. | Frequent breaking API changes across versions (high friction for AI agents) and heavier tray-daemon wiring. | Rejected |
| **D. Tauri v2 (Rust + HTML/TS)** | Rust backend with WebView2 dashboard. | Adds Node/TS frontend stack and contradicts ZenRPC's no-web-UI rule. | Rejected |

### 3.2 Git & Migration Strategy
- **Selected (User Decision):** Keep `main` untouched on Python `v0.2.1` during development. Create `legacy/python` backup branch (plus `v0.2.1-python` tag) from `main`, and build the clean Rust repository on branch `v1-rust`. Merge `v1-rust` into `main` once Windows `v1.0.0-rust` passes all acceptance gates.
- **Rejected:** Wiping `main` upfront in R0 (leaves `main` broken during R0–R3) or keeping Python inside a subfolder on `v1-rust` (confuses AI agents).

---

## 4. Technical Design

### 4.1 Repository Layout (on branch `v1-rust`)
```text
ZenRPC/
├── AGENTS.md                        # Canonical AI coding agent handbook (single source of truth)
├── Cargo.toml                       # Single crate, strict clippy/rust lints, LTO + strip release profile
├── rust-toolchain.toml              # Pins stable Rust channel + rustfmt/clippy components
├── README.md                        # End-user guide (Windows download/install, Discord Art Assets, CLI flags)
├── LICENSE                          # GPL-3.0-only (preserved)
├── .gitignore                       # /target, local config.json, OS artifacts
├── .github/
│   ├── ISSUE_TEMPLATE/
│   │   ├── bug_report.md
│   │   └── feature_request.md
│   └── workflows/
│       ├── ci.yml                   # Windows (primary): cargo fmt --check, clippy, cargo test
│       └── release.yml              # Tag v*: build stripped Windows x64 zenrpc.exe + GitHub Release
├── data/
│   └── default_mappings.json        # Single source of truth for all 144 built-in process rules
├── assets/
│   ├── fonts/                       # Bundled open-license Vietnamese-capable sans-serif font (Regular + SemiBold)
│   └── art_assets/                  # Preserved 59x 512x512 RGBA PNGs + README.md + SOURCES.md
├── docs/
│   ├── ARCHITECTURE.md              # Actor threading, channels, traits, config & Win32 detector flows
│   ├── DEVELOPMENT.md               # Local build, offline tests, Windows verification, adding mappings
│   ├── ROADMAP.md                   # Rust milestones (R0–R5) + archived Python history
│   └── superpowers/                 # Preserved specs & implementation plans
└── src/
    ├── main.rs                      # Entry point, Windows subsystem, CLI (clap), logging, mode dispatch
    ├── lib.rs                       # Exposes core modules for offline integration tests in tests/
    ├── config.rs                    # Config schema, path resolution, validation, atomic save
    ├── mappings.rs                  # Embedded default catalog + user-override-first matcher
    ├── rpc.rs                       # RpcClient trait + DiscordRpcClient (discord-rich-presence)
    ├── engine.rs                    # Actor-style PresenceEngine, commands, snapshots, UTF-8 truncation
    ├── platform.rs                  # Single-instance guard, Win32 focus/restore, autostart, open file
    ├── tray.rs                      # Windows system tray (Blurple/Red icon, channel-based menu)
    ├── detector/
    │   ├── mod.rs                   # WindowDetector trait + ActiveWindow { pid, process_name, title }
    │   └── windows.rs               # Native Win32 foreground window + process executable resolution
    └── gui/
        ├── mod.rs                   # eframe App root, hide/restore to tray, channel polling, font setup
        ├── theme.rs                 # Custom Discord-native dark Visuals, spacing, radii, color tokens
        ├── icons.rs                 # 3-tier icon loader: user icons/ dir -> 59 embedded PNGs -> monogram badge
        ├── dashboard.rs             # Live Discord activity preview card + quick controls
        ├── mappings.rs              # Debounced search, filter chips, paginated rows, add/edit modal & PNG import
        └── settings.rs              # Grouped settings cards (Discord, Behavior, Window & Startup)
```

### 4.2 UI/UX Design Philosophy ("Crafted Native Utility — Zero AI Design Slop")
`egui` looks like a debug tool only when left on its default gray theme, and looks like AI slop when stuffed with emojis, neon badges, and rainbow buttons. ZenRPC ships a dedicated `src/gui/theme.rs` built around restraint, native desktop clarity, and explicit **anti-slop rules**:

1. **Restrained Dark Surfaces (Discord-Native, Matte & Flat):**
   - **2-step elevation only:** Base canvas `#141518` → Card surface `#1E1F22` (no card-inside-card nesting). Interactive hover/input fill `#26282D`, 1px hairline border `#2D3036`, subtle corners (`6–8px`).
   - **Color restraint:** Most buttons are quiet neutral surfaces (`#26282D` with `#32353C` hover) — **never** a row of competing bright blue/green/orange/red buttons. Discord Blurple (`#5865F2`) is reserved for the single primary action per view and the active elapsed timer; semantic status dots (`8px`) use Emerald (`#23A55A`), Amber (`#F0B232`), and Coral Red (`#DA373C`) sparingly.
2. **Typography & Strict 4px/8px Spatial Grid:**
   - Bundled open-license sans-serif font (**Inter** or **Be Vietnam Pro** Regular + SemiBold) with full Vietnamese diacritics.
   - Sentence-case headings (no shouting `ALL CAPS` banners), strict 3-step scale (`15px SemiBold` titles, `13px Regular` body, `11.5px` muted metadata `#8E9297`), and tabular numerals on the elapsed timer (`04:12 elapsed`) so digits never jitter.
   - Uniform control heights (`32px` inputs and buttons) and consistent `8 / 12 / 16 / 20px` spacing.
3. **Explicit Anti-AI-Slop Guardrails (enforced in `AGENTS.md` and UI reviews):**
   - **No emoji in UI chrome** (no `🚀`, `⚡`, `✨`, `🔒`, `✓` spam in titles, tabs, or buttons).
   - **No marketing/filler subtitles** (e.g., no *"Seamlessly manage your Discord presence..."* — show the control directly; only add helper text when explaining a real constraint like Discord's 15s rate limit).
   - **No neon gradients, glowing borders, fake glassmorphism, or decorative stat-counter cards.**
   - **No multi-colored button rows or pill/badge clutter** (at most one primary accent button per screen; use plain text or subtle monochrome tags for `[Default]`/`Custom`).
   - **No permanently huge inline forms** stealing half the viewport (Add/Edit Mapping opens a focused modal dialog).
4. **Screen Structure (`~760×540`, min `700×480`):**
   - **Top Bar:** Compact segmented tabs (`Activity`, `Mappings`, `Settings`) on the left; quiet status dot + text (`Connected` / `Reconnecting` / `Paused`) and optional lock indicator on the right.
   - **Activity Tab:** One crisp Discord Presence Card (72×72 rounded icon, app name, activity detail, single-line ellipsized window title, tabular elapsed timer) + one calm horizontal action bar (`Pause RPC` / `Lock app` / `Reload config` / `Hide to tray`).
   - **Mappings Tab:** Single-row toolbar (search input + `All / Custom / Default` filter + primary `Add mapping` button) above a clean aligned table (20×20 icon, process name, display name, detail, subtle `Edit` / `Remove` actions) and compact pagination footer.
   - **Settings Tab:** Clean form sections separated by hairline dividers (*Discord*, *Behavior*, *Window & Startup*) — not nested box clutter — with inline validation and quiet links to open the config or icons folder.
5. **Custom User App Icons Without Rebuilding:**
   - When a user adds a custom app mapping (e.g. `my_tool.exe` with `"icon": "my_tool"`), Discord displays whatever image the user uploaded to Discord Developer Portal under asset key `my_tool`.
   - For ZenRPC's local Dashboard preview, `src/gui/icons.rs` resolves icons in 3 tiers:
     1. **User local icons directory** (`<config_dir>/icons/<icon_key>.png`): users can drop PNGs directly or click **"Import PNG"** in the Add/Edit Mapping modal (copies/resizes into `<config_dir>/icons/`). Also lets users override any built-in preview icon.
     2. **59 embedded built-in PNGs** compiled from `assets/art_assets/` into `zenrpc.exe`.
     3. **Generated Monogram Badge:** If no PNG exists, renders a clean rounded muted tile with the app's 1–2 letter initials instead of a blank gray square.

### 4.3 Concurrency & Threading Model (Fixes Audit Bugs #1 & #3)
- **Engine Thread (`std::thread`):** Sole owner of `Box<dyn RpcClient>`, `Box<dyn WindowDetector>`, per-app timer state, and lock state. Blocks on `crossbeam_channel::Receiver::recv_timeout(...)` so commands (`ToggleRpc`, `ToggleLock`, `ReloadConfig`, `ApplyConfig`, `Shutdown`) wake immediately instead of sleeping up to `update_interval`.
- **Immutable State Snapshots:** Engine publishes `EngineSnapshot` (via `Arc<RwLock<EngineSnapshot>>`) and calls `egui::Context::request_repaint()` only when visible and state changes.
- **Tray Events:** Tray menu actions never mutate GUI widgets or RPC sockets directly; they send `EngineCommand` to the engine channel and `UiCommand` (`ShowWindow`, `Quit`) to the GUI channel. Tray icon color (Blurple vs. Red) updates whenever `snapshot.locked` changes in **both** `--gui`/`--minimized` and `--tray` modes.
- **Clean Shutdown:** Closing or quitting sends `EngineCommand::Shutdown` and joins the engine thread before process exit so `rpc.clear()` completes reliably.

### 4.4 Launch Modes, Windows Subsystem & Single-Instance *(Builder Calls)*
- **Windows PE Subsystem *(our call)*:** Compile release builds with `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` so double-clicking `zenrpc.exe` and Windows autostart **never** flash a black console window (even on Windows 11 with Windows Terminal). When launched from an existing terminal with `--help` or `--headless`, attach best-effort to the parent console via `AttachConsole(ATTACH_PARENT_PROCESS)` so logs/help still print.
- **Launch Modes *(our call)*:**
  - `--gui` *(default)*: Opens Dashboard + System Tray.
  - `--minimized`: Starts GUI + System Tray **hidden in the tray** so `start_on_login` launches silently while keeping *"Show Dashboard"* working on click.
  - `--tray`: Pure tray-only mode without initializing `eframe`/GPU (~5–10 MB RAM; menu has Enable/Disable RPC, Lock/Unlock, Reload Config, Open `config.json`, Quit — no Dashboard).
  - `--headless`: Pure background daemon without GUI or tray.
  - `--config <path>`: Custom config file override.
- **Single-Instance Guard *(our call)*:** Enforce one running instance per resolved config path using a Windows named mutex + lightweight wake-up signal. Launching `zenrpc.exe` while already running in the tray signals the running instance to show and focus its Dashboard window, then exits cleanly.

### 4.5 Configuration & Migration Compatibility (Fixes Audit Bugs #4, #5, #6, #7, #8, #9)
- **Path Resolution Order:**
  1. `--config <path>` CLI argument if provided.
  2. Portable mode: `<exe_dir>/config.json` if that file already exists.
  3. Standard Windows AppData directory (`directories::ProjectDirs`): `%APPDATA%\ZenRPC\config.json`.
- **Schema & Validation:**
  - Backward-compatible with Python `v0.2.1` `config.json`: `client_id` (accepts JSON string or integer via custom deserializer, trims whitespace; null/missing -> `""`), `update_interval` (clamped `>= 15`, default `15`), `reconnect_delay` (clamped `>= 5`, default `30`), `show_window_title` (`true`), `clear_on_idle` (`true`), `minimize_to_tray` (`true`), `start_on_login` (`false`), `custom_mappings` (`BTreeMap<String, AppMapping>`, default `{}`).
  - First run creates a minimal `config.json` with `"custom_mappings": {}` (never dumping the 144 built-in defaults into the user's file).
  - When loading a legacy `v0.2.1` `config.json` that contains unmodified copies of built-in defaults, `MappingCatalog` treats entries identical to defaults as `[Default]` rather than `[Custom]`.
- **Atomic Saves & Safety:** Writes to a sibling temp file and atomically renames (`std::fs::rename` / `ReplaceFileW`). If `config.json` exists and fails to parse, GUI save returns a visible error instead of overwriting with `{}`.
- **Live Reconnect & Backoff:** Changing `client_id` while connected triggers immediate disconnect + reconnect. Unconfigured `"YOUR_CLIENT_ID_HERE"` or empty `client_id` logs once per state transition (no per-second spam).

### 4.6 Process Matching, Lock Mode & Windows Detector (Fixes Audit Bugs #2, #9, #12)
- `data/default_mappings.json` embeds all 144 built-in rules (migrated verbatim from Python `app/config.py`).
- Case-insensitive, `.exe`-agnostic lookup checks **user `custom_mappings` first**, then built-in defaults, then prefix rules (`gimp-`/`gimp_`, `discordptb`/`discord-ptb`), then fallback `Using <clean_proc>`.
- Blank `display_name` in Mapping Manager resolves `name` before generating `Using <resolved_name>`.
- **Lock-to-self guard:** `ActiveWindow` includes `pid: u32`. When `ToggleLock` runs and `active.pid == std::process::id()`, the engine locks onto the last tracked non-ZenRPC `current_proc` + `current_title`.
- **UTF-8 truncation:** Truncates at UTF-8 char boundaries (`<= 128` bytes) without splitting Vietnamese/CJK/emoji code points.
- **Win32 Detector (`src/detector/windows.rs`):** Pure `windows` crate (`GetForegroundWindow`, `GetWindowTextW`, `GetWindowThreadProcessId`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW`), safely returning `None` on `HWND == 0`, `pid == 0`, `ACCESS_DENIED`, or exited processes.

### 4.7 Core Crate Stack *(Builder Call)*
- `clap` (derive), `serde` + `serde_json`, `directories`, `crossbeam-channel`, `tracing` + `tracing-subscriber`
- `discord-rich-presence` (Discord IPC over Windows named pipes)
- `eframe` / `egui` (native GUI), `image` (PNG decoding for embedded & user custom icons)
- `tray-icon` + `muda` (native Windows system tray + menu)
- `open` (open `config.json` / config & icons folders in OS default handler)
- `rfd` (native Windows file picker for importing custom `.png` icons in Mapping Manager)
- `windows` (`cfg(windows)` — Win32 window detection, console attach, foreground focus, single-instance mutex, HKCU `Run` autostart)

---

## 5. AI-Agent Developer Setup & Documentation Plan

1. **`AGENTS.md` (Root — Canonical Agent Handbook, no `CLAUDE.md`):**
   - Project overview, Windows-first `v1.0.0-rust` scope, and non-negotiable constraints (single binary, no web UI, offline tests).
   - Module map (`src/` responsibilities and trait boundaries).
   - Exact verification commands: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
   - Concurrency invariant ("Only `engine.rs` owns `RpcClient`; UI and tray communicate strictly via channels + snapshots").
   - UI anti-slop rules (no emojis in UI chrome, no marketing filler copy, no neon gradients/glows, no card-in-card nesting, no multi-colored button rows, strict 4px/8px grid & `theme.rs` tokens).
   - Rules for adding built-in app mappings (`data/default_mappings.json` + `assets/art_assets/<key>.png` + integrity test) and "do not touch" files (`LICENSE`, `assets/art_assets/SOURCES.md`).
2. **Documentation Updates (on `v1-rust`):**
   - `README.md`: Rewritten for Rust `v1.0.0-rust` (Windows download & run, Discord Art Assets setup, custom app icons folder, CLI flags, supported apps, building from source, Linux roadmap note).
   - `docs/ARCHITECTURE.md`: Actor thread diagram, channel contracts, config resolution, 3-tier icon pipeline, Win32 detector flow.
   - `docs/DEVELOPMENT.md`: Rust toolchain setup, offline testing, Windows verification checklist, adding mappings, UI theme tokens.
   - `docs/ROADMAP.md`: Records Rust Decision Gate activation, archives Python `M1`–`M-GUI`, and tracks Rust milestones `R0`–`R5`.
3. **GitHub Templates & CI:**
   - `.github/ISSUE_TEMPLATE/bug_report.md` and `feature_request.md`.
   - `.github/workflows/ci.yml` (runs `fmt`, `clippy`, `test` on `windows-latest`).
   - `.github/workflows/release.yml` (builds stripped Windows x64 `zenrpc.exe` + zip on `v*` tags such as `v1.0.0-rust`).

---

## 6. GitHub Milestones & Issues Plan

### Branching & Issue Triage
- **Backup Python:** Create tag `v0.2.1-python` and branch `legacy/python` from current `main`, and develop Rust on branch `v1-rust`.
- **Existing Open Issues:**
  - `#18` (*Optional standalone packaging*): Linked to Milestone `R4` (closed on Windows `v1.0.0-rust` release).
  - `#15` (*Native compositor IPC*) & `#21` (*Native Wayland detection*): Re-targeted to Milestone `R5 — Linux Port`.
  - `#16` (*Privacy filtering*) & `#17` (*Persistent file logging*): Kept in post-parity `v1.1` backlog.

### New Milestones & Issues *(to be created via `gh` CLI in R0 after approval)*

| Milestone | Issue | Title | Deliverable & Acceptance Gate |
| :--- | :--- | :--- | :--- |
| **R0 — Repo Setup, AI Agents & Docs** | R0.1 | `[Setup] Backup Python to legacy/python and initialize Rust crate & CI on v1-rust` | Tag `v0.2.1-python`, branch `legacy/python`, clean `v1-rust` branch with `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, and green Windows `ci.yml`. |
| **R0 — Repo Setup, AI Agents & Docs** | R0.2 | `[Docs] Add AI agent setup (AGENTS.md) and Rust documentation` | `AGENTS.md`, issue templates, `docs/ARCHITECTURE.md`, rewritten `README.md`, `docs/DEVELOPMENT.md`, `docs/ROADMAP.md`. |
| **R1 — Core Config, Mappings & Engine** | R1.1 | `[Core] Configuration loader, path resolution, validation, and atomic save` | `src/config.rs` with `--config` / portable / `%APPDATA%` resolution, string/int `client_id`, `>=15s`/`>=5s` clamps, atomic save, corrupt-JSON safety, unit tests. |
| **R1 — Core Config, Mappings & Engine** | R1.2 | `[Core] Embedded 144-app catalog and user-override-first matcher` | `data/default_mappings.json` + `src/mappings.rs` with case/extension-agnostic matching, GIMP/DiscordPTB rules, fallback, and asset integrity test against all 59 PNGs. |
| **R1 — Core Config, Mappings & Engine** | R1.3 | `[Core] Actor-based PresenceEngine and Discord IPC client` | `src/rpc.rs` (`RpcClient` trait + `discord-rich-presence`) & `src/engine.rs` with channel commands, snapshots, per-app timers, lock-to-self guard, live `client_id` reconnect, UTF-8 truncation, offline mock tests. |
| **R2 — Windows Native Detector** | R2.1 | `[Windows] Native Win32 active-window and process detector` | `src/detector/mod.rs` & `src/detector/windows.rs` using `windows` crate (`GetForegroundWindow`, `GetWindowTextW`, `QueryFullProcessImageNameW`), edge-case handling & unit tests. |
| **R3 — CLI, System Tray & Native GUI** | R3.1 | `[Windows] CLI modes, single-instance guard, autostart, and System Tray` | `src/main.rs`, `src/platform.rs`, `src/tray.rs` with `windows_subsystem = "windows"`, `--gui`/`--minimized`/`--tray`/`--headless`, Blurple/Red tray icon, single-instance raise, HKCU autostart. |
| **R3 — CLI, System Tray & Native GUI** | R3.2 | `[GUI] Native egui/eframe Dashboard with Discord-native dark theme, custom icons & Vietnamese font` | `src/gui/*` (`theme.rs`, `icons.rs`, `dashboard.rs`, `mappings.rs`, `settings.rs`) with 3-tier icon loader + PNG import, Live Preview Card, Quick Controls, debounced filterable Mapping Manager, grouped Settings cards, hide-to-tray & Win32 restore. |
| **R4 — Windows Packaging & v1.0.0-rust Cutover** | R4.1 | `[Release] Windows standalone release workflow, verification, and merge v1-rust -> main` | `.github/workflows/release.yml`, Windows runtime/RAM verification, merge `v1-rust` into `main`, tag `v1.0.0-rust` (closes `#18`). |
| **R5 — Linux Port (Follow-up)** | R5.1 | `[Linux] Native X11 (x11rb), /proc, Wayland IPC, Linux tray, and AppImage/deb release` | `src/detector/linux.rs`, Linux tray/autostart/packaging, Linux CI & release job (resolves `#15` & `#21`). |

---

## 7. What Is Left to the Builder
- Exact crate minor versions compatible with current Rust stable (`cargo` 1.100).
- Exact permissive Vietnamese-capable font asset (e.g., Inter or Be Vietnam Pro Regular + SemiBold).
- Exact spacing/pixel tweaks within the defined `theme.rs` color & typography system.
- Optional Windows `.msi`/NSIS installer alongside the required standalone portable `zenrpc.exe`.
