//! コンテキスト認識コード補完（予約語・組み込み関数・テーブル・エイリアス別カラム・パラメータヒント）モジュール。

use crate::lexer::{TokenKind, tokenize};
use std::collections::HashMap;

/// SQL 組み込み関数のパラメータヒント定義。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionHint {
    /// 関数名（大文字）
    pub name: &'static str,
    /// 引数シグネチャ表記
    pub signature: &'static str,
    /// 日本語の簡潔な説明
    pub description: &'static str,
}

/// カーソル位置から推定されるコード補完コンテキスト。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionContext {
    /// `alias.` または `table.` の直後（対象テーブルのカラム候補を提示）
    AliasColumns {
        /// ドットの直前に書かれたエイリアス名またはテーブル名
        qualifier: String,
        /// ドット以降に入力済みのプレフィックス
        prefix: String,
    },
    /// `FROM` / `JOIN` / `UPDATE` / `INTO` の直後（テーブル・ビュー・シノニム候補を提示）
    TableName {
        /// 入力済みプレフィックス
        prefix: String,
    },
    /// 一般位置（予約語・組み込み関数・テーブル候補を提示）
    General {
        /// 入力済みプレフィックス
        prefix: String,
    },
}

/// カーソル位置の補完コンテキストと、SQL 文全体から抽出した `エイリアス(小文字) -> テーブル名` マップを返す。
///
/// # 引数
/// - `sql`: エディタ内の SQL テキスト全体
/// - `cursor_byte_offset`: カーソル位置（バイトオフセット。UTF-8 文字境界でない場合は直前の有効境界へ丸める）
///
/// # 戻り値
/// `(推定された補完コンテキスト, 小文字正規化されたエイリアス -> テーブル名マップ)` のタプル。
///
/// # 使用例
///
/// ```
/// use ququ_sql::{CompletionContext, analyze_completion_context};
///
/// let sql = "SELECT e.na FROM EMP e";
/// let pos = sql.find("e.na").unwrap() + 4;
/// let (ctx, aliases) = analyze_completion_context(sql, pos);
/// assert_eq!(
///     ctx,
///     CompletionContext::AliasColumns {
///         qualifier: "e".into(),
///         prefix: "na".into(),
///     }
/// );
/// assert_eq!(aliases.get("e").map(String::as_str), Some("EMP"));
/// ```
pub fn analyze_completion_context(
    sql: &str,
    cursor_byte_offset: usize,
) -> (CompletionContext, HashMap<String, String>) {
    let aliases = extract_table_aliases(sql);
    // マルチバイト文字（日本語コメント等）の途中にカーソルオフセットがあってもパニックさせない
    let safe_end = clamp_char_boundary(sql, cursor_byte_offset);
    let before = &sql[..safe_end];

    // 1. 直前が `qualifier.prefix` 形式かチェック
    if let Some((qualifier, prefix)) = detect_dot_completion(before) {
        return (
            CompletionContext::AliasColumns { qualifier, prefix },
            aliases,
        );
    }

    // 2. 現在入力中の単語プレフィックスと、その直前の有意トークンを調べる
    let (prefix, before_word) = split_trailing_word(before);
    let tokens = tokenize(before_word);
    let last_sig = tokens
        .iter()
        .rev()
        .find(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment));

    if let Some(tok) = last_sig {
        let upper = before_word[tok.range.clone()].to_ascii_uppercase();
        if matches!(
            upper.as_str(),
            "FROM" | "JOIN" | "UPDATE" | "INTO" | "TABLE"
        ) {
            return (
                CompletionContext::TableName {
                    prefix: prefix.to_string(),
                },
                aliases,
            );
        }
    }

    (
        CompletionContext::General {
            prefix: prefix.to_string(),
        },
        aliases,
    )
}

