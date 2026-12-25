//! テーブル仕様書（定義書）の一括出力モジュール（Pure Rust Excel `.xlsx` / Markdown / CSV / HTML）。
//!
//! 外部の Office / ZIP ライブラリに依存せず、複数テーブルのカラム・制約・インデックス定義を
//! Markdown、CSV、スタンドアロン HTML、および OOXML 準拠の Excel ワークブック（`.xlsx`）へ出力します。

use crate::{ColumnDetail, ConstraintDetail, IndexDetail};
use std::fmt::Write as _;

/// 1 テーブル分の仕様書出力用メタデータ束。
#[derive(Debug, Clone)]
pub struct TableSpec {
    /// 所有スキーマ名。
    pub owner: String,
    /// テーブル物理名。
    pub name: String,
    /// テーブルコメント（論理名等）。
    pub comments: String,
    /// カラム定義一覧。
    pub columns: Vec<ColumnDetail>,
    /// インデックス定義一覧。
    pub indexes: Vec<IndexDetail>,
    /// 制約定義一覧。
    pub constraints: Vec<ConstraintDetail>,
}

/// テーブル仕様書の出力フォーマット種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecExportFormat {
    /// Excel ワークブック（`.xlsx`：Pure Rust 生成）
    ExcelXlsx,
    /// Markdown（`.md`）
    Markdown,
    /// CSV（`.csv`）
    Csv,
    /// HTML（`.html`）
    Html,
}

impl SpecExportFormat {
    /// UI 表示用ラベルを返す。
    pub fn label(self) -> &'static str {
        match self {
            Self::ExcelXlsx => "Excel (.xlsx)",
            Self::Markdown => "Markdown (.md)",
            Self::Csv => "CSV (.csv)",
            Self::Html => "HTML (.html)",
        }
    }

    /// 既定のファイル拡張子（ドットなし）を返す。
    pub fn extension(self) -> &'static str {
        match self {
            Self::ExcelXlsx => "xlsx",
            Self::Markdown => "md",
            Self::Csv => "csv",
            Self::Html => "html",
        }
    }
}

/// テーブル仕様書一式を Markdown 形式へ出力する。
///
/// 先頭に全テーブルの目次テーブルを配置し、続けて各テーブルのカラム・制約・インデックス一覧を出力します。
/// パイプ文字 `|` は `\|`、改行は `<br>` にエスケープされます。
///
/// # 引数
/// - `specs`: 出力対象の [`TableSpec`] スライス
///
/// # 戻り値
/// Markdown 形式のテーブル定義書文字列。
///
/// # 使用例
///
/// ```
/// use ququ_core::{ColumnDetail, TableSpec, export_table_specs_markdown};
///
/// let spec = TableSpec {
///     owner: "APP".into(),
///     name: "USERS".into(),
///     comments: "利用者マスタ".into(),
///     columns: vec![ColumnDetail {
///         name: "ID".into(),
///         data_type: "NUMBER".into(),
///         length: "10".into(),
///         nullable: false,
///         is_pk: true,
///         comments: "主キー".into(),
///     }],
///     indexes: vec![],
///     constraints: vec![],
/// };
/// let md = export_table_specs_markdown(&[spec]);
/// assert!(md.contains("## APP.USERS"));
/// ```
pub fn export_table_specs_markdown(specs: &[TableSpec]) -> String {
    let mut out = String::from("# テーブル定義書\n\n");
    out.push_str("## 目次\n\n| No | スキーマ | テーブル名 | コメント | 列数 |\n| --- | --- | --- | --- | --- |\n");
    for (i, s) in specs.iter().enumerate() {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            i + 1,
            esc_md(&s.owner),
            esc_md(&s.name),
            esc_md(&s.comments),
            s.columns.len()
        );
    }
    out.push('\n');

    for s in specs {
        let _ = writeln!(out, "---\n\n## {}.{}", s.owner, s.name);
        if !s.comments.is_empty() {
            let _ = writeln!(out, "\n> {}", s.comments);
        }
        out.push_str("\n### カラム一覧\n\n| No | PK | カラム名 | データ型 | 長さ | NULL | コメント |\n| --- | --- | --- | --- | --- | --- | --- |\n");
        for (i, c) in s.columns.iter().enumerate() {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {} |",
                i + 1,
                if c.is_pk { "PK" } else { "" },
                esc_md(&c.name),
                esc_md(&c.data_type),
                esc_md(&c.length),
                if c.nullable { "Y" } else { "N" },
                esc_md(&c.comments)
            );
        }

        if !s.constraints.is_empty() {
            out.push_str("\n### 制約一覧\n\n| 制約名 | 種別 | カラム | 詳細 | 状態 |\n| --- | --- | --- | --- | --- |\n");
            for con in &s.constraints {
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} |",
                    esc_md(&con.name),
                    esc_md(&con.constraint_type),
                    esc_md(&con.columns),
                    esc_md(&con.detail),
                    esc_md(&con.status)
                );
            }
        }

        if !s.indexes.is_empty() {
            out.push_str("\n### インデックス一覧\n\n| インデックス名 | 一意性 | 種別 | カラム | 状態 |\n| --- | --- | --- | --- | --- |\n");
            for idx in &s.indexes {
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} |",
                    esc_md(&idx.name),
                    esc_md(&idx.uniqueness),
                    esc_md(&idx.index_type),
                    esc_md(&idx.columns),
                    esc_md(&idx.status)
                );
            }
        }
        out.push('\n');
    }
    out
}

