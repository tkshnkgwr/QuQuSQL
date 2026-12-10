# QuQuSQL Product Requirements & Feature Specification

## 1. Product Concept

**QuQuSQL** is a desktop SQL client built with Rust + `egui`, designed with "stress-free daily usability" as its top priority for database development, operations, and data maintenance.

- **Snappiness of OSqlEdit** (instant startup, fast completion & execution, explain plan, object browser)
- **Editing Power of OSqlGrid** (Excel-like table editing, minimal-diff `UPDATE`, `ROWID` support, clipboard friendliness)
- **Native Rust Performance** (low memory and instant responsiveness distinct from Electron / JVM tools)

### 1.1 Scope Boundaries (Non-Goals / Future Backlog)

To prevent feature bloat common in "kitchen-sink" DB tools (which degrades startup speed and increases memory usage), clear boundaries are established.

- **Non-Goals (Out of Scope)**:
  - **ER diagram drawing / data modeling tools**
  - **Complex schema comparison (Schema Diff), data synchronization, or migration tools**
  - BI chart rendering or GUI drag-and-drop visual query builders
- **Future Backlog (Excluded from Initial Phases)**:
  - **DB server monitoring dashboards** (session, lock, tablespace monitoring, etc.)
  - PL/SQL development support (`DBMS_OUTPUT`, compile errors, debugger, etc.)
  - Macro automation scripting
  - RDBMS support beyond Oracle / SQLite (Phase 5-0 common foundation complete; individual driver implementations planned for Phase 5-1+, see [MULTI_DBMS_ROADMAP.md](./MULTI_DBMS_ROADMAP.md))

---

## 2. Non-Functional Requirements (Performance & Quality Targets)

| Item                        | Target                                                   | Implementation Approach                                                                           |
| :-------------------------- | :------------------------------------------------------- | :------------------------------------------------------------------------------------------------ |
| **Cold Startup Time**       | **Within 500 ms** (target 200 ms to first window render) | Lazy initialization of fonts, settings, and DB drivers; lightweight native startup                |
| **Idle Memory Usage**       | **30–50 MB or less**                                     | Native Rust, optimized `egui` texture atlas, avoiding unnecessary caches                          |
| **Large Dataset Memory**    | **Under 150 MB for 100k rows × 20 cols**                 | Compact cell representation, string interning, chunked fetching (paging/fetch limit)              |
| **Grid Scroll Performance** | **Maintain 60 FPS** (smooth even at 100k+ rows)          | Full virtual scrolling with fixed row height (renders only visible rows)                          |
| **Idle CPU Usage**          | **0%**                                                   | Reactive redraw in `egui` (repaints only on user input or async events)                           |
| **UI Responsiveness**       | Zero UI freeze during long-running queries               | Complete separation of DB I/O into a dedicated async worker; instant cancel button                |
| **Safeguards**              | Prevent accidental production updates / auto-commits     | Per-connection accent colors & title prefixes, default manual commits, pre-apply SQL preview      |
| **Target OS**               | **Windows 10 / 11 (x86_64)** first                       | Native Windows fonts & `%APPDATA%` compliance (loosely coupled for future cross-platform support) |

---

## 3. Supported DBMS Strategy

QuQuSQL targets **Oracle Database** and **SQLite** (while abstracting internals behind driver traits to accommodate future DBMS expansion).

|          Priority          | DBMS                | Connection Method (Finalized) | Notes                                                                                                                                                                       |
| :------------------------: | :------------------ | :---------------------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Top Priority (Phase 1)** | **Oracle Database** | **Pure Rust (`oracle-rs`)**   | Single-binary distribution without Instant Client. Supports custom `tnsnames.ora` parser, `ROWID`, `DBMS_XPLAN`, and comment retrieval (`DBMS_OUTPUT` is in future backlog) |
|   **Priority (Phase 1)**   | **SQLite**          | `rusqlite` (`bundled`)        | Bundled from the start for local testing, development verification, and lightweight data analysis with no external DB                                                       |

