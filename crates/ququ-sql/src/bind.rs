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
/// 文字列リテラルやコメント内の `:foo`、および `:1` のような数値のみの位置バインドは除外する。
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
/// 書式例:
/// - `!bind user_id = 100` → 数値
/// - `!bind name = 'Alice'` → 文字列
/// - `!bind note = NULL` → NULL
/// - `!bind code = ABC` → 文字列
pub fn parse_bind_directive(line: &str) -> Option<(String, BindValue)> {
    let trimmed = line.trim();
    let rest = trimmed
        .strip_prefix("!bind")
        .or_else(|| trimmed.strip_prefix("!BIND"))?;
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
}
