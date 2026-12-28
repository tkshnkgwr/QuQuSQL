# QuQuSQL: Settings, Connection Profiles & Theme Design (SETTINGS_DESIGN)

This document defines the persistence architecture for configuration files, connection profile management, themes and environment accent colors, window state persistence, and the settings dialog UI in `QuQuSQL`.

---

## 1. Directory Layout for Settings & Cache (Windows Standard)

Configuration files (candidates for backup/sync) and cache files (auto-generated/rebuildable) are cleanly separated into standard Windows directories (resolved via the `directories` crate).

```text
%APPDATA%\QuQuSQL\
├── config.toml                # General settings (editor, grid, encoding, shortcuts, etc.)
├── connections.toml           # Connection profile list (* passwords are NOT stored)
├── themes\                    # External custom color theme definitions (*.toml)
│   └── nord_sample.toml       # Sample theme auto-generated on first launch (selectable in Settings)
└── sql_lib\                   # SQL Library (user-placed template .sql files)

%LOCALAPPDATA%\QuQuSQL\cache\
├── window_state.json          # Window position, size, maximized flag & pane split ratios
├── query_history.sqlite       # SQL execution history & filter clause history (lightweight local DB)
├── filter_history.json        # Filter input history for Object List & Object Details
├── update_cache\              # GitHub Releases API cache for auto-updates
└── logs\
    └── update.log             # Auto-update log file (256 KiB rotation)
```

---

## 2. `config.toml` Configuration Design

### Implemented Structure (`AppConfig`)
Implemented fields configurable via the Settings dialog (`Ctrl+,`) and persisted in TOML:

```toml
default_encoding = "utf-8"              # Encoding for newly created tabs
default_line_ending = "crlf"            # Default line ending
dark_mode = false                       # false: Light theme / true: Dark theme
theme_name = ""                         # External custom theme name (themes/<name>.toml; empty uses built-in light/dark)
font_size = 13.5                        # Editor font size
default_fetch_limit = 1000              # Initial fetch row limit (pauses at 1,000 rows)
date_format = "YYYY-MM-DD HH:MM:SS"     # Date/time display format (default ISO format)
tns_admin_path = ""                     # Manual path to tnsnames.ora (falls back to TNS_ADMIN if empty)
confirm_where_less_dml = true           # Confirm before running UPDATE / DELETE without WHERE
collapse_production_connections = true  # Collapse Production section by default in connection list
auto_save_log = false                   # Auto-append SQL execution log to daily log files
auto_check_updates = true               # Run background update check on startup
include_prerelease_updates = true       # Include prereleases (alpha / beta / rc) in update checks

[keymap]                                # Dynamic rebinding of primary shortcuts (implemented)
execute_sql = "F5"                      # Execute single statement (Ctrl+Enter always works as well)
execute_script = "Ctrl+Shift+Enter"     # Execute entire script
explain_plan = "F9"                     # Show Explain Plan
format_sql = "Ctrl+Shift+F"             # Format SQL
toggle_comment = "Ctrl+/"               # Toggle line comment
find = "Ctrl+F"                         # Open Find bar
replace = "Ctrl+H"                      # Open Replace bar
toggle_browser = "F8"                   # Toggle Object Browser visibility
open_settings = "Ctrl+,"                # Open Settings dialog
```

- **External Custom Color Themes (Implemented)**: Loads `%APPDATA%\QuQuSQL\themes\*.toml` (`CustomThemeFile`) to customize editor background, gutter, keywords, strings, numbers, comments, bind variables, operators, selection background, etc. Automatically generates `nord_sample.toml` as a sample if no theme files exist.

### Future Extension Candidates
Settings under consideration as features expand:
- Editor: `tab_width`, `insert_spaces`
- Grid & Export: `row_height`, `confirm_before_apply`, `default_spec_format`, `csv_delimiter`

---

## 3. Connection Profile Design (`connections.toml`)

By assigning an **environment tier (`env`)**, **environment accent color**, and **title prefix** to each connection target, QuQuSQL makes it immediately obvious when you are connected to Production and automatically enforces tier-appropriate confirmation dialogs and safeguards.
Per initial design policy, **passwords are never written to disk and are entered at connection time**.

