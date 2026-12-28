# QuQuSQL: Testing Policy & Plan (TESTING)

This document defines the testing strategy, per-crate unit and integration tests, and performance/memory efficiency verification criteria for `QuQuSQL`.

---

## 1. Testing Strategy

The architecture enables fast, headless automated testing of core data structures, SQL parsing, worker control, SQLite execution, and UI utilities without launching the GUI (`egui`).

### Test Coverage by Crate

| Crate                | Test Type               | Key Verification Items                                                                                                                                                                                                                                                                                                                                                                                                               |
| :------------------- | :---------------------- | :----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **`ququ-core`**      | Unit + Doctest          | Flat-array access & concatenation of `ResultSet`, `CellValue` (high-precision `Decimal` preservation, `write_display_into`, `Bytes`), `ObjectType::from_db_str`, `EnvironmentTier` presets, `ConnectionProfile` (non-serialized passwords, `display_target`), `tnsnames.ora` parser, **`GridPatch` (Undo/Redo, row add/duplicate/delete), `SelectionStats` aggregation, `parse_tsv` (Excel-quoted newlines), CSV/TSV/INSERT export** |
| **`ququ-sql`**       | Unit + Doctest          | Tokenizer (bind variables, escaped strings, Japanese identifiers), SQL statement splitting (ignoring `;` inside strings/comments, optional trailing semicolon), cursor position extraction, `StatementKind` detection, `UPDATE` / `DELETE` without `WHERE` clause detection, **`generate_grid_dml` (SQLite `?n` / Oracle `CHARTOROWID(:n)` minimal-column UPDATE, DELETE, and INSERT generation)**                                   |
| **`ququ-db`**        | Integration (Mock)      | Asynchronous `DbWorker` tests using mock `DbSession` (rejecting DML/DDL/COMMIT/`ApplyGridDml` when `allow_write = false`, returning `is_ddl = true` on DDL, `LoadDdl` / `ApplyGridDml` coordination)                                                                                                                                                                                                                                 |
| **`ququ-db-sqlite`** | Integration Tests       | Query execution against in-memory SQLite, 1,000-row fetch cap & fetch-more, metadata retrieval, DDL retrieval (`sqlite_master`), manual transactions (Commit / Rollback restoration), full data type round-trip, **`load_table_for_edit` (WHERE/ORDER BY, `rowid` retrieval) and batch apply via `SAVEPOINT ququ_grid_apply` / rollback on error**                                                                                   |
| **`ququ-db-oracle`** | Unit + Live Integration | `oracle-rs` Direct / `tnsnames.ora` config resolution & validation, Oracle `Value` conversion (exact preservation of 25-digit `NUMBER`, ISO datetime, `Null`, **`cell_to_oracle_value` bind value conversion**). Live DB connection tests are marked `#[ignore]` and run only when connection env vars are provided                                                                                                                  |
| **`ququ-ui`**        | Unit Tests              | Find & replace logic (case sensitivity, regex, Japanese character offset line/column mapping), TSV export (Excel-compatible escaping, NULL representation), full-column `SELECT` formatting, `parse_hex_color` fallback                                                                                                                                                                                                              |

---

## 2. Test & Documentation Verification Commands

```powershell
# 1. Run all workspace unit/integration tests + doctests (self-contained, no external DB required)
cargo test --workspace --all-targets
cargo test --workspace --doc

# 2. Test a specific crate
cargo test -p ququ-core
cargo test -p ququ-sql
cargo test -p ququ-db
cargo test -p ququ-db-sqlite
cargo test -p ququ-ui

# 3. Oracle live integration tests (only when connection info is provided via environment variables)
cargo test -p ququ-db-oracle -- --ignored --nocapture

# 4. Clippy static analysis & RustDoc build verification (CI-aligned: zero warnings)
cargo clippy --workspace --all-targets -- -D warnings
$env:RUSTDOCFLAGS="-D warnings"; cargo doc --workspace --no-deps --document-private-items
```

---

## 3. Performance & Memory Efficiency Verification Criteria

At the completion of each phase, measure the following using a `--release` build to confirm that non-functional requirements ([SPECIFICATION.md](./SPECIFICATION.md)) are satisfied:

1. **Cold Start Time**: From launch to initial main window render within **500 ms** (target: 200 ms).
2. **Idle Resource Usage**: Under **30–50 MB memory** and **0% CPU usage** in Task Manager.
3. **Large Data Benchmark**: Generate and fetch **100,000 rows × 20 columns** in in-memory SQLite, confirming smooth **60 FPS** scrolling and **memory usage under 150 MB**.
4. **Batch Table Specification Export**: Verify that `.xlsx` / `.md` generation for 50 selected tables completes within a few seconds.
