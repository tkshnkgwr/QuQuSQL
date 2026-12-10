//! グリッドデータのクリップボードコピーおよび各種ファイルエクスポート機能。
//!
//! 読み取り専用結果セットと編集グリッドの双方について、
//! CSV / TSV / JSON / Markdown / INSERT 文の生成、範囲選択コピー（`IN (...)` 句含む）、
//! ならびに文字コード・囲み文字指定の詳細エクスポートダイアログを提供する。

use super::CellRect;
use crate::state::{GridEditorState, UiState};
use ququ_core::{
    CellValue, ColumnMeta, DisplayRowKind, ExportEncoding, ExportOptions, ResultSet, SqlDialect,
    encode_export_bytes, export_csv, export_csv_with_header, export_delimited_with_options,
    export_insert_sql, export_json, export_markdown, export_tsv,
};
use std::fs;

/// 選択範囲コピー時のフォーマット指定。
#[derive(Debug, Clone, Copy)]
pub(super) struct CopyFormat {
    /// `true` なら CSV、`false` なら TSV
    pub is_csv: bool,
    /// 1 行目にカラム名ヘッダを含めるか
    pub with_header: bool,
}

/// コンテキストメニューに表示する範囲コピー選択肢一覧。
pub(super) const COPY_RANGE_OPTIONS: [(&str, CopyFormat); 4] = [
    (
        "選択範囲を TSV コピー",
        CopyFormat {
            is_csv: false,
            with_header: false,
        },
    ),
    (
        "選択範囲を TSV コピー (カラム名付き)",
        CopyFormat {
            is_csv: false,
            with_header: true,
        },
    ),
    (
        "選択範囲を CSV コピー",
        CopyFormat {
            is_csv: true,
            with_header: false,
        },
    ),
    (
        "選択範囲を CSV コピー (カラム名付き)",
        CopyFormat {
            is_csv: true,
            with_header: true,
        },
    ),
];

/// アクティブプロファイルから SQL 方言を推定する。
pub(super) fn active_dialect(state: &UiState) -> SqlDialect {
    state
        .active_profile
        .as_ref()
        .map(|p| p.db_type.to_dialect())
        .unwrap_or(SqlDialect::Sqlite)
}

/// 選択中のテーブル編集行をプレビュー・エクスポート向けに実体化する（削除マーク行は除外）。
pub(super) fn collect_active_rows(ge: &GridEditorState) -> Vec<Vec<CellValue>> {
    let col_count = ge.table.columns.len();
    ge.patch
        .display_rows()
        .into_iter()
        .filter_map(|k| match k {
            DisplayRowKind::Existing {
                logical_row,
                marked_deleted,
            } => (!marked_deleted).then_some(logical_row),
            DisplayRowKind::Inserted { logical_row } => Some(logical_row),
        })
        .map(|lr| {
            (0..col_count)
                .map(|c| ge.patch.cell_value(&ge.table, lr, c).clone())
                .collect()
        })
        .collect()
}

pub(super) fn export_grid_csv(columns: &[ColumnMeta], rows: &[Vec<CellValue>]) -> String {
    export_csv(columns, rows.iter().map(|r| r.iter().collect::<Vec<_>>()))
}

pub(super) fn export_grid_tsv(
    columns: &[ColumnMeta],
    rows: &[Vec<CellValue>],
    with_header: bool,
) -> String {
    export_tsv(
        columns,
        rows.iter().map(|r| r.iter().collect::<Vec<_>>()),
        with_header,
    )
}

pub(super) fn export_grid_insert_sql(
    table_name: &str,
    columns: &[ColumnMeta],
    rows: &[Vec<CellValue>],
    dialect: SqlDialect,
) -> String {
    export_insert_sql(
        table_name,
        columns,
        rows.iter().map(|r| r.iter().collect::<Vec<_>>()),
        dialect,
    )
}

pub(super) fn export_grid_json(columns: &[ColumnMeta], rows: &[Vec<CellValue>]) -> String {
    export_json(columns, rows.iter().map(|r| r.iter().collect::<Vec<_>>()))
}

pub(super) fn export_grid_markdown(columns: &[ColumnMeta], rows: &[Vec<CellValue>]) -> String {
    export_markdown(columns, rows.iter().map(|r| r.iter().collect::<Vec<_>>()))
}

fn collect_result_row_refs(rs: &ResultSet) -> Vec<Vec<&CellValue>> {
    let cols = rs.col_count();
    (0..rs.row_count)
        .map(|r| {
            (0..cols)
                .map(|c| rs.get(r, c).unwrap_or(&CellValue::Null))
                .collect()
        })
        .collect()
}

pub(super) fn export_result_csv(rs: &ResultSet) -> String {
    export_csv(&rs.columns, collect_result_row_refs(rs))
}

pub(super) fn export_result_insert_sql(
    rs: &ResultSet,
    table_name: &str,
    dialect: SqlDialect,
) -> String {
    export_insert_sql(
        table_name,
        &rs.columns,
        collect_result_row_refs(rs),
        dialect,
    )
}

