//! 読み取り専用 SQL 実行結果（`ResultSet`）グリッド描画モジュール。
//!
//! 仮想スクロールテーブル、インメモリフィルタ＆ソート、グリッド内検索、
//! 列幅自動調整・列固定・非表示列管理、および単票（転置）ビューを提供する。

use super::export::{
    COPY_RANGE_OPTIONS, CopyFormat, active_dialect, collect_readonly_view_cells,
    copy_readonly_view_range, export_result_csv, export_result_insert_sql, export_result_json,
    export_result_markdown, render_custom_export_dialog, result_set_to_tsv, save_export_dialog,
};
use super::lob_modal::{open_lob_editor_readonly, render_lob_editor_dialog};
use super::transform::visualize_invisibles;
use super::{
    CellRect, SelectionEvent, apply_selection_event, calc_display_units, handle_grid_keyboard_nav,
    rect_from_points, render_grid_search_bar, render_grid_view_menu,
};
use crate::state::{AppAction, GridViewState, UiState};
use crate::theme::AppTheme;
use egui::{Align, Color32, Key, RichText, Sense, Stroke, StrokeKind, Ui};
use egui_extras::{Column, TableBuilder};
use ququ_core::{CellValue, ResultSet, SqlDialect, export_in_clause};
use ququ_sql::extract_single_table_select;
use std::cmp::Ordering;

/// 読み取り専用ツールバー描画用の入力メタデータ。
struct ReadonlyToolbarCtx<'a> {
    rs: &'a ResultSet,
    filtered_len: usize,
    visible_cols: &'a [usize],
    dialect: SqlDialect,
    date_format: &'a str,
    busy: bool,
    has_profile: bool,
    selected_owner: &'a str,
    fetch_limit: usize,
}

/// 読み取り専用単票ビューの描画コンテキスト。
struct ReadonlyTransposedCtx<'a> {
    rs: &'a ResultSet,
    filtered_rows: &'a [usize],
    visible_cols: &'a [usize],
    date_format: &'a str,
    theme: &'a AppTheme,
}

