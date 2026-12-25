# QuQuSQL Documentation Hub (`Docs/`)

**QuQuSQL (Quick Query SQL Tools)** is an ultra-fast, low-memory native SQL editor and data grid editing tool built with Rust and `egui`.
It unifies the snappy SQL development experience of **OSqlEdit** and the Excel-like direct data editing capabilities of **OSqlGrid** into a single application, engineered for fast startup, low memory consumption, and strict prevention of accidental operations.

---

## Document List

### Requirements & Design Specifications
| File                                             | Description                                      | Key Contents                                                                                                                                                           |
| :----------------------------------------------- | :----------------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [SPECIFICATION.md](./SPECIFICATION.md)           | **Product Requirements & Feature Specification** | Concept, non-functional requirements (startup time & memory targets), integrated OSqlEdit / OSqlGrid features, table spec export, DDL editing, supported DBMS, roadmap |
| [GUI_DESIGN.md](./GUI_DESIGN.md)                 | **UI/UX & Screen Design**                        | 2×2 split-pane layout, detailed per-pane specifications, grid editing visual feedback, environment-based coloring, shortcut list                                       |
| [ARCHITECTURE.md](./ARCHITECTURE.md)             | **Architecture Design**                          | Cargo Workspace multi-crate structure, dependency diagram, fast startup & low-memory strategies, async worker, Pure Rust Oracle (`oracle-rs`) & SQLite design          |
| [SETTINGS_DESIGN.md](./SETTINGS_DESIGN.md)       | **Settings & Profile Design**                    | Windows standard directory structure, `config.toml`, `connections.toml` (environment color & per-connection password prompt), window state persistence                 |
| [MULTI_DBMS_ROADMAP.md](./MULTI_DBMS_ROADMAP.md) | **Multi-DBMS Architecture & Roadmap**            | Pure Rust driver selection for PostgreSQL / MySQL / SQL Server, common foundation extensions, dialect comparison matrix, phased implementation plan                    |

### Development, Quality & Operations
| File                               | Description                             | Key Contents                                                                                                                       |
| :--------------------------------- | :-------------------------------------- | :--------------------------------------------------------------------------------------------------------------------------------- |
| [DEVELOPMENT.md](./DEVELOPMENT.md) | **Developer Guide**                     | Environment setup, build/run commands, hybrid optimization profile, crate boundaries & coding conventions                          |
| [TESTING.md](./TESTING.md)         | **Testing Strategy & Plan**             | Per-crate unit & integration tests, live Oracle integration tests, startup time, memory, and 100k-row scroll verification criteria |
| [SECURITY.md](./SECURITY.md)       | **Security & Safeguard Policy**         | Memory safety, zero-password-storage policy, SQL injection countermeasures, production guards & manual commit control              |
| [TODO.md](./TODO.md)               | **Task Management & Completed Archive** | `v0.1.6-beta` milestone, minor polish candidates, future backlog, and Phase 1–4 & Phase 5-0 completed archive                      |
| [CHANGELOG.md](./CHANGELOG.md)     | **Changelog**                           | Version and change history following Keep a Changelog / SemVer                                                                     |

> [!NOTE]
> Currently at **`v0.1.6-beta`**, **Phase 1–4 and Phase 5-0 (Multi-DBMS Common Foundation) are complete**. For the upcoming expansion (PostgreSQL / MySQL / SQL Server driver crates), see [MULTI_DBMS_ROADMAP.md](./MULTI_DBMS_ROADMAP.md). End-user and release documentation such as `USER_GUIDE.md`, `MANUAL_TEST_GUIDE.md`, and `RELEASE.md` will be added incrementally toward the general release.

---

## Core Design Principles (4 Pillars)

1. **Overwhelming Startup Speed & Low Memory Footprint**
   - Built as a native Rust binary with event-driven rendering (`egui`), targeting 0% idle CPU usage, 30–50 MB memory footprint, and cold start within 500 ms.
2. **Seamless Integration of OSqlEdit × OSqlGrid**
   - Eliminates re-login prompts and window switching between separate tools, completing everything from SQL execution to direct grid editing on a single session and single transaction.
3. **High-Information-Density Classic Enterprise UI**
   - Instead of overly spacious modern web-style layouts, adopts a practical layout like OSqlEdit where SQL, results, table lists, and column definitions are all visible at a glance on one screen.
4. **Loosely Coupled Multi-Crate Architecture**
   - Separates UI, SQL parsing, DB drivers, and core data structures via a Cargo Workspace to ensure fast builds, testability, and extensibility.
