# QuQuSQL Multi-DBMS Architecture & Roadmap (PostgreSQL / MySQL / SQL Server)

This document defines the unified architecture and phased implementation roadmap for adding **PostgreSQL / MySQL (MariaDB) / SQL Server (MSSQL)** on top of the existing **SQLite / Oracle** foundation with consistent quality.

---

## 1. Core Principles (Invariants Across All DBMS)

Existing QuQuSQL design principles ([SPECIFICATION.md](./SPECIFICATION.md) / [ARCHITECTURE.md](./ARCHITECTURE.md) / [SECURITY.md](./SECURITY.md)) apply without exception to every newly added DBMS:

1. **Pure Rust Drivers & Single-Binary Distribution**
   - Eliminate external native client installation requirements (`libpq` / `libmysqlclient` / ODBC drivers, etc.) and standardize TLS on `rustls`.
2. **Zero Password Storage & Memory Zeroization**
   - Passwords are never saved into connection profiles (`connections.toml`); only per-connection `ConnectCredentials` entered at runtime are used.
3. **Strict Manual Transactions & Production Guards**
   - Never rely on `AUTOCOMMIT`; enforce explicit transaction management, uncommitted change tracking, exit guards, and Read-Only initial connections plus confirmation modals in `EnvironmentTier::Production` uniformly across all DBMS.
4. **Loosely Coupled Per-Crate Structure**
   - Implement the `ququ-db::DbSession` trait inside each dedicated DBMS crate and dispatch via `ququ-app::UnifiedDbFactory`, scaling the existing architecture cleanly.

---

## 2. Workspace Expansion & Candidate Drivers

```text
crates/
├── ququ-core        # DbType / SqlDialect / ConnectionProfile / CellValue (shared extensions)
├── ququ-sql         # dml_gen / bind / completion / lexer (dialect extensions)
├── ququ-db          # DbSession / DbWorker (existing traits preserved)
├── ququ-db-sqlite   # Existing: rusqlite (bundled)
├── ququ-db-oracle   # Existing: oracle-rs (Pure Rust)
├── ququ-db-postgres # New: tokio-postgres + tokio-postgres-rustls
├── ququ-db-mysql    # New: mysql_async (rustls feature)
├── ququ-db-mssql    # New: tiberius + tokio-util (rustls)
├── ququ-ui          # Dialect support in connection dialog, error-line jump & completion UI
└── ququ-app         # Add dispatch branches to UnifiedDbFactory
```

| DBMS                | New Crate          | Candidate Driver                           | Selection Rationale                                                                                                                                   |
| :------------------ | :----------------- | :----------------------------------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------- |
| **PostgreSQL**      | `ququ-db-postgres` | `tokio-postgres` + `tokio-postgres-rustls` | Pure Rust de facto standard. Rich support for safe query cancellation via `CancelToken` and type metadata.                                            |
| **MySQL / MariaDB** | `ququ-db-mysql`    | `mysql_async` (`rustls`)                   | Pure Rust with strong `tokio` integration; stable prepared statements, type conversions, and TLS.                                                     |
| **SQL Server**      | `ququ-db-mssql`    | `tiberius` + `tokio-util`                  | Pure Rust TDS protocol implementation. Supports SQL authentication, TLS encryption, and major types (`DECIMAL`/`DATETIME2`/`UNIQUEIDENTIFIER`, etc.). |

> [!NOTE]
> **Async Runtime Strategy**: Just like `ququ-db-oracle`, each async driver's `DbSession` implementation holds a lightweight `tokio::runtime::Runtime` (`new_current_thread`) internally and calls `block_on` synchronously from `DbWorker`'s dedicated worker thread. This keeps the `DbSession` trait synchronous and minimizes impact on existing code.

---

## 3. Common Foundation Refactoring Design (Phase 5-0 — Implemented)

Before implementing the 3 DBMS drivers, common foundation refactoring to eliminate duplicated branches and consolidate extension points in one place has been completed as Phase 5-0.

### 3.1 `ququ-core`: Expanding & Consolidating `DbType` / `SqlDialect` (Implemented)

