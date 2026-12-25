//! `rusqlite`（bundled）を用いた SQLite データベースドライバ実装。
//!
//! デフォルトで自動コミットを無効化するため、DML 実行前に明示的な
//! `BEGIN TRANSACTION` を開始し、ユーザー操作でのみ確定・取消します。

#![warn(missing_docs)]

use anyhow::{Context, Result};
use compact_str::CompactString;
use ququ_core::{
    CellValue, ColumnDetail, ColumnMeta, ConstraintDetail, DbGrepHit, EditableTableData,
    IndexDetail, ObjectType, ParameterizedDml, PrivilegeDetail, ResultSet, RowKey, SchemaObject,
    SqlDialect, TriggerDetail, quote_identifier,
};
use ququ_db::DbSession;
use rusqlite::{Connection, types::ValueRef};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// SQLite データベースセッション。
///
/// 接続直後は自動コミット状態だが、更新系 DML や直接編集バッチを実行する直前に
/// 明示的な `BEGIN TRANSACTION` を発行することで、ユーザーの `COMMIT` / `ROLLBACK` 操作まで
/// 未コミット変更を安全に保持する。
pub struct SqliteSession {
    /// `rusqlite` 接続ハンドル
    conn: Connection,
    /// UI 表示用の接続先ラベル（ファイルパスまたは `:memory:`）
    target_label: String,
    /// 現在トランザクション内で実行した未コミット DML 操作数
    uncommitted_ops: usize,
    /// フェッチループ中に外部スレッドから参照される中断フラグ
    cancel_flag: Arc<AtomicBool>,
}

impl SqliteSession {
    /// 指定パスの SQLite ファイル（空文字または `:memory:` ならインメモリ）を開く。
    pub fn open(file_path: &str) -> Result<Self> {
        let trimmed = file_path.trim();
        let conn = if trimmed.is_empty() || trimmed == ":memory:" {
            Connection::open_in_memory().context("インメモリ SQLite の起動に失敗しました")?
        } else {
            Connection::open(trimmed)
                .with_context(|| format!("SQLite ファイルを開けません: {trimmed}"))?
        };
        let label = if trimmed.is_empty() {
            ":memory:".to_string()
        } else {
            trimmed.to_string()
        };
        Ok(Self {
            conn,
            target_label: label,
            uncommitted_ops: 0,
            cancel_flag: Arc::new(AtomicBool::new(false)),
        })
    }

    /// 自動コミット状態のままであれば、手動トランザクションを開始して不意な確定を防ぐ。
    fn ensure_manual_tx(&mut self) -> Result<()> {
        if self.conn.is_autocommit() {
            self.conn
                .execute_batch("BEGIN TRANSACTION;")
                .context("手動トランザクション開始に失敗しました")?;
        }
        Ok(())
    }

    /// 指定されたオフセットと上限件数で SELECT クエリを実行し、結果セットを構築する。
    ///
    /// SQLite のカーソルは前進のみのため、追加フェッチ時は `offset` 行分を読み飛ばしたうえで
    /// 最大 `limit` 件（`0` の場合は無制限）を取得し、さらに後続行が存在すれば `has_more = true` を設定する。
    fn run_query_window(&mut self, sql: &str, offset: usize, limit: usize) -> Result<ResultSet> {
        let start = Instant::now();
        let mut stmt = self.conn.prepare(sql)?;
        let col_count = stmt.column_count();
        let columns: Vec<ColumnMeta> = stmt
            .column_names()
            .map(|name| ColumnMeta {
                name: CompactString::from(name),
                data_type: CompactString::new(""),
                nullable: true,
            })
            .collect();

        let mut rs = ResultSet::with_columns(columns);
        rs.source_sql = Some(sql.to_string());

        let mut rows = stmt.query([])?;
        // 追加フェッチ時は指定オフセットまで読み飛ばす
        let mut skipped = 0usize;
        while skipped < offset {
            if rows.next()?.is_none() {
                rs.elapsed_ms = start.elapsed().as_millis() as u64;
                return Ok(rs);
            }
            skipped += 1;
        }

        let max_rows = if limit == 0 { usize::MAX } else { limit };
        while let Some(row) = rows.next()? {
            if self.cancel_flag.load(Ordering::Relaxed) {
                anyhow::bail!("ユーザー操作によりクエリ実行がキャンセルされました。");
            }
            if rs.row_count >= max_rows {
                // 上限件数に達したため、さらに後続行が存在することを記録して一旦停止する
                rs.has_more = true;
                break;
            }
            let mut vals = Vec::with_capacity(col_count);
            for col_idx in 0..col_count {
                let cell = match row.get_ref(col_idx)? {
                    ValueRef::Null => CellValue::Null,
                    ValueRef::Integer(i) => CellValue::Int(i),
                    ValueRef::Real(f) => CellValue::Float(f),
                    ValueRef::Text(bytes) => {
                        let s = String::from_utf8_lossy(bytes);
                        CellValue::Text(CompactString::from(s.as_ref()))
                    }
                    ValueRef::Blob(bytes) => CellValue::Bytes(bytes.into()),
                };
                vals.push(cell);
            }
            rs.push_row(vals);
        }

        rs.elapsed_ms = start.elapsed().as_millis() as u64;
        Ok(rs)
    }
}

