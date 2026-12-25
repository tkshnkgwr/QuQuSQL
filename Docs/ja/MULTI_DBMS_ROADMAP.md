# QuQuSQL マルチ DBMS 対応 共通設計・ロードマップ（PostgreSQL / MySQL / SQL Server）

本ドキュメントは、現行の **SQLite / Oracle** 対応基盤をベースに、**PostgreSQL / MySQL (MariaDB) / SQL Server (MSSQL)** の 3 DBMS を段階的かつ一貫した品質で追加するための共通設計と実装ロードマップを定義します。

---

## 1. 基本方針（全 DBMS 共通の不変原則）

既存の QuQuSQL 設計思想（[SPECIFICATION.md](./SPECIFICATION.md) / [ARCHITECTURE.md](./ARCHITECTURE.md) / [SECURITY.md](./SECURITY.md)）を新 DBMS でも例外なく維持します。

1. **Pure Rust ドライバ・単体バイナリ完結**
   - 外部クライアント（`libpq` / `libmysqlclient` / ODBC ドライバ等）の事前インストールを不要とし、TLS も `rustls` 系で統一する。
2. **パスワード非保存・メモリ上ゼロクリア**
   - 接続プロファイル（`connections.toml`）へパスワードは絶対に保存せず、接続時に都度入力された `ConnectCredentials` のみを使用する。
3. **手動トランザクション徹底 & 本番ガード**
   - `AUTOCOMMIT` に頼らず明示的なトランザクション管理を行い、未コミット件数の追跡・終了ガード・本番環境（`EnvironmentTier::Production`）の Read-Only 初期接続および確認ダイアログを全 DBMS で同一挙動にする。
4. **クレート単位の疎結合構成**
   - `ququ-db::DbSession` トレイトを各 DBMS 専用クレートで実装し、`ququ-app::UnifiedDbFactory` でディスパッチする既存構造をそのまま横展開する。

---

## 2. ワークスペース拡張と採用ドライバ候補

```text
crates/
├── ququ-core        # DbType / SqlDialect / ConnectionProfile / CellValue（共通拡張）
├── ququ-sql         # dml_gen / bind / completion / lexer（方言拡張）
├── ququ-db          # DbSession / DbWorker（既存トレイトを維持）
├── ququ-db-sqlite   # 既存: rusqlite (bundled)
├── ququ-db-oracle   # 既存: oracle-rs (Pure Rust)
├── ququ-db-postgres # 新規: tokio-postgres + tokio-postgres-rustls
├── ququ-db-mysql    # 新規: mysql_async (rustls feature)
├── ququ-db-mssql    # 新規: tiberius + tokio-util (rustls)
├── ququ-ui          # 接続設定ダイアログ・エラー行ジャンプ・補完 UI の方言対応
└── ququ-app         # UnifiedDbFactory へのディスパッチ追加
```

| DBMS                | 新規クレート       | 採用候補ドライバ                           | 選定理由                                                                                                                   |
| :------------------ | :----------------- | :----------------------------------------- | :------------------------------------------------------------------------------------------------------------------------- |
| **PostgreSQL**      | `ququ-db-postgres` | `tokio-postgres` + `tokio-postgres-rustls` | Pure Rust のデファクトスタンダード。`CancelToken` による安全なクエリ中断・型情報取得が充実。                               |
| **MySQL / MariaDB** | `ququ-db-mysql`    | `mysql_async`（`rustls`）                  | Pure Rust で `tokio` と親和性が高く、プリペアドステートメント・型変換・TLS が安定。                                        |
| **SQL Server**      | `ququ-db-mssql`    | `tiberius` + `tokio-util`                  | Pure Rust の TDS プロトコル実装。SQL 認証・TLS 暗号化・主要データ型（`DECIMAL`/`DATETIME2`/`UNIQUEIDENTIFIER` 等）に対応。 |

> [!NOTE]
> **非同期ランタイムの扱い**: 現行の `ququ-db-oracle` と同様、各非同期ドライバの `DbSession` 実装は内部で軽量な `tokio::runtime::Runtime`（`new_current_thread`）を保持し、`DbWorker` の専用ワーカースレッドから同期的に `block_on` する構成を基本とします。これにより `DbSession` トレイトを非同期化せず既存コードへの波及を最小限に抑えられます。

---

## 3. 共通基盤のリファクタリング設計（Phase 5-0 実装済み）

3 DBMS のドライバ実装に入る前に、重複分岐を排除し拡張点を 1 箇所へ集約する共通基盤整備を Phase 5-0 として実装済みです。

### 3.1 `ququ-core`: `DbType` / `SqlDialect` の拡張と集約（実装済み）