- Added `Postgres` / `Mysql` / `Mssql` variants to `DbType` and `SqlDialect`.
- Consolidated the `DbType -> SqlDialect` conversions previously scattered across 3 places in `ququ-ui` (`dialogs/login.rs` / `grid/` / `layout/`) into `DbType::to_dialect(self) -> SqlDialect` in `ququ-core`.
- Defined the following helper methods on `DbType` and replaced duplicated UI branches:
  - `DbType::all() -> &'static [Self]`
  - `DbType::label(self) -> &'static str`
  - `DbType::default_port(self) -> u16` (Oracle: `1521`, Postgres: `5432`, MySQL: `3306`, MSSQL: `1433`, SQLite: `0`)
  - `DbType::requires_password(self) -> bool` (`false` only for SQLite; `true` for all others)
  - `DbType::is_file_based(self) -> bool` (`true` only for SQLite)

### 3.2 `ququ-core`: Backward-Compatible Extension of `ConnectionProfile` (Implemented)

All added fields carry `#[serde(default)]` to preserve full compatibility with existing `connections.toml` files.

```rust
/// TLS / SSL connection mode (shared across PostgreSQL / MySQL / SQL Server)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SslMode {
    Disable,
    #[default]
    Prefer,
    Require,
}
```

Added fields on `ConnectionProfile` (implemented):
- `database: String` (Target DB name for PostgreSQL / MySQL / SQL Server, kept separate from Oracle `service_name` to prevent conversion bugs)
- `ssl_mode: SslMode` (TLS connection policy; defaults to `Prefer`)
- `trust_server_certificate: bool` (Opt-in flag for self-signed certificates in internal staging environments; defaults to `false`)
- `instance_name: String` (For SQL Server named instances; connects via `host:port` when omitted)

### 3.3 `ququ-core` / `ququ-sql`: Dialect Comparison Matrix (Implemented)

Extended `quote_identifier` / `format_sql_literal` (`ququ-core::export`) and `placeholder` / `build_row_where_clause` (`ququ-sql::dml_gen`) to cover the following dialect matrix:

| Item                      | SQLite           | Oracle                    | PostgreSQL                          | MySQL / MariaDB             | SQL Server (MSSQL)                                 |
| :------------------------ | :--------------- | :------------------------ | :---------------------------------- | :-------------------------- | :------------------------------------------------- |
| **Identifier Quoting**    | `"name"` (`""`)  | `"name"` (`""`)           | `"name"` (`""`)                     | `` `name` `` (```` `` ````) | `[name]` (`]]`)                                    |
| **DML Placeholders**      | `?1`, `?2`       | `:1`, `:2`                | `$1`, `$2`                          | `?`, `?` (positional)       | `@P1`, `@P2`                                       |
| **Binary Literals**       | `X'...'`         | `HEXTORAW('...')`         | `E'\\x...'` / `decode('...','hex')` | `X'...'`                    | `0x...`                                            |
| **Grid Edit Row Key**     | `rowid` / PK     | `ROWID` / PK              | `ctid` (preferred) / PK             | PK required (else RO)       | PK required (else RO)                              |
| **Create SAVEPOINT**      | `SAVEPOINT sp`   | `SAVEPOINT sp`            | `SAVEPOINT sp`                      | `SAVEPOINT sp`              | `SAVE TRANSACTION sp`                              |
| **Rollback SAVEPOINT**    | `ROLLBACK TO sp` | `ROLLBACK TO sp`          | `ROLLBACK TO SAVEPOINT sp`          | `ROLLBACK TO SAVEPOINT sp`  | `ROLLBACK TRANSACTION sp`                          |
| **Row Limit (Grid Load)** | `LIMIT n`        | `FETCH FIRST n ROWS ONLY` | `LIMIT n`                           | `LIMIT n`                   | `TOP (n)` / `OFFSET 0 ROWS FETCH NEXT n ROWS ONLY` |

### 3.4 `ququ-ui`: Extending Connection Dialog & Error Line Jump (Implemented)

- **Connection Dialog (`dialogs/login.rs`)**:
  - Implemented automatic default port filling when switching `DbType` (if unedited).
  - Implemented dynamic form switching for SQLite (file picker), Oracle (Direct / TNS), and PostgreSQL / MySQL / SQL Server (host, port, DB name, username, SSL mode, trust self-signed cert).
- **Error Line Jump (`layout/bottom_panes.rs`)**:
  - Added error message patterns for PostgreSQL (`LINE 3:` / `Position: 42`), MySQL (`at line 3`), and SQL Server (`Line 3`) to the existing extraction parser.

---

## 4. Per-DBMS Detailed Design & Specific Caveats

