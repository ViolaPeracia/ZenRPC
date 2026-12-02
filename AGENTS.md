# AGENTS.md — ZenRPC Engineering & AI Agent Guide

This is the single canonical handbook for AI coding agents and contributors working on **ZenRPC** (`v1.0.0-rust`). Do not create duplicate agent instruction files (such as `CLAUDE.md`).

## 1. Project Scope & Non-Negotiable Constraints

ZenRPC is a standalone native Rust desktop utility that detects the active foreground window and broadcasts it to Discord Rich Presence.

- **Current target (`v1.0.0-rust`):** Windows x64 first (single self-contained `zenrpc.exe`). Linux support is structured behind platform traits for Milestone `R5`.
- **Active branch:** `main` (`v1.0.0-rust` shipped via PR `#32`; create feature branches off `main`. Python `v0.2.1` is archived on `legacy/python` and tag `v0.2.1-python`).
- **Hard boundaries:**
  - Single standalone binary — no Python runtime, no Electron/Tauri/WebView, no Qt, no databases, no cloud sync, no telemetry, no plugin system.
  - Zero runtime external binaries (no `xdotool`, no `psutil`).
  - All unit tests must run 100% offline without Discord running or a physical display.

## 2. Repository & Module Map

```text
ZenRPC/
├── Cargo.toml                  # Single crate, strict Clippy lints, stripped LTO release profile
├── build.rs                    # Embeds Windows icon resource (assets/logo/zenrpc.ico) into zenrpc.exe
├── rust-toolchain.toml         # Stable Rust + rustfmt + clippy
├── data/default_mappings.json     # Single source of truth for all 170 built-in process rules
├── data/default_title_rules.json  # 24 privacy-safe built-in browser title rules
├── assets/art_assets/             # 89x 512x512 RGBA PNGs for Discord Developer Portal & embedded preview
├── assets/fonts/               # Bundled Vietnamese-capable sans-serif font (added in R3.2)
├── assets/logo/                # ZenRPC brand mark (zenrpc-icon.svg, zenrpc-icon.png, zenrpc.ico)
├── assets/readme/              # GitHub README hero SVG (hero.svg)
├── docs/
│   ├── ARCHITECTURE.md         # Threading, channels, 3-tier icons, config & Win32 flows
│   ├── DEVELOPMENT.md          # Local build, test, verification, adding apps
│   ├── ROADMAP.md              # Rust milestones (R0–R5) + archived Python history
│   └── superpowers/            # Design specs & implementation plans
└── src/
    ├── main.rs                 # CLI (clap), logging (tracing), Windows subsystem, mode dispatch
    ├── lib.rs                  # Public module exports for tests/
    ├── config.rs               # Path resolution, serde validation, atomic saves (R1.1)
    ├── mappings.rs             # Embedded catalog + user-override-first matcher (R1.2)
    ├── rpc.rs                  # RpcClient trait + Discord IPC wrapper (R1.3)
    ├── engine.rs               # Actor PresenceEngine, EngineCommand, EngineSnapshot (R1.3)
    ├── detector/
    │   ├── mod.rs              # WindowDetector trait + ActiveWindow { pid, process_name, title } (R2.1)
    │   └── windows.rs          # Native Win32 detector + shell/explorer.exe filtering (R2.1, v1.1)
    ├── platform.rs             # Single-instance guard, Win32 focus, HKCU autostart, open path (R3.1)
    ├── tray.rs                 # System tray (Blurple/Red icon, channel menu) (R3.1)
    └── gui/                    # Native eframe/egui dashboard (R3.2)
        ├── mod.rs              # eframe App root, hide/restore, channel polling
        ├── theme.rs            # Custom matte dark Visuals, spacing/color tokens, runtime Win CJK fallbacks
        ├── icons.rs            # 3-tier preview icons + 1-click art asset export (discord_art_assets/)
        ├── dashboard.rs        # Live Discord Presence Card + calm action bar
        ├── mappings.rs         # Debounced search, filter, paginated table, Add/Edit modal
        └── settings.rs         # Hairline-separated settings sections + folder links
```

## 3. Architectural Invariants (Never Violate)

