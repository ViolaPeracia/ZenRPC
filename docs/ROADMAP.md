# ZenRPC — Roadmap

## 1. Project Goal

A single-binary, lightweight native desktop utility that detects your focused window and broadcasts it to Discord Rich Presence — zero Python setup, zero Electron/WebView bloat.

---

## 2. Rust Migration Decision (`v1.0.0-rust`)

In `v0.2.1`, the *Python vs. Rust Decision Gate* defined standalone multi-machine distribution without Python as the trigger to migrate. That trigger was activated to deliver a click-and-run Windows binary (`zenrpc.exe`) while eliminating Python environment friction and Tkinter/`pystray`/`pypresence` concurrency issues.

- **Archived Python baseline:** Preserved on branch `legacy/python` and tag `v0.2.1-python`.
- **Active Rust branch:** `v1-rust` (Windows-first `v1.0.0-rust`, merged into `main` at `R4`).
- **Explicitly rejected:** Electron, Tauri/WebView, Qt, databases, cloud sync, accounts, telemetry, plugin systems.

---

## 3. Active Rust Milestones (`R0`–`R5`)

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
- [ ] **#31 (`R4.1`)** — Automated Windows x64 release workflow (`.github/workflows/release.yml`), stripped release build (`~10.9 MB` with embedded `zenrpc.ico` brand icon, 59 art assets, and Vietnamese fonts), code/security audit fixes, and black-box Windows UX verification complete on `v1-rust` (`70/70` offline tests passing; `--headless`: `~9.3 MB` WS / `~2.2 MB` Private; `--tray`: `~10.3 MB` WS / `~2.3 MB` Private; `--minimized` hidden startup, single-instance across all modes, autostart `--config` canonicalization + Registry rollback, solid non-overlapping scrollbars, sticky footers, and corrupt-JSON safety verified) — pending user approval to merge PR `#32` (`v1-rust` into `main`) and tag `v1.0.0-rust` (closes **#18**)

### Milestone R5 — Linux Port (Follow-up)
- [ ] **#23 (`R5.1`)** — Native Linux X11 (`x11rb`), `/proc`, Wayland compositor IPC (Niri/Hyprland/Sway), Linux tray, and `.AppImage`/`.deb` release (resolves **#15** and **#21**)

### Post-Parity Backlog (`v1.1+`)
- [ ] **#16** — Privacy filtering (process blacklist, title masking, Private Mode)
- [ ] **#17** — Persistent rotating local file logging

---

## 4. Historical Python Milestones (Archived in `legacy/python` / `v0.2.1-python`)

- [x] **M1** — Consolidation & core reliability (unified `app/` package, reconnect loop, per-app timers)
- [x] **M2 / M2.5** — Linux subprocess timeouts, `/proc` parsing, process/asset parity audit
- [x] **M2.6-W / M2.7-W** — Windows Win32 stabilization, offline unit tests, baseline release (**#1–#8**)
- [x] **M3-L** — Linux X11/XWayland stabilization and runtime harness (**#9–#14**)
- [x] **M-GUI & Catalog** — Bundled 59 art assets (**#19**) and CustomTkinter desktop dashboard (**#20**)