/// SQL 文全体から `FROM / JOIN / UPDATE / INTO` の `table [AS] alias` 対応を抽出する。
///
/// `schema.table` の場合はスキーマ修飾を除いた `table` を値に登録します。
/// キーは小文字正規化したエイリアス名（およびテーブル名自身）、値はテーブル物理名です。
///
/// # 使用例
///
/// ```
/// use ququ_sql::extract_table_aliases;
///
/// let aliases = extract_table_aliases("SELECT * FROM SCOTT.\"EMP\" AS e");
/// assert_eq!(aliases.get("e").map(String::as_str), Some("EMP"));
/// ```
pub fn extract_table_aliases(sql: &str) -> HashMap<String, String> {
    let tokens = tokenize(sql);
    let sig: Vec<_> = tokens
        .iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();

    let mut map = HashMap::new();
    let mut i = 0usize;
    while i < sig.len() {
        let head = sql[sig[i].range.clone()].to_ascii_uppercase();
        if matches!(head.as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO") {
            let mut j = i + 1;
            // `schema.table` または `table` を読み取る
            if j < sig.len() && is_ident_like(&sig[j].kind) {
                let mut table_name = unquote_ident(&sql[sig[j].range.clone()]);
                j += 1;
                if j + 1 < sig.len()
                    && &sql[sig[j].range.clone()] == "."
                    && is_ident_like(&sig[j + 1].kind)
                {
                    table_name = unquote_ident(&sql[sig[j + 1].range.clone()]);
                    j += 2;
                }
                if !table_name.is_empty() {
                    map.insert(table_name.to_ascii_lowercase(), table_name.clone());
                    // 任意の `AS` をスキップ
                    if j < sig.len() && sql[sig[j].range.clone()].eq_ignore_ascii_case("AS") {
                        j += 1;
                    }
                    // 次のトークンが予約語でない識別子ならエイリアスとして登録
                    if j < sig.len() && sig[j].kind == TokenKind::Identifier {
                        let alias = unquote_ident(&sql[sig[j].range.clone()]);
                        if !alias.is_empty() {
                            map.insert(alias.to_ascii_lowercase(), table_name);
                        }
                    }
                }
            }
        }
        i += 1;
    }
    map
}

/// カーソル位置が組み込み関数の引数リスト内にある場合、対応する [`FunctionHint`] を返す。
///
/// ネストされた関数呼び出し（例: `NVL(TO_CHAR(dt), `）では、まだ閉じられていない最も内側の関数を特定します。
///
/// # 引数
/// - `sql`: SQL 文字列
/// - `cursor_byte_offset`: カーソル位置（バイトオフセット）
///
/// # 戻り値
/// 組み込み関数リストに一致する [`FunctionHint`] への参照（関数外または未知関数なら `None`）。
///
/// # 使用例
///
/// ```
/// use ququ_sql::parameter_hint_at_cursor;
///
/// let sql = "SELECT NVL(TO_CHAR(dt, 'YYYY'), ";
/// let hint = parameter_hint_at_cursor(sql, sql.len()).unwrap();
/// assert_eq!(hint.name, "NVL");
/// ```
pub fn parameter_hint_at_cursor(
    sql: &str,
    cursor_byte_offset: usize,
) -> Option<&'static FunctionHint> {
    let safe_end = clamp_char_boundary(sql, cursor_byte_offset);
    let before = &sql[..safe_end];
    let tokens = tokenize(before);
    let sig: Vec<_> = tokens
        .iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();

    // 末尾から逆走査し、閉じられていない最も内側の `(` の直前トークンを探す
    let mut depth = 0i32;
    for idx in (0..sig.len()).rev() {
        let text = &before[sig[idx].range.clone()];
        if text == ")" {
            depth += 1;
        } else if text == "(" {
            if depth == 0 {
                if idx > 0 {
                    let fn_name = &before[sig[idx - 1].range.clone()];
                    return BUILTIN_FUNCTIONS
                        .iter()
                        .find(|h| h.name.eq_ignore_ascii_case(fn_name));
                }
                return None;
            }
            depth -= 1;
        }
    }
    None
}

/// 補完候補として提示する標準 SQL キーワード一覧を返す。
pub fn sql_keywords() -> &'static [&'static str] {
    &[
        "SELECT",
        "FROM",
        "WHERE",
        "AND",
        "OR",
        "NOT",
        "IN",
        "IS",
        "NULL",
        "LIKE",
        "BETWEEN",
        "EXISTS",
        "ORDER BY",
        "GROUP BY",
        "HAVING",
        "INNER JOIN",
        "LEFT JOIN",
        "RIGHT JOIN",
        "FULL JOIN",
        "CROSS JOIN",
        "ON",
        "AS",
        "DISTINCT",
        "UNION",
        "UNION ALL",
        "CASE",
        "WHEN",
        "THEN",
        "ELSE",
        "END",
        "INSERT INTO",
        "VALUES",
        "UPDATE",
        "SET",
        "DELETE FROM",
        "MERGE INTO",
        "CREATE TABLE",
        "ALTER TABLE",
        "DROP TABLE",
        "COMMIT",
        "ROLLBACK",
        "WITH",
        "ASC",
        "DESC",
        "FETCH FIRST",
        "ROWNUM",
        "SYSDATE",
        "SYSTIMESTAMP",
        "DUAL",
    ]
}

