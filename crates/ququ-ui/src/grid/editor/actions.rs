//! OSqlGrid 編集操作（キーボードショートカット・インライン編集・NULL設定・TSV貼付・検索・列幅計算）。

use crate::grid::export::{COPY_RANGE_OPTIONS, copy_editor_range};
use crate::grid::readonly::advance_search_match;
use crate::grid::{CellRect, calc_display_units, handle_grid_keyboard_nav};
use crate::state::{GridEditorState, GridViewState};
use egui::{Key, Ui};
use ququ_core::{CellValue, DisplayRowKind, GridEditOp, parse_cell_input, parse_tsv};

/// 編集キーボードショートカット処理の入力コンテキスト。
pub(super) struct EditorKeyCtx<'a> {
    pub(super) display_rows: &'a [DisplayRowKind],
    pub(super) search_matches: &'a [(usize, usize)],
    pub(super) can_write_grid: bool,
}

/// 編集グリッドのキーボードショートカット（移動・コピー・ペースト・Undo/Redo・F2・Del・F3）を処理する。
pub(super) fn handle_editor_keyboard_shortcuts(
    ui: &Ui,
    ge: &mut GridEditorState,
    view: &mut GridViewState,
    ctx: &EditorKeyCtx<'_>,
    copy_text: &mut Option<String>,
    notice: &mut Option<String>,
) {
    let mut paste_payload: Option<String> = None;
    let mut copy_requested = false;
    let mut f2_pressed = false;
    let mut f3_pressed = false;
    let mut shift_for_f3 = false;
    let mut del_pressed = false;
    let mut undo_pressed = false;
    let mut redo_pressed = false;

    ui.input(|i| {
        for ev in &i.events {
            match ev {
                egui::Event::Copy => copy_requested = true,
                egui::Event::Paste(s) => paste_payload = Some(s.clone()),
                _ => {}
            }
        }
        if i.key_pressed(Key::F2) {
            f2_pressed = true;
        }
        if i.key_pressed(Key::F3) {
            f3_pressed = true;
            shift_for_f3 = i.modifiers.shift;
        }
        if i.key_pressed(Key::Delete) {
            del_pressed = true;
        }
        if i.modifiers.command && i.key_pressed(Key::Z) {
            if i.modifiers.shift {
                redo_pressed = true;
            } else {
                undo_pressed = true;
            }
        }
        if i.modifiers.command && i.key_pressed(Key::Y) {
            redo_pressed = true;
        }
    });

    if f3_pressed {
        if view.search_query.is_empty() {
            view.search_open = true;
        } else if let Some((r, c)) = advance_search_match(
            ctx.search_matches,
            &mut view.search_current_idx,
            !shift_for_f3,
        ) {
            ge.selection_anchor = Some((r, c));
            ge.selection_focus = Some((r, c));
        }
    }

    handle_grid_keyboard_nav(
        ui,
        &mut ge.selection_anchor,
        &mut ge.selection_focus,
        ctx.display_rows.len(),
        ge.table.columns.len(),
    );

    if copy_requested && let Some(bounds) = ge.selected_rect() {
        *copy_text = Some(copy_editor_range(
            ge,
            ctx.display_rows,
            CellRect::from_tuple(bounds),
            COPY_RANGE_OPTIONS[0].1,
        ));
    }

    if ctx.can_write_grid {
        if undo_pressed {
            ge.patch.undo(&ge.table);
        } else if redo_pressed {
            ge.patch.redo(&ge.table);
        } else if f2_pressed && let Some((disp_r, col_c)) = ge.selection_focus {
            start_inline_edit(ge, ctx.display_rows, disp_r, col_c);
        } else if del_pressed && let Some(bounds) = ge.selected_rect() {
            apply_null_to_rect(ge, ctx.display_rows, CellRect::from_tuple(bounds));
        } else if let Some(tsv) = paste_payload
            && let Some((start_r, start_c)) = ge.selection_focus
        {
            let applied_cells = paste_tsv_into_grid(ge, ctx.display_rows, start_r, start_c, &tsv);
            if applied_cells > 0 {
                *notice = Some(format!("{applied_cells} セルへ TSV を貼り付けました。"));
            }
        }
    }
}

/// 指定した表示セルのインライン編集を開始する。
pub(super) fn start_inline_edit(
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    disp_row: usize,
    col: usize,
) {
    let Some(kind) = display_rows.get(disp_row) else {
        return;
    };
    let (logical_row, editable) = match *kind {
        DisplayRowKind::Existing {
            logical_row,
            marked_deleted,
        } => (
            logical_row,
            !marked_deleted && ge.table.can_edit_existing_row(logical_row),
        ),
        DisplayRowKind::Inserted { logical_row } => (logical_row, true),
    };
    if !editable || col >= ge.table.columns.len() || !ge.table.is_col_editable(col) {
        return;
    }
    let val = ge.patch.cell_value(&ge.table, logical_row, col);
    ge.edit_buffer = if val.is_null() {
        String::new()
    } else {
        val.copy_str().into_owned()
    };
    ge.editing_cell = Some((logical_row, col));
    ge.edit_just_started = true;
}