/// 結果セットを Excel 互換の TSV（タブ区切り＋必要時ダブルクォートエスケープ）文字列へ変換する。
pub(super) fn result_set_to_tsv(rs: &ResultSet, with_header: bool) -> String {
    export_tsv(&rs.columns, collect_result_row_refs(rs), with_header)
}

pub(super) fn export_result_json(rs: &ResultSet) -> String {
    export_json(&rs.columns, collect_result_row_refs(rs))
}

pub(super) fn export_result_markdown(rs: &ResultSet) -> String {
    export_markdown(&rs.columns, collect_result_row_refs(rs))
}

/// 選択範囲の行・列スライスを指定フォーマット（TSV / CSV、カラム名有無）で文字列化する。
fn format_range_text(
    all_columns: &[ColumnMeta],
    sub_rows: Vec<Vec<&CellValue>>,
    c0: usize,
    c1: usize,
    format: CopyFormat,
) -> String {
    let cols_slice: Vec<ColumnMeta> = if format.with_header {
        (c0..=c1)
            .filter_map(|c| all_columns.get(c).cloned())
            .collect()
    } else {
        Vec::new()
    };
    if format.is_csv {
        export_csv_with_header(&cols_slice, sub_rows, format.with_header)
    } else {
        export_tsv(&cols_slice, sub_rows, format.with_header)
    }
}

/// 編集グリッドの指定矩形範囲を Excel 互換 TSV / CSV 文字列としてコピー用に出力する。
pub(super) fn copy_editor_range(
    ge: &GridEditorState,
    display_rows: &[DisplayRowKind],
    rect: CellRect,
    format: CopyFormat,
) -> String {
    let mut sub_rows = Vec::new();
    for disp_r in rect.r0..=rect.r1 {
        let Some(kind) = display_rows.get(disp_r) else {
            continue;
        };
        let lr = match *kind {
            DisplayRowKind::Existing { logical_row, .. }
            | DisplayRowKind::Inserted { logical_row } => logical_row,
        };
        let row_vec: Vec<&CellValue> = (rect.c0..=rect.c1)
            .filter(|&c| c < ge.table.columns.len())
            .map(|c| ge.patch.cell_value(&ge.table, lr, c))
            .collect();
        sub_rows.push(row_vec);
    }
    format_range_text(&ge.table.columns, sub_rows, rect.c0, rect.c1, format)
}

/// 読み取り専用グリッドの指定矩形範囲を TSV / CSV 文字列としてコピー用に出力する。
#[cfg(test)]
pub(super) fn copy_readonly_range(rs: &ResultSet, rect: CellRect, format: CopyFormat) -> String {
    let mut sub_rows = Vec::new();
    for r in rect.r0..=rect.r1 {
        if r >= rs.row_count {
            break;
        }
        let row_vec: Vec<&CellValue> = (rect.c0..=rect.c1)
            .filter(|&c| c < rs.col_count())
            .map(|c| rs.get(r, c).unwrap_or(&CellValue::Null))
            .collect();
        sub_rows.push(row_vec);
    }
    format_range_text(&rs.columns, sub_rows, rect.c0, rect.c1, format)
}

/// フィルタ・ソート・非表示列反映後の読み取り専用グリッド選択範囲をコピー用テキストへ変換する。
pub(super) fn copy_readonly_view_range(
    rs: &ResultSet,
    filtered_rows: &[usize],
    visible_cols: &[usize],
    rect: CellRect,
    format: CopyFormat,
) -> String {
    let cols_slice: Vec<ColumnMeta> = if format.with_header {
        (rect.c0..=rect.c1)
            .filter_map(|dc| {
                visible_cols
                    .get(dc)
                    .and_then(|&oc| rs.columns.get(oc))
                    .cloned()
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut sub_rows = Vec::new();
    for dr in rect.r0..=rect.r1 {
        let Some(&orig_r) = filtered_rows.get(dr) else {
            break;
        };
        let row_vec: Vec<&CellValue> = (rect.c0..=rect.c1)
            .filter_map(|dc| visible_cols.get(dc))
            .map(|&oc| rs.get(orig_r, oc).unwrap_or(&CellValue::Null))
            .collect();
        sub_rows.push(row_vec);
    }
    if format.is_csv {
        export_csv_with_header(&cols_slice, sub_rows, format.with_header)
    } else {
        export_tsv(&cols_slice, sub_rows, format.with_header)
    }
}

/// フィルタ・ソート後の読み取り専用グリッド選択範囲セル参照一覧を収集する（`IN (...)` 句用）。
pub(super) fn collect_readonly_view_cells<'a>(
    rs: &'a ResultSet,
    filtered_rows: &[usize],
    visible_cols: &[usize],
    rect: CellRect,
) -> Vec<&'a CellValue> {
    let mut vals = Vec::new();
    for dr in rect.r0..=rect.r1 {
        let Some(&orig_r) = filtered_rows.get(dr) else {
            break;
        };
        for dc in rect.c0..=rect.c1 {
            if let Some(&oc) = visible_cols.get(dc)
                && let Some(v) = rs.get(orig_r, oc)
            {
                vals.push(v);
            }
        }
    }
    vals
}

/// 編集グリッド選択範囲セル参照一覧を収集する（`IN (...)` 句用）。
pub(super) fn collect_editor_rect_cells<'a>(
    ge: &'a GridEditorState,
    display_rows: &[DisplayRowKind],
    rect: CellRect,
) -> Vec<&'a CellValue> {
    let mut vals = Vec::new();
    for dr in rect.r0..=rect.r1 {
        let Some(kind) = display_rows.get(dr) else {
            continue;
        };
        let lr = match *kind {
            DisplayRowKind::Existing { logical_row, .. }
            | DisplayRowKind::Inserted { logical_row } => logical_row,
        };
        for col in rect.c0..=rect.c1 {
            if col < ge.table.columns.len() {
                vals.push(ge.patch.cell_value(&ge.table, lr, col));
            }
        }
    }
    vals
}

