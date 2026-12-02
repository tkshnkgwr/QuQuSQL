//! トークンベースの SQL 整形（フォーマッタ）モジュール。
//!
//! 文字列リテラル・コメント・バインド変数を破壊することなく、
//! SQL 予約語の大文字化および主要句（`SELECT` / `FROM` / `WHERE` / `JOIN` / `GROUP BY` / `ORDER BY` 等）の
//! 改行・インデント整形を行う。

use crate::lexer::{TokenKind, tokenize};

/// SQL テキストを読みやすく整形して返す。
///
/// 複数文を含む場合はセミコロン区切りで各文を整形する。
pub fn format_sql(sql: &str) -> String {
    let tokens = tokenize(sql);
    let mut out = String::with_capacity(sql.len() + 64);
    let mut depth = 0usize;
    let mut prev_was_space = true;
    let mut prev_text = String::new();
    let mut in_select_list = false;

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
                    if !prev_was_space && !prev_text.is_empty() && !matches!(prev_text.as_str(), "(" | ".") {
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
        assert!(formatted.contains("\nWHERE u.active = 1\n    AND u.age >= 20\nORDER BY u.id DESC;"));
    }
}