> [!NOTE]
> Oracle connectivity uses **Pure Rust (`oracle-rs`)**, eliminating Instant Client dependencies for a lightweight, fast single-executable distribution. Existing `tnsnames.ora` entries are resolved automatically by the parser in `ququ-core`.

---

## 4. Feature Specification: OSqlEdit-Equivalent Features (SQL Editor & Dev Support)

### 4.1 SQL Editor Features
- **Multi-Tab Editing**: Manage multiple SQL files in tabs. Displays unsaved markers (`*`), supports tab reordering and duplication.
- **Basic & Advanced Editing**:
  - Unlimited Undo / Redo
  - **Rectangular (Box) Selection** (`Alt + Drag` / `Alt + Shift + Arrow`)
  - Find & Replace (regex, case sensitivity, replace in selection, highlight all matches)
  - Comment / Uncomment toggle (`--` / `/* ... */`)
  - Bulk indent / outdent and case conversion
- **Visibility Aids**:
  - Line number gutter and top column ruler (tick marks every 10 columns)
  - **Whitespace & Newline Visualization** (half-width / full-width spaces, tabs, newline symbols)
  - SQL / PL/SQL syntax highlighting (keywords, strings, numbers, comments, bind variables, functions)
  - Matching bracket highlighting and current line highlighting
- **File I/O**:
  - Default character encoding for new files is **UTF-8**.
  - Auto-detection and conversion on save (UTF-8 / UTF-8 BOM / Shift_JIS (CP932) / EUC-JP).
  - Line ending detection and conversion (CRLF / LF / CR).
- **SQL Formatter**:
  - Auto-format selected or full SQL using readable indentation and line-break rules.

### 4.2 Input Assistance & Code Completion
- **Keyword Completion**: Incremental completion for SQL reserved words and built-in functions.
- **Context-Aware Completion**:
  - Suggests table names, view names, and synonyms (with comments) after `FROM` / `JOIN` clauses.
  - Resolves table aliases and suggests column lists (with comments) when typing `alias.`.
- **Parameter Hints**: Displays function/procedure argument lists and types in a popup (`Ctrl + Shift + Space`).

### 4.3 SQL Execution, Verification & History
- **Flexible Execution Modes**:
  - Execute single statement at cursor (`Ctrl + Enter` / `F5`) — detects statement boundaries by **semicolon `;`** (ignoring `;` inside string literals and comments)
  - Execute selected text only
  - Sequential execution of entire script (configurable stop-on-error or continue-on-error)
  - Cancel running query (`Esc` or Stop button)
- **Fetch Control & Data Type Formatting Rules**:
  - **Initial Fetch Limit**: Pauses at **1,000 rows** by default to prevent memory exhaustion (UI provides "Fetch More" and "Fetch All"; limit is configurable).
  - **`DATE` / `TIMESTAMP` Display**: Defaults to **ISO format (`YYYY-MM-DD HH:MM:SS`)** (configurable).
  - **`NUMBER` Precision Guarantee**: Internally preserved as **exact string representation (or Decimal)** to prevent floating-point rounding errors on 16+ digit numeric IDs or monetary values.
- **Bind Variable Support**:
  - Automatically detects `:var_name` placeholders and displays a value/type input dialog at execution time (remembers previous values).
  - Supports in-script commands (e.g. `!bind set var = val`).
- **Execution Plan (Explain Plan)**:
  - Retrieves execution plans for selected SQL and initially renders them in **indented text format** (cost & access paths similar to OSqlEdit; Oracle supports `EXPLAIN PLAN` and `DBMS_XPLAN`; tree-table format planned for future expansion).
- **Execution Log & History**:
  - Outputs timestamp, executed SQL, row count, elapsed time (ms), and error details (clickable line/column jump back to editor) to the log pane.
  - Auto-saves SQL execution history with search and reuse support.
  - Optional auto-saving of execution logs to file.