/// 通常の SQL 実行結果（読み取り専用 ResultSet）グリッドを描画する。
pub(super) fn render_readonly_result_grid(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let dialect = active_dialect(state);
    let date_format = state.config.date_format.clone();
    let busy = state.busy;
    let has_profile = state.active_profile.is_some();
    let selected_owner = state.selected_owner.clone();
    let fetch_limit = state.config.default_fetch_limit;
    let confirm_open = state.confirm_modal.is_some();

    let Some(rs) = state.result.as_ref() else {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new(
                    "SELECT クエリを実行するか、右ペインのテーブルを右クリックして「グリッドで開く」を選択してください。",
                )
                .color(theme.null_fg),
            );
        });
        return;
    };

    let mut notice: Option<String> = None;
    let col_count = rs.col_count();

    // 表示対象列インデックス（非表示列を除外）
    let visible_cols: Vec<usize> = (0..col_count)
        .filter(|c| !state.grid_view.hidden_cols.contains(c))
        .collect();

    // インメモリフィルタ＆ソート後の表示行インデックス一覧
    let filtered_rows = compute_readonly_view_rows(
        rs,
        &visible_cols,
        &state.grid_view.filter_text,
        state.grid_view.sort_col,
        state.grid_view.sort_ascending,
        &date_format,
    );

    // 1. 上部バー（件数・編集モード移行・追加フェッチ・表示・エクスポート）
    render_readonly_toolbar(
        ui,
        &ReadonlyToolbarCtx {
            rs,
            filtered_len: filtered_rows.len(),
            visible_cols: &visible_cols,
            dialect,
            date_format: &date_format,
            busy,
            has_profile,
            selected_owner: &selected_owner,
            fetch_limit,
        },
        &mut state.grid_view,
        state.selected_cell,
        actions,
        &mut notice,
    );

    // 2. インメモリフィルタ・ソート状態・グリッド内検索バー
    render_readonly_filter_bar(ui, rs, &mut state.grid_view);

    let search_matches = if !state.grid_view.search_query.is_empty() {
        find_readonly_search_matches(
            rs,
            &filtered_rows,
            &visible_cols,
            &state.grid_view.search_query,
            state.grid_view.search_case_sensitive,
            &date_format,
        )
    } else {
        Vec::new()
    };

    if state.grid_view.search_open {
        render_grid_search_bar(
            ui,
            &mut state.grid_view,
            &search_matches,
            &mut state.selection_anchor,
            &mut state.selected_cell,
        );
    }

    ui.separator();

    if visible_cols.is_empty() {
        state.selected_cell = None;
        state.selection_anchor = None;
        state.readonly_selection_stats_cache = None;
        ui.label("表示する列がありません（「表示」メニューから列を再表示できます）。");
        if let Some(n) = notice {
            state.status_notice = Some(n);
        }
        return;
    }

    let disp_row_count = filtered_rows.len();
    let disp_col_count = visible_cols.len();

    // フィルタ・ソート・列非表示適用後に選択座標を表示範囲へクランプし、正確な論理座標で集計を更新
    if disp_row_count == 0 {
        state.selected_cell = None;
        state.selection_anchor = None;
        state.readonly_selection_stats_cache = None;
    } else {
        if let Some((r, c)) = state.selected_cell {
            state.selected_cell = Some((r.min(disp_row_count - 1), c.min(disp_col_count - 1)));
        }
        if let Some((r, c)) = state.selection_anchor {
            state.selection_anchor = Some((r.min(disp_row_count - 1), c.min(disp_col_count - 1)));
        }
        if let Some(focus) = state.selected_cell {
            let anchor = state.selection_anchor.unwrap_or(focus);
            let rect = CellRect {
                r0: anchor.0.min(focus.0),
                r1: anchor.0.max(focus.0),
                c0: anchor.1.min(focus.1),
                c1: anchor.1.max(focus.1),
            };
            let vals = collect_readonly_view_cells(rs, &filtered_rows, &visible_cols, rect);
            state.readonly_selection_stats_cache =
                (!vals.is_empty()).then(|| ququ_core::compute_selection_stats(vals));
        } else {
            state.readonly_selection_stats_cache = None;
        }
    }

    // 転置表示（単票ビューモード）が有効な場合は縦 1 列表示へ切り替え
    if state.grid_view.transposed_mode {
        render_readonly_transposed_view(
            ui,
            ReadonlyTransposedCtx {
                rs,
                filtered_rows: &filtered_rows,
                visible_cols: &visible_cols,
                date_format: &date_format,
                theme,
            },
            &mut state.grid_view,
            &mut notice,
        );
        if state.grid_view.lob_editor.open {
            let _ =
                render_lob_editor_dialog(ui.ctx(), &mut state.grid_view.lob_editor, &mut notice);
        }
        if let Some(n) = notice {
            state.status_notice = Some(n);
        }
        return;
    }

    // キーボード操作（矢印 / Ctrl+矢印 / Shift+矢印 / Tab / Enter / Home / End / F3 / Shift+F3 / Ctrl+C）
    let mut copy_text: Option<String> = None;
    if !ui.ctx().egui_wants_keyboard_input() && !confirm_open {
        let (f3_pressed, shift_for_f3) = ui.input(|i| (i.key_pressed(Key::F3), i.modifiers.shift));
        if f3_pressed {
            if state.grid_view.search_query.is_empty() {
                state.grid_view.search_open = true;
            } else if let Some((r, c)) = advance_search_match(
                &search_matches,
                &mut state.grid_view.search_current_idx,
                !shift_for_f3,
            ) {
                state.selection_anchor = Some((r, c));
                state.selected_cell = Some((r, c));
            }
        }

        handle_grid_keyboard_nav(
            ui,
            &mut state.selection_anchor,
            &mut state.selected_cell,
            disp_row_count,
            disp_col_count,
        );
    }

    let (primary_pressed, primary_down, shift_held, pointer_pos) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.modifiers.shift,
            i.pointer.interact_pos(),
        )
    });
    if !primary_down {
        state.grid_selecting = false;
    }

    let row_height = 22.0;
    let frozen_cols = state.grid_view.frozen_cols.min(disp_col_count);
    let show_invis = state.grid_view.show_invisible_chars;

    let mut table = TableBuilder::new(ui)
        .id_salt(("query_result_table", state.grid_view.layout_version))
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::exact(48.0));

    for &orig_col in &visible_cols {
        let init_w = state
            .grid_view
            .col_widths
            .get(&orig_col)
            .copied()
            .unwrap_or(130.0);
        table = table.column(Column::initial(init_w).at_least(50.0).clip(true));
    }

    let mut cell_buf = String::with_capacity(64);
    let mut selection_event: Option<SelectionEvent> = None;
    let sel_rect = rect_from_points(state.selection_anchor, state.selected_cell);
    let active_match_cell = if !search_matches.is_empty() {
        Some(search_matches[state.grid_view.search_current_idx % search_matches.len()])
    } else {
        None
    };

    let mut toggle_sort_col: Option<(usize, Option<bool>)> = None;
    let mut autofit_col: Option<usize> = None;
    let mut hide_col: Option<usize> = None;
    let mut freeze_up_to: Option<usize> = None;

    table
        .header(24.0, |mut header| {
            header.col(|ui| {
                ui.add(egui::Label::new(RichText::new("#").strong()).selectable(false));
                let resp = ui
                    .interact(
                        ui.max_rect(),
                        ui.scope_id().with("ro_header_all"),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    selection_event = Some(SelectionEvent::SelectAll);
                }
            });
            for (disp_col, &orig_col) in visible_cols.iter().enumerate() {
                let col = &rs.columns[orig_col];
                header.col(|ui| {
                    let is_frozen = disp_col < frozen_cols;
                    if is_frozen {
                        ui.painter().rect_filled(
                            ui.max_rect(),
                            0.0,
                            Color32::from_rgba_unmultiplied(60, 130, 220, 28),
                        );
                    }
                    let sort_mark = if state.grid_view.sort_col == Some(orig_col) {
                        if state.grid_view.sort_ascending {
                            " ▲"
                        } else {
                            " ▼"
                        }
                    } else {
                        ""
                    };
                    let pin_mark = if is_frozen { "📌 " } else { "" };
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{pin_mark}{}{sort_mark}", col.name)).strong(),
                        )
                        .selectable(false),
                    );
                    if frozen_cols > 0 && disp_col + 1 == frozen_cols {
                        let r = ui.max_rect();
                        ui.painter().line_segment(
                            [r.right_top(), r.right_bottom()],
                            Stroke::new(2.0_f32, Color32::from_rgb(56, 132, 244)),
                        );
                    }
                    let mut resp = ui
                        .interact(
                            ui.max_rect(),
                            ui.scope_id().with(("ro_col_hdr", orig_col)),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if !col.data_type.is_empty() {
                        resp = resp.on_hover_text(format!(
                            "{}（ダブルクリックで列幅自動調整 / 右クリックでソート・固定）",
                            col.data_type
                        ));
                    }
                    if resp.double_clicked() {
                        autofit_col = Some(orig_col);
                    } else if resp.clicked() {
                        selection_event = Some(SelectionEvent::SelectCol(disp_col));
                    }
                    resp.context_menu(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        if ui.button("昇順でソート (▲)").clicked() {
                            toggle_sort_col = Some((orig_col, Some(true)));
                            ui.close();
                        }
                        if ui.button("降順でソート (▼)").clicked() {
                            toggle_sort_col = Some((orig_col, Some(false)));
                            ui.close();
                        }
                        if state.grid_view.sort_col.is_some() && ui.button("ソートを解除").clicked()
                        {
                            toggle_sort_col = Some((orig_col, None));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("この列の幅を自動調整").clicked() {
                            autofit_col = Some(orig_col);
                            ui.close();
                        }
                        if ui.button("この列まで固定 (Freeze)").clicked() {
                            freeze_up_to = Some(disp_col + 1);
                            ui.close();
                        }
                        if frozen_cols > 0 && ui.button("列固定を解除").clicked() {
                            freeze_up_to = Some(0);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("この列を非表示").clicked() {
                            hide_col = Some(orig_col);
                            ui.close();
                        }
                    });
                });
            }
        })
        .body(|body| {
            body.rows(row_height, disp_row_count, |mut row| {
                let disp_row = row.index();
                let orig_row = filtered_rows[disp_row];
                row.col(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{}", orig_row + 1))
                                    .small()
                                    .color(theme.editor_gutter_fg),
                            )
                            .selectable(false),
                        );
                    });
                    let resp = ui
                        .interact(
                            ui.max_rect(),
                            ui.scope_id().with(("ro_row_hdr", disp_row)),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        selection_event = Some(SelectionEvent::SelectRow(disp_row));
                    }
                });

                for (disp_col, &orig_col) in visible_cols.iter().enumerate() {
                    row.col(|ui| {
                        let Some(val) = rs.get(orig_row, orig_col) else {
                            return;
                        };
                        let rect = ui.max_rect();
                        let is_frozen = disp_col < frozen_cols;
                        let is_selected = sel_rect.is_some_and(|(r0, r1, c0, c1)| {
                            disp_row >= r0 && disp_row <= r1 && disp_col >= c0 && disp_col <= c1
                        });
                        let is_active_match = active_match_cell == Some((disp_row, disp_col));
                        let is_match = is_active_match
                            || (!state.grid_view.search_query.is_empty()
                                && search_matches.binary_search(&(disp_row, disp_col)).is_ok());

                        if is_active_match {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                Color32::from_rgba_unmultiplied(255, 165, 0, 120),
                            );
                        } else if is_match {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                Color32::from_rgba_unmultiplied(255, 230, 80, 95),
                            );
                        } else if is_selected {
                            ui.painter().rect_filled(rect, 0.0, theme.grid_selected_bg);
                        } else if is_frozen {
                            ui.painter().rect_filled(
                                rect,
                                0.0,
                                Color32::from_rgba_unmultiplied(60, 130, 220, 16),
                            );
                        }
                        if is_selected {
                            ui.painter().rect_stroke(
                                rect.shrink(0.5),
                                0.0,
                                Stroke::new(1.5_f32, Color32::from_rgb(45, 125, 225)),
                                StrokeKind::Inside,
                            );
                        }
                        if frozen_cols > 0 && disp_col + 1 == frozen_cols {
                            ui.painter().line_segment(
                                [rect.right_top(), rect.right_bottom()],
                                Stroke::new(2.0_f32, Color32::from_rgb(56, 132, 244)),
                            );
                        }

                        val.write_display_into_with_date_format(&mut cell_buf, &date_format);
                        let shown = if show_invis && !val.is_null() {
                            visualize_invisibles(&cell_buf)
                        } else {
                            cell_buf.clone()
                        };
                        let rich = if val.is_null() {
                            RichText::new(&shown).italics().color(theme.null_fg)
                        } else {
                            RichText::new(&shown)
                        };

                        if val.is_numeric() {
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.add(egui::Label::new(rich).selectable(false));
                            });
                        } else {
                            ui.add(egui::Label::new(rich).selectable(false));
                        }

                        let resp = ui.interact(
                            rect,
                            ui.scope_id().with(("grid_cell", disp_row, disp_col)),
                            Sense::click_and_drag(),
                        );
                        if primary_pressed && resp.hovered() {
                            selection_event = Some(SelectionEvent::StartCell(disp_row, disp_col));
                        } else if state.grid_selecting
                            && primary_down
                            && pointer_pos
                                .is_some_and(|p| rect.contains(p) && ui.clip_rect().contains(p))
                        {
                            selection_event = Some(SelectionEvent::DragHover(disp_row, disp_col));
                        }
                        if resp.secondary_clicked() {
                            selection_event = Some(SelectionEvent::RightClick(disp_row, disp_col));
                        }
                        resp.context_menu(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            let cell_rect = CellRect::from_tuple(
                                sel_rect.unwrap_or((disp_row, disp_row, disp_col, disp_col)),
                            );
                            for &(label, format) in &COPY_RANGE_OPTIONS {
                                if ui.button(label).clicked() {
                                    copy_text = Some(copy_readonly_view_range(
                                        rs,
                                        &filtered_rows,
                                        &visible_cols,
                                        cell_rect,
                                        format,
                                    ));
                                    ui.close();
                                }
                            }
                            if ui.button("選択範囲を IN (...) 句コピー").clicked() {
                                let vals = collect_readonly_view_cells(
                                    rs,
                                    &filtered_rows,
                                    &visible_cols,
                                    cell_rect,
                                );
                                copy_text = Some(export_in_clause(vals, dialect));
                                notice =
                                    Some("選択範囲を IN (...) 句でコピーしました。".to_string());
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("この行を TSV コピー").clicked() {
                                let row_rect = CellRect {
                                    r0: disp_row,
                                    r1: disp_row,
                                    c0: 0,
                                    c1: visible_cols.len().saturating_sub(1),
                                };
                                copy_text = Some(copy_readonly_view_range(
                                    rs,
                                    &filtered_rows,
                                    &visible_cols,
                                    row_rect,
                                    CopyFormat {
                                        is_csv: false,
                                        with_header: false,
                                    },
                                ));
                                notice = Some("この行を TSV コピーしました。".to_string());
                                ui.close();
                            }
                        });
                    });
                }
            });
        });

    // エディタにフォーカスが無い状態で Ctrl+C された場合、選択矩形を TSV コピーする
    if !ui.ctx().egui_wants_keyboard_input()
        && let Some(bounds) = sel_rect
    {
        let copy_pressed = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        if copy_pressed {
            copy_text = Some(copy_readonly_view_range(
                rs,
                &filtered_rows,
                &visible_cols,
                CellRect::from_tuple(bounds),
                COPY_RANGE_OPTIONS[0].1,
            ));
        }
    }

    // 詳細エクスポート（文字コード・囲み文字指定）モーダル
    if state.grid_view.custom_export_open {
        let mut opts = state.grid_view.custom_export_options.clone();
        let mut open = state.grid_view.custom_export_open;
        if let Some(msg) = render_custom_export_dialog(
            ui.ctx(),
            &mut open,
            &mut opts,
            "query_result.csv",
            &rs.columns,
            || {
                (0..rs.row_count)
                    .map(|r| {
                        (0..col_count)
                            .map(|c| rs.get(r, c).cloned().unwrap_or(CellValue::Null))
                            .collect()
                    })
                    .collect()
            },
        ) {
            notice = Some(msg);
        }
        state.grid_view.custom_export_open = open;
        state.grid_view.custom_export_options = opts;
    }

    if let Some((col_idx, mode)) = toggle_sort_col {
        match mode {
            Some(asc) => {
                state.grid_view.sort_col = Some(col_idx);
                state.grid_view.sort_ascending = asc;
            }
            None => {
                state.grid_view.sort_col = None;
            }
        }
    }
    if let Some(col_idx) = autofit_col {
        let w = compute_readonly_col_width(rs, col_idx, &date_format);
        state.grid_view.col_widths.insert(col_idx, w);
        state.grid_view.layout_version = state.grid_view.layout_version.wrapping_add(1);
    }
    if let Some(col_idx) = hide_col {
        state.grid_view.hidden_cols.insert(col_idx);
        state.grid_view.layout_version = state.grid_view.layout_version.wrapping_add(1);
    }
    if let Some(f) = freeze_up_to {
        state.grid_view.frozen_cols = f;
    }

    if let Some(ev) = selection_event {
        apply_selection_event(
            &mut state.selection_anchor,
            &mut state.selected_cell,
            &mut state.grid_selecting,
            disp_row_count,
            disp_col_count,
            shift_held,
            ev,
        );
    }
    if let Some(txt) = copy_text {
        ui.ctx().copy_text(txt);
    }
    if let Some(n) = notice {
        state.status_notice = Some(n);
    }
}

