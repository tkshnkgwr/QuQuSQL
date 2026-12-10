//! バインド変数（`:var_name`）の検出、`!bind` ディレクティブ解析、および安全な値展開モジュール。

use crate::lexer::{TokenKind, tokenize};
use ququ_core::{CellValue, SqlDialect, format_sql_literal};
use std::collections::{HashMap, HashSet};

/// バインド変数の入力データ型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BindValueType {
    /// 文字列（シングルクォートで安全にエスケープ）
    #[default]
    String,
    /// 数値（整数・小数リテラルとして展開）
    Number,
    /// NULL
    Null,
}

impl BindValueType {
    /// UI 表示用ラベルを返す。
    pub fn label(self) -> &'static str {
        match self {
            Self::String => "文字列",
            Self::Number => "数値",
            Self::Null => "NULL",
        }
    }
}

/// 1 つのバインド変数エントリ（名前・型・値）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindValue {
    /// バインド型
    pub value_type: BindValueType,
    /// 入力文字列
    pub raw_value: String,
}

impl BindValue {
    /// 指定方言の SQL リテラル表現へ安全に変換する。
    ///
    /// - `Null` -> `"NULL"`
    /// - `Number` -> 有限数値ならそのまま展開（空なら `"NULL"`、非数値ならクォート付き文字列へフォールバック）
    /// - `String` -> シングルクォートエスケープ済み文字列
    pub fn to_sql_literal(&self, dialect: SqlDialect) -> String {
        match self.value_type {
            BindValueType::Null => "NULL".to_string(),
            BindValueType::Number => {
                let trimmed = self.raw_value.trim();
                if trimmed.is_empty() {
                    "NULL".to_string()
                } else if trimmed.parse::<f64>().is_ok() {
                    trimmed.to_string()
                } else {
                    format_sql_literal(&CellValue::Text(trimmed.into()), dialect)
                }
            }
            BindValueType::String => {
                format_sql_literal(&CellValue::Text(self.raw_value.as_str().into()), dialect)
            }
        }
    }
}

/// SQL 文から名前付きバインド変数（`:name`）を出現順・重複排除で抽出する。
///
/// 文字列リテラルやコメント内の `:foo`、および `:1` のような数値のみの位置バインドは除外し、
/// 大文字・小文字の違いは先に出現した表記を保持したまま重複排除します。
///
/// # 引数
/// - `sql`: 解析対象の SQL 文字列
///
/// # 戻り値
/// 先頭 `:` を除いた変数名一覧。
///
/// # 使用例
///
/// ```
/// use ququ_sql::extract_bind_variables;
///
/// let vars = extract_bind_variables("SELECT * FROM emp WHERE id = :emp_id OR mgr = :EMP_ID AND seq = :1");
/// assert_eq!(vars, vec!["emp_id"]);
/// ```
pub fn extract_bind_variables(sql: &str) -> Vec<String> {
    let tokens = tokenize(sql);
    let mut seen = HashSet::new();
    let mut vars = Vec::new();
    for tok in tokens {
        if tok.kind == TokenKind::BindVar {
            let raw = &sql[tok.range];
            if let Some(name) = raw.strip_prefix(':')
                && !name.is_empty()
                && !name.chars().all(|c| c.is_ascii_digit())
            {
                let key = name.to_ascii_lowercase();
                if seen.insert(key) {
                    vars.push(name.to_string());
                }
            }
        }
    }
    vars
}

/// スクリプト内の `!bind` ディレクティブ行を解析する。
///
/// # 書式例
/// - `!bind user_id = 100` → 数値
/// - `!bind :name = 'Alice';` → 文字列（先頭 `:` および末尾 `;` は許容・除去）
/// - `!bind note = NULL` → NULL
/// - `!bind code = ABC` → 文字列
///
/// # 戻り値
/// 解析に成功した場合は `Some((変数名, BindValue))`、ディレクティブでない行や不正構文なら `None`。
///
/// # 使用例
///
/// ```
/// use ququ_sql::{BindValueType, parse_bind_directive};
///
/// let (name, val) = parse_bind_directive("!bind :limit = 50;").unwrap();
/// assert_eq!(name, "limit");
/// assert_eq!(val.value_type, BindValueType::Number);
/// assert_eq!(val.raw_value, "50");
/// ```
pub fn parse_bind_directive(line: &str) -> Option<(String, BindValue)> {
    let trimmed = line.trim();
    let rest = trimmed
        .strip_prefix("!bind")
        .or_else(|| trimmed.strip_prefix("!BIND"))?;
    // `!binding` のような別単語と誤認しないよう、直後の空白文字を必須とする
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let body = rest.trim().trim_end_matches(';').trim();
    let (lhs, rhs) = body.split_once('=')?;
    let name = lhs.trim().trim_start_matches(':').trim();
    if name.is_empty() {
        return None;
    }
    let val_str = rhs.trim();
    let bind_val = if val_str.eq_ignore_ascii_case("NULL") {
        BindValue {
            value_type: BindValueType::Null,
            raw_value: String::new(),
        }
    } else if val_str.len() >= 2 && val_str.starts_with('\'') && val_str.ends_with('\'') {
        BindValue {
            value_type: BindValueType::String,
            raw_value: val_str[1..val_str.len() - 1].replace("''", "'"),
        }
    } else if val_str.parse::<f64>().is_ok() {
        BindValue {
            value_type: BindValueType::Number,
            raw_value: val_str.to_string(),
        }
    } else {
        BindValue {
            value_type: BindValueType::String,
            raw_value: val_str.to_string(),
        }
    };
    Some((name.to_string(), bind_val))
}

