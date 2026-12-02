# ZenRPC — `v1.1` Polish, Windows Shell Filtering, CJK Fonts & Expanded Catalog Design

- **Date:** 2026-12-02
- **Target Branch / Version:** `v1.1` (`v1.1.0` pre-release polish after live Windows testing)
- **Builds On:** [2026-11-30-v1-1-milestone-design.md](2026-11-30-v1-1-milestone-design.md)
- **Status:** Approved — Ready for Implementation Plan

---

## 1. Intent & Why

Live Windows testing of `v1.1.0` with Discord Desktop surfaced six concrete end-user friction points:
1. **Windows Shell / `explorer.exe` noise:** Closing a window, clicking the taskbar/desktop, or pressing Alt+Tab (`Task Switching`) focuses `explorer.exe` shell windows, causing Discord to show *"File Explorer — Viewing files / Task Switching"* and preventing `clear_on_idle` from firing naturally when no user app is focused.
2. **Missing CJK & Unicode symbol glyphs on the GUI:** `BeVietnamPro` covers Latin and Vietnamese only, so YouTube titles with Japanese/Chinese (`思い出の森`), Korean (`방구석`), or rare symbols render as missing-glyph boxes in the native `egui` dashboard.
3. **Developer-centric Custom Status placeholders:** Hints like *"Deep work on ZenRPC"* and *"Shipping v1.1"* feel internal rather than general-purpose.
4. **Empty Title Rules out of the box:** Users must manually add common web apps (YouTube, GitHub, Figma, Notion, etc.) before Title Rules become useful.
5. **Small built-in icon & app catalog + Portal upload friction:** Only 59 PNGs exist in `assets/art_assets/` (missing major web & desktop apps), and users who only download `zenrpc.exe` from GitHub Releases had no convenient way to grab the PNG pack to upload to Discord Developer Portal.
6. **Sparse `zenrpc.log`:** Only startup and Discord connect/error events are logged at `INFO`, making it hard to confirm whether Idle/AFK, Private Mode, Custom Status, Lock, or Reload actually fired.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- Filter out Windows desktop/shell chrome (`explorer.exe` and Windows shell host windows) so `clear_on_idle` and `idle_timeout_secs` work reliably without `Task Switching` interference.
- Load existing Windows system CJK & Unicode symbol fonts at runtime as `egui` fallbacks (`0` bytes added to `zenrpc.exe`; `--tray`/`--headless` RAM untouched).
- Replace internal dev hints in the Custom Status modal with general everyday examples.
- Embed a curated `data/default_title_rules.json` catalog (~22 browser web-app rules) active by default with a single `use_builtin_title_rules: bool` toggle (`#[serde(default = "default_true")]`) and user rules always taking priority.
- Expand `assets/art_assets/` by ~30 normalized 512×512 RGBA PNGs (total ~89 assets, well under Discord's 300-asset cap) with full provenance appended to `assets/art_assets/SOURCES.md` and matching rules in `data/default_mappings.json` & `data/default_title_rules.json`.
- Make uploading assets to Discord Developer Portal effortless via both a `zenrpc-art-assets.zip` release artifact (`.github/workflows/release.yml`) and a 1-click **"Export art assets"** action in Settings (extracting embedded PNGs to `<config_dir>/discord_art_assets/` and opening the folder).
- Emit concise privacy-safe `INFO` logs for major state transitions (Idle enter/exit, Private Mode, Custom Status, Lock, Reload config — never logging raw window titles).
- Keep CI strictly Windows-only (`windows-latest`) and update `.github/workflows/ci.yml` branch triggers from deleted `v1-rust` to `v*`.

### Non-Goals
- Linux / macOS CI jobs or bundled Noto CJK fonts (deferred to Milestone `R5 — Linux Port`, where Linux font discovery/bundling will be handled).
- Regex matching in Title Rules (keep fast, ReDoS-free case-insensitive substring matching).
- Changing `LICENSE` or modifying existing attribution rows in `assets/art_assets/SOURCES.md` (append only).

### Anti-Goals
- Dumping built-in `default_title_rules.json` into `config.json`.
- Logging sensitive window titles or `client_id` values in `zenrpc.log`.
- Bloating `zenrpc.exe` with embedded 20 MB CJK font files on Windows.

---

## 3. Approaches Considered

| Area | Selected Approach | Alternative Rejected | Why Selected |
| :--- | :--- | :--- | :--- |
| **Built-in Title Rules** | **1A:** Embedded `data/default_title_rules.json` + `use_builtin_title_rules: bool` toggle (default `true`); user `title_rules` checked first. | **1B:** Seed rules into `config.json` on first run. | Preserves `AGENTS.md` rule (never dump defaults into `config.json`) and gives existing users new rules automatically on upgrade. |
| **CJK & Symbol Fonts** | **2A:** Runtime fallback loading from `%WINDIR%\Fonts\` (`msyh.ttc`/`YuGothR.ttc`, `malgun.ttf`, `seguisym.ttf`, `seguiemj.ttf`) with graceful skip if missing. | **2B:** Embed Noto CJK in binary (deferred for Linux in `R5`). | Adds 0 bytes to `zenrpc.exe` and 0 RAM to `--tray`/`--headless`. |
| **Icon Pack & Portal Delivery** | **3A:** Add ~30 curated 512×512 PNGs (~18 web apps + ~12 desktop apps) + package `zenrpc-art-assets.zip` in `release.yml` + 1-click `Export art assets` in Settings. | **3B:** Web-only 15 icons, manual GitHub download. | Covers both new built-in Title Rules and popular Windows apps while making Discord Developer Portal upload 1-click. |
| **Windows Shell / File Explorer** | Ignore `explorer.exe` + Windows shell chrome classes/processes in `src/detector/windows.rs`, remove `explorer.exe` from `default_mappings.json` (keep `explorer.png` for Linux `nautilus` & custom users). | Keep `CabinetWClass` (`explorer.exe` folders). | User explicitly requested removing File Explorer so Windows shell activity (`Task Switching`, desktop, folders) never pollutes Discord or masks AFK. |

---

## 4. Technical Design

### 4.1 Windows Shell & `explorer.exe` Filtering (`src/detector/windows.rs`, `data/default_mappings.json`)
1. Add pure testable helper `pub fn is_ignored_windows_shell(process_name: &str, class_name: &str) -> bool` (in `src/detector/mod.rs` or `src/detector/windows.rs`, exported for offline tests in `tests/detector_tests.rs`):
   - Returns `true` when normalized process name (case-insensitive) is any of:
     `explorer.exe`, `shellexperiencehost.exe`, `startmenuexperiencehost.exe`, `searchhost.exe`, `searchapp.exe`, `lockapp.exe`, `textinputhost.exe`.
   - Returns `true` when window class name matches Windows shell overlays:
     `Progman`, `WorkerW`, `Shell_TrayWnd`, `Shell_SecondaryTrayWnd`, `NotifyIconOverflowWindow`, `TopLevelWindowForOverflowXamlIsland`, `MultitaskingViewFrame`, `XamlExplorerHostIslandWindow`, `ForegroundStaging`, `TaskListThumbnailWnd`.
2. In `window_from_hwnd(hwnd)`: read `GetClassNameW(hwnd, ...)` alongside PID/process name; if `is_ignored_windows_shell(&process_name, &class_name)` is true, return `None`.
   - Because `window_from_hwnd` returns `None`, `PresenceEngine` cleanly applies `clear_on_idle` when switching to Desktop / Taskbar / Alt+Tab / File Explorer, and never lets `explorer.exe` overwrite or stick on the Activity card.
3. Remove `"explorer.exe"` from `data/default_mappings.json` (keep `"nautilus"` pointing to `"explorer"` and keep `assets/art_assets/explorer.png` + its row in `SOURCES.md` intact).

### 4.2 Windows CJK & Unicode Symbol Fallback Fonts (`src/gui/theme.rs`)
1. In `install_fonts(ctx: &Context)` (under `#[cfg(windows)]` helper `load_windows_fallback_fonts(fonts: &mut FontDefinitions)`):
   - Resolve `%WINDIR%\Fonts` (fallback `C:\Windows\Fonts`).
   - Load first available file from each fallback group (max 1 per group to bound RAM) via `std::fs::read`, verifying non-empty bytes and registering with `FontData::from_owned(bytes)` (using `.index = 0` for `.ttc` collections; verify via offline `egui` font-loading test in `tests/gui_tests.rs`):
     1. **Chinese + Japanese (Kanji/Kana):** `YuGothR.ttc` or `msyh.ttc` (or `simsun.ttc` fallback)
     2. **Korean (Hangul):** `malgun.ttf`
     3. **Symbols & Rare Unicode:** `seguisym.ttf`
     4. **Monochrome/Emoji Symbols:** `seguiemj.ttf` (optional, appended last after `egui`'s built-in emoji fallback)
   - Append loaded fallback font keys to both `FontFamily::Proportional` and `FontFamily::Name(FONT_SEMIBOLD)` *after* `be_vietnam_pro_*` so Latin & Vietnamese always render in Be Vietnam Pro while CJK & symbols fall back seamlessly.
   - Zero `.unwrap()`; missing/unreadable system fonts are skipped silently.

### 4.3 General Custom Status Placeholders (`src/gui/dashboard.rs`)
Update the Custom Status modal `hint_text` strings to universal end-user examples:
- Status title: `"e.g. Focus Session"` (keep)
- Icon key: `"e.g. spotify"` (general popular app instead of `"e.g. vscode"`)
- Activity detail: `"e.g. Studying or working"` (replaces `"e.g. Deep work on ZenRPC"`)
- Secondary line: `"e.g. Taking a short break"` (replaces `"e.g. Shipping v1.1"`)
- Button 1 label/URL hints (if dev-specific): ensure general neutral hints like `"e.g. Website"` / `"https://example.com"`.

### 4.4 Built-In Default Title Rules (`data/default_title_rules.json`, `src/config.rs`, `src/mappings.rs`, `src/gui/mappings.rs`)
1. Create `data/default_title_rules.json` embedded via `pub const DEFAULT_TITLE_RULES_JSON: &str = include_str!("../data/default_title_rules.json");` in `src/lib.rs`.
2. Schema: JSON array of `TitleRule` entries scoped to browser processes (Wait: since `TitleRule.process` currently matches a single normalized process or `"*"`, check how built-in rules should match across browsers:
   - Using `"process": "*"` for uniquely titled browser web apps like `"- YouTube"`, `"— GitHub"`, `"- Twitch"`, `"- Netflix"`, `"- Reddit"`, `"ChatGPT"`, `"Claude"`, `"SoundCloud"`, `"Bilibili"`, `"- Google Docs"`, `"- Google Sheets"`, `"- Google Slides"`, `"- Gmail"`, `"- Canva"`, `"- Stack Overflow"`, `"LeetCode"`, `"MyAnimeList"`, `"- Figma"`, `"Notion"`, `"- X"`, `"Facebook"`, `"Messenger"` — **OR** supporting comma-separated process filters in `TitleRule.process` like `"browser"` alias / `"chrome,firefox,edge,brave,opera,vivaldi,arc,zen,chromium,tor"`!
   - **Design decision (cleaner & zero false positives):** Support a special `"browser"` group alias in `TitleRule.process` (matching known desktop browsers: `chrome`, `firefox`, `msedge`/`edge`, `brave`, `opera`, `vivaldi`, `arc`, `zen`, `chromium`, `tor`, `epiphany`) in addition to exact process names and `"*"`! That way `"ChatGPT"` or `"YouTube"` or `"GitHub"` in a browser tab NEVER hijacks a VS Code window editing `youtube_test.rs` or `github_client.rs`, while working automatically on Firefox, Chrome, Edge, Brave, Zen, Arc, Opera, Vivaldi without duplicating every rule 8×!
   - Let's also allow `"*"` for any process as before.
   - **Privacy-safe defaults (User Choice A):** Privacy-sensitive built-in web rules (`Gmail`, `Messenger`, `Facebook`, `ChatGPT`, `Claude`, `Google Docs`, `Google Sheets`, `Google Slides`, `Notion`, `Discord Web`) MUST ship with `"hide_title": true` so email subjects, DM names, document names, and AI prompts are never broadcast to Discord by default. Public/media/dev web rules (`YouTube`, `Twitch`, `Netflix`, `GitHub`, `Spotify Web`, `SoundCloud`, `Bilibili`, `Stack Overflow`, `LeetCode`, `Reddit`, `MyAnimeList`, `Figma`, `Canva`, `X`) default to `"hide_title": false`.
3. Add `#[serde(default = "default_true")] pub use_builtin_title_rules: bool` to `AppConfig`.
4. Update `MappingCatalog`:
   - `MappingCatalog::from_config(config: &AppConfig)` (or `with_title_rules_and_builtins(user_mappings, user_title_rules, use_builtin_title_rules)` keeping existing `new` and `with_title_rules` compatible):
   - Precedence inside `resolve_with_title`:
     1. User `config.title_rules` (returned rule index `Some(i)` — explicit user `hide_title` controls title visibility).
     2. Built-in `default_title_rules` when `use_builtin_title_rules == true` (returned rule index `Some(user_len + j)` so switching between built-in rules resets session timers identically to custom rules). **Browser privacy inheritance:** if the user has a `custom_mappings` entry for the underlying browser process with `hide_title: true`, the matched built-in rule MUST inherit `hide_title = true` so enabling built-in web rules never bypasses a user's browser-level title hiding.
     3. User `custom_mappings` → Built-in `default_mappings` → prefix fallbacks → clean process name.
5. Update `Title rules` modal (`src/gui/mappings.rs`):
   - Show a compact toggle `"Enable built-in web rules"` at the top (saving `use_builtin_title_rules` cleanly via `save_config_safely`).
   - Show **Custom rules** (Add/Edit/Remove as today) and a compact read-only **Built-in rules** summary/collapsible list so users see exactly what works out of the box (and can add a custom rule to override any built-in rule).
   - Update toolbar button label to reflect active rule count cleanly (e.g. `Title rules (N)` showing user rules or total active rules — keep `Title rules (N)` showing user custom count or total; let's specify total active count or `Title rules` when built-ins are on, e.g., `Title rules (22)` when 22 active rules are enabled, or `Title rules (0 + 22)` — simplest & clearest: `Title rules (N)` where `N` is total active rules, matching what the user sees inside the modal!).

### 4.5 Expanded Icon Asset Pack, App Mappings & Portal Export (`assets/art_assets/`, `data/default_mappings.json`, `src/gui/icons.rs`, `src/gui/settings.rs`, `.github/workflows/release.yml`)
1. Add ~30 curated 512×512 RGBA PNG icons sourced from permissive open repositories (`walkxcode/dashboard-icons`, `pheralb/svgl`, Wikimedia Commons / Simple Icons), normalized to `512×512` RGBA PNG and appended to `assets/art_assets/SOURCES.md` (preserving all 59 existing entries untouched):
   - **Web apps (~18):** `youtube`, `github`, `twitch`, `netflix`, `reddit`, `chatgpt`, `claude`, `soundcloud`, `bilibili`, `googledocs`, `gmail`, `canva`, `stackoverflow`, `leetcode`, `facebook`, `messenger`, `x`, `mal`.
   - **Desktop apps (~12):** `calculator`, `postman`, `docker`, `davinci`, `premiere`, `aftereffects`, `capcut`, `epicgames`, `riot`, `whatsapp`, `zoom`, `antigravity`.
2. Register every new key in `define_embedded_icons!` (`src/gui/icons.rs`) and add corresponding process rules to `data/default_mappings.json` (for the 12 desktop apps + common UWP/Windows executables like `CalculatorApp.exe`, `WindowsTerminal.exe`, `Postman.exe`, `Docker Desktop.exe`, `Resolve.exe`, `Adobe Premiere Pro.exe`, `AfterFX.exe`, `CapCut.exe`, `EpicGamesLauncher.exe`, `RiotClientUx.exe`, `WhatsApp.exe`, `Zoom.exe`, `Antigravity.exe`) and `data/default_title_rules.json` (for the web apps, setting `ActivityType::Watching` for YouTube/Twitch/Netflix/Bilibili and `ActivityType::Listening` for SoundCloud/Spotify Web!).
3. **Portal upload convenience (2 complementary paths):**
   - **Release artifact (`.github/workflows/release.yml`):** Package `dist/zenrpc-art-assets.zip` containing `assets/art_assets/*.png` and `assets/art_assets/SOURCES.md`, add its hash to `SHA256SUMS.txt`, and publish it alongside `zenrpc-windows-x64.exe` and `zenrpc-windows-x64.zip`.
   - **In-app 1-click export (`src/gui/icons.rs` + `src/gui/settings.rs`):** Add `pub fn export_embedded_art_assets(dest_dir: &Path) -> Result<usize, String>` writing all `EMBEDDED_ICON_KEYS` PNGs into `<config_dir>/discord_art_assets/` atomically (skipping unchanged files), wired to a quiet link/button `"Export art assets"` in Settings (or next to `"Open icons folder"`) that exports and opens the folder so users who only downloaded `zenrpc.exe` can drag-and-drop all PNGs straight into Discord Developer Portal.
4. Update `.github/workflows/ci.yml`: keep strictly `windows-latest` only; change branch triggers from `v1-rust` to `v*` (keeping `main`).

### 4.6 Richer Privacy-Safe `INFO` Logging (`src/engine.rs`)
Emit concise `tracing::info!` lines (never including `window_title` or `client_id`) on key state transitions:
- Entering idle / AFK timeout: `"entered idle state after {idle_timeout_secs}s of inactivity; cleared Discord presence"` (logged once per idle entry via a boolean guard `logged_idle_timeout`, cleared when activity resumes with `"resumed activity from idle state"`).
- Private Mode toggled on/off (`"Private Mode enabled"` / `"Private Mode disabled"`).
- Custom Status applied/cleared (`"Custom status enabled"` / `"Custom status cleared"`).
- Lock engaged/released (`"Locked presence onto app"` with `process = ...`, `"Unlocked presence"`).
- Config reloaded (`"Reloaded configuration from disk"`).

---

## 5. Testing Strategy (100% Offline)

- **`tests/detector_tests.rs`:** Verify `is_ignored_windows_shell` ignores `explorer.exe`, `Task Switching` (`XamlExplorerHostIslandWindow` / `MultitaskingViewFrame`), Desktop (`Progman`/`WorkerW`), Taskbar (`Shell_TrayWnd`), `StartMenuExperienceHost.exe`, `SearchHost.exe`, `LockApp.exe`, while allowing real apps (`Code.exe`, `firefox.exe`, `CalculatorApp.exe`).
- **`tests/mappings_tests.rs`:** Verify `data/default_title_rules.json` parses cleanly, `"browser"` alias matches browsers (`firefox.exe`, `chrome.exe`, `msedge.exe`, `zen.exe`) and does **not** match `Code.exe` (preventing false positives on code filenames containing `youtube`/`github`), user rules override built-in rules, `use_builtin_title_rules = false` disables built-in rules, and every built-in rule's `"icon"` exists in `EMBEDDED_ICON_KEYS`!
- **`tests/gui_tests.rs`:** Verify `theme::install_fonts` succeeds offline with Windows fallback fonts loaded cleanly, `export_embedded_art_assets` writes all `EMBEDDED_ICON_KEYS` valid PNGs into a temp dir, and `SettingsForm` / `Title rules` modal toggle behaves cleanly.
- **`tests/engine_tests.rs`:** Verify built-in title rules reset timers across web apps (e.g., Firefox YouTube → Firefox GitHub) and respect `use_builtin_title_rules: false`.
- **Full verification gate:** `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, `cargo build --release`.

---

## 6. Left to the Implementer

- Exact selection of open-source SVG/PNG mirror URLs for the ~30 new icons (must be valid 512×512 RGBA PNGs with accurate attribution appended to `assets/art_assets/SOURCES.md`).
- Exact layout spacing of the collapsible Built-in rules section inside the `Title rules` modal within the `700×480` minimum viewport.
