//! Pure Rust ドライバ（`oracle-rs`）を用いた Oracle Database 接続実装。
//!
//! Oracle Instant Client（OCI / ODPI-C）を必要とせず、
//! TNS プロトコル over TCP で直接 Oracle サーバーと通信します。

#![warn(missing_docs)]

use anyhow::{Context, Result, anyhow};
use compact_str::CompactString;
use oracle_rs::{ColumnInfo, Config, Connection, Row, Value};
use ququ_core::{
    CellValue, ColumnDetail, ColumnMeta, ConnectCredentials, ConnectionProfile, ConstraintDetail,
    DbGrepHit, EditableTableData, IndexDetail, ObjectType, OracleConnectMode, ParameterizedDml,
    PrivilegeDetail, ResultSet, RowKey, SchemaObject, SqlDialect, TriggerDetail,
    find_tnsnames_path, parse_tnsnames, quote_identifier, read_tnsnames_file,
};
use ququ_db::DbSession;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tokio::runtime::Runtime;

/// 接続プロファイルと認証情報（および必要に応じて `tnsnames.ora`）から `oracle_rs::Config` を生成する。
pub fn build_oracle_config(
    profile: &ConnectionProfile,
    credentials: &ConnectCredentials,
    tns_admin_override: Option<&str>,
) -> Result<Config> {
    let username = profile.username.trim();
    if username.is_empty() {
        return Err(anyhow!("Oracle ユーザー名が入力されていません。"));
    }
    let password = credentials.password.as_deref().unwrap_or("");

    match profile.connect_mode {
        OracleConnectMode::Direct => {
            if profile.host.trim().is_empty() {
                return Err(anyhow!("ホスト名が入力されていません。"));
            }
            if profile.service_name.trim().is_empty() {
                return Err(anyhow!("サービス名が入力されていません。"));
            }
            Ok(Config::new(
                profile.host.trim(),
                profile.port,
                profile.service_name.trim(),
                username,
                password,
            ))
        }
        OracleConnectMode::Tns => {
            let alias = profile.tns_name.trim();
            if alias.is_empty() {
                return Err(anyhow!("TNS 名が入力されていません。"));
            }
            let tns_path = find_tnsnames_path(tns_admin_override).ok_or_else(|| {
                anyhow!("tnsnames.ora が見つかりません。設定画面または環境変数 TNS_ADMIN を確認してください。")
            })?;
            let content = read_tnsnames_file(&tns_path).with_context(|| {
                format!(
                    "tnsnames.ora の読み込みに失敗しました: {}",
                    tns_path.display()
                )
            })?;
            let entries = parse_tnsnames(&content);
            let entry = entries
                .into_iter()
                .find(|e| e.alias.eq_ignore_ascii_case(alias))
                .ok_or_else(|| anyhow!("tnsnames.ora 内に接続先 '{alias}' が見つかりません。"))?;

            if let Some(service_name) = entry.service_name {
                Ok(Config::new(
                    entry.host,
                    entry.port,
                    service_name,
                    username,
                    password,
                ))
            } else if let Some(sid) = entry.sid {
                Ok(Config::with_sid(
                    entry.host, entry.port, sid, username, password,
                ))
            } else {
                Err(anyhow!(
                    "TNS エントリ '{alias}' に SERVICE_NAME または SID が定義されていません。"
                ))
            }
        }
    }
}

/// 「さらに取得」用に保持する開いた Oracle カーソル情報。
///
/// 初期フェッチで `has_more_rows` が真かつ有効なカーソル ID が返された場合にセッションへ保持し、
/// 後続の `fetch_more` で同じ SQL に対する続きをサーバーカーソルから読み出します。
struct PendingCursor {
    /// カーソルを開いた元の SQL 文（別クエリの `fetch_more` 誤適用防止用）
    sql: String,
    /// Oracle サーバー側のカーソル識別子
    cursor_id: u16,
    /// 列メタデータ（`fetch_more` 呼び出し時のデコードに必要）
    columns: Vec<ColumnInfo>,
}

/// Oracle Database セッション。
///
/// `oracle-rs` の非同期 API を同期トレイト [`DbSession`] へ橋渡しするため、
/// 内部に専用のマルチスレッド Tokio ランタイムを保持します。
pub struct OracleSession {
    /// 非同期ドライバ呼び出しを `block_on` で同期実行するための Tokio ランタイム
    rt: Runtime,
    /// `oracle-rs` の TCP / TNS 接続インスタンス
    conn: Connection,
    /// ウィンドウやステータスバー表示用の接続先文字列
    target_label: String,
    /// 未コミット DML 操作数（DDL・COMMIT・ROLLBACK 実行時に 0 へリセット）
    uncommitted_ops: usize,
    /// 「さらに取得」向けに開いたまま保持しているカーソル
    pending_cursor: Option<PendingCursor>,
    /// フェッチループ中に外部スレッドから参照される中断フラグ
    cancel_flag: Arc<AtomicBool>,
}

impl OracleSession {
    /// 指定されたプロファイルとパスワードを使って Oracle へ接続する。
    pub fn connect(
        profile: &ConnectionProfile,
        credentials: &ConnectCredentials,
        tns_admin_override: Option<&str>,
    ) -> Result<Self> {
        let config = build_oracle_config(profile, credentials, tns_admin_override)?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .context("Tokio ランタイムの初期化に失敗しました")?;

        let conn = rt
            .block_on(Connection::connect_with_config(config))
            .context("Oracle データベースへの接続に失敗しました")?;

        Ok(Self {
            rt,
            conn,
            target_label: profile.display_target(),
            uncommitted_ops: 0,
            pending_cursor: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
        })
    }

    /// `oracle-rs` の列情報を `ququ-core` の `ColumnMeta` へ変換する。
    fn convert_columns(oracle_cols: &[ColumnInfo]) -> Vec<ColumnMeta> {
        oracle_cols
            .iter()
            .map(|c| ColumnMeta {
                name: CompactString::from(c.name.as_str()),
                data_type: CompactString::from(format!("{:?}", c.oracle_type)),
                nullable: c.nullable,
            })
            .collect()
    }

    /// 取得行を省メモリ `ResultSet` へ追記する。
    fn push_rows(rs: &mut ResultSet, rows: Vec<Row>) {
        for row in rows {
            let cells = row.into_values().into_iter().map(convert_value).collect();
            rs.push_row(cells);
        }
    }

