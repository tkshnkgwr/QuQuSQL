//! グリッドデータのクリップボード貼付（Excel 互換 TSV）およびファイル出力モジュール。
//!
//! CSV / TSV / INSERT 文のエクスポートと、改行やダブルクォートを含む
//! Excel 形式の TSV パースを提供する。

use std::fmt::Write;

use crate::{CellValue, ColumnMeta, SqlDialect};

/// Excel 互換の TSV テキストを行・列の 2 次元文字列配列に分解する。
///
/// ダブルクォートで囲まれたセル内改行や `""` エスケープ、CRLF / LF / CR 改行に対応し、
/// 末尾の余分な改行 1 つ分は空行として扱いません。
///
/// # 引数
/// - `text`: クリップボードなどから取得した TSV テキスト
///
/// # 戻り値
/// 行ごとのセル文字列ベクタ（空入力の場合は空の `Vec`）。
///
/// # 使用例
///
/// ```
/// use ququ_core::parse_tsv;
///
/// let rows = parse_tsv("1\t\"a\nb\"\r\n2\t\"x\"\"y\"\r\n");
/// assert_eq!(rows, vec![vec!["1", "a\nb"], vec!["2", "x\"y"]]);
/// ```
pub fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    // 1. Excel のコピー終端には `\r\n` が付与されるため、末尾の単独改行を 1 回だけ剥がす
    let normalized = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .or_else(|| text.strip_suffix('\r'))
        .unwrap_or(text);

    if normalized.is_empty() {
        return Vec::new();
    }

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_cell = String::new();
    let mut in_quotes = false;
    // セル先頭の `"` のみをクォート開始として解釈するための状態フラグ
    let mut at_cell_start = true;
    let mut chars = normalized.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    // `""` はエスケープされたリテラル `"`
                    chars.next();
                    current_cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else if ch == '\r' {
                // クォート内の CRLF / CR は内部表現として `\n` に正規化する
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                current_cell.push('\n');
            } else {
                current_cell.push(ch);
            }
            continue;
        }

        if at_cell_start && ch == '"' {
            in_quotes = true;
            at_cell_start = false;
            continue;
        }

        match ch {
            '\t' => {
                current_row.push(std::mem::take(&mut current_cell));
                at_cell_start = true;
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                current_row.push(std::mem::take(&mut current_cell));
                rows.push(std::mem::take(&mut current_row));
                at_cell_start = true;
            }
            '\n' => {
                current_row.push(std::mem::take(&mut current_cell));
                rows.push(std::mem::take(&mut current_row));
                at_cell_start = true;
            }
            other => {
                current_cell.push(other);
                at_cell_start = false;
            }
        }
    }

    current_row.push(current_cell);
    rows.push(current_row);
    rows
}

/// CSV 文字列としてセル 1 つ分をフォーマットする（RFC 4180 準拠）。
fn push_csv_field(out: &mut String, val: &CellValue) {
    if matches!(val, CellValue::Null) {
        return;
    }
    let s = val.display_str();
    if s.contains([',', '"', '\n', '\r']) {
        out.push('"');
        for ch in s.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
    } else {
        out.push_str(&s);
    }
}

/// TSV 文字列としてセル 1 つ分をフォーマットする（Excel 互換クォート）。
fn push_tsv_field(out: &mut String, val: &CellValue) {
    if matches!(val, CellValue::Null) {
        return;
    }
    let s = val.display_str();
    if s.contains(['\t', '"', '\n', '\r']) {
        out.push('"');
        for ch in s.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
    } else {
        out.push_str(&s);
    }
}

/// カラム定義と行データから CSV 文字列を生成する（ヘッダ行あり）。
///
/// [`export_csv_with_header`] に `include_header = true` を渡すショートカットです。
pub fn export_csv<'a, R>(columns: &[ColumnMeta], rows: R) -> String
where
    R: IntoIterator<Item = Vec<&'a CellValue>>,
{
    export_csv_with_header(columns, rows, true)
}

/// カラム定義と行データから CSV 文字列を生成する（ヘッダ行出力の有無を選択可能）。
///
/// `NULL` セルは空欄として出力し、`,`・`"`・改行を含む値は RFC 4180 準拠でダブルクォート囲み・`""` エスケープします。
pub fn export_csv_with_header<'a, R>(
    columns: &[ColumnMeta],
    rows: R,
    include_header: bool,
) -> String
where
    R: IntoIterator<Item = Vec<&'a CellValue>>,
{
    let mut out = String::new();
    if include_header {
        for (idx, col) in columns.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            let header_val = CellValue::Text(col.name.as_str().into());
            push_csv_field(&mut out, &header_val);
        }
        out.push('\n');
    }

    for row in rows {
        for (idx, cell) in row.into_iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_csv_field(&mut out, cell);
        }
        out.push('\n');
    }
    out
}

