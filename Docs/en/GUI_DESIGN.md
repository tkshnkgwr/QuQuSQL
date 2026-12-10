# QuQuSQL UI/UX & Screen Design Specification

## 1. Screen Design Concept

Inheriting the strengths of the reference screen (OSqlEdit)—**"minimal eye movement," "high information density," and "calm readability suited for focused work"**—QuQuSQL combines them with `egui`'s high-DPI support, smooth scrolling, and seamless integration of OSqlGrid features.

- **Default Theme**: Light theme (high-contrast palette comfortable for long working hours and screen sharing) + Dark theme switching support.
- **Font Design**: Proportional font for UI controls + monospace font for editor/grid (lazy-loading Windows system fonts or lightweight subsets for CJK).

---

## 2. Main Window Overall Layout (2×2 Split Pane)

```text
+---------------------------------------------------------------------------------------+
| [★Oracle (User@DBNAME)] - QuQuSQL - [Query1.sql *]                       [_][□][×] |
+---------------------------------------------------------------------------------------+
| File(F)  Edit(E)  SQL(Q)  View(V)  Connection(C)  Help(H)                             |
+---------------------------------------------------------------------------------------+
| [New][Open][Save] | [▶Run (F5)][Commit][Rollback] | [Find/Repl][Browser(F8)][Connect] |
+---------------------------------------------------------------------------------------+
| [Query1.sql * ×] [USERS (Grid) ×] [+]                   | owner  [USER1           ▼]  |
+---------------------------------------------------------+ type   [TABLE           ▼]  |
|    |0        10        20        30        40        50 | filter [____________▼][clr] |
|  1 |select * from dual;                                 +-----------------------------+
| 2   |                                          | TABLE_NAME           | COMMENTS |
| :-- | :--------------------------------------- | :------------------- | :------- |
| 4   |                                          | ROLES                | Roles    |
|     | [Top-Left Pane: SQL Editor]              | ORDERS               | Orders   |
|     | (Line No, Ruler, Invisibles, Completion) | PRODUCTS             | Products |
|     |                                          | ... (Virtual Scroll) |          |
+======================(Horizontal Splitter)==============+=====(Horizontal Splitter)===+
| [Log / Explain] [Result Grid (1 row)] [DBMS_OUTPUT]     | [Column][Index][Const...▶]  |
+---------------------------------------------------------+ filter [____________▼][clr] |
| -- 2026/11/26 18:09:51                                  +-----------------------------+
| select * from dual                              | column name             | type   | n   | cmt  |
| :---------------------------------------------- | :---------------------- | :----- | :-- | :--- |
|                                                 | USER_NAME               | VARC.. | N   | Name |
| select * from dual                              | EMAIL                   | VARC.. | Y   | Mail |
| ---------------- Explain Plan ----------------  | CREATED_AT              | DATE   | N   | Crtd |
| SELECT STATEMENT   Cost = 2                     | ...                     |        |     |      |
| TABLE ACCESS FULL DUAL                          |                         |        |     |      |
| [Bottom-Left Pane: Results / Log / Plan / Grid] | [Bottom-Right: Details] |        |     |      |
+---------------------------------------------------------+-----------------------------+
| SJIS, CRLF(\r\n) | User@DBNAME | Tx: Clean | Ln 1, Col 16 | Sel: 1 cell               |
+---------------------------------------------------------------------------------------+
```

> [!TIP]
> The boundary between left and right areas (vertical splitter) as well as upper and lower boundaries (horizontal splitters) can all be freely resized by dragging, and layout ratios are saved automatically on exit. The right-side object browser itself can be toggled instantaneously with `F8`.

---

## 3. Detailed Specification by Area

### 3.1 Title Bar & Environment Accent (Accidental Operation Prevention)
- **Title Format**: `{EnvLabel}{DisplayName} ({USER}@{DB}) - QuQuSQL - [{ActiveTab}{Unsaved*}]`
- **Environment Tier Selection & Misconnection Prevention UI in Connection Dialog**:
  - To avoid manual prefixes like `☆` / `★` in connection names, the connection list groups profiles by **Environment Tier (Development / Staging / Local / ⚠ Production)** with color-coded pill badges (`[Dev]` `[Staging]` `[Production]`).
  - **Preventing Unintended Connections**: The `Production` section is visually isolated with a red border (optionally collapsed by default), and selecting a Production profile turns the Connect button itself into a red **`⚠ Connect to Production`** button.
  - The New Connection / Edit Profile dialog includes a mandatory **"Environment Tier" dropdown (Production / Staging / Development / Local)**. Selecting a tier auto-presets the recommended accent color and safety guard settings (Production presets red accent + Read-Only initial mode + mandatory Commit/DML/DDL confirmation).