    /// Oracle の仮想列（`ALL_TAB_COLS.VIRTUAL_COLUMN = 'YES'`）および
    /// 更新可能ビュー列（`ALL_UPDATABLE_COLUMNS.UPDATABLE = 'YES'`）を判定し、列ごとの編集可否を返す。
    ///
    /// データディクショナリの参照に失敗した場合は既存デフォルト（すべて `true`）を維持し、
    /// 表の閲覧・編集自体が権限不足で止まらないよう安全にフォールバックする。
    fn detect_editable_columns(
        &mut self,
        owner: &str,
        table_name: &str,
        columns: &[ColumnMeta],
    ) -> Vec<bool> {
        let mut editable = vec![true; columns.len()];
        let owner_u = owner.trim().to_ascii_uppercase();
        let table_u = table_name.trim().to_ascii_uppercase();
        if owner_u.is_empty() || table_u.is_empty() {
            return editable;
        }

        // 1. 仮想列を検出して読み取り専用化
        let vcol_sql = "SELECT COLUMN_NAME FROM ALL_TAB_COLS \
                        WHERE OWNER = :1 AND TABLE_NAME = :2 AND VIRTUAL_COLUMN = 'YES'";
        if let Ok(res) = self.rt.block_on(self.conn.query(
            vcol_sql,
            &[
                Value::String(owner_u.clone()),
                Value::String(table_u.clone()),
            ],
        )) {
            let vcols: std::collections::HashSet<String> = res
                .rows
                .iter()
                .filter_map(|r| r.get(0).and_then(|v| v.as_str()))
                .map(|s| s.to_ascii_uppercase())
                .collect();
            for (idx, col) in columns.iter().enumerate() {
                if vcols.contains(col.name.to_ascii_uppercase().as_str()) {
                    editable[idx] = false;
                }
            }
        }

        // 2. ALL_UPDATABLE_COLUMNS（更新可能ビュー判定）を確認
        let upd_sql = "SELECT COLUMN_NAME, UPDATABLE FROM ALL_UPDATABLE_COLUMNS \
                       WHERE OWNER = :1 AND TABLE_NAME = :2";
        if let Ok(res) = self.rt.block_on(
            self.conn
                .query(upd_sql, &[Value::String(owner_u), Value::String(table_u)]),
        ) && !res.rows.is_empty()
        {
            let mut upd_map = std::collections::HashMap::new();
            for row in res.rows {
                if let Some(cname) = row.get(0).and_then(|v| v.as_str()) {
                    let ok = row.get(1).and_then(|v| v.as_str()) == Some("YES");
                    upd_map.insert(cname.to_ascii_uppercase(), ok);
                }
            }
            for (idx, col) in columns.iter().enumerate() {
                if let Some(&can_upd) = upd_map.get(col.name.to_ascii_uppercase().as_str())
                    && !can_upd
                {
                    editable[idx] = false;
                }
            }
        }

        editable
    }

    /// `DBMS_METADATA.GET_DDL` が権限不足等で利用できない場合、データディクショナリから DDL を再構築する。
    fn reconstruct_ddl_fallback(
        &mut self,
        owner: &str,
        object_type: &ObjectType,
        name: &str,
    ) -> Result<String> {
        match object_type {
            ObjectType::Table => {
                let cols = self.list_columns(owner, name)?;
                let cons = self.list_constraints(owner, name).unwrap_or_default();
                let idxs = self.list_indexes(owner, name).unwrap_or_default();
                Ok(build_table_ddl_from_metadata(
                    owner, name, &cols, &cons, &idxs,
                ))
            }
            ObjectType::View => {
                let sql = "SELECT TEXT FROM ALL_VIEWS WHERE OWNER = :1 AND VIEW_NAME = :2";
                let res = self.rt.block_on(self.conn.query(
                    sql,
                    &[
                        Value::String(owner.to_string()),
                        Value::String(name.to_string()),
                    ],
                ))?;
                let body = res
                    .rows
                    .first()
                    .and_then(|r| r.get(0))
                    .map(|v| convert_value(v.clone()).display_str().into_owned())
                    .unwrap_or_default();
                if body.trim().is_empty() {
                    Ok(format!(
                        "-- ビュー定義を取得できませんでした: {owner}.{name}"
                    ))
                } else {
                    Ok(format!(
                        "-- Reconstructed from ALL_VIEWS (DBMS_METADATA fallback)\nCREATE OR REPLACE VIEW {}.{} AS\n{};",
                        quote_identifier(owner, SqlDialect::Oracle),
                        quote_identifier(name, SqlDialect::Oracle),
                        body.trim()
                    ))
                }
            }
            ObjectType::Sequence => {
                let sql = "SELECT MIN_VALUE, MAX_VALUE, INCREMENT_BY, CYCLE_FLAG, ORDER_FLAG, CACHE_SIZE, LAST_NUMBER \
                           FROM ALL_SEQUENCES WHERE SEQUENCE_OWNER = :1 AND SEQUENCE_NAME = :2";
                let res = self.rt.block_on(self.conn.query(
                    sql,
                    &[
                        Value::String(owner.to_string()),
                        Value::String(name.to_string()),
                    ],
                ))?;
                if let Some(row) = res.rows.first() {
                    let min_v = row
                        .get(0)
                        .map(|v| convert_value(v.clone()).display_str().into_owned())
                        .unwrap_or_else(|| "1".into());
                    let max_v = row
                        .get(1)
                        .map(|v| convert_value(v.clone()).display_str().into_owned())
                        .unwrap_or_else(|| "9999999999999999999999999999".into());
                    let inc = row
                        .get(2)
                        .map(|v| convert_value(v.clone()).display_str().into_owned())
                        .unwrap_or_else(|| "1".into());
                    let cycle = if row.get(3).and_then(|v| v.as_str()) == Some("Y") {
                        "CYCLE"
                    } else {
                        "NOCYCLE"
                    };
                    let order = if row.get(4).and_then(|v| v.as_str()) == Some("Y") {
                        "ORDER"
                    } else {
                        "NOORDER"
                    };
                    let cache = row
                        .get(5)
                        .map(|v| convert_value(v.clone()).display_str().into_owned())
                        .unwrap_or_else(|| "20".into());
                    let start_with = row
                        .get(6)
                        .map(|v| convert_value(v.clone()).display_str().into_owned())
                        .unwrap_or_else(|| "1".into());
                    Ok(format!(
                        "-- Reconstructed from ALL_SEQUENCES (DBMS_METADATA fallback)\nCREATE SEQUENCE {}.{}\n  MINVALUE {min_v} MAXVALUE {max_v}\n  INCREMENT BY {inc} START WITH {start_with}\n  CACHE {cache} {order} {cycle};",
                        quote_identifier(owner, SqlDialect::Oracle),
                        quote_identifier(name, SqlDialect::Oracle),
                    ))
                } else {
                    Ok(format!("-- シーケンス定義が見つかりません: {owner}.{name}"))
                }
            }
            _ => {
                let sql = "SELECT TEXT FROM ALL_SOURCE WHERE OWNER = :1 AND TYPE = :2 AND NAME = :3 ORDER BY LINE";
                let res = self.rt.block_on(self.conn.query(
                    sql,
                    &[
                        Value::String(owner.to_string()),
                        Value::String(object_type.as_str().to_string()),
                        Value::String(name.to_string()),
                    ],
                ))?;
                if res.rows.is_empty() {
                    Ok(format!(
                        "-- DDL を取得できませんでした（DBMS_METADATA 権限不足）: {owner}.{name}"
                    ))
                } else {
                    let mut out = String::from(
                        "-- Reconstructed from ALL_SOURCE (DBMS_METADATA fallback)\nCREATE OR REPLACE ",
                    );
                    for row in res.rows {
                        if let Some(line) = row.get(0).and_then(|v| v.as_str()) {
                            out.push_str(line);
                        }
                    }
                    Ok(out)
                }
            }
        }
    }
}

