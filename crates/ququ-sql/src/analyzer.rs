//! SQL 文の種別判定および危険な DML（WHERE 句なし更新/削除）を検知するモジュール。

use crate::lexer::{TokenKind, tokenize};

/// SQL 文の操作種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementKind {
    /// 参照系クエリ（SELECT / WITH / SHOW / PRAGMA / EXPLAIN 等）
    Query,
    /// データ操作文（INSERT / UPDATE / DELETE / MERGE / ROLLBACK TO）
    Dml,
    /// データ定義文（CREATE / ALTER / DROP / TRUNCATE / GRANT 等）
    Ddl,
    /// 明示的トランザクション確定（COMMIT）
    Commit,
    /// 明示的トランザクション取消（ROLLBACK）
    Rollback,
    /// その他種別
    Other,
}

/// SQL 文の種別を判定する（先頭のコメント・空白・開き括弧はスキップ）。
///
/// # 引数
/// - `sql`: 1 文分の SQL 文字列
///
/// # 戻り値
/// 推定された [`StatementKind`]。空入力やコメントのみの場合は [`StatementKind::Other`]。
///
/// # 使用例
///
/// ```
/// use ququ_sql::{StatementKind, analyze_statement};
///
/// assert_eq!(analyze_statement("  /* c */ (SELECT 1 FROM dual)"), StatementKind::Query);
/// assert_eq!(analyze_statement("ROLLBACK TO sp1"), StatementKind::Dml);
/// ```
pub fn analyze_statement(sql: &str) -> StatementKind {
    let tokens = tokenize(sql);
    let mut significant = tokens.iter().filter(|t| {
        !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment)
            && &sql[t.range.clone()] != "("
    });

    let Some(first) = significant.next() else {
        return StatementKind::Other;
    };
    let head = sql[first.range.clone()].to_ascii_uppercase();

    match head.as_str() {
        "SELECT" | "WITH" | "SHOW" | "PRAGMA" | "EXPLAIN" => StatementKind::Query,
        "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "REPLACE" | "CALL" | "EXEC" | "EXECUTE"
        | "BEGIN" | "DECLARE" => StatementKind::Dml,
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" | "GRANT" | "REVOKE" | "COMMENT"
        | "VACUUM" | "ATTACH" | "DETACH" => StatementKind::Ddl,
        "COMMIT" => StatementKind::Commit,
        "ROLLBACK" => {
            // `ROLLBACK TO SAVEPOINT ...` は部分ロールバックのため DML 相当として扱う
            if let Some(next) = significant.next()
                && sql[next.range.clone()].eq_ignore_ascii_case("TO")
            {
                return StatementKind::Dml;
            }
            StatementKind::Rollback
        }
        _ => StatementKind::Other,
    }
}

/// `UPDATE` または `DELETE` 文にトップレベル `WHERE` 句が存在しない場合 `true` を返す。
///
/// サブクエリ（括弧深度 > 0）内部の `WHERE` に誤魔化されず、トップレベル（深度 0）に `WHERE` があるかで判定します。
///
/// # 使用例
///
/// ```
/// use ququ_sql::is_dml_without_where;
///
/// assert!(is_dml_without_where("DELETE FROM logs"));
/// assert!(!is_dml_without_where("DELETE FROM logs WHERE id = 1"));
/// ```
pub fn is_dml_without_where(sql: &str) -> bool {
    let tokens = tokenize(sql);
    let mut depth = 0usize;
    let mut first_kw: Option<String> = None;
    let mut has_top_level_where = false;

    for token in &tokens {
        if matches!(token.kind, TokenKind::Whitespace | TokenKind::Comment) {
            continue;
        }
        let text = &sql[token.range.clone()];
        if text == "(" {
            depth += 1;
            continue;
        }
        if text == ")" {
            depth = depth.saturating_sub(1);
            continue;
        }
        // サブクエリ内の WHERE に誤認しないよう、括弧深度 0 の WHERE のみを検査する
        if depth == 0 && token.kind == TokenKind::Keyword {
            let upper = text.to_ascii_uppercase();
            if first_kw.is_none() {
                first_kw = Some(upper.clone());
            } else if upper == "WHERE" {
                has_top_level_where = true;
                break;
            }
        }
    }

    matches!(first_kw.as_deref(), Some("UPDATE") | Some("DELETE")) && !has_top_level_where
}