### 4.1 PostgreSQL (`crates/ququ-db-postgres`)

- **Transactions & Error Recovery (Critical Caveat)**:
  - In PostgreSQL, any single SQL error inside a transaction puts the entire transaction into an **aborted state**, causing all subsequent queries to fail until `ROLLBACK`.
  - **Mitigation**: Wrap `execute_dml` / `execute_ddl` / `apply_dml_batch` by issuing `SAVEPOINT ququ_stmt` immediately beforehand; on error, run `ROLLBACK TO SAVEPOINT ququ_stmt` → `RELEASE SAVEPOINT ququ_stmt` so prior uncommitted work is preserved safely.
- **Query Cancellation**: Wire `client.cancel_token()` into `DbSession::cancel_handle` for instant server-side cancellation via `Esc` / Stop button.
- **Metadata Retrieval**:
  - `list_owners`: `pg_namespace` (excluding `pg_toast` / `pg_temp_*`)
  - `list_objects`: `pg_class` + `pg_namespace` + `pg_description` (tables, views, materialized views, sequences, functions)
  - `list_columns`: `pg_attribute` + `pg_attrdef` + `pg_description` (automatically marks generated columns `attgenerated != ''` as `editable = false`)
  - `list_indexes` / `list_constraints` / `list_referencing_constraints` / `list_triggers` / `list_privileges`: `pg_index` / `pg_constraint` / `pg_trigger` / `information_schema.role_table_grants`
  - `get_ddl`: Reconstruct table DDL from `pg_catalog` metadata; use `pg_get_viewdef()` for views and `pg_get_functiondef()` for functions.
  - `explain_plan`: `EXPLAIN (FORMAT TEXT) <sql>` (omits `ANALYZE` to avoid actual execution).
- **OSqlGrid Direct Editing**:
  - Use `RowKey::PrimaryKey` for tables with a PK, and `ctid::text` as `RowKey::RowId` for physical tables without a PK (`WHERE ctid = $n::tid`).

### 4.2 MySQL / MariaDB (`crates/ququ-db-mysql`)

- **Transactions (Critical Caveat)**:
  - Execute `SET autocommit = 0` immediately upon connecting to enforce manual transactions.
  - In MySQL, DDL statements (`CREATE` / `ALTER` / `DROP` / `TRUNCATE`, etc.) trigger an **implicit COMMIT**. When executing DDL with uncommitted changes, warn the user in the confirmation dialog: `"In MySQL, executing DDL automatically commits uncommitted changes."`
- **Query Cancellation**: Capture `SELECT CONNECTION_ID()` on connect and issue `KILL QUERY <conn_id>` on a separate session (same credentials) when `cancel_handle` fires (initial rollout sets fetch-abort flag first, followed by `KILL QUERY`).
- **Metadata Retrieval**:
  - `list_owners`: `SHOW DATABASES` / `information_schema.SCHEMATA`
  - `list_objects`: `information_schema.TABLES` / `VIEWS` / `ROUTINES`
  - `list_columns`: `information_schema.COLUMNS` (columns with `GENERATED` in `EXTRA` get `editable = false`)
  - `list_indexes` / `list_constraints` / `list_referencing_constraints` / `list_triggers`: `information_schema.STATISTICS` / `TABLE_CONSTRAINTS` / `KEY_COLUMN_USAGE` / `TRIGGERS`
  - `get_ddl`: `SHOW CREATE TABLE` / `SHOW CREATE VIEW` / `SHOW CREATE PROCEDURE` (retrieves accurate native MySQL DDL directly)
  - `explain_plan`: `EXPLAIN FORMAT=TREE <sql>` (falls back to standard `EXPLAIN <sql>` on older versions or MariaDB)
- **OSqlGrid Direct Editing**:
  - Because MySQL has no externally addressable `ROWID`, use **Primary Key (or NOT NULL unique key) as `RowKey::PrimaryKey`**. Tables without a primary key are safely treated as read-only to prevent unintended multi-row updates.

### 4.3 SQL Server (`crates/ququ-db-mssql`)

- **Transactions (Critical Caveat)**:
  - Execute `SET IMPLICIT_TRANSACTIONS ON` immediately on connect to enforce manual transactions (`@@TRANCOUNT > 0` accurately detects uncommitted state).
  - Use T-SQL-specific `SAVE TRANSACTION <name>` / `ROLLBACK TRANSACTION <name>` instead of standard SQL `SAVEPOINT`.