/// データディクショナリから取得したカラム・制約・インデックス情報より `CREATE TABLE` DDL を再構築する。
pub fn build_table_ddl_from_metadata(
    owner: &str,
    table_name: &str,
    columns: &[ColumnDetail],
    constraints: &[ConstraintDetail],
    indexes: &[IndexDetail],
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "-- Reconstructed from ALL_TAB_COLUMNS / ALL_CONSTRAINTS / ALL_INDEXES (DBMS_METADATA fallback)"
    );
    let tbl = if owner.trim().is_empty() {
        quote_identifier(table_name, SqlDialect::Oracle)
    } else {
        format!(
            "{}.{}",
            quote_identifier(owner, SqlDialect::Oracle),
            quote_identifier(table_name, SqlDialect::Oracle)
        )
    };
    let _ = writeln!(out, "CREATE TABLE {tbl} (");

    let mut items: Vec<String> = Vec::new();
    for col in columns {
        let type_spec = if col.length.is_empty()
            || matches!(
                col.data_type.to_ascii_uppercase().as_str(),
                "DATE" | "CLOB" | "BLOB" | "NCLOB" | "LONG" | "ROWID"
            )
            || col.data_type.to_ascii_uppercase().starts_with("TIMESTAMP")
        {
            col.data_type.clone()
        } else {
            format!("{}({})", col.data_type, col.length)
        };
        let nn = if col.nullable { "" } else { " NOT NULL" };
        items.push(format!(
            "    {} {type_spec}{nn}",
            quote_identifier(&col.name, SqlDialect::Oracle)
        ));
    }

    for con in constraints {
        if con.columns.is_empty() {
            continue;
        }
        match con.constraint_type.as_str() {
            "PRIMARY KEY" => {
                items.push(format!(
                    "    CONSTRAINT {} PRIMARY KEY ({})",
                    quote_identifier(&con.name, SqlDialect::Oracle),
                    con.columns
                ));
            }
            "UNIQUE" => {
                items.push(format!(
                    "    CONSTRAINT {} UNIQUE ({})",
                    quote_identifier(&con.name, SqlDialect::Oracle),
                    con.columns
                ));
            }
            "FOREIGN KEY" if !con.detail.is_empty() => {
                items.push(format!(
                    "    CONSTRAINT {} FOREIGN KEY ({}) {}",
                    quote_identifier(&con.name, SqlDialect::Oracle),
                    con.columns,
                    con.detail
                ));
            }
            _ => {}
        }
    }

    let _ = writeln!(out, "{}", items.join(",\n"));
    let _ = writeln!(out, ");");

    // 制約由来以外のインデックスを追加出力
    let cons_names: std::collections::HashSet<String> = constraints
        .iter()
        .map(|c| c.name.to_ascii_uppercase())
        .collect();
    for idx in indexes {
        if idx.columns.is_empty() || cons_names.contains(&idx.name.to_ascii_uppercase()) {
            continue;
        }
        let unique_kw = if idx.uniqueness.eq_ignore_ascii_case("UNIQUE") {
            "UNIQUE "
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "\nCREATE {unique_kw}INDEX {} ON {tbl} ({});",
            quote_identifier(&idx.name, SqlDialect::Oracle),
            idx.columns
        );
    }

    out
}

impl DbSession for OracleSession {
    fn set_cancel_flag(&mut self, flag: Arc<AtomicBool>) {
        self.cancel_flag = flag;
    }

    fn execute_query(&mut self, sql: &str, fetch_limit: usize) -> Result<ResultSet> {
        // 新しいクエリ開始時に前回の未消化カーソルを破棄し、結果の混線を防ぐ
        self.pending_cursor = None;
        let start = Instant::now();
        let initial = self.rt.block_on(self.conn.query(sql, &[]))?;

        let columns_info = initial.columns.clone();
        let mut cursor_id = initial.cursor_id;
        let mut has_more = initial.has_more_rows;

        let mut rs = ResultSet::with_columns(Self::convert_columns(&columns_info));
        rs.source_sql = Some(sql.to_string());
        Self::push_rows(&mut rs, initial.rows);

        let limit = if fetch_limit == 0 {
            usize::MAX
        } else {
            fetch_limit
        };

        // 初期フェッチ上限に達するまで 500 行単位で追加フェッチを行う
        while has_more && rs.row_count < limit {
            if self.cancel_flag.load(Ordering::Relaxed) {
                anyhow::bail!("ユーザー操作によりクエリ実行がキャンセルされました。");
            }
            let remaining = (limit - rs.row_count).min(500) as u32;
            let next =
                self.rt
                    .block_on(self.conn.fetch_more(cursor_id, &columns_info, remaining))?;
            cursor_id = next.cursor_id;
            has_more = next.has_more_rows;
            if next.rows.is_empty() {
                break;
            }
            Self::push_rows(&mut rs, next.rows);
        }

        // 未取得行が残っていればカーソル ID を保持して後続の「さらに取得」に備える
        if has_more && cursor_id > 0 {
            self.pending_cursor = Some(PendingCursor {
                sql: sql.to_string(),
                cursor_id,
                columns: columns_info,
            });
            rs.has_more = true;
        } else {
            rs.has_more = false;
        }

        rs.elapsed_ms = start.elapsed().as_millis() as u64;
        Ok(rs)
    }

    fn fetch_more(&mut self, sql: &str, _offset: usize, limit: usize) -> Result<ResultSet> {
        let start = Instant::now();
        let Some(mut pending) = self.pending_cursor.take() else {
            return Ok(ResultSet::empty(0));
        };
        if pending.sql != sql {
            return Ok(ResultSet::empty(0));
        }

        let mut rs = ResultSet::with_columns(Self::convert_columns(&pending.columns));
        rs.source_sql = Some(sql.to_string());

        let target = if limit == 0 { usize::MAX } else { limit };
        let mut has_more = true;
        while has_more && rs.row_count < target {
            if self.cancel_flag.load(Ordering::Relaxed) {
                anyhow::bail!("ユーザー操作により追加フェッチがキャンセルされました。");
            }
            let batch = (target - rs.row_count).min(500) as u32;
            let next = self.rt.block_on(self.conn.fetch_more(
                pending.cursor_id,
                &pending.columns,
                batch,
            ))?;
            pending.cursor_id = next.cursor_id;
            has_more = next.has_more_rows;
            if next.rows.is_empty() {
                break;
            }
            Self::push_rows(&mut rs, next.rows);
        }

        if has_more && pending.cursor_id > 0 {
            rs.has_more = true;
            self.pending_cursor = Some(pending);
        } else {
            rs.has_more = false;
        }

        rs.elapsed_ms = start.elapsed().as_millis() as u64;
        Ok(rs)
    }

    fn execute_dml(&mut self, sql: &str) -> Result<u64> {
        let affected = self.rt.block_on(self.conn.execute_dml_sql(sql, &[]))?;
        self.uncommitted_ops += 1;
        Ok(affected)
    }

    fn execute_ddl(&mut self, sql: &str) -> Result<()> {
        self.rt.block_on(self.conn.execute(sql, &[]))?;
        // Oracle では DDL 実行前後にサーバー側で暗黙 COMMIT が発生するため、
        // ローカルで追跡している未コミット操作数も確定済みとして 0 へリセットする
        self.uncommitted_ops = 0;
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        self.rt.block_on(self.conn.commit())?;
        self.uncommitted_ops = 0;
        Ok(())
    }

    fn rollback(&mut self) -> Result<()> {
        self.rt.block_on(self.conn.rollback())?;
        self.uncommitted_ops = 0;
        Ok(())
    }

    fn has_uncommitted_changes(&self) -> bool {
        self.uncommitted_ops > 0
    }

    fn uncommitted_count(&self) -> usize {
        self.uncommitted_ops
    }

