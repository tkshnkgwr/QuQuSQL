//! セミコロン `;` 区切りでの SQL 文分割およびカーソル位置の 1 文抽出モジュール。

use crate::lexer::{TokenKind, tokenize};
use std::ops::Range;

/// 分割された 1 つの SQL 文と元テキスト内のバイト範囲。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlStatement<'a> {
    /// 先頭・末尾の空白をトリムした SQL 文文字列
    pub sql: &'a str,
    /// 元テキスト内のバイトオフセット範囲
    pub range: Range<usize>,
}

/// セミコロン `;` 区切りで SQL 文を分割する（文字列リテラル・コメント内の `;` は無視）。
///
/// 先頭のコメント・空白のみの行や、文を伴わない余分な `;`（`SELECT 1;;` 等）はスキップされ、
/// 末尾の `;` が省略された最終文も正しく抽出されます。
///
/// # 引数
/// - `sql`: 複数の SQL 文を含むスクリプト文字列
///
/// # 戻り値
/// 抽出された [`SqlStatement`] の一覧。
///
/// # 使用例
///
/// ```
/// use ququ_sql::split_statements;
///
/// let stmts = split_statements("-- comment;\nSELECT 'a;b' FROM dual;\nSELECT 2");
/// assert_eq!(stmts.len(), 2);
/// assert_eq!(stmts[0].sql, "SELECT 'a;b' FROM dual");
/// assert_eq!(stmts[1].sql, "SELECT 2");
/// ```
pub fn split_statements(sql: &str) -> Vec<SqlStatement<'_>> {
    let tokens = tokenize(sql);
    let mut statements = Vec::new();
    // 最初の非空白・非コメントトークンが現れた位置を文開始位置とする
    let mut stmt_start: Option<usize> = None;
    let mut last_non_ws_end: usize = 0;

    for token in &tokens {
        let is_semicolon = token.kind == TokenKind::Punctuation && &sql[token.range.clone()] == ";";

        if is_semicolon {
            if let Some(start) = stmt_start.take() {
                let end = last_non_ws_end.max(start);
                let slice = sql[start..end].trim();
                if !slice.is_empty() && !is_only_comments(slice) {
                    statements.push(SqlStatement {
                        sql: slice,
                        range: start..end,
                    });
                }
            }
            continue;
        }

        // 先頭の空白・コメントは文の開始位置に含めずスキップする
        if !matches!(token.kind, TokenKind::Whitespace | TokenKind::Comment) {
            if stmt_start.is_none() {
                stmt_start = Some(token.range.start);
            }
            last_non_ws_end = token.range.end;
        }
    }

    // 末尾にセミコロンがない最終文を回収する
    if let Some(start) = stmt_start {
        let end = last_non_ws_end.max(start);
        let slice = sql[start..end].trim();
        if !slice.is_empty() && !is_only_comments(slice) {
            statements.push(SqlStatement {
                sql: slice,
                range: start..end,
            });
        }
    }

    statements
}

/// カーソル位置（バイトオフセット）を含む 1 文を返す。
///
/// # 引数
/// - `sql`: スクリプト全体文字列
/// - `byte_offset`: エディタのカーソル位置（バイトオフセット。`sql.len()` を超えていても安全にクランプ）
///
/// # 戻り値
/// カーソルに対応する [`SqlStatement`]。有効な SQL 文が 1 つもない場合は `None`。
/// セミコロンの直後（`range.end + 1`）や文と文の間の空白では直前の文を優先し、先頭より前なら最初の文を返します。
///
/// # 使用例
///
/// ```
/// use ququ_sql::statement_at_offset;
///
/// let script = "SELECT 1; SELECT 2;";
/// let pos = script.find("SELECT 2").unwrap();
/// assert_eq!(statement_at_offset(script, pos).unwrap().sql, "SELECT 2");
/// ```
pub fn statement_at_offset(sql: &str, byte_offset: usize) -> Option<SqlStatement<'_>> {
    let statements = split_statements(sql);
    if statements.is_empty() {
        return None;
    }

    let clamped = byte_offset.min(sql.len());
    if let Some(found) = statements
        .iter()
        .find(|s| clamped >= s.range.start && clamped <= s.range.end + 1)
    {
        return Some(found.clone());
    }

    // 文と文の間の空白にいる場合は直前の文、なければ先頭文を返す
    statements
        .iter()
        .rfind(|s| s.range.end < clamped)
        .or_else(|| statements.first())
        .cloned()
}

/// 文字列がコメントと空白のみで構成されているかを判定する。
fn is_only_comments(slice: &str) -> bool {
    tokenize(slice)
        .into_iter()
        .all(|t| matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_ignoring_semicolons_in_strings_and_comments() {
        let sql = r#"
-- comment; ignored
SELECT 'a;b' FROM dual;
/* block;
   comment */
UPDATE emp SET name = 'x;y' WHERE id = 1;
"#;
        let stmts = split_statements(sql);
        assert_eq!(stmts.len(), 2);
        assert!(stmts[0].sql.contains("SELECT 'a;b' FROM dual"));
        assert!(stmts[1].sql.starts_with("UPDATE emp"));
    }

    #[test]
    fn extracts_statement_at_cursor_offset() {
        let sql = "SELECT 1 FROM dual;\nSELECT 2 FROM dual;";
        let second_pos = sql.find("SELECT 2").unwrap() + 3;
        let stmt = statement_at_offset(sql, second_pos).unwrap();
        assert_eq!(stmt.sql, "SELECT 2 FROM dual");

        let first_end = sql.find(';').unwrap() + 1;
        let stmt1 = statement_at_offset(sql, first_end).unwrap();
        assert_eq!(stmt1.sql, "SELECT 1 FROM dual");
    }

    #[test]
    fn handles_trailing_without_semicolon_and_comment_only() {
        assert!(split_statements("  -- comment\n  /* only comment */ ").is_empty());

        let sql = "SELECT 1 FROM dual;\n  SELECT 2 FROM dual";
        let stmts = split_statements(sql);
        assert_eq!(stmts.len(), 2);
        assert_eq!(stmts[1].sql, "SELECT 2 FROM dual");

        let between = sql.find('\n').unwrap() + 1;
        assert_eq!(
            statement_at_offset(sql, between).unwrap().sql,
            "SELECT 1 FROM dual"
        );
    }

    #[test]
    fn handles_empty_redundant_semicolons_and_japanese_offsets() {
        assert!(split_statements("").is_empty());
        assert!(split_statements(";;; \n ;").is_empty());
        assert!(statement_at_offset("", 0).is_none());

        let sql = "/* 先頭コメント */\nSELECT 'あ;い' FROM 社員; SELECT 'う' FROM 部署;";
        let stmts = split_statements(sql);
        assert_eq!(stmts.len(), 2);
        assert_eq!(stmts[0].sql, "SELECT 'あ;い' FROM 社員");
        assert_eq!(stmts[1].sql, "SELECT 'う' FROM 部署");

        // 先頭コメント位置や範囲外オフセットでもパニックせず妥当な文を返す
        assert_eq!(
            statement_at_offset(sql, 0).unwrap().sql,
            "SELECT 'あ;い' FROM 社員"
        );
        assert_eq!(
            statement_at_offset(sql, usize::MAX).unwrap().sql,
            "SELECT 'う' FROM 部署"
        );
    }
}
