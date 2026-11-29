# Developer Guide — ZenRPC (`v1.0.0-rust`)

A concise reference for building, testing, and extending ZenRPC in Rust.

---

## 1. Prerequisites

- **Rust stable toolchain** (`rustup` — `rust-toolchain.toml` pins `stable` with `rustfmt` and `clippy`).
- **Windows 10 / 11 x64** with MSVC build tools (for native Win32 builds in `v1.0.0-rust`).

Verify your toolchain:

```powershell
rustc --version
cargo --version
cargo clippy --version
```

---

## 2. Daily Commands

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

---

## 3. Branching & Release Workflow

- `main`: Stable released baseline (currently Python `v0.2.1` until `R4` cutover).
- `legacy/python` (and tag `v0.2.1-python`): Archived read-only backup of the Python implementation.
- `v1-rust`: Active Rust migration branch (`R0`–`R4`). Merged into `main` and tagged `v1.0.0-rust` once all Windows acceptance checks pass.

---

## 4. Adding a Built-In Application Mapping

1. Edit `data/default_mappings.json` (single source of truth embedded at compile time):
   ```json
   "my_app.exe": {
     "name": "My App",
     "icon": "myapp",
     "detail": "Working"
   }
   ```
2. Place a 512×512 RGBA PNG at `assets/art_assets/myapp.png` and document its source/license in `assets/art_assets/SOURCES.md`.
3. Update the rule/icon count assertions in tests and verify:
   ```powershell
   cargo test --all-targets
   ```

---

## 5. Testing & Review Standards

- Write tests first for core logic (`src/config.rs`, `src/mappings.rs`, `src/engine.rs`) using offline `MockRpc` and `MockDetector` implementations.
- Keep `unsafe` blocks strictly inside Win32 FFI helpers (`src/detector/windows.rs`, `src/platform.rs`) with explicit `// SAFETY:` comments.
- Follow the UI anti-slop rules in [AGENTS.md](../AGENTS.md) when modifying `src/gui/*`.
- Never commit `config.json`, personal Discord Client IDs, or local `icons/` test files.
