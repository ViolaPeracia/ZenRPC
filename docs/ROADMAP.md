# ZenRPC — Roadmap

## 1. Project Goal

A single-binary, lightweight native desktop utility that detects your focused window and broadcasts it to Discord Rich Presence — zero Python setup, zero Electron/WebView bloat.

---

## 2. Rust Migration Decision (`v1.0.0-rust`)

In `v0.2.1`, the *Python vs. Rust Decision Gate* defined standalone multi-machine distribution without Python as the trigger to migrate. That trigger was activated to deliver a click-and-run Windows binary (`zenrpc.exe`) while eliminating Python environment friction and Tkinter/`pystray`/`pypresence` concurrency issues.

- **Archived Python baseline:** Preserved on branch `legacy/python` and tag `v0.2.1-python`.
- **Active Rust branch:** `main` (`v1.0.0-rust` shipped via PR `#32` from `v1-rust` and published on GitHub Releases).
- **Explicitly rejected:** Electron, Tauri/WebView, Qt, databases, cloud sync, accounts, telemetry, plugin systems.

---

## 3. Completed Rust Migration Milestones (`R0`–`R4`)

### Milestone R0 — Repo Setup, AI Agents & Docs
- [x] **#22 (`R0.1`)** — Backup Python `v0.2.1` to `legacy/python` + tag `v0.2.1-python`, initialize Rust crate, `data/default_mappings.json`, and Windows CI on `v1-rust`
- [x] **#24 (`R0.2`)** — Add `AGENTS.md`, GitHub issue templates, `docs/ARCHITECTURE.md`, and rewrite `README.md`, `docs/DEVELOPMENT.md`, `docs/ROADMAP.md`

### Milestone R1 — Core Config, Mappings & Engine
- [x] **#25 (`R1.1`)** — Configuration loader, path resolution (`--config` / portable / `%APPDATA%`), validation, and atomic save
- [x] **#26 (`R1.2`)** — Embedded 151-rule default catalog and user-override-first case/extension-agnostic matcher
- [x] **#27 (`R1.3`)** — Actor-based `PresenceEngine` and `discord-rich-presence` IPC client (lock-to-self guard, live `client_id` reconnect, UTF-8 byte truncation)

### Milestone R2 — Windows Native Detector
- [x] **#28 (`R2.1`)** — Native Win32 active-window and executable detector via `windows` crate

### Milestone R3 — CLI, System Tray & Native GUI
- [x] **#29 (`R3.1`)** — CLI modes (`--gui`, `--minimized`, `--tray`, `--headless`, `--config`), single-instance guard, HKCU autostart, and Blurple/Red system tray
- [x] **#30 (`R3.2`)** — Native `egui`/`eframe` desktop dashboard with anti-slop dark theme, 3-tier custom icons (`Import PNG`), and bundled Vietnamese font

### Milestone R4 — Windows Packaging & `v1.0.0-rust` Release
- [x] **#31 (`R4.1`)** — Automated Windows x64 release workflow (`.github/workflows/release.yml`), stripped release build (`~10.9 MB` with embedded `zenrpc.ico` brand icon, 59 art assets, and Vietnamese fonts), code/security audit fixes, black-box Windows UX verification (`70/70` offline tests passing), merged PR `#32` (`v1-rust` into `main`), and published `v1.0.0-rust` (closed **#18**)

---

## 4. Active Roadmap (`v1.1`, `v1.2` & `R5`)

### Milestone `v1.1` — Privacy, Smart Detection & Richer Presence (PR `#38`)
- [x] **#16** — Privacy filtering (`exclude_processes` blacklist, per-app `hide_title` masking, and Private Mode toggle in Dashboard & Tray)
- [x] **#17** — Persistent rotating local file logging (opt-in `tracing` file output in `logs/zenrpc.log`, deduplicated `INFO` transitions, + **Open logs folder** in Settings)
- [x] **#37** — Smart Detection: title-based rules (`title_rules` with per-rule timers + 24 built-in privacy-safe browser rules), Windows UWP (`ApplicationFrameHost.exe`) child PID resolution, Alt+Tab/shell chrome classification, and real Idle/AFK detection (`GetLastInputInfo`, exempting foreground `Watching` windows)
- [x] **#33** — Rich Presence enhancements: per-app `ActivityType`, `small_image`/`small_text`, validated `https://` buttons, Manual/Custom Status mode, runtime CJK/symbol fallback fonts, and 170 desktop rules / 89 art assets (1-click Export + `zenrpc-art-assets.zip`)

### Milestone `v1.2` — UX Polish, Localization & Distribution
- [ ] **#34** — Mappings UX: pick from running/recently focused apps & Import/Export `custom_mappings` JSON (excluding `client_id`)
- [ ] **#35** — Optional Global Hotkeys (`Toggle RPC`, `Toggle Lock`, `Private Mode`) & Bilingual UI (English / Vietnamese)
- [ ] **#36** — Windows package distribution (Winget / Scoop) & opt-in manual update check (zero background network calls)

### Milestone `R5` — Linux Port (Follow-up)
- [ ] **#23 (`R5.1`)** — Native Linux X11 (`x11rb`), `/proc`, Wayland compositor IPC (Niri/Hyprland/Sway), Linux tray, and `.AppImage`/`.deb` release (resolves **#15** and **#21**)

---

## 5. Historical Python Milestones (Archived in `legacy/python` / `v0.2.1-python`)

- [x] **M1** — Consolidation & core reliability (unified `app/` package, reconnect loop, per-app timers)
- [x] **M2 / M2.5** — Linux subprocess timeouts, `/proc` parsing, process/asset parity audit
- [x] **M2.6-W / M2.7-W** — Windows Win32 stabilization, offline unit tests, baseline release (**#1–#8**)
- [x] **M3-L** — Linux X11/XWayland stabilization and runtime harness (**#9–#14**)
- [x] **M-GUI & Catalog** — Bundled 59 art assets (**#19**) and CustomTkinter desktop dashboard (**#20**)
