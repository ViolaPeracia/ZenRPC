# ZenRPC

A lightweight native desktop utility written in Rust that detects your focused window and broadcasts it to your Discord profile via Rich Presence.

![Rust](https://img.shields.io/badge/Rust-stable-DEA584?logo=rust&logoColor=white)
![Platform](https://img.shields.io/badge/Platform-Windows%20x64%20(Linux%20in%20R5)-5865F2)
![License](https://img.shields.io/badge/License-GPL%20v3-blue)

> **Migration Status (`v1-rust`):** ZenRPC is currently migrating from Python `v0.2.1` to a standalone native Rust binary (`v1.0.0-rust`, Windows first). The archived Python version remains available on branch `legacy/python` and tag `v0.2.1-python`.

---

## Highlights

- **Single standalone binary:** Download `zenrpc.exe` and run — no Python, virtual environments, or runtime frameworks to install.
- **Native Rust GUI & System Tray:** Clean dark dashboard built with `egui`/`eframe` alongside a dynamic Blurple/Red system tray icon (`--gui`, `--minimized`, `--tray`, `--headless`).
- **Resilient Discord reconnect:** Starts cleanly even when Discord is closed and reconnects automatically whenever Discord launches or restarts.
- **Smart per-app timers & Lock mode:** Resets elapsed time when switching apps, keeps it continuous across tabs/files inside the same app, and locks cleanly onto your active work app without locking onto ZenRPC itself.
- **152 built-in app rules & extensible custom icons:** Includes 59 pre-normalized 512×512 PNG Discord art assets in `assets/art_assets/` plus a local `icons/` folder so you can add any custom app and preview icon without rebuilding.

---

## Getting Started (Windows)

### 1. Create a Discord Application ID

1. Open the [Discord Developer Portal](https://discord.com/developers/applications) and create a **New Application**.
2. The application name becomes the top line on your Discord activity card (for example, *Workstation* or *Desktop Activity*).
3. Copy the **Application ID** from *General Information* — this is your `client_id`.

### 2. Upload Art Assets (for App Icons on Discord)

Discord only renders Rich Presence icons uploaded to your own Application ID:

1. In the Developer Portal, open **Rich Presence → Art Assets → Add Image(s)**.
2. Upload the 512×512 PNG files from [`assets/art_assets/`](assets/art_assets/) keeping each file's base name as the Asset Name (for example, `vscode.png` → `vscode`, `chrome.png` → `chrome`).
3. Click **Save Changes** (Discord CDN propagation typically takes 2–10 minutes).

### 3. Run ZenRPC

- **Release binary (when `v1.0.0-rust` ships):** Download `zenrpc.exe` from GitHub Releases and double-click it.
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

# Use a specific configuration file
zenrpc.exe --config C:\path\to\config.json
```

### Measured Windows Footprint (`v1.0.0-rust`)

Single stripped release executable (`zenrpc.exe`, including all 59 embedded art assets and Vietnamese fonts): **10.36 MB** (`10,867,712` bytes).

| Launch Mode | Working Set | Private Bytes | Notes |
| :--- | :---: | :---: | :--- |
| `--headless` | ~9.3 MB | ~2.2 MB | Background daemon only, no tray or GPU context |
| `--tray` | ~10.3 MB | ~2.3 MB | Lightweight system tray mode without GUI/OpenGL |
| `--minimized` | ~91.6 MB | ~140.8 MB | GUI + tray initialized hidden (includes Windows OpenGL driver context) |
| `--gui` | ~113.2 MB | ~155.5 MB | Active native `egui`/`eframe` dashboard + system tray |

---

## Configuration & Custom Apps

ZenRPC resolves `config.json` in this order:
1. `--config <path>` if provided.
2. `config.json` next to `zenrpc.exe` if present (portable mode).
3. `%APPDATA%\ZenRPC\config.json` (default installed mode).

Example minimal `config.json`:

```json
{
  "client_id": "YOUR_CLIENT_ID_HERE",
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

- Built-in rules (`data/default_mappings.json`) stay embedded in the binary; `config.json` only stores your settings and custom overrides.
- Matching is case-insensitive and `.exe`-agnostic, with your custom rules taking priority over built-in defaults.
- **Custom app preview icons:** Drop `<icon_key>.png` into the `icons/` folder next to `config.json` (or click **Import PNG** in the Mapping Manager) to see your custom icon inside the ZenRPC dashboard preview as well as on Discord.
- `update_interval` is automatically clamped to at least `15` seconds to respect Discord's Rich Presence rate limit.

---

## Development & Documentation

- **[AGENTS.md](AGENTS.md):** Engineering rules, module boundaries, UI anti-slop guardrails, and verification gates for AI agents and contributors.
- **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md):** Actor concurrency model, channels, config safety, and 3-tier icon pipeline.
- **[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md):** Local Rust toolchain setup, offline tests, and adding built-in apps.
- **[docs/ROADMAP.md](docs/ROADMAP.md):** Rust migration milestones (`R0`–`R5`, including the follow-up Linux port).

---

## License

Licensed under the [GNU General Public License v3.0](LICENSE) (`GPL-3.0-only`).