/// テーブル仕様書一式をフラットな CSV 形式（全テーブルのカラム一覧）へ出力する。
///
/// 改行コードには Excel 等で標準的な `\r\n` (CRLF) を使用し、
/// カンマ・ダブルクォート・改行を含むフィールドは RFC 4180 形式でクォートします。
///
/// # 引数
/// - `specs`: 出力対象の [`TableSpec`] スライス
///
/// # 戻り値
/// ヘッダ行を含む CSV 文字列。
///
/// # 使用例
///
/// ```
/// use ququ_core::{ColumnDetail, TableSpec, export_table_specs_csv};
///
/// let csv = export_table_specs_csv(&[TableSpec {
///     owner: "MAIN".into(),
///     name: "ITEMS".into(),
///     comments: "".into(),
///     columns: vec![ColumnDetail {
///         name: "CODE".into(),
///         data_type: "TEXT".into(),
///         length: "".into(),
///         nullable: true,
///         is_pk: false,
///         comments: "品目,コード".into(),
///     }],
///     indexes: vec![],
///     constraints: vec![],
/// }]);
/// assert!(csv.contains("\"品目,コード\""));
/// ```
pub fn export_table_specs_csv(specs: &[TableSpec]) -> String {
    let mut out = String::from(
        "OWNER,TABLE_NAME,TABLE_COMMENTS,COL_NO,PK,COLUMN_NAME,DATA_TYPE,LENGTH,NULLABLE,COLUMN_COMMENTS\r\n",
    );
    for s in specs {
        for (i, c) in s.columns.iter().enumerate() {
            let row = [
                s.owner.as_str(),
                s.name.as_str(),
                s.comments.as_str(),
                &(i + 1).to_string(),
                if c.is_pk { "PK" } else { "" },
                c.name.as_str(),
                c.data_type.as_str(),
                c.length.as_str(),
                if c.nullable { "Y" } else { "N" },
                c.comments.as_str(),
            ];
            for (idx, field) in row.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                if field.contains([',', '"', '\n', '\r']) {
                    out.push('"');
                    out.push_str(&field.replace('"', "\"\""));
                    out.push('"');
                } else {
                    out.push_str(field);
                }
            }
            out.push_str("\r\n");
        }
    }
    out
}