- **Visual Indicators per Environment Tier**:
  - **Development / Local**: 3px blue/green accent line at the top of the window + connection badge on the right side of the toolbar.
  - **Staging**: Yellow-to-orange accent line at the top of the window + `[Staging]` badge.
  - **Production**: **Persistent red warning banner directly below the menu bar (or above the toolbar)** (e.g., `⚠ Connected to PRODUCTION: ★ProdDB (USER@PROD)  [Read-Only Mode]`) plus red-highlighted connection indicator in the status bar, making it recognizable in 0.1 seconds regardless of which tab is open.
- **Production Confirmation Dialog UI**:
  - Executing `COMMIT` / DML / DDL in a Production environment displays a red-header confirmation modal (e.g., `⚠ Production Environment: Are you sure you want to commit 3 uncommitted change(s)?`).
  - **Default focus is always locked on the "Cancel" button** so accidentally pressing `Enter` repeatedly will never confirm the action.

### 3.2 Main Workspace Tab Design (Integrating SQL Tabs & Grid Tabs)
The top-left pane's tab bar hosts both of the following tab types together:
1. **SQL Editor Tab** (OSqlEdit mode)
   - Top: SQL editor; Bottom: sub-tabs for Log / Result Grid / Explain Plan / `DBMS_OUTPUT`.
   - Clicking "Open in Edit Mode" from the result grid sub-tab immediately transitions the result into an editable grid.
2. **Data Grid Tab** (Dedicated OSqlGrid mode)
   - Double-clicking a table in the top-right object list (or right-clicking "Open in Grid") opens a dedicated grid tab with a spacious workspace.
   - Places a compact `WHERE` / `ORDER BY` bar and a grid-specific mini toolbar (Re-query, Add Row, Delete Row, SQL Preview, Apply, Filter, Transpose, Export) at the top of the tab.

### 3.3 Top-Left Pane: SQL Editor
- **Ruler**: Draws column ticks `0, 10, 20, 30...` above the editor based on monospace character width (toggleable ON/OFF).
- **Line Number Gutter**: Fixed on the left edge. Shows red markers on error lines and blue markers on bookmarked lines.
- **Invisible Character Visualization**:
  - Half-width space: faint dot (`·`) or underscore marker
  - Full-width space: faint square (`□`)
  - Tab: faint arrow (`→`)
  - Newline: faint return symbol (`↵`)
- **Completion Popup**:
  - Lightweight overlay directly below the cursor. Lists icons (Table / Column / Keyword / Func), candidate names, data types, and comments; confirm with `Tab` / `Enter`.

### 3.4 Bottom-Left Pane: Results, Log & Explain Plan Pane
Switches between the following sub-tabs (with future extensibility to display Log and Grid side-by-side or stacked via settings):
1. **Log Tab**:
   - Appends timestamp (green SQL comment format `-- YYYY/MM/DD HH:MM:SS`), executed SQL, row count & elapsed time (msec), and error details (`[row:1, col:15] ORA-00942: ...`).
   - Double-clicking an error line jumps the SQL editor cursor directly to the corresponding line and column.
   - Explain Plan output can also be reviewed in the log using OSqlEdit-style indented text.
2. **Result Grid Tab**:
   - Renders `SELECT` results in a fast virtual-scrolling table.
   - Supports direct sorting, filtering, Excel copy, and CSV export.
   - For editable queries (e.g., single tables), click "Unlock Editing" to start OSqlGrid editing right away.
3. **Explain Plan Display**:
   - Initially outputs OSqlEdit-style indented text into the log tab (dedicated tree-table tab can be added in future extensions).
4. **Output (`DBMS_OUTPUT`) Tab (Phase 4+)**:
   - Dedicated view for Oracle `DBMS_OUTPUT` buffer output (hidden in initial phases).

### 3.5 Top-Right Pane: Object List Pane
- **Header Controls**:
  - `owner`: Schema selection combo box (supports incremental search)
  - `type`: Object type combo box (`TABLE`, `VIEW`, `SYNONYM`, `INDEX`, `SEQUENCE`, `PACKAGE`, `PROCEDURE`, `FUNCTION`, `TRIGGER`, `MATERIALIZED VIEW`, etc.)
  - `filter`: Filters both object name and comments by substring (or wildcard) as you type. Includes history dropdown + `clear` button.
- **List Grid**:
  - Columns: `OBJECT_NAME` (`TABLE_NAME` for tables), `COMMENTS`
  - **Hover Cursor & Auto-Refresh**: Displays a pointing-hand cursor (rather than an I-beam text cursor) when hovering over object or column rows. Automatically reloads the object list when DDL such as `CREATE TABLE` completes while the sidebar is visible.
  - **Multi-Selection** (Phase 3): Select multiple tables with `Ctrl + Click` / `Shift + Click`.
  - Rapidly loads details asynchronously in the bottom-right pane when selection changes.
  - Right-click context menu:
    - Insert Name to Editor
    - Insert SELECT Statement
    - **Insert SELECT Statement (All Columns)** (inserts formatted `SELECT` expanding all columns of the table)
    - **Get DDL** (retrieves `CREATE` DDL for the object and pastes it into the editor)
    - Copy Object Name
    - (Planned Phase 2–3) Open in Grid / Export Table Specification...
