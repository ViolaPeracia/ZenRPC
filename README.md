<p align="center">
  <img src="assets/readme/hero.svg" alt="ZenRPC — Native Rust Discord Rich Presence desktop utility" width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-stable-DEA584?logo=rust&logoColor=white" alt="Rust stable">
  <img src="https://img.shields.io/badge/Platform-Windows%20x64%20(Linux%20in%20R5)-5865F2" alt="Platform Windows x64">
  <img src="https://img.shields.io/badge/License-GPL%20v3-blue" alt="GPL-3.0-only">
</p>

> Current Release (`v1.1.0`): ZenRPC is a standalone native Rust binary for Windows x64 (Linux support follows in `R5`). The archived Python `v0.2.1` version remains preserved on branch `legacy/python` and tag `v0.2.1-python`.

## What ZenRPC does

ZenRPC runs in your Windows system tray, reads the focused window through Win32 APIs, and sends that status to Discord over local IPC.

- You can run `zenrpc.exe` directly with no Python runtime, virtual environments, Electron, or WebView.
- The native `egui`/`eframe` dashboard pairs with a dynamic tray icon (Blurple when active, Coral Red when locked) and four launch modes (`--gui`, `--minimized`, `--tray`, `--headless`).
- Privacy filtering (`#16`) lets you block processes (`exclude_processes`), hide titles per app (`hide_title`), or turn on **Private mode** from the Dashboard or Tray to mask activity with a custom status line and a new private timer (any locked app or custom status stays saved until you exit; normal apps restart their timer when you turn it off).
- Smart detection (`#37`) matches browser tabs and sub-apps via **Title rules** (including 24 built-in browser rules in `data/default_title_rules.json`), resolves Windows Store / UWP apps (`ApplicationFrameHost.exe`), keeps your active app visible during transient Windows shell chrome (`Alt+Tab`, taskbar, Start, `explorer.exe`) while clearing on Desktop/Lock (`clear_on_idle`), and clears after AFK inactivity (`idle_timeout_secs` via `GetLastInputInfo`) except while a `Watching` window (YouTube, Twitch, Netflix, Bilibili, VLC, mpv) is focused (based on window type, not whether playback is paused).
- Rich Presence (`#33`) supports per-app `ActivityType` (`Playing`, `Listening`, `Watching`, `Competing`), optional `small_image` / `small_text`, up to two `https://` buttons, and a one-click **Custom status** override from the Activity tab.
- Opt-in file logging (`#17`) writes size-rotated logs (`logs/zenrpc.log`, max `1 MB` x `2` backups) when `log_to_file` is enabled in **Settings**, with an **Open logs folder** shortcut.
- The binary embeds 170 desktop rules, 24 web title rules, and 89 512x512 RGBA PNG assets in [`assets/art_assets/`](assets/art_assets/). Host-OS duplicate entries collapse in the Mappings table, **Import PNG** lets you load local `icons/` overrides, and GUI mode loads CJK and Unicode symbol fallback fonts from `%WINDIR%\Fonts\` at runtime without bloating the executable.
- Discord socket errors translate into plain status messages, ZenRPC reconnects automatically when Discord opens, corrupt `config.json` files are left untouched, and Windows Registry autostart edits roll back if saving `config.json` fails.

### Privacy note

By default, ZenRPC shows the title of your active window on Discord (for example, a YouTube video title, file name, or GitHub repo).

Built-in browser rules hide tab titles for Gmail, ChatGPT, Claude, Google Docs/Sheets/Slides, Discord, Messenger, Facebook, and Notion. Since this only checks text in the browser's window title, other websites or unusual title formats can still show up.

If you don't want window titles shared:
- Turn off **Show active window title** in **Settings** to hide all titles.
- Hide titles for specific apps in **Mappings**, or add apps to the blacklist in **Settings**.
- Turn on **Private mode** before opening anything sensitive.

## Quick start (Windows)

### 1. Create a Discord Application ID

1. Open the [Discord Developer Portal](https://discord.com/developers/applications) and create a **New Application**.
2. Name the application (this appears as the top heading on your Discord activity card, such as *Workstation* or *Desktop Activity*).
3. Copy the 17 to 20 digit **Application ID** from **General Information**.

### 2. Upload art assets (for app icons on Discord)

Discord only renders Rich Presence images uploaded under your own Application ID:

1. In the Developer Portal, open **Rich Presence > Art Assets > Add Image(s)**.
2. Upload the 512x512 PNG files from [`assets/art_assets/`](assets/art_assets/), download `zenrpc-art-assets.zip` from [GitHub Releases](https://github.com/ViolaPeracia/ZenRPC/releases/latest), or click **Export art assets** in **Settings** to extract all 89 PNGs into `<config_dir>/discord_art_assets/`. Keep each base filename as its Asset Name (for example, `vscode.png` as `vscode`, `chrome.png` as `chrome`).
3. Click **Save Changes** (Discord CDN propagation typically takes 2 to 10 minutes).

### 3. Run ZenRPC

- Prebuilt release: download `zenrpc-windows-x64.exe` from [GitHub Releases](https://github.com/ViolaPeracia/ZenRPC/releases/latest) and run it directly, or download `zenrpc-windows-x64.zip` and extract `zenrpc.exe`. On first launch, follow the 3-step setup card to open **Settings**, paste your Application ID, and click **Save changes**.
- Build from source:
  ```powershell
  cargo build --release
  .\target\release\zenrpc.exe
  ```

### CLI flags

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

All four modes share a per-config single-instance lock: relaunching against the same `config.json` brings an existing GUI window to the front or exits if a tray or headless instance already owns that config.

### Measured Windows footprint (v1.1.0)

Single stripped release executable (`zenrpc.exe`, including the embedded Windows `.ico` icon, all 89 art assets, and bundled Vietnamese fonts): **~11.4 MB** (`11,959,808` bytes; CJK and symbol fallback fonts are loaded from `%WINDIR%\Fonts\` at runtime).

| Launch Mode | Working Set | Private Bytes | Notes |
| :--- | :---: | :---: | :--- |
| `--headless` | ~9.3 MB | ~2.2 MB | Background daemon only, no tray or GPU context |
| `--tray` | ~10.3 MB | ~2.3 MB | Lightweight system tray mode without GUI/OpenGL |
| `--minimized` | ~92 to 97 MB | ~141 MB | GUI + tray initialized hidden (Windows trims idle WS over time) |
| `--gui` | ~104 to 113 MB | ~155 MB | Active native `egui`/`eframe` dashboard + system tray |

## Configuration and custom apps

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
- To override a local preview icon, click **Import PNG** in the Mapping modal or place `<icon_key>.png` inside the `icons/` folder next to `config.json`. **Import PNG** updates the local ZenRPC preview only (checked for PNG signature, `<= 4 MB`, and `<= 4096x4096` header dimensions); upload the same key to Discord Developer Portal for Discord to display it.
- Timing bounds are clamped in `src/config.rs`: `update_interval` in `15..=86400` seconds, `reconnect_delay` in `5..=86400` seconds, and non-zero `idle_timeout_secs` in `60..=86400` seconds (`0` disables AFK clearing).

## Documentation and contributing

- [AGENTS.md](AGENTS.md): Engineering constraints, module map, UI guardrails, and verification gates.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): Actor concurrency model, precedence rules, rotating logger, config/Registry safety, and 3-tier icon pipeline.
- [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md): Local Rust toolchain setup, offline test suite, logo/icon resources, and adding built-in apps.
- [docs/ROADMAP.md](docs/ROADMAP.md): Completed `v1.0.0-rust` / `v1.1.0` milestones and upcoming roadmap (`v1.2`, `R5` Linux port).

## License

Licensed under the [GNU General Public License v3.0](LICENSE) (`GPL-3.0-only`).