    fn list_owners(&mut self) -> Result<Vec<String>> {
        let sql = "SELECT USERNAME FROM ALL_USERS ORDER BY USERNAME";
        let res = self.rt.block_on(self.conn.query(sql, &[]))?;
        let mut owners = Vec::with_capacity(res.rows.len());
        for row in res.rows {
            if let Some(name) = row.get(0).and_then(|v| v.as_str()) {
                owners.push(name.to_string());
            }
        }
        Ok(owners)
    }

    fn list_objects(&mut self, owner: &str, object_type: &ObjectType) -> Result<Vec<SchemaObject>> {
        let obj_type_str = object_type.as_str();
        let sql = match object_type {
            ObjectType::Table | ObjectType::View => {
                "SELECT o.OBJECT_NAME, NVL(c.COMMENTS, '') \
                 FROM ALL_OBJECTS o \
                 LEFT JOIN ALL_TAB_COMMENTS c \
                   ON c.OWNER = o.OWNER AND c.TABLE_NAME = o.OBJECT_NAME \
                 WHERE o.OWNER = :1 AND o.OBJECT_TYPE = :2 \
                 ORDER BY o.OBJECT_NAME"
            }
            _ => {
                "SELECT OBJECT_NAME, '' \
                 FROM ALL_OBJECTS \
                 WHERE OWNER = :1 AND OBJECT_TYPE = :2 \
                 ORDER BY OBJECT_NAME"
            }
        };

        let res = self.rt.block_on(self.conn.query(
            sql,
            &[
                Value::String(owner.to_string()),
                Value::String(obj_type_str.to_string()),
            ],
        ))?;

        let mut list = Vec::with_capacity(res.rows.len());
        for row in res.rows {
            let name = row
                .get(0)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let comments = row
                .get(1)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !name.is_empty() {
                list.push(SchemaObject {
                    owner: owner.to_string(),
                    name,
                    object_type: object_type.clone(),
                    comments,
                });
            }
        }
        Ok(list)
    }

    fn list_columns(&mut self, owner: &str, table_name: &str) -> Result<Vec<ColumnDetail>> {
        let sql = "SELECT c.COLUMN_NAME, c.DATA_TYPE, \
                   CASE \
                     WHEN c.DATA_PRECISION IS NOT NULL AND c.DATA_SCALE > 0 THEN TO_CHAR(c.DATA_PRECISION) || ',' || TO_CHAR(c.DATA_SCALE) \
                     WHEN c.DATA_PRECISION IS NOT NULL THEN TO_CHAR(c.DATA_PRECISION) \
                     WHEN c.CHAR_LENGTH > 0 THEN TO_CHAR(c.CHAR_LENGTH) \
                     ELSE TO_CHAR(c.DATA_LENGTH) \
                   END AS LEN_TEXT, \
                   c.NULLABLE, \
                   NVL(cm.COMMENTS, '') AS COMMENTS, \
                   CASE WHEN EXISTS ( \
                     SELECT 1 FROM ALL_CONSTRAINTS ac \
                     JOIN ALL_CONS_COLUMNS acc ON acc.OWNER = ac.OWNER AND acc.CONSTRAINT_NAME = ac.CONSTRAINT_NAME \
                     WHERE ac.OWNER = c.OWNER AND ac.TABLE_NAME = c.TABLE_NAME \
                       AND ac.CONSTRAINT_TYPE = 'P' AND acc.COLUMN_NAME = c.COLUMN_NAME \
                   ) THEN 'Y' ELSE 'N' END AS IS_PK \
                   FROM ALL_TAB_COLUMNS c \
                   LEFT JOIN ALL_COL_COMMENTS cm \
                     ON cm.OWNER = c.OWNER AND cm.TABLE_NAME = c.TABLE_NAME AND cm.COLUMN_NAME = c.COLUMN_NAME \
                   WHERE c.OWNER = :1 AND c.TABLE_NAME = :2 \
                   ORDER BY c.COLUMN_ID";

        let res = self.rt.block_on(self.conn.query(
            sql,
            &[
                Value::String(owner.to_string()),
                Value::String(table_name.to_string()),
            ],
        ))?;

        let mut cols = Vec::with_capacity(res.rows.len());
        for row in res.rows {
            let name = row
                .get(0)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let data_type = row
                .get(1)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let length = row
                .get(2)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let nullable = row.get(3).and_then(|v| v.as_str()).unwrap_or("Y") == "Y";
            let comments = row
                .get(4)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let is_pk = row.get(5).and_then(|v| v.as_str()).unwrap_or("N") == "Y";
            cols.push(ColumnDetail {
                name,
                data_type,
                length,
                nullable,
                is_pk,
                comments,
            });
        }
        Ok(cols)
    }

    fn list_indexes(&mut self, owner: &str, table_name: &str) -> Result<Vec<IndexDetail>> {
        let sql = "SELECT i.INDEX_NAME, NVL(i.UNIQUENESS, ''), NVL(i.INDEX_TYPE, ''), \
                   NVL(i.STATUS, ''), \
                   (SELECT LISTAGG(ic.COLUMN_NAME, ', ') WITHIN GROUP (ORDER BY ic.COLUMN_POSITION) \
                      FROM ALL_IND_COLUMNS ic \
                     WHERE ic.INDEX_OWNER = i.OWNER AND ic.INDEX_NAME = i.INDEX_NAME) AS COLS \
                   FROM ALL_INDEXES i \
                   WHERE i.TABLE_OWNER = :1 AND i.TABLE_NAME = :2 \
                   ORDER BY i.INDEX_NAME";
        let res = self.rt.block_on(self.conn.query(
            sql,
            &[
                Value::String(owner.to_string()),
                Value::String(table_name.to_string()),
            ],
        ))?;
        let mut list = Vec::with_capacity(res.rows.len());
        for row in res.rows {
            list.push(IndexDetail {
                name: row
                    .get(0)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                uniqueness: row
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                index_type: row
                    .get(2)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                status: row
                    .get(3)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                columns: row
                    .get(4)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            });
        }
        Ok(list)
    }

    fn list_constraints(&mut self, owner: &str, table_name: &str) -> Result<Vec<ConstraintDetail>> {
        let sql = "SELECT c.CONSTRAINT_NAME, c.CONSTRAINT_TYPE, NVL(c.STATUS, ''), \
                   NVL(c.R_OWNER, ''), NVL(c.R_CONSTRAINT_NAME, ''), \
                   (SELECT LISTAGG(cc.COLUMN_NAME, ', ') WITHIN GROUP (ORDER BY cc.POSITION) \
                      FROM ALL_CONS_COLUMNS cc \
                     WHERE cc.OWNER = c.OWNER AND cc.CONSTRAINT_NAME = c.CONSTRAINT_NAME) AS COLS \
                   FROM ALL_CONSTRAINTS c \
                   WHERE c.OWNER = :1 AND c.TABLE_NAME = :2 \
                   ORDER BY c.CONSTRAINT_TYPE, c.CONSTRAINT_NAME";
        let res = self.rt.block_on(self.conn.query(
            sql,
            &[
                Value::String(owner.to_string()),
                Value::String(table_name.to_string()),
            ],
        ))?;
        let mut list = Vec::with_capacity(res.rows.len());
        for row in res.rows {
            let name = row
                .get(0)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let raw_ty = row.get(1).and_then(|v| v.as_str()).unwrap_or("");
            let constraint_type = match raw_ty {
                "P" => "PRIMARY KEY",
                "U" => "UNIQUE",
                "R" => "FOREIGN KEY",
                "C" => "CHECK",
                other => other,
            }
            .to_string();
            let status = row
                .get(2)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let r_owner = row.get(3).and_then(|v| v.as_str()).unwrap_or("");
            let r_cons = row.get(4).and_then(|v| v.as_str()).unwrap_or("");
            let columns = row
                .get(5)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let detail = if !r_cons.is_empty() {
                if r_owner.is_empty() {
                    format!("REFERENCES {r_cons}")
                } else {
                    format!("REFERENCES {r_owner}.{r_cons}")
                }
            } else {
                String::new()
            };
            list.push(ConstraintDetail {
                name,
                constraint_type,
                columns,
                detail,
                status,
            });
        }
        Ok(list)
    }