/// ファイル保存ダイアログを開いてエクスポート結果を書き込む。
pub(super) fn save_export_dialog(
    default_name: &str,
    filter_name: &str,
    extensions: &[&str],
    content: &str,
) -> Option<String> {
    let path = rfd::FileDialog::new()
        .add_filter(filter_name, extensions)
        .set_file_name(default_name)
        .save_file()?;

    match fs::write(&path, content) {
        Ok(()) => Some(format!(
            "ファイルへエクスポートしました: {}",
            path.display()
        )),
        Err(e) => Some(format!("ファイル保存に失敗しました: {e}")),
    }
}

/// 文字コード・区切り文字・囲み文字を指定して保存する詳細エクスポートダイアログ。
pub(super) fn render_custom_export_dialog<F>(
    ctx: &egui::Context,
    open: &mut bool,
    opts: &mut ExportOptions,
    default_name: &str,
    columns: &[ColumnMeta],
    collect_rows: F,
) -> Option<String>
where
    F: FnOnce() -> Vec<Vec<CellValue>>,
{
    let mut notice = None;
    let mut keep_open = *open;
    let mut do_export = false;

    egui::Window::new("詳細エクスポート設定")
        .open(&mut keep_open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            egui::Grid::new("custom_export_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("区切り文字:");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut opts.delimiter, ',', "カンマ (,)");
                        ui.selectable_value(&mut opts.delimiter, '\t', "タブ (\\t)");
                        ui.selectable_value(&mut opts.delimiter, ';', "セミコロン (;)");
                    });
                    ui.end_row();

                    ui.label("囲み文字:");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut opts.quote_char, Some('"'), "ダブルクォート (\")");
                        ui.selectable_value(
                            &mut opts.quote_char,
                            Some('\''),
                            "シングルクォート (')",
                        );
                        ui.selectable_value(&mut opts.quote_char, None, "なし");
                    });
                    ui.end_row();

                    ui.label("クォート方式:");
                    ui.checkbox(&mut opts.quote_all, "すべての非 NULL 項目を囲む");
                    ui.end_row();

                    ui.label("ヘッダ行:");
                    ui.checkbox(&mut opts.include_header, "1 行目にカラム名を出力する");
                    ui.end_row();

                    ui.label("文字コード:");
                    egui::ComboBox::from_id_salt("custom_export_encoding")
                        .selected_text(opts.encoding.label())
                        .show_ui(ui, |ui| {
                            for enc in [
                                ExportEncoding::Utf8Bom,
                                ExportEncoding::Utf8,
                                ExportEncoding::ShiftJis,
                                ExportEncoding::EucJp,
                                ExportEncoding::Utf16LeBom,
                            ] {
                                ui.selectable_value(&mut opts.encoding, enc, enc.label());
                            }
                        });
                    ui.end_row();

                    ui.label("改行コード:");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut opts.line_ending, "\r\n".to_string(), "CRLF");
                        ui.selectable_value(&mut opts.line_ending, "\n".to_string(), "LF");
                    });
                    ui.end_row();
                });

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("ファイルへ保存...").clicked() {
                    do_export = true;
                }
                if ui.button("キャンセル").clicked() {
                    *open = false;
                }
            });
        });

    if do_export {
        *open = false;
        let ext = if opts.delimiter == '\t' { "tsv" } else { "csv" };
        let fname = default_name
            .rsplit_once('.')
            .map(|(stem, _)| format!("{stem}.{ext}"))
            .unwrap_or_else(|| format!("{default_name}.{ext}"));
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("データファイル", &[ext, "txt"])
            .set_file_name(&fname)
            .save_file()
        {
            let rows = collect_rows();
            let text = export_delimited_with_options(
                columns,
                rows.iter().map(|r| r.iter().collect::<Vec<_>>()),
                opts,
            );
            let bytes = encode_export_bytes(&text, opts.encoding);
            notice = match fs::write(&path, bytes) {
                Ok(()) => Some(format!(
                    "詳細エクスポートを完了しました: {}",
                    path.display()
                )),
                Err(e) => Some(format!("ファイル保存に失敗しました: {e}")),
            };
        }
    } else if !keep_open {
        *open = false;
    }

    notice
}