/// テーブル仕様書一式をスタンドアロン HTML 形式へ出力する。
///
/// CSS をインライン埋め込みし、目次から各テーブルセクションへのアンカーリンク（`#tbl-{i}`）を付与します。
/// すべてのユーザー由来文字列は XML / HTML 特殊文字エスケープされます。
///
/// # 引数
/// - `specs`: 出力対象の [`TableSpec`] スライス
///
/// # 戻り値
/// UTF-8 HTML 文書の文字列。
///
/// # 使用例
///
/// ```
/// use ququ_core::{TableSpec, export_table_specs_html};
///
/// let html = export_table_specs_html(&[TableSpec {
///     owner: "PUBLIC".into(),
///     name: "A&B".into(),
///     comments: "<script>".into(),
///     columns: vec![],
///     indexes: vec![],
///     constraints: vec![],
/// }]);
/// assert!(html.contains("A&amp;B"));
/// assert!(html.contains("&lt;script&gt;"));
/// ```
pub fn export_table_specs_html(specs: &[TableSpec]) -> String {
    let mut out = String::from(
        "<!DOCTYPE html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"UTF-8\">\n<title>QuQuSQL テーブル定義書</title>\n<style>\nbody{font-family:'BIZ UDGothic','Meiryo',sans-serif;margin:24px;color:#222;line-height:1.5}\nh1{border-bottom:2px solid #2f81f7;padding-bottom:6px}\nh2{margin-top:32px;color:#1f4e8c;border-left:4px solid #2f81f7;padding-left:8px}\ntable{border-collapse:collapse;width:100%;margin:10px 0 20px;font-size:13px}\nth,td{border:1px solid #ccc;padding:6px 8px;text-align:left}\nth{background:#f0f4f8}\ntr:nth-child(even){background:#fafbfc}\n.pk{color:#c92a2a;font-weight:bold}\n</style>\n</head>\n<body>\n<h1>テーブル定義書</h1>\n",
    );

    out.push_str("<h2>目次</h2>\n<table><thead><tr><th>No</th><th>スキーマ</th><th>テーブル名</th><th>コメント</th><th>列数</th></tr></thead><tbody>\n");
    for (i, s) in specs.iter().enumerate() {
        let _ = writeln!(
            out,
            "<tr><td>{}</td><td>{}</td><td><a href=\"#tbl-{i}\">{}</a></td><td>{}</td><td>{}</td></tr>",
            i + 1,
            esc_xml(&s.owner),
            esc_xml(&s.name),
            esc_xml(&s.comments),
            s.columns.len()
        );
    }
    out.push_str("</tbody></table>\n");

    for (i, s) in specs.iter().enumerate() {
        let _ = writeln!(
            out,
            "<h2 id=\"tbl-{i}\">{}.{}</h2>",
            esc_xml(&s.owner),
            esc_xml(&s.name)
        );
        if !s.comments.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", esc_xml(&s.comments));
        }
        out.push_str("<table><thead><tr><th>No</th><th>PK</th><th>カラム名</th><th>データ型</th><th>長さ</th><th>NULL</th><th>コメント</th></tr></thead><tbody>\n");
        for (ci, c) in s.columns.iter().enumerate() {
            let pk_cell = if c.is_pk {
                "<span class=\"pk\">PK</span>"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "<tr><td>{}</td><td>{pk_cell}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                ci + 1,
                esc_xml(&c.name),
                esc_xml(&c.data_type),
                esc_xml(&c.length),
                if c.nullable { "Y" } else { "N" },
                esc_xml(&c.comments)
            );
        }
        out.push_str("</tbody></table>\n");

        if !s.constraints.is_empty() {
            out.push_str("<h3>制約</h3><table><thead><tr><th>制約名</th><th>種別</th><th>カラム</th><th>詳細</th><th>状態</th></tr></thead><tbody>\n");
            for con in &s.constraints {
                let _ = writeln!(
                    out,
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    esc_xml(&con.name),
                    esc_xml(&con.constraint_type),
                    esc_xml(&con.columns),
                    esc_xml(&con.detail),
                    esc_xml(&con.status)
                );
            }
            out.push_str("</tbody></table>\n");
        }
        if !s.indexes.is_empty() {
            out.push_str("<h3>インデックス</h3><table><thead><tr><th>インデックス名</th><th>一意性</th><th>種別</th><th>カラム</th><th>状態</th></tr></thead><tbody>\n");
            for idx in &s.indexes {
                let _ = writeln!(
                    out,
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    esc_xml(&idx.name),
                    esc_xml(&idx.uniqueness),
                    esc_xml(&idx.index_type),
                    esc_xml(&idx.columns),
                    esc_xml(&idx.status)
                );
            }
            out.push_str("</tbody></table>\n");
        }
    }

    out.push_str("</body>\n</html>\n");
    out
}