/// カラム定義と行データから TSV 文字列を生成する（ヘッダ出力の有無を選択可能）。
pub fn export_tsv<'a, R>(columns: &[ColumnMeta], rows: R, include_header: bool) -> String
where
    R: IntoIterator<Item = Vec<&'a CellValue>>,
{
    let mut out = String::new();
    if include_header {
        for (idx, col) in columns.iter().enumerate() {
            if idx > 0 {
                out.push('\t');
            }
            let header_val = CellValue::Text(col.name.as_str().into());
            push_tsv_field(&mut out, &header_val);
        }
        out.push('\n');
    }

    for row in rows {
        for (idx, cell) in row.into_iter().enumerate() {
            if idx > 0 {
                out.push('\t');
            }
            push_tsv_field(&mut out, cell);
        }
        out.push('\n');
    }
    out
}

/// SQL リテラル表現へ整形する（プレビュー表示および INSERT 文エクスポート用）。
///
/// # 引数
/// - `val`: 変換対象の [`CellValue`]
/// - `dialect`: バイナリリテラル形式等を切り替える [`SqlDialect`]
///
/// # 戻り値
/// 方言に応じた SQL リテラル文字列。非有限浮動小数点（`NaN` / `Inf`）は安全のため `NULL` になります。
///
/// # 使用例
///
/// ```
/// use ququ_core::{CellValue, SqlDialect, format_sql_literal};
///
/// assert_eq!(format_sql_literal(&CellValue::Text("a'b".into()), SqlDialect::Oracle), "'a''b'");
/// assert_eq!(format_sql_literal(&CellValue::Null, SqlDialect::Sqlite), "NULL");
/// ```
pub fn format_sql_literal(val: &CellValue, dialect: SqlDialect) -> String {
    match val {
        CellValue::Null => "NULL".to_string(),
        CellValue::Bool(b) => {
            if *b {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        CellValue::Int(n) => n.to_string(),
        CellValue::Float(f) => {
            if f.is_finite() {
                f.to_string()
            } else {
                "NULL".to_string()
            }
        }
        CellValue::Decimal(s) => {
            let trimmed = s.trim();
            if trimmed.parse::<f64>().is_ok() {
                trimmed.to_string()
            } else {
                quote_sql_string(trimmed)
            }
        }
        CellValue::Text(s) | CellValue::DateTime(s) => quote_sql_string(s),
        CellValue::Bytes(bytes) => {
            let mut hex = String::with_capacity(bytes.len() * 2);
            for b in bytes.iter() {
                let _ = write!(hex, "{b:02X}");
            }
            match dialect {
                SqlDialect::Sqlite | SqlDialect::Mysql => format!("X'{hex}'"),
                SqlDialect::Oracle => format!("HEXTORAW('{hex}')"),
                SqlDialect::Postgres => format!("E'\\\\x{hex}'"),
                SqlDialect::Mssql => format!("0x{hex}"),
            }
        }
    }
}

/// SQL 識別子（テーブル名・列名）を必要最小限にクォートする。
///
/// ASCII 英数字とアンダースコアのみで構成され先頭が数字でない場合はそのまま返し、
/// スペース・日本語・記号・数字始まりの場合は対象 DB 方言の区切り文字で囲みエスケープします。
///
/// # 引数
/// - `ident`: テーブル名や列名などの識別子
/// - `dialect`: クォート記号（`"..."` / `` `...` `` / `[...]`）を決定する [`SqlDialect`]
///
/// # 使用例
///
/// ```
/// use ququ_core::{SqlDialect, quote_identifier};
///
/// assert_eq!(quote_identifier("USER_ID", SqlDialect::Oracle), "USER_ID");
/// assert_eq!(quote_identifier("社員名", SqlDialect::Oracle), "\"社員名\"");
/// assert_eq!(quote_identifier("user name", SqlDialect::Mysql), "`user name`");
/// assert_eq!(quote_identifier("user name", SqlDialect::Mssql), "[user name]");
/// ```
pub fn quote_identifier(ident: &str, dialect: SqlDialect) -> String {
    let clean = ident.trim();
    // 安全な単純識別子（英数字・`_` のみで数字始まりでない）のみクォートを省略する
    let is_simple =
        !clean.is_empty() && clean.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if is_simple && !clean.starts_with(|c: char| c.is_ascii_digit()) {
        clean.to_string()
    } else {
        match dialect {
            SqlDialect::Sqlite | SqlDialect::Oracle | SqlDialect::Postgres => {
                let escaped = clean.replace('"', "\"\"");
                format!("\"{escaped}\"")
            }
            SqlDialect::Mysql => {
                let escaped = clean.replace('`', "``");
                format!("`{escaped}`")
            }
            SqlDialect::Mssql => {
                let escaped = clean.replace(']', "]]");
                format!("[{escaped}]")
            }
        }
    }
}

/// カラム定義と行データから `INSERT INTO ... VALUES (...);` 群を生成する。
pub fn export_insert_sql<'a, R>(
    table_name: &str,
    columns: &[ColumnMeta],
    rows: R,
    dialect: SqlDialect,
) -> String
where
    R: IntoIterator<Item = Vec<&'a CellValue>>,
{
    let quoted_table = quote_identifier(table_name, dialect);
    let col_list = columns
        .iter()
        .map(|c| quote_identifier(&c.name, dialect))
        .collect::<Vec<_>>()
        .join(", ");

    let mut out = String::new();
    for row in rows {
        let vals = row
            .into_iter()
            .map(|cell| format_sql_literal(cell, dialect))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            out,
            "INSERT INTO {quoted_table} ({col_list}) VALUES ({vals});"
        );
    }
    out
}