- **Help Menu & About Dialog**:
  - `Help(H)` → `About...` displays the version dialog (dynamically reading the version number from `CARGO_PKG_VERSION`, never hardcoded in source).

### 3.6 Bottom-Right Pane: Object Details Pane
- **Tabs**: `Column` | `Index` | `Constraint` | `R_Constraint` | `Trigger` | `Privilege` | `DDL`
- **Filter**: `filter` text box + `clear` button (instantly filters column names and comments).
- **`Column` Tab Columns**:
  - `column name` (key icon or bold for primary keys)
  - `data type` (`VARCHAR2`, `NUMBER`, `DATE`, etc.)
  - `length` (size/precision)
  - `nullable` (`Y` / `N`)
  - `comments` (logical name / remarks)
- **`DDL` Tab Actions**:
  - Previews the object's DDL with syntax highlighting.
  - Provides "**Edit in Editor**" and "Copy" buttons at the top; clicking opens the DDL in a new SQL editor tab ready for editing and execution.
- **Interactions**: Displays a pointing-hand cursor when hovering over column name cells; double-click inserts the column name at the SQL editor cursor (Phase 3 adds drag-and-drop and multi-select comma-separated insertion).

### 3.7 Status Bar (Bottom Edge)
Displays fixed segments from left to right:
1. **File Info**: Encoding & line ending (e.g. `UTF-8, CRLF(\r\n)` / `SJIS, CRLF(\r\n)`) — click to open conversion menu
2. **Connection Info**: Connection identifier (e.g. `USER1@DBNAME`) + connection status indicator (green dot = connected, red = disconnected)
3. **Transaction State**: `Tx: Clean` / `Tx: Uncommitted changes (3)` (highlighted when uncommitted)
4. **Cursor / Aggregation Info**:
   - When editor is focused: `Ln 1, Col 16` (also shows selected char/line count during selection)
   - When grid is focused: `Row 12 / 1,500 | Sel: 5 cells | Sum: 12,400 | Avg: 2,480`

---

## 4. Visual Feedback During OSqlGrid Editing

| State               | Background Color (Light Theme Guide) | Description                                            |
| :------------------ | :----------------------------------- | :----------------------------------------------------- |
| Normal cell         | White / alternating ultra-light gray | Unmodified data fetched from DB                        |
| `NULL` value        | Light gray italic `<NULL>`           | Clearly distinguished from empty string `""`           |
| Modified cell       | Pale yellow (`#FFF8C5`)              | Locally modified (not yet Applied)                     |
| Newly added row     | Pale green (`#E6FFEC`)               | Pending `INSERT` row (not yet Applied)                 |
| Marked for deletion | Pale red (`#FFEBE9`) + strikethrough | Pending `DELETE` row (not yet Applied)                 |
| Read-only column    | Muted gray text                      | Virtual column or non-editable cell without `ROWID`/PK |
| Search hit cell     | Vivid orange border/highlight        | Cell matching in-grid search                           |

---

## 5. Primary Keyboard Shortcuts (Customizable)

| Action                                        | Default Key                             | Notes                                               |
| :-------------------------------------------- | :-------------------------------------- | :-------------------------------------------------- |
| Execute SQL (statement at cursor / selection) | `Ctrl + Enter` or `F5`                  | `F5` also bound for OSqlEdit compatibility          |
| Execute SQL Sequentially (entire script)      | `Ctrl + Shift + Enter`                  | Executes semicolon-delimited statements in sequence |
| Get Explain Plan                              | `Ctrl + E`                              | Explain Plan                                        |
| Cancel Running Query                          | `Esc`                                   | Active only during execution                        |
| Trigger Code Completion                       | `Ctrl + Space`                          | Auto-popup can also be configured                   |
| Show Parameter Hints                          | `Ctrl + Shift + Space`                  | Function arguments popup                            |
| Format SQL                                    | `Ctrl + Shift + F`                      |                                                     |
| Find / Replace                                | `Ctrl + F` / `Ctrl + H`                 | Shared across editor and grid                       |
| Commit / Rollback                             | `Ctrl + Shift + C` / `Ctrl + Shift + R` | Uses `Shift` modifier to prevent accidents          |
| Toggle Object Browser                         | `F8`                                    | Useful when maximizing workspace area               |
| Set Grid Cell to `NULL`                       | `Ctrl + Delete`                         | In edit mode                                        |
| Open Data Editor Dialog                       | `F2` / `Shift + Enter`                  | For long text / CLOB editing                        |
| Duplicate Selected Row (Grid)                 | `Ctrl + D`                              | Convenient for creating test data                   |