/// テーブル仕様書一式を Pure Rust で Excel ワークブック（`.xlsx`）バイト列へ直接生成する。
///
/// 外部クレートに依存せず、標準 OOXML（`inlineStr` セル表現）と無圧縮 ZIP（STORED, method=0）形式で
/// 先頭に「目次」シート、続いて各テーブルの詳細シートを出力します。
///
/// # 引数
/// - `specs`: 出力対象の [`TableSpec`] スライス
///
/// # 戻り値
/// そのまま `.xlsx` ファイルとして保存・Excel で開ける ZIP バイト列。
///
/// # 仕様
/// - Excel のシート名制約に従い、禁止文字（`\ / ? * [ ] :`）は `_` に置換し、最大 31 文字へ切り詰めます。
/// - 切り詰めや同名テーブルによりシート名が重複する場合は `_2`, `_3` ... の連番サフィックスを付与して一意化します。
///
/// # 使用例
///
/// ```
/// use ququ_core::{TableSpec, export_table_specs_xlsx};
///
/// let xlsx = export_table_specs_xlsx(&[TableSpec {
///     owner: "SCOTT".into(),
///     name: "EMP".into(),
///     comments: "社員".into(),
///     columns: vec![],
///     indexes: vec![],
///     constraints: vec![],
/// }]);
/// assert!(xlsx.starts_with(b"PK\x03\x04"));
/// ```
pub fn export_table_specs_xlsx(specs: &[TableSpec]) -> Vec<u8> {
    let mut sheet_names: Vec<String> = Vec::with_capacity(specs.len() + 1);
    let mut sheet_xmls: Vec<String> = Vec::with_capacity(specs.len() + 1);

    // 1. 目次シート
    sheet_names.push("目次".to_string());
    let mut toc_rows: Vec<Vec<String>> = vec![vec![
        "No".into(),
        "スキーマ".into(),
        "テーブル名".into(),
        "コメント".into(),
        "列数".into(),
    ]];
    for (i, s) in specs.iter().enumerate() {
        toc_rows.push(vec![
            (i + 1).to_string(),
            s.owner.clone(),
            s.name.clone(),
            s.comments.clone(),
            s.columns.len().to_string(),
        ]);
    }
    sheet_xmls.push(build_worksheet_xml(&toc_rows));

    // 2. 各テーブルシート（Excel のシート名一意制約と 31 文字上限を両立させる）
    let mut used_names = std::collections::HashSet::new();
    used_names.insert("目次".to_ascii_lowercase());
    for (idx, s) in specs.iter().enumerate() {
        let base = sanitize_sheet_name(&s.name, idx + 1);
        let mut unique = base.clone();
        let mut suffix = 2usize;
        // Excel はシート名重複を大文字・小文字無視で判定するため小文字化して管理する
        while !used_names.insert(unique.to_ascii_lowercase()) {
            let tag = format!("_{suffix}");
            let max_chars = 31usize.saturating_sub(tag.chars().count());
            let head: String = base.chars().take(max_chars).collect();
            unique = format!("{head}{tag}");
            suffix += 1;
        }
        sheet_names.push(unique);

        let mut rows: Vec<Vec<String>> = vec![
            vec![
                "スキーマ".into(),
                s.owner.clone(),
                "テーブル名".into(),
                s.name.clone(),
            ],
            vec!["コメント".into(), s.comments.clone()],
            Vec::new(),
            vec![
                "No".into(),
                "PK".into(),
                "カラム名".into(),
                "データ型".into(),
                "長さ".into(),
                "NULL".into(),
                "コメント".into(),
            ],
        ];
        for (ci, c) in s.columns.iter().enumerate() {
            rows.push(vec![
                (ci + 1).to_string(),
                if c.is_pk { "PK".into() } else { String::new() },
                c.name.clone(),
                c.data_type.clone(),
                c.length.clone(),
                if c.nullable { "Y".into() } else { "N".into() },
                c.comments.clone(),
            ]);
        }
        if !s.constraints.is_empty() {
            rows.push(Vec::new());
            rows.push(vec!["[制約一覧]".into()]);
            rows.push(vec![
                "制約名".into(),
                "種別".into(),
                "カラム".into(),
                "詳細".into(),
                "状態".into(),
            ]);
            for con in &s.constraints {
                rows.push(vec![
                    con.name.clone(),
                    con.constraint_type.clone(),
                    con.columns.clone(),
                    con.detail.clone(),
                    con.status.clone(),
                ]);
            }
        }
        if !s.indexes.is_empty() {
            rows.push(Vec::new());
            rows.push(vec!["[インデックス一覧]".into()]);
            rows.push(vec![
                "インデックス名".into(),
                "一意性".into(),
                "種別".into(),
                "カラム".into(),
                "状態".into(),
            ]);
            for ix in &s.indexes {
                rows.push(vec![
                    ix.name.clone(),
                    ix.uniqueness.clone(),
                    ix.index_type.clone(),
                    ix.columns.clone(),
                    ix.status.clone(),
                ]);
            }
        }
        sheet_xmls.push(build_worksheet_xml(&rows));
    }

    let mut files: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".to_string(),
            build_content_types_xml(sheet_xmls.len()).into_bytes(),
        ),
        (
            "_rels/.rels".to_string(),
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#
                .as_bytes()
                .to_vec(),
        ),
        (
            "xl/workbook.xml".to_string(),
            build_workbook_xml(&sheet_names).into_bytes(),
        ),
        (
            "xl/_rels/workbook.xml.rels".to_string(),
            build_workbook_rels_xml(sheet_xmls.len()).into_bytes(),
        ),
        (
            "xl/styles.xml".to_string(),
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="2">
    <font><sz val="10"/><name val="Meiryo"/></font>
    <font><b/><sz val="10"/><name val="Meiryo"/></font>
  </fonts>
  <fills count="3">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFE8F0FE"/></patternFill></fill>
  </fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="2">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1"/>
  </cellXfs>
</styleSheet>"#
                .as_bytes()
                .to_vec(),
        ),
    ];

    for (i, xml) in sheet_xmls.into_iter().enumerate() {
        files.push((
            format!("xl/worksheets/sheet{}.xml", i + 1),
            xml.into_bytes(),
        ));
    }

    build_stored_zip(&files)
}

