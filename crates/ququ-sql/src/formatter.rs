//! トークンベースの SQL 整形（フォーマッタ）モジュール。
//!
//! 文字列リテラル・コメント・バインド変数を破壊することなく、
//! SQL 予約語の大文字化および主要句（`SELECT` / `FROM` / `WHERE` / `JOIN` / `GROUP BY` / `ORDER BY` 等）の
//! 改行・インデント整形を行う。

use crate::lexer::{TokenKind, tokenize};

/// SQL テキストを読みやすく整形して返す。
///
/// 文字列リテラル・コメント・バインド変数を改変せず、以下のルールで整形します。
/// - SQL 予約語を大文字化する
/// - トップレベル（括弧深度 0）の主要句（`SELECT` / `FROM` / `WHERE` / `JOIN` / `GROUP BY` / `ORDER BY` 等）で改行する
/// - トップレベル `SELECT` 列リストのカンマ `,` ごとにインデント改行する
/// - 複数文（`;` 区切り）は文間に空行を挟んで整形する
///
/// # 引数
/// - `sql`: 整形対象の SQL 文字列
///
/// # 戻り値
/// 整形済みの SQL 文字列（空入力・空白のみの場合は空文字列）。
///
/// # 使用例
///
/// ```
/// use ququ_sql::format_sql;
///
/// let formatted = format_sql("select id, name from users where active = 1;");
/// assert!(formatted.starts_with("SELECT\n    id,\n    name\nFROM users\nWHERE active = 1;"));
/// ```
pub fn format_sql(sql: &str) -> String {
    let tokens = tokenize(sql);
    let mut out = String::with_capacity(sql.len() + 64);
    let mut depth = 0usize;
    let mut prev_was_space = true;
    let mut prev_text = String::new();
    let mut in_select_list = false;

    // 元の空白トークンは破棄し、トークン種別と括弧深度に応じてスペース・改行を再構築する
    let non_ws: Vec<_> = tokens
        .iter()
        .filter(|t| t.kind != TokenKind::Whitespace)
        .collect();

    let indent = |d: usize| -> String { "    ".repeat(d) };

    let mut i = 0usize;
    while i < non_ws.len() {
        let tok = non_ws[i];
        let raw = &sql[tok.range.clone()];

        match tok.kind {
            TokenKind::Comment => {
                if !out.is_empty() && !out.ends_with('\n') && !prev_was_space {
                    out.push(' ');
                }
                out.push_str(raw.trim_end());
                if raw.starts_with("--") {
                    out.push('\n');
                    out.push_str(&indent(depth));
                    prev_was_space = true;
                } else {
                    prev_was_space = false;
                }
                prev_text.clear();
                i += 1;
                continue;
            }
            TokenKind::Punctuation => {
                if raw == "(" {
                    if !prev_was_space
                        && !prev_text.is_empty()
                        && !matches!(prev_text.as_str(), "(" | ".")
                    {
                        // 関数呼び出し（識別子直後の `(`）以外はスペースを入れる
                        if is_keyword_before_paren(&prev_text) {
                            out.push(' ');
                        }
                    }
                    out.push('(');
                    depth += 1;
                    prev_was_space = true;
                    prev_text = "(".to_string();
                    i += 1;
                    continue;
                }
                if raw == ")" {
                    depth = depth.saturating_sub(1);
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    out.push(')');
                    prev_was_space = false;
                    prev_text = ")".to_string();
                    i += 1;
                    continue;
                }
                if raw == "," {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    out.push(',');
                    if depth == 0 && in_select_list {
                        out.push('\n');
                        out.push_str(&indent(depth + 1));
                        prev_was_space = true;
                    } else {
                        out.push(' ');
                        prev_was_space = true;
                    }
                    prev_text = ",".to_string();
                    i += 1;
                    continue;
                }
                if raw == "." {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    out.push('.');
                    prev_was_space = true;
                    prev_text = ".".to_string();
                    i += 1;
                    continue;
                }
                if raw == ";" {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    out.push_str(";\n");
                    if i + 1 < non_ws.len() {
                        out.push('\n');
                    }
                    depth = 0;
                    in_select_list = false;
                    prev_was_space = true;
                    prev_text.clear();
                    i += 1;
                    continue;
                }
            }
            TokenKind::Keyword => {
                let upper = raw.to_ascii_uppercase();
                let next_upper = non_ws
                    .get(i + 1)
                    .map(|t| sql[t.range.clone()].to_ascii_uppercase());

                // 2 語キーワード句の結合判定（GROUP BY / ORDER BY / LEFT JOIN 等）
                if depth == 0 {
                    let two_word = match (upper.as_str(), next_upper.as_deref()) {
                        ("GROUP", Some("BY")) => Some("GROUP BY"),
                        ("ORDER", Some("BY")) => Some("ORDER BY"),
                        ("INNER", Some("JOIN")) => Some("INNER JOIN"),
                        ("LEFT", Some("JOIN")) => Some("LEFT JOIN"),
                        ("RIGHT", Some("JOIN")) => Some("RIGHT JOIN"),
                        ("FULL", Some("JOIN")) => Some("FULL JOIN"),
                        ("CROSS", Some("JOIN")) => Some("CROSS JOIN"),
                        ("UNION", Some("ALL")) => Some("UNION ALL"),
                        _ => None,
                    };
                    if let Some(phrase) = two_word {
                        in_select_list = false;
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        out.push_str(&indent(depth));
                        out.push_str(phrase);
                        prev_was_space = false;
                        prev_text = phrase.to_string();
                        i += 2;
                        continue;
                    }

                    if matches!(
                        upper.as_str(),
                        "SELECT"
                            | "FROM"
                            | "WHERE"
                            | "HAVING"
                            | "JOIN"
                            | "UNION"
                            | "INTERSECT"
                            | "MINUS"
                            | "EXCEPT"
                            | "SET"
                            | "VALUES"
                    ) {
                        in_select_list = upper == "SELECT";
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        out.push_str(&indent(depth));
                        out.push_str(&upper);
                        if upper == "SELECT" {
                            out.push('\n');
                            out.push_str(&indent(depth + 1));
                            prev_was_space = true;
                        } else {
                            prev_was_space = false;
                        }
                        prev_text = upper;
                        i += 1;
                        continue;
                    }

                    if matches!(upper.as_str(), "AND" | "OR" | "ON") {
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        out.push_str(&indent(depth + 1));
                        out.push_str(&upper);
                        prev_was_space = false;
                        prev_text = upper;
                        i += 1;
                        continue;
                    }
                }

                if !prev_was_space && !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&upper);
                prev_was_space = false;
                prev_text = upper;
                i += 1;
                continue;
            }
            _ => {}
        }

        // 複合比較演算子（>=, <=, !=, :=, <>, ||）の 2 文字目は間に空白を挟まない
        let is_compound_op = tok.kind == TokenKind::Operator
            && matches!(
                (prev_text.as_str(), raw),
                (">" | "<" | "!" | ":", "=") | ("<", ">") | ("|", "|")
            );
        if !prev_was_space
            && !out.is_empty()
            && !matches!(prev_text.as_str(), "(" | ".")
            && !is_compound_op
        {
            out.push(' ');
        }
        out.push_str(raw);
        prev_was_space = false;
        prev_text = raw.to_string();
        i += 1;
    }

    out.trim_end().to_string()
}