/// 単一テーブルに対する `SELECT` 文から抽出した編集グリッド移行用ターゲット情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SingleTableQuery {
    /// スキーマ名（未指定時は `None`）
    pub owner: Option<String>,
    /// テーブル名
    pub table: String,
    /// トップレベル `WHERE` 句（`WHERE` キーワード自体は除く）
    pub where_clause: String,
    /// トップレベル `ORDER BY` 句（`ORDER BY` キーワード自体は除く）
    pub order_by: String,
}

/// 単一テーブルの `SELECT` 文であれば対象テーブル名・`WHERE`・`ORDER BY` を抽出する。
///
/// `JOIN` / `GROUP BY` / `HAVING` / `UNION` / 複数テーブル（カンマ結合）/ サブクエリ `FROM (...)` を含む場合は
/// 直接編集グリッドへ移行できないため `None` を返します。
///
/// # 使用例
///
/// ```
/// use ququ_sql::extract_single_table_select;
///
/// let q = extract_single_table_select("SELECT * FROM \"SCOTT\".\"EMP\" WHERE sal > 100").unwrap();
/// assert_eq!(q.owner.as_deref(), Some("SCOTT"));
/// assert_eq!(q.table, "EMP");
/// assert_eq!(q.where_clause, "sal > 100");
/// ```
pub fn extract_single_table_select(sql: &str) -> Option<SingleTableQuery> {
    let tokens = tokenize(sql);
    let sig: Vec<_> = tokens
        .iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();

    let first = sig.first()?;
    if !sql[first.range.clone()].eq_ignore_ascii_case("SELECT") {
        return None;
    }

    let mut depth = 0usize;
    let mut from_idx: Option<usize> = None;
    let mut where_idx: Option<usize> = None;
    let mut order_idx: Option<usize> = None;
    let mut end_byte = sql.len();

    for (i, tok) in sig.iter().enumerate() {
        let text = &sql[tok.range.clone()];
        if text == "(" {
            depth += 1;
            continue;
        }
        if text == ")" {
            depth = depth.saturating_sub(1);
            continue;
        }
        if depth != 0 {
            continue;
        }
        if text == ";" {
            end_byte = tok.range.start;
            break;
        }
        let upper = text.to_ascii_uppercase();
        match upper.as_str() {
            "JOIN" | "UNION" | "INTERSECT" | "MINUS" | "EXCEPT" | "GROUP" | "HAVING" => {
                return None;
            }
            "FROM" if from_idx.is_none() => {
                from_idx = Some(i);
            }
            "WHERE" if from_idx.is_some() && where_idx.is_none() => {
                where_idx = Some(i);
            }
            "ORDER" if from_idx.is_some() && order_idx.is_none() => {
                if let Some(next) = sig.get(i + 1)
                    && sql[next.range.clone()].eq_ignore_ascii_case("BY")
                {
                    order_idx = Some(i);
                }
            }
            _ => {}
        }
    }

    let fi = from_idx?;
    let from_end = where_idx.or(order_idx).unwrap_or_else(|| {
        sig.iter()
            .position(|t| &sql[t.range.clone()] == ";")
            .unwrap_or(sig.len())
    });

    let from_slice = sig.get(fi + 1..from_end)?;
    if from_slice.is_empty() {
        return None;
    }
    // サブクエリやカンマ結合は対象外
    for tok in from_slice {
        let t = &sql[tok.range.clone()];
        if t == "(" || t == "," {
            return None;
        }
    }

    let unquote = |s: &str| -> String {
        let trimmed = s.trim();
        if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
            trimmed[1..trimmed.len() - 1].replace("\"\"", "\"")
        } else {
            trimmed.to_string()
        }
    };

    let (owner, table) = if from_slice.len() >= 3 && &sql[from_slice[1].range.clone()] == "." {
        (
            Some(unquote(&sql[from_slice[0].range.clone()])),
            unquote(&sql[from_slice[2].range.clone()]),
        )
    } else {
        (None, unquote(&sql[from_slice[0].range.clone()]))
    };

    if table.is_empty() {
        return None;
    }

    let where_clause = if let Some(wi) = where_idx {
        let w_start = sig[wi].range.end;
        let w_end = order_idx.map(|oi| sig[oi].range.start).unwrap_or(end_byte);
        sql.get(w_start..w_end).unwrap_or("").trim().to_string()
    } else {
        String::new()
    };

    let order_by = if let Some(oi) = order_idx {
        let by_end = sig.get(oi + 1).map(|t| t.range.end).unwrap_or(end_byte);
        sql.get(by_end..end_byte).unwrap_or("").trim().to_string()
    } else {
        String::new()
    };

    Some(SingleTableQuery {
        owner,
        table,
        where_clause,
        order_by,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_statement_kinds() {
        assert_eq!(
            analyze_statement("  -- hi\nSELECT * FROM users"),
            StatementKind::Query
        );
        assert_eq!(
            analyze_statement("UPDATE users SET a = 1 WHERE id = 2"),
            StatementKind::Dml
        );
        assert_eq!(
            analyze_statement("CREATE TABLE t (id INT)"),
            StatementKind::Ddl
        );
        assert_eq!(analyze_statement("COMMIT"), StatementKind::Commit);
        assert_eq!(analyze_statement("ROLLBACK"), StatementKind::Rollback);
        assert_eq!(
            analyze_statement("ROLLBACK TO SAVEPOINT sp1"),
            StatementKind::Dml
        );
        assert_eq!(
            analyze_statement("WITH cte AS (SELECT 1 FROM dual) SELECT * FROM cte"),
            StatementKind::Query
        );
        assert_eq!(
            analyze_statement(
                "MERGE INTO a USING b ON (a.id = b.id) WHEN MATCHED THEN UPDATE SET a.x = 1"
            ),
            StatementKind::Dml
        );
        assert_eq!(
            analyze_statement("TRUNCATE TABLE temp_log"),
            StatementKind::Ddl
        );
        assert_eq!(
            analyze_statement("ALTER TABLE users ADD age NUMBER"),
            StatementKind::Ddl
        );
    }

    #[test]
    fn detects_update_and_delete_without_where() {
        assert!(is_dml_without_where("DELETE FROM users"));
        assert!(is_dml_without_where("UPDATE users SET flag = 1"));
        assert!(is_dml_without_where(
            "UPDATE users SET name = (SELECT name FROM other WHERE id = 1)"
        ));
        assert!(!is_dml_without_where("DELETE FROM users WHERE id = 1"));
        assert!(!is_dml_without_where("SELECT * FROM users"));
    }

    #[test]
    fn extracts_single_table_select_and_rejects_joins() {
        let q = extract_single_table_select(
            "SELECT id, name FROM SCOTT.EMP e WHERE e.sal > 1000 ORDER BY e.id DESC;",
        )
        .unwrap();
        assert_eq!(q.owner.as_deref(), Some("SCOTT"));
        assert_eq!(q.table, "EMP");
        assert_eq!(q.where_clause, "e.sal > 1000");
        assert_eq!(q.order_by, "e.id DESC");

        let q2 = extract_single_table_select("SELECT * FROM users").unwrap();
        assert_eq!(q2.owner, None);
        assert_eq!(q2.table, "users");

        assert!(extract_single_table_select("SELECT * FROM a JOIN b ON a.id = b.id").is_none());
        assert!(extract_single_table_select("SELECT * FROM a, b WHERE a.id = b.id").is_none());
        assert!(
            extract_single_table_select("SELECT dept, COUNT(*) FROM emp GROUP BY dept").is_none()
        );
    }

    #[test]
    fn handles_empty_parenthesized_and_complex_select_rejections() {
        assert_eq!(analyze_statement(""), StatementKind::Other);
        assert_eq!(analyze_statement("  -- only comment"), StatementKind::Other);
        assert_eq!(
            analyze_statement("(SELECT 1 FROM dual)"),
            StatementKind::Query
        );

        let quoted =
            extract_single_table_select("SELECT * FROM \"SCOTT\".\"社員\" ORDER BY 社員番号")
                .unwrap();
        assert_eq!(quoted.owner.as_deref(), Some("SCOTT"));
        assert_eq!(quoted.table, "社員");
        assert_eq!(quoted.order_by, "社員番号");

        assert!(extract_single_table_select("SELECT * FROM (SELECT 1 FROM dual)").is_none());
        assert!(extract_single_table_select("SELECT 1 FROM a UNION SELECT 2 FROM b").is_none());
        assert!(extract_single_table_select("SELECT 1").is_none());

        // 更新・DDL 扱いへ強化したキーワードの分類検証
        for dml in [
            "REPLACE INTO t VALUES (1)",
            "CALL proc_a()",
            "EXEC proc_a",
            "BEGIN NULL; END;",
            "DECLARE x INT;",
        ] {
            assert_eq!(analyze_statement(dml), StatementKind::Dml, "{dml}");
        }
        for ddl in ["VACUUM", "ATTACH 'a.db' AS a", "DETACH a"] {
            assert_eq!(analyze_statement(ddl), StatementKind::Ddl, "{ddl}");
        }
    }
}