/// Excel シート名の禁止文字を `_` へ置換し、先頭・末尾の `'` を除去して 31 文字以内に切り詰める（空なら `Sheet{N}`）。
fn sanitize_sheet_name(name: &str, fallback_num: usize) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '\\' | '/' | '?' | '*' | '[' | ']' | ':' => '_',
            other => other,
        })
        .collect();
    let trimmed: String = cleaned.trim().trim_matches('\'').chars().take(31).collect();
    if trimmed.is_empty() {
        format!("Sheet{fallback_num}")
    } else {
        trimmed
    }
}

/// OOXML の `[Content_Types].xml` を生成する。
fn build_content_types_xml(sheet_count: usize) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
"#,
    );
    for i in 1..=sheet_count {
        let _ = writeln!(
            out,
            "  <Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        );
    }
    out.push_str("</Types>");
    out
}

/// `xl/workbook.xml`（ワークシート定義一覧）を生成する。
fn build_workbook_xml(sheet_names: &[String]) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
"#,
    );
    for (i, name) in sheet_names.iter().enumerate() {
        let id = i + 1;
        let _ = writeln!(
            out,
            "    <sheet name=\"{}\" sheetId=\"{id}\" r:id=\"rId{id}\"/>",
            esc_xml(name)
        );
    }
    out.push_str("  </sheets>\n</workbook>");
    out
}