1. **Single-owner RPC actor:** Only `src/engine.rs` owns `Box<dyn RpcClient>` and `Box<dyn WindowDetector>`. GUI and tray code communicate strictly via `crossbeam-channel` (`EngineCommand`) and read immutable `EngineSnapshot` values. Never mutate GUI state from the tray thread or call Discord IPC from the GUI/tray thread.
2. **Lock-to-self guard:** When `ToggleLock` runs and `ActiveWindow.pid == std::process::id()`, lock onto the last tracked non-ZenRPC app rather than `zenrpc.exe`.
3. **Config safety:**
   - Never dump built-in defaults into a newly created `config.json` (`"custom_mappings": {}`).
   - Always save atomically (sibling temp file + rename).
   - Never overwrite a corrupt `config.json` with `{}`; return a typed error.
   - Accept numeric, string, or null `client_id` values without panicking; reconnect immediately when `client_id` changes.
   - Clamp `update_interval >= 15` and `reconnect_delay >= 5` in one place (`src/config.rs`).
4. **Error handling & FFI safety:**
   - Zero `.unwrap()` / `.expect()` on runtime inputs, file I/O, or IPC payloads.
   - Every `unsafe` block (Win32 FFI) must have a `// SAFETY:` comment explaining the invariant and closing handles via RAII (`Drop`).
5. **Path traversal safety:** Sanitize `icon_key` strictly to `[a-zA-Z0-9_-]` before resolving `<config_dir>/icons/<icon_key>.png`. Validate PNG magic bytes and file size before copying user-imported PNGs.

## 4. UI/UX Anti-AI-Slop Rules (`src/gui/*`)

When building or modifying the `egui` dashboard:
- **No emojis in UI chrome** (no icons/emojis pasted into headings, tabs, buttons, or toasts).
- **No marketing or filler copy** (no *"Seamlessly manage..."* subtitles). Only add helper text for real constraints (e.g., Discord's 15-second rate limit).
- **No neon gradients, glowing borders, fake glassmorphism, or decorative stat cards.**
- **No card-in-card nesting and no `ALL CAPS` shouting headers.** Use sentence case and at most 2 flat elevation levels (`#141518` canvas -> `#1E1F22` card, `1px` `#2D3036` borders).
- **No rainbow button rows:** Keep secondary controls quiet neutral (`#26282D`); reserve Discord Blurple (`#5865F2`) for at most one primary button per screen and the elapsed timer, and red (`#DA373C`) for Locked / destructive actions.
- **Typography:** Bundled Vietnamese-capable sans-serif font (Regular + SemiBold), tabular numerals on the elapsed timer, strict `4px/8px` spacing grid, uniform `32px` control heights.

## 5. Verification Gate (Required Before Any Claim or PR)

Run all three commands fresh and confirm exit code `0` with zero warnings:

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

For release or UI changes, also verify:

```powershell
cargo build --release
```

## 6. Recommended Skills by Work Area

Load the matching skill before starting work on each milestone/issue:

| Area / Milestone | Skills |
| :--- | :--- |
| Repo setup, CI, PR review, releases (`R0`, `R4`, `v1.2`) | `systems-polyglot-engineering [skill]`, `github-pr-ci-audit [skill]`, `verification-before-completion [skill]` |
| Docs & README (`R0.2`) | `doc-coauthoring [skill]`, `beautify-github-readme [skill]`, `deslop [skill]` |
| Core config, mappings, engine, privacy & RPC (`R1`, `v1.1`) | `test-driven-development [skill]`, `security-and-hardening [skill]`, `ponytail [skill]` |
| Win32 / Linux detectors, UWP, hotkeys & tray (`R2`, `R3.1`, `R5`, `v1.1`, `v1.2`) | `systems-polyglot-engineering [skill]`, `test-driven-development [skill]`, `security-and-hardening [skill]` |
| Native `egui` GUI & localization (`R3.2`, `v1.1`, `v1.2`) | `frontend-design [skill]`, `ui-ux-pro-max [skill]`, `security-and-hardening [skill]`, `ponytail [skill]` |
| Final review & branch cutover (`R4.1`, releases) | `code-review-and-quality [skill]`, `verification-before-completion [skill]`, `finishing-a-development-branch [skill]` |

## 7. Adding a Built-In Application Mapping

1. Add the process rule(s) to `data/default_mappings.json`.
2. Add a 512×512 RGBA PNG matching `"icon"` to `assets/art_assets/<key>.png` and record provenance in `assets/art_assets/SOURCES.md`.
3. Update the rule/icon counts in unit tests and run `cargo test`.

## 8. Do Not Touch Without Explicit Request

- `LICENSE` (GPL-3.0-only)
- `assets/art_assets/SOURCES.md` provenance attributions (only append when adding new icons)
- `legacy/python` branch and `v0.2.1-python` tag (archived historical baseline)
- Never commit personal `config.json` files or Discord Client IDs.
