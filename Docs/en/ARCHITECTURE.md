# QuQuSQL Architecture & Multi-Crate Design

## 1. Why a Multi-Crate Architecture?

Rather than a single monolithic crate, QuQuSQL adopts a **Cargo Workspace multi-crate architecture**:

1. **Faster Incremental Builds**: Tweaking UI (`egui`) components does not require recompiling heavy DB drivers or SQL parsers.
2. **Strict Separation of Concerns (Performance Guarantee)**: Because `egui` is an immediate-mode GUI, mixing raw data storage or DB connection logic into the UI crate inflates per-frame rendering costs. Core data structures and the UI rendering layer are strictly separated across crate boundaries.
3. **Binary & Memory Optimization via Feature Flags**: Allows building with only the required DBMS drivers enabled, keeping startup time and footprint minimal.
4. **Headless Unit Testing**: Enables fast unit tests for SQL splitting, completion, diff `UPDATE` generation, and CSV parsing at the `ququ-core` / `ququ-sql` / `ququ-db` level without launching any GUI.

---

## 2. Cargo Workspace Crate Structure

```text
QuQuSQL/
├── Cargo.toml                  # Workspace definition, shared dependencies & release profile
├── Docs/                       # Design documents & specifications
└── crates/
    ├── ququ-core/              # Domain models, low-memory data structures, config & I/O
    ├── ququ-sql/               # SQL lexer/parser, highlighting, completion, formatting, diff DML gen
    ├── ququ-db/                # DB abstraction traits, async worker & session management
    ├── ququ-db-sqlite/         # SQLite driver implementation (rusqlite)
    ├── ququ-db-oracle/         # Oracle driver implementation (Pure Rust: oracle-rs)
    ├── ququ-ui/                # egui UI components (editor, virtual grid, browser)
    └── ququ-app/               # Binary entrypoint (eframe startup & state orchestration)
```

### Crate Dependency Diagram

```mermaid
graph TD
    APP["ququ-app (Binary / eframe)"]
    UI["ququ-ui (egui Components)"]
    DB["ququ-db (Driver Trait & Async Worker)"]
    ORA["ququ-db-oracle"]
    SQLITE["ququ-db-sqlite"]
    SQL["ququ-sql (Lexer / Parser / Formatter / DML Gen)"]
    CORE["ququ-core (Compact Data / Config / Export)"]

    APP --> UI
    APP --> DB
    APP --> ORA
    APP --> SQLITE
    APP --> CORE

    UI --> CORE
    UI --> SQL

    DB --> SQL
    DB --> CORE
    ORA --> DB
    ORA --> CORE
    SQLITE --> DB
    SQLITE --> CORE

    SQL --> CORE
```

> [!IMPORTANT]
> `ququ-ui` never depends directly on `ququ-db`. It uses a **unidirectional data flow** where UI emits actions (`AppAction`), and `ququ-app` bridges them to the async worker (`ququ-db`) before passing resulting data (`ququ-core` types) back to the UI. This structurally prevents UI thread blocking.

---

## 3. Detailed Crate Responsibilities

### 3.1 `ququ-core`
- **Low-Memory Result Set (`ResultSet`)**:
  - Heavy per-row structures like `Vec<HashMap<String, String>>` are **strictly prohibited**.
  - Stores column metadata (`Vec<ColumnMeta>`) once, while cell values are stored in a **flat 1D array `Vec<CellValue>`** (`index = row * col_count + col`) or columnar chunks, minimizing pointer overhead and heap fragmentation.
- **Compact Cell Type (`CellValue`)**:
  - Represented as `Null`, `Bool(bool)`, `Int(i64)`, `Float(f64)`, `Decimal(CompactString)`, `Text(CompactString)`, `DateTime(CompactString)`, `Bytes(Arc<[u8]>)`.
  - **Oracle `NUMBER` Precision Guarantee**: Stored strictly as `Decimal(CompactString)` so 16+ digit numeric IDs or monetary figures are never rounded by `f64`.
  - **Oracle `DATE` / `TIMESTAMP` Display**: Converted to ISO format (e.g. `YYYY-MM-DD HH:MM:SS`) and stored as `DateTime(CompactString)`.
  - Strings of 24 bytes or less are stored inline (via the `compact_str` crate), drastically cutting heap allocations when fetching large result sets.
- **Grid Diff Model (`GridPatch` / `RowEditState`)**:
  - The base `ResultSet` remains immutable or shared by reference, while edits are tracked solely in sparse structures (`(row_idx, col_idx) -> CellValue`, appended row list, deleted row set). Editing 3 cells out of 100,000 rows consumes only a few kilobytes of extra memory.