/// 読み取り専用結果グリッドの上部ツールバーを描画する。
fn render_readonly_toolbar(
    ui: &mut Ui,
    ctx: &ReadonlyToolbarCtx<'_>,
    view: &mut GridViewState,
    selected_cell: Option<(usize, usize)>,
    actions: &mut Vec<AppAction>,
    notice: &mut Option<String>,
) {
    let rs = ctx.rs;
    ui.horizontal_wrapped(|ui| {
        let more_text = if rs.has_more {
            "（未取得あり）"
        } else {
            ""
        };
        let count_text = if ctx.filtered_len != rs.row_count {
            format!(
                "表示 {} / 全 {} 行 × {} 列{} | {} ms",
                ctx.filtered_len,
                rs.row_count,
                ctx.visible_cols.len(),
                more_text,
                rs.elapsed_ms
            )
        } else {
            format!(
                "{} 行 × {} 列{} | {} ms",
                rs.row_count,
                ctx.visible_cols.len(),
                more_text,
                rs.elapsed_ms
            )
        };
        ui.label(RichText::new(count_text).strong());

        // 単一テーブル SELECT 結果なら直接「編集モードで開く」導線（線画鉛筆アイコンボタン）を表示する
        if let Some(src_sql) = rs.source_sql.as_deref()
            && let Some(target) = extract_single_table_select(src_sql)
            && ctx.has_profile
            && icon_button_pencil(
                ui,
                false,
                !ctx.busy,
                &format!(
                    "編集モードで開く：テーブル「{}」を直接編集グリッド (OSqlGrid) で開きます",
                    target.table
                ),
            )
            .clicked()
        {
            let owner = target
                .owner
                .unwrap_or_else(|| ctx.selected_owner.to_string());
            actions.push(AppAction::LoadTableForEdit {
                owner,
                table_name: target.table,
                where_clause: target.where_clause,
                order_by: target.order_by,
            });
        }

        if rs.has_more
            && let Some(src_sql) = rs.source_sql.clone()
        {
            if ui.button("+ さらに 1,000 行").clicked() && !ctx.busy {
                actions.push(AppAction::FetchMore {
                    sql: src_sql.clone(),
                    offset: rs.row_count,
                    limit: ctx.fetch_limit,
                });
            }
            if ui.button("全件取得").clicked() && !ctx.busy {
                actions.push(AppAction::FetchMore {
                    sql: src_sql,
                    offset: rs.row_count,
                    limit: 0,
                });
            }
        }

        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            render_readonly_export_menu(ui, rs, ctx.dialect, view, notice);

            render_grid_view_menu(ui, &rs.columns, view, || {
                auto_fit_readonly_columns(rs, ctx.date_format)
            });

            if icon_button_form_view(
                ui,
                view.transposed_mode,
                "単票ビュー：1 レコードを縦 1 列で閲覧する転置表示モードを切り替えます",
            )
            .clicked()
            {
                view.transposed_mode = !view.transposed_mode;
                if let Some((r, _)) = selected_cell {
                    view.transposed_row = r;
                }
            }

            if icon_button_search(ui, view.search_open, "検索 (F3)").clicked() {
                view.search_open = !view.search_open;
            }
        });
    });
}

