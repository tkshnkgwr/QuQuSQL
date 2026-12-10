# QuQuSQL: Developer Guide (DEVELOPMENT)

This document describes local development environment setup, build and run commands for the multi-crate workspace, the hybrid optimization build profile, and development rules for `QuQuSQL`.

---

## 1. Development Environment Setup

### Prerequisites
- **OS**: Windows 10 / 11 (x86_64)
- **Rust Toolchain**: Rust 1.85 or later (latest stable recommended)
- **Git**: Version control
- **Oracle Instant Client**: **Not required** (uses the pure Rust driver `oracle-rs`, with no external DLL dependencies)

```powershell
# Verify toolchain
rustc --version
cargo --version
```

### Clone the Repository
```powershell
git clone https://github.com/tkshnkgwr/QuQuSQL.git
cd QuQuSQL
```

---

## 2. Command Quick Reference

| Purpose                                  | Command                                  | Characteristics & Speed                                                                                        |
| :--------------------------------------- | :--------------------------------------- | :------------------------------------------------------------------------------------------------------------- |
| **Daily development & debug launch**     | `cargo run -p ququ-app`                  | Fast incremental builds for workspace crates; external GUI dependencies run fully optimized to maintain 60 FPS |
| **Verify with release optimizations**    | `cargo run -p ququ-app --release`        | Validates production-equivalent startup speed and memory usage with LTO and maximum optimizations              |
| **Build standalone release EXE**         | `cargo build -p ququ-app --release`      | Outputs `target/release/QuQuSQL.exe` (single binary)                                                           |
| **Type & lint checks across all crates** | `cargo clippy --workspace --all-targets` | Detects unused code, inefficient allocations, and warnings                                                     |
| **Format codebase**                      | `cargo fmt --all`                        | Enforces consistent code style across the entire project                                                       |

---

## 3. Hybrid Optimization Build Profile

In `egui` / `eframe` development, a standard Debug build makes rendering and virtual scrolling extremely slow. To balance fast build times during development with smooth GUI responsiveness, the root `Cargo.toml` adopts a hybrid optimization profile.

```toml
# 1. Keep external dependencies (egui, epaint, wgpu/glow, oracle-rs, etc.) fully optimized even in dev builds
[profile.dev.package."*"]
opt-level = 3

# 2. Use lightweight optimization for workspace crates to keep incremental builds fast
[profile.dev]
opt-level = 1

# 3. Maximum optimization for distributable release builds (speed-oriented and smaller binary size)
[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
strip = true
```

---

## 4. Crate Boundaries & Coding Conventions

1. **Strict Separation Between UI and DB Communication**:
   - Direct dependencies from `ququ-ui` to `ququ-db` are prohibited. All DB operations must be delegated to the asynchronous worker via commands.
2. **No Heap Allocations Inside Render Loops**:
   - Avoid unnecessary new `String` / `Vec` allocations inside per-frame rendering code of `ququ-ui`'s virtual grid or editor.
3. **Asynchronous & Cancellation Safety**:
   - Long-running queries and metadata fetches must always be cancellable and must never block the UI thread.
4. **Documentation Synchronization**:
   - When adding features or changing specifications, update the relevant specifications under `Docs/en/` (and Japanese `Docs/ja/`) alongside `Docs/en/CHANGELOG.md` accordingly.