/// 指定した表示矩形範囲内の全編集可能セルへ `NULL` を設定する（1 ステップで Undo 可能）。
pub(super) fn apply_null_to_rect(
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    rect: CellRect,
) {
    let mut ops = Vec::new();
    for disp_r in rect.r0..=rect.r1 {
        let Some(kind) = display_rows.get(disp_r) else {
            continue;
        };
        let (logical_row, editable) = match *kind {
            DisplayRowKind::Existing {
                logical_row,
                marked_deleted,
            } => (
                logical_row,
                !marked_deleted && ge.table.can_edit_existing_row(logical_row),
            ),
            DisplayRowKind::Inserted { logical_row } => (logical_row, true),
        };
        if !editable {
            continue;
        }
        for col in rect.c0..=rect.c1 {
            if col >= ge.table.columns.len() || !ge.table.is_col_editable(col) {
                continue;
            }
            let old_val = ge.patch.cell_value(&ge.table, logical_row, col).clone();
            if !old_val.is_null() {
                ops.push(GridEditOp::UpdateCell {
                    row: logical_row,
                    col,
                    old_val,
                    new_val: CellValue::Null,
                });
            }
        }
    }
    ge.patch.apply_batch(&ge.table, ops);
}

/// クリップボードの Excel TSV テキストを開始セル位置から矩形範囲へ貼り付ける。
pub(super) fn paste_tsv_into_grid(
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    start_disp_row: usize,
    start_col: usize,
    tsv_text: &str,
) -> usize {
    let parsed_rows = parse_tsv(tsv_text);
    if parsed_rows.is_empty() {
        return 0;
    }
    let mut ops = Vec::new();
    let mut pasted_count = 0usize;

    for (r_off, cells) in parsed_rows.iter().enumerate() {
        let target_disp = start_disp_row + r_off;
        let target_logical = if target_disp < display_rows.len() {
            match display_rows[target_disp] {
                DisplayRowKind::Existing {
                    logical_row,
                    marked_deleted,
                } => {
                    if marked_deleted || !ge.table.can_edit_existing_row(logical_row) {
                        continue;
                    }
                    logical_row
                }
                DisplayRowKind::Inserted { logical_row } => logical_row,
            }
        } else {
            // 既存表示行を超える行は新規行として追加してからセル値を埋める
            let mut new_vals = vec![CellValue::Null; ge.table.columns.len()];
            for (c_off, raw) in cells.iter().enumerate() {
                let col = start_col + c_off;
                if !ge.table.is_col_editable(col) {
                    continue;
                }
                if let Some(col_meta) = ge.table.columns.get(col) {
                    new_vals[col] = parse_cell_input(raw, col_meta, true);
                    pasted_count += 1;
                }
            }
            let _new_lr = ge.patch.insert_row(&ge.table, Some(new_vals));
            continue;
        };

        for (c_off, raw) in cells.iter().enumerate() {
            let col = start_col + c_off;
            if !ge.table.is_col_editable(col) {
                continue;
            }
            let Some(col_meta) = ge.table.columns.get(col) else {
                continue;
            };
            let new_val = parse_cell_input(raw, col_meta, true);
            let old_val = ge.patch.cell_value(&ge.table, target_logical, col).clone();
            if old_val != new_val {
                ops.push(GridEditOp::UpdateCell {
                    row: target_logical,
                    col,
                    old_val,
                    new_val,
                });
            }
            pasted_count += 1;
        }
    }

    ge.patch.apply_batch(&ge.table, ops);
    pasted_count
}

/// 編集グリッドで検索クエリに一致する `(disp_row, col)` 一覧を昇順で返す。
pub(super) fn find_editor_search_matches(
    ge: &GridEditorState,
    display_rows: &[DisplayRowKind],
    query: &str,
    case_sensitive: bool,
    date_format: &str,
) -> Vec<(usize, usize)> {
    let needle = if case_sensitive {
        query.to_string()
    } else {
        query.to_ascii_lowercase()
    };
    let mut matches = Vec::new();
    let mut buf = String::with_capacity(64);
    for (disp_r, kind) in display_rows.iter().enumerate() {
        let lr = match *kind {
            DisplayRowKind::Existing { logical_row, .. }
            | DisplayRowKind::Inserted { logical_row } => logical_row,
        };
        for col in 0..ge.table.columns.len() {
            let v = ge.patch.cell_value(&ge.table, lr, col);
            v.write_display_into_with_date_format(&mut buf, date_format);
            let hit = if case_sensitive {
                buf.contains(&needle)
            } else {
                buf.to_ascii_lowercase().contains(&needle)
            };
            if hit {
                matches.push((disp_r, col));
            }
        }
    }
    matches
}

pub(super) fn compute_editor_col_width(
    ge: &GridEditorState,
    display_rows: &[DisplayRowKind],
    col_idx: usize,
    date_format: &str,
) -> f32 {
    let header_chars = ge
        .table
        .columns
        .get(col_idx)
        .map(|c| c.name.chars().count())
        .unwrap_or(6);
    let mut max_units = (header_chars as f32) * 8.5 + 26.0;
    let mut buf = String::with_capacity(64);
    for kind in display_rows.iter().take(200) {
        let lr = match *kind {
            DisplayRowKind::Existing { logical_row, .. }
            | DisplayRowKind::Inserted { logical_row } => logical_row,
        };
        let v = ge.patch.cell_value(&ge.table, lr, col_idx);
        v.write_display_into_with_date_format(&mut buf, date_format);
        max_units = max_units.max(calc_display_units(&buf) + 20.0);
    }
    max_units.clamp(65.0, 460.0)
}

pub(super) fn auto_fit_editor_columns(
    ge: &GridEditorState,
    display_rows: &[DisplayRowKind],
    date_format: &str,
) -> Vec<(usize, f32)> {
    (0..ge.table.columns.len())
        .map(|c| {
            (
                c,
                compute_editor_col_width(ge, display_rows, c, date_format),
            )
        })
        .collect()
}