- `DbType` および `SqlDialect` に `Postgres` / `Mysql` / `Mssql` を追加済みです。
- 従来 `ququ-ui` 側（`dialogs/login.rs` / `grid/` / `layout/`）に分散していた `DbType -> SqlDialect` 変換を、`DbType::to_dialect(self) -> SqlDialect` として `ququ-core` に集約しました。
- 併せて以下のヘルパーメソッドを `DbType` に定義し、UI 側の重複分岐を置き換え済みです：
  - `DbType::all() -> &'static [Self]`
  - `DbType::label(self) -> &'static str`
  - `DbType::default_port(self) -> u16`（Oracle: `1521`, Postgres: `5432`, MySQL: `3306`, MSSQL: `1433`, SQLite: `0`）
  - `DbType::requires_password(self) -> bool`（SQLite のみ `false`、それ以外は `true`）
  - `DbType::is_file_based(self) -> bool`（SQLite のみ `true`）

### 3.2 `ququ-core`: `ConnectionProfile` の後方互換拡張（実装済み）

既存の `connections.toml` を壊さないよう、追加フィールドにはすべて `#[serde(default)]` を付与して実装済みです。

```rust
/// TLS / SSL 接続モード（PostgreSQL / MySQL / SQL Server 共通）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SslMode {
    Disable,
    #[default]
    Prefer,
    Require,
}
```

`ConnectionProfile` への追加フィールド（実装済み）：
- `database: String`（PostgreSQL / MySQL / SQL Server の接続先 DB 名。Oracle の `service_name` とは独立させ、変換ミスを防止）
- `ssl_mode: SslMode`（TLS 接続ポリシー。既定は `Prefer`）
- `trust_server_certificate: bool`（社内検証環境の自己署名証明書向けオプトインフラグ。既定 `false`）
- `instance_name: String`（SQL Server 名前付きインスタンス用。省略時は `host:port` で接続）

### 3.3 `ququ-core` / `ququ-sql`: 方言差分マトリクス（実装済み）

`quote_identifier` / `format_sql_literal`（`ququ-core::export`）および `placeholder` / `build_row_where_clause`（`ququ-sql::dml_gen`）を以下の方言仕様へ拡張済みです。

| 項目                          | SQLite           | Oracle                    | PostgreSQL                          | MySQL / MariaDB             | SQL Server (MSSQL)                                 |
| :---------------------------- | :--------------- | :------------------------ | :---------------------------------- | :-------------------------- | :------------------------------------------------- |
| **識別子クォート**            | `"name"` (`""`)  | `"name"` (`""`)           | `"name"` (`""`)                     | `` `name` `` (```` `` ````) | `[name]` (`]]`)                                    |
| **DML プレースホルダ**        | `?1`, `?2`       | `:1`, `:2`                | `$1`, `$2`                          | `?`, `?`（位置順）          | `@P1`, `@P2`                                       |
| **バイナリリテラル**          | `X'...'`         | `HEXTORAW('...')`         | `E'\\x...'` / `decode('...','hex')` | `X'...'`                    | `0x...`                                            |
| **グリッド編集 行識別**       | `rowid` / PK     | `ROWID` / PK              | `ctid`（優先）/ PK                  | PK 必須（なければ RO）      | PK 必須（なければ RO）                             |
| **SAVEPOINT 作成**            | `SAVEPOINT sp`   | `SAVEPOINT sp`            | `SAVEPOINT sp`                      | `SAVEPOINT sp`              | `SAVE TRANSACTION sp`                              |
| **SAVEPOINT ロールバック**    | `ROLLBACK TO sp` | `ROLLBACK TO sp`          | `ROLLBACK TO SAVEPOINT sp`          | `ROLLBACK TO SAVEPOINT sp`  | `ROLLBACK TRANSACTION sp`                          |
| **行頭/件数制限（編集読込）** | `LIMIT n`        | `FETCH FIRST n ROWS ONLY` | `LIMIT n`                           | `LIMIT n`                   | `TOP (n)` / `OFFSET 0 ROWS FETCH NEXT n ROWS ONLY` |

### 3.4 `ququ-ui`: 接続ダイアログ・エラー行ジャンプの拡張（実装済み）

- **接続ダイアログ（`dialogs/login.rs`）**:
  - `DbType` 選択時にポート番号を自動でデフォルト値へ補完する機能を実装済み（未編集時）。
  - SQLite（ファイル選択）、Oracle（Direct / TNS）、PostgreSQL / MySQL / SQL Server（ホスト・ポート・DB名・ユーザー・SSL モード・自己署名許可）のフォーム動的切替を実装済み。
- **エラー行ジャンプ（`layout/bottom_panes.rs`）**:
  - PostgreSQL（`LINE 3:` / `Position: 42`）、MySQL（`at line 3`）、SQL Server（`Line 3`）のエラーメッセージパターンを既存の抽出パーサへ追加済み。

---

## 4. DBMS 別詳細設計・固有の注意点

