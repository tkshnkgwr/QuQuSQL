//! テーブル直接編集モード（OSqlGrid）のグリッド描画・インライン編集・差分管理モジュール。
//!
//! セル直接編集（F2 / ダブルクリック）、行挿入/複製/削除、Undo/Redo、
//! Excel 互換 TSV コピー＆ペースト、一括変換／連番入力、確認モーダル生成、
//! および単票編集ビューを提供する。

use super::export::{
    COPY_RANGE_OPTIONS, collect_active_rows, collect_editor_rect_cells, copy_editor_range,
    export_grid_csv, export_grid_insert_sql, export_grid_json, export_grid_markdown,
    export_grid_tsv, render_custom_export_dialog, save_export_dialog,
};
use super::lob_modal::{open_lob_editor_for_cell, render_lob_editor_dialog};
use super::readonly::advance_search_match;
use super::transform::{
    CELL_TRANSFORM_OPTIONS, CellTransform, SequenceSpec, apply_sequence_to_rect,
    apply_transform_to_rect, delete_empty_rows, render_sequence_dialog, visualize_invisibles,
};
use super::{
    CellRect, SelectionEvent, apply_selection_event, calc_display_units, handle_grid_keyboard_nav,
    render_grid_search_bar, render_grid_view_menu,
};
use crate::state::{
    AppAction, ConfirmAction, ConfirmModal, GridEditorState, GridViewState, UiState,
};
use crate::theme::AppTheme;
use egui::{Align, Color32, Key, RichText, Sense, Stroke, StrokeKind, Ui};
use egui_extras::{Column, TableBuilder};
use ququ_core::{
    CellValue, DisplayRowKind, GridEditOp, ParameterizedDml, export_in_clause, parse_cell_input,
    parse_tsv,
};
use ququ_sql::{format_dml_preview_script, generate_grid_dml};

/// 編集グリッド単票ビューの描画コンテキスト。
struct EditorTransposedCtx<'a> {
    display_rows: &'a [DisplayRowKind],
    can_write_grid: bool,
    date_format: &'a str,
    theme: &'a AppTheme,
}

/// 編集ツールバー描画の補助入力状態。
struct EditorToolbarFlags {
    can_write_grid: bool,
    table_has_keys: bool,
    is_production: bool,
    read_only_session: bool,
    busy: bool,
    null_fg: Color32,
}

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

/// 編集ツールバーの出力状態まとめ。
struct EditorToolbarOut<'a> {
    keep_editor: &'a mut bool,
    pending_confirm: &'a mut Option<ConfirmModal>,
    notice: &'a mut Option<String>,
}

/// 編集キーボードショートカット処理の入力コンテキスト。
struct EditorKeyCtx<'a> {
    display_rows: &'a [DisplayRowKind],
    search_matches: &'a [(usize, usize)],
    can_write_grid: bool,
}