/// シングルクォートで SQL 文字列リテラルをエスケープする。
fn quote_sql_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// ファイルエクスポート時の出力文字コード。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportEncoding {
    /// UTF-8（BOM なし）
    #[default]
    Utf8,
    /// UTF-8（BOM 付き：Excel での文字化け防止に推奨）
    Utf8Bom,
    /// Shift_JIS (CP932)
    ShiftJis,
    /// EUC-JP
    EucJp,
    /// UTF-16 LE（BOM 付き）
    Utf16LeBom,
}

impl ExportEncoding {
    /// UI 表示用ラベルを返す。
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 (BOM付き / Excel向け)",
            Self::ShiftJis => "Shift_JIS (CP932)",
            Self::EucJp => "EUC-JP",
            Self::Utf16LeBom => "UTF-16 LE (BOM付き)",
        }
    }
}

/// 区切り文字・囲み文字・文字コード・改行コードを指定するエクスポート設定。
#[derive(Debug, Clone)]
pub struct ExportOptions {
    /// 列区切り文字（CSV は `,`、TSV は `\t`）
    pub delimiter: char,
    /// 囲み文字（`Some('"')` / `Some('\'')` / `None`）
    pub quote_char: Option<char>,
    /// すべての非 NULL フィールドを強制的に囲むか
    pub quote_all: bool,
    /// 先頭行にヘッダ（カラム名）を出力するか
    pub include_header: bool,
    /// 出力文字コード
    pub encoding: ExportEncoding,
    /// 改行コード（`\r\n` または `\n`）
    pub line_ending: String,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            delimiter: ',',
            quote_char: Some('"'),
            quote_all: false,
            include_header: true,
            encoding: ExportEncoding::Utf8Bom,
            line_ending: "\r\n".to_string(),
        }
    }
}

/// 文字列を指定文字コードのバイト列へエンコードする。
///
/// # 引数
/// - `text`: エンコード元の UTF-8 文字列
/// - `encoding`: 出力先の [`ExportEncoding`]
///
/// # 戻り値
/// BOM（必要な場合）を含むエンコード済みバイト列。
///
/// # 使用例
///
/// ```
/// use ququ_core::{ExportEncoding, encode_export_bytes};
///
/// let bom_utf8 = encode_export_bytes("A", ExportEncoding::Utf8Bom);
/// assert_eq!(bom_utf8, vec![0xEF, 0xBB, 0xBF, b'A']);
/// ```
pub fn encode_export_bytes(text: &str, encoding: ExportEncoding) -> Vec<u8> {
    match encoding {
        ExportEncoding::Utf8 => text.as_bytes().to_vec(),
        ExportEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(3 + text.len());
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(text.as_bytes());
            out
        }
        ExportEncoding::ShiftJis => {
            let (cow, _, _) = encoding_rs::SHIFT_JIS.encode(text);
            cow.into_owned()
        }
        ExportEncoding::EucJp => {
            let (cow, _, _) = encoding_rs::EUC_JP.encode(text);
            cow.into_owned()
        }
        ExportEncoding::Utf16LeBom => {
            let mut out = Vec::with_capacity(2 + text.len() * 2);
            out.extend_from_slice(&[0xFF, 0xFE]);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            out
        }
    }
}

