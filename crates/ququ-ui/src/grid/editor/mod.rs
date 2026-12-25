//! テーブル直接編集モード（OSqlGrid）のグリッド描画・インライン編集・差分管理モジュール。
//!
//! セル直接編集（F2 / ダブルクリック）、行挿入/複製/削除、Undo/Redo、
//! Excel 互換 TSV コピー＆ペースト、一括変換／連番入力、確認モーダル生成、
//! および単票編集ビューを提供する。

mod actions;
mod toolbar;
mod transposed;

use actions::{
    EditorKeyCtx, apply_null_to_rect, compute_editor_col_width, find_editor_search_matches,
    handle_editor_keyboard_shortcuts, start_inline_edit,
};
use toolbar::{
    EditorToolbarFlags, EditorToolbarOut, render_editor_toolbar, render_editor_where_bar,
};
use transposed::{EditorTransposedCtx, render_editor_transposed_view};

use super::export::{
    COPY_RANGE_OPTIONS, collect_active_rows, collect_editor_rect_cells, copy_editor_range,
    render_custom_export_dialog,
};
use super::lob_modal::{open_lob_editor_for_cell, render_lob_editor_dialog};
use super::transform::{
    CELL_TRANSFORM_OPTIONS, CellTransform, SequenceSpec, apply_sequence_to_rect,
    apply_transform_to_rect, render_sequence_dialog, visualize_invisibles,
};
use super::{CellRect, SelectionEvent, apply_selection_event, render_grid_search_bar};
use crate::state::{AppAction, ConfirmModal, UiState};
use crate::theme::AppTheme;
use egui::{Align, Color32, Key, RichText, Sense, Stroke, StrokeKind, Ui};
use egui_extras::{Column, TableBuilder};
use ququ_core::{DisplayRowKind, export_in_clause, parse_cell_input};