- **Encoding & Export**:
  - Fast auto-detection and conversion for Shift_JIS / EUC-JP / UTF-8 via `encoding_rs`.
  - Streaming read/write for CSV / TSV (RFC 4180 + Excel-compatible newline escaping).
  - **Table Specification Generator**: Generates Excel (`.xlsx`) specification workbooks via a **custom Pure Rust `.xlsx` generator (`ququ-core::spec_export`)** with zero external spreadsheet/ZIP dependencies, alongside Markdown (`.md`), CSV, and HTML specs at high speed from multi-table metadata (columns, indexes, constraints, comments).
- **Connection Profiles & Settings**:
  - Lightweight TOML persistence, environment accent color definitions, and `tnsnames.ora` parser.

### 3.2 `ququ-sql`
- **Fast SQL Lexer (Incremental Support)**:
  - Lightweight tokenizer for syntax highlighting. Maintains per-line state caches (e.g., multi-line `/* ... */` comment continuation) so even large SQL files tokenize and render only visible lines on screen.
- **Statement Splitter**:
  - Accurately recognizes string literals, comments, and PL/SQL blocks (`BEGIN ... END;` / `/` delimiters) to extract the single statement at cursor or split scripts for sequential execution.
- **Bind Variable Extraction**:
  - Accurately extracts `:name` placeholders outside string literals and comments.
- **Context Completion Engine**:
  - Performs lightweight analysis of tokens around the cursor and table/alias mappings in `FROM` / `JOIN` clauses, matching against `SchemaCache` to return completion candidates in $O(1)$ to $O(\log N)$ time.
- **Safe Diff DML Generator**:
  - Generates parameterized `UPDATE` / `INSERT` / `DELETE` statements updating **only modified columns**, along with preview SQL strings, from `GridPatch` and table metadata (Primary Key or `ROWID` / `ctid`).
- **SQL Formatter**:
  - Lightweight custom or `sqlformat`-based SQL formatting.

### 3.3 `ququ-db` and Driver Crates
- **Unified Trait Design**:
  - `DbSessionFactory`: Unified factory trait for establishing connections and constructing concrete sessions.
  - `DbSession`: Query execution (streaming/chunked fetch), cancel handles, transaction control (`commit` / `rollback`), and metadata retrieval (schemas, objects, columns, indexes, constraints, triggers, privileges, and **DDL retrieval**).
    - Oracle DDL retrieval prioritizes `DBMS_METADATA.GET_DDL` and includes a fallback reconstructing DDL from dictionary views on insufficient privilege errors. SQLite queries `sqlite_master`.
- **Asynchronous Execution Worker (Non-Blocking UI)**:
  - Holds the DB session on a dedicated worker thread completely separate from the UI thread.
  - Communicates `DbCommand` / `DbEvent` messages over `crossbeam-channel`, invoking `egui::Context::request_repaint()` only when events arrive.
  - `DbEvent::QueryFinished` carries `is_ddl: bool` so successful DDL execution automatically reloads the object list if the sidebar is visible.
  - Issues driver-specific cancellation handles (such as SQLite `InterruptHandle` and Oracle batch interruption) from a separate thread when cancellation is requested.
- **Oracle Driver Strategy (`ququ-db-oracle`) — Finalized as Pure Rust**:
  - Adopts **`oracle-rs`**, yielding a single-binary architecture completely free of external Oracle Instant Client (OCI/ODPI-C DLL) dependencies.
  - Native `tokio`-based async communication prevents blocking the UI thread while delivering fast startup and low memory usage.
  - `tnsnames.ora` is parsed by `ququ-core` to resolve TNS aliases into `host / port / service_name (SID)` and passed to `oracle-rs` `Config`.
  - Preserving the `DbSessionFactory` / `DbSession` trait boundary ensures any alternative backend needed in the future can be swapped in without impacting UI or core layers.

### 3.4 `ququ-ui`
- **Fast SQL Editor Widget (Phased Migration Approach)**:
  - **Current Implementation**: Built on `egui::TextEdit` + custom `Layouter` (syntax highlighting), providing custom syntax/bracket/current-line highlights, column ruler, invisible character visualization, `Alt + Shift + Arrow` rectangular selection, and smooth Japanese IME input.
  - **Future Candidate**: Migrating to a **custom editor backed by `ropey` (Rope data structure)** remains a future candidate for ultra-large SQL files (tens of thousands of lines+) and mouse `Alt + Drag` box selection, caching `Galley` objects only for visible lines to maintain 60 FPS.
  - Supports OS IME candidate window positioning (`winit` `Ime::Preedit` / `Ime::Commit`).