- **Metadata Retrieval**:
  - `list_owners`: `sys.schemas` (excluding or sorting system schemas last)
  - `list_objects`: `sys.objects` + `sys.extended_properties` (supports `MS_Description` comments)
  - `list_columns`: `sys.columns` + `sys.types` + `sys.computed_columns` (detects `is_computed = 1` and `is_identity = 1` for editability)
  - `list_indexes` / `list_constraints` / `list_referencing_constraints` / `list_triggers`: `sys.indexes` / `sys.key_constraints` / `sys.foreign_keys` / `sys.triggers`
  - `get_ddl`: `OBJECT_DEFINITION(object_id)` for views/procedures/functions/triggers; reconstruct `CREATE TABLE` from `sys.*` metadata for tables.
  - `explain_plan`: `SET SHOWPLAN_TEXT ON` → target SQL → `SET SHOWPLAN_TEXT OFF` (runs in separate batches to obtain the plan without mutating data).
- **OSqlGrid Direct Editing**:
  - Uses `RowKey::PrimaryKey` (tables without PK are read-only), with `@P1`, `@P2`, ... placeholders.

---

## 5. Phased Implementation Roadmap

Each phase requires passing both "unit tests (mocks, dialects, DML generation)" and "live smoke tests against local Docker containers (`#[ignore]` integration tests)".

### Phase 5-0: Multi-DBMS Common Foundation (Completed)
- [x] `ququ-core`: Add `Postgres` / `Mysql` / `Mssql` to `DbType` / `SqlDialect`, and consolidate `to_dialect()` / `default_port()` / `requires_password()`
- [x] `ququ-core`: Add `database` / `ssl_mode` / `trust_server_certificate` / `instance_name` to `ConnectionProfile` in a backward-compatible manner
- [x] `ququ-core` / `ququ-sql`: Add 5-dialect support + unit tests for `quote_identifier` / `format_sql_literal` / `dml_gen` (placeholders, `ctid`, PK)
- [x] `ququ-ui`: Add dynamic form switching in connection dialog and 5-dialect support in error line extraction parser

### Phase 5-1: PostgreSQL Support (Recommended 1st — Est: Medium)
> **Why first**: Clean `pg_catalog` structure, `ctid`-based row editing, `CancelToken` cancellation, and `SAVEPOINT` syntax align best with QuQuSQL's existing architecture.
- [ ] Create `crates/ququ-db-postgres` crate & implement all `DbSession` methods
- [ ] Error-time transaction protection via `SAVEPOINT` & `CancelToken` cancellation
- [ ] Add connection dispatch in `ququ-app::UnifiedDbFactory`
- [ ] Live smoke tests via Docker PostgreSQL (connect, SELECT, grid edit, ROLLBACK, DDL, Explain, DB Grep)

### Phase 5-2: MySQL / MariaDB Support (2nd — Est: Medium)
- [ ] Create `crates/ququ-db-mysql` crate & implement all `DbSession` methods
- [ ] `SET autocommit = 0` management, DDL implicit commit warning, DDL retrieval via `SHOW CREATE`
- [ ] `EXPLAIN FORMAT=TREE` (with fallback), PK-based direct editing, DB Grep
- [ ] Live smoke tests via Docker MySQL 8 / MariaDB

### Phase 5-3: SQL Server (MSSQL) Support (3rd — Est: Medium–Large)
- [ ] Create `crates/ququ-db-mssql` crate (`tiberius`) & implement all `DbSession` methods
- [ ] `SET IMPLICIT_TRANSACTIONS ON`, `SAVE TRANSACTION`, `@P1` binding, `[...]` quoting
- [ ] `sys.*` metadata (including `MS_Description`), `OBJECT_DEFINITION` / table DDL reconstruction, `SHOWPLAN_TEXT`
- [ ] Live smoke tests via Docker SQL Server (Linux container)

### Phase 5-4: Cross-Cutting Polish (Est: Small)
- [ ] Add DBMS-specific keywords & functions (`LIMIT`, `ILIKE`, `RETURNING`, `TOP`, `ISNULL`, `IFNULL`, etc.) to `ququ-sql` completion & syntax highlighting
- [ ] Update supported DBMS descriptions in `Docs/en/SPECIFICATION.md`, `Docs/en/ARCHITECTURE.md`, and `README.md` (plus Japanese `Docs/ja/` and `README_JA.md`)