/// `xl/_rels/workbook.xml.rels`（各シートおよびスタイルへのリレーション定義）を生成する。
fn build_workbook_rels_xml(sheet_count: usize) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
"#,
    );
    for i in 1..=sheet_count {
        let _ = writeln!(
            out,
            "  <Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"
        );
    }
    let style_id = sheet_count + 1;
    let _ = writeln!(
        out,
        "  <Relationship Id=\"rId{style_id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>"
    );
    out.push_str("</Relationships>");
    out
}

/// 行・列の文字列テーブルから `xl/worksheets/sheet{N}.xml` を生成する。
///
/// 共有文字列テーブル（sharedStrings）を省略し、各セルを自己完結型の `t="inlineStr"` として書き出す。
fn build_worksheet_xml(rows: &[Vec<String>]) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
"#,
    );
    for (r_idx, row) in rows.iter().enumerate() {
        let r_num = r_idx + 1;
        let is_header = r_idx == 0
            || row
                .first()
                .is_some_and(|s| s == "No" || s == "制約名" || s == "インデックス名");
        let style_attr = if is_header { " s=\"1\"" } else { "" };
        let _ = write!(out, "    <row r=\"{r_num}\">");
        for (c_idx, val) in row.iter().enumerate() {
            let col_ref = excel_col_name(c_idx);
            let _ = write!(
                out,
                "<c r=\"{col_ref}{r_num}\" t=\"inlineStr\"{style_attr}><is><t>{}</t></is></c>",
                esc_xml(val)
            );
        }
        out.push_str("</row>\n");
    }
    out.push_str("  </sheetData>\n</worksheet>");
    out
}

/// 0 始まりの列インデックスを Excel 列記号（`A`, `B`, ..., `Z`, `AA`, ...）へ変換する。
fn excel_col_name(mut col_idx: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (col_idx % 26) as u8) as char);
        if col_idx < 26 {
            break;
        }
        // Excel 列名は 1 始まり 26 進のため、繰り上がり時に 1 引く（26 -> AA）
        col_idx = col_idx / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

/// Markdown テーブルセル向けにパイプと改行をエスケープする。
fn esc_md(s: &str) -> String {
    s.replace('|', "\\|")
        .replace("\r\n", "<br>")
        .replace(['\n', '\r'], "<br>")
}

/// XML / HTML 属性値および要素テキスト向けに禁止制御文字を除去し、5 種の特殊文字を実体参照化する。
fn esc_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            ch if ch < '\x20' && !matches!(ch, '\t' | '\n' | '\r') => {}
            ch => out.push(ch),
        }
    }
    out
}