/// SQL スクリプトテキストから `!bind` 行を抽出・除去し、`(残りの SQL, 事前バインドマップ)` を返す。
///
/// マップのキーは小文字に正規化され、同名ディレクティブが複数ある場合は後続行で上書きされます。
pub fn extract_bind_directives_from_script(script: &str) -> (String, HashMap<String, BindValue>) {
    let mut map = HashMap::new();
    let mut kept_lines = Vec::new();
    for line in script.lines() {
        if let Some((name, val)) = parse_bind_directive(line) {
            map.insert(name.to_ascii_lowercase(), val);
        } else {
            kept_lines.push(line);
        }
    }
    (kept_lines.join("\n"), map)
}

/// SQL 文内の `TokenKind::BindVar` を指定マップ（キーは小文字正規化）の値で安全に置換展開する。
///
/// マップに存在しないバインド変数や、文字列リテラル・コメント内の `:var` テキストは元のまま保持します。
///
/// # 使用例
///
/// ```
/// use ququ_core::SqlDialect;
/// use ququ_sql::{BindValue, BindValueType, apply_bind_variables};
/// use std::collections::HashMap;
///
/// let mut map = HashMap::new();
/// map.insert("id".to_string(), BindValue { value_type: BindValueType::Number, raw_value: "7".into() });
/// let sql = apply_bind_variables("SELECT * FROM t WHERE id = :ID AND tag = ':ID'", &map, SqlDialect::Sqlite);
/// assert_eq!(sql, "SELECT * FROM t WHERE id = 7 AND tag = ':ID'");
/// ```
pub fn apply_bind_variables(
    sql: &str,
    values: &HashMap<String, BindValue>,
    dialect: SqlDialect,
) -> String {
    let tokens = tokenize(sql);
    let mut out = String::with_capacity(sql.len() + 32);
    for tok in tokens {
        let raw = &sql[tok.range.clone()];
        if tok.kind == TokenKind::BindVar
            && let Some(name) = raw.strip_prefix(':')
            && let Some(val) = values.get(&name.to_ascii_lowercase())
        {
            out.push_str(&val.to_sql_literal(dialect));
            continue;
        }
        out.push_str(raw);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_applies_bind_vars_and_directives() {
        let script = "!bind id = 42\n!bind name = 'O''Reilly'\nSELECT * FROM users WHERE id = :id AND name = :name AND note = ':ignored';";
        let (clean_sql, map) = extract_bind_directives_from_script(script);
        assert_eq!(extract_bind_variables(&clean_sql), vec!["id", "name"]);

        let applied = apply_bind_variables(&clean_sql, &map, SqlDialect::Oracle);
        assert_eq!(
            applied,
            "SELECT * FROM users WHERE id = 42 AND name = 'O''Reilly' AND note = ':ignored';"
        );
    }

    #[test]
    fn handles_multiple_directives_invalid_lines_and_comment_isolation() {
        assert!(extract_bind_variables("").is_empty());
        assert!(parse_bind_directive("!binding a = 1").is_none());
        assert!(parse_bind_directive("!bind no_equals").is_none());
        assert!(parse_bind_directive("!bind : = 1").is_none());

        let script = r#"
!BIND :dept_no = 10;
!bind note = null
!bind code = ABC-01
!bind dept_no = 20
-- コメント内の :comment_var は無視される
/* ブロック内 :block_var も無視 */
SELECT * FROM emp
WHERE deptno = :DEPT_NO
  AND note IS NOT :note
  AND code = :code
  AND keep = :unbound
  AND pos = :1;
"#;
        let (clean, map) = extract_bind_directives_from_script(script);
        assert!(!clean.contains("!BIND"));
        assert_eq!(
            extract_bind_variables(&clean),
            vec!["DEPT_NO", "note", "code", "unbound"]
        );

        let applied = apply_bind_variables(&clean, &map, SqlDialect::Sqlite);
        // 後勝ちの dept_no=20、NULL、非クォート文字列 'ABC-01'、未指定 :unbound 保持
        assert!(applied.contains("deptno = 20"));
        assert!(applied.contains("note IS NOT NULL"));
        assert!(applied.contains("code = 'ABC-01'"));
        assert!(applied.contains("keep = :unbound"));
        assert!(applied.contains(":comment_var"));
        assert!(applied.contains(":block_var"));
    }
}