- **Ultra-Fast Virtual Grid Widget (OSqlGrid Core)**:
  - Full virtual scrolling with fixed row height (renders only the 30–50 visible rows × visible columns).
  - Eliminates per-frame `String` heap allocations inside the render loop (relying on stack buffers and cached string slices).
  - Native implementation of cell selection, range selection, keyboard navigation, inline editing, and diff color-coding.
- **Object Browser & Details Pane**:
  - Assigns unique `id_salt` values to each pane's `egui::UiBuilder` to prevent widget ID collisions across internal `TableBuilder` instances.
  - Displays a pointing-hand cursor (`PointingHand`) on hover and provides `Get DDL` and `Insert All-Column SELECT` from the right-click context menu.
- **Auto-Update UI (`common_lib`)**:
  - Uses `common_lib` (`auto_update` / `egui` features) to provide the update confirmation dialog, the menu-bar notification badge, and the Updates tab in the settings dialog.

### 3.5 `ququ-app`
- Lightweight, fast native window startup and event-loop management via `eframe` (rendering backend: **`glow` / OpenGL**).
- **1 Window = 1 DB Session** model ensuring consistent connection and transaction state across all tabs.
- Version info is never hardcoded; `env!("CARGO_PKG_VERSION")` (inherited from root `Cargo.toml`) is dynamically read and passed to the UI.
- Adopts **`mimalloc`** as the global allocator to minimize allocation latency and memory fragmentation during GUI rendering and large result-set processing.
- Fast persistence and restoration of window size, pane split ratios, open tabs, and connection history.
- Orchestrates background automatic update checks and update installation flows via `common_lib`.

---

## 4. Technical Strategies for Fast Startup & Low Memory

| Challenge                                       | Solution                                                                                                                                                                                                            | Effect                                                     |
| :---------------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | :--------------------------------------------------------- |
| **Startup delay & binary bloat from CJK fonts** | On Windows, asynchronously/lazily load system Japanese fonts (`BIZ UDGothic` / `Meiryo UI` / `Consolas`, etc.) from file paths (with a lightweight subset fallback). Avoid `include_bytes!` of huge Noto CJK fonts. | Startup in the ~200 ms range; binary size kept to a few MB |
| **Immediate-mode GUI CPU consumption**          | Preserve `eframe`'s default event-driven mode and avoid unnecessary animations or spurious `request_repaint()` calls.                                                                                               | 0% CPU usage at idle                                       |
| **Memory explosion on large datasets**          | ① Flat `Vec<CellValue>` + `CompactString` ② Default fetch limit (e.g., initial 1,000 rows + Fetch More on scroll or Fetch All) ③ Sparse storage of edit diffs only                                                  | Low memory and instant response even with 100k rows        |
| **GPU texture atlas bloat**                     | Limit font size variants (unified scale across UI, editor, and grid) and avoid keeping unnecessary custom textures resident.                                                                                        | Stable VRAM / RAM footprint                                |
| **Release binary optimization**                 | Configure `lto = "thin"`, `codegen-units = 1`, `strip = true`, `opt-level = 3` under `[profile.release]` in `Cargo.toml`.                                                                                           | Maximum execution speed and lean binary size               |

---

## 5. Finalized Core Technical Decisions

1. **Supported DBMS (Finalized)**: Current driver implementations cover two families: **Oracle + SQLite** (common foundation for PostgreSQL / MySQL / SQL Server is complete in Phase 5-0, with driver implementations planned for Phase 5-1+; see [MULTI_DBMS_ROADMAP.md](./MULTI_DBMS_ROADMAP.md)).
2. **Oracle Connectivity (Finalized)**: **Pure Rust (`oracle-rs`)** — single-binary architecture without Instant Client.
3. **Editor Implementation Approach (Finalized)**: **Phased migration from `egui::TextEdit`** (currently implemented with `egui::TextEdit` + custom `Layouter`, custom highlights, and rectangular selection; a custom `ropey`-backed editor for huge files remains a future candidate).
4. **Initial Scope Boundaries (Finalized)**: PL/SQL support and macros excluded initially; per-connection password prompt; UTF-8 default encoding; indented-text Explain Plan.
5. **Target OS (Finalized)**: Start with **Windows 10 / 11 (x86_64)**.
6. **Session, Rendering & Data Rules (Finalized)**: **1 Window = 1 Connection** (OSqlEdit model), **`glow`** rendering backend, **semicolon `;`** SQL delimiter, **1,000-row** initial fetch limit, **ISO format** for `DATE`, and **exact preservation (`Decimal(CompactString)`)** for `NUMBER` (see [TODO.md](./TODO.md) for details).