impl DbSession for SqliteSession {
    /// `rusqlite::InterruptHandle` を利用して、実行中の SQLite クエリへ即座に割り込みを掛けるフックを返す。
    fn cancel_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        let handle = self.conn.get_interrupt_handle();
        Some(Arc::new(move || {
            handle.interrupt();
        }))
    }

    fn set_cancel_flag(&mut self, flag: Arc<AtomicBool>) {
        self.cancel_flag = flag;
    }

    fn execute_query(&mut self, sql: &str, fetch_limit: usize) -> Result<ResultSet> {
        self.run_query_window(sql, 0, fetch_limit)
    }

    fn fetch_more(&mut self, sql: &str, offset: usize, limit: usize) -> Result<ResultSet> {
        self.run_query_window(sql, offset, limit)
    }

    fn execute_dml(&mut self, sql: &str) -> Result<u64> {
        self.ensure_manual_tx()?;
        let affected = self.conn.execute(sql, [])? as u64;
        self.uncommitted_ops += 1;
        Ok(affected)
    }

    fn execute_ddl(&mut self, sql: &str) -> Result<()> {
        self.conn.execute_batch(sql)?;
        Ok(())
    }

    fn commit(&mut self) -> Result<()> {
        if !self.conn.is_autocommit() {
            self.conn.execute_batch("COMMIT;")?;
        }
        self.uncommitted_ops = 0;
        Ok(())
    }

    fn rollback(&mut self) -> Result<()> {
        if !self.conn.is_autocommit() {
            self.conn.execute_batch("ROLLBACK;")?;
        }
        self.uncommitted_ops = 0;
        Ok(())
    }

    fn has_uncommitted_changes(&self) -> bool {
        !self.conn.is_autocommit() && self.uncommitted_ops > 0
    }

    fn uncommitted_count(&self) -> usize {
        if self.conn.is_autocommit() {
            0
        } else {
            self.uncommitted_ops
        }
    }

    fn list_owners(&mut self) -> Result<Vec<String>> {
        // SQLite の標準メインデータベース名
        Ok(vec!["main".to_string()])
    }

    fn list_objects(&mut self, owner: &str, object_type: &ObjectType) -> Result<Vec<SchemaObject>> {
        let type_filter = match object_type {
            ObjectType::Table => "table",
            ObjectType::View => "view",
            ObjectType::Index => "index",
            ObjectType::Trigger => "trigger",
            _ => return Ok(Vec::new()),
        };
        let mut stmt = self.conn.prepare(
            "SELECT name FROM sqlite_master WHERE type = ?1 AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?;
        let rows = stmt.query_map([type_filter], |row| row.get::<_, String>(0))?;
        let mut list = Vec::new();
        for name_res in rows {
            let name = name_res?;
            list.push(SchemaObject {
                owner: owner.to_string(),
                name,
                object_type: object_type.clone(),
                comments: String::new(),
            });
        }
        Ok(list)
    }

    fn list_columns(&mut self, _owner: &str, table_name: &str) -> Result<Vec<ColumnDetail>> {
        let escaped = table_name.replace('"', "\"\"");
        let sql = format!("PRAGMA table_info(\"{escaped}\")");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| {
            let name: String = row.get(1)?;
            let raw_type: String = row.get(2)?;
            let (data_type, length) = split_type_and_length(&raw_type);
            let notnull: i64 = row.get(3)?;
            let pk: i64 = row.get(5)?;
            Ok(ColumnDetail {
                name,
                data_type,
                length,
                nullable: notnull == 0,
                is_pk: pk > 0,
                comments: String::new(),
            })
        })?;

        let mut cols = Vec::new();
        for col in rows {
            cols.push(col?);
        }
        Ok(cols)
    }

    fn list_indexes(&mut self, _owner: &str, table_name: &str) -> Result<Vec<IndexDetail>> {
        let escaped = table_name.replace('"', "\"\"");
        let sql = format!("PRAGMA index_list(\"{escaped}\")");
        let mut stmt = self.conn.prepare(&sql)?;
        let raw_list: Vec<(String, i64, String)> = stmt
            .query_map([], |row| Ok((row.get(1)?, row.get(2)?, row.get(3)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut indexes = Vec::with_capacity(raw_list.len());
        for (idx_name, unique_flag, origin) in raw_list {
            let esc_idx = idx_name.replace('"', "\"\"");
            let info_sql = format!("PRAGMA index_info(\"{esc_idx}\")");
            let mut info_stmt = self.conn.prepare(&info_sql)?;
            let col_names: Vec<String> = info_stmt
                .query_map([], |row| row.get::<_, Option<String>>(2))?
                .filter_map(|r| r.ok().flatten())
                .collect();
            let idx_type = match origin.as_str() {
                "pk" => "PRIMARY KEY",
                "u" => "UNIQUE CONSTRAINT",
                _ => "NORMAL",
            };
            indexes.push(IndexDetail {
                name: idx_name,
                uniqueness: if unique_flag != 0 {
                    "UNIQUE".to_string()
                } else {
                    "NONUNIQUE".to_string()
                },
                index_type: idx_type.to_string(),
                columns: col_names.join(", "),
                status: "VALID".to_string(),
            });
        }
        Ok(indexes)
    }

    fn list_constraints(&mut self, owner: &str, table_name: &str) -> Result<Vec<ConstraintDetail>> {
        let mut result = Vec::new();

        // 1. PRIMARY KEY
        let cols = self.list_columns(owner, table_name)?;
        let pk_cols: Vec<String> = cols
            .iter()
            .filter(|c| c.is_pk)
            .map(|c| c.name.clone())
            .collect();
        if !pk_cols.is_empty() {
            result.push(ConstraintDetail {
                name: format!("PK_{table_name}"),
                constraint_type: "PRIMARY KEY".to_string(),
                columns: pk_cols.join(", "),
                detail: String::new(),
                status: "ENABLED".to_string(),
            });
        }

        // 2. UNIQUE インデックス由来制約
        for idx in self.list_indexes(owner, table_name)? {
            if idx.uniqueness == "UNIQUE" && idx.index_type != "PRIMARY KEY" {
                result.push(ConstraintDetail {
                    name: idx.name,
                    constraint_type: "UNIQUE".to_string(),
                    columns: idx.columns,
                    detail: String::new(),
                    status: "ENABLED".to_string(),
                });
            }
        }

        // 3. FOREIGN KEY (`PRAGMA foreign_key_list`)
        let escaped = table_name.replace('"', "\"\"");
        let fk_sql = format!("PRAGMA foreign_key_list(\"{escaped}\")");
        let mut stmt = self.conn.prepare(&fk_sql)?;
        struct FkGroup {
            ref_table: String,
            from_cols: Vec<String>,
            to_cols: Vec<String>,
            on_update: String,
            on_delete: String,
        }
        let mut fk_groups: std::collections::BTreeMap<i64, FkGroup> =
            std::collections::BTreeMap::new();
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
            ))
        })?;
        for r in rows {
            let (id, ref_table, from_col, to_col, on_update, on_delete) = r?;
            let entry = fk_groups.entry(id).or_insert_with(|| FkGroup {
                ref_table,
                from_cols: Vec::new(),
                to_cols: Vec::new(),
                on_update,
                on_delete,
            });
            entry.from_cols.push(from_col);
            if let Some(tc) = to_col {
                entry.to_cols.push(tc);
            }
        }
        for (id, fk) in fk_groups {
            let ref_desc = if fk.to_cols.is_empty() {
                format!("REFERENCES {}", fk.ref_table)
            } else {
                format!(
                    "REFERENCES {}({}) [ON UPDATE {}, ON DELETE {}]",
                    fk.ref_table,
                    fk.to_cols.join(", "),
                    fk.on_update,
                    fk.on_delete
                )
            };
            result.push(ConstraintDetail {
                name: format!("FK_{table_name}_{id}"),
                constraint_type: "FOREIGN KEY".to_string(),
                columns: fk.from_cols.join(", "),
                detail: ref_desc,
                status: "ENABLED".to_string(),
            });
        }

        Ok(result)
    }

    fn list_referencing_constraints(
        &mut self,
        owner: &str,
        table_name: &str,
    ) -> Result<Vec<ConstraintDetail>> {
        let tables = self.list_objects(owner, &ObjectType::Table)?;
        let mut refs = Vec::new();
        for tbl in tables {
            let escaped = tbl.name.replace('"', "\"\"");
            let fk_sql = format!("PRAGMA foreign_key_list(\"{escaped}\")");
            let mut stmt = self.conn.prepare(&fk_sql)?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            })?;
            for r in rows {
                let (id, target_tbl, from_col, to_col) = r?;
                if target_tbl.eq_ignore_ascii_case(table_name) {
                    refs.push(ConstraintDetail {
                        name: format!("FK_{}_{id}", tbl.name),
                        constraint_type: "FOREIGN KEY".to_string(),
                        columns: format!("{}.{}", tbl.name, from_col),
                        detail: format!(
                            "-> {}.{}",
                            table_name,
                            to_col.unwrap_or_else(|| "(PK)".to_string())
                        ),
                        status: "ENABLED".to_string(),
                    });
                }
            }
        }
        Ok(refs)
    }

    fn list_triggers(&mut self, _owner: &str, table_name: &str) -> Result<Vec<TriggerDetail>> {
        let mut stmt = self.conn.prepare(
            "SELECT name, COALESCE(sql, '') FROM sqlite_master WHERE type = 'trigger' AND lower(tbl_name) = lower(?1) ORDER BY name",
        )?;
        let rows = stmt.query_map([table_name], |row| {
            let name: String = row.get(0)?;
            let sql: String = row.get(1)?;
            let upper = sql.to_ascii_uppercase();
            let timing = if upper.contains("BEFORE") {
                "BEFORE"
            } else if upper.contains("INSTEAD OF") {
                "INSTEAD OF"
            } else {
                "AFTER"
            };
            let event = if upper.contains("INSERT") {
                "INSERT"
            } else if upper.contains("UPDATE") {
                "UPDATE"
            } else if upper.contains("DELETE") {
                "DELETE"
            } else {
                "UNKNOWN"
            };
            Ok(TriggerDetail {
                name,
                trigger_type: timing.to_string(),
                triggering_event: event.to_string(),
                status: "ENABLED".to_string(),
            })
        })?;
        let mut triggers = Vec::new();
        for r in rows {
            triggers.push(r?);
        }
        Ok(triggers)
    }

    fn list_privileges(&mut self, _owner: &str, _table_name: &str) -> Result<Vec<PrivilegeDetail>> {
        // SQLite はオブジェクト単位の GRANT/REVOKE 権限を持たない
        Ok(Vec::new())
    }

    fn get_ddl(&mut self, _owner: &str, _object_type: &ObjectType, name: &str) -> Result<String> {
        let sql: Option<String> = self
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = ?1 LIMIT 1",
                [name],
                |row| row.get(0),
            )
            .ok();
        Ok(sql.unwrap_or_else(|| format!("-- DDL が見つかりません: {name}")))
    }

    fn explain_plan(&mut self, sql: &str) -> Result<String> {
        let explain_sql = format!("EXPLAIN QUERY PLAN {}", sql.trim().trim_end_matches(';'));
        let mut stmt = self.conn.prepare(&explain_sql)?;
        let rows: Vec<(i64, i64, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(3)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        // parent 関係を辿ってツリー深さを計算し、インデントテキストを組み立てる
        let parent_map: std::collections::HashMap<i64, i64> =
            rows.iter().map(|&(id, parent, _)| (id, parent)).collect();
        let mut out = String::from("QUERY PLAN (SQLite EXPLAIN QUERY PLAN)\n");
        for (id, parent, detail) in &rows {
            let mut depth = 0usize;
            let mut cur = *parent;
            while cur != 0 && depth < 16 {
                depth += 1;
                cur = parent_map.get(&cur).copied().unwrap_or(0);
            }
            let indent = "  ".repeat(depth);
            out.push_str(&format!("{indent}|-- [{id}] {detail}\n"));
        }
        Ok(out)
    }

    fn grep_database(&mut self, owner: &str, keyword: &str) -> Result<Vec<DbGrepHit>> {
        let needle = keyword.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let owner_label = if owner.trim().is_empty() {
            "main".to_string()
        } else {
            owner.to_string()
        };

        let mut stmt = self.conn.prepare(
            "SELECT type, name, COALESCE(sql, '') FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name",
        )?;
        let entries: Vec<(String, String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut hits = Vec::new();
        for (obj_type, name, sql_body) in entries {
            let ty_upper = obj_type.to_ascii_uppercase();
            if name.to_ascii_lowercase().contains(&needle) {
                hits.push(DbGrepHit {
                    owner: owner_label.clone(),
                    object_name: name.clone(),
                    object_type: ty_upper.clone(),
                    category: "OBJECT".to_string(),
                    line_no: None,
                    matched_text: name.clone(),
                });
            }
            for (idx, line) in sql_body.lines().enumerate() {
                if line.to_ascii_lowercase().contains(&needle) {
                    hits.push(DbGrepHit {
                        owner: owner_label.clone(),
                        object_name: name.clone(),
                        object_type: ty_upper.clone(),
                        category: "SOURCE".to_string(),
                        line_no: Some(idx + 1),
                        matched_text: line.trim().to_string(),
                    });
                }
            }
            if (ty_upper == "TABLE" || ty_upper == "VIEW")
                && let Ok(cols) = self.list_columns(&owner_label, &name)
            {
                for col in cols {
                    if col.name.to_ascii_lowercase().contains(&needle) {
                        hits.push(DbGrepHit {
                            owner: owner_label.clone(),
                            object_name: name.clone(),
                            object_type: ty_upper.clone(),
                            category: "COLUMN".to_string(),
                            line_no: None,
                            matched_text: format!("{}.{} ({})", name, col.name, col.data_type),
                        });
                    }
                }
            }
            if hits.len() >= 500 {
                break;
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
            quote_identifier(table_name, SqlDialect::Sqlite)
        } else {
            format!(
                "{}.{}",
                quote_identifier(owner, SqlDialect::Sqlite),
                quote_identifier(table_name, SqlDialect::Sqlite)
            )
        };

        let mut suffix = String::new();
        if !where_clause.trim().is_empty() {
            suffix.push_str(&format!(" WHERE {}", where_clause.trim()));
        }
        if !order_by.trim().is_empty() {
            suffix.push_str(&format!(" ORDER BY {}", order_by.trim()));
        }

        // ROWID 付きの取得クエリがプリペア可能かを検査し、WITHOUT ROWID テーブルやビューには
        // NULL プレースホルダへフォールバックすることで閲覧専用として安全に開けるようにする
        let rowid_sql = format!("SELECT t.rowid AS _ququ_rowid, t.* FROM {tbl_ident} t{suffix}");
        let fallback_sql = format!("SELECT NULL AS _ququ_rowid, t.* FROM {tbl_ident} t{suffix}");

        let use_rowid = self.conn.prepare(&rowid_sql).is_ok();
        let exec_sql = if use_rowid { rowid_sql } else { fallback_sql };

        let col_details = self.list_columns(owner, table_name).unwrap_or_default();
        // PRAGMA table_xinfo で生成列（hidden == 2: VIRTUAL, hidden == 3: STORED）を読み取り専用として検出する
        let generated_cols: std::collections::HashSet<String> = {
            let esc = table_name.replace('"', "\"\"");
            let xinfo_sql = format!("PRAGMA table_xinfo(\"{esc}\")");
            let mut set = std::collections::HashSet::new();
            if let Ok(mut xstmt) = self.conn.prepare(&xinfo_sql)
                && let Ok(xrows) =
                    xstmt.query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, i64>(6)?)))
            {
                for item in xrows.flatten() {
                    if item.1 == 2 || item.1 == 3 {
                        set.insert(item.0.to_ascii_lowercase());
                    }
                }
            }
            set
        };
        let mut stmt = self.conn.prepare(&exec_sql)?;
        let total_cols = stmt.column_count();
        let mut columns = Vec::with_capacity(total_cols.saturating_sub(1));
        let mut col_editable = Vec::with_capacity(total_cols.saturating_sub(1));
        for col_name in stmt.column_names().skip(1) {
            let matched = col_details
                .iter()
                .find(|d| d.name.eq_ignore_ascii_case(col_name));
            col_editable
                .push(use_rowid && !generated_cols.contains(&col_name.to_ascii_lowercase()));
            columns.push(ColumnMeta {
                name: CompactString::from(col_name),
                data_type: CompactString::from(matched.map(|m| m.data_type.as_str()).unwrap_or("")),
                nullable: matched.is_none_or(|m| m.nullable),
            });
        }

        let mut rs = ResultSet::with_columns(columns.clone());
        rs.source_sql = Some(format!("SELECT * FROM {tbl_ident}{suffix}"));
        let mut row_keys = Vec::new();

        let mut rows = stmt.query([])?;
        let max_rows = if fetch_limit == 0 {
            usize::MAX
        } else {
            fetch_limit
        };
        while let Some(row) = rows.next()? {
            if self.cancel_flag.load(Ordering::Relaxed) {
                anyhow::bail!("ユーザーによりクエリが中断されました。");
            }
            if rs.row_count >= max_rows {
                rs.has_more = true;
                break;
            }
            let key = match row.get_ref(0)? {
                ValueRef::Integer(id) => Some(RowKey::RowId(id.to_string())),
                ValueRef::Text(bytes) => {
                    let s = String::from_utf8_lossy(bytes);
                    Some(RowKey::RowId(s.into_owned()))
                }
                _ => None,
            };
            row_keys.push(key);

            let mut vals = Vec::with_capacity(total_cols.saturating_sub(1));
            for col_idx in 1..total_cols {
                let cell = match row.get_ref(col_idx)? {
                    ValueRef::Null => CellValue::Null,
                    ValueRef::Integer(i) => CellValue::Int(i),
                    ValueRef::Real(f) => CellValue::Float(f),
                    ValueRef::Text(bytes) => {
                        let s = String::from_utf8_lossy(bytes);
                        CellValue::Text(CompactString::from(s.as_ref()))
                    }
                    ValueRef::Blob(bytes) => CellValue::Bytes(bytes.into()),
                };
                vals.push(cell);
            }
            rs.push_row(vals);
        }

        rs.elapsed_ms = start.elapsed().as_millis() as u64;
        Ok(EditableTableData {
            dialect: SqlDialect::Sqlite,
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
        // 外側トランザクションが未開始なら開始し、バッチ全体を SAVEPOINT で包んで部分反映を防ぐ
        let started_tx = self.conn.is_autocommit();
        self.ensure_manual_tx()?;
        if let Err(e) = self.conn.execute_batch("SAVEPOINT ququ_grid_apply;") {
            if started_tx {
                let _ = self.conn.execute_batch("ROLLBACK;");
            }
            return Err(e).context("SAVEPOINT 開始に失敗しました");
        }

        let mut total_affected = 0usize;
        for dml in dmls {
            let params: Vec<rusqlite::types::Value> =
                dml.params.iter().map(cell_to_sqlite_value).collect();
            let exec_res = self
                .conn
                .execute(&dml.sql, rusqlite::params_from_iter(params.iter()));
            let affected = match exec_res {
                Ok(cnt) => cnt,
                Err(e) => {
                    let _ = self.conn.execute_batch(
                        "ROLLBACK TO SAVEPOINT ququ_grid_apply; RELEASE SAVEPOINT ququ_grid_apply;",
                    );
                    if started_tx {
                        let _ = self.conn.execute_batch("ROLLBACK;");
                    }
                    return Err(e).with_context(|| {
                        format!(
                            "DML 実行に失敗し SAVEPOINT へロールバックしました: {}",
                            dml.preview_sql
                        )
                    });
                }
            };

            if dml.expect_one_row && affected != 1 {
                let _ = self.conn.execute_batch(
                    "ROLLBACK TO SAVEPOINT ququ_grid_apply; RELEASE SAVEPOINT ququ_grid_apply;",
                );
                if started_tx {
                    let _ = self.conn.execute_batch("ROLLBACK;");
                }
                anyhow::bail!(
                    "対象行の整合性エラー: 1 行の予定が {affected} 行に影響したため SAVEPOINT へロールバックしました: {}",
                    dml.preview_sql
                );
            }
            total_affected += affected;
        }

        self.conn
            .execute_batch("RELEASE SAVEPOINT ququ_grid_apply;")
            .context("SAVEPOINT 確定解放に失敗しました")?;
        // 自動 COMMIT せず未コミット状態のまま保持する
        self.uncommitted_ops += dmls.len();
        Ok(total_affected)
    }

    fn db_info(&self) -> String {
        format!("SQLite ({})", self.target_label)
    }
}

/// `CellValue` を SQLite バインド用の `rusqlite::types::Value` へ変換する。
fn cell_to_sqlite_value(cell: &CellValue) -> rusqlite::types::Value {
    use rusqlite::types::Value;
    match cell {
        CellValue::Null => Value::Null,
        CellValue::Bool(b) => Value::Integer(if *b { 1 } else { 0 }),
        CellValue::Int(i) => Value::Integer(*i),
        CellValue::Float(f) => Value::Real(*f),
        CellValue::Decimal(s) => {
            if let Ok(i) = s.trim().parse::<i64>() {
                Value::Integer(i)
            } else if let Ok(f) = s.trim().parse::<f64>() {
                Value::Real(f)
            } else {
                Value::Text(s.to_string())
            }
        }
        CellValue::Text(s) | CellValue::DateTime(s) => Value::Text(s.to_string()),
        CellValue::Bytes(b) => Value::Blob(b.to_vec()),
    }
}

/// SQLite の型定義文字列（例: `char(20)`, `number(10, 2)`）から型名と長さ部分を分離する。
fn split_type_and_length(raw: &str) -> (String, String) {
    let trimmed = raw.trim();
    if let Some(open_idx) = trimmed.find('(')
        && let Some(rel_close) = trimmed[open_idx + 1..].rfind(')')
    {
        let type_name = trimmed[..open_idx].trim().to_string();
        let inner = trimmed[open_idx + 1..open_idx + 1 + rel_close]
            .split(',')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(",");
        return (type_name, inner);
    }
    (trimmed.to_string(), String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_sqlite_type_and_length() {
        assert_eq!(
            split_type_and_length("char(20)"),
            ("char".to_string(), "20".to_string())
        );
        assert_eq!(
            split_type_and_length("number(10, 2)"),
            ("number".to_string(), "10,2".to_string())
        );
        assert_eq!(
            split_type_and_length("number"),
            ("number".to_string(), String::new())
        );

        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl("CREATE TABLE sample (id number(10), pass char(20), note text)")
            .unwrap();
        let cols = sess.list_columns("main", "sample").unwrap();
        assert!(cols[0].data_type.eq_ignore_ascii_case("number"));
        assert_eq!(cols[0].length, "10");
        assert!(cols[1].data_type.eq_ignore_ascii_case("char"));
        assert_eq!(cols[1].length, "20");
        assert!(cols[2].data_type.eq_ignore_ascii_case("text"));
        assert_eq!(cols[2].length, "");
    }

    #[test]
    fn manual_transaction_prevents_accidental_commit() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT)")
            .unwrap();

        let affected = sess
            .execute_dml("INSERT INTO items (id, name) VALUES (1, 'temp')")
            .unwrap();
        assert_eq!(affected, 1);
        assert!(sess.has_uncommitted_changes());
        assert_eq!(sess.uncommitted_count(), 1);

        // ロールバックで行が消えること
        sess.rollback().unwrap();
        assert!(!sess.has_uncommitted_changes());
        let rs = sess
            .execute_query("SELECT id, name FROM items", 1000)
            .unwrap();
        assert_eq!(rs.row_count, 0);

        // コミットで永続化されること
        sess.execute_dml("INSERT INTO items (id, name) VALUES (2, 'saved')")
            .unwrap();
        sess.commit().unwrap();
        assert!(!sess.has_uncommitted_changes());
        let rs2 = sess
            .execute_query("SELECT id, name FROM items", 1000)
            .unwrap();
        assert_eq!(rs2.row_count, 1);
        assert_eq!(rs2.get(0, 0), Some(&CellValue::Int(2)));
    }

    #[test]
    fn respects_fetch_limit_and_metadata() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl("CREATE TABLE nums (n INTEGER PRIMARY KEY, label TEXT NOT NULL)")
            .unwrap();
        for i in 1..=15 {
            sess.execute_dml(&format!("INSERT INTO nums VALUES ({i}, 'row{i}')"))
                .unwrap();
        }
        sess.commit().unwrap();

        let page1 = sess
            .execute_query("SELECT n, label FROM nums ORDER BY n", 10)
            .unwrap();
        assert_eq!(page1.row_count, 10);
        assert!(page1.has_more);

        let page2 = sess
            .fetch_more("SELECT n, label FROM nums ORDER BY n", 10, 10)
            .unwrap();
        assert_eq!(page2.row_count, 5);
        assert!(!page2.has_more);

        let objs = sess.list_objects("main", &ObjectType::Table).unwrap();
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].name, "nums");

        let cols = sess.list_columns("main", "nums").unwrap();
        assert_eq!(cols.len(), 2);
        assert!(cols[0].is_pk);
        assert!(!cols[1].nullable);

        let ddl = sess.get_ddl("main", &ObjectType::Table, "nums").unwrap();
        assert!(ddl.contains("CREATE TABLE nums"));
    }

    #[test]
    fn roundtrips_all_value_types_and_rolls_back_update_delete() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl("CREATE TABLE mix (id INTEGER PRIMARY KEY, f REAL, t TEXT, b BLOB)")
            .unwrap();
        sess.execute_dml("INSERT INTO mix VALUES (1, 3.5, 'こんにちは', X'CAFEBABE')")
            .unwrap();
        sess.execute_dml("INSERT INTO mix VALUES (2, NULL, NULL, NULL)")
            .unwrap();
        sess.commit().unwrap();

        let rs = sess
            .execute_query("SELECT id, f, t, b FROM mix ORDER BY id", 100)
            .unwrap();
        assert_eq!(rs.get(0, 0), Some(&CellValue::Int(1)));
        assert_eq!(rs.get(0, 1), Some(&CellValue::Float(3.5)));
        assert_eq!(
            rs.get(0, 2),
            Some(&CellValue::Text(CompactString::from("こんにちは")))
        );
        assert_eq!(
            rs.get(0, 3),
            Some(&CellValue::Bytes(vec![0xCA, 0xFE, 0xBA, 0xBE].into()))
        );
        assert_eq!(rs.get(1, 2), Some(&CellValue::Null));

        // UPDATE と DELETE を実行した後に ROLLBACK で元に戻ること
        let updated = sess
            .execute_dml("UPDATE mix SET t = 'changed' WHERE id = 1")
            .unwrap();
        assert_eq!(updated, 1);
        let deleted = sess.execute_dml("DELETE FROM mix WHERE id = 2").unwrap();
        assert_eq!(deleted, 1);
        sess.rollback().unwrap();

        let after_rb = sess
            .execute_query("SELECT id, t FROM mix ORDER BY id", 100)
            .unwrap();
        assert_eq!(after_rb.row_count, 2);
        assert_eq!(
            after_rb.get(0, 1),
            Some(&CellValue::Text(CompactString::from("こんにちは")))
        );
    }

    #[test]
    fn grid_edit_load_apply_and_savepoint_rollback() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl(
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, price NUMBER(10, 2))",
        )
        .unwrap();
        sess.execute_dml("INSERT INTO items VALUES (1, 'Apple', 100)")
            .unwrap();
        sess.execute_dml("INSERT INTO items VALUES (2, 'Banana', 200)")
            .unwrap();
        sess.commit().unwrap();

        let table = sess
            .load_table_for_edit("main", "items", "price >= 100", "id DESC", 50)
            .unwrap();
        assert_eq!(table.result.row_count, 2);
        assert_eq!(table.result.get(0, 0), Some(&CellValue::Int(2)));
        assert!(table.all_rows_editable());

        let mut patch = ququ_core::GridPatch::new(table.result.row_count, table.columns.len());
        patch.set_cell(&table, 0, 1, CellValue::Text("BananaPro".into()));
        let new_row = patch.insert_row(&table, None);
        patch.set_cell(&table, new_row, 0, CellValue::Int(3));
        patch.set_cell(&table, new_row, 1, CellValue::Text("Cherry".into()));

        let dmls = ququ_sql::generate_grid_dml(&table, &patch).unwrap();
        let applied = sess.apply_dml_batch(&dmls).unwrap();
        assert_eq!(applied, 2);
        assert!(sess.has_uncommitted_changes());

        // 自動 COMMIT されないため、ROLLBACK するとすべて元に戻る
        sess.rollback().unwrap();
        assert!(!sess.has_uncommitted_changes());
        let check = sess
            .execute_query("SELECT name FROM items WHERE id = 2", 10)
            .unwrap();
        assert_eq!(check.get(0, 0), Some(&CellValue::Text("Banana".into())));

        // 存在しない rowid を含むバッチは SAVEPOINT で全体ロールバックされる
        let bad_batch = vec![
            ParameterizedDml {
                sql: "UPDATE main.items SET name = ?1 WHERE id = ?2".to_string(),
                params: vec![CellValue::Text("Tmp".into()), CellValue::Int(1)],
                preview_sql: String::new(),
                expect_one_row: true,
            },
            ParameterizedDml {
                sql: "DELETE FROM main.items WHERE rowid = ?1".to_string(),
                params: vec![CellValue::Int(999999)],
                preview_sql: String::new(),
                expect_one_row: true,
            },
        ];
        assert!(sess.apply_dml_batch(&bad_batch).is_err());
        let intact = sess
            .execute_query("SELECT name FROM items WHERE id = 1", 10)
            .unwrap();
        assert_eq!(intact.get(0, 0), Some(&CellValue::Text("Apple".into())));
    }

    #[test]
    fn loads_indexes_constraints_r_constraints_triggers_and_supports_cancel() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl(
            "CREATE TABLE parent (id INTEGER PRIMARY KEY, code TEXT UNIQUE);
             CREATE INDEX idx_parent_code ON parent(code);
             CREATE TABLE child (
                 id INTEGER PRIMARY KEY,
                 parent_id INTEGER REFERENCES parent(id) ON DELETE CASCADE
             );
             CREATE TRIGGER trg_child_ins AFTER INSERT ON child BEGIN SELECT 1; END;",
        )
        .unwrap();

        let idxs = sess.list_indexes("main", "parent").unwrap();
        assert!(
            idxs.iter()
                .any(|i| i.name == "idx_parent_code" && i.columns == "code")
        );

        let cons = sess.list_constraints("main", "child").unwrap();
        assert!(cons.iter().any(|c| c.constraint_type == "PRIMARY KEY"));
        assert!(
            cons.iter()
                .any(|c| c.constraint_type == "FOREIGN KEY" && c.columns == "parent_id")
        );

        let rcons = sess.list_referencing_constraints("main", "parent").unwrap();
        assert_eq!(rcons.len(), 1);
        assert!(rcons[0].columns.contains("child.parent_id"));

        let trgs = sess.list_triggers("main", "child").unwrap();
        assert_eq!(trgs.len(), 1);
        assert_eq!(trgs[0].name, "trg_child_ins");
        assert_eq!(trgs[0].trigger_type, "AFTER");
        assert_eq!(trgs[0].triggering_event, "INSERT");

        let plan = sess
            .explain_plan("SELECT * FROM child WHERE parent_id = 1")
            .unwrap();
        assert!(plan.contains("QUERY PLAN"));
        assert!(plan.contains("child"));

        // DB 内 Grep（テーブル・カラム・トリガソース横断検索）
        let hits = sess.grep_database("main", "parent_id").unwrap();
        assert!(
            hits.iter()
                .any(|h| h.category == "COLUMN" && h.object_name == "child")
        );
        assert!(
            hits.iter()
                .any(|h| h.category == "SOURCE" && h.object_name == "child")
        );

        // 生成列（VIRTUAL column）の自動読み取り専用判定
        sess.execute_ddl(
            "CREATE TABLE calc (id INTEGER PRIMARY KEY, price INTEGER, total INTEGER GENERATED ALWAYS AS (price * 2) VIRTUAL)",
        )
        .unwrap();
        let calc_tbl = sess
            .load_table_for_edit("main", "calc", "", "", 50)
            .unwrap();
        assert!(calc_tbl.is_col_editable(0));
        assert!(calc_tbl.is_col_editable(1));
        assert!(!calc_tbl.is_col_editable(2));

        // キャンセルフラグによるフェッチ中断確認
        let flag = Arc::new(AtomicBool::new(true));
        sess.set_cancel_flag(flag);
        sess.execute_dml("INSERT INTO parent VALUES (1, 'A')")
            .unwrap();
        assert!(sess.execute_query("SELECT * FROM parent", 100).is_err());
    }

    #[test]
    fn explain_plan_formats_tree_and_handles_trailing_semicolon() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl(
            "CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER, total INTEGER);
             CREATE INDEX idx_orders_user ON orders(user_id);",
        )
        .unwrap();

        let plan = sess
            .explain_plan(
                "SELECT * FROM orders WHERE user_id IN (SELECT id FROM orders WHERE total > 100);",
            )
            .unwrap();
        assert!(plan.starts_with("QUERY PLAN (SQLite EXPLAIN QUERY PLAN)"));
        assert!(plan.contains("|-- ["));
        assert!(plan.contains("orders"));
    }

    #[test]
    fn grep_database_searches_objects_sources_columns_and_ignores_blank_keyword() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl(
            "CREATE TABLE customer_accounts (acct_id INTEGER PRIMARY KEY, balance INTEGER);
             CREATE VIEW v_active_accounts AS SELECT acct_id, balance FROM customer_accounts WHERE balance > 0;
             CREATE TRIGGER trg_acct_audit AFTER INSERT ON customer_accounts BEGIN SELECT NEW.balance; END;",
        )
        .unwrap();

        // 空文字や空白のみのキーワードは空配列を返す
        assert!(sess.grep_database("main", "").unwrap().is_empty());
        assert!(sess.grep_database("main", "   ").unwrap().is_empty());

        // 大文字小文字を区別せず OBJECT / SOURCE / COLUMN がヒットする
        let hits = sess.grep_database("", "BALANCE").unwrap();
        assert!(
            hits.iter()
                .any(|h| h.category == "COLUMN" && h.object_name == "customer_accounts")
        );
        assert!(
            hits.iter()
                .any(|h| h.category == "SOURCE" && h.object_name == "v_active_accounts")
        );
        assert!(hits.iter().any(|h| h.category == "SOURCE"
            && h.object_name == "trg_acct_audit"
            && h.line_no.is_some()));
        assert!(hits.iter().all(|h| h.owner == "main"));

        let obj_hits = sess.grep_database("main", "v_active").unwrap();
        assert!(
            obj_hits
                .iter()
                .any(|h| h.category == "OBJECT" && h.object_type == "VIEW")
        );
    }

    #[test]
    fn get_ddl_returns_object_definitions_and_missing_fallback() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl(
            "CREATE TABLE products (id INTEGER PRIMARY KEY, title TEXT);
             CREATE VIEW v_products AS SELECT id, title FROM products;",
        )
        .unwrap();

        let tbl_ddl = sess
            .get_ddl("main", &ObjectType::Table, "products")
            .unwrap();
        assert!(tbl_ddl.contains("CREATE TABLE products"));

        let view_ddl = sess
            .get_ddl("main", &ObjectType::View, "v_products")
            .unwrap();
        assert!(view_ddl.contains("CREATE VIEW v_products"));

        let missing = sess
            .get_ddl("main", &ObjectType::Table, "no_such_table")
            .unwrap();
        assert!(missing.contains("DDL が見つかりません: no_such_table"));
    }

    #[test]
    fn generated_columns_virtual_and_stored_have_editable_false() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl(
            "CREATE TABLE invoice_lines (
                id INTEGER PRIMARY KEY,
                qty INTEGER,
                unit_price INTEGER,
                virt_amount INTEGER GENERATED ALWAYS AS (qty * unit_price) VIRTUAL,
                stored_tax INTEGER GENERATED ALWAYS AS (qty * unit_price / 10) STORED
            )",
        )
        .unwrap();

        let tbl = sess
            .load_table_for_edit("main", "invoice_lines", "", "", 50)
            .unwrap();
        assert_eq!(tbl.columns.len(), 5);
        assert!(tbl.is_col_editable(0));
        assert!(tbl.is_col_editable(1));
        assert!(tbl.is_col_editable(2));
        // VIRTUAL・STORED ともに生成列は読み取り専用（editable == false）になる
        assert!(!tbl.is_col_editable(3));
        assert!(!tbl.is_col_editable(4));
    }

    #[test]
    fn fetch_more_handles_offsets_beyond_end_and_unlimited_limit() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl("CREATE TABLE seq_t (id INTEGER PRIMARY KEY)")
            .unwrap();
        for i in 1..=7 {
            sess.execute_dml(&format!("INSERT INTO seq_t VALUES ({i})"))
                .unwrap();
        }
        sess.commit().unwrap();

        let sql = "SELECT id FROM seq_t ORDER BY id";
        let page1 = sess.execute_query(sql, 3).unwrap();
        assert_eq!(page1.row_count, 3);
        assert!(page1.has_more);

        // offset = 3, limit = 0 は残り全件を取得する
        let rest = sess.fetch_more(sql, 3, 0).unwrap();
        assert_eq!(rest.row_count, 4);
        assert!(!rest.has_more);
        assert_eq!(rest.get(0, 0), Some(&CellValue::Int(4)));
        assert_eq!(rest.get(3, 0), Some(&CellValue::Int(7)));

        // 総行数を超える offset 指定では空結果が返る
        let beyond = sess.fetch_more(sql, 99, 10).unwrap();
        assert_eq!(beyond.row_count, 0);
        assert!(!beyond.has_more);
    }

    #[test]
    fn load_table_for_edit_falls_back_to_readonly_for_views_and_empty_dml_batch() {
        let mut sess = SqliteSession::open(":memory:").unwrap();
        sess.execute_ddl(
            "CREATE TABLE base_t (id INTEGER PRIMARY KEY, name TEXT);
             CREATE VIEW v_base AS SELECT id, name FROM base_t;",
        )
        .unwrap();
        sess.execute_dml("INSERT INTO base_t VALUES (1, 'ok')")
            .unwrap();
        sess.commit().unwrap();

        // ビューには rowid が無いため全列 editable == false・row_keys[0] == None で安全に開ける
        let view_tbl = sess
            .load_table_for_edit("main", "v_base", "", "", 50)
            .unwrap();
        assert_eq!(view_tbl.result.row_count, 1);
        assert!(!view_tbl.is_col_editable(0));
        assert!(!view_tbl.is_col_editable(1));
        assert!(!view_tbl.all_rows_editable());

        // 空の DML バッチはトランザクション汚さず 0 を返す
        assert_eq!(sess.apply_dml_batch(&[]).unwrap(), 0);
        assert!(!sess.has_uncommitted_changes());
    }
}