/// 結果グリッド用：線画の鉛筆（編集モードで開く）アイコンボタンを描画する。
fn icon_button_pencil(ui: &mut Ui, selected: bool, enabled: bool, tooltip: &str) -> egui::Response {
    let size = egui::Vec2::splat(24.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let stroke_color = if !enabled {
        ui.visuals().weak_text_color()
    } else if selected {
        ui.visuals().selection.stroke.color
    } else if resp.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    if selected {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
    } else if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().widgets.hovered.bg_fill);
    }
    let c = rect.center();
    let s = egui::Stroke::new(1.5, stroke_color);
    // 鉛筆本体（斜めの四角形＋ペン先）
    let tip = egui::pos2(c.x - 5.5, c.y + 5.5);
    let p1 = egui::pos2(c.x - 3.5, c.y + 1.5);
    let p2 = egui::pos2(c.x + 2.5, c.y - 4.5);
    let p3 = egui::pos2(c.x + 4.5, c.y - 2.5);
    let p4 = egui::pos2(c.x - 1.5, c.y + 3.5);
    ui.painter().line_segment([tip, p1], s);
    ui.painter().line_segment([p1, p2], s);
    ui.painter().line_segment([p2, p3], s);
    ui.painter().line_segment([p3, p4], s);
    ui.painter().line_segment([p4, tip], s);
    resp.on_hover_text(tooltip)
}

