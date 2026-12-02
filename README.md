<p align="center">
  <img src="assets/readme/hero.svg" alt="ZenRPC — Native Rust Discord Rich Presence desktop utility" width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-stable-DEA584?logo=rust&logoColor=white" alt="Rust stable">
  <img src="https://img.shields.io/badge/Platform-Windows%20x64%20(Linux%20in%20R5)-5865F2" alt="Platform Windows x64">
  <img src="https://img.shields.io/badge/License-GPL%20v3-blue" alt="GPL-3.0-only">
</p>

> **Current Release (`v1.1.0`):** ZenRPC is a standalone native Rust binary for Windows x64 (Linux support follows in `R5`). The archived Python `v0.2.1` version remains preserved on branch `legacy/python` and tag `v0.2.1-python`.

---

## What ZenRPC Does

ZenRPC runs quietly in your Windows system tray, detects your focused desktop application via Win32 APIs, and broadcasts it to your Discord profile through local Discord IPC.

- **Single standalone executable:** Run `zenrpc.exe` directly — no Python runtime, virtual environments, Electron, or WebView dependencies.
- **Native Rust GUI & System Tray:** Matte dark `egui`/`eframe` dashboard with a dynamic Blurple (active) / Coral Red (locked) tray icon and four launch modes (`--gui`, `--minimized`, `--tray`, `--headless`).
- **Privacy Filtering (`#16`):** Exclude sensitive processes (`exclude_processes` blacklist), hide window titles per app (`hide_title`), or switch on **Private mode** from the Dashboard or Tray to mask activity with a custom status line and a fresh private session timer (preserving any locked app or custom status in memory until you exit; auto-detected apps resume with a fresh timer).
- **Smart Detection (`#37`):** Distinguish browser tabs or sub-apps with **Title rules** (including 24 privacy-safe built-in browser rules in `data/default_title_rules.json`), detect Windows Store / UWP apps (`ApplicationFrameHost.exe`) accurately, hold your active app during transient Windows shell chrome (`Alt+Tab`, taskbar, Start, `explorer.exe`) while clearing on Desktop/Lock (`clear_on_idle`), and clear automatically after configurable AFK inactivity (`idle_timeout_secs` via `GetLastInputInfo`) while exempting foreground windows classified as `Watching` (YouTube, Twitch, Netflix, Bilibili, VLC, mpv — window classification only, not OS media play/pause state).
- **Richer Presence & Custom Status (`#33`):** Customize per-app `ActivityType` (`Playing`, `Listening`, `Watching`, `Competing`), optional `small_image` / `small_text`, up to 2 validated `https://` buttons, or set a one-click **Custom status** override from the Activity tab.
- **Opt-in Rotating File Logging (`#17`):** Enable `log_to_file` in Settings to write size-rotated logs (`logs/zenrpc.log`, max `1 MB` × `2` backups) with a quick **Open logs folder** link.
- **170 built-in desktop rules, 24 web title rules & 89 art assets:** Ships with 89 embedded 512×512 RGBA PNG assets in [`assets/art_assets/`](assets/art_assets/), deduplicated cleanly by host OS in the Mappings table, plus local `icons/` overrides via **Import PNG**. Runtime Windows CJK and Unicode symbol fallback fonts are loaded from `%WINDIR%\Fonts\` in GUI mode with zero binary bloat.
- **Resilient & safe by default:** Translates Discord socket errors into clear status messages, reconnects automatically when Discord opens, preserves corrupt `config.json` files without overwriting them, and rolls back Windows Registry autostart changes if saving `config.json` fails.

### Privacy Notice

ZenRPC enables `show_window_title` by default so video titles, file names, and repositories appear out of the box. Built-in browser title rules automatically hide titles for **Gmail**, **ChatGPT**, **Claude**, **Google Docs / Sheets / Slides**, **Discord**, **Messenger**, **Facebook**, and **Notion** using best-effort substring matching — unsupported websites, localized titles, or unmatched tabs may still expose window titles.

For stronger privacy:
- Disable **Show active window title** in **Settings**.
- Add per-app `hide_title` overrides or `exclude_processes` entries in **Mappings** / **Settings**.
- Enable **Private mode** before opening sensitive content.

---

## Quick Start (Windows)

### 1. Create a Discord Application ID

1. Open the [Discord Developer Portal](https://discord.com/developers/applications) and create a **New Application**.
2. Name the application (this appears as the top heading on your Discord activity card, e.g., *Workstation* or *Desktop Activity*).
3. Copy the 17–20 digit **Application ID** from **General Information**.

### 2. Upload Art Assets (for App Icons on Discord)

Discord only renders Rich Presence images uploaded under your own Application ID:

1. In the Developer Portal, open **Rich Presence → Art Assets → Add Image(s)**.
2. Upload the 512×512 PNG files from [`assets/art_assets/`](assets/art_assets/) (or download `zenrpc-art-assets.zip` from [GitHub Releases](https://github.com/ViolaPeracia/ZenRPC/releases/latest), or click **Export art assets** in **Settings** to extract all 89 PNGs into `<config_dir>/discord_art_assets/`), keeping each base filename as its Asset Name (for example, `vscode.png` → `vscode`, `chrome.png` → `chrome`).
3. Click **Save Changes** (Discord CDN propagation typically takes 2–10 minutes).

### 3. Run ZenRPC

- **Prebuilt release:** Download `zenrpc.exe` from [GitHub Releases](https://github.com/ViolaPeracia/ZenRPC/releases/latest) and double-click it. On first launch, follow the 3-step setup card to open **Settings**, paste your Application ID, and click **Save changes**.
- **Build from source:**
  ```powershell
  cargo build --release
  .\target\release\zenrpc.exe
  ```

### CLI Flags

```powershell
# Desktop dashboard + system tray (default)
zenrpc.exe