/// テーブル直接編集モードの上部アクションツールバーを描画する。
fn render_editor_toolbar(
    ui: &mut Ui,
    state: &mut UiState,
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    flags: &EditorToolbarFlags,
    out: &mut EditorToolbarOut<'_>,
) {
    let selected_logical_row = ge.selection_focus.and_then(|(disp_r, _)| {
        display_rows.get(disp_r).map(|k| match *k {
            DisplayRowKind::Existing { logical_row, .. }
            | DisplayRowKind::Inserted { logical_row } => logical_row,
        })
    });
    let selected_is_deleted = selected_logical_row.is_some_and(|lr| ge.patch.is_row_deleted(lr));

    ui.horizontal_wrapped(|ui| {
        let title = if ge.table.owner.trim().is_empty() {
            format!("テーブル編集: {}", ge.table.table_name)
        } else {
            format!("テーブル編集: {}.{}", ge.table.owner, ge.table.table_name)
        };
        ui.label(RichText::new(title).strong());

        let more_text = if ge.table.result.has_more {
            " (上限取得)"
        } else {
            ""
        };
        ui.label(
            RichText::new(format!(
                "{} 行 × {} 列{}",
                display_rows.len(),
                ge.table.columns.len(),
                more_text
            ))
            .small()
            .color(flags.null_fg),
        );

        if flags.read_only_session {
            ui.label(
                RichText::new("[読み取り専用]")
                    .small()
                    .strong()
                    .color(Color32::from_rgb(200, 60, 40)),
            );
        } else if !flags.table_has_keys {
            ui.label(
                RichText::new("[ROWIDなし・閲覧のみ]")
                    .small()
                    .strong()
                    .color(Color32::from_rgb(191, 100, 0)),
            );
        }

        ui.separator();

        if ui
            .add_enabled(flags.can_write_grid, egui::Button::new("+ 行追加"))
            .clicked()
        {
            ge.editing_cell = None;
            let _new_lr = ge.patch.insert_row(&ge.table, None);
            let updated_rows = ge.patch.display_rows();
            if let Some(last_idx) = updated_rows.len().checked_sub(1) {
                ge.selection_anchor = Some((last_idx, 0));
                ge.selection_focus = Some((last_idx, 0));
            }
        }

        if ui
            .add_enabled(
                flags.can_write_grid && selected_logical_row.is_some(),
                egui::Button::new("行複製"),
            )
            .clicked()
            && let Some(src_lr) = selected_logical_row
        {
            ge.editing_cell = None;
            ge.patch.duplicate_row(&ge.table, src_lr);
            let updated_rows = ge.patch.display_rows();
            if let Some(last_idx) = updated_rows.len().checked_sub(1) {
                ge.selection_anchor = Some((last_idx, 0));
                ge.selection_focus = Some((last_idx, 0));
            }
        }

        let del_label = if selected_is_deleted {
            "削除取消"
        } else {
            "行削除"
        };
        if ui
            .add_enabled(
                flags.can_write_grid && selected_logical_row.is_some(),
                egui::Button::new(del_label),
            )
            .clicked()
            && let Some(lr) = selected_logical_row
        {
            ge.editing_cell = None;
            ge.patch.toggle_delete_row(&ge.table, lr);
        }

        if ui
            .add_enabled(flags.can_write_grid, egui::Button::new("空行削除"))
            .on_hover_text("全列が空（NULL または空文字）の行を一括削除します")
            .clicked()
        {
            ge.editing_cell = None;
            let removed = delete_empty_rows(ge);
            *out.notice = Some(if removed > 0 {
                format!("{removed} 件の空行を削除しました。")
            } else {
                "削除対象の空行はありません。".to_string()
            });
        }

        if ui
            .add_enabled(
                flags.can_write_grid && ge.patch.can_undo(),
                egui::Button::new("Undo"),
            )
            .clicked()
        {
            ge.editing_cell = None;
            ge.patch.undo(&ge.table);
        }

        if ui
            .add_enabled(
                flags.can_write_grid && ge.patch.can_redo(),
                egui::Button::new("Redo"),
            )
            .clicked()
        {
            ge.editing_cell = None;
            ge.patch.redo(&ge.table);
        }

        if ui
            .add_enabled(
                ge.patch.has_changes() && !flags.busy,
                egui::Button::new("変更破棄"),
            )
            .clicked()
        {
            ge.editing_cell = None;
            ge.patch.clear();
            *out.notice = Some("未反映のグリッド変更を破棄しました。".to_string());
        }

        let has_changes = ge.patch.has_changes();
        let apply_text = if has_changes && flags.can_write_grid {
            RichText::new("反映 (Apply)...")
                .strong()
                .color(Color32::WHITE)
        } else {
            RichText::new("反映 (Apply)...")
        };
        let mut apply_btn = egui::Button::new(apply_text);
        if has_changes && flags.can_write_grid {
            apply_btn = apply_btn.fill(Color32::from_rgb(16, 124, 65));
        }
        if ui
            .add_enabled(has_changes && flags.can_write_grid, apply_btn)
            .clicked()
        {
            ge.editing_cell = None;
            match generate_grid_dml(&ge.table, &ge.patch) {
                Ok(dmls) if !dmls.is_empty() => {
                    *out.pending_confirm =
                        Some(build_apply_confirm_modal(flags.is_production, ge, dmls));
                }
                Ok(_) => {
                    *out.notice = Some("反映対象の差分はありません。".to_string());
                }
                Err(err) => {
                    state.push_log("グリッド DML 生成".to_string(), err.clone(), true, None);
                    *out.notice = Some(err);
                }
            }
        }

        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.button("閉じる").clicked() {
                *out.keep_editor = false;
            }
            render_editor_export_menu(ui, ge, &mut state.grid_view, out.notice);

            render_grid_view_menu(ui, &ge.table.columns, &mut state.grid_view, || {
                auto_fit_editor_columns(ge, display_rows, &state.config.date_format)
            });

            if super::readonly::icon_button_form_view(
                ui,
                state.grid_view.transposed_mode,
                "単票ビュー：1 レコードを縦 1 列で閲覧する転置表示モードを切り替えます",
            )
            .clicked()
            {
                state.grid_view.transposed_mode = !state.grid_view.transposed_mode;
                if let Some((r, _)) = ge.selection_focus {
                    state.grid_view.transposed_row = r;
                }
            }

            if super::readonly::icon_button_search(ui, state.grid_view.search_open, "検索 (F3)")
                .clicked()
            {
                state.grid_view.search_open = !state.grid_view.search_open;
            }
        });
    });
}