/// 標準 IEEE 802.3 CRC32 を計算する。
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// 無圧縮（STORED, method=0）の標準 ZIP アーカイブを Pure Rust で生成する。
fn build_stored_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for (name, data) in entries {
        let offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).unwrap_or(u16::MAX);
        let name_bytes = &name_bytes[..name_len as usize];
        let crc = crc32(data);
        let size = data.len() as u32;

        // Local file header
        out.extend_from_slice(&0x0403_4B50_u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        out.extend_from_slice(&0u16.to_le_bytes()); // compression: STORED
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory file header
        central.extend_from_slice(&0x0201_4B50_u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        central.extend_from_slice(&0u16.to_le_bytes()); // STORED
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk start
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    let entry_count = u16::try_from(entries.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&central);

    // End of central directory record
    out.extend_from_slice(&0x0605_4B50_u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用の最小 ZIP エントリパーサ（STORED 形式のみ検証）
    fn extract_stored_zip_entries(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut entries = Vec::new();
        let mut pos = 0usize;
        while pos + 30 <= zip.len() && &zip[pos..pos + 4] == b"PK\x03\x04" {
            let crc_stored = u32::from_le_bytes(zip[pos + 14..pos + 18].try_into().unwrap());
            let size = u32::from_le_bytes(zip[pos + 18..pos + 22].try_into().unwrap()) as usize;
            let name_len = u16::from_le_bytes(zip[pos + 26..pos + 28].try_into().unwrap()) as usize;
            let extra_len =
                u16::from_le_bytes(zip[pos + 28..pos + 30].try_into().unwrap()) as usize;
            let name_start = pos + 30;
            let data_start = name_start + name_len + extra_len;
            let data_end = data_start + size;
            let name = String::from_utf8(zip[name_start..name_start + name_len].to_vec()).unwrap();
            let data = zip[data_start..data_end].to_vec();
            assert_eq!(crc32(&data), crc_stored, "CRC mismatch for {name}");
            entries.push((name, data));
            pos = data_end;
        }
        entries
    }

    #[test]
    fn exports_table_specs_to_markdown_csv_html_and_valid_xlsx_zip() {
        let specs = vec![TableSpec {
            owner: "SCOTT".into(),
            name: "EMP".into(),
            comments: "社員マスタ".into(),
            columns: vec![ColumnDetail {
                name: "EMPNO".into(),
                data_type: "NUMBER".into(),
                length: "4".into(),
                nullable: false,
                is_pk: true,
                comments: "社員番号".into(),
            }],
            indexes: vec![],
            constraints: vec![],
        }];

        let md = export_table_specs_markdown(&specs);
        assert!(md.contains("## SCOTT.EMP"));
        assert!(md.contains("| 1 | PK | EMPNO | NUMBER | 4 | N | 社員番号 |"));

        let csv = export_table_specs_csv(&specs);
        assert!(csv.contains("SCOTT,EMP,社員マスタ,1,PK,EMPNO,NUMBER,4,N,社員番号"));

        let html = export_table_specs_html(&specs);
        assert!(html.contains("<title>QuQuSQL テーブル定義書</title>"));
        assert!(html.contains("SCOTT.EMP"));

        let xlsx = export_table_specs_xlsx(&specs);
        // ZIP マジックバイト PK\x03\x04 および EOCD を検証
        assert!(xlsx.starts_with(b"PK\x03\x04"));
        assert!(xlsx.windows(4).any(|w| w == b"PK\x05\x06"));
        let entries = extract_stored_zip_entries(&xlsx);
        assert!(entries.iter().any(|(n, _)| n == "xl/workbook.xml"));
        assert!(entries.iter().any(|(n, _)| n == "xl/worksheets/sheet2.xml"));
    }

    #[test]
    fn handles_empty_specs_and_escapes_xml_markdown_csv_special_chars() {
        // 空スライスでも有効な成果物を返す
        assert!(export_table_specs_markdown(&[]).contains("# テーブル定義書"));
        assert_eq!(
            export_table_specs_csv(&[]),
            "OWNER,TABLE_NAME,TABLE_COMMENTS,COL_NO,PK,COLUMN_NAME,DATA_TYPE,LENGTH,NULLABLE,COLUMN_COMMENTS\r\n"
        );
        assert!(export_table_specs_html(&[]).contains("</body>"));
        let empty_xlsx = export_table_specs_xlsx(&[]);
        assert_eq!(extract_stored_zip_entries(&empty_xlsx).len(), 6);

        let specs = vec![TableSpec {
            owner: "O&N".into(),
            name: "T<1>".into(),
            comments: "A|B\n\"quote\" & 'apos'".into(),
            columns: vec![ColumnDetail {
                name: "C\"1".into(),
                data_type: "VARCHAR2".into(),
                length: "10,2".into(),
                nullable: true,
                is_pk: false,
                comments: "<tag>".into(),
            }],
            indexes: vec![IndexDetail {
                name: "IX_1".into(),
                uniqueness: "UNIQUE".into(),
                index_type: "NORMAL".into(),
                columns: "C\"1".into(),
                status: "VALID".into(),
            }],
            constraints: vec![ConstraintDetail {
                name: "CK_1".into(),
                constraint_type: "CHECK".into(),
                columns: "C\"1".into(),
                detail: "C\"1 <> ''".into(),
                status: "ENABLED".into(),
            }],
        }];

        let md = export_table_specs_markdown(&specs);
        assert!(md.contains("A\\|B<br>\"quote\" & 'apos'"));
        assert!(md.contains("### 制約一覧"));
        assert!(md.contains("### インデックス一覧"));

        let csv = export_table_specs_csv(&specs);
        assert!(csv.contains("\"A|B\n\"\"quote\"\" & 'apos'\""));
        assert!(csv.contains("\"C\"\"1\""));
        assert!(csv.contains("\"10,2\""));

        let html = export_table_specs_html(&specs);
        assert!(html.contains("O&amp;N.T&lt;1&gt;"));
        assert!(html.contains("C&quot;1 &lt;&gt; &apos;&apos;"));

        let xlsx = export_table_specs_xlsx(&specs);
        let entries = extract_stored_zip_entries(&xlsx);
        let sheet2 = entries
            .iter()
            .find(|(n, _)| n == "xl/worksheets/sheet2.xml")
            .map(|(_, d)| String::from_utf8(d.clone()).unwrap())
            .unwrap();
        assert!(sheet2.contains("C&quot;1 &lt;&gt; &apos;&apos;"));
        assert!(sheet2.contains("[制約一覧]"));
        assert!(sheet2.contains("[インデックス一覧]"));
    }

    #[test]
    fn sanitizes_and_deduplicates_xlsx_sheet_names_and_col_letters() {
        assert_eq!(excel_col_name(0), "A");
        assert_eq!(excel_col_name(25), "Z");
        assert_eq!(excel_col_name(26), "AA");
        assert_eq!(excel_col_name(27), "AB");

        assert_eq!(
            sanitize_sheet_name("A/B\\C?D*E[F]G:H", 1),
            "A_B_C_D_E_F_G_H"
        );
        assert_eq!(sanitize_sheet_name("   ", 3), "Sheet3");

        let long_name = "VERY_LONG_TABLE_NAME_EXCEEDING_31_CHARS";
        let specs = vec![
            TableSpec {
                owner: "S1".into(),
                name: long_name.into(),
                comments: "".into(),
                columns: vec![],
                indexes: vec![],
                constraints: vec![],
            },
            TableSpec {
                owner: "S2".into(),
                name: long_name.into(),
                comments: "".into(),
                columns: vec![],
                indexes: vec![],
                constraints: vec![],
            },
            TableSpec {
                owner: "S3".into(),
                name: "目次".into(),
                comments: "".into(),
                columns: vec![],
                indexes: vec![],
                constraints: vec![],
            },
        ];

        let xlsx = export_table_specs_xlsx(&specs);
        let entries = extract_stored_zip_entries(&xlsx);
        let workbook_xml = entries
            .iter()
            .find(|(n, _)| n == "xl/workbook.xml")
            .map(|(_, d)| String::from_utf8(d.clone()).unwrap())
            .unwrap();
        assert!(workbook_xml.contains("name=\"目次\""));
        assert!(workbook_xml.contains("name=\"目次_2\""));
        assert!(workbook_xml.contains("_2\" sheetId=\"3\""));

        // 大文字・小文字違いの重複シート名と XML 禁止制御文字のサニタイズ確認
        let edge_specs = vec![
            TableSpec {
                owner: "S".into(),
                name: "'users'".into(),
                comments: "a\x00\x0b\x1fb".into(),
                columns: vec![],
                indexes: vec![],
                constraints: vec![],
            },
            TableSpec {
                owner: "S".into(),
                name: "USERS".into(),
                comments: "".into(),
                columns: vec![],
                indexes: vec![],
                constraints: vec![],
            },
        ];
        let edge_xlsx = export_table_specs_xlsx(&edge_specs);
        let edge_entries = extract_stored_zip_entries(&edge_xlsx);
        let edge_wb = edge_entries
            .iter()
            .find(|(n, _)| n == "xl/workbook.xml")
            .map(|(_, d)| String::from_utf8(d.clone()).unwrap())
            .unwrap();
        assert!(edge_wb.contains("name=\"users\""));
        assert!(edge_wb.contains("name=\"USERS_2\""));
        let sheet2 = edge_entries
            .iter()
            .find(|(n, _)| n == "xl/worksheets/sheet2.xml")
            .map(|(_, d)| String::from_utf8(d.clone()).unwrap())
            .unwrap();
        assert!(sheet2.contains("ab"));
        assert!(!sheet2.contains('\x00'));
    }
}