    fn list_referencing_constraints(
        &mut self,
        owner: &str,
        table_name: &str,
    ) -> Result<Vec<ConstraintDetail>> {
        let sql = "SELECT fk.OWNER || '.' || fk.TABLE_NAME || ' (' || fk.CONSTRAINT_NAME || ')' AS REF_SRC, \
                   fk.STATUS, \
                   (SELECT LISTAGG(cc.COLUMN_NAME, ', ') WITHIN GROUP (ORDER BY cc.POSITION) \
                      FROM ALL_CONS_COLUMNS cc \
                     WHERE cc.OWNER = fk.OWNER AND cc.CONSTRAINT_NAME = fk.CONSTRAINT_NAME) AS FK_COLS, \
                   pk.CONSTRAINT_NAME \
                   FROM ALL_CONSTRAINTS pk \
                   JOIN ALL_CONSTRAINTS fk \
                     ON fk.R_OWNER = pk.OWNER AND fk.R_CONSTRAINT_NAME = pk.CONSTRAINT_NAME \
                   WHERE pk.OWNER = :1 AND pk.TABLE_NAME = :2 \
                     AND pk.CONSTRAINT_TYPE IN ('P', 'U') AND fk.CONSTRAINT_TYPE = 'R' \
                   ORDER BY fk.OWNER, fk.TABLE_NAME, fk.CONSTRAINT_NAME";
        let res = self.rt.block_on(self.conn.query(
            sql,
            &[
                Value::String(owner.to_string()),
                Value::String(table_name.to_string()),
            ],
        ))?;
        let mut list = Vec::with_capacity(res.rows.len());
        for row in res.rows {
            list.push(ConstraintDetail {
                name: row
                    .get(0)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                constraint_type: "FOREIGN KEY".to_string(),
                status: row
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                columns: row
                    .get(2)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                detail: format!("-> {}", row.get(3).and_then(|v| v.as_str()).unwrap_or("")),
            });
        }
        Ok(list)
    }

    fn list_triggers(&mut self, owner: &str, table_name: &str) -> Result<Vec<TriggerDetail>> {
        let sql = "SELECT TRIGGER_NAME, NVL(TRIGGER_TYPE, ''), NVL(TRIGGERING_EVENT, ''), NVL(STATUS, '') \
                   FROM ALL_TRIGGERS \
                   WHERE TABLE_OWNER = :1 AND TABLE_NAME = :2 \
                   ORDER BY TRIGGER_NAME";
        let res = self.rt.block_on(self.conn.query(
            sql,
            &[
                Value::String(owner.to_string()),
                Value::String(table_name.to_string()),
            ],
        ))?;
        let mut list = Vec::with_capacity(res.rows.len());
        for row in res.rows {
            list.push(TriggerDetail {
                name: row
                    .get(0)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                trigger_type: row
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                triggering_event: row
                    .get(2)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                status: row
                    .get(3)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            });
        }
        Ok(list)
    }

    fn list_privileges(&mut self, owner: &str, table_name: &str) -> Result<Vec<PrivilegeDetail>> {
        let sql = "SELECT GRANTEE, GRANTOR, PRIVILEGE, NVL(GRANTABLE, 'NO') \
                   FROM ALL_TAB_PRIVS \
                   WHERE TABLE_SCHEMA = :1 AND TABLE_NAME = :2 \
                   ORDER BY GRANTEE, PRIVILEGE";
        let res = self.rt.block_on(self.conn.query(
            sql,
            &[
                Value::String(owner.to_string()),
                Value::String(table_name.to_string()),
            ],
        ))?;
        let mut list = Vec::with_capacity(res.rows.len());
        for row in res.rows {
            list.push(PrivilegeDetail {
                grantee: row
                    .get(0)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                grantor: row
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                privilege: row
                    .get(2)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                grantable: row
                    .get(3)
                    .and_then(|v| v.as_str())
                    .unwrap_or("NO")
                    .to_string(),
            });
        }
        Ok(list)
    }

    fn get_ddl(&mut self, owner: &str, object_type: &ObjectType, name: &str) -> Result<String> {
        let sql = "SELECT DBMS_METADATA.GET_DDL(:1, :2, :3) FROM DUAL";
        if let Ok(res) = self.rt.block_on(self.conn.query(
            sql,
            &[
                Value::String(object_type.as_str().to_string()),
                Value::String(name.to_string()),
                Value::String(owner.to_string()),
            ],
        )) && let Some(val) = res.rows.first().and_then(|r| r.get(0))
        {
            let ddl = convert_value(val.clone()).display_str().into_owned();
            if !ddl.trim().is_empty() {
                return Ok(ddl);
            }
        }

        // DBMS_METADATA.GET_DDL が権限不足等で失敗した場合はデータディクショナリから再構築する
        self.reconstruct_ddl_fallback(owner, object_type, name)
    }

    fn explain_plan(&mut self, sql: &str) -> Result<String> {
        let trimmed = sql.trim().trim_end_matches(';');
        let explain_sql = format!("EXPLAIN PLAN FOR {trimmed}");
        self.rt
            .block_on(self.conn.execute(&explain_sql, &[]))
            .context("EXPLAIN PLAN の実行に失敗しました")?;

        let display_sql = "SELECT PLAN_TABLE_OUTPUT FROM TABLE(DBMS_XPLAN.DISPLAY())";
        let res = self
            .rt
            .block_on(self.conn.query(display_sql, &[]))
            .context("DBMS_XPLAN.DISPLAY() の取得に失敗しました")?;
        let mut out = String::new();
        for row in res.rows {
            if let Some(line) = row.get(0).and_then(|v| v.as_str()) {
                out.push_str(line);
                out.push('\n');
            }
        }
        if out.trim().is_empty() {
            Ok("-- 実行計画が取得できませんでした。".to_string())
        } else {
            Ok(out)
        }
    }

    fn grep_database(&mut self, owner: &str, keyword: &str) -> Result<Vec<DbGrepHit>> {
        let needle = keyword.trim();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}%", needle.to_ascii_uppercase());
        let owner_upper = owner.trim().to_ascii_uppercase();
        let mut hits = Vec::new();