/// テーブル編集グリッドの「エクスポート」ドロップダウンメニューを描画する。
fn render_editor_export_menu(
    ui: &mut Ui,
    ge: &GridEditorState,
    view: &mut GridViewState,
    notice: &mut Option<String>,
) {
    ui.menu_button("エクスポート", |ui| {
        let current_rows = collect_active_rows(ge);
        if ui.button("CSV をファイル保存...").clicked() {
            ui.close();
            let content = export_grid_csv(&ge.table.columns, &current_rows);
            let default_name = format!("{}.csv", ge.table.table_name);
            *notice = save_export_dialog(&default_name, "CSV", &["csv"], &content);
        }
        if ui.button("TSV をファイル保存...").clicked() {
            ui.close();
            let content = export_grid_tsv(&ge.table.columns, &current_rows, true);
            let default_name = format!("{}.tsv", ge.table.table_name);
            *notice = save_export_dialog(&default_name, "TSV", &["tsv"], &content);
        }
        if ui.button("JSON をファイル保存...").clicked() {
            ui.close();
            let content = export_grid_json(&ge.table.columns, &current_rows);
            let default_name = format!("{}.json", ge.table.table_name);
            *notice = save_export_dialog(&default_name, "JSON", &["json"], &content);
        }
        if ui.button("Markdown テーブルをファイル保存...").clicked() {
            ui.close();
            let content = export_grid_markdown(&ge.table.columns, &current_rows);
            let default_name = format!("{}.md", ge.table.table_name);
            *notice = save_export_dialog(&default_name, "Markdown", &["md"], &content);
        }
        if ui.button("INSERT 文をファイル保存...").clicked() {
            ui.close();
            let content = export_grid_insert_sql(
                &ge.table.table_name,
                &ge.table.columns,
                &current_rows,
                ge.table.dialect,
            );
            let default_name = format!("{}_insert.sql", ge.table.table_name);
            *notice = save_export_dialog(&default_name, "SQL", &["sql"], &content);
        }
        if ui
            .button("詳細エクスポート (文字コード・囲み文字指定)...")
            .clicked()
        {
            ui.close();
            view.custom_export_open = true;
        }
        ui.separator();
        if ui.button("全行を TSV コピー").clicked() {
            ui.ctx()
                .copy_text(export_grid_tsv(&ge.table.columns, &current_rows, true));
            *notice = Some("グリッド内容を TSV 形式でコピーしました。".to_string());
            ui.close();
        }
        if ui.button("全行を JSON コピー").clicked() {
            ui.ctx()
                .copy_text(export_grid_json(&ge.table.columns, &current_rows));
            *notice = Some("グリッド内容を JSON 形式でコピーしました。".to_string());
            ui.close();
        }
        if ui.button("全行を Markdown コピー").clicked() {
            ui.ctx()
                .copy_text(export_grid_markdown(&ge.table.columns, &current_rows));
            *notice = Some("グリッド内容を Markdown 形式でコピーしました。".to_string());
            ui.close();
        }
        if ui.button("全行を INSERT 文コピー").clicked() {
            ui.ctx().copy_text(export_grid_insert_sql(
                &ge.table.table_name,
                &ge.table.columns,
                &current_rows,
                ge.table.dialect,
            ));
            *notice = Some("全行の INSERT 文をコピーしました。".to_string());
            ui.close();
        }
    });
}