/// 結果グリッド用：線画の単票ビュー（縦リスト）アイコンボタンを描画する。
pub(super) fn icon_button_form_view(ui: &mut Ui, selected: bool, tooltip: &str) -> egui::Response {
    let size = egui::Vec2::splat(24.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let stroke_color = if selected {
        ui.visuals().selection.stroke.color
    } else if resp.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    if selected {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().widgets.hovered.bg_fill);
    }
    let c = rect.center();
    let s = egui::Stroke::new(1.4, stroke_color);
    let box_rect = egui::Rect::from_center_size(c, egui::Vec2::new(12.0, 14.0));
    ui.painter()
        .rect_stroke(box_rect, 2.0, s, egui::StrokeKind::Inside);
    for dy in [-3.0, 0.5, 4.0] {
        ui.painter().line_segment(
            [
                egui::pos2(c.x - 3.5, c.y + dy),
                egui::pos2(c.x + 3.5, c.y + dy),
            ],
            s,
        );
    }
    resp.on_hover_text(tooltip)
}

/// 結果グリッド用：線画の虫眼鏡（検索）アイコンボタンを描画する。
pub(crate) fn icon_button_search(ui: &mut Ui, selected: bool, tooltip: &str) -> egui::Response {
    let size = egui::Vec2::splat(24.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let stroke_color = if selected {
        ui.visuals().selection.stroke.color
    } else if resp.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    if selected {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().widgets.hovered.bg_fill);
    }
    let c = rect.center();
    let s = egui::Stroke::new(1.5, stroke_color);
    let lens_center = egui::pos2(c.x - 1.5, c.y - 1.5);
    ui.painter().circle_stroke(lens_center, 4.5, s);
    ui.painter().line_segment(
        [
            egui::pos2(c.x + 1.8, c.y + 1.8),
            egui::pos2(c.x + 5.8, c.y + 5.8),
        ],
        s,
    );
    resp.on_hover_text(tooltip)
}

