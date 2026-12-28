# QuQuSQL Development TODO List

This document cross-checks the current implementation against the specifications ([SPECIFICATION.md](./SPECIFICATION.md) / [GUI_DESIGN.md](./GUI_DESIGN.md) / [SETTINGS_DESIGN.md](./SETTINGS_DESIGN.md)) and organizes **remaining minor polish items / future backlog** alongside **completed items**.

> **Current Milestone (`v0.1.7-beta`)**: All planned phases—Phase 1 (MVP Foundation), Phase 2 (OSqlGrid Direct Editing), Phase 1–2 Completion & Usability Enhancements, Phase 3 (OSqlEdit Enhancements), and **Phase 4 (Operational Enhancements & Extensions)**—as well as **Phase 5-0 (Multi-DBMS Common Foundation)** are complete!

---

## 1. Minor Polish Candidates (Optional, Medium–Low Priority)

Minor improvement items remaining from cross-checking against the specifications after completing all primary phases:

- [ ] **OSqlGrid Copy/Paste & Row Operation Refinements (`ququ-ui`)**
  - Copy 1 cell → batch paste into multiple selected cells
  - "Insert Above" / "Insert Below" relative to the current row
  - Progress indicator when applying large DML batches
- [ ] **Enhanced Multi-Table Specification Export (`ququ-core`, `ququ-app`, `ququ-ui`)**
  - When multiple tables are selected in the object panel, generate table specifications (Markdown / HTML / CSV) named after each table, with a choice between exporting individual files per table or combining into a single file
  - When exporting to an Excel file (`.xlsx`), create a separate sheet for each table
- [ ] **Full Migration of SQL Editor to Custom `ropey`-Based Editor (`ququ-ui`)**
  - Mouse `Alt + Drag` rectangular selection and high-speed editing for huge SQL files (tens of thousands of lines+)

---

## 2. Future Backlog (Out of Initial Scope)

- [ ] **Multi-DBMS Support (PostgreSQL / MySQL / SQL Server)**: Phase 5-0 common infrastructure complete; Phase 5-1+ scheduled for future implementation (see [MULTI_DBMS_ROADMAP.md](./MULTI_DBMS_ROADMAP.md))
- [ ] **PL/SQL Development Support (Oracle)**: `DBMS_OUTPUT` panel, jump to compile error lines, package editing
- [ ] **OS Credential Store Integration**: Encrypted password storage via Windows Credential Manager, etc. (opt-in)
- [ ] **DB Server Monitoring Dashboard**: Session, lock, and tablespace monitoring
- [ ] **Macro Features & macOS / Linux Support**

---

## 3. Completed Archive

### Quality, CI, Auto-Update & UI Polish (Completed in v0.1.3-beta – v0.1.7-beta)
- [x] **Project Inspection, Dependency Update & Bilingual Docs Sync (`v0.1.7-beta`)**: Fixed mixed-type sort total ordering and descending `NULL`-last behavior, hardened `checked_sub` / `saturating_add` / `i64::try_from`, escaped Oracle `LIKE` wildcards, fixed `MM` minute handling in `format_iso_datetime_into` with regression tests, upgraded `common_lib` to `v0.7.0`, and synchronized bilingual documentation via `/project-inspector` and `/docs-sync`.
- [x] **Pre-Release Audit & Module Splitting (`v0.1.6-beta`)**: Fixed safety-guard, grid, and DB-worker issues with E2E regression tests via `/full-release-audit`; split `grid/editor.rs`, `ququ-db-oracle/src/lib.rs`, and `editor.rs` into submodules.
- [x] **Auto-Update Feature (`v0.1.5-beta`)**: Integrated `common_lib v0.6.0` (`auto_update`, `egui`) with GitHub Releases checks, SHA-256 verified self-swap, menu bar update badge, Settings/Help entry points, and `vivivi`-aligned CI/Release workflows.
- [x] **Incremental File Splitting (`v0.1.5-beta`)**: Split `ququ-ui/src/dialogs.rs` (5 submodules) and `ququ-db/src/worker.rs` (4 submodules).
- [x] **Clippy Fix & Project Inspection Improvements (`v0.1.4-beta`)**: Fixed `clippy::needless-borrow`, synced `rust-version = "1.95"`, added cancel on `DbWorker::drop`, hardened `build_stored_zip` / `build_history_highlight_job` bounds, removed dead code, and added `release.yml`.
- [x] **Search Highlighting & UI Polish (`v0.1.3-beta`)**: Expanded `tnsnames.ora` discovery, refreshed DB Info dialog, opened DDL in a new SQL tab, added editor/history search highlighting, SQL library popup, and line-art icons.

### UI Refresh, DB Info Dialog & Usability Improvements (Completed in v0.1.2-beta)
- [x] **Sequential Execution of Selected Lines (`ququ-sql`, `ququ-ui`)**: When the editor selection contains multiple semicolon-delimited SQL statements (e.g., consecutive `INSERT` statements), `Run (F5)` automatically delegates to sequential script execution (stop on error, merging tab-wide `!bind` directives).
- [x] **Monochrome Line-Art Toolbar, Simplified Menus, Vivivi-Style Settings & DB Info Dialog (`ququ-core`, `ququ-db`, `ququ-ui`, `ququ-app`)**: Unified toolbar actions into monochrome line-art icons with tooltips, moved active connection display to the window title bar, redesigned Settings into a Vivivi-style 2-pane modal, and added an auto-collecting Database Info dialog for Oracle / SQLite (version, charset, memory, tablespaces, sessions/parameters).
- [x] **Enhanced `tnsnames.ora` Parsing & Loading (`ququ-core`, `ququ-db-oracle`, `ququ-ui`)**: Added automatic UTF-8 / UTF-8 BOM / Shift-JIS (CP932) detection, full expansion of spaced comma-separated aliases, and trimmed/direct file path support for `TNS_ADMIN`.