/// テーブル直接編集モードのツールバー・WHERE/ORDER BY バー・仮想テーブルを描画する。
pub(super) fn render_grid_editor(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(mut ge) = state.grid_editor.take() else {
        return;
    };
    let mut keep_editor = true;
    let mut notice: Option<String> = None;
    let mut pending_confirm: Option<ConfirmModal> = None;

    let display_rows = ge.patch.display_rows();
    let table_has_keys = ge.table.all_rows_editable() || ge.table.result.row_count == 0;
    let can_write_grid = !state.read_only_session && !state.busy && table_has_keys;

    // 1. テーブル編集アクションツールバー
    let toolbar_flags = EditorToolbarFlags {
        can_write_grid,
        table_has_keys,
        is_production: state.is_production(),
        read_only_session: state.read_only_session,
        busy: state.busy,
        null_fg: theme.null_fg,
    };
    let mut out = EditorToolbarOut {
        keep_editor: &mut keep_editor,
        pending_confirm: &mut pending_confirm,
        notice: &mut notice,
    };
    render_editor_toolbar(ui, state, &mut ge, &display_rows, &toolbar_flags, &mut out);

    // 2. WHERE / ORDER BY フィルタバー（履歴保存・復元付き）
    render_editor_where_bar(ui, state, &mut ge, actions, &mut notice);

    ui.separator();

    if ge.table.columns.is_empty() {
        ui.label("表示する列がありません。");
        if keep_editor {
            state.grid_editor = Some(ge);
        }
        if let Some(n) = notice {
            state.status_notice = Some(n);
        }
        return;
    }

    // 3. グリッド内検索バー＆キーボード操作（エディタ外フォーカスのときのみ）
    let mut copy_text: Option<String> = None;
    let display_rows = ge.patch.display_rows();

    // 転置表示（単票ビューモード）が有効な場合は縦 1 列フォームで直接編集する
    if state.grid_view.transposed_mode {
        if let Some((r, _)) = ge.selection_focus
            && state.grid_view.transposed_row >= display_rows.len()
        {
            state.grid_view.transposed_row = r;
        }
        render_editor_transposed_view(
            ui,
            &mut ge,
            &mut state.grid_view,
            EditorTransposedCtx {
                display_rows: &display_rows,
                can_write_grid,
                date_format: &state.config.date_format,
                theme,
            },
            &mut notice,
        );
        if state.grid_view.lob_editor.open
            && let Some(new_val) =
                render_lob_editor_dialog(ui.ctx(), &mut state.grid_view.lob_editor, &mut notice)
        {
            let lr = state.grid_view.lob_editor.logical_row;
            let c = state.grid_view.lob_editor.col;
            if ge.table.is_col_editable(c) {
                ge.patch.set_cell(&ge.table, lr, c, new_val);
            }
        }
        if let Some(modal) = pending_confirm {
            state.confirm_modal = Some(modal);
        }
        if let Some(n) = notice {
            state.status_notice = Some(n);
        }
        if keep_editor {
            state.grid_editor = Some(ge);
        }
        return;
    }

    let ed_search_matches = if !state.grid_view.search_query.is_empty() {
        find_editor_search_matches(
            &ge,
            &display_rows,
            &state.grid_view.search_query,
            state.grid_view.search_case_sensitive,
            &state.config.date_format,
        )
    } else {
        Vec::new()
    };

    if state.grid_view.search_open {
        render_grid_search_bar(
            ui,
            &mut state.grid_view,
            &ed_search_matches,
            &mut ge.selection_anchor,
            &mut ge.selection_focus,
        );
    }

    if !ui.ctx().egui_wants_keyboard_input() && state.confirm_modal.is_none() {
        handle_editor_keyboard_shortcuts(
            ui,
            &mut ge,
            &mut state.grid_view,
            &EditorKeyCtx {
                display_rows: &display_rows,
                search_matches: &ed_search_matches,
                can_write_grid,
            },
            &mut copy_text,
            &mut notice,
        );
    }

    // 貼付や行追加後に表示行リストを最新化
    let display_rows = ge.patch.display_rows();
    let disp_row_count = display_rows.len();
    let col_count = ge.table.columns.len();
    let row_height = 24.0;

    let (primary_pressed, primary_down, shift_held, pointer_pos) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.modifiers.shift,
            i.pointer.interact_pos(),
        )
    });
    if !primary_down {
        ge.is_selecting = false;
    }

    let frozen_cols = state.grid_view.frozen_cols.min(col_count);
    let show_invis = state.grid_view.show_invisible_chars;
    let active_ed_match = if !ed_search_matches.is_empty() {
        Some(ed_search_matches[state.grid_view.search_current_idx % ed_search_matches.len()])
    } else {
        None
    };

    let mut table = TableBuilder::new(ui)
        .id_salt(("grid_edit_table", state.grid_view.layout_version))
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::exact(54.0));

    for col_idx in 0..col_count {
        let init_w = state
            .grid_view
            .col_widths
            .get(&col_idx)
            .copied()
            .unwrap_or(135.0);
        table = table.column(Column::initial(init_w).at_least(55.0).clip(true));
    }

    let sel_rect = ge.selected_rect();
    let mut cell_buf = String::with_capacity(64);
    let date_format = state.config.date_format.clone();
    let mut selection_event: Option<SelectionEvent> = None;
    let mut dbl_clicked_cell: Option<(usize, usize)> = None;
    let mut ctx_set_null: Option<(usize, usize, usize, usize)> = None;
    let mut ctx_open_lob: Option<(usize, usize, bool)> = None;
    let mut ctx_transform: Option<((usize, usize, usize, usize), CellTransform)> = None;
    let mut ctx_open_seq_dialog = false;
    let mut ctx_copy_range: Option<String> = None;
    let mut ctx_paste: Option<(usize, usize)> = None;
    let mut ctx_toggle_del: Option<usize> = None;
    let mut ctx_dup_row: Option<usize> = None;
    let mut autofit_ed_col: Option<usize> = None;
    let mut freeze_ed_cols: Option<usize> = None;
    let mut finish_edit: Option<(usize, usize, String, bool)> = None;

    table
        .header(24.0, |mut header| {
            header.col(|ui| {
                ui.add(egui::Label::new(RichText::new("#").strong()).selectable(false));
                let resp = ui
                    .interact(
                        ui.max_rect(),
                        ui.scope_id().with("ed_header_all"),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    selection_event = Some(SelectionEvent::SelectAll);
                }
            });
            for (col_idx, col) in ge.table.columns.iter().enumerate() {
                header.col(|ui| {
                    let is_frozen = col_idx < frozen_cols;
                    if is_frozen {
                        ui.painter().rect_filled(
                            ui.max_rect(),
                            0.0,
                            Color32::from_rgba_unmultiplied(60, 130, 220, 28),
                        );
                    }
                    let pin = if is_frozen { "📌 " } else { "" };
                    let ro = if !ge.table.is_col_editable(col_idx) {
                        " [RO]"
                    } else {
                        ""
                    };
                    ui.add(
                        egui::Label::new(RichText::new(format!("{pin}{}{ro}", col.name)).strong())
                            .selectable(false),
                    );
                    if frozen_cols > 0 && col_idx + 1 == frozen_cols {
                        let r = ui.max_rect();
                        ui.painter().line_segment(
                            [r.right_top(), r.right_bottom()],
                            Stroke::new(2.0_f32, Color32::from_rgb(56, 132, 244)),
                        );
                    }
                    let mut resp = ui
                        .interact(
                            ui.max_rect(),
                            ui.scope_id().with(("ed_col_hdr", col_idx)),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if !col.data_type.is_empty() {
                        resp = resp.on_hover_text(format!(
                            "{}（ダブルクリックで列幅自動調整）",
                            col.data_type
                        ));
                    }
                    if resp.double_clicked() {
                        autofit_ed_col = Some(col_idx);
                    } else if resp.clicked() {
                        selection_event = Some(SelectionEvent::SelectCol(col_idx));
                    }
                    resp.context_menu(|ui| {
                        if ui.button("この列の幅を自動調整").clicked() {
                            autofit_ed_col = Some(col_idx);
                            ui.close();
                        }
                        if ui.button("この列まで固定 (Freeze)").clicked() {
                            freeze_ed_cols = Some(col_idx + 1);
                            ui.close();
                        }
                        if frozen_cols > 0 && ui.button("列固定を解除").clicked() {
                            freeze_ed_cols = Some(0);
                            ui.close();
                        }
                    });
                });
            }
        })
        .body(|body| {
            body.rows(row_height, display_rows.len(), |mut row| {
                let disp_row_idx = row.index();
                let kind = display_rows[disp_row_idx];
                let (logical_row, is_deleted, is_inserted) = match kind {
                    DisplayRowKind::Existing {
                        logical_row,
                        marked_deleted,
                    } => (logical_row, marked_deleted, false),
                    DisplayRowKind::Inserted { logical_row } => (logical_row, false, true),
                };
                let row_editable = can_write_grid
                    && (is_inserted
                        || (!is_deleted && ge.table.can_edit_existing_row(logical_row)));

                // 行番号＋状態マーカー列
                row.col(|ui| {
                    if is_deleted {
                        ui.painter().rect_filled(
                            ui.max_rect(),
                            0.0,
                            Color32::from_rgba_unmultiplied(220, 60, 60, 55),
                        );
                    } else if is_inserted {
                        ui.painter().rect_filled(
                            ui.max_rect(),
                            0.0,
                            Color32::from_rgba_unmultiplied(46, 170, 90, 55),
                        );
                    }
                    let prefix = if is_deleted {
                        "-"
                    } else if is_inserted {
                        "+"
                    } else {
                        ""
                    };
                    let fg = if is_deleted {
                        Color32::from_rgb(200, 40, 40)
                    } else if is_inserted {
                        Color32::from_rgb(20, 140, 65)
                    } else {
                        theme.editor_gutter_fg
                    };
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{prefix}{}", disp_row_idx + 1))
                                    .small()
                                    .color(fg),
                            )
                            .selectable(false),
                        );
                    });
                    let resp = ui
                        .interact(
                            ui.max_rect(),
                            ui.scope_id().with(("ed_row_hdr", disp_row_idx)),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        selection_event = Some(SelectionEvent::SelectRow(disp_row_idx));
                    }
                });

                for col_idx in 0..col_count {
                    row.col(|ui| {
                        let is_modified =
                            !is_inserted && ge.patch.is_cell_modified(logical_row, col_idx);
                        let is_selected = sel_rect.is_some_and(|(r0, r1, c0, c1)| {
                            disp_row_idx >= r0
                                && disp_row_idx <= r1
                                && col_idx >= c0
                                && col_idx <= c1
                        });

                        let rect = ui.max_rect();
                        if is_deleted {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                Color32::from_rgba_unmultiplied(220, 60, 60, 55),
                            );
                        } else if is_inserted {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                Color32::from_rgba_unmultiplied(46, 170, 90, 55),
                            );
                        } else if is_modified {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                Color32::from_rgba_unmultiplied(245, 190, 40, 85),
                            );
                        }

                        if is_selected {
                            if !is_deleted && !is_inserted && !is_modified {
                                ui.painter().rect_filled(rect, 0.0, theme.grid_selected_bg);
                            }
                            ui.painter().rect_stroke(
                                rect.shrink(0.5),
                                0.0,
                                Stroke::new(1.5_f32, Color32::from_rgb(45, 125, 225)),
                                StrokeKind::Inside,
                            );
                        }
                        if active_ed_match == Some((disp_row_idx, col_idx)) {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                Color32::from_rgba_unmultiplied(255, 165, 0, 120),
                            );
                        } else if !state.grid_view.search_query.is_empty()
                            && ed_search_matches
                                .binary_search(&(disp_row_idx, col_idx))
                                .is_ok()
                        {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                Color32::from_rgba_unmultiplied(255, 230, 80, 95),
                            );
                        }
                        if frozen_cols > 0 && col_idx + 1 == frozen_cols {
                            ui.painter().line_segment(
                                [rect.right_top(), rect.right_bottom()],
                                Stroke::new(2.0_f32, Color32::from_rgb(56, 132, 244)),
                            );
                        }

                        // インライン編集中セルなら TextEdit を表示する
                        if ge.editing_cell == Some((logical_row, col_idx)) {
                            let edit_resp = ui.add(
                                egui::TextEdit::singleline(&mut ge.edit_buffer)
                                    .desired_width(ui.available_width())
                                    .id_source(("grid_inline_edit", logical_row, col_idx)),
                            );
                            if ge.edit_just_started {
                                edit_resp.request_focus();
                                ge.edit_just_started = false;
                            }
                            if ui.input(|i| i.key_pressed(Key::Escape)) {
                                finish_edit = Some((logical_row, col_idx, String::new(), false));
                            } else if edit_resp.lost_focus() {
                                finish_edit =
                                    Some((logical_row, col_idx, ge.edit_buffer.clone(), true));
                            }
                            return;
                        }

                        let val = ge.patch.cell_value(&ge.table, logical_row, col_idx);
                        val.write_display_into_with_date_format(&mut cell_buf, &date_format);
                        let shown = if show_invis && !val.is_null() {
                            visualize_invisibles(&cell_buf)
                        } else {
                            cell_buf.clone()
                        };
                        let mut rich = if val.is_null() {
                            RichText::new(&shown).italics().color(theme.null_fg)
                        } else {
                            RichText::new(&shown)
                        };
                        if is_deleted {
                            rich = rich.strikethrough();
                        }

                        if val.is_numeric() {
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.add(egui::Label::new(rich).selectable(false));
                            });
                        } else {
                            ui.add(egui::Label::new(rich).selectable(false));
                        }

                        let resp = ui.interact(
                            rect,
                            ui.scope_id()
                                .with(("grid_edit_cell", disp_row_idx, col_idx)),
                            Sense::click_and_drag(),
                        );
                        if primary_pressed && resp.hovered() {
                            selection_event =
                                Some(SelectionEvent::StartCell(disp_row_idx, col_idx));
                        } else if ge.is_selecting
                            && primary_down
                            && pointer_pos
                                .is_some_and(|p| rect.contains(p) && ui.clip_rect().contains(p))
                        {
                            selection_event =
                                Some(SelectionEvent::DragHover(disp_row_idx, col_idx));
                        }
                        if resp.secondary_clicked() {
                            selection_event =
                                Some(SelectionEvent::RightClick(disp_row_idx, col_idx));
                        }
                        let cell_editable = row_editable && ge.table.is_col_editable(col_idx);
                        if resp.double_clicked() && cell_editable {
                            dbl_clicked_cell = Some((disp_row_idx, col_idx));
                        }
                        resp.context_menu(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            if ui
                                .add_enabled(cell_editable, egui::Button::new("セルを編集 (F2)"))
                                .clicked()
                            {
                                dbl_clicked_cell = Some((disp_row_idx, col_idx));
                                ui.close();
                            }
                            if ui.button("📝 長文 / LOB エディタで開く...").clicked() {
                                ctx_open_lob = Some((logical_row, col_idx, cell_editable));
                                ui.close();
                            }
                            if ui
                                .add_enabled(cell_editable, egui::Button::new("NULL を設定 (Del)"))
                                .clicked()
                            {
                                if let Some((r0, r1, c0, c1)) = sel_rect
                                    && disp_row_idx >= r0
                                    && disp_row_idx <= r1
                                    && col_idx >= c0
                                    && col_idx <= c1
                                {
                                    ctx_set_null = Some((r0, r1, c0, c1));
                                } else {
                                    ctx_set_null =
                                        Some((disp_row_idx, disp_row_idx, col_idx, col_idx));
                                }
                                ui.close();
                            }
                            ui.separator();
                            let bounds =
                                sel_rect.unwrap_or((disp_row_idx, disp_row_idx, col_idx, col_idx));
                            let cell_rect = CellRect::from_tuple(bounds);
                            for &(label, format) in &COPY_RANGE_OPTIONS {
                                if ui.button(label).clicked() {
                                    ctx_copy_range = Some(copy_editor_range(
                                        &ge,
                                        &display_rows,
                                        cell_rect,
                                        format,
                                    ));
                                    ui.close();
                                }
                            }
                            if ui.button("選択範囲を IN (...) 句コピー").clicked() {
                                let vals = collect_editor_rect_cells(&ge, &display_rows, cell_rect);
                                ctx_copy_range = Some(export_in_clause(vals, ge.table.dialect));
                                ui.close();
                            }
                            if can_write_grid {
                                ui.menu_button("選択範囲を一括変換", |ui| {
                                    for &(label, tf) in &CELL_TRANSFORM_OPTIONS {
                                        if ui.button(label).clicked() {
                                            ctx_transform = Some((bounds, tf));
                                            ui.close();
                                        }
                                    }
                                    ui.separator();
                                    if ui.button("連番を入力...").clicked() {
                                        ctx_open_seq_dialog = true;
                                        ui.close();
                                    }
                                });
                            }
                            if ui
                                .add_enabled(
                                    can_write_grid,
                                    egui::Button::new("TSV 貼付ガイド (Ctrl+V)"),
                                )
                                .clicked()
                            {
                                ctx_paste = Some((disp_row_idx, col_idx));
                                ui.close();
                            }
                            ui.separator();
                            if ui
                                .add_enabled(can_write_grid, egui::Button::new("この行を複製"))
                                .clicked()
                            {
                                ctx_dup_row = Some(logical_row);
                                ui.close();
                            }
                            let row_del_label = if is_deleted {
                                "この行の削除を取り消す"
                            } else {
                                "この行を削除"
                            };
                            if ui
                                .add_enabled(can_write_grid, egui::Button::new(row_del_label))
                                .clicked()
                            {
                                ctx_toggle_del = Some(logical_row);
                                ui.close();
                            }
                        });
                    });
                }
            });
        });

    if let Some((lr, c, buf, commit)) = finish_edit {
        ge.editing_cell = None;
        if commit && let Some(col_meta) = ge.table.columns.get(c) {
            let parsed = parse_cell_input(&buf, col_meta, false);
            ge.patch.set_cell(&ge.table, lr, c, parsed);
        }
    }
    if let Some(ev) = selection_event {
        apply_selection_event(
            &mut ge.selection_anchor,
            &mut ge.selection_focus,
            &mut ge.is_selecting,
            disp_row_count,
            col_count,
            shift_held,
            ev,
        );
    }
    if let Some((disp_r, col_c)) = dbl_clicked_cell {
        ge.selection_anchor = Some((disp_r, col_c));
        ge.selection_focus = Some((disp_r, col_c));
        start_inline_edit(&mut ge, &display_rows, disp_r, col_c);
    }
    if let Some(bounds) = ctx_set_null {
        apply_null_to_rect(&mut ge, &display_rows, CellRect::from_tuple(bounds));
    }
    if let Some((lr, c, editable)) = ctx_open_lob {
        open_lob_editor_for_cell(&mut state.grid_view.lob_editor, &ge, lr, c, editable);
    }
    if state.grid_view.lob_editor.open
        && let Some(new_val) =
            render_lob_editor_dialog(ui.ctx(), &mut state.grid_view.lob_editor, &mut notice)
    {
        let lr = state.grid_view.lob_editor.logical_row;
        let c = state.grid_view.lob_editor.col;
        if ge.table.is_col_editable(c) {
            ge.patch.set_cell(&ge.table, lr, c, new_val);
            notice = Some("長文 / LOB セルの編集を反映しました。".to_string());
        }
    }
    if let Some((bounds, tf)) = ctx_transform {
        let changed =
            apply_transform_to_rect(&mut ge, &display_rows, CellRect::from_tuple(bounds), tf);
        notice = Some(format!("{changed} セルを一括変換しました。"));
    }
    if ctx_open_seq_dialog {
        state.grid_view.sequence_dialog_open = true;
    }
    if let Some(col_idx) = autofit_ed_col {
        let w = compute_editor_col_width(&ge, &display_rows, col_idx, &state.config.date_format);
        state.grid_view.col_widths.insert(col_idx, w);
        state.grid_view.layout_version = state.grid_view.layout_version.wrapping_add(1);
    }
    if let Some(f) = freeze_ed_cols {
        state.grid_view.frozen_cols = f;
    }
    if state.grid_view.sequence_dialog_open {
        let mut open = state.grid_view.sequence_dialog_open;
        let mut start_v = state.grid_view.sequence_start;
        let mut step_v = state.grid_view.sequence_step;
        let mut prefix = state.grid_view.sequence_prefix.clone();
        if let Some((start, step, pf)) =
            render_sequence_dialog(ui.ctx(), &mut open, &mut start_v, &mut step_v, &mut prefix)
            && let Some(bounds) = ge.selected_rect()
        {
            let cnt = apply_sequence_to_rect(
                &mut ge,
                &display_rows,
                CellRect::from_tuple(bounds),
                SequenceSpec {
                    start,
                    step,
                    prefix: &pf,
                },
            );
            notice = Some(format!("{cnt} セルへ連番を入力しました。"));
        }
        state.grid_view.sequence_dialog_open = open;
        state.grid_view.sequence_start = start_v;
        state.grid_view.sequence_step = step_v;
        state.grid_view.sequence_prefix = prefix;
    }
    if state.grid_view.custom_export_open {
        let mut opts = state.grid_view.custom_export_options.clone();
        let mut open = state.grid_view.custom_export_open;
        let default_name = format!("{}.csv", ge.table.table_name);
        if let Some(msg) = render_custom_export_dialog(
            ui.ctx(),
            &mut open,
            &mut opts,
            &default_name,
            &ge.table.columns,
            || collect_active_rows(&ge),
        ) {
            notice = Some(msg);
        }
        state.grid_view.custom_export_open = open;
        state.grid_view.custom_export_options = opts;
    }
    if let Some(lr) = ctx_dup_row {
        ge.patch.duplicate_row(&ge.table, lr);
    }
    if let Some(lr) = ctx_toggle_del {
        ge.patch.toggle_delete_row(&ge.table, lr);
    }
    if let Some((_r, _c)) = ctx_paste {
        notice = Some(
            "セルを選択した状態で Ctrl+V を押すと Excel 形式の TSV を貼り付けできます。"
                .to_string(),
        );
    }
    if let Some(txt) = ctx_copy_range.or(copy_text) {
        ui.ctx().copy_text(txt);
    }
    if let Some(modal) = pending_confirm {
        state.confirm_modal = Some(modal);
    }
    if let Some(n) = notice {
        state.status_notice = Some(n);
    }
    if keep_editor {
        state.grid_editor = Some(ge);
    }
}