# Start hidden in the system tray (used by Start with Windows)
zenrpc.exe --minimized

# System tray only (minimal RAM, no GUI window)
zenrpc.exe --tray

# Headless background mode (no GUI or tray)
zenrpc.exe --headless

# Use a specific configuration file (relative paths are canonicalized for autostart)
zenrpc.exe --config C:\path\to\config.json
```

All four modes share a per-config single-instance lock: relaunching against the same `config.json` brings an existing GUI window to the front or exits cleanly if a tray/headless instance already owns that config.

### Measured Windows Footprint (`v1.1.0`)

Single stripped release executable (`zenrpc.exe`, including the embedded Windows `.ico` icon, all 89 art assets, and bundled Vietnamese fonts): **~11.4 MB** (`11,959,808` bytes; CJK/symbol fallback fonts are loaded from `%WINDIR%\Fonts\` at runtime with zero binary bloat).

| Launch Mode | Working Set | Private Bytes | Notes |
| :--- | :---: | :---: | :--- |
| `--headless` | ~9.3 MB | ~2.2 MB | Background daemon only, no tray or GPU context |
| `--tray` | ~10.3 MB | ~2.3 MB | Lightweight system tray mode without GUI/OpenGL |
| `--minimized` | ~92–97 MB | ~141 MB | GUI + tray initialized hidden (Windows trims idle WS over time) |
| `--gui` | ~104–113 MB | ~155 MB | Active native `egui`/`eframe` dashboard + system tray |

---

## Configuration & Custom Apps

ZenRPC resolves `config.json` in this order:
1. `--config <path>` if provided.
2. `config.json` next to `zenrpc.exe` if present (portable mode).
3. `%APPDATA%\ZenRPC\config.json` (default installed mode).

Example minimal `config.json`:

```json
{
  "client_id": "123456789012345678",
  "update_interval": 15,
  "reconnect_delay": 30,
  "show_window_title": true,
  "clear_on_idle": true,
  "minimize_to_tray": true,
  "start_on_login": false,
  "custom_mappings": {
    "my_tool.exe": {
      "name": "My Tool",
      "icon": "my_tool",
      "detail": "Building"
    }
  }
}
```

- Built-in rules (`data/default_mappings.json`) stay embedded in `zenrpc.exe`; `config.json` only stores your settings and custom overrides.
- Matching is case-insensitive and `.exe`-agnostic, with your custom mappings taking priority over built-in defaults.
- **Custom preview icons:** Click **Import PNG** in the Mapping modal (or place `<icon_key>.png` inside the `icons/` folder next to `config.json`). **Import PNG** updates the local ZenRPC preview only (validated for PNG signature, `<= 4 MB`, and `<= 4096×4096` header dimensions); upload the same key to Discord Developer Portal for Discord to display it.
- Timing bounds are clamped safely in `src/config.rs`: `update_interval` in `15..=86400` seconds, `reconnect_delay` in `5..=86400` seconds, and non-zero `idle_timeout_secs` in `60..=86400` seconds (`0` disables AFK clearing).

---

## Documentation & Contributing

- **[AGENTS.md](AGENTS.md):** Engineering constraints, module map, UI guardrails, and verification gates.
- **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md):** Actor concurrency model, precedence rules, rotating logger, config/Registry safety, and 3-tier icon pipeline.
- **[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md):** Local Rust toolchain setup, offline test suite, logo/icon resources, and adding built-in apps.
- **[docs/ROADMAP.md](docs/ROADMAP.md):** Completed `v1.0.0-rust` / `v1.1.0` milestones and upcoming roadmap (`v1.2`, `R5` Linux port).

---

## License

Licensed under the [GNU General Public License v3.0](LICENSE) (`GPL-3.0-only`).