/// 開き括弧の前にスペースを入れるべきキーワードかを判定する。
fn is_keyword_before_paren(prev: &str) -> bool {
    matches!(
        prev.to_ascii_uppercase().as_str(),
        "IN" | "EXISTS" | "AND" | "OR" | "WHERE" | "ON" | "VALUES" | "AS" | "FROM" | "JOIN"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_select_query_with_clauses_and_preserves_strings() {
        let raw = "select u.id, u.name, 'from where' as note from users u inner join dept d on u.dept_id = d.id where u.active = 1 and u.age >= 20 order by u.id desc;";
        let formatted = format_sql(raw);
        assert!(formatted.starts_with("SELECT\n    u.id,\n    u.name,\n    'from where' AS note\nFROM users u\nINNER JOIN dept d"));
        assert!(
            formatted.contains("\nWHERE u.active = 1\n    AND u.age >= 20\nORDER BY u.id DESC;")
        );
    }

    #[test]
    fn formats_empty_multiple_statements_subqueries_and_comments() {
        assert_eq!(format_sql(""), "");
        assert_eq!(format_sql("   \n\t "), "");

        // 複数文・サブクエリ・関数・複合演算子・コメント保持
        let multi = "select count(*), a || b from t where id in (select user_id from sub where x <> 0); -- tail\nupdate t set name = 'a' where id := 1;";
        let out = format_sql(multi);
        assert!(out.contains("COUNT(*)"));
        assert!(out.contains("a || b"));
        assert!(out.contains("IN (SELECT user_id FROM sub WHERE x <> 0);"));
        assert!(out.contains("-- tail\nUPDATE t\nSET name = 'a'\nWHERE id := 1;"));
    }
}
