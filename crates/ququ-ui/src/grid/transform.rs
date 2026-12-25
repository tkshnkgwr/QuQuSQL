//! グリッドセルの文字列変換・空行削除・連番入力ダイアログを提供するモジュール。
//!
//! 不可視文字の可視化、選択矩形範囲に対する大文字/小文字/全角半角/Trim 変換、
//! 連番一括入力（Undo 対応）および空行一括削除を担う。

use super::CellRect;
use crate::state::GridEditorState;
use ququ_core::{CellValue, DisplayRowKind, GridEditOp, parse_cell_input};

/// 選択セル範囲に対する一括変換種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CellTransform {
    /// 大文字へ変換
    ToUpper,
    /// 小文字へ変換
    ToLower,
    /// 全角英数・空白を半角へ変換
    ToHalfWidth,
    /// 半角英数・空白を全角へ変換
    ToFullWidth,
    /// 前後の空白を除去
    Trim,
}

/// コンテキストメニューに表示する文字列一括変換の定義一覧。
pub(super) const CELL_TRANSFORM_OPTIONS: [(&str, CellTransform); 5] = [
    ("大文字に変換 (UPPER)", CellTransform::ToUpper),
    ("小文字に変換 (lower)", CellTransform::ToLower),
    ("全角 → 半角 (英数・空白)", CellTransform::ToHalfWidth),
    ("半角 → 全角 (英数・空白)", CellTransform::ToFullWidth),
    ("前後の空白を除去 (Trim)", CellTransform::Trim),
];

/// 連番一括入力の生成パラメータ。
#[derive(Debug, Clone, Copy)]
pub(super) struct SequenceSpec<'a> {
    /// 開始値
    pub start: i64,
    /// 増分ステップ
    pub step: i64,
    /// 接頭辞（空なら数値型として入力）
    pub prefix: &'a str,
}