/// テーブル直接編集モードの WHERE / ORDER BY フィルタバー（履歴保存・復元付き）を描画する。
fn render_editor_where_bar(
    ui: &mut Ui,
    state: &mut UiState,
    ge: &mut GridEditorState,
    actions: &mut Vec<AppAction>,
    notice: &mut Option<String>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("WHERE").small().strong());
        let where_resp = ui.add(
            egui::TextEdit::singleline(&mut ge.where_input)
                .desired_width(210.0)
                .hint_text("例: ID > 10 AND STATUS = 'A'"),
        );
        let where_hist = state
            .filter_history
            .where_entries(&ge.table.owner, &ge.table.table_name)
            .to_vec();
        if !where_hist.is_empty() {
            ui.menu_button("履歴", |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                for item in &where_hist {
                    if ui.button(item).clicked() {
                        ge.where_input = item.clone();
                        ui.close();
                    }
                }
            });
        }

        ui.label(RichText::new("ORDER BY").small().strong());
        let order_resp = ui.add(
            egui::TextEdit::singleline(&mut ge.order_input)
                .desired_width(160.0)
                .hint_text("例: ID DESC"),
        );
        let order_hist = state
            .filter_history
            .order_entries(&ge.table.owner, &ge.table.table_name)
            .to_vec();
        if !order_hist.is_empty() {
            ui.menu_button("履歴", |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                for item in &order_hist {
                    if ui.button(item).clicked() {
                        ge.order_input = item.clone();
                        ui.close();
                    }
                }
            });
        }

        let reload_clicked = ui.add_enabled(!state.busy, egui::Button::new("再読込")).clicked();
        let enter_submitted = (where_resp.lost_focus() || order_resp.lost_focus())
            && ui.input(|i| i.key_pressed(Key::Enter));

        if (reload_clicked || enter_submitted) && !state.busy {
            if ge.patch.has_changes() {
                *notice = Some(
                    "未反映の変更があるため再読込できません。「反映」または「変更破棄」を実行してください。"
                        .to_string(),
                );
            } else {
                state.filter_history.record(
                    &ge.table.owner,
                    &ge.table.table_name,
                    &ge.where_input,
                    &ge.order_input,
                );
                actions.push(AppAction::SaveFilterHistory);
                actions.push(AppAction::LoadTableForEdit {
                    owner: ge.table.owner.clone(),
                    table_name: ge.table.table_name.clone(),
                    where_clause: ge.where_input.clone(),
                    order_by: ge.order_input.clone(),
                });
            }
        }

        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ge.patch.has_changes() {
                ui.label(
                    RichText::new(format!(
                        "未反映: 更新{}行 / 挿入{}行 / 削除{}行",
                        ge.patch.modified_existing_row_count(),
                        ge.patch.inserted_row_count(),
                        ge.patch.deleted_row_count()
                    ))
                    .small()
                    .strong()
                    .color(Color32::from_rgb(191, 100, 0)),
                );
            }
        });
    });
}