/// 補完候補・パラメータヒント共用の組み込み関数一覧を返す。
pub fn sql_builtin_functions() -> &'static [FunctionHint] {
    BUILTIN_FUNCTIONS
}

const BUILTIN_FUNCTIONS: &[FunctionHint] = &[
    FunctionHint {
        name: "NVL",
        signature: "NVL(expr1, expr2)",
        description: "expr1 が NULL の場合に expr2 を返す (Oracle)",
    },
    FunctionHint {
        name: "NVL2",
        signature: "NVL2(expr1, expr2, expr3)",
        description: "expr1 が非 NULL なら expr2、NULL なら expr3 を返す",
    },
    FunctionHint {
        name: "COALESCE",
        signature: "COALESCE(expr1, expr2, ...)",
        description: "引数の中で最初の非 NULL 値を返す",
    },
    FunctionHint {
        name: "DECODE",
        signature: "DECODE(expr, search1, result1, ..., default)",
        description: "値の一致に応じて分岐結果を返す (Oracle)",
    },
    FunctionHint {
        name: "TO_CHAR",
        signature: "TO_CHAR(value, format_mask)",
        description: "日付や数値を指定書式の文字列へ変換する",
    },
    FunctionHint {
        name: "TO_DATE",
        signature: "TO_DATE(string, format_mask)",
        description: "文字列を指定書式の日付型へ変換する",
    },
    FunctionHint {
        name: "TO_NUMBER",
        signature: "TO_NUMBER(string [, format_mask])",
        description: "文字列を数値型へ変換する",
    },
    FunctionHint {
        name: "SUBSTR",
        signature: "SUBSTR(string, start_pos [, length])",
        description: "文字列の部分切り出しを行う",
    },
    FunctionHint {
        name: "INSTR",
        signature: "INSTR(string, substring [, start_pos [, occurrence]])",
        description: "部分文字列の出現位置を返す",
    },
    FunctionHint {
        name: "REPLACE",
        signature: "REPLACE(string, search_str [, replace_str])",
        description: "文字列内の指定箇所を置換する",
    },
    FunctionHint {
        name: "TRIM",
        signature: "TRIM([LEADING|TRAILING|BOTH trim_char FROM] string)",
        description: "前後の空白または指定文字を除去する",
    },
    FunctionHint {
        name: "LPAD",
        signature: "LPAD(string, length [, pad_str])",
        description: "指定長になるまで左側を文字で埋める",
    },
    FunctionHint {
        name: "RPAD",
        signature: "RPAD(string, length [, pad_str])",
        description: "指定長になるまで右側を文字で埋める",
    },
    FunctionHint {
        name: "UPPER",
        signature: "UPPER(string)",
        description: "文字列を大文字へ変換する",
    },
    FunctionHint {
        name: "LOWER",
        signature: "LOWER(string)",
        description: "文字列を小文字へ変換する",
    },
    FunctionHint {
        name: "LENGTH",
        signature: "LENGTH(string)",
        description: "文字列の文字数を返す",
    },
    FunctionHint {
        name: "ROUND",
        signature: "ROUND(number [, decimal_places])",
        description: "数値を四捨五入する",
    },
    FunctionHint {
        name: "TRUNC",
        signature: "TRUNC(value [, format_or_places])",
        description: "数値または日付を切り捨てる",
    },
    FunctionHint {
        name: "COUNT",
        signature: "COUNT(* | [DISTINCT] expr)",
        description: "件数を集計する",
    },
    FunctionHint {
        name: "SUM",
        signature: "SUM([DISTINCT] expr)",
        description: "合計値を集計する",
    },
    FunctionHint {
        name: "AVG",
        signature: "AVG([DISTINCT] expr)",
        description: "平均値を集計する",
    },
    FunctionHint {
        name: "MIN",
        signature: "MIN(expr)",
        description: "最小値を集計する",
    },
    FunctionHint {
        name: "MAX",
        signature: "MAX(expr)",
        description: "最大値を集計する",
    },
    FunctionHint {
        name: "LISTAGG",
        signature: "LISTAGG(expr, delimiter) WITHIN GROUP (ORDER BY ...)",
        description: "複数行の文字列を区切り文字で連結する (Oracle)",
    },
    FunctionHint {
        name: "IFNULL",
        signature: "IFNULL(expr1, expr2)",
        description: "expr1 が NULL の場合に expr2 を返す (SQLite)",
    },
];

