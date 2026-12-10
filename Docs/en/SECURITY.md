# QuQuSQL: Security & Misoperation Prevention Policy (SECURITY)

This document defines the software security policy and design principles for `QuQuSQL` to prevent operational incidents in database administration (data leakage and accidental corruption of production data).

---

## 1. Memory Safety (Foundational Guarantee via Rust)

`QuQuSQL` is built primarily in pure Rust, structurally eliminating classic memory vulnerabilities through Rust's ownership model and type system:
- Buffer overflows / out-of-bounds memory access
- Use-After-Free / Double Free
- Data races across asynchronous operations

Additionally, adopting a pure Rust driver (`oracle-rs`) instead of C libraries (OCI / ODPI-C) for Oracle connectivity minimizes memory-safety risks associated with external native DLLs.

---

## 2. Secure Handling of Credentials

- **No Password Persistence (Initial Policy)**:
  - `connections.toml` stores only non-sensitive metadata such as host, port, service name, and username; **passwords are never persisted to disk, not even in plaintext** (prompted on each connection).
  - Password strings held in memory are promptly cleared (zeroized) immediately after establishing a connection.
  - If password saving is introduced in the future, it will exclusively target OS-protected storage such as Windows Credential Manager (DPAPI / Credential Manager).
- **Preventing Secret Leakage in Logs & History**:
  - Passwords and authentication tokens are never written to execution logs or crash logs.
- **Encrypted Communication**:
  - Supports TLS/SSL and Oracle Wallet connections (within the capabilities of `oracle-rs`).

---

## 3. SQL Injection & Production Misoperation Prevention

- **Strict Parameterized Queries**:
  - Differential grid updates (`INSERT` / `UPDATE` / `DELETE`) in OSqlGrid and bind-variable execution are **always sent to the DB as bind parameters**, never via string concatenation.
- **Manual Commit by Default**:
  - Auto-commit is disabled by default to prevent unintended data commits. A warning dialog is displayed when disconnecting or exiting with uncommitted changes remaining.
- **Production Environment Identification & Confirmation Guards (Tier-Linked)**:
  - An **environment tier (`Production` / `Staging` / `Development` / `Local`)** is explicitly specified in the connection profile registration and login screen.
  - Based on the selected tier, **visual indicators (warning banners, color schemes)** and **confirmation dialogs / operational constraints** switch automatically.

### Visual Identification & Safety Guards by Environment Tier (`EnvironmentTier`)

| Protection Item                                           | `Development` / `Local`                        | `Staging`                          | `Production`                                                                                                                                                |
| :-------------------------------------------------------- | :--------------------------------------------- | :--------------------------------- | :---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Separation in connection list (prevent misconnection)** | Blue/green badge `[Dev]` `[Local]`             | Yellow–orange badge `[Staging]`    | **Red-bordered dedicated section + `[Production]` badge** (optionally collapsed by default); connect button changes to `⚠ Connect to Production`            |
| **Visual cue after connecting**                           | Thin blue/green accent line                    | Yellow–orange accent + badge       | **Persistent red warning banner at top of window** (`⚠ Connected to Production`) + emphasized status bar                                                    |
| **Initial mode upon connection**                          | Normal (Read/Write)                            | Normal (Read-Only configurable)    | **Connects in Read-Only mode by default** (explicit unlock required for writes; configurable per profile)                                                   |
| **On `COMMIT` execution**                                 | Immediate execution                            | Confirmation dialog (configurable) | **Mandatory forced confirmation dialog** ("This is a Production environment. Are you sure you want to commit?" + uncommitted count; default focus = Cancel) |
| **Before DML execution**                                  | Warn only on `UPDATE`/`DELETE` without `WHERE` | Confirmation dialog (configurable) | **Mandatory pre-execution confirmation dialog** (displays summary of target SQL)                                                                            |
| **Before DDL execution**                                  | Warn only if uncommitted changes exist         | Mandatory confirmation dialog      | **Strict confirmation dialog required** (implicit-commit warning + default focus = Cancel)                                                                  |
| **On Grid Apply**                                         | SQL preview confirmation                       | SQL preview confirmation           | **Mandatory SQL preview confirmation with Production warning** (`SAVEPOINT`-protected)                                                                      |
| **Shortcut misoperation guard**                           | Standard behavior                              | Routed through confirmation dialog | **Single-key immediate confirm prohibited** (always routed through dialog; rapid `Enter` presses will not accidentally confirm)                             |

---

## 4. Absolute Safety Invariants Against Data Corruption & Accidental Commits

To prevent database corruption or unintended updates, the following safety invariants are strictly enforced throughout the implementation:

1. **Prohibit Implicit `COMMIT` from the Application**:
   - Connections always start in manual transaction mode; no code path in the application may issue a `COMMIT` except upon explicit user `Commit` action.
2. **Pre-Detection & Warning for Oracle DDL "Implicit Commit"**:
   - In Oracle, executing DDL such as `CREATE`, `ALTER`, `DROP`, or `TRUNCATE` triggers an implicit server-side `COMMIT`. If uncommitted DML exists when attempting to run DDL, a warning dialog must always request confirmation beforehand.
3. **Safe Default Focus on Exit / Disconnect Dialogs**:
   - In exit or disconnect confirmation dialogs shown when uncommitted changes exist, the default focus is locked to "Cancel (do not close)"—never "Commit and exit"—so an accidental `Enter` key press will not confirm.
4. **Pre-Execution Guard for `UPDATE` / `DELETE` Without `WHERE` Clause**:
   - When attempting to run an `UPDATE` or `DELETE` without a `WHERE` clause from the SQL editor, a confirmation dialog is shown regardless of environment tier to prevent accidental full-table updates/deletes (enabled unless explicitly disabled in settings).
5. **`SAVEPOINT` Protection & Affected Row Count Verification for Batch Grid Apply**:
   - Before applying grid edits, a `SAVEPOINT` is created, and each row's `UPDATE` / `DELETE` is verified to affect **strictly 1 row**. If any error or row count mismatch (0 rows or ≥ 2 rows) occurs mid-batch, `ROLLBACK TO SAVEPOINT` safely rolls back the entire Apply operation.
6. **Untouched Unmodified Columns & High-Precision Type Preservation**:
   - Grid `UPDATE` statements include only modified columns in the `SET` clause, preventing unintended rounding or formatting corruption of `DATE` or `NUMBER` (precisely preserved via `Decimal(CompactString)`).
7. **Phased Live Verification**:
   - DML execution, transaction control, and differential grid updates must first pass comprehensive automated tests against in-memory SQLite / local test DBs ([TESTING.md](./TESTING.md)) before being carefully verified on an Oracle staging environment.