/// セル内テキストの不可視文字（半角スペース・全角スペース・タブ・改行）を可視記号へ置換する。
pub(super) fn visualize_invisibles(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            ' ' => out.push('·'),
            '\u{3000}' => out.push('□'),
            '\t' => out.push_str("→ "),
            '\n' => out.push('↵'),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

/// 文字列に一括変換を適用する。
pub(super) fn apply_string_transform(s: &str, tf: CellTransform) -> String {
    match tf {
        CellTransform::ToUpper => s.to_uppercase(),
        CellTransform::ToLower => s.to_lowercase(),
        CellTransform::Trim => s.trim().to_string(),
        CellTransform::ToHalfWidth => s
            .chars()
            .map(|c| match c {
                '\u{3000}' => ' ',
                '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
                other => other,
            })
            .collect(),
        CellTransform::ToFullWidth => s
            .chars()
            .map(|c| match c {
                ' ' => '\u{3000}',
                '!'..='~' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
                other => other,
            })
            .collect(),
    }
}

/// 表示行が編集可能であれば論理行インデックスを返す。
fn editable_logical_row(ge: &GridEditorState, kind: DisplayRowKind) -> Option<usize> {
    match kind {
        DisplayRowKind::Existing {
            logical_row,
            marked_deleted,
        } => {
            (!marked_deleted && ge.table.can_edit_existing_row(logical_row)).then_some(logical_row)
        }
        DisplayRowKind::Inserted { logical_row } => Some(logical_row),
    }
}

/// 全列が NULL または空文字の行を一括削除（既存行は削除マーク・挿入行は除去）し、削除件数を返す。
pub(super) fn delete_empty_rows(ge: &mut GridEditorState) -> usize {
    let display_rows = ge.patch.display_rows();
    let col_count = ge.table.columns.len();
    let mut targets = Vec::new();
    for kind in display_rows {
        let Some(lr) = editable_logical_row(ge, kind) else {
            continue;
        };
        let all_empty = (0..col_count).all(|c| match ge.patch.cell_value(&ge.table, lr, c) {
            CellValue::Null => true,
            CellValue::Text(s) => s.trim().is_empty(),
            _ => false,
        });
        if all_empty {
            targets.push(lr);
        }
    }
    let count = targets.len();
    for lr in targets {
        ge.patch.toggle_delete_row(&ge.table, lr);
    }
    count
}

/// 選択矩形範囲内の編集可能セルに一括文字列変換を適用する（1 ステップで Undo 可能）。
pub(super) fn apply_transform_to_rect(
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    rect: CellRect,
    tf: CellTransform,
) -> usize {
    let mut ops = Vec::new();
    for disp_r in rect.r0..=rect.r1 {
        let Some(&kind) = display_rows.get(disp_r) else {
            continue;
        };
        let Some(lr) = editable_logical_row(ge, kind) else {
            continue;
        };
        for col in rect.c0..=rect.c1 {
            if !ge.table.is_col_editable(col) {
                continue;
            }
            let Some(col_meta) = ge.table.columns.get(col) else {
                continue;
            };
            let old_val = ge.patch.cell_value(&ge.table, lr, col).clone();
            if old_val.is_null() {
                continue;
            }
            let raw = old_val.copy_str();
            let transformed = apply_string_transform(&raw, tf);
            let new_val = parse_cell_input(&transformed, col_meta, false);
            if new_val != old_val {
                ops.push(GridEditOp::UpdateCell {
                    row: lr,
                    col,
                    old_val,
                    new_val,
                });
            }
        }
    }
    let changed = ops.len();
    ge.patch.apply_batch(&ge.table, ops);
    changed
}

/// 選択矩形範囲内の編集可能セルに連番を一括入力する（行優先順、1 ステップで Undo 可能）。
pub(super) fn apply_sequence_to_rect(
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    rect: CellRect,
    spec: SequenceSpec<'_>,
) -> usize {
    let mut ops = Vec::new();
    let mut cur = spec.start;
    for disp_r in rect.r0..=rect.r1 {
        let Some(&kind) = display_rows.get(disp_r) else {
            continue;
        };
        let Some(lr) = editable_logical_row(ge, kind) else {
            continue;
        };
        for col in rect.c0..=rect.c1 {
            if !ge.table.is_col_editable(col) {
                continue;
            }
            let Some(col_meta) = ge.table.columns.get(col) else {
                continue;
            };
            let old_val = ge.patch.cell_value(&ge.table, lr, col).clone();
            let text = if spec.prefix.is_empty() {
                cur.to_string()
            } else {
                format!("{}{cur}", spec.prefix)
            };
            let new_val = parse_cell_input(&text, col_meta, false);
            if new_val != old_val {
                ops.push(GridEditOp::UpdateCell {
                    row: lr,
                    col,
                    old_val,
                    new_val,
                });
            }
            cur = cur.saturating_add(spec.step);
        }
    }
    let changed = ops.len();
    ge.patch.apply_batch(&ge.table, ops);
    changed
}

/// 選択範囲への連番入力モーダルを描画する。
pub(super) fn render_sequence_dialog(
    ctx: &egui::Context,
    open: &mut bool,
    start: &mut i64,
    step: &mut i64,
    prefix: &mut String,
) -> Option<(i64, i64, String)> {
    let mut submitted = None;
    let mut keep_open = *open;
    egui::Window::new("選択範囲へ連番を入力")
        .open(&mut keep_open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            egui::Grid::new("grid_seq_form")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("開始値:");
                    ui.add(egui::DragValue::new(start));
                    ui.end_row();

                    ui.label("増分 (ステップ):");
                    ui.add(egui::DragValue::new(step));
                    ui.end_row();

                    ui.label("接頭辞 (任意):");
                    ui.add(
                        egui::TextEdit::singleline(prefix)
                            .desired_width(140.0)
                            .hint_text("例: ITEM_"),
                    );
                    ui.end_row();
                });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("適用").clicked() {
                    submitted = Some((*start, *step, prefix.clone()));
                }
                if ui.button("キャンセル").clicked() {
                    *open = false;
                }
            });
        });
    if submitted.is_some() || !keep_open {
        *open = false;
    }
    submitted
}
