# QuQuSQL: Changelog (CHANGELOG)

All notable changes to this project will be documented in this file. The format is based on [Keep a Changelog](https://keepachangelog.com/), and this project adheres to [Semantic Versioning (SemVer)](https://semver.org/).

---

## [Unreleased]

---

## [0.1.7-beta] - 2026-12-28

### Changed
- **Shared Crate Update & Bilingual Docs Sync (`/project-inspector`, `/docs-sync`)**:
  - Updated `common_lib` from `v0.6.0` to **`v0.7.0`**.
  - Synchronized bilingual `SETTINGS_DESIGN.md` (added `5. Updates` category), `GUI_DESIGN.md` (added `Check for Updates...` menu / notification badge and fixed EN table alignment), `ARCHITECTURE.md` (documented auto-update responsibilities), `TESTING.md` (aligned `clippy` / `doc` commands with CI), and `README.md` / `README_JA.md`, and aligned Markdown tables across all 24 files.

### Fixed
- **Safety, Boundary & Search Precision Fixes with Regression Tests**:
  - Introduced type-category ranking and `compare_i64_f64` (handling `-0.0`, `±NaN`, `±inf`, and large `i64`) in the readonly grid (`crates/ququ-ui/src/grid/readonly.rs`) to guarantee strict total ordering for mixed dynamic types, kept `NULL` last in both ascending and descending sorts, and added an exhaustive total-order regression test.
  - Replaced 3 raw subtractions in `GridEditBuffer::apply_op` (`crates/ququ-core/src/grid_edit.rs`) with `checked_sub` guards.
  - Added `escape_oracle_like_pattern` in Oracle `grep_database` (`crates/ququ-db-oracle/src/lib.rs`) with `ESCAPE '\'` on all 5 `LIKE :1` clauses, hardened `total_affected` accumulation with `saturating_add` + `usize::try_from`, and added a unit test.
  - Updated `format_iso_datetime_into` (`crates/ququ-core/src/value.rs`) to treat `MM` after `HH` / `HH24` as minutes and added a unit test.
  - Hardened `elapsed_ms` conversion in query history persistence (`crates/ququ-app/src/main.rs`) using `i64::try_from(...).unwrap_or(i64::MAX)`.

---

## [0.1.6-beta] - 2026-12-25

### Changed
- **Incremental Large-File Refactoring (`ququ-ui`, `ququ-db-oracle`)**:
  - Split `crates/ququ-ui/src/grid/editor.rs` (1,671 lines) into 4 submodules (`mod.rs`, `toolbar.rs`, `actions.rs`, `transposed.rs`).
  - Extracted `config.rs`, `ddl.rs`, `convert.rs`, and `tests.rs` from `crates/ququ-db-oracle/src/lib.rs` (1,650 lines).
  - Split `crates/ququ-ui/src/editor.rs` (1,517 lines) into 5 submodules (`mod.rs`, `highlight.rs`, `search.rs`, `ops.rs`, `tests.rs`).

### Fixed
- **Pre-Release Full Audit (`/full-release-audit`) Fixes & Regression Tests**:
  - Blocked global and editor shortcuts while any modal/popup (SQL Library, LOB editor, etc.) is open (`UiState::has_blocking_modal`) and added dimmed click-blocking backdrops to confirm, bind, and login dialogs.
  - Hardened Read-Only and production guards by classifying `REPLACE` / `CALL` / `EXEC` / `BEGIN` / `DECLARE` / `VACUUM` / `ATTACH` / `DETACH`, failing closed on non-empty `StatementKind::Other`, and re-checking Read-Only state on `ProductionCommit` confirmation.
  - Prevented `busy` / `script_running` deadlocks when disconnected, emitted `Disconnected` on failed reconnects, scoped `busy` clearing to matching DB events, and cleared stale state on `Disconnected` and `ObjectsLoaded`.
  - Clamped readonly grid selection coordinates after filter/sort/hide, cached accurate view-mapped selection stats, reused escaped TSV row copy, enforced `is_col_editable` across paste/transform/sequence/duplicate/DML generation, and fixed form-view row selection in the editor grid.
  - Added cancel checking to SQLite `load_table_for_edit`, closed empty transactions on `apply_dml_batch` SAVEPOINT rollback, added case-insensitive sheet deduplication and XML control-char stripping in `spec_export`, masked passwords in `ConnectCredentials`'s `Debug` impl, and guarded UTF-8 char boundaries in `insert_into_active_editor`.
  - Added raw-input E2E regression tests in `ququ-ui` and edge-case tests in `ququ-db`, `ququ-sql`, and `ququ-core`.

---

## [0.1.5-beta] - 2026-12-25

### Added
- **Auto-Update Feature (`common_lib`, `ququ-core`, `ququ-ui`, `ququ-app`, `.github`)**:
  - Integrated shared crate `common_lib` (`v0.6.0`, `features = ["auto_update", "egui"]`) for GitHub Releases checks, SHA-256 verified background downloads, Windows in-place binary swapping, and `update.log` output.
  - Added a pill-shaped update badge on the right side of the menu bar, `Help(H) → Check for Updates...`, a "Check for Updates" button in the About dialog, and a `5. Updates` category in Settings (auto-check toggle, prerelease channel toggle, and manual check button).
  - Added a safety confirmation modal when restarting to apply an update with unsaved SQL tabs or uncommitted changes.
  - Updated `.github/workflows/release.yml` to publish `windows-x86_64` release archives alongside `.sha256` checksum files.

### Changed
- **Structural Refactoring (`ququ-ui`, `ququ-db`)**:
  - Split `crates/ququ-ui/src/dialogs.rs` (1,821 lines) into 5 feature-based submodules (`mod.rs`, `login.rs`, `confirm.rs`, `settings.rs`, `db_info.rs`).
  - Split `crates/ququ-db/src/worker.rs` (2,006 lines) into 4 responsibility-based submodules (`mod.rs`, `messages.rs`, `db_info.rs`, `tests.rs`).

---

## [0.1.4-beta] - 2026-12-25

### Fixed
- **Clippy Fix (`ququ-ui`)**:
  - Removed the redundant borrow `&theme` when calling `render_sql_lib_pane`, resolving the `clippy::needless-borrow` failure in GitHub Actions CI.
- **Project-Wide Inspection Improvements (`ququ-core`, `ququ-db`, `ququ-ui`, `ququ-app`, `.github`)**:
  - Updated `rust-version` in `Cargo.toml` to `1.95` to match the actual dependency MSRV.
  - Added cancellation in `DbWorker::drop`, clamped ZIP entry name slicing in `build_stored_zip`, added an empty-needle guard in `build_history_highlight_job`, removed dead `request_commit`, and added `.github/workflows/release.yml` for automated Windows release packaging.

---

## [0.1.3-beta] - 2026-12-24

### Added
- **UI/UX Refinements & Search Highlighting (`ququ-core`, `ququ-ui`)**:
  - Expanded automatic `tnsnames.ora` discovery paths.
  - Refreshed the Database Info dialog with a card-based layout and colored headers.
  - Changed object browser "Get DDL" to open the DDL in a new SQL tab.
  - Added SQL editor search highlighting with regex error display, execution history search highlighting, SQL library popup view, line-art icons for result/edit/DB Grep, and square tabs.

---

## [0.1.2-beta] - 2026-12-23

### Added
- **Database Info Dialog (`ququ-core`, `ququ-db`, `ququ-ui`, `ququ-app`)**:
  - Added a dedicated Vivivi-style 2-pane modal accessible from the toolbar (database cylinder icon) and `Connection(C) → Database Info...`.
  - Automatically queries and displays live tabular information in the background for Oracle (`V$VERSION`, `V$DATABASE`, `NLS_DATABASE_PARAMETERS`, `V$SGA`, `V$PGASTAT`, `DBA_TABLESPACES` / `USER_TABLESPACES`, `V$SESSION`, `V$PARAMETER`) and SQLite (version and `PRAGMA` diagnostics), with automatic fallback when DBA privileges are unavailable.
- **Sequential Execution of Selected SQL Statements (`ququ-ui`)**:
  - Extended `Run (F5)` so that when the editor selection contains multiple semicolon-delimited SQL statements (such as consecutive `INSERT`s), it automatically delegates to sequential execution (stop on error, merging tab-wide `!bind` directives).

### Changed
- **Toolbar & Menu Bar Refresh (`ququ-ui`)**:
  - Unified toolbar buttons (New, Open, Save, Run, Stop, Explain Plan, Settings gear, Connection plug, Database Info cylinder, and right-aligned Browser toggle) into monochrome line-art icons with tooltips.
  - Simplified menus by removing the `View(V)` menu, Commit/Rollback items from `SQL`, and redundant toolbar buttons; consolidated ruler, invisible characters, and dark mode toggles into the Settings dialog.
- **Vivivi-Style Settings Dialog (`ququ-ui`)**:
  - Redesigned the Settings dialog into a fixed-size 2-pane modal with a dimmed backdrop and 4 categories (Display & Editor / Query & Connection / Safety Guards / Keymap), including rollback of `editor_opts` on cancel.
- **Dependency Updates (`Cargo.lock`)**:
  - Ran `cargo update` to update dependencies (`egui` / `eframe` `0.38.1`, `tokio` `1.55.0`, `rustls` `0.23.49`, `cc` `1.15.0`, etc.).

### Fixed
- **Enhanced `tnsnames.ora` Loading & Parsing (`ququ-core`, `ququ-db-oracle`, `ququ-ui`)**:
  - Added automatic UTF-8 / UTF-8 BOM / Shift-JIS (CP932) decoding, full expansion of spaced comma-separated aliases, direct file path & quote trimming for `TNS_ADMIN`, and `LazyLock` regex caching.
- **UI Interaction & Rendering Fixes (`ququ-ui`)**:
  - Moved keyboard focus to the object list on row click so the SQL editor cursor no longer moves unintentionally.
  - Added `set_clip_rect` to the split panes to prevent the object browser from overlapping and bleeding onto the SQL editor pane.
  - Suppressed global shortcuts while the Database Info dialog is open and hardened slice bounds in `query_info_section`.

---

## [0.1.1-beta] - 2026-12-10

### Added (Phase 5-0: Multi-DBMS Common Foundation & CI/Quality Improvements)
- **`ququ-core` Dialect Abstraction & Connection Profile Extensions**:
  - Added `Postgres` / `Mysql` / `Mssql` variants to `DbType` / `SqlDialect` for 5-dialect support (SQLite / Oracle / PostgreSQL / MySQL / SQL Server), consolidating `to_dialect()`, `default_port()`, `requires_password()`, and `is_file_based()`.
  - Extended `ConnectionProfile` in a backward-compatible manner (`#[serde(default)]`) with `database`, `ssl_mode` (`SslMode`), `trust_server_certificate`, and `instance_name`.
  - Extended `ququ-core::export` (`quote_identifier` / `format_sql_literal`) across all 5 dialects.
- **`ququ-sql` / `ququ-ui` 5-Dialect Support**:
  - Extended `ququ-sql::dml_gen` (placeholders, `ctid` / `ROWID` / PK row identification) across all 5 dialects.
  - Extended `ququ-ui` with dynamic connection dialog forms (SQLite / Oracle / PostgreSQL / MySQL / SQL Server) and 5-dialect error-line jump parsing in the execution log.
- **Repository Infrastructure, Tests & RustDoc**:
  - Added `.github/workflows/ci.yml` (`fmt` / `clippy` / `doc --document-private-items` / `test`) and `.gitattributes`.
  - Expanded unit tests (103 total), Doctests (38 total), and RustDoc coverage (`#![warn(missing_docs)]` 100%).

### Changed (Dependency Updates, Bilingual Docs Split & Refactoring)
- **Dependency Updates (`Cargo.toml`)**:
  - Updated workspace dependencies to the latest compatible releases (`egui` / `eframe` / `egui_extras` `0.38`, `rusqlite` `0.43`, `toml` `1.2`, `directories` `6`, `rfd` `0.18`, etc.) and added `rust-version = "1.85"` metadata across workspace crates.
- **Bilingual Documentation Split (`README.md`, `README_JA.md`, `Docs/en/`, `Docs/ja/`)**:
  - Split root documentation into `README.md` (English) and `README_JA.md` (Japanese), organized `Docs/` into `Docs/en/` and `Docs/ja/`, and added `Docs/README.md` as a language hub.
- **Structural Refactoring (`ququ-ui`)**:
  - Split `grid.rs` into 6 submodules and `layout.rs` into 4 submodules, eliminating all `#[allow(clippy::too_many_arguments)]` attributes.

### Fixed (Safety & Bounds Checks)
- **UTF-8 / Slice Boundary Guards**:
  - Prevented slice boundary panics on non-ASCII inputs in `parse_hex_color` (`theme.rs`) and `format_iso_datetime_into` (`value.rs`).
  - Guarded `find_matching_paren_pair`, `offset_to_line_col` (MSRV 1.85-compatible `floor_char_boundary`), and `clamp_char_range` in `editor.rs` against out-of-bounds or mid-codepoint slicing.
  - Replaced narrowing `as u16` casts in ZIP header generation (`spec_export.rs`) with `u16::try_from`.

---

## [0.1.0-beta] - 2026-12-02

### Added (Phase 4: Operational Enhancements & Extensions — All Planned Phases Complete / Beta Release)
- **In-DB Grep (`ququ-core`, `ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app`)**:
  - Added cross-keyword search across Oracle (`ALL_OBJECTS` / `ALL_TAB_COMMENTS` / `ALL_TAB_COLUMNS` / `ALL_COL_COMMENTS` / `ALL_SOURCE` with line numbers) and SQLite (`sqlite_master` definition sources + all table column names).
  - Browse matches in the bottom "DB Grep" tab and immediately insert object names or jump to DDL retrieval.
- **Transposed Display (Single Record View Mode) (`ququ-ui`)**:
  - Added a "📋 Single Record View" toggle to both read-only result grids and direct table editing grids.
  - Supports previous/next record navigation, browsing and direct editing in a vertical 1-column form, setting `NULL`, and opening the detail/LOB editor.
- **Long Text & LOB Editor Dialog (`ququ-ui`)**:
  - Added multiline popup editing for long text, CLOB, JSON, and XML (character/line/byte counts, automatic JSON formatting, copy, and set `NULL`).
  - Added hex dump + ASCII preview for BLOB cells, plus import from file and export to file.
- **Advanced Editability Detection (`ququ-core`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`)**:
  - Automatically detects Oracle virtual columns (`ALL_TAB_COLS.VIRTUAL_COLUMN = 'YES'`), updatable views (`ALL_UPDATABLE_COLUMNS`), and SQLite generated columns (`PRAGMA table_xinfo`), protecting them as read-only columns (`[RO]` badge + edit blocking).
- **External Themes & Keymap Customization (`ququ-core`, `ququ-ui`, `ququ-app`)**:
  - Added loading of external custom color themes (`themes/*.toml`), selection in the Settings UI, and sample theme generation (`nord_sample.toml`).
  - Implemented dynamic parsing and rebinding of major shortcuts via `config.toml` `[keymap]` (editable in the Settings dialog).

---

## [0.0.7-alpha] - 2026-12-02

### Added (Phase 1–2 Completion & Usability Enhancements / Phase 3 OSqlEdit Enhancements)
- **Session & Execution Control Enhancements (`ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app`)**:
  - Mid-execution cancellation for queries, fetch-more, and scripts (`Esc` key, toolbar "⏹ Stop (Esc)", SQLite `InterruptHandle`, Oracle batch interruption).
  - Clickable error lines in the execution log to jump to the corresponding line/column in the editor (supports Oracle `line N, column M`, Japanese messages, and SQLite `near "..."`).
  - Explain Plan retrieval and display (`F9` / toolbar "Explain Plan": Oracle `DBMS_XPLAN` and SQLite `EXPLAIN QUERY PLAN` hierarchical indentation).
  - Automatic bind variable (`:var_name`) detection, type/value input modal (remembering previous values), and `!bind` directive support inside scripts.
- **Object Browser, DDL & Spec Export (`ququ-core`, `ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app`)**:
  - Implemented all 7 tabs in the Object Detail pane (`Column` / `Index` / `Constraint` / `R_Constraint` / `Trigger` / `Privilege` / `DDL`).
  - Fallback DDL reconstruction from Oracle data dictionary views (`ALL_TAB_COLUMNS` / `ALL_CONSTRAINTS` / `ALL_INDEXES` / `ALL_VIEWS` / `ALL_SEQUENCES` / `ALL_SOURCE`) when `DBMS_METADATA.GET_DDL` lacks privileges.
  - Added "Edit in New Tab" workflow for object DDL.
  - Multi-selection in the object list (`Ctrl+Click` / `Shift+Click` / Select All Filtered) and batch table specification export in pure Rust Excel (`.xlsx`), Markdown (`.md`), CSV (`.csv`), and HTML (`.html`).
- **SQL Editor Enhancements (`ququ-core`, `ququ-sql`, `ququ-ui`)**:
  - Top column ruler (10-column ticks), visualization of spaces/tabs/full-width spaces, current line highlight, matching bracket highlight, and rectangular selection (`Alt + Shift + Arrow`, rectangular copy/delete).
  - Line comment toggle (`--` / `Ctrl+/`), block comment toggle (`/* ... */`), bulk indent/outdent, uppercase/lowercase conversion, replace within selection, and tab duplication / left-right reordering.
  - Context-aware code completion (`Ctrl+Space`: keywords, built-in functions, tables, `alias.` column completion) and parameter hints (`Ctrl+Shift+Space`).
  - Token-based SQL formatter (`Ctrl+Shift+F` / toolbar "Format SQL").
  - Automatic detection and conversion/saving for UTF-8 / UTF-8 BOM / Shift_JIS (CP932) / EUC-JP via `encoding_rs`, plus encoding/line-ending switching from the status bar.
- **OSqlGrid Enhancements, History, SQL Library & Window Restoration (`ququ-core`, `ququ-sql`, `ququ-ui`, `ququ-app`)**:
  - Direct "Open in Edit Mode" transition from single-table `SELECT` result grids (preserving `WHERE` / `ORDER BY`).
  - Grid keyboard navigation (Arrows, `Ctrl+Arrow`, `Shift+Arrow`, `Tab`, `Enter`, `Home`/`End`), bulk delete of blank rows, and bulk selection transformations (uppercase/lowercase, full-width↔half-width, trim, sequential number input modal).
  - In-memory row filter, column header right-click ascending/descending sort, and in-grid search (`F3` / `Shift+F3`).
  - Auto-fit column widths (double-click / all / reset), column freezing (Freeze Panes), column show/hide, invisible character display in cells, `IN (...)` clause copy, and advanced JSON / Markdown / custom export (delimiter, quote char, encoding, line ending).
  - Table filter condition history (`filter_history.json`), SQL execution history (`query_history.sqlite`), daily auto-save log option (`AppConfig::auto_save_log`), and SQL Library (`%APPDATA%\QuQuSQL\sql_lib\`) tree view.
  - Window coordinate and maximized state persistence/restoration with multi-monitor off-screen escape guard.
- **Documentation Updates (`README.md`, `Docs/TODO.md`)**:
  - Added detailed `cargo install` instructions (tag specification, force reinstall, uninstall) to `README.md` and organized `Docs/TODO.md` to reflect Phase 3 completion.

---

## [0.0.6-alpha] - 2026-12-01

### Added / Fixed (Connecting Unwired Features, Settings Dialog & Script Batch Execution)
- **Settings Dialog UI (`ququ-ui`, `ququ-app`)**:
  - Added a Settings screen accessible via menu "View (V) → Settings... (`Ctrl+,`)" and toolbar "Settings..." to edit, save, or cancel-restore all `config.toml` items with live preview.
- **Wired Remaining `AppConfig` Options (`ququ-core`, `ququ-ui`)**:
  - Applied `date_format` datetime formatting (`CellValue::write_display_into_with_date_format`) to result and edit grids.
  - Wired `collapse_production_connections` to the initial collapsed state of the Production section on the login screen.
  - Wired `default_encoding` / `default_line_ending` to new tab creation, file loading (UTF-8 BOM / line-ending detection), and saving (BOM / CRLF / LF / CR conversion).
- **Multi-Statement Script Batch Execution (`ququ-db`, `ququ-ui`, `ququ-app`)**:
  - Added `DbCommand::ExecuteScript` / `DbEvent::ScriptFinished`, menu "SQL (Q) → ▶▶ Execute Entire Script (`Ctrl+Shift+Enter`)", and toolbar "▶▶ Run All" (pre-execution safety guards across all statements, stop-on-error, auto-refresh sidebar on DDL execution).
- **Connection, Safety Guard & State Persistence Enhancements (`ququ-ui`, `ququ-app`)**:
  - Added a `tnsnames.ora` alias suggestion combo box, reload button, and source path display to the Oracle TNS edit form on the login screen.
  - Added custom accent colors (color picker, HEX input, reset to environment default) to the connection profile editor.
  - Added a cancel-defaulted confirmation modal to "Connection (C) → Disconnect" when uncommitted changes exist.
  - Synchronized window dimensions (`WindowState.width` / `height`) during runtime so saving on exit and restoring on next launch work reliably.
- **Documentation Update (`Docs/TODO.md`)**:
  - Cross-checked current implementation against specifications and updated `Docs/TODO.md` with the latest task list.

---

## [0.0.5-alpha] - 2026-11-27

### Changed
- **License Change (`Cargo.toml`, `LICENSE`, `README.md`)**: Unified the project license to `GPL-3.0-or-later` (GNU General Public License v3.0 or later) and added a `LICENSE` file at the root.
- **Project Root `README.md` Overhaul**: Added badges, development policies, key features, 7-crate Mermaid architecture diagram and responsibility table, build/test commands, and documentation index.

---

## [0.0.4-alpha] - 2026-11-27

### Added (Phase 2: Direct Table Editing & UI Enhancements)
- **Direct Editing Model & Export Foundation (`ququ-core`)**:
  - Added `EditableTableData`, `RowKey`, and `GridPatch` (cell edits, row add/duplicate/delete marks, step-by-step Undo/Redo, rectangular selection statistics `SelectionStats`).
  - Implemented `parse_tsv` (Excel-style quoting and embedded newlines), `export_csv`, `export_csv_with_header`, `export_tsv`, `export_insert_sql`, and `format_sql_literal`.
- **Minimal Differential Parameterized DML Generation (`ququ-sql`)**:
  - Implemented `generate_grid_dml` to generate DELETE → minimal modified-column UPDATE → INSERT as parameterized SQL (SQLite `?n` / Oracle `:n` + `CHARTOROWID`) and preview statements for the confirmation modal.
- **Batch Apply Under `SAVEPOINT` Protection (`ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`)**:
  - Added `DbSession::load_table_for_edit` and `DbSession::apply_dml_batch`, implementing `SAVEPOINT ququ_grid_apply` and strict 1-row update/delete verification (rolling back the entire batch on failure with no automatic `COMMIT`).
  - Added blocking of `ApplyGridDml` in read-only sessions.
- **Grid Editing, Range Copy & UI/UX Improvements (`ququ-ui`, `ququ-app`)**:
  - Added Object Browser right-click "Open in Grid", `WHERE` / `ORDER BY` filtered reload, inline cell editing (double-click / `F2`), set `NULL` (`Del`), row add/duplicate/delete, `Undo`/`Redo`, differential cell highlighting (yellow = updated, green = inserted, red = deleted), pre-apply SQL preview confirmation modal, and automatic reload after `Rollback`.
  - Added multi-cell rectangular selection via mouse drag / `Shift+Click` / row & column header click, real-time aggregation (cell count, numeric count, sum, average, min, max), TSV/CSV selection copy (with/without headers), and file export (CSV / TSV / INSERT statements).
  - Added right-click "Copy Column Name" and "Copy All Column Names (Comma-Separated)" in sidebar column details.
  - Added right-click context menu ("Copy Log", "Clear Log") to the log pane, responsive across the entire pane including right-side blank space.
  - Added Zed-style SQL tab bar (left/right scroll buttons `←`/`→`, horizontal scroll, per-tab `×` close button), exit warning for unsaved SQL tabs, and fixed missing glyph (`✕`) rendering.

---

## [0.0.3-alpha] - 2026-11-27

### Fixed / Improved
- **SQLite Column Length (`len`) Display (`ququ-db-sqlite`)**: Separated type name and length from `PRAGMA table_info` type strings (e.g., `char(20)`, `number(10, 2)`) to display in the `len` column of the detail pane (with unit tests).
- **Right-Aligned Numbers & Full-Cell Clicks in Result Grid (`ququ-ui`)**: Right-aligned numeric types (`Int` / `Float` / `Decimal`) and the row number `#` column, and made the entire cell rectangle responsive to click selection and context menus.
- **Full-Row Selection & Hover in Sidebar (`ququ-ui`, `ququ-app`)**: Enabled click selection, double-click insertion, context menus, and pointer hover cursor across the full cell width (including trailing whitespace) in the object list and column details, and added selected-row highlighting in column details.

---

## [0.0.2-alpha] - 2026-11-27

### Added
- **Menu "Help (H)" → "About..."** (reads version number from `CARGO_PKG_VERSION`, avoiding hardcoded versions in source).
- **Automatic Sidebar Refresh on DDL Execution** (reloads the object list automatically when DDL such as `CREATE TABLE` is executed while the sidebar is visible).
- **Expanded Object List Context Menu**:
  - "Get DDL" (pastes retrieved DDL into the active SQL editor).
  - "Insert SELECT Statement (All Columns)" (inserts a formatted `SELECT` statement expanding all columns of the target table).
- **Expanded Tests & Documentation**:
  - Added Japanese doc comments (`//!` / `///`) and inline comments across all 24 Rust source files.
  - Applied `#![warn(missing_docs)]` to all 6 library crates and added doctests to `ququ-core` / `ququ-sql`.
  - Expanded unit and integration tests across `ququ-core`, `ququ-sql`, `ququ-db` (mock worker integration tests), `ququ-db-sqlite`, `ququ-db-oracle`, and `ququ-ui`.
  - Synchronized specifications and design documents under `Docs/` with the current implementation.

---

## [0.0.1-alpha] - 2026-11-27

### Added
- **Phase 1 MVP (7-Crate Multi-Crate Workspace & Core Implementation)**:
  - **Multi-crate skeleton (`Cargo.toml`)**: Established the 7-crate structure (`ququ-core`, `ququ-sql`, `ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app`) and hybrid optimization profile.
  - **Memory-efficient core & config (`ququ-core`)**: Implemented 1D flat-array `ResultSet`, high-precision `NUMBER` storage via `Decimal(CompactString)`, connection profiles with non-persisted passwords and memory zeroization, environment tiers (`Local` / `Development` / `Staging` / `Production`), and `tnsnames.ora` parser.
  - **SQL parsing & safety checks (`ququ-sql`)**: Implemented SQL tokenizer, semicolon `;` statement splitting and cursor-position extraction, `StatementKind` detection, and `UPDATE` / `DELETE` without `WHERE` detection.
  - **Async DB worker & drivers (`ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`)**: Implemented UI-non-blocking dedicated DB worker, SQLite manual transactions (`BEGIN TRANSACTION` / explicit `COMMIT` / `ROLLBACK`), and pure Rust Oracle driver (`oracle-rs`, ISO datetimes, exact `NUMBER` preservation, cursor fetch-more, metadata retrieval).
  - **GUI & misoperation-prevention UI (`ququ-ui`, `ququ-app`)**: Built 2×2 split panes with `eframe` (`glow`) + `mimalloc` + Windows Japanese font loading, line numbers, SQL syntax highlighting, find & replace bar, virtual-scrolling result grid, tier-separated login screen (collapsible red-bordered Production section + warning connect button), persistent red Production banner + initial Read-Only mode, and Cancel-defaulted safety confirmation modals.

### Fixed
- Resolved widget ID collisions across 2×2 split panes using per-pane `id_salt` (`ququ-ui`).
- Changed hover cursor on sidebar object list and column details to a pointing hand icon (`ququ-ui`).

---

### Added (Docs)
- **Created Initial Specification & Design Documentation Suite (`Docs/`)**:
  - `SPECIFICATION.md`: Product requirements, non-functional requirements (fast startup & low memory), integrated OSqlEdit / OSqlGrid feature specs, table spec export, object DDL editing, and Phase 1–4 roadmap.
  - `GUI_DESIGN.md`: 2×2 split-pane layout, tab design, edit-state color coding, and shortcut list.
  - `ARCHITECTURE.md`: 7-crate Cargo Workspace structure, pure Rust Oracle (`oracle-rs`) + SQLite strategy, memory-efficient data structures, and async worker design.
  - `SETTINGS_DESIGN.md`: Standard Windows directory layout and `config.toml` / `connections.toml` / `window_state.json` schemas.
  - `DEVELOPMENT.md`: Dev environment setup, hybrid optimization build profile, and crate boundary rules.
  - `TESTING.md`: Per-crate testing strategy and performance measurement criteria.
  - `SECURITY.md`: Memory safety, non-persisted passwords, and production misoperation prevention policy.
  - `TODO.md`: Recorded all pre-implementation confirmations (Oracle pure Rust, Oracle+SQLite, phased `TextEdit` migration, initial scope, Windows-first).