        // 1. オブジェクト名・テーブルコメント検索
        let obj_sql = if owner_upper.is_empty() {
            "SELECT o.OWNER, o.OBJECT_NAME, o.OBJECT_TYPE, NVL(c.COMMENTS, '') \
             FROM ALL_OBJECTS o \
             LEFT JOIN ALL_TAB_COMMENTS c ON c.OWNER = o.OWNER AND c.TABLE_NAME = o.OBJECT_NAME \
             WHERE (UPPER(o.OBJECT_NAME) LIKE :1 OR UPPER(NVL(c.COMMENTS, '')) LIKE :1) \
               AND ROWNUM <= 200 \
             ORDER BY o.OWNER, o.OBJECT_NAME"
        } else {
            "SELECT o.OWNER, o.OBJECT_NAME, o.OBJECT_TYPE, NVL(c.COMMENTS, '') \
             FROM ALL_OBJECTS o \
             LEFT JOIN ALL_TAB_COMMENTS c ON c.OWNER = o.OWNER AND c.TABLE_NAME = o.OBJECT_NAME \
             WHERE o.OWNER = :2 AND (UPPER(o.OBJECT_NAME) LIKE :1 OR UPPER(NVL(c.COMMENTS, '')) LIKE :1) \
               AND ROWNUM <= 200 \
             ORDER BY o.OBJECT_NAME"
        };
        let obj_params: Vec<Value> = if owner_upper.is_empty() {
            vec![Value::String(pattern.clone())]
        } else {
            vec![
                Value::String(pattern.clone()),
                Value::String(owner_upper.clone()),
            ]
        };
        if let Ok(res) = self.rt.block_on(self.conn.query(obj_sql, &obj_params)) {
            for row in res.rows {
                let ow = row
                    .get(0)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let nm = row
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let ty = row
                    .get(2)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let cm = row
                    .get(3)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let matched_text = if cm.is_empty() {
                    nm.clone()
                } else {
                    format!("{nm} ({cm})")
                };
                hits.push(DbGrepHit {
                    owner: ow,
                    object_name: nm,
                    object_type: ty,
                    category: "OBJECT".to_string(),
                    line_no: None,
                    matched_text,
                });
            }
        }

        // 2. カラム名・カラムコメント検索
        let col_sql = if owner_upper.is_empty() {
            "SELECT c.OWNER, c.TABLE_NAME, c.COLUMN_NAME, NVL(cm.COMMENTS, '') \
             FROM ALL_TAB_COLUMNS c \
             LEFT JOIN ALL_COL_COMMENTS cm \
               ON cm.OWNER = c.OWNER AND cm.TABLE_NAME = c.TABLE_NAME AND cm.COLUMN_NAME = c.COLUMN_NAME \
             WHERE (UPPER(c.COLUMN_NAME) LIKE :1 OR UPPER(NVL(cm.COMMENTS, '')) LIKE :1) \
               AND ROWNUM <= 200"
        } else {
            "SELECT c.OWNER, c.TABLE_NAME, c.COLUMN_NAME, NVL(cm.COMMENTS, '') \
             FROM ALL_TAB_COLUMNS c \
             LEFT JOIN ALL_COL_COMMENTS cm \
               ON cm.OWNER = c.OWNER AND cm.TABLE_NAME = c.TABLE_NAME AND cm.COLUMN_NAME = c.COLUMN_NAME \
             WHERE c.OWNER = :2 AND (UPPER(c.COLUMN_NAME) LIKE :1 OR UPPER(NVL(cm.COMMENTS, '')) LIKE :1) \
               AND ROWNUM <= 200"
        };
        if let Ok(res) = self.rt.block_on(self.conn.query(col_sql, &obj_params)) {
            for row in res.rows {
                let ow = row
                    .get(0)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let tbl = row
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let col = row
                    .get(2)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let cm = row
                    .get(3)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let matched_text = if cm.is_empty() {
                    format!("{tbl}.{col}")
                } else {
                    format!("{tbl}.{col} ({cm})")
                };
                hits.push(DbGrepHit {
                    owner: ow,
                    object_name: tbl,
                    object_type: "TABLE".to_string(),
                    category: "COLUMN".to_string(),
                    line_no: None,
                    matched_text,
                });
            }
        }

        // 3. ALL_SOURCE ソースコード検索（行番号付き）
        let src_sql = if owner_upper.is_empty() {
            "SELECT OWNER, NAME, TYPE, LINE, TEXT FROM ALL_SOURCE \
             WHERE UPPER(TEXT) LIKE :1 AND ROWNUM <= 200 \
             ORDER BY OWNER, NAME, LINE"
        } else {
            "SELECT OWNER, NAME, TYPE, LINE, TEXT FROM ALL_SOURCE \
             WHERE OWNER = :2 AND UPPER(TEXT) LIKE :1 AND ROWNUM <= 200 \
             ORDER BY NAME, LINE"
        };
        if let Ok(res) = self.rt.block_on(self.conn.query(src_sql, &obj_params)) {
            for row in res.rows {
                let ow = row
                    .get(0)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let nm = row
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let ty = row
                    .get(2)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let line = row
                    .get(3)
                    .and_then(|v| convert_value(v.clone()).display_str().parse::<usize>().ok());
                let text = row
                    .get(4)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                hits.push(DbGrepHit {
                    owner: ow,
                    object_name: nm,
                    object_type: ty,
                    category: "SOURCE".to_string(),
                    line_no: line,
                    matched_text: text,
                });
            }
        }