/// バイトインデックスが UTF-8 文字境界に一致するよう後方（小さい側）へ補正する。
fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// テーブル名・エイリアス候補になり得るトークン種別かを判定する。
fn is_ident_like(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::Identifier | TokenKind::Keyword)
}

/// ダブルクォート識別子（`""` エスケープ含む）の外側の引用符を剥がす。
fn unquote_ident(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].replace("\"\"", "\"")
    } else {
        t.to_string()
    }
}

/// 文字列末尾の入力中識別子（`prefix`）とその手前のテキストへ分割する。
fn split_trailing_word(before: &str) -> (&str, &str) {
    let start = before
        .char_indices()
        .rev()
        .take_while(|&(_, c)| c.is_alphanumeric() || c == '_' || c == '$')
        .last()
        .map_or(before.len(), |(idx, _)| idx);
    (&before[start..], &before[..start])
}

fn detect_dot_completion(before: &str) -> Option<(String, String)> {
    let (prefix, rest) = split_trailing_word(before);
    let rest_no_dot = rest.strip_suffix('.')?;
    let (qualifier, _) = split_trailing_word(rest_no_dot);
    if qualifier.is_empty() {
        return None;
    }
    Some((qualifier.to_string(), prefix.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_alias_column_table_and_parameter_hint_contexts() {
        let sql = "SELECT e.en FROM SCOTT.EMP e JOIN DEPT d ON e.deptno = d.deptno";
        let pos = sql.find("e.en").unwrap() + 4;
        let (ctx, aliases) = analyze_completion_context(sql, pos);
        assert_eq!(
            ctx,
            CompletionContext::AliasColumns {
                qualifier: "e".to_string(),
                prefix: "en".to_string(),
            }
        );
        assert_eq!(aliases.get("e").map(String::as_str), Some("EMP"));
        assert_eq!(aliases.get("d").map(String::as_str), Some("DEPT"));

        let sql2 = "SELECT * FROM us";
        let (ctx2, _) = analyze_completion_context(sql2, sql2.len());
        assert_eq!(
            ctx2,
            CompletionContext::TableName {
                prefix: "us".to_string(),
            }
        );

        let sql3 = "SELECT TO_CHAR(hiredate, ";
        let hint = parameter_hint_at_cursor(sql3, sql3.len()).unwrap();
        assert_eq!(hint.name, "TO_CHAR");
    }

    #[test]
    fn handles_empty_multibyte_boundary_nested_hints_and_quoted_aliases() {
        // 空入力・先頭位置・一般位置
        let (empty_ctx, empty_aliases) = analyze_completion_context("", 0);
        assert_eq!(
            empty_ctx,
            CompletionContext::General {
                prefix: String::new()
            }
        );
        assert!(empty_aliases.is_empty());

        // 日本語コメント内の非文字境界バイトオフセットでも安全に丸められる
        let jp = "SELECT 'あいう' FROM 社員マスタ AS s WHERE s.";
        let mid_utf8 = jp.find('あ').unwrap() + 1;
        let (ctx_mid, _) = analyze_completion_context(jp, mid_utf8);
        assert!(matches!(ctx_mid, CompletionContext::General { .. }));

        let (ctx_dot, aliases_jp) = analyze_completion_context(jp, jp.len());
        assert_eq!(
            ctx_dot,
            CompletionContext::AliasColumns {
                qualifier: "s".to_string(),
                prefix: String::new(),
            }
        );
        assert_eq!(aliases_jp.get("s").map(String::as_str), Some("社員マスタ"));

        // UPDATE / INTO / クォート識別子エイリアス
        let dml = "UPDATE \"SCHEMA\".\"MY_TABLE\" m SET m.x = 1";
        let aliases_dml = extract_table_aliases(dml);
        assert_eq!(aliases_dml.get("m").map(String::as_str), Some("MY_TABLE"));

        // ネスト関数ヒント: 内側が閉じていれば外側の関数を返す
        let nested = "SELECT NVL(TO_CHAR(dt, 'YYYY'), ";
        assert_eq!(
            parameter_hint_at_cursor(nested, nested.len()).unwrap().name,
            "NVL"
        );
        // 完全に閉じた後や未知関数では None
        let closed = "SELECT NVL(a, b) FROM dual";
        assert!(parameter_hint_at_cursor(closed, closed.len()).is_none());
        let unknown = "SELECT MY_CUSTOM_FUNC(a";
        assert!(parameter_hint_at_cursor(unknown, unknown.len()).is_none());
        assert!(!sql_keywords().is_empty());
        assert!(!sql_builtin_functions().is_empty());
    }
}