### 4.4 Transaction & Session Management
- **1 Window = 1 Connection (OSqlEdit Model)**: All tabs (SQL tabs and Grid tabs) inside a window share a single session and a single transaction. This guarantees a 1:1 match between window title/environment color and the target DB, preventing accidental production edits (launch separate windows to operate on multiple DBs simultaneously).
- **Default Manual Commit & Implicit Commit Prevention**: Strictly prevents unintended data persistence (enforces the absolute safeguard principles in [SECURITY.md](./SECURITY.md)).
  - The application never commits automatically outside explicit **Commit** / **Rollback** actions.
  - Pre-detects and warns when executing DDL with uncommitted DML (due to Oracle's implicit commit behavior).
  - Provides pre-execution confirmation guards for `UPDATE` / `DELETE` statements lacking a `WHERE` clause.
- Prompts a confirmation dialog when closing a window or disconnecting with uncommitted changes (default focus fixed on "Cancel").
- Session-level Read-Only mode (Read-Only connection option).

### 4.5 Object Browser, DB Search, Table Spec Export & DDL Editing
- **Object List (Top-Right Pane)**:
  - `owner` (schema) selector and `type` selector (`TABLE` / `VIEW` / `SYNONYM` / `INDEX` / `SEQUENCE` / `TRIGGER`, etc.).
  - Incremental `filter` + `clear` button.
  - 2-column display of physical object name and logical name (`COMMENTS`) with pointing-hand hover cursor.
  - Automatically refreshes the object list when executing DDL such as `CREATE TABLE` if the sidebar is visible.
  - **Multi-Selection Support** (`Ctrl + Click` / `Shift + Click` / Select All Filtered, Phase 3).
  - Double-click or right-click menu: "Insert Name to Editor", "Insert SELECT Statement", "**Insert SELECT Statement (All Columns)**", "**Get DDL (Paste to Editor)**", "Open in Grid", and "**Export Table Specification**".
- **Object Details (Bottom-Right Pane)**:
  - Sub-tabs: `Column` / `Index` / `Constraint` / `R_Constraint` / `Trigger` / `Privilege` / `DDL(Source)`.
  - `filter` + `clear` button for filtering columns.
  - `Column` tab displays column name, data type, length, nullability (`Y`/`N`), and comments.
  - `DDL(Source)` tab previews the target object's DDL and lets you open it in a new SQL editor tab for editing with one click.
- **Table Specification Export**:
  - Batch-exports table specification documents from one or multiple selected tables in the object list.
  - Exported details: physical & logical table names (comments), column definitions (physical name, logical name, data type, length, PK, NOT NULL, default value, comments), index definitions, and constraint definitions (PK / UK / FK / CHECK).
  - Output formats:
    - **Excel (`.xlsx`)**: Index sheet + per-table definition sheets (generated in Pure Rust without requiring Excel)
    - **Markdown (`.md`)**: Suitable for Git & doc sharing (single combined file or separate per-table files)
    - **CSV / HTML** (optional)
- **Object DDL Retrieval & Editing**:
  - Retrieves DDL for a selected object (table, view, index, sequence, synonym, etc.) and opens it in a new SQL editor tab for direct editing and execution.
  - Oracle prioritizes `DBMS_METADATA.GET_DDL` and falls back to reconstructing DDL from data dictionary views (`ALL_TAB_COLUMNS` / `ALL_CONSTRAINTS` / `ALL_INDEXES` / `ALL_VIEWS`, etc.) on insufficient privileges. SQLite reads from `sqlite_master`.
  - Displays confirmation dialogs for DDL execution or destructive changes in Production-tier connections.
- **In-DB Grep**:
  - Searches across source code (`USER_SOURCE` / `ALL_SOURCE`, etc.), table/column names, and comments.
- **PL/SQL Support (Oracle, Future Backlog)**:
  - Excluded from initial scope; `DBMS_OUTPUT` display, compile error line jump, and package source editing remain planned for future expansion.

### 4.6 Connection Management & SQL Library
- **Connection Profile Management (Environment-Linked Guards)**:
  - Saves connection lists (**per-connection password prompt** initially; profiles store only host, port, service name, username, environment tier, and visual settings; OS credential store integration may be considered later).
  - Automatic loading of Oracle `tnsnames.ora`.
  - **Explicit Environment Tier (Production / Staging / Development / Local)**: Selectable in login/profile dialogs; automatically switches UI indicators and safety behaviors (see [SECURITY.md](./SECURITY.md) and [GUI_DESIGN.md](./GUI_DESIGN.md)).
    - **Production**: **Persistent red warning banner** at the top of the window, default **Read-Only** connection, **mandatory confirmation dialogs on `COMMIT` / DML / DDL** (e.g., `"This is a Production environment. Are you sure you want to commit?"`, default focus fixed on Cancel).
    - **Staging**: Yellow/orange visual indicator and configurable confirmation dialogs.
    - **Development / Local**: Blue/green visual indicator for streamlined normal operations.
- **SQL Library**:
  - Quickly browse, insert, and execute template `.sql` files from a designated directory via a tree menu.

---

## 5. Feature Specification: OSqlGrid-Equivalent Features (Tabular Viewing & Direct Editing)

### 5.1 Seamless Launch & Data Retrieval
- Select a table from the object list and choose "Open in Grid", or switch directly from an editor `SELECT` result set into grid editing mode.
- **Filter / Sort Clauses (`WHERE` / `ORDER BY`)**:
  - Compact `WHERE` / `ORDER BY` input fields at the top of the grid for rapid re-querying.
  - History persistence and recall for frequently used filter clauses.
- **Editability Detection**:
  - Detects single tables and updatable views (`USER_UPDATABLE_COLUMNS`, etc.).
  - Even on tables without a primary key, internally preserves Oracle **`ROWID`** (or PostgreSQL `ctid`) to safely identify and edit individual rows.
  - Virtual columns are automatically treated as read-only.

### 5.2 Excel-Like Grid Navigation & Editing
- **Direct Cell Editing**:
  - Keyboard-centric fast navigation (Arrow keys, `Tab`, `Enter`, `Home`/`End`, `Ctrl+Arrow`).
  - Multi-cell range selection, row selection, and column selection.
  - Clear visual distinction between `NULL` and empty string `""` (italic muted `<NULL>` display) plus single-key `NULL` assignment.
- **Dedicated Data Editor Dialog**:
  - Popup editor for long text, multi-line strings, and CLOB/JSON/XML payloads.
  - Binary preview and file import/export for BLOB data.
- **Row Operations & Batch Transformations**:
  - Insert new rows (append at end, insert above/below current row), duplicate rows, and mark rows for deletion.
  - Bulk remove empty rows.
  - Batch transformations on selection: uppercase/lowercase conversion, full-width/half-width conversion, trim, and **sequential numbering fill**.
- **Advanced Clipboard Interop with Excel / CSV**:
  - Accurately parses TSV (tab-separated values) including multi-line cells (double-quote escaped).
  - Copy with headers / values only / as `INSERT` statements / as `IN (...)` clause.
  - **Single-cell copy → bulk paste into multi-cell selection**.
  - Multi-row × multi-column paste from Excel (with auto-append for overflowing rows).

### 5.3 Diff-Based Updates & Safety
- **Change Tracking & Visualization**:
  - Color-coded display for inserted rows (green), modified cells (yellow), and rows marked for deletion (red + strikethrough).
  - Per-cell Undo / Redo and revert changes.
- **Minimal `UPDATE` on Modified Columns Only**:
  - Generates `UPDATE` statements containing **only modified columns** in the `SET` clause, avoiding unintended touches on untouched columns (such as date or numeric precision fields).
- **Issued SQL Preview**:
  - Provides a preview dialog before applying changes to the DB so you can inspect and copy the exact `INSERT` / `UPDATE` / `DELETE` statements to be executed.
- **Transaction Integration**:
  - Applied changes remain pending inside the session transaction until confirmed via explicit **Commit** or discarded via **Rollback**.
  - Displays progress and a cancel button during large batch saves.

### 5.4 Grid Display, Analysis & Export
- **In-Memory Filter & Sort**:
  - Filter per column and sort ascending/descending across fetched data without re-querying the DB.
- **In-Grid Find & Highlight**:
  - Highlights matching cells and navigates to next/previous matches with `F3` / `Shift+F3`.
- **Real-Time Aggregation (Status Bar)**:
  - Instantly displays **selected cell count, numeric count, SUM, AVG, MIN, and MAX** for the current selection.
- **Display Customization**:
  - Auto-fit column width (double-click / fit all), Freeze Panes, and show/hide columns.
  - Toggle visibility of in-cell newlines and tabs.
  - **Transposed View (Single-Record Form View)**: Inspect and edit wide records vertically in a single column.
- **Export**:
  - CSV / TSV (configurable encoding, quoting, and headers), `INSERT` SQL statements, JSON, and Markdown tables.

---

## 6. Development Roadmap (Phased Plan)

Instead of implementing everything at once, features are built incrementally starting from a **"fast-to-ship, daily-usable core"**.

| Phase                                                     | Milestone                                 | Primary Scope                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| :-------------------------------------------------------- | :---------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Phase 1: MVP (Implemented)**                            | Reliable SQL execution & basic editing    | Multi-crate skeleton, 2×2 layout, Oracle (`oracle-rs`) & SQLite connectivity, **DML execution (`SELECT`/`INSERT`/`UPDATE`/`DELETE`) & Commit/Rollback**, **tier-based login, persistent Production warning banner & Cancel-focused confirmation**, basic SQL editor (line numbers, syntax highlighting, tabs, **Find & Replace**), execution log & virtual-scroll result grid (Fetch More / TSV copy), object browser (list, columns, filter, **auto-refresh on DDL**, **Get DDL**, **Insert All-Column SELECT**), **Help → About (`CARGO_PKG_VERSION` dynamic lookup)**           |
| **Phase 2: OSqlGrid Core (Implemented)**                  | Complete direct tabular editing           | `ROWID`/PK-based diff tracking (`GridPatch` + Undo/Redo), inline cell editing & row insert/duplicate/delete, minimal-column `UPDATE`/`DELETE`/`INSERT` generation & pre-apply SQL preview (`SAVEPOINT`-protected, no auto-commit), Commit/Rollback integration, `WHERE`/`ORDER BY` filtering, Excel-compatible TSV copy/paste, CSV/TSV/INSERT SQL export, real-time range aggregation (`SelectionStats`)                                                                                                                                                                           |
| **Phase 3: Advanced OSqlEdit (Implemented)**              | Maximize daily dev productivity           | `egui::TextEdit` + custom `Layouter`-based SQL editor enhancements (`Alt+Shift+Arrow` rectangular selection, column ruler, whitespace/newline visualization, current line & bracket highlighting; full migration to custom `ropey` editor remains a future candidate), context-aware completion & parameter hints, Explain Plan, bind variables, connection color coding, SQL formatter, SQL library, encoding conversion, **Batch Table Specification export (Pure Rust `.xlsx` / Markdown / CSV / HTML)**, **Object DDL editing in new tab**, execution history & auto-save logs |
| **Phase 4: Operations & Extensions (Implemented)**        | Expand advanced operational features      | In-DB Grep, transposed / single-record view mode, long text & LOB editor dialog (CLOB/JSON/XML & BLOB hex preview), virtual column & updatable view detection (`[RO]` protection), external color themes (`themes/*.toml`) & `[keymap]` customization (PL/SQL support & DB monitoring dashboard remain future backlog)                                                                                                                                                                                                                                                             |
| **Phase 5-0: Multi-DBMS Common Foundation (Implemented)** | Unified groundwork for multi-DBMS drivers | 5-dialect support for `DbType` / `SqlDialect`, backward-compatible `ConnectionProfile` extensions (`database` / `ssl_mode` / `trust_server_certificate` / `instance_name`), 5-dialect DML generation & identifier quoting, dynamic connection dialog switching & error-line jump extensions (PostgreSQL / MySQL / SQL Server driver crates planned for Phase 5-1+; see [MULTI_DBMS_ROADMAP.md](./MULTI_DBMS_ROADMAP.md))                                                                                                                                                           |