/// 読み取り専用結果グリッドの「エクスポート」ドロップダウンメニューを描画する。
fn render_readonly_export_menu(
    ui: &mut Ui,
    rs: &ResultSet,
    dialect: SqlDialect,
    view: &mut GridViewState,
    notice: &mut Option<String>,
) {
    ui.menu_button("エクスポート", |ui| {
        if ui.button("CSV をファイル保存...").clicked() {
            ui.close();
            let content = export_result_csv(rs);
            *notice = save_export_dialog("query_result.csv", "CSV", &["csv"], &content);
        }
        if ui.button("TSV をファイル保存...").clicked() {
            ui.close();
            let content = result_set_to_tsv(rs, true);
            *notice = save_export_dialog("query_result.tsv", "TSV", &["tsv"], &content);
        }
        if ui.button("JSON をファイル保存...").clicked() {
            ui.close();
            let content = export_result_json(rs);
            *notice = save_export_dialog("query_result.json", "JSON", &["json"], &content);
        }
        if ui.button("Markdown テーブルをファイル保存...").clicked() {
            ui.close();
            let content = export_result_markdown(rs);
            *notice = save_export_dialog("query_result.md", "Markdown", &["md"], &content);
        }
        if ui.button("INSERT 文をファイル保存...").clicked() {
            ui.close();
            let content = export_result_insert_sql(rs, "TARGET_TABLE", dialect);
            *notice = save_export_dialog("insert_data.sql", "SQL", &["sql"], &content);
        }
        if ui
            .button("詳細エクスポート (文字コード・囲み文字指定)...")
            .clicked()
        {
            ui.close();
            view.custom_export_open = true;
        }
        ui.separator();
        if ui.button("TSV コピー (全行)").clicked() {
            ui.ctx().copy_text(result_set_to_tsv(rs, true));
            *notice = Some("結果グリッドを TSV 形式でコピーしました。".to_string());
            ui.close();
        }
        if ui.button("CSV コピー (全行)").clicked() {
            ui.ctx().copy_text(export_result_csv(rs));
            *notice = Some("結果グリッドを CSV 形式でコピーしました。".to_string());
            ui.close();
        }
        if ui.button("JSON コピー (全行)").clicked() {
            ui.ctx().copy_text(export_result_json(rs));
            *notice = Some("結果グリッドを JSON 形式でコピーしました。".to_string());
            ui.close();
        }
        if ui.button("Markdown コピー (全行)").clicked() {
            ui.ctx().copy_text(export_result_markdown(rs));
            *notice = Some("結果グリッドを Markdown 形式でコピーしました。".to_string());
            ui.close();
        }
        if ui.button("INSERT 文コピー (全行)").clicked() {
            ui.ctx()
                .copy_text(export_result_insert_sql(rs, "TARGET_TABLE", dialect));
            *notice = Some("全行の INSERT 文をコピーしました。".to_string());
            ui.close();
        }
    });
}

/// インメモリフィルタ・ソート解除・列固定解除バーを描画する。
fn render_readonly_filter_bar(ui: &mut Ui, rs: &ResultSet, view: &mut GridViewState) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("フィルタ:").small());
        ui.add(
            egui::TextEdit::singleline(&mut view.filter_text)
                .desired_width(180.0)
                .hint_text("取得済み行を絞り込み..."),
        );
        if !view.filter_text.is_empty() && ui.small_button("×").clicked() {
            view.filter_text.clear();
        }
        if let Some(sc) = view.sort_col
            && let Some(col) = rs.columns.get(sc)
        {
            let arrow = if view.sort_ascending { "▲" } else { "▼" };
            if ui
                .small_button(format!("ソート: {} {arrow} ×", col.name))
                .clicked()
            {
                view.sort_col = None;
            }
        }
        if view.frozen_cols > 0
            && ui
                .small_button(format!("列固定: 左{}列 ×", view.frozen_cols))
                .clicked()
        {
            view.frozen_cols = 0;
        }
    });
}

/// 読み取り専用結果セットに対し、インメモリフィルタ＆列ソートを適用した元行インデックス一覧を返す。
pub(super) fn compute_readonly_view_rows(
    rs: &ResultSet,
    visible_cols: &[usize],
    filter_text: &str,
    sort_col: Option<usize>,
    sort_ascending: bool,
    date_format: &str,
) -> Vec<usize> {
    let filter_lower = filter_text.trim().to_ascii_lowercase();
    let mut buf = String::with_capacity(64);
    let mut indices: Vec<usize> = (0..rs.row_count)
        .filter(|&r| {
            if filter_lower.is_empty() {
                return true;
            }
            visible_cols.iter().any(|&c| {
                rs.get(r, c).is_some_and(|v| {
                    v.write_display_into_with_date_format(&mut buf, date_format);
                    buf.to_ascii_lowercase().contains(&filter_lower)
                })
            })
        })
        .collect();

    if let Some(sc) = sort_col
        && sc < rs.col_count()
    {
        indices.sort_by(|&a, &b| {
            let va = rs.get(a, sc).unwrap_or(&CellValue::Null);
            let vb = rs.get(b, sc).unwrap_or(&CellValue::Null);
            match (va, vb) {
                (CellValue::Null, CellValue::Null) => Ordering::Equal,
                (CellValue::Null, _) => Ordering::Greater,
                (_, CellValue::Null) => Ordering::Less,
                _ => {
                    let ord = compare_non_null_cell_values(va, vb);
                    if sort_ascending { ord } else { ord.reverse() }
                }
            }
        });
    }
    indices
}

/// 非 NULL セルの型カテゴリランクを返す（動的型混在時の全順序・推移律保証用）。
fn cell_sort_rank(v: &CellValue) -> u8 {
    match v {
        CellValue::Int(_) | CellValue::Float(_) => 0,
        CellValue::Decimal(_) => 1,
        CellValue::Bool(_) => 2,
        CellValue::Null | CellValue::Text(_) | CellValue::DateTime(_) | CellValue::Bytes(_) => 3,
    }
}

/// `i64` と `f64` を精度落ちなく厳密比較する（`f64::total_cmp` と推移律を保つ）。
fn compare_i64_f64(i: i64, f: f64) -> Ordering {
    if f.is_nan() {
        return if f.is_sign_negative() {
            Ordering::Greater
        } else {
            Ordering::Less
        };
    }
    const MIN_I64_F64: f64 = -9_223_372_036_854_775_808.0; // -2^63 (exact)
    const MAX_I64_EXCL_F64: f64 = 9_223_372_036_854_775_808.0; // 2^63 (exact)
    if f < MIN_I64_F64 {
        return Ordering::Greater;
    }
    if f >= MAX_I64_EXCL_F64 {
        return Ordering::Less;
    }
    let trunc = f.trunc() as i64;
    i.cmp(&trunc).then_with(|| {
        if f == 0.0 && f.is_sign_negative() {
            Ordering::Greater
        } else {
            let frac = f.fract();
            if frac == 0.0 {
                Ordering::Equal
            } else {
                0.0_f64.total_cmp(&frac)
            }
        }
    })
}

