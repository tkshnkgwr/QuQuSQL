<div align="center">

# ⚡ QuQuSQL

**An Ultra-Fast, Low-Memory Native SQL Editor & Direct Table Editing Tool Built with Rust + `egui`**

[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](https://www.rust-lang.org)
[![Version](https://img.shields.io/badge/version-v0.1.7--beta-brightgreen.svg)](Cargo.toml)
[![Platform](https://img.shields.io/badge/Platform-Windows-blue.svg)](https://github.com/tkshnkgwr/QuQuSQL)

[English](./README.md) | [日本語](./README_JA.md)

</div>

---

## Background & Design Philosophy

**QuQuSQL (Quick Query SQL Tools)** is a Rust-based desktop SQL client engineered with one top priority: **stress-free daily usability** in database development, operations, and data maintenance workflows.

Instead of relying on heavy Electron / JVM tools or switching between separate apps with repeated logins and window juggling, QuQuSQL is built from the ground up to let you **execute SQL and edit table data directly—fast and safely—within a single session and a single transaction**.

* **Development Approach**:
  The Rust architecture and implementation are developed in active collaboration with AI (Gemini).
* **Current Status**:
  Currently in beta (`v0.1.7-beta`). All planned features across Phase 1 (MVP foundation, SQL execution, object browser, production safeguards), Phase 2 (direct table editing, `SAVEPOINT`-protected batch apply, range copy/aggregation, Zed-style tab bar), Phase 3 (advanced OSqlEdit features, code completion, SQL formatting, Explain Plan, bind variables, batch table specification export, execution history & SQL library), Phase 4 (in-DB grep, single-record form view, long-text/LOB editing dialog, updatable view / virtual column detection, external themes & keymap customization), and **Phase 5-0 (multi-DBMS common foundation: dialect abstraction, connection profile/form extensions, and error line extraction)** are implemented. Phase 5-1 and beyond (individual DBMS driver crates for PostgreSQL / MySQL / SQL Server) are planned for future releases.
* **Pure Rust & Safety First**:
  Uses Pure Rust Oracle connectivity (`oracle-rs`) requiring no Oracle Instant Client alongside bundled SQLite (`rusqlite 0.43`), with password-less profile storage, strict manual transactions, and built-in production environment guards.

---

## 📌 Overview

`QuQuSQL` is a lightweight, single-binary-distributable SQL development and data maintenance tool built with **Rust** and **`egui 0.38` (`eframe` / `glow`)**.

Its high-information-density **2×2 split-pane layout** lets you view the **SQL editor, result grid, object list, column details, and execution log** all on a single screen tailored for practical daily workflows.

---

## ✨ Key Features

- 🚀 **Ultra-Fast Startup, Low Memory & 0% Idle CPU (`egui 0.38` + `mimalloc`)**:
  - Native binary execution combined with `egui`'s reactive rendering repaints only on user interaction or asynchronous responses, targeting 0% CPU usage at idle.
  - Manages `ResultSet` as a flat 1D array with compact cell types (preserving high-precision `NUMBER` values via `CompactString`) and virtual scrolling for smooth performance even on massive datasets.
- 🔌 **Instant-Client-Free Pure Rust DB Connectivity & Multi-DBMS Foundation**:
  - **Oracle Database**: Connects via the Pure Rust `oracle-rs` driver with zero external DLL dependencies. Supports lightweight `tnsnames.ora` parsing, safe row identification via `ROWID`, and metadata retrieval.
  - **SQLite**: Bundles `rusqlite 0.43` (`bundled`), enabling instant local verification and data editing without any external database server.
  - **Multi-DBMS Foundation (Phase 5-0 Complete)**: Common abstractions for `DbType`, `SqlDialect`, dialect-aware DML generation, dynamic connection dialog forms, and error-line parsers are already in place for PostgreSQL / MySQL / SQL Server (driver crate implementations planned in Phase 5-1+).
- 📝 **Zed-Style Multi-Tab SQL Editor & Execution Support**:
  - Supports horizontal scroll buttons (`←` / `→`), horizontal scrolling, per-tab close buttons (`×`), unsaved indicators, and unsaved SQL warnings on exit.
  - Provides line numbers, SQL keyword syntax highlighting, a find-and-replace bar, and single-statement execution at cursor / selection execution / sequential script execution.
- 🗂️ **High-Density 2×2 Layout & Object Browser**:
  - Inspect table/view lists and column details (type, length `len`, nullability, comments) on one screen.
  - Right-click context menu for instant "Get DDL", "Insert SELECT Statement (All Columns)", "Copy Column Name", "Copy All Column Names", and "Open in Grid".
  - Automatically refreshes the sidebar object list when DDL statements are executed.
- ✏️ **Excel-Like Direct Table Editing & Minimal-Diff Parameterized DML**:
  - Supports inline cell editing (double-click / `F2`), `NULL` assignment (`Del`), row insertion/duplication/deletion marking, and step-by-step Undo / Redo.
  - Color-codes cells by edit state (updated, inserted, deleted) so changes are immediately visible.
  - Generates parameterized `UPDATE` / `DELETE` / `INSERT` statements targeting only modified columns (SQLite `?n` / Oracle `CHARTOROWID(:n)`) and lets you review everything in a **Pre-Apply SQL Preview Confirmation Modal** before applying.
- 📋 **Rectangular Range Selection, Real-Time Aggregation, Excel-Friendly Copy/Paste & Export**:
  - Select rectangular cell ranges via mouse drag, `Shift+Click`, or row `#` / column header clicks.
  - Displays cell count, numeric count, sum, average, min, and max in real time on the status bar.
  - Supports TSV / CSV copy (with or without column headers), TSV paste, and CSV / TSV / `INSERT` SQL file export.
- 🛡️ **Comprehensive Safeguards & Security-First Design**:
  - **No Password Storage**: Connection profiles (`connections.toml`) never store passwords; passwords are entered per connection and zeroized in memory after use.
  - **Strict Manual Transactions**: Never auto-commits; changes are confirmed or discarded solely through explicit `Commit` / `Rollback` actions.
  - **SAVEPOINT-Protected Apply**: Grid edits are applied under `SAVEPOINT` protection with strict single-row verification, automatically rolling back the entire batch if any inconsistency occurs.
  - **Production Environment Guard**: Provides environment-tier visual identification (`Local` / `Development` / `Staging` / `Production`), a persistent red warning banner on production connections, Read-Only initial connections, and a cancel-focused confirmation modal for `UPDATE` / `DELETE` statements without a `WHERE` clause.
- 🔄 **Automatic Update Checks (`common_lib`)**:
  - Uses `common_lib`'s auto-update module for startup/manual release checks, a notification badge on the right end of the menu bar, and auto-check/prerelease toggles in the settings dialog.

---

## 🏗️ Workspace Architecture

`ququ-ui` is strictly prohibited from depending directly on `ququ-db`, enforcing a 7-crate architecture that completely separates the UI thread from DB communication through an asynchronous DB worker.

```mermaid
graph TD
    App["ququ-app (Desktop Binary & Font/Runtime Init)"]
    UI["ququ-ui (egui 0.38 2x2 UI, Editor, Result/Edit Grid, Dialogs)"]
    DbSqlite["ququ-db-sqlite (SQLite Driver: rusqlite 0.43 bundled)"]
    DbOracle["ququ-db-oracle (Oracle Driver: Pure Rust oracle-rs)"]
    Db["ququ-db (DbSessionFactory/DbSession Traits & Async DB Worker)"]
    Sql["ququ-sql (Tokenizer, Splitter, Dangerous DML Check, Minimal-Diff DML Gen)"]
    Core["ququ-core (ResultSet, EditableTableData, Export, Config/tnsnames)"]

    App --> UI
    App --> DbSqlite
    App --> DbOracle
    App --> Db
    App --> Core
    UI --> Sql
    UI --> Core
    DbSqlite --> Db
    DbSqlite --> Core
    DbOracle --> Db
    DbOracle --> Core
    Db --> Sql
    Db --> Core
    Sql --> Core
```

| Crate            | Responsibilities & Roles                                                                                                                                                            | Workspace Dependencies                                                              |
| :--------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :---------------------------------------------------------------------------------- |
| `ququ-core`      | Low-memory `ResultSet`, direct editing model (`EditableTableData` / `GridPatch`), CSV/TSV/INSERT export, connection profiles, `tnsnames.ora` parser, multi-DBMS dialect definitions | None                                                                                |
| `ququ-sql`       | SQL tokenizer, statement splitter, `StatementKind` detection, `WHERE`-less dangerous DML detection, multi-DBMS minimal-diff parameterized DML generation                            | `ququ-core`                                                                         |
| `ququ-db`        | `DbSessionFactory` / `DbSession` abstraction traits, non-blocking asynchronous DB worker                                                                                            | `ququ-core`, `ququ-sql`                                                             |
| `ququ-db-sqlite` | SQLite driver implementation (`rusqlite 0.43` bundled, manual transactions, `SAVEPOINT`-protected apply)                                                                            | `ququ-core`, `ququ-db`                                                              |
| `ququ-db-oracle` | Oracle Database driver implementation (Pure Rust `oracle-rs`, `ROWID` editing, metadata retrieval)                                                                                  | `ququ-core`, `ququ-db`                                                              |
| `ququ-ui`        | `egui 0.38` 2×2 layout, SQL editor, virtual result/edit grids, object browser, safety & update confirmation dialogs                                                                 | `ququ-core`, `ququ-sql`, `common_lib`                                               |
| `ququ-app`       | Application entrypoint (`eframe 0.38` + `mimalloc` + Windows Japanese font initialization + auto-update orchestration)                                                              | `ququ-core`, `ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `common_lib` |

---

## 🚀 Installation, Build & Testing

### Prerequisites
- **OS**: Windows 10 / 11 (`x86_64`)
- **Rust**: Rust 1.95+ (Edition 2024 support)
- **Oracle Instant Client**: **Not required**

### Installation (`cargo install`)

Installs the compiled binary (`QuQuSQL.exe`) into `%USERPROFILE%\.cargo\bin`, allowing you to launch `QuQuSQL` from any directory.

```powershell
# Install from local repository
cargo install --path crates/ququ-app

# Install directly from GitHub (latest main)
cargo install --git https://github.com/tkshnkgwr/QuQuSQL.git ququ-app

# Install a specific version tag (e.g. v0.1.7-beta)
cargo install --git https://github.com/tkshnkgwr/QuQuSQL.git --tag v0.1.7-beta ququ-app

# Force-update an existing installation to the latest version
cargo install --git https://github.com/tkshnkgwr/QuQuSQL.git ququ-app --force

# Launch
QuQuSQL

# Uninstall
cargo uninstall ququ-app
```

### Local Build & Run

```powershell
# Clone repository
git clone https://github.com/tkshnkgwr/QuQuSQL.git
cd QuQuSQL

# Build entire workspace
cargo build --workspace

# Run application (fast even in debug mode thanks to the hybrid optimization profile)
cargo run -p ququ-app

# Build single release binary (target/release/QuQuSQL.exe)
cargo build -p ququ-app --release
```

### Tests & Quality Checks

```powershell
# Run unit and integration tests across all crates (excluding live Oracle tests)
cargo test --workspace --all-targets

# Run doctests
cargo test --workspace --doc

# Run Clippy static analysis (verify zero warnings)
cargo clippy --workspace --all-targets -- -D warnings
```

---

## 📚 Documentation

Detailed specifications, UI designs, architecture, and test plans are organized in [Docs/en/README.md](./Docs/en/README.md) (Japanese: [Docs/ja/README.md](./Docs/ja/README.md)).

| Document                                                 | Description                                                                             |
| :------------------------------------------------------- | :-------------------------------------------------------------------------------------- |
| [SPECIFICATION.md](./Docs/en/SPECIFICATION.md)           | Product requirements, non-functional goals, feature specs, and Phase 1–4 roadmap        |
| [GUI_DESIGN.md](./Docs/en/GUI_DESIGN.md)                 | 2×2 split-pane layout, grid visual feedback, and keyboard shortcuts                     |
| [ARCHITECTURE.md](./Docs/en/ARCHITECTURE.md)             | Cargo Workspace structure, low-memory data structures, and async worker design          |
| [SETTINGS_DESIGN.md](./Docs/en/SETTINGS_DESIGN.md)       | Windows standard directories and `config.toml` / `connections.toml` specifications      |
| [MULTI_DBMS_ROADMAP.md](./Docs/en/MULTI_DBMS_ROADMAP.md) | PostgreSQL / MySQL / SQL Server common foundation (Phase 5-0 complete) & phased roadmap |
| [DEVELOPMENT.md](./Docs/en/DEVELOPMENT.md)               | Environment setup, hybrid optimization profile, and crate boundary rules                |
| [TESTING.md](./Docs/en/TESTING.md)                       | Per-crate testing strategy and performance verification criteria                        |
| [SECURITY.md](./Docs/en/SECURITY.md)                     | Memory safety, zero-password-storage policy, and production safeguard policies          |
| [CHANGELOG.md](./Docs/en/CHANGELOG.md)                   | Changelog following Keep a Changelog and SemVer                                         |

---

## 📄 License

This project is licensed under the **[GNU General Public License v3.0 or later (GPL-3.0-or-later)](LICENSE)**.

```text
Copyright (c) 2026 tkshnkgwr
```