/// 任意の区切り文字・囲み文字・改行コード指定で CSV / TSV 等を生成する。
pub fn export_delimited_with_options<'a, R>(
    columns: &[ColumnMeta],
    rows: R,
    opts: &ExportOptions,
) -> String
where
    R: IntoIterator<Item = Vec<&'a CellValue>>,
{
    let mut out = String::new();
    let eol = if opts.line_ending.is_empty() {
        "\n"
    } else {
        opts.line_ending.as_str()
    };

    let push_field = |buf: &mut String, s: &str, is_null: bool| {
        if is_null {
            return;
        }
        match opts.quote_char {
            Some(q) => {
                let needs_quote = opts.quote_all
                    || s.contains(opts.delimiter)
                    || s.contains(q)
                    || s.contains('\n')
                    || s.contains('\r');
                if needs_quote {
                    buf.push(q);
                    for ch in s.chars() {
                        if ch == q {
                            buf.push(q);
                        }
                        buf.push(ch);
                    }
                    buf.push(q);
                } else {
                    buf.push_str(s);
                }
            }
            None => buf.push_str(s),
        }
    };

    if opts.include_header {
        for (idx, col) in columns.iter().enumerate() {
            if idx > 0 {
                out.push(opts.delimiter);
            }
            push_field(&mut out, col.name.as_str(), false);
        }
        out.push_str(eol);
    }

    for row in rows {
        for (idx, cell) in row.into_iter().enumerate() {
            if idx > 0 {
                out.push(opts.delimiter);
            }
            if matches!(cell, CellValue::Null) {
                push_field(&mut out, "", true);
            } else {
                let s = cell.display_str();
                push_field(&mut out, &s, false);
            }
        }
        out.push_str(eol);
    }
    out
}

/// 選択セル値一覧から SQL の `IN (...)` 句を生成する（NULL は除外、重複は除去）。
///
/// # 使用例
///
/// ```
/// use ququ_core::{CellValue, SqlDialect, export_in_clause};
///
/// let vals = [CellValue::Int(10), CellValue::Null, CellValue::Int(10), CellValue::Int(20)];
/// assert_eq!(export_in_clause(vals.iter(), SqlDialect::Oracle), "IN (10, 20)");
/// ```
pub fn export_in_clause<'a, I>(values: I, dialect: SqlDialect) -> String
where
    I: IntoIterator<Item = &'a CellValue>,
{
    let mut seen = std::collections::HashSet::new();
    let mut literals = Vec::new();
    for val in values {
        if val.is_null() {
            continue;
        }
        let lit = format_sql_literal(val, dialect);
        if seen.insert(lit.clone()) {
            literals.push(lit);
        }
    }
    format!("IN ({})", literals.join(", "))
}

/// カラム定義と行データから JSON 配列文字列（整形済み）を生成する。
pub fn export_json<'a, R>(columns: &[ColumnMeta], rows: R) -> String
where
    R: IntoIterator<Item = Vec<&'a CellValue>>,
{
    let mut arr = Vec::new();
    for row in rows {
        let mut obj = serde_json::Map::new();
        for (idx, cell) in row.into_iter().enumerate() {
            let key = columns
                .get(idx)
                .map(|c| c.name.to_string())
                .unwrap_or_else(|| format!("col_{idx}"));
            let json_val = match cell {
                CellValue::Null => serde_json::Value::Null,
                CellValue::Bool(b) => serde_json::Value::Bool(*b),
                CellValue::Int(i) => serde_json::Value::from(*i),
                CellValue::Float(f) => serde_json::Number::from_f64(*f)
                    .map(serde_json::Value::Number)
                    .unwrap_or(serde_json::Value::Null),
                CellValue::Decimal(s) => {
                    if let Ok(i) = s.trim().parse::<i64>() {
                        serde_json::Value::from(i)
                    } else {
                        serde_json::Value::String(s.to_string())
                    }
                }
                CellValue::Text(s) | CellValue::DateTime(s) => {
                    serde_json::Value::String(s.to_string())
                }
                CellValue::Bytes(_) => serde_json::Value::String(cell.display_str().into_owned()),
            };
            obj.insert(key, json_val);
        }
        arr.push(serde_json::Value::Object(obj));
    }
    serde_json::to_string_pretty(&arr).unwrap_or_else(|_| "[]".to_string())
}