/// 2 つの非 NULL [`CellValue`] を推移律・反対称律を満たす全順序で比較する。
fn compare_non_null_cell_values(a: &CellValue, b: &CellValue) -> Ordering {
    let rank_a = cell_sort_rank(a);
    let rank_b = cell_sort_rank(b);
    if rank_a != rank_b {
        return rank_a.cmp(&rank_b);
    }
    match (a, b) {
        (CellValue::Int(x), CellValue::Int(y)) => x.cmp(y),
        (CellValue::Float(x), CellValue::Float(y)) => x.total_cmp(y),
        (CellValue::Int(x), CellValue::Float(y)) => compare_i64_f64(*x, *y),
        (CellValue::Float(x), CellValue::Int(y)) => compare_i64_f64(*y, *x).reverse(),
        (CellValue::Decimal(x), CellValue::Decimal(y)) => {
            match (x.parse::<f64>(), y.parse::<f64>()) {
                (Ok(fx), Ok(fy)) => fx.total_cmp(&fy).then_with(|| x.cmp(y)),
                (Ok(_), Err(_)) => Ordering::Less,
                (Err(_), Ok(_)) => Ordering::Greater,
                (Err(_), Err(_)) => x.cmp(y),
            }
        }
        (CellValue::Bool(x), CellValue::Bool(y)) => x.cmp(y),
        _ => a.display_str().cmp(&b.display_str()),
    }
}

/// 読み取り専用グリッドで検索クエリに一致する `(disp_row, disp_col)` 一覧を昇順で返す。
pub(super) fn find_readonly_search_matches(
    rs: &ResultSet,
    filtered_rows: &[usize],
    visible_cols: &[usize],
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
    for (disp_r, &orig_r) in filtered_rows.iter().enumerate() {
        for (disp_c, &orig_c) in visible_cols.iter().enumerate() {
            if let Some(v) = rs.get(orig_r, orig_c) {
                v.write_display_into_with_date_format(&mut buf, date_format);
                let hit = if case_sensitive {
                    buf.contains(&needle)
                } else {
                    buf.to_ascii_lowercase().contains(&needle)
                };
                if hit {
                    matches.push((disp_r, disp_c));
                }
            }
        }
    }
    matches
}

/// 検索一致リストの現在インデックスを前後へ進め、移動先セル座標を返す。
pub(super) fn advance_search_match(
    matches: &[(usize, usize)],
    current_idx: &mut usize,
    forward: bool,
) -> Option<(usize, usize)> {
    if matches.is_empty() {
        return None;
    }
    let len = matches.len();
    if forward {
        *current_idx = (*current_idx + 1) % len;
    } else {
        *current_idx = if *current_idx == 0 {
            len - 1
        } else {
            (*current_idx - 1) % len
        };
    }
    matches.get(*current_idx).copied()
}

/// 読み取り専用グリッドの指定 1 列の推奨幅を計算する（最大 200 行をサンプリング）。
fn compute_readonly_col_width(rs: &ResultSet, col_idx: usize, date_format: &str) -> f32 {
    let header_chars = rs
        .columns
        .get(col_idx)
        .map(|c| c.name.chars().count())
        .unwrap_or(6);
    let mut max_units = (header_chars as f32) * 8.5 + 26.0;
    let mut buf = String::with_capacity(64);
    for r in 0..rs.row_count.min(200) {
        if let Some(v) = rs.get(r, col_idx) {
            v.write_display_into_with_date_format(&mut buf, date_format);
            max_units = max_units.max(calc_display_units(&buf) + 20.0);
        }
    }
    max_units.clamp(65.0, 460.0)
}

fn auto_fit_readonly_columns(rs: &ResultSet, date_format: &str) -> Vec<(usize, f32)> {
    (0..rs.col_count())
        .map(|c| (c, compute_readonly_col_width(rs, c, date_format)))
        .collect()
}