### Phase 5-0: Multi-DBMS Common Foundation (Completed in v0.1.1-beta)
- [x] **Dialect Abstraction & Profile Extensions (`ququ-core`)**: Added `Postgres` / `Mysql` / `Mssql` to `DbType` / `SqlDialect` and consolidated `to_dialect()` / `default_port()` / `requires_password()` / `is_file_based()`. Extended `ConnectionProfile` backward-compatibly (`#[serde(default)]`) with `database`, `ssl_mode` (`SslMode`), `trust_server_certificate`, and `instance_name`. Added 5-dialect support to `export` (`quote_identifier` / `format_sql_literal`).
- [x] **Diff DML Generation & UI 5-Dialect Support (`ququ-sql`, `ququ-ui`)**: Implemented 5-dialect support in `dml_gen` (placeholders, `ctid` / `ROWID` / PK), dynamic form switching in the connection dialog, and 5-dialect error line jump parsing in the execution log.

### Phase 4: Operational Enhancements & Extensions (Completed in v0.1.0-beta)
- [x] **In-DB Grep (`ququ-core`, `ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app`)**:
  - Cross-keyword search across Oracle (`ALL_OBJECTS` / `ALL_TAB_COMMENTS` / `ALL_TAB_COLUMNS` / `ALL_COL_COMMENTS` / `ALL_SOURCE` with line numbers) and SQLite (`sqlite_master` definition sources + all table column names)
  - Browse results in the bottom "DB Grep" tab and immediately insert object names or fetch DDL
- [x] **Transposed Display (Single Record View Mode) (`ququ-ui`)**:
  - Added "📋 Single Record View" toggle to both read-only result grids and editable grids (previous/next record navigation, direct editing in a vertical 1-column form, set `NULL`, and open detail/LOB editor)
- [x] **Long Text & LOB Editor Dialog (`ququ-ui`)**:
  - Multiline popup editor for long text / CLOB / JSON / XML (char/line/byte counters, JSON formatting, copy, set `NULL`)
  - Hex dump + ASCII preview for BLOB cells, plus import from file / export to file
- [x] **Advanced Editability Detection (`ququ-core`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`)**:
  - Automatic detection of Oracle virtual columns (`ALL_TAB_COLS.VIRTUAL_COLUMN = 'YES'`), updatable views (`ALL_UPDATABLE_COLUMNS`), and SQLite generated columns (`PRAGMA table_xinfo`)
  - Displays `[RO]` badge on non-editable columns and automatically blocks inline edits, `NULL` assignment, bulk conversions, and single-record edits
- [x] **Theme & Keymap Customization (`ququ-core`, `ququ-ui`, `ququ-app`)**:
  - External custom color theme loading from `themes/*.toml`, settings UI selector, and automatic sample theme generation (`nord_sample.toml`)
  - Dynamic parsing & rebinding of primary shortcuts via `[keymap]` in `config.toml` (editable in the Settings dialog)

### Phase 3: OSqlEdit Enhancements (Completed in v0.0.7-alpha)
- [x] **SQL Editor Enhancements**: Column ruler, whitespace/tab/full-width space visualization, current line & matching bracket highlighting, `Alt+Shift+Arrow` rectangular selection, comment toggles, bulk indent/outdent, uppercase/lowercase conversion, replace within selection, tab duplication & left/right reordering
- [x] **Context-Aware Code Completion & Parameter Hints**: `Ctrl+Space` (keywords, functions, tables, `alias.` column completion) and `Ctrl+Shift+Space` (function signatures)
- [x] **SQL Formatting, Encoding Conversion, Explain Plan, Bind Variables, Batch Table Spec Export (Pure Rust `.xlsx`/`.md`/`.csv`/`.html`), Edit DDL in New Tab, SQL Execution History (`query_history.sqlite`), Auto-Save Logs, SQL Library**

### Phase 1–2 Completion & Usability Enhancements (Completed in v0.0.7-alpha)
- [x] **Mid-execution cancellation (`Esc`/Stop button), jump to error line, all 7 Object Detail tabs, Oracle DDL fallback reconstruction, transition from result grid to edit mode, keyboard navigation & bulk transformations, in-memory filter/sort/search, display customization & extended export, filter condition history, window coordinates/maximized state restoration & off-screen escape guard**

### Phase 1 MVP, Phase 2 OSqlGrid Core & Settings UI (Completed in v0.0.1–v0.0.6-alpha)
- [x] **7-crate foundation, Oracle pure Rust (`oracle-rs`) / SQLite (`rusqlite`), non-persisted passwords, strict manual transactions, production guards, OSqlGrid direct editing (`GridPatch` / `SAVEPOINT`-protected batch apply), Settings dialog UI, multi-statement script batch execution**