### 4.1 PostgreSQL (`crates/ququ-db-postgres`)

- **トランザクションとエラー復帰（最重要の注意点）**:
  - PostgreSQL はトランザクション内で 1 つでも SQL エラーが発生すると、そのトランザクション全体が **aborted 状態**になり、`ROLLBACK` するまで後続のクエリが一切通らなくなる。
  - **対策**: `execute_dml` / `execute_ddl` / `apply_dml_batch` 実行時に直前で `SAVEPOINT ququ_stmt` を張り、エラー時のみ `ROLLBACK TO SAVEPOINT ququ_stmt` → `RELEASE SAVEPOINT ququ_stmt` を行うことで、直前までの未コミット作業を失わずに安全に継続できる。
- **クエリ中断**: `client.cancel_token()` を `DbSession::cancel_handle` に接続し、`Esc` / 停止ボタンで即座にサーバー側キャンセルを発行。
- **メタデータ取得**:
  - `list_owners`: `pg_namespace`（`pg_toast` / `pg_temp_*` 除外）
  - `list_objects`: `pg_class` + `pg_namespace` + `pg_description`（テーブル・ビュー・マテリアライズドビュー・シーケンス・関数）
  - `list_columns`: `pg_attribute` + `pg_attrdef` + `pg_description`（生成列 `attgenerated != ''` は `editable = false` に自動設定）
  - `list_indexes` / `list_constraints` / `list_referencing_constraints` / `list_triggers` / `list_privileges`: `pg_index` / `pg_constraint` / `pg_trigger` / `information_schema.role_table_grants`
  - `get_ddl`: テーブルは `pg_catalog` メタデータからフォールバック再構築、ビューは `pg_get_viewdef()`、関数は `pg_get_functiondef()`。
  - `explain_plan`: `EXPLAIN (FORMAT TEXT) <sql>`（実実行を避けるため `ANALYZE` は付与しない）。
- **OSqlGrid 直接編集**:
  - PK があるテーブルは `RowKey::PrimaryKey`、PK がない実テーブルは `ctid::text` を `RowKey::RowId` として利用し、`WHERE ctid = $n::tid` で更新・削除可能にする。

### 4.2 MySQL / MariaDB (`crates/ququ-db-mysql`)

- **トランザクション（最重要の注意点）**:
  - 接続直後に `SET autocommit = 0` を実行し、手動トランザクションを徹底する。
  - MySQL は `CREATE` / `ALTER` / `DROP` / `TRUNCATE` 等の DDL を実行すると **暗黙的 COMMIT** が発生する仕様がある。未コミット変更がある状態で DDL を実行しようとした場合、確認ダイアログに「MySQL では DDL 実行により未コミット変更が自動コミットされます」と警告を表示する。
- **クエリ中断**: 接続時に `SELECT CONNECTION_ID()` を保持し、`cancel_handle` 発火時に別セッション（同一認証情報）で `KILL QUERY <conn_id>` を発行する設計とする（初期実装ではフェッチ中断フラグ先行、続いて `KILL QUERY` 実装）。
- **メタデータ取得**:
  - `list_owners`: `SHOW DATABASES` / `information_schema.SCHEMATA`
  - `list_objects`: `information_schema.TABLES` / `VIEWS` / `ROUTINES`
  - `list_columns`: `information_schema.COLUMNS`（`EXTRA` に `GENERATED` を含む列は `editable = false`）
  - `list_indexes` / `list_constraints` / `list_referencing_constraints` / `list_triggers`: `information_schema.STATISTICS` / `TABLE_CONSTRAINTS` / `KEY_COLUMN_USAGE` / `TRIGGERS`
  - `get_ddl`: `SHOW CREATE TABLE` / `SHOW CREATE VIEW` / `SHOW CREATE PROCEDURE`（MySQL 標準の正確な DDL をそのまま取得可能）
  - `explain_plan`: `EXPLAIN FORMAT=TREE <sql>`（非対応の古いバージョンや MariaDB 向けには通常の `EXPLAIN <sql>` へフォールバック）
- **OSqlGrid 直接編集**:
  - MySQL には外部参照可能な `ROWID` が存在しないため、**主キー（または NOT NULL な一意キー）を `RowKey::PrimaryKey` として使用**。主キーを持たないテーブルは誤更新防止のため安全に読み取り専用扱いとする。

### 4.3 SQL Server (`crates/ququ-db-mssql`)

- **トランザクション（最重要の注意点）**:
  - 接続直後に `SET IMPLICIT_TRANSACTIONS ON` を実行し、手動トランザクションを徹底する（`@@TRANCOUNT > 0` で未コミット状態を正確に検知可能）。
  - `SAVEPOINT` は標準 SQL ではなく T-SQL 固有の `SAVE TRANSACTION <name>` / `ROLLBACK TRANSACTION <name>` を使用する。