/// 読み取り専用結果セットの転置表示（単票ビューモード）を描画する。
fn render_readonly_transposed_view(
    ui: &mut Ui,
    ctx: ReadonlyTransposedCtx<'_>,
    view: &mut GridViewState,
    notice: &mut Option<String>,
) {
    if ctx.filtered_rows.is_empty() {
        ui.label("表示するレコードがありません。");
        return;
    }
    view.transposed_row = view.transposed_row.min(ctx.filtered_rows.len() - 1);
    let disp_r = view.transposed_row;
    let orig_r = ctx.filtered_rows[disp_r];

    ui.horizontal(|ui| {
        if ui
            .add_enabled(disp_r > 0, egui::Button::new("◀ 前の行"))
            .clicked()
        {
            view.transposed_row = disp_r.saturating_sub(1);
        }
        ui.label(
            RichText::new(format!(
                "単票ビュー: {} / {} 行目",
                disp_r + 1,
                ctx.filtered_rows.len()
            ))
            .strong(),
        );
        if ui
            .add_enabled(
                disp_r + 1 < ctx.filtered_rows.len(),
                egui::Button::new("次の行 ▶"),
            )
            .clicked()
        {
            view.transposed_row = (disp_r + 1).min(ctx.filtered_rows.len() - 1);
        }
    });
    ui.separator();

    let mut cell_buf = String::with_capacity(64);
    TableBuilder::new(ui)
        .id_salt(("ro_transposed_table", view.layout_version))
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::initial(160.0).at_least(80.0).clip(true))
        .column(Column::initial(95.0).at_least(50.0).clip(true))
        .column(Column::remainder().at_least(120.0).clip(true))
        .column(Column::exact(115.0))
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
            body.rows(24.0, ctx.visible_cols.len(), |mut row| {
                let orig_c = ctx.visible_cols[row.index()];
                let col_meta = &ctx.rs.columns[orig_c];
                let val = ctx.rs.get(orig_r, orig_c).unwrap_or(&CellValue::Null);
                val.write_display_into_with_date_format(&mut cell_buf, ctx.date_format);

                row.col(|ui| {
                    ui.strong(col_meta.name.as_str());
                });
                row.col(|ui| {
                    ui.label(
                        RichText::new(col_meta.data_type.as_str())
                            .small()
                            .color(ctx.theme.null_fg),
                    );
                });
                row.col(|ui| {
                    let rich = if val.is_null() {
                        RichText::new(&cell_buf).italics().color(ctx.theme.null_fg)
                    } else {
                        RichText::new(&cell_buf)
                    };
                    ui.label(rich);
                });
                row.col(|ui| {
                    if ui.small_button("詳細").clicked() {
                        open_lob_editor_readonly(&mut view.lob_editor, col_meta.name.as_str(), val);
                    }
                    if ui.small_button("コピー").clicked() {
                        ui.ctx().copy_text(val.copy_str().into_owned());
                        *notice =
                            Some(format!("カラム「{}」の値をコピーしました。", col_meta.name));
                    }
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ququ_core::ColumnMeta;

    fn make_mixed_rs(values: Vec<CellValue>) -> ResultSet {
        let mut rs = ResultSet::with_columns(vec![ColumnMeta {
            name: "v".into(),
            data_type: "ANY".into(),
            nullable: true,
        }]);
        for v in values {
            rs.push_row(vec![v]);
        }
        rs
    }

    #[test]
    fn mixed_type_sort_keeps_null_last_and_obeys_total_order() {
        let samples = vec![
            CellValue::Null,
            CellValue::Int(2),
            CellValue::Int(10),
            CellValue::Float(5.5),
            CellValue::Float(f64::NAN),
            CellValue::Float(-f64::NAN),
            CellValue::Float(f64::INFINITY),
            CellValue::Float(f64::NEG_INFINITY),
            CellValue::Float(-0.0),
            CellValue::Float(0.0),
            CellValue::Int(0),
            CellValue::Int(i64::MAX),
            CellValue::Int(i64::MAX - 1),
            CellValue::Int(i64::MIN),
            CellValue::Decimal("100.5".into()),
            CellValue::Decimal("20.0".into()),
            CellValue::Bool(true),
            CellValue::Bool(false),
            CellValue::Text("5".into()),
            CellValue::Text("10".into()),
            CellValue::Null,
        ];

        let non_null: Vec<&CellValue> = samples.iter().filter(|v| !v.is_null()).collect();
        // 反対称律および推移律の全組合せ検証
        for &a in &non_null {
            assert_eq!(compare_non_null_cell_values(a, a), Ordering::Equal);
            for &b in &non_null {
                let ab = compare_non_null_cell_values(a, b);
                let ba = compare_non_null_cell_values(b, a);
                assert_eq!(ab, ba.reverse(), "反対称律違反: a={a:?}, b={b:?}");
                for &c in &non_null {
                    let bc = compare_non_null_cell_values(b, c);
                    let ac = compare_non_null_cell_values(a, c);
                    if ab == Ordering::Less && bc == Ordering::Less {
                        assert_eq!(ac, Ordering::Less, "推移律違反: {a:?} < {b:?} < {c:?}");
                    }
                    if ab == Ordering::Equal && bc == Ordering::Equal {
                        assert_eq!(ac, Ordering::Equal, "推移律違反: {a:?} == {b:?} == {c:?}");
                    }
                }
            }
        }

        let rs = make_mixed_rs(samples);
        let vis = vec![0usize];

        let asc = compute_readonly_view_rows(&rs, &vis, "", Some(0), true, "YYYY-MM-DD");
        let desc = compute_readonly_view_rows(&rs, &vis, "", Some(0), false, "YYYY-MM-DD");

        // 昇順・降順のどちらでも末尾 2 行が NULL であること
        for idxs in [&asc, &desc] {
            let n = idxs.len();
            assert!(rs.get(idxs[n - 1], 0).unwrap().is_null());
            assert!(rs.get(idxs[n - 2], 0).unwrap().is_null());
            assert!(
                idxs[..n - 2]
                    .iter()
                    .all(|&r| !rs.get(r, 0).unwrap().is_null())
            );
        }

        // 数値カテゴリ内での昇順順序（2 < 5.5 < 10）と Text カテゴリが後ろにあること
        let pos = |idxs: &[usize], target: &CellValue| {
            idxs.iter()
                .position(|&r| rs.get(r, 0) == Some(target))
                .unwrap()
        };
        assert!(pos(&asc, &CellValue::Int(2)) < pos(&asc, &CellValue::Float(5.5)));
        assert!(pos(&asc, &CellValue::Float(5.5)) < pos(&asc, &CellValue::Int(10)));
        assert!(pos(&asc, &CellValue::Int(10)) < pos(&asc, &CellValue::Text("5".into())));

        // 降順では数値カテゴリ内で 10 > 5.5 > 2
        assert!(pos(&desc, &CellValue::Int(10)) < pos(&desc, &CellValue::Float(5.5)));
        assert!(pos(&desc, &CellValue::Float(5.5)) < pos(&desc, &CellValue::Int(2)));
    }
}