With Phase 5-0's backward-compatible extensions, `db_type` supports `postgres`, `mysql`, and `mssql` alongside `sqlite` and `oracle` in both profile definitions and connection dialog form switching (driver crates for each new DBMS are scheduled for Phase 5-1+). All newly added fields (`database`, `ssl_mode`, `trust_server_certificate`, `instance_name`) carry `#[serde(default)]`, preserving full compatibility with existing `connections.toml` files.

```toml
[[connections]]
id = "dev-oracle"
name = "Development DB"
env = "development"                # production / staging / development / local
db_type = "oracle"                 # sqlite / oracle / postgres / mysql / mssql
connect_mode = "direct"            # Oracle: direct / tns
host = "127.0.0.1"
port = 1521
service_name = "FREEPDB1"
tns_name = ""                      # Used when connect_mode = "tns"
username = "USER1"
read_only = false
accent_color = "#2F81F7"           # Blue (Development)
confirm_on_commit = false
confirm_on_dml_ddl = false

[[connections]]
id = "stg-oracle"
name = "Staging DB"
env = "staging"
db_type = "oracle"
connect_mode = "tns"
tns_name = "STG_DB"
username = "APP_USER"
read_only = false
accent_color = "#BF8700"           # Yellow-orange (Staging)
confirm_on_commit = true
confirm_on_dml_ddl = true

[[connections]]
id = "prod-oracle"
name = "Production DB"
env = "production"                 # Production: persistent red banner + all safety guards enabled
db_type = "oracle"
connect_mode = "tns"
tns_name = "PROD_DB"
username = "APP_USER"
read_only = true                   # Production connects Read-Only by default (unlock when needed)
accent_color = "#D1242F"           # Red (Production)
confirm_on_commit = true           # Mandatory confirmation dialog on Commit
confirm_on_dml_ddl = true          # Mandatory confirmation dialog on DML / DDL

[[connections]]
id = "local-sqlite"
name = "Local Sandbox (SQLite)"
env = "local"
db_type = "sqlite"
file_path = "C:/work/sample.db"
accent_color = "#2DA44E"           # Green

[[connections]]
id = "dev-postgres"
name = "Development DB (PostgreSQL)"
env = "development"
db_type = "postgres"               # postgres / mysql / mssql (Phase 5-0 profile extensions)
host = "127.0.0.1"
port = 5432
database = "postgres"              # Target database name for PostgreSQL / MySQL / SQL Server
ssl_mode = "prefer"                # disable / prefer / require
trust_server_certificate = false   # Opt-in flag for self-signed certs in staging environments
username = "app_user"
read_only = false
accent_color = "#2F81F7"

[[connections]]
id = "dev-mssql"
name = "Development DB (SQL Server)"
env = "development"
db_type = "mssql"
host = "127.0.0.1"
port = 1433
database = "master"
instance_name = ""                 # Named SQL Server instance (uses host:port when omitted)
ssl_mode = "prefer"
trust_server_certificate = true
username = "sa"
read_only = false
accent_color = "#2F81F7"
```

---

## 4. Window & Layout State Persistence (`window_state.json`)

- Implemented persisted fields (`WindowState`): window size (`width`, `height`), window position (`x`, `y`), maximized state flag (`maximized`), horizontal split ratio (`left_panel_ratio`), left vertical split ratio (`left_split_ratio`), right vertical split ratio (`right_split_ratio`), and object browser visibility (`show_browser`).
- Implemented **off-screen recovery guard** (`WindowState::sanitized_position`) so windows never become stranded off-screen after multi-monitor layout changes or minimized sentinel coordinates (`-32000`, etc.).

---

## 5. Settings Dialog UI (`egui` / Vivivi Style)

Implemented as a fixed-size, 2-pane modal dialog with a dimmed backdrop (left: category list, right: settings form):
- Categories: `1. Display & Editor` / `2. Query & Connection` / `3. Safety Guards` / `4. Keymap` / `5. Updates`
- Changes apply live to `egui::Context` theme, font size, ruler, and invisible characters (live preview); clicking "Save (OK)" persists to `config.toml`, while "Cancel" / `Esc` / close rolls back both `config` and `editor_opts`.