        Ok(hits)
    }

    fn load_table_for_edit(
        &mut self,
        owner: &str,
        table_name: &str,
        where_clause: &str,
        order_by: &str,
        fetch_limit: usize,
    ) -> Result<EditableTableData> {
        let start = Instant::now();
        let tbl_ident = if owner.trim().is_empty() {
            quote_identifier(table_name, SqlDialect::Oracle)
        } else {
            format!(
                "{}.{}",
                quote_identifier(owner, SqlDialect::Oracle),
                quote_identifier(table_name, SqlDialect::Oracle)
            )
        };

        let mut suffix = String::new();
        if !where_clause.trim().is_empty() {
            suffix.push_str(&format!(" WHERE {}", where_clause.trim()));
        }
        if !order_by.trim().is_empty() {
            suffix.push_str(&format!(" ORDER BY {}", order_by.trim()));
        }

        // ROWIDTOCHAR で行識別文字列を先行取得し、ROWID の無いビュー等では NULL へフォールバックする
        let rowid_sql = format!(
            "SELECT ROWIDTOCHAR(t.ROWID) AS \"_QUQU_ROWID\", t.* FROM {tbl_ident} t{suffix}"
        );
        let fallback_sql = format!(
            "SELECT CAST(NULL AS VARCHAR2(32)) AS \"_QUQU_ROWID\", t.* FROM {tbl_ident} t{suffix}"
        );

        let initial = match self.rt.block_on(self.conn.query(&rowid_sql, &[])) {
            Ok(res) => res,
            Err(_) => self.rt.block_on(self.conn.query(&fallback_sql, &[]))?,
        };

        let columns_info = initial.columns.clone();
        let mut cursor_id = initial.cursor_id;
        let mut has_more = initial.has_more_rows;
        let columns = Self::convert_columns(columns_info.get(1..).unwrap_or(&[]));

        let mut rs = ResultSet::with_columns(columns.clone());
        rs.source_sql = Some(format!("SELECT * FROM {tbl_ident}{suffix}"));
        let mut row_keys = Vec::new();

        let extract_rows =
            |rows: Vec<Row>, rs: &mut ResultSet, row_keys: &mut Vec<Option<RowKey>>| {
                for row in rows {
                    let mut vals = row.into_values().into_iter();
                    let key = match vals.next() {
                        Some(Value::String(s)) if !s.is_empty() => Some(RowKey::RowId(s)),
                        Some(Value::RowId(r)) => match r.to_string() {
                            Some(s) if !s.is_empty() => Some(RowKey::RowId(s)),
                            _ => None,
                        },
                        _ => None,
                    };
                    row_keys.push(key);
                    let cells = vals.map(convert_value).collect();
                    rs.push_row(cells);
                }
            };

        extract_rows(initial.rows, &mut rs, &mut row_keys);
        let limit = if fetch_limit == 0 {
            usize::MAX
        } else {
            fetch_limit
        };

        while has_more && rs.row_count < limit {
            if self.cancel_flag.load(Ordering::Relaxed) {
                anyhow::bail!("ユーザー操作によりテーブル読込がキャンセルされました。");
            }
            let remaining = (limit - rs.row_count).min(500) as u32;
            let next =
                self.rt
                    .block_on(self.conn.fetch_more(cursor_id, &columns_info, remaining))?;
            cursor_id = next.cursor_id;
            has_more = next.has_more_rows;
            if next.rows.is_empty() {
                break;
            }
            extract_rows(next.rows, &mut rs, &mut row_keys);
        }
        rs.has_more = has_more && cursor_id > 0;
        rs.elapsed_ms = start.elapsed().as_millis() as u64;

        // 仮想列（ALL_TAB_COLS.VIRTUAL_COLUMN = 'YES'）および更新可能ビュー（ALL_UPDATABLE_COLUMNS）を判定する
        let col_editable = self.detect_editable_columns(owner, table_name, &columns);

        Ok(EditableTableData {
            dialect: SqlDialect::Oracle,
            owner: owner.to_string(),
            table_name: table_name.to_string(),
            where_clause: where_clause.to_string(),
            order_by: order_by.to_string(),
            columns,
            col_editable,
            row_keys,
            result: rs,
        })
    }

    fn apply_dml_batch(&mut self, dmls: &[ParameterizedDml]) -> Result<usize> {
        if dmls.is_empty() {
            return Ok(0);
        }
        // 更新トランザクション中の誤フェッチを防ぐため保持カーソルを閉じる
        self.pending_cursor = None;
        // バッチ全体を SAVEPOINT で保護し、途中の制約違反や期待行数不一致時はバッチ前まで巻き戻す
        self.rt
            .block_on(self.conn.savepoint("ququ_grid_apply"))
            .context("Oracle SAVEPOINT 開始に失敗しました")?;

        let mut total_affected = 0usize;
        for dml in dmls {
            let params: Vec<Value> = dml.params.iter().map(cell_to_oracle_value).collect();
            let exec_res = self
                .rt
                .block_on(self.conn.execute_dml_sql(&dml.sql, &params));
            let affected = match exec_res {
                Ok(cnt) => cnt,
                Err(e) => {
                    let _ = self
                        .rt
                        .block_on(self.conn.rollback_to_savepoint("ququ_grid_apply"));
                    return Err(e).with_context(|| {
                        format!(
                            "Oracle DML 実行に失敗し SAVEPOINT へロールバックしました: {}",
                            dml.preview_sql
                        )
                    });
                }
            };

            if dml.expect_one_row && affected != 1 {
                let _ = self
                    .rt
                    .block_on(self.conn.rollback_to_savepoint("ququ_grid_apply"));
                anyhow::bail!(
                    "対象行の整合性エラー: 1 行の予定が {affected} 行に影響したため SAVEPOINT へロールバックしました: {}",
                    dml.preview_sql
                );
            }
            total_affected += affected as usize;
        }

        // 自動 COMMIT せず未コミット件数のみ加算してユーザーの手動確定を待つ
        self.uncommitted_ops += dmls.len();
        Ok(total_affected)
    }

    fn db_info(&self) -> String {
        format!("Oracle ({})", self.target_label)
    }
}

/// QuQuSQL の [`CellValue`] を `oracle-rs` のバインド用 [`Value`] へ変換する。
fn cell_to_oracle_value(cell: &CellValue) -> Value {
    use oracle_rs::types::{OracleDate, OracleNumber};
    match cell {
        CellValue::Null => Value::Null,
        CellValue::Bool(b) => Value::Boolean(*b),
        CellValue::Int(i) => Value::Integer(*i),
        CellValue::Float(f) => Value::Float(*f),
        CellValue::Decimal(s) => Value::Number(OracleNumber::new(s.trim())),
        CellValue::Text(s) => Value::String(s.to_string()),
        CellValue::DateTime(s) => {
            if let Some((date_part, time_part)) = s.trim().split_once(' ')
                && let Some((y_s, m_s, d_s)) = split3(date_part, '-')
                && let Some((hh_s, mm_s, ss_s)) = split3(time_part, ':')
                && let (Ok(y), Ok(m), Ok(d), Ok(hh), Ok(mm), Ok(ss)) = (
                    y_s.parse::<i32>(),
                    m_s.parse::<u8>(),
                    d_s.parse::<u8>(),
                    hh_s.parse::<u8>(),
                    mm_s.parse::<u8>(),
                    ss_s.parse::<u8>(),
                )
            {
                Value::Date(OracleDate::new(y, m, d, hh, mm, ss))
            } else {
                Value::String(s.to_string())
            }
        }
        CellValue::Bytes(b) => Value::Bytes(b.to_vec()),
    }
}

