# Developer guide (`v1.1.0`)

## 1. Prerequisites

- Rust stable toolchain (`rustup`; `rust-toolchain.toml` pins `stable` with `rustfmt` and `clippy`).
- Windows 10 / 11 x64 with MSVC build tools and Windows SDK (for native Win32 builds and `.ico` resource compilation via `build.rs`).

Verify your toolchain:

```powershell
rustc --version
cargo --version
cargo clippy --version
```

## 2. Daily commands

```powershell
# Format check
cargo fmt --all -- --check

# Strict lint gate (matches CI)
cargo clippy --all-targets -- -D warnings

# Run all offline tests (no Discord or display required)
cargo test --all-targets

# Run debug build
cargo run

# Build optimized standalone release binary (target/release/zenrpc.exe)
cargo build --release
```

## 3. Branching and release workflow

- `main`: Active Rust stable baseline (`v1.0.0-rust`, merged from `v1-rust` via PR `#32`). Branch new features and fixes from `main`. CI runs on `windows-latest` for `main` and `v*` branches.
- `legacy/python` (and tag `v0.2.1-python`): Archived read-only backup of the Python implementation.
- `v1-rust`: Historical Rust migration branch (`R0` to `R4`), merged into `main` and tagged `v1.0.0-rust`.

## 4. App logo and embedded Windows icon (`assets/logo/`)

- `assets/logo/zenrpc-icon.svg`: Vector source of the ZenRPC brand mark.
- `assets/logo/zenrpc-icon.png`: 512x512 RGBA raster embedded via `include_bytes!` for the window/taskbar icon (`src/gui/theme.rs`) and First Run card (`src/gui/icons.rs`).
- `assets/logo/zenrpc.ico`: Multi-size Windows icon (`16` to `256px`) embedded into `zenrpc.exe` by `build.rs` (`winresource`).

Whenever updating `assets/logo/zenrpc-icon.svg`, regenerate `zenrpc-icon.png` and `zenrpc.ico` and run `cargo test --all-targets` + `cargo build --release`.

## 5. Adding a built-in application mapping

1. Edit `data/default_mappings.json` (170 desktop process rules) or `data/default_title_rules.json` (24 privacy-safe browser title rules), both embedded at compile time:
   ```json
   "my_app.exe": {
     "name": "My App",
     "icon": "myapp",
     "detail": "Working"
   }
   ```
2. Place a 512x512 RGBA PNG at `assets/art_assets/myapp.png` (currently 89 PNGs) and document its source/license in `assets/art_assets/SOURCES.md`. Release builds also bundle `assets/art_assets/*.png` and `SOURCES.md` into `zenrpc-art-assets.zip`, and Settings provides **Export art assets** for 1-click extraction.
3. Update the rule/icon count assertions in `src/lib.rs`, `tests/mappings_tests.rs`, and `tests/gui_tests.rs`, then verify:
   ```powershell
   cargo test --all-targets
   ```

## 6. Testing and review standards

- Write offline unit/integration tests for core logic (`src/config.rs`, `src/mappings.rs`, `src/engine.rs`, `src/platform.rs`, `src/gui/*`) using `MockRpc` and `MockDetector`.
- Keep `unsafe` blocks inside Win32 FFI helpers (`src/detector/windows.rs`, `src/platform.rs`) with explicit `// SAFETY:` comments and RAII handle cleanup.
- Follow the UI anti-slop rules in [AGENTS.md](../AGENTS.md) when modifying `src/gui/*`.
- Never commit `config.json`, personal Discord Client IDs, or local `icons/` test files.