/// カラム定義と行データから GitHub Flavored Markdown テーブル文字列を生成する。
pub fn export_markdown<'a, R>(columns: &[ColumnMeta], rows: R) -> String
where
    R: IntoIterator<Item = Vec<&'a CellValue>>,
{
    if columns.is_empty() {
        return String::new();
    }
    let escape_md = |s: &str| -> String {
        s.replace('|', "\\|")
            .replace("\r\n", "<br>")
            .replace(['\n', '\r'], "<br>")
    };

    let mut out = String::new();
    out.push('|');
    for col in columns {
        let _ = write!(out, " {} |", escape_md(col.name.as_str()));
    }
    out.push('\n');

    out.push('|');
    for _ in columns {
        out.push_str(" --- |");
    }
    out.push('\n');

    for row in rows {
        out.push('|');
        for cell in row {
            let text = if cell.is_null() {
                String::new()
            } else {
                escape_md(&cell.display_str())
            };
            let _ = write!(out, " {text} |");
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tsv_handles_excel_quotes_and_newlines() {
        let tsv = "1\t\"hello\r\nworld\"\t\"a\"\"b\"\r\n2\tplain\t\r\n";
        let parsed = parse_tsv(tsv);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0], vec!["1", "hello\nworld", "a\"b"]);
        assert_eq!(parsed[1], vec!["2", "plain", ""]);
    }

    #[test]
    fn export_csv_and_insert_sql_escape_correctly() {
        let cols = vec![
            ColumnMeta {
                name: "ID".into(),
                data_type: "INTEGER".into(),
                nullable: false,
            },
            ColumnMeta {
                name: "NOTE".into(),
                data_type: "TEXT".into(),
                nullable: true,
            },
        ];
        let row1 = [CellValue::Int(1), CellValue::Text("O'Reilly, Inc.".into())];
        let row2 = [CellValue::Int(2), CellValue::Null];

        let csv = export_csv(
            &cols,
            [
                row1.iter().collect::<Vec<_>>(),
                row2.iter().collect::<Vec<_>>(),
            ],
        );
        assert_eq!(csv, "ID,NOTE\n1,\"O'Reilly, Inc.\"\n2,\n");

        let sql = export_insert_sql(
            "USERS",
            &cols,
            [
                row1.iter().collect::<Vec<_>>(),
                row2.iter().collect::<Vec<_>>(),
            ],
            SqlDialect::Oracle,
        );
        assert_eq!(
            sql,
            "INSERT INTO USERS (ID, NOTE) VALUES (1, 'O''Reilly, Inc.');\nINSERT INTO USERS (ID, NOTE) VALUES (2, NULL);\n"
        );
    }

    #[test]
    fn exports_in_clause_json_markdown_and_custom_delimited() {
        let cols = vec![
            ColumnMeta {
                name: "ID".into(),
                data_type: "INTEGER".into(),
                nullable: false,
            },
            ColumnMeta {
                name: "NAME".into(),
                data_type: "TEXT".into(),
                nullable: true,
            },
        ];
        let r1 = [CellValue::Int(1), CellValue::Text("A|B".into())];
        let r2 = [CellValue::Int(1), CellValue::Null];
        let r3 = [CellValue::Int(2), CellValue::Text("C".into())];

        let in_clause = export_in_clause(
            [&r1[0], &r2[0], &r3[0], &CellValue::Null],
            SqlDialect::Sqlite,
        );
        assert_eq!(in_clause, "IN (1, 2)");

        let json = export_json(&cols, [r1.iter().collect(), r2.iter().collect()]);
        assert!(json.contains("\"ID\": 1"));
        assert!(json.contains("\"NAME\": null"));

        let md = export_markdown(&cols, [r1.iter().collect(), r2.iter().collect()]);
        assert!(md.contains("| ID | NAME |"));
        assert!(md.contains("| 1 | A\\|B |"));
        assert!(md.contains("| 1 |  |"));

        let opts = ExportOptions {
            delimiter: ';',
            quote_char: Some('\''),
            quote_all: true,
            include_header: true,
            encoding: ExportEncoding::Utf8Bom,
            line_ending: "\n".to_string(),
        };
        let custom = export_delimited_with_options(&cols, [r3.iter().collect()], &opts);
        assert_eq!(custom, "'ID';'NAME'\n'2';'C'\n");
        let bytes = encode_export_bytes("AB", ExportEncoding::Utf8Bom);
        assert_eq!(bytes, vec![0xEF, 0xBB, 0xBF, b'A', b'B']);
    }

    #[test]
    fn quotes_identifiers_and_bytes_across_all_dialects() {
        assert_eq!(
            quote_identifier("user name", SqlDialect::Postgres),
            "\"user name\""
        );
        assert_eq!(quote_identifier("my`col", SqlDialect::Mysql), "`my``col`");
        assert_eq!(quote_identifier("my]col", SqlDialect::Mssql), "[my]]col]");

        let bin = CellValue::Bytes(vec![0xDE, 0xAD].into());
        assert_eq!(
            format_sql_literal(&bin, SqlDialect::Postgres),
            "E'\\\\xDEAD'"
        );
        assert_eq!(format_sql_literal(&bin, SqlDialect::Mysql), "X'DEAD'");
        assert_eq!(format_sql_literal(&bin, SqlDialect::Mssql), "0xDEAD");
        assert_eq!(
            format_sql_literal(&bin, SqlDialect::Oracle),
            "HEXTORAW('DEAD')"
        );
        assert_eq!(format_sql_literal(&bin, SqlDialect::Sqlite), "X'DEAD'");
    }

    #[test]
    fn handles_edge_cases_for_tsv_json_markdown_and_encodings() {
        // 空入力や末尾改行種別の違い
        assert!(parse_tsv("").is_empty());
        assert!(parse_tsv("\r\n").is_empty());
        assert_eq!(
            parse_tsv("a\tb\nc\td\n"),
            vec![vec!["a", "b"], vec!["c", "d"]]
        );
        assert_eq!(
            parse_tsv("\"line1\rline2\"\tplain\r"),
            vec![vec!["line1\nline2", "plain"]]
        );

        // 識別子の特殊文字・日本語・先頭数字・空文字
        assert_eq!(quote_identifier("123col", SqlDialect::Oracle), "\"123col\"");
        assert_eq!(
            quote_identifier("売上金額", SqlDialect::Postgres),
            "\"売上金額\""
        );
        assert_eq!(quote_identifier("a\"b", SqlDialect::Sqlite), "\"a\"\"b\"");
        assert_eq!(quote_identifier("", SqlDialect::Oracle), "\"\"");

        // 非有限浮動小数点と非数値 Decimal
        assert_eq!(
            format_sql_literal(&CellValue::Float(f64::NAN), SqlDialect::Sqlite),
            "NULL"
        );
        assert_eq!(
            format_sql_literal(&CellValue::Decimal("NaN_text".into()), SqlDialect::Sqlite),
            "'NaN_text'"
        );

        // CSV ヘッダなし / TSV 出力 / Markdown 空カラム
        let cols = vec![ColumnMeta {
            name: "COL|1".into(),
            data_type: "TEXT".into(),
            nullable: true,
        }];
        let row = [CellValue::Text("x\ty".into())];
        assert_eq!(
            export_csv_with_header(&cols, [row.iter().collect()], false),
            "x\ty\n"
        );
        assert_eq!(
            export_tsv(&cols, [row.iter().collect()], true),
            "COL|1\n\"x\ty\"\n"
        );
        assert_eq!(
            export_markdown(&[], std::iter::empty::<Vec<&CellValue>>()),
            ""
        );
        assert_eq!(
            export_in_clause([&CellValue::Null], SqlDialect::Sqlite),
            "IN ()"
        );

        // JSON 変換: NaN, i64 超過 Decimal, 列メタデータ不足時のフォールバック
        let json_row = [
            CellValue::Float(f64::INFINITY),
            CellValue::Decimal("999999999999999999999999".into()),
        ];
        let json = export_json(&cols, [json_row.iter().collect()]);
        assert!(json.contains("\"COL|1\": null"));
        assert!(json.contains("\"col_1\": \"999999999999999999999999\""));

        // UTF-16 LE BOM / Shift_JIS / EUC-JP エンコード確認
        let utf16 = encode_export_bytes("AB", ExportEncoding::Utf16LeBom);
        assert_eq!(utf16, vec![0xFF, 0xFE, b'A', 0x00, b'B', 0x00]);
        assert!(!encode_export_bytes("日本語", ExportEncoding::ShiftJis).is_empty());
        assert!(!encode_export_bytes("日本語", ExportEncoding::EucJp).is_empty());
    }
}