/// 編集グリッドのキーボードショートカット（移動・コピー・ペースト・Undo/Redo・F2・Del・F3）を処理する。
fn handle_editor_keyboard_shortcuts(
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
fn start_inline_edit(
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
fn apply_null_to_rect(ge: &mut GridEditorState, display_rows: &[DisplayRowKind], rect: CellRect) {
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
fn paste_tsv_into_grid(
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

/// 反映（Apply）実行前の確認モーダルを構築する。
fn build_apply_confirm_modal(
    is_prod: bool,
    ge: &GridEditorState,
    dmls: Vec<ParameterizedDml>,
) -> ConfirmModal {
    let preview = format_dml_preview_script(&dmls);
    ConfirmModal {
        title: if is_prod {
            "本番環境 テーブル変更反映の確認".to_string()
        } else {
            "テーブル変更反映の確認".to_string()
        },
        message: format!(
            "テーブル {} に対して以下の変更（更新 {} 行 / 挿入 {} 行 / 削除 {} 行、計 {} 文）を適用します。\n※ SAVEPOINT 保護下で実行され、自動コミットは行いません。",
            ge.table.table_name,
            ge.patch.modified_existing_row_count(),
            ge.patch.inserted_row_count(),
            ge.patch.deleted_row_count(),
            dmls.len()
        ),
        sql_preview: Some(preview),
        is_danger: is_prod || ge.patch.deleted_row_count() > 0,
        confirm_label: "DB へ反映 (未コミット)".to_string(),
        action: ConfirmAction::ApplyGridDml { dmls },
    }
}

/// 編集グリッドで検索クエリに一致する `(disp_row, col)` 一覧を昇順で返す。
fn find_editor_search_matches(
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

fn compute_editor_col_width(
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

fn auto_fit_editor_columns(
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

/// 編集グリッドの転置表示（単票ビューモード：縦 1 列フォーム直接編集）を描画する。
fn render_editor_transposed_view(
    ui: &mut Ui,
    ge: &mut GridEditorState,
    view: &mut GridViewState,
    ctx: EditorTransposedCtx<'_>,
    notice: &mut Option<String>,
) {
    if ctx.display_rows.is_empty() {
        ui.label("表示するレコードがありません（「+ 行追加」で新規行を作成できます）。");
        return;
    }
    view.transposed_row = view.transposed_row.min(ctx.display_rows.len() - 1);
    let disp_r = view.transposed_row;
    let kind = ctx.display_rows[disp_r];
    let (logical_row, is_deleted, is_inserted) = match kind {
        DisplayRowKind::Existing {
            logical_row,
            marked_deleted,
        } => (logical_row, marked_deleted, false),
        DisplayRowKind::Inserted { logical_row } => (logical_row, false, true),
    };
    let row_editable = ctx.can_write_grid
        && (is_inserted || (!is_deleted && ge.table.can_edit_existing_row(logical_row)));

    ui.horizontal(|ui| {
        if ui
            .add_enabled(disp_r > 0, egui::Button::new("◀ 前の行"))
            .clicked()
        {
            view.transposed_row = disp_r.saturating_sub(1);
        }
        let state_tag = if is_deleted {
            " [削除予定]"
        } else if is_inserted {
            " [新規行]"
        } else {
            ""
        };
        ui.label(
            RichText::new(format!(
                "単票編集ビュー: {} / {} 行目{state_tag}",
                disp_r + 1,
                ctx.display_rows.len()
            ))
            .strong(),
        );
        if ui
            .add_enabled(
                disp_r + 1 < ctx.display_rows.len(),
                egui::Button::new("次の行 ▶"),
            )
            .clicked()
        {
            view.transposed_row = (disp_r + 1).min(ctx.display_rows.len() - 1);
        }
    });
    ui.separator();

    let col_count = ge.table.columns.len();
    let mut updates: Vec<(usize, CellValue)> = Vec::new();
    let mut open_lob: Option<(usize, bool)> = None;
    let mut cell_buf = String::with_capacity(64);

    TableBuilder::new(ui)
        .id_salt(("ed_transposed_table", view.layout_version))
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::initial(160.0).at_least(80.0).clip(true))
        .column(Column::initial(95.0).at_least(50.0).clip(true))
        .column(Column::remainder().at_least(160.0).clip(true))
        .column(Column::exact(125.0))
        .header(22.0, |mut h| {
            h.col(|ui| {
                ui.strong("カラム名");
            });
            h.col(|ui| {
                ui.strong("型");
            });
            h.col(|ui| {
                ui.strong("値");
            });
            h.col(|ui| {
                ui.strong("操作");
            });
        })
        .body(|body| {
            body.rows(26.0, col_count, |mut row| {
                let col_idx = row.index();
                let col_meta = &ge.table.columns[col_idx];
                let col_ed = row_editable && ge.table.is_col_editable(col_idx);
                let val = ge.patch.cell_value(&ge.table, logical_row, col_idx).clone();
                let is_mod = !is_inserted && ge.patch.is_cell_modified(logical_row, col_idx);

                row.col(|ui| {
                    if is_mod {
                        ui.painter().rect_filled(
                            ui.max_rect(),
                            0.0,
                            Color32::from_rgba_unmultiplied(245, 190, 40, 65),
                        );
                    }
                    let ro = if !ge.table.is_col_editable(col_idx) {
                        " [RO]"
                    } else {
                        ""
                    };
                    ui.strong(format!("{}{ro}", col_meta.name));
                });
                row.col(|ui| {
                    ui.label(
                        RichText::new(col_meta.data_type.as_str())
                            .small()
                            .color(ctx.theme.null_fg),
                    );
                });
                row.col(|ui| {
                    if matches!(val, CellValue::Bytes(_)) {
                        val.write_display_into_with_date_format(&mut cell_buf, ctx.date_format);
                        ui.label(RichText::new(&cell_buf).monospace());
                    } else if col_ed {
                        let mut text = if val.is_null() {
                            String::new()
                        } else {
                            val.copy_str().into_owned()
                        };
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut text)
                                .desired_width(ui.available_width())
                                .hint_text(if val.is_null() { "<NULL>" } else { "" }),
                        );
                        if resp.changed() {
                            updates.push((col_idx, parse_cell_input(&text, col_meta, false)));
                        }
                    } else {
                        val.write_display_into_with_date_format(&mut cell_buf, ctx.date_format);
                        ui.label(RichText::new(&cell_buf).color(ctx.theme.null_fg));
                    }
                });
                row.col(|ui| {
                    if ui
                        .add_enabled(col_ed && !val.is_null(), egui::Button::new("NULL").small())
                        .clicked()
                    {
                        updates.push((col_idx, CellValue::Null));
                    }
                    if ui.small_button("📝詳細/LOB").clicked() {
                        open_lob = Some((col_idx, col_ed));
                    }
                });
            });
        });

    for (col_idx, new_val) in updates {
        ge.patch.set_cell(&ge.table, logical_row, col_idx, new_val);
    }
    if let Some((col_idx, editable)) = open_lob {
        open_lob_editor_for_cell(&mut view.lob_editor, ge, logical_row, col_idx, editable);
    }
    let _ = notice;
}