/// 区切り文字で厳密に 3 分割する補助関数。
fn split3(s: &str, delim: char) -> Option<(&str, &str, &str)> {
    let mut parts = s.split(delim);
    let a = parts.next()?;
    let b = parts.next()?;
    let c = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

/// `oracle-rs` の `Value` を QuQuSQL の省メモリ `CellValue`（ISO 日時・厳密 NUMBER 保持）へ変換する。
fn convert_value(val: Value) -> CellValue {
    match val {
        Value::Null => CellValue::Null,
        Value::String(s) => CellValue::Text(CompactString::from(s)),
        Value::Bytes(b) => CellValue::Bytes(b.into()),
        Value::Integer(i) => CellValue::Int(i),
        Value::Float(f) => CellValue::Float(f),
        // NUMBER は 16 桁以上の桁落ちを防ぐため文字列のまま保持する
        Value::Number(n) => CellValue::Decimal(CompactString::from(n.as_str())),
        Value::Date(d) => {
            let mut s = CompactString::default();
            let _ = write!(
                s,
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                d.year, d.month, d.day, d.hour, d.minute, d.second
            );
            CellValue::DateTime(s)
        }
        Value::Timestamp(ts) => {
            let mut s = CompactString::default();
            let _ = write!(
                s,
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                ts.year, ts.month, ts.day, ts.hour, ts.minute, ts.second
            );
            if ts.microsecond > 0 {
                let _ = write!(s, ".{:06}", ts.microsecond);
            }
            if ts.has_timezone() {
                let _ = write!(s, " {:+03}:{:02}", ts.tz_hour_offset, ts.tz_minute_offset);
            }
            CellValue::DateTime(s)
        }
        Value::Boolean(b) => CellValue::Bool(b),
        Value::RowId(r) => match r.to_string() {
            Some(s) => CellValue::Text(CompactString::from(s)),
            None => CellValue::Null,
        },
        other => CellValue::Text(CompactString::from(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ququ_core::EnvironmentTier;

    #[test]
    fn builds_direct_oracle_config() {
        let mut profile = ConnectionProfile::new_template(
            EnvironmentTier::Development,
            ququ_core::DbType::Oracle,
        );
        profile.host = "db.internal".to_string();
        profile.port = 1521;
        profile.service_name = "FREEPDB1".to_string();
        profile.username = "SCOTT".to_string();

        let creds = ConnectCredentials {
            password: Some("tiger".to_string()),
        };

        let cfg = build_oracle_config(&profile, &creds, None).unwrap();
        assert_eq!(cfg.host, "db.internal");
        assert_eq!(cfg.port, 1521);
        assert_eq!(cfg.service.service_name(), Some("FREEPDB1"));
        assert_eq!(cfg.username, "SCOTT");
    }

    #[test]
    fn validates_missing_direct_fields_and_resolves_tns_file() {
        let mut prof = ConnectionProfile::new_template(
            EnvironmentTier::Development,
            ququ_core::DbType::Oracle,
        );
        let creds = ConnectCredentials {
            password: Some("pw".to_string()),
        };

        // ユーザー名未入力はエラー
        assert!(build_oracle_config(&prof, &creds, None).is_err());

        // ホスト未入力はエラー
        prof.username = "SCOTT".to_string();
        prof.host = "   ".to_string();
        assert!(build_oracle_config(&prof, &creds, None).is_err());

        // TNS ファイルからの SERVICE_NAME / SID 解決
        let temp_dir = std::env::temp_dir().join("ququ_tns_test");
        let _ = std::fs::create_dir_all(&temp_dir);
        let tns_file = temp_dir.join("tnsnames.ora");
        std::fs::write(
            &tns_file,
            r#"
SVC_ALIAS = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=10.0.0.1)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=MYSVC)))
SID_ALIAS = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=10.0.0.2)(PORT=1522))(CONNECT_DATA=(SID=MYSID)))
"#,
        )
        .unwrap();

        prof.connect_mode = OracleConnectMode::Tns;
        prof.tns_name = "SVC_ALIAS".to_string();
        let cfg1 = build_oracle_config(&prof, &creds, Some(tns_file.to_str().unwrap())).unwrap();
        assert_eq!(cfg1.host, "10.0.0.1");
        assert_eq!(cfg1.service.service_name(), Some("MYSVC"));

        prof.tns_name = "SID_ALIAS".to_string();
        let cfg2 = build_oracle_config(&prof, &creds, Some(tns_file.to_str().unwrap())).unwrap();
        assert_eq!(cfg2.port, 1522);
        assert_eq!(cfg2.service.sid(), Some("MYSID"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn converts_oracle_values_preserving_number_precision_and_iso_dates() {
        use oracle_rs::types::{OracleDate, OracleNumber, OracleTimestamp};

        let big_num = Value::Number(OracleNumber::new("9999999999999999999912345"));
        assert_eq!(
            convert_value(big_num),
            CellValue::Decimal(CompactString::from("9999999999999999999912345"))
        );

        let dt = Value::Date(OracleDate::new(2026, 11, 27, 9, 5, 3));
        assert_eq!(
            convert_value(dt),
            CellValue::DateTime(CompactString::from("2026-11-27 09:05:03"))
        );

        let ts = Value::Timestamp(OracleTimestamp::with_timezone(
            2026, 11, 27, 14, 30, 0, 123000, 9, 0,
        ));
        assert_eq!(
            convert_value(ts),
            CellValue::DateTime(CompactString::from("2026-11-27 14:30:00.123000 +09:00"))
        );

        assert_eq!(convert_value(Value::Null), CellValue::Null);
        assert_eq!(convert_value(Value::Boolean(false)), CellValue::Bool(false));
    }

    #[test]
    fn converts_cell_value_to_oracle_bind_value() {
        use oracle_rs::types::OracleDate;
        assert!(matches!(
            cell_to_oracle_value(&CellValue::Null),
            Value::Null
        ));
        assert!(matches!(
            cell_to_oracle_value(&CellValue::Int(42)),
            Value::Integer(42)
        ));
        assert!(matches!(
            cell_to_oracle_value(&CellValue::Decimal("123.45".into())),
            Value::Number(ref n) if n.as_str() == "123.45"
        ));
        assert!(matches!(
            cell_to_oracle_value(&CellValue::DateTime("2026-11-27 10:20:30".into())),
            Value::Date(d) if d == OracleDate::new(2026, 11, 27, 10, 20, 30)
        ));
    }

    #[test]
    fn builds_fallback_table_ddl_from_dictionary_metadata() {
        let cols = vec![
            ColumnDetail {
                name: "EMPNO".into(),
                data_type: "NUMBER".into(),
                length: "4".into(),
                nullable: false,
                is_pk: true,
                comments: String::new(),
            },
            ColumnDetail {
                name: "ENAME".into(),
                data_type: "VARCHAR2".into(),
                length: "50".into(),
                nullable: true,
                is_pk: false,
                comments: String::new(),
            },
            ColumnDetail {
                name: "HIREDATE".into(),
                data_type: "DATE".into(),
                length: "7".into(),
                nullable: true,
                is_pk: false,
                comments: String::new(),
            },
        ];
        let cons = vec![ConstraintDetail {
            name: "PK_EMP".into(),
            constraint_type: "PRIMARY KEY".into(),
            columns: "EMPNO".into(),
            detail: String::new(),
            status: "ENABLED".into(),
        }];
        let idxs = vec![
            IndexDetail {
                name: "PK_EMP".into(),
                uniqueness: "UNIQUE".into(),
                index_type: "NORMAL".into(),
                columns: "EMPNO".into(),
                status: "VALID".into(),
            },
            IndexDetail {
                name: "IDX_EMP_NAME".into(),
                uniqueness: "NONUNIQUE".into(),
                index_type: "NORMAL".into(),
                columns: "ENAME".into(),
                status: "VALID".into(),
            },
        ];

        let ddl = build_table_ddl_from_metadata("SCOTT", "EMP", &cols, &cons, &idxs);
        assert!(ddl.contains("CREATE TABLE SCOTT.EMP ("));
        assert!(ddl.contains("EMPNO NUMBER(4) NOT NULL"));
        assert!(ddl.contains("ENAME VARCHAR2(50)"));
        assert!(ddl.contains("HIREDATE DATE"));
        assert!(ddl.contains("CONSTRAINT PK_EMP PRIMARY KEY (EMPNO)"));
        assert!(ddl.contains("CREATE INDEX IDX_EMP_NAME ON SCOTT.EMP (ENAME);"));
    }

    #[test]
    #[ignore = "Oracle 実機接続環境が必要な統合テスト"]
    fn live_oracle_smoke_test() {
        let host = std::env::var("QUQU_ORACLE_HOST").unwrap();
        let service = std::env::var("QUQU_ORACLE_SERVICE").unwrap();
        let user = std::env::var("QUQU_ORACLE_USER").unwrap();
        let password = std::env::var("QUQU_ORACLE_PASS").unwrap();

        let mut profile = ConnectionProfile::new_template(
            EnvironmentTier::Development,
            ququ_core::DbType::Oracle,
        );
        profile.host = host;
        profile.service_name = service;
        profile.username = user;

        let creds = ConnectCredentials {
            password: Some(password),
        };
        let mut sess = OracleSession::connect(&profile, &creds, None).unwrap();
        let rs = sess.execute_query("SELECT 1 FROM DUAL", 10).unwrap();
        assert_eq!(rs.row_count, 1);
    }
}