- **メタデータ取得**:
  - `list_owners`: `sys.schemas`（システムスキーマ除外または後方配置）
  - `list_objects`: `sys.objects` + `sys.extended_properties`（`MS_Description` コメント対応）
  - `list_columns`: `sys.columns` + `sys.types` + `sys.computed_columns`（計算列 `is_computed = 1` および `is_identity = 1` の編集可否判定）
  - `list_indexes` / `list_constraints` / `list_referencing_constraints` / `list_triggers`: `sys.indexes` / `sys.key_constraints` / `sys.foreign_keys` / `sys.triggers`
  - `get_ddl`: ビュー・プロシージャ・関数・トリガは `OBJECT_DEFINITION(object_id)`、テーブルは `sys.*` メタデータから `CREATE TABLE` を再構築。
  - `explain_plan`: `SET SHOWPLAN_TEXT ON` → 対象 SQL → `SET SHOWPLAN_TEXT OFF`（別バッチ実行で実データを変更せず計画のみ取得）。
- **OSqlGrid 直接編集**:
  - `RowKey::PrimaryKey` を使用（PK なしテーブルは読み取り専用）。プレースホルダは `@P1`, `@P2`, ... を使用。

---

## 5. 段階的ロードマップ

各フェーズは「単体テスト（モック・方言・DML 生成）」と「Docker ローカルコンテナを使った実機スモークテスト（`#[ignore]` 付き統合テスト）」の両方を完了条件とします。

### Phase 5-0: マルチ DBMS 共通基盤の整備（完了）
- [x] `ququ-core`: `DbType` / `SqlDialect` に `Postgres` / `Mysql` / `Mssql` を追加し、`to_dialect()` / `default_port()` / `requires_password()` を集約
- [x] `ququ-core`: `ConnectionProfile` に `database` / `ssl_mode` / `trust_server_certificate` / `instance_name` を後方互換で追加
- [x] `ququ-core` / `ququ-sql`: `quote_identifier` / `format_sql_literal` / `dml_gen`（プレースホルダ・`ctid`・PK）の 5 方言対応＋単体テスト追加
- [x] `ququ-ui`: 接続設定ダイアログのフォーム動的切替とエラー行番号抽出パーサの 5 方言対応

### Phase 5-1: PostgreSQL 対応（推奨第 1 弾・見積り: 中）
> **最初に推奨する理由**: `pg_catalog` の構造が整理されており、`ctid` による行編集・`CancelToken` による中断・`SAVEPOINT` 構文など、既存の QuQuSQL 設計と最も親和性が高いため。
- [ ] `crates/ququ-db-postgres` クレート作成・`DbSession` 全メソッド実装
- [ ] `SAVEPOINT` によるエラー時トランザクション保護・`CancelToken` 中断対応
- [ ] `ququ-app::UnifiedDbFactory` へ接続ディスパッチ追加
- [ ] Docker PostgreSQL による実機スモークテスト（接続・SELECT・グリッド編集・ROLLBACK・DDL・Explain・DB Grep）

### Phase 5-2: MySQL / MariaDB 対応（第 2 弾・見積り: 中）
- [ ] `crates/ququ-db-mysql` クレート作成・`DbSession` 全メソッド実装
- [ ] `SET autocommit = 0` 管理・DDL 暗黙コミット警告・`SHOW CREATE` による DDL 取得
- [ ] `EXPLAIN FORMAT=TREE`（フォールバック付き）・PK ベース直接編集・DB Grep
- [ ] Docker MySQL 8 / MariaDB による実機スモークテスト

### Phase 5-3: SQL Server (MSSQL) 対応（第 3 弾・見積り: 中〜大）
- [ ] `crates/ququ-db-mssql` クレート作成（`tiberius`）・`DbSession` 全メソッド実装
- [ ] `SET IMPLICIT_TRANSACTIONS ON`・`SAVE TRANSACTION`・`@P1` バインド・`[...]` クォート
- [ ] `sys.*` メタデータ（`MS_Description` コメント含む）・`OBJECT_DEFINITION` / テーブル DDL 再構築・`SHOWPLAN_TEXT`
- [ ] Docker SQL Server (Linux コンテナ) による実機スモークテスト

### Phase 5-4: 横断品質仕上げ（見積り: 小）
- [ ] `ququ-sql` 補完・シンタックスハイライトへ各 DBMS 固有予約語・関数（`LIMIT`, `ILIKE`, `RETURNING`, `TOP`, `ISNULL`, `IFNULL` 等）を追加
- [ ] `Docs/ja/SPECIFICATION.md` / `Docs/ja/ARCHITECTURE.md` / `README_JA.md`（および英語版 `Docs/en/`・`README.md`）の対応 DBMS 表記を更新
