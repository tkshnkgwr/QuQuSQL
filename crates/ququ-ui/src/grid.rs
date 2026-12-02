//! 仮想スクロール対応の結果グリッドおよびテーブル直接編集 UI モジュール。
//!
//! SQL 実行結果（読み取り専用 `ResultSet`）の表示に加えて、
//! テーブル単位でのセル直接編集・行挿入/複製/削除マーク・Undo/Redo・
//! Excel 互換 TSV コピー＆ペースト・CSV/TSV/INSERT エクスポートを提供する。

use crate::state::{
    AppAction, ConfirmAction, ConfirmModal, GridEditorState, GridViewState, UiState,
};
use crate::theme::AppTheme;
use egui::{Align, Color32, Key, RichText, Sense, Stroke, StrokeKind, Ui};
use egui_extras::{Column, TableBuilder};
use ququ_core::{
    CellValue, ColumnMeta, DisplayRowKind, ExportEncoding, GridEditOp, ParameterizedDml,
    ResultSet, SqlDialect, encode_export_bytes, export_csv, export_csv_with_header,
    export_delimited_with_options, export_in_clause, export_insert_sql, export_json,
    export_markdown, export_tsv, parse_cell_input, parse_tsv,
};
use ququ_sql::{extract_single_table_select, format_dml_preview_script, generate_grid_dml};
use std::cmp::Ordering;
use std::fs;

/// グリッド上のポインタ操作から生成される複数セル範囲選択イベント。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionEvent {
    /// 左ボタン押下で単一セル選択／ドラッグ開始（Shift 押下時はアンカー維持）。
    StartCell(usize, usize),
    /// ドラッグ中に別セル上へポインタが入った際の終点追従。
    DragHover(usize, usize),
    /// 右クリック時（既存の選択範囲外なら単一セルへ切り替え、範囲内なら維持）。
    RightClick(usize, usize),
    /// 行番号 `#` ヘッダクリックによる行全体選択。
    SelectRow(usize),
    /// 列ヘッダクリックによる列全体選択。
    SelectCol(usize),
    /// 左上 `#` クリックによる全セル選択。
    SelectAll,
}

/// 選択始点・終点から昇順の矩形 `(min_row, max_row, min_col, max_col)` を計算する。
fn rect_from_points(
    anchor: Option<(usize, usize)>,
    focus: Option<(usize, usize)>,
) -> Option<(usize, usize, usize, usize)> {
    let f = focus?;
    let a = anchor.unwrap_or(f);
    Some((a.0.min(f.0), a.0.max(f.0), a.1.min(f.1), a.1.max(f.1)))
}

/// 範囲選択イベントを選択状態へ反映する（読み取り専用・編集グリッド共通）。
fn apply_selection_event(
    anchor: &mut Option<(usize, usize)>,
    focus: &mut Option<(usize, usize)>,
    is_selecting: &mut bool,
    row_count: usize,
    col_count: usize,
    shift_held: bool,
    event: SelectionEvent,
) {
    match event {
        SelectionEvent::StartCell(r, c) => {
            if shift_held && anchor.is_some() {
                *focus = Some((r, c));
            } else {
                *anchor = Some((r, c));
                *focus = Some((r, c));
            }
            *is_selecting = true;
        }
        SelectionEvent::DragHover(r, c) => {
            *focus = Some((r, c));
        }
        SelectionEvent::RightClick(r, c) => {
            let inside = rect_from_points(*anchor, *focus)
                .is_some_and(|(r0, r1, c0, c1)| r >= r0 && r <= r1 && c >= c0 && c <= c1);
            if !inside {
                *anchor = Some((r, c));
                *focus = Some((r, c));
            }
        }
        SelectionEvent::SelectRow(r) => {
            if col_count == 0 {
                return;
            }
            if shift_held && let Some(prev) = *anchor {
                *anchor = Some((prev.0, 0));
                *focus = Some((r, col_count - 1));
            } else {
                *anchor = Some((r, 0));
                *focus = Some((r, col_count - 1));
            }
        }
        SelectionEvent::SelectCol(c) => {
            if row_count == 0 {
                return;
            }
            if shift_held && let Some(prev) = *anchor {
                *anchor = Some((0, prev.1));
                *focus = Some((row_count - 1, c));
            } else {
                *anchor = Some((0, c));
                *focus = Some((row_count - 1, c));
            }
        }
        SelectionEvent::SelectAll => {
            if row_count > 0 && col_count > 0 {
                *anchor = Some((0, 0));
                *focus = Some((row_count - 1, col_count - 1));
            }
        }
    }
}

/// 下部ペインのグリッドタブを描画する（テーブル編集中は編集グリッドを優先表示）。
pub fn render_result_grid(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    if state.grid_editor.is_some() {
        render_grid_editor(ui, state, theme, actions);
    } else {
        render_readonly_result_grid(ui, state, theme, actions);
    }
}

/// 通常の SQL 実行結果（読み取り専用 ResultSet）グリッドを描画する。
fn render_readonly_result_grid(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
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
    let dialect = active_dialect(state);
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
        &state.config.date_format,
    );

    // 1. 上部バー（件数・編集モード移行・追加フェッチ・表示・エクスポート）
    ui.horizontal_wrapped(|ui| {
        let more_text = if rs.has_more { "（未取得あり）" } else { "" };
        let count_text = if filtered_rows.len() != rs.row_count {
            format!(
                "表示 {} / 全 {} 行 × {} 列{} | {} ms",
                filtered_rows.len(),
                rs.row_count,
                visible_cols.len(),
                more_text,
                rs.elapsed_ms
            )
        } else {
            format!(
                "{} 行 × {} 列{} | {} ms",
                rs.row_count,
                visible_cols.len(),
                more_text,
                rs.elapsed_ms
            )
        };
        ui.label(RichText::new(count_text).strong());

        // 単一テーブル SELECT 結果なら直接「編集モードで開く」導線を表示する
        if let Some(src_sql) = rs.source_sql.as_deref()
            && let Some(target) = extract_single_table_select(src_sql)
            && state.active_profile.is_some()
        {
            if ui
                .add_enabled(!state.busy, egui::Button::new("✏ 編集モードで開く"))
                .on_hover_text(format!(
                    "テーブル「{}」を直接編集グリッド (OSqlGrid) で開きます",
                    target.table
                ))
                .clicked()
            {
                let owner = target
                    .owner
                    .unwrap_or_else(|| state.selected_owner.clone());
                actions.push(AppAction::LoadTableForEdit {
                    owner,
                    table_name: target.table,
                    where_clause: target.where_clause,
                    order_by: target.order_by,
                });
            }
        }

        if rs.has_more
            && let Some(src_sql) = rs.source_sql.clone()
        {
            if ui.button("+ さらに 1,000 行").clicked() && !state.busy {
                actions.push(AppAction::FetchMore {
                    sql: src_sql.clone(),
                    offset: rs.row_count,
                    limit: state.config.default_fetch_limit,
                });
            }
            if ui.button("全件取得").clicked() && !state.busy {
                actions.push(AppAction::FetchMore {
                    sql: src_sql,
                    offset: rs.row_count,
                    limit: 0,
                });
            }
        }

        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.menu_button("エクスポート", |ui| {
                if ui.button("CSV をファイル保存...").clicked() {
                    ui.close_menu();
                    let content = export_result_csv(rs);
                    notice = save_export_dialog("query_result.csv", "CSV", &["csv"], &content);
                }
                if ui.button("TSV をファイル保存...").clicked() {
                    ui.close_menu();
                    let content = result_set_to_tsv(rs, true);
                    notice = save_export_dialog("query_result.tsv", "TSV", &["tsv"], &content);
                }
                if ui.button("JSON をファイル保存...").clicked() {
                    ui.close_menu();
                    let content = export_result_json(rs);
                    notice = save_export_dialog("query_result.json", "JSON", &["json"], &content);
                }
                if ui.button("Markdown テーブルをファイル保存...").clicked() {
                    ui.close_menu();
                    let content = export_result_markdown(rs);
                    notice = save_export_dialog("query_result.md", "Markdown", &["md"], &content);
                }
                if ui.button("INSERT 文をファイル保存...").clicked() {
                    ui.close_menu();
                    let content = export_result_insert_sql(rs, "TARGET_TABLE", dialect);
                    notice = save_export_dialog("insert_data.sql", "SQL", &["sql"], &content);
                }
                if ui.button("詳細エクスポート (文字コード・囲み文字指定)...").clicked() {
                    ui.close_menu();
                    state.grid_view.custom_export_open = true;
                }
                ui.separator();
                if ui.button("TSV コピー (全行)").clicked() {
                    ui.ctx().copy_text(result_set_to_tsv(rs, true));
                    notice = Some("結果グリッドを TSV 形式でコピーしました。".to_string());
                    ui.close_menu();
                }
                if ui.button("CSV コピー (全行)").clicked() {
                    ui.ctx().copy_text(export_result_csv(rs));
                    notice = Some("結果グリッドを CSV 形式でコピーしました。".to_string());
                    ui.close_menu();
                }
                if ui.button("JSON コピー (全行)").clicked() {
                    ui.ctx().copy_text(export_result_json(rs));
                    notice = Some("結果グリッドを JSON 形式でコピーしました。".to_string());
                    ui.close_menu();
                }
                if ui.button("Markdown コピー (全行)").clicked() {
                    ui.ctx().copy_text(export_result_markdown(rs));
                    notice = Some("結果グリッドを Markdown 形式でコピーしました。".to_string());
                    ui.close_menu();
                }
                if ui.button("INSERT 文コピー (全行)").clicked() {
                    ui.ctx()
                        .copy_text(export_result_insert_sql(rs, "TARGET_TABLE", dialect));
                    notice = Some("全行の INSERT 文をコピーしました。".to_string());
                    ui.close_menu();
                }
            });

            render_grid_view_menu(ui, &rs.columns, &mut state.grid_view, || {
                auto_fit_readonly_columns(rs, &state.config.date_format)
            });

            if ui
                .selectable_label(state.grid_view.transposed_mode, "📋 単票ビュー")
                .on_hover_text("1 レコードを縦 1 列で閲覧する転置表示モードを切り替えます")
                .clicked()
            {
                state.grid_view.transposed_mode = !state.grid_view.transposed_mode;
                if let Some((r, _)) = state.selected_cell {
                    state.grid_view.transposed_row = r;
                }
            }

            if ui
                .selectable_label(state.grid_view.search_open, "🔍 検索(F3)")
                .clicked()
            {
                state.grid_view.search_open = !state.grid_view.search_open;
            }
        });
    });

    // 2. インメモリフィルタ・ソート状態・グリッド内検索バー
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("フィルタ:").small());
        ui.add(
            egui::TextEdit::singleline(&mut state.grid_view.filter_text)
                .desired_width(180.0)
                .hint_text("取得済み行を絞り込み..."),
        );
        if !state.grid_view.filter_text.is_empty() && ui.small_button("×").clicked() {
            state.grid_view.filter_text.clear();
        }
        if let Some(sc) = state.grid_view.sort_col
            && let Some(col) = rs.columns.get(sc)
        {
            let arrow = if state.grid_view.sort_ascending {
                "▲"
            } else {
                "▼"
            };
            if ui
                .small_button(format!("ソート: {} {arrow} ×", col.name))
                .clicked()
            {
                state.grid_view.sort_col = None;
            }
        }
        if state.grid_view.frozen_cols > 0
            && ui
                .small_button(format!("列固定: 左{}列 ×", state.grid_view.frozen_cols))
                .clicked()
        {
            state.grid_view.frozen_cols = 0;
        }
    });

    // グリッド内検索の一致セル一覧を計算
    let search_matches = if !state.grid_view.search_query.is_empty() {
        find_readonly_search_matches(
            rs,
            &filtered_rows,
            &visible_cols,
            &state.grid_view.search_query,
            state.grid_view.search_case_sensitive,
            &state.config.date_format,
        )
    } else {
        Vec::new()
    };

    if state.grid_view.search_open {
        let mut jump_dir: Option<bool> = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("グリッド検索:").small());
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.grid_view.search_query)
                    .desired_width(180.0)
                    .hint_text("セル内を検索..."),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                jump_dir = Some(true);
            }
            if ui.small_button("▲ 前へ (Shift+F3)").clicked() {
                jump_dir = Some(false);
            }
            if ui.small_button("▼ 次へ (F3)").clicked() {
                jump_dir = Some(true);
            }
            ui.checkbox(&mut state.grid_view.search_case_sensitive, "大小区別");
            if !state.grid_view.search_query.is_empty() {
                let msg = if search_matches.is_empty() {
                    "0 件".to_string()
                } else {
                    let cur = (state.grid_view.search_current_idx % search_matches.len()) + 1;
                    format!("{cur} / {} 件", search_matches.len())
                };
                ui.label(RichText::new(msg).small().color(Color32::GRAY));
            }
        });
        if let Some(forward) = jump_dir
            && let Some((r, c)) = advance_search_match(
                &search_matches,
                &mut state.grid_view.search_current_idx,
                forward,
            )
        {
            state.selection_anchor = Some((r, c));
            state.selected_cell = Some((r, c));
        }
    }

    ui.separator();

    if visible_cols.is_empty() {
        ui.label("表示する列がありません（「表示」メニューから列を再表示できます）。");
        if let Some(n) = notice {
            state.status_notice = Some(n);
        }
        return;
    }

    let disp_row_count = filtered_rows.len();
    let disp_col_count = visible_cols.len();

    // 転置表示（単票ビューモード）が有効な場合は縦 1 列表示へ切り替え
    if state.grid_view.transposed_mode {
        render_readonly_transposed_view(
            ui,
            rs,
            &filtered_rows,
            &visible_cols,
            &mut state.grid_view,
            &state.config.date_format,
            theme,
            &mut notice,
        );
        if state.grid_view.lob_editor.open {
            let _ = render_lob_editor_dialog(ui.ctx(), &mut state.grid_view.lob_editor, &mut notice);
        }
        if let Some(n) = notice {
            state.status_notice = Some(n);
        }
        return;
    }

    // キーボード操作（矢印 / Ctrl+矢印 / Shift+矢印 / Tab / Enter / Home / End / F3 / Shift+F3 / Ctrl+C）
    let mut copy_text: Option<String> = None;
    if !ui.ctx().wants_keyboard_input() && state.confirm_modal.is_none() {
        let (f3_pressed, shift_for_f3) =
            ui.input(|i| (i.key_pressed(Key::F3), i.modifiers.shift));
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
    let date_format = state.config.date_format.clone();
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
                        ui.id().with("ro_header_all"),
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
                            ui.id().with(("ro_col_hdr", orig_col)),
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
                            ui.close_menu();
                        }
                        if ui.button("降順でソート (▼)").clicked() {
                            toggle_sort_col = Some((orig_col, Some(false)));
                            ui.close_menu();
                        }
                        if state.grid_view.sort_col.is_some()
                            && ui.button("ソートを解除").clicked()
                        {
                            toggle_sort_col = Some((orig_col, None));
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("この列の幅を自動調整").clicked() {
                            autofit_col = Some(orig_col);
                            ui.close_menu();
                        }
                        if ui.button("この列まで固定 (Freeze)").clicked() {
                            freeze_up_to = Some(disp_col + 1);
                            ui.close_menu();
                        }
                        if frozen_cols > 0 && ui.button("列固定を解除").clicked() {
                            freeze_up_to = Some(0);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("この列を非表示").clicked() {
                            hide_col = Some(orig_col);
                            ui.close_menu();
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
                            ui.id().with(("ro_row_hdr", disp_row)),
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
                            ui.id().with(("grid_cell", disp_row, disp_col)),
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
                            let (r0, r1, c0, c1) =
                                sel_rect.unwrap_or((disp_row, disp_row, disp_col, disp_col));
                            if ui.button("選択範囲を TSV コピー").clicked() {
                                copy_text = Some(copy_readonly_view_range(
                                    rs,
                                    &filtered_rows,
                                    &visible_cols,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                    false,
                                    false,
                                ));
                                ui.close_menu();
                            }
                            if ui.button("選択範囲を TSV コピー (カラム名付き)").clicked() {
                                copy_text = Some(copy_readonly_view_range(
                                    rs,
                                    &filtered_rows,
                                    &visible_cols,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                    false,
                                    true,
                                ));
                                ui.close_menu();
                            }
                            if ui.button("選択範囲を CSV コピー").clicked() {
                                copy_text = Some(copy_readonly_view_range(
                                    rs,
                                    &filtered_rows,
                                    &visible_cols,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                    true,
                                    false,
                                ));
                                ui.close_menu();
                            }
                            if ui.button("選択範囲を CSV コピー (カラム名付き)").clicked() {
                                copy_text = Some(copy_readonly_view_range(
                                    rs,
                                    &filtered_rows,
                                    &visible_cols,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                    true,
                                    true,
                                ));
                                ui.close_menu();
                            }
                            if ui.button("選択範囲を IN (...) 句コピー").clicked() {
                                let vals = collect_readonly_view_cells(
                                    rs,
                                    &filtered_rows,
                                    &visible_cols,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                );
                                copy_text = Some(export_in_clause(vals, dialect));
                                notice = Some("選択範囲を IN (...) 句でコピーしました。".to_string());
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("この行を TSV コピー").clicked() {
                                let line = visible_cols
                                    .iter()
                                    .map(|&c| {
                                        rs.get(orig_row, c)
                                            .map(|v| v.copy_str().into_owned())
                                            .unwrap_or_default()
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\t");
                                copy_text = Some(line);
                                ui.close_menu();
                            }
                        });
                    });
                }
            });
        });

    // エディタにフォーカスが無い状態で Ctrl+C された場合、選択矩形を TSV コピーする
    if !ui.ctx().wants_keyboard_input()
        && let Some((r0, r1, c0, c1)) = sel_rect
    {
        let copy_pressed = ui.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Copy))
        });
        if copy_pressed {
            copy_text = Some(copy_readonly_view_range(
                rs,
                &filtered_rows,
                &visible_cols,
                r0,
                r1,
                c0,
                c1,
                false,
                false,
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
        let w = compute_readonly_col_width(rs, col_idx, &state.config.date_format);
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

/// テーブル直接編集モードのツールバー・WHERE/ORDER BY バー・仮想テーブルを描画する。
fn render_grid_editor(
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

    let selected_focus = ge.selection_focus;
    let selected_logical_row = selected_focus.and_then(|(disp_r, _)| {
        display_rows.get(disp_r).map(|k| match *k {
            DisplayRowKind::Existing { logical_row, .. }
            | DisplayRowKind::Inserted { logical_row } => logical_row,
        })
    });
    let selected_is_deleted =
        selected_logical_row.is_some_and(|lr| ge.patch.is_row_deleted(lr));

    // 1. テーブル編集アクションツールバー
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
            .color(theme.null_fg),
        );

        if state.read_only_session {
            ui.label(
                RichText::new("[読み取り専用]")
                    .small()
                    .strong()
                    .color(Color32::from_rgb(200, 60, 40)),
            );
        } else if !table_has_keys {
            ui.label(
                RichText::new("[ROWIDなし・閲覧のみ]")
                    .small()
                    .strong()
                    .color(Color32::from_rgb(191, 100, 0)),
            );
        }

        ui.separator();

        if ui
            .add_enabled(can_write_grid, egui::Button::new("+ 行追加"))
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
                can_write_grid && selected_logical_row.is_some(),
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
                can_write_grid && selected_logical_row.is_some(),
                egui::Button::new(del_label),
            )
            .clicked()
            && let Some(lr) = selected_logical_row
        {
            ge.editing_cell = None;
            ge.patch.toggle_delete_row(&ge.table, lr);
        }

        if ui
            .add_enabled(can_write_grid, egui::Button::new("空行削除"))
            .on_hover_text("全列が空（NULL または空文字）の行を一括削除します")
            .clicked()
        {
            ge.editing_cell = None;
            let removed = delete_empty_rows(&mut ge);
            notice = Some(if removed > 0 {
                format!("{removed} 件の空行を削除しました。")
            } else {
                "削除対象の空行はありません。".to_string()
            });
        }

        if ui
            .add_enabled(
                can_write_grid && ge.patch.can_undo(),
                egui::Button::new("Undo"),
            )
            .clicked()
        {
            ge.editing_cell = None;
            ge.patch.undo(&ge.table);
        }

        if ui
            .add_enabled(
                can_write_grid && ge.patch.can_redo(),
                egui::Button::new("Redo"),
            )
            .clicked()
        {
            ge.editing_cell = None;
            ge.patch.redo(&ge.table);
        }

        if ui
            .add_enabled(
                ge.patch.has_changes() && !state.busy,
                egui::Button::new("変更破棄"),
            )
            .clicked()
        {
            ge.editing_cell = None;
            ge.patch.clear();
            notice = Some("未反映のグリッド変更を破棄しました。".to_string());
        }

        let has_changes = ge.patch.has_changes();
        let apply_text = if has_changes && can_write_grid {
            RichText::new("反映 (Apply)...").strong().color(Color32::WHITE)
        } else {
            RichText::new("反映 (Apply)...")
        };
        let mut apply_btn = egui::Button::new(apply_text);
        if has_changes && can_write_grid {
            apply_btn = apply_btn.fill(Color32::from_rgb(16, 124, 65));
        }
        if ui
            .add_enabled(has_changes && can_write_grid, apply_btn)
            .clicked()
        {
            ge.editing_cell = None;
            match generate_grid_dml(&ge.table, &ge.patch) {
                Ok(dmls) if !dmls.is_empty() => {
                    pending_confirm = Some(build_apply_confirm_modal(state.is_production(), &ge, dmls));
                }
                Ok(_) => {
                    notice = Some("反映対象の差分はありません。".to_string());
                }
                Err(err) => {
                    state.push_log("グリッド DML 生成".to_string(), err.clone(), true, None);
                    notice = Some(err);
                }
            }
        }

        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.button("閉じる").clicked() {
                keep_editor = false;
            }
            ui.menu_button("エクスポート", |ui| {
                let current_rows = collect_active_rows(&ge);
                if ui.button("CSV をファイル保存...").clicked() {
                    ui.close_menu();
                    let content = export_grid_csv(&ge.table.columns, &current_rows);
                    let default_name = format!("{}.csv", ge.table.table_name);
                    notice = save_export_dialog(&default_name, "CSV", &["csv"], &content);
                }
                if ui.button("TSV をファイル保存...").clicked() {
                    ui.close_menu();
                    let content = export_grid_tsv(&ge.table.columns, &current_rows, true);
                    let default_name = format!("{}.tsv", ge.table.table_name);
                    notice = save_export_dialog(&default_name, "TSV", &["tsv"], &content);
                }
                if ui.button("JSON をファイル保存...").clicked() {
                    ui.close_menu();
                    let content = export_grid_json(&ge.table.columns, &current_rows);
                    let default_name = format!("{}.json", ge.table.table_name);
                    notice = save_export_dialog(&default_name, "JSON", &["json"], &content);
                }
                if ui.button("Markdown テーブルをファイル保存...").clicked() {
                    ui.close_menu();
                    let content = export_grid_markdown(&ge.table.columns, &current_rows);
                    let default_name = format!("{}.md", ge.table.table_name);
                    notice = save_export_dialog(&default_name, "Markdown", &["md"], &content);
                }
                if ui.button("INSERT 文をファイル保存...").clicked() {
                    ui.close_menu();
                    let content = export_grid_insert_sql(
                        &ge.table.table_name,
                        &ge.table.columns,
                        &current_rows,
                        ge.table.dialect,
                    );
                    let default_name = format!("{}_insert.sql", ge.table.table_name);
                    notice = save_export_dialog(&default_name, "SQL", &["sql"], &content);
                }
                if ui.button("詳細エクスポート (文字コード・囲み文字指定)...").clicked() {
                    ui.close_menu();
                    state.grid_view.custom_export_open = true;
                }
                ui.separator();
                if ui.button("全行を TSV コピー").clicked() {
                    ui.ctx()
                        .copy_text(export_grid_tsv(&ge.table.columns, &current_rows, true));
                    notice = Some("グリッド内容を TSV 形式でコピーしました。".to_string());
                    ui.close_menu();
                }
                if ui.button("全行を JSON コピー").clicked() {
                    ui.ctx()
                        .copy_text(export_grid_json(&ge.table.columns, &current_rows));
                    notice = Some("グリッド内容を JSON 形式でコピーしました。".to_string());
                    ui.close_menu();
                }
                if ui.button("全行を Markdown コピー").clicked() {
                    ui.ctx()
                        .copy_text(export_grid_markdown(&ge.table.columns, &current_rows));
                    notice = Some("グリッド内容を Markdown 形式でコピーしました。".to_string());
                    ui.close_menu();
                }
                if ui.button("全行を INSERT 文コピー").clicked() {
                    ui.ctx().copy_text(export_grid_insert_sql(
                        &ge.table.table_name,
                        &ge.table.columns,
                        &current_rows,
                        ge.table.dialect,
                    ));
                    notice = Some("全行の INSERT 文をコピーしました。".to_string());
                    ui.close_menu();
                }
            });

            render_grid_view_menu(ui, &ge.table.columns, &mut state.grid_view, || {
                auto_fit_editor_columns(&ge, &display_rows, &state.config.date_format)
            });

            if ui
                .selectable_label(state.grid_view.transposed_mode, "📋 単票ビュー")
                .on_hover_text("1 レコードを縦 1 列で閲覧する転置表示モードを切り替えます")
                .clicked()
            {
                state.grid_view.transposed_mode = !state.grid_view.transposed_mode;
                if let Some((r, _)) = state.selected_cell {
                    state.grid_view.transposed_row = r;
                }
            }

            if ui
                .selectable_label(state.grid_view.search_open, "🔍 検索(F3)")
                .clicked()
            {
                state.grid_view.search_open = !state.grid_view.search_open;
            }
        });
    });

    // 2. WHERE / ORDER BY フィルタバー（履歴保存・復元付き）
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
                        ui.close_menu();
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
                        ui.close_menu();
                    }
                }
            });
        }

        let reload_clicked = ui.add_enabled(!state.busy, egui::Button::new("再読込")).clicked();
        let enter_submitted = (where_resp.lost_focus() || order_resp.lost_focus())
            && ui.input(|i| i.key_pressed(Key::Enter));

        if (reload_clicked || enter_submitted) && !state.busy {
            if ge.patch.has_changes() {
                notice = Some(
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
    let col_count = ge.table.columns.len();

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
            &display_rows,
            &mut state.grid_view,
            can_write_grid,
            &state.config.date_format,
            theme,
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
        let mut jump_dir: Option<bool> = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("グリッド検索:").small());
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.grid_view.search_query)
                    .desired_width(180.0)
                    .hint_text("セル内を検索..."),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                jump_dir = Some(true);
            }
            if ui.small_button("▲ 前へ (Shift+F3)").clicked() {
                jump_dir = Some(false);
            }
            if ui.small_button("▼ 次へ (F3)").clicked() {
                jump_dir = Some(true);
            }
            ui.checkbox(&mut state.grid_view.search_case_sensitive, "大小区別");
            if !state.grid_view.search_query.is_empty() {
                let msg = if ed_search_matches.is_empty() {
                    "0 件".to_string()
                } else {
                    let cur = (state.grid_view.search_current_idx % ed_search_matches.len()) + 1;
                    format!("{cur} / {} 件", ed_search_matches.len())
                };
                ui.label(RichText::new(msg).small().color(Color32::GRAY));
            }
        });
        if let Some(forward) = jump_dir
            && let Some((r, c)) = advance_search_match(
                &ed_search_matches,
                &mut state.grid_view.search_current_idx,
                forward,
            )
        {
            ge.selection_anchor = Some((r, c));
            ge.selection_focus = Some((r, c));
        }
    }

    if !ui.ctx().wants_keyboard_input() && state.confirm_modal.is_none() {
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
            if state.grid_view.search_query.is_empty() {
                state.grid_view.search_open = true;
            } else if let Some((r, c)) = advance_search_match(
                &ed_search_matches,
                &mut state.grid_view.search_current_idx,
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
            display_rows.len(),
            col_count,
        );

        if copy_requested && let Some((r0, r1, c0, c1)) = ge.selected_rect() {
            copy_text = Some(copy_editor_range(
                &ge,
                &display_rows,
                r0,
                r1,
                c0,
                c1,
                false,
                false,
            ));
        }

        if can_write_grid {
            if undo_pressed {
                ge.patch.undo(&ge.table);
            } else if redo_pressed {
                ge.patch.redo(&ge.table);
            } else if f2_pressed && let Some((disp_r, col_c)) = ge.selection_focus {
                start_inline_edit(&mut ge, &display_rows, disp_r, col_c);
            } else if del_pressed && let Some((r0, r1, c0, c1)) = ge.selected_rect() {
                apply_null_to_rect(&mut ge, &display_rows, r0, r1, c0, c1);
            } else if let Some(tsv) = paste_payload
                && let Some((start_r, start_c)) = ge.selection_focus
            {
                let applied_cells = paste_tsv_into_grid(&mut ge, &display_rows, start_r, start_c, &tsv);
                if applied_cells > 0 {
                    notice = Some(format!("{applied_cells} セルへ TSV を貼り付けました。"));
                }
            }
        }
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
                        ui.id().with("ed_header_all"),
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
                        egui::Label::new(
                            RichText::new(format!("{pin}{}{ro}", col.name)).strong(),
                        )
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
                            ui.id().with(("ed_col_hdr", col_idx)),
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
                            ui.close_menu();
                        }
                        if ui.button("この列まで固定 (Freeze)").clicked() {
                            freeze_ed_cols = Some(col_idx + 1);
                            ui.close_menu();
                        }
                        if frozen_cols > 0 && ui.button("列固定を解除").clicked() {
                            freeze_ed_cols = Some(0);
                            ui.close_menu();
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
                    && (is_inserted || (!is_deleted && ge.table.can_edit_existing_row(logical_row)));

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
                            ui.id().with(("ed_row_hdr", disp_row_idx)),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        selection_event = Some(SelectionEvent::SelectRow(disp_row_idx));
                    }
                });

                for col_idx in 0..col_count {
                    row.col(|ui| {
                        let is_modified = !is_inserted && ge.patch.is_cell_modified(logical_row, col_idx);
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
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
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
                            ui.id().with(("grid_edit_cell", disp_row_idx, col_idx)),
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
                                ui.close_menu();
                            }
                            if ui.button("📝 長文 / LOB エディタで開く...").clicked() {
                                ctx_open_lob = Some((logical_row, col_idx, cell_editable));
                                ui.close_menu();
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
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("選択範囲を TSV コピー").clicked() {
                                let (r0, r1, c0, c1) = sel_rect.unwrap_or((
                                    disp_row_idx,
                                    disp_row_idx,
                                    col_idx,
                                    col_idx,
                                ));
                                ctx_copy_range = Some(copy_editor_range(
                                    &ge,
                                    &display_rows,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                    false,
                                    false,
                                ));
                                ui.close_menu();
                            }
                            if ui.button("選択範囲を TSV コピー (カラム名付き)").clicked() {
                                let (r0, r1, c0, c1) = sel_rect.unwrap_or((
                                    disp_row_idx,
                                    disp_row_idx,
                                    col_idx,
                                    col_idx,
                                ));
                                ctx_copy_range = Some(copy_editor_range(
                                    &ge,
                                    &display_rows,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                    false,
                                    true,
                                ));
                                ui.close_menu();
                            }
                            if ui.button("選択範囲を CSV コピー").clicked() {
                                let (r0, r1, c0, c1) = sel_rect.unwrap_or((
                                    disp_row_idx,
                                    disp_row_idx,
                                    col_idx,
                                    col_idx,
                                ));
                                ctx_copy_range = Some(copy_editor_range(
                                    &ge,
                                    &display_rows,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                    true,
                                    false,
                                ));
                                ui.close_menu();
                            }
                            if ui.button("選択範囲を CSV コピー (カラム名付き)").clicked() {
                                let (r0, r1, c0, c1) = sel_rect.unwrap_or((
                                    disp_row_idx,
                                    disp_row_idx,
                                    col_idx,
                                    col_idx,
                                ));
                                ctx_copy_range = Some(copy_editor_range(
                                    &ge,
                                    &display_rows,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                    true,
                                    true,
                                ));
                                ui.close_menu();
                            }
                            if ui.button("選択範囲を IN (...) 句コピー").clicked() {
                                let (r0, r1, c0, c1) = sel_rect.unwrap_or((
                                    disp_row_idx,
                                    disp_row_idx,
                                    col_idx,
                                    col_idx,
                                ));
                                let vals = collect_editor_rect_cells(
                                    &ge,
                                    &display_rows,
                                    r0,
                                    r1,
                                    c0,
                                    c1,
                                );
                                ctx_copy_range = Some(export_in_clause(vals, ge.table.dialect));
                                ui.close_menu();
                            }
                            if can_write_grid {
                                ui.menu_button("選択範囲を一括変換", |ui| {
                                    let rect_bounds = sel_rect.unwrap_or((
                                        disp_row_idx,
                                        disp_row_idx,
                                        col_idx,
                                        col_idx,
                                    ));
                                    if ui.button("大文字に変換 (UPPER)").clicked() {
                                        ctx_transform =
                                            Some((rect_bounds, CellTransform::ToUpper));
                                        ui.close_menu();
                                    }
                                    if ui.button("小文字に変換 (lower)").clicked() {
                                        ctx_transform =
                                            Some((rect_bounds, CellTransform::ToLower));
                                        ui.close_menu();
                                    }
                                    if ui.button("全角 → 半角 (英数・空白)").clicked() {
                                        ctx_transform =
                                            Some((rect_bounds, CellTransform::ToHalfWidth));
                                        ui.close_menu();
                                    }
                                    if ui.button("半角 → 全角 (英数・空白)").clicked() {
                                        ctx_transform =
                                            Some((rect_bounds, CellTransform::ToFullWidth));
                                        ui.close_menu();
                                    }
                                    if ui.button("前後の空白を除去 (Trim)").clicked() {
                                        ctx_transform = Some((rect_bounds, CellTransform::Trim));
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("連番を入力...").clicked() {
                                        ctx_open_seq_dialog = true;
                                        ui.close_menu();
                                    }
                                });
                            }
                            if ui
                                .add_enabled(can_write_grid, egui::Button::new("TSV 貼付ガイド (Ctrl+V)"))
                                .clicked()
                            {
                                ctx_paste = Some((disp_row_idx, col_idx));
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui
                                .add_enabled(can_write_grid, egui::Button::new("この行を複製"))
                                .clicked()
                            {
                                ctx_dup_row = Some(logical_row);
                                ui.close_menu();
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
                                ui.close_menu();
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
    if let Some((r0, r1, c0, c1)) = ctx_set_null {
        apply_null_to_rect(&mut ge, &display_rows, r0, r1, c0, c1);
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
    if let Some(((r0, r1, c0, c1), tf)) = ctx_transform {
        let changed = apply_transform_to_rect(&mut ge, &display_rows, r0, r1, c0, c1, tf);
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
        if let Some((s, st, pf)) =
            render_sequence_dialog(ui.ctx(), &mut open, &mut start_v, &mut step_v, &mut prefix)
            && let Some((r0, r1, c0, c1)) = ge.selected_rect()
        {
            let cnt = apply_sequence_to_rect(&mut ge, &display_rows, r0, r1, c0, c1, s, st, &pf);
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
        notice = Some("セルを選択した状態で Ctrl+V を押すと Excel 形式の TSV を貼り付けできます。".to_string());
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
fn apply_null_to_rect(
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
) {
    let mut ops = Vec::new();
    for disp_r in r0..=r1 {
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
        for col in c0..=c1 {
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

/// アクティブプロファイルから SQL 方言を推定する。
fn active_dialect(state: &UiState) -> SqlDialect {
    match state
        .active_profile
        .as_ref()
        .map(|p| p.db_type)
        .unwrap_or(ququ_core::DbType::Sqlite)
    {
        ququ_core::DbType::Oracle => SqlDialect::Oracle,
        ququ_core::DbType::Sqlite => SqlDialect::Sqlite,
    }
}

/// 選択中のテーブル編集行をプレビュー・エクスポート向けに実体化する（削除マーク行は除外）。
fn collect_active_rows(ge: &GridEditorState) -> Vec<Vec<CellValue>> {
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

fn export_grid_csv(columns: &[ColumnMeta], rows: &[Vec<CellValue>]) -> String {
    export_csv(
        columns,
        rows.iter().map(|r| r.iter().collect::<Vec<_>>()),
    )
}

fn export_grid_tsv(columns: &[ColumnMeta], rows: &[Vec<CellValue>], with_header: bool) -> String {
    export_tsv(
        columns,
        rows.iter().map(|r| r.iter().collect::<Vec<_>>()),
        with_header,
    )
}

fn export_grid_insert_sql(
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

fn export_result_csv(rs: &ResultSet) -> String {
    let cols = rs.col_count();
    let row_refs: Vec<Vec<&CellValue>> = (0..rs.row_count)
        .map(|r| {
            (0..cols)
                .map(|c| rs.get(r, c).unwrap_or(&CellValue::Null))
                .collect()
        })
        .collect();
    export_csv(&rs.columns, row_refs)
}

fn export_result_insert_sql(rs: &ResultSet, table_name: &str, dialect: SqlDialect) -> String {
    let cols = rs.col_count();
    let row_refs: Vec<Vec<&CellValue>> = (0..rs.row_count)
        .map(|r| {
            (0..cols)
                .map(|c| rs.get(r, c).unwrap_or(&CellValue::Null))
                .collect()
        })
        .collect();
    export_insert_sql(table_name, &rs.columns, row_refs, dialect)
}

/// 選択範囲の行・列スライスを指定フォーマット（TSV / CSV、カラム名有無）で文字列化する。
fn format_range_text(
    all_columns: &[ColumnMeta],
    sub_rows: Vec<Vec<&CellValue>>,
    c0: usize,
    c1: usize,
    is_csv: bool,
    with_header: bool,
) -> String {
    let cols_slice: Vec<ColumnMeta> = if with_header {
        (c0..=c1)
            .filter_map(|c| all_columns.get(c).cloned())
            .collect()
    } else {
        Vec::new()
    };
    if is_csv {
        export_csv_with_header(&cols_slice, sub_rows, with_header)
    } else {
        export_tsv(&cols_slice, sub_rows, with_header)
    }
}

/// 編集グリッドの指定矩形範囲を Excel 互換 TSV / CSV 文字列としてコピー用に出力する。
#[allow(clippy::too_many_arguments)]
fn copy_editor_range(
    ge: &GridEditorState,
    display_rows: &[DisplayRowKind],
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
    is_csv: bool,
    with_header: bool,
) -> String {
    let mut sub_rows = Vec::new();
    for disp_r in r0..=r1 {
        let Some(kind) = display_rows.get(disp_r) else {
            continue;
        };
        let lr = match *kind {
            DisplayRowKind::Existing { logical_row, .. }
            | DisplayRowKind::Inserted { logical_row } => logical_row,
        };
        let row_vec: Vec<&CellValue> = (c0..=c1)
            .filter(|&c| c < ge.table.columns.len())
            .map(|c| ge.patch.cell_value(&ge.table, lr, c))
            .collect();
        sub_rows.push(row_vec);
    }
    format_range_text(&ge.table.columns, sub_rows, c0, c1, is_csv, with_header)
}

/// 読み取り専用グリッドの指定矩形範囲を TSV / CSV 文字列としてコピー用に出力する。
#[cfg(test)]
fn copy_readonly_range(
    rs: &ResultSet,
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
    is_csv: bool,
    with_header: bool,
) -> String {
    let mut sub_rows = Vec::new();
    for r in r0..=r1 {
        if r >= rs.row_count {
            break;
        }
        let row_vec: Vec<&CellValue> = (c0..=c1)
            .filter(|&c| c < rs.col_count())
            .map(|c| rs.get(r, c).unwrap_or(&CellValue::Null))
            .collect();
        sub_rows.push(row_vec);
    }
    format_range_text(&rs.columns, sub_rows, c0, c1, is_csv, with_header)
}

/// ファイル保存ダイアログを開いてエクスポート結果を書き込む。
fn save_export_dialog(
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
        Ok(()) => Some(format!("ファイルへエクスポートしました: {}", path.display())),
        Err(e) => Some(format!("ファイル保存に失敗しました: {e}")),
    }
}

/// 結果セットを Excel 互換の TSV（タブ区切り＋必要時ダブルクォートエスケープ）文字列へ変換する。
fn result_set_to_tsv(rs: &ResultSet, with_header: bool) -> String {
    let cols = rs.col_count();
    let row_refs: Vec<Vec<&CellValue>> = (0..rs.row_count)
        .map(|r| {
            (0..cols)
                .map(|c| rs.get(r, c).unwrap_or(&CellValue::Null))
                .collect()
        })
        .collect();
    export_tsv(&rs.columns, row_refs, with_header)
}

fn export_result_json(rs: &ResultSet) -> String {
    let cols = rs.col_count();
    let row_refs: Vec<Vec<&CellValue>> = (0..rs.row_count)
        .map(|r| {
            (0..cols)
                .map(|c| rs.get(r, c).unwrap_or(&CellValue::Null))
                .collect()
        })
        .collect();
    export_json(&rs.columns, row_refs)
}

fn export_result_markdown(rs: &ResultSet) -> String {
    let cols = rs.col_count();
    let row_refs: Vec<Vec<&CellValue>> = (0..rs.row_count)
        .map(|r| {
            (0..cols)
                .map(|c| rs.get(r, c).unwrap_or(&CellValue::Null))
                .collect()
        })
        .collect();
    export_markdown(&rs.columns, row_refs)
}

fn export_grid_json(columns: &[ColumnMeta], rows: &[Vec<CellValue>]) -> String {
    export_json(columns, rows.iter().map(|r| r.iter().collect::<Vec<_>>()))
}

fn export_grid_markdown(columns: &[ColumnMeta], rows: &[Vec<CellValue>]) -> String {
    export_markdown(columns, rows.iter().map(|r| r.iter().collect::<Vec<_>>()))
}

/// 選択セル範囲に対する一括変換種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellTransform {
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

/// セル内テキストの不可視文字（半角スペース・全角スペース・タブ・改行）を可視記号へ置換する。
fn visualize_invisibles(s: &str) -> String {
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
fn apply_string_transform(s: &str, tf: CellTransform) -> String {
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

/// 矢印キー・`Ctrl+矢印`・`Shift+矢印`・`Tab`・`Enter`・`Home`/`End` によるセル移動を処理する。
fn handle_grid_keyboard_nav(
    ui: &Ui,
    anchor: &mut Option<(usize, usize)>,
    focus: &mut Option<(usize, usize)>,
    row_count: usize,
    col_count: usize,
) {
    if row_count == 0 || col_count == 0 {
        return;
    }
    let Some((cur_r, cur_c)) = *focus else {
        return;
    };

    let (up, down, left, right, tab, enter, home, end, shift, ctrl) = ui.input(|i| {
        (
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::ArrowDown),
            i.key_pressed(Key::ArrowLeft),
            i.key_pressed(Key::ArrowRight),
            i.key_pressed(Key::Tab),
            i.key_pressed(Key::Enter),
            i.key_pressed(Key::Home),
            i.key_pressed(Key::End),
            i.modifiers.shift,
            i.modifiers.command,
        )
    });

    let max_r = row_count - 1;
    let max_c = col_count - 1;
    let next = if up {
        Some((if ctrl { 0 } else { cur_r.saturating_sub(1) }, cur_c))
    } else if down {
        Some((if ctrl { max_r } else { (cur_r + 1).min(max_r) }, cur_c))
    } else if left {
        Some((cur_r, if ctrl { 0 } else { cur_c.saturating_sub(1) }))
    } else if right {
        Some((cur_r, if ctrl { max_c } else { (cur_c + 1).min(max_c) }))
    } else if tab {
        if shift {
            if cur_c > 0 {
                Some((cur_r, cur_c - 1))
            } else if cur_r > 0 {
                Some((cur_r - 1, max_c))
            } else {
                Some((0, 0))
            }
        } else if cur_c < max_c {
            Some((cur_r, cur_c + 1))
        } else if cur_r < max_r {
            Some((cur_r + 1, 0))
        } else {
            Some((max_r, max_c))
        }
    } else if enter {
        if shift {
            Some((cur_r.saturating_sub(1), cur_c))
        } else {
            Some(((cur_r + 1).min(max_r), cur_c))
        }
    } else if home {
        Some((if ctrl { 0 } else { cur_r }, 0))
    } else if end {
        Some((if ctrl { max_r } else { cur_r }, max_c))
    } else {
        None
    };

    if let Some((nr, nc)) = next {
        *focus = Some((nr, nc));
        if !shift || tab || enter {
            *anchor = Some((nr, nc));
        }
    }
}

/// 読み取り専用結果セットに対し、インメモリフィルタ＆列ソートを適用した元行インデックス一覧を返す。
fn compute_readonly_view_rows(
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
            let ord = compare_cell_values(va, vb);
            if sort_ascending { ord } else { ord.reverse() }
        });
    }
    indices
}

/// 2 つの [`CellValue`] をソート向けに比較する（NULL は常に末尾側へ寄せる）。
fn compare_cell_values(a: &CellValue, b: &CellValue) -> Ordering {
    match (a, b) {
        (CellValue::Null, CellValue::Null) => Ordering::Equal,
        (CellValue::Null, _) => Ordering::Greater,
        (_, CellValue::Null) => Ordering::Less,
        (CellValue::Int(x), CellValue::Int(y)) => x.cmp(y),
        (CellValue::Float(x), CellValue::Float(y)) => x.total_cmp(y),
        (CellValue::Int(x), CellValue::Float(y)) => (*x as f64).total_cmp(y),
        (CellValue::Float(x), CellValue::Int(y)) => x.total_cmp(&(*y as f64)),
        (CellValue::Decimal(x), CellValue::Decimal(y)) => match (x.parse::<f64>(), y.parse::<f64>())
        {
            (Ok(fx), Ok(fy)) => fx.total_cmp(&fy),
            _ => x.cmp(y),
        },
        _ => a.display_str().cmp(&b.display_str()),
    }
}

/// 読み取り専用グリッドで検索クエリに一致する `(disp_row, disp_col)` 一覧を昇順で返す。
fn find_readonly_search_matches(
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

/// 検索一致リストの現在インデックスを前後へ進め、移動先セル座標を返す。
fn advance_search_match(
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

/// グリッド上部バーの「表示」カスタマイズメニューを描画する。
fn render_grid_view_menu<F>(
    ui: &mut Ui,
    columns: &[ColumnMeta],
    view: &mut GridViewState,
    autofit_all: F,
) where
    F: FnOnce() -> Vec<(usize, f32)>,
{
    ui.menu_button("表示", |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if ui.button("全列幅を自動調整").clicked() {
            for (idx, w) in autofit_all() {
                view.col_widths.insert(idx, w);
            }
            view.layout_version = view.layout_version.wrapping_add(1);
            ui.close_menu();
        }
        if ui.button("列幅をリセット").clicked() {
            view.col_widths.clear();
            view.layout_version = view.layout_version.wrapping_add(1);
            ui.close_menu();
        }
        ui.separator();
        ui.checkbox(&mut view.show_invisible_chars, "不可視文字を表示 (· □ → ↵)");
        ui.separator();
        ui.menu_button(format!("列固定 (現在: 左{}列)", view.frozen_cols), |ui| {
            let max_freeze = columns.len().min(6);
            for n in 0..=max_freeze {
                let label = if n == 0 {
                    "固定なし".to_string()
                } else {
                    format!("左 {n} 列を固定")
                };
                if ui.selectable_label(view.frozen_cols == n, label).clicked() {
                    view.frozen_cols = n;
                    ui.close_menu();
                }
            }
        });
        ui.menu_button("列の表示 / 非表示", |ui| {
            if !view.hidden_cols.is_empty() && ui.button("すべての列を表示").clicked() {
                view.hidden_cols.clear();
                view.layout_version = view.layout_version.wrapping_add(1);
            }
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for (idx, col) in columns.iter().enumerate() {
                    let mut visible = !view.hidden_cols.contains(&idx);
                    if ui.checkbox(&mut visible, col.name.as_str()).changed() {
                        if visible {
                            view.hidden_cols.remove(&idx);
                        } else {
                            view.hidden_cols.insert(idx);
                        }
                        view.layout_version = view.layout_version.wrapping_add(1);
                    }
                }
            });
        });
    });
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
            let units: f32 = buf
                .chars()
                .map(|ch| if ch.is_ascii() { 7.5 } else { 13.5 })
                .sum();
            max_units = max_units.max(units + 20.0);
        }
    }
    max_units.clamp(65.0, 460.0)
}

fn auto_fit_readonly_columns(rs: &ResultSet, date_format: &str) -> Vec<(usize, f32)> {
    (0..rs.col_count())
        .map(|c| (c, compute_readonly_col_width(rs, c, date_format)))
        .collect()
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
        let units: f32 = buf
            .chars()
            .map(|ch| if ch.is_ascii() { 7.5 } else { 13.5 })
            .sum();
        max_units = max_units.max(units + 20.0);
    }
    max_units.clamp(65.0, 460.0)
}

fn auto_fit_editor_columns(
    ge: &GridEditorState,
    display_rows: &[DisplayRowKind],
    date_format: &str,
) -> Vec<(usize, f32)> {
    (0..ge.table.columns.len())
        .map(|c| (c, compute_editor_col_width(ge, display_rows, c, date_format)))
        .collect()
}

/// フィルタ・ソート・非表示列反映後の読み取り専用グリッド選択範囲をコピー用テキストへ変換する。
#[allow(clippy::too_many_arguments)]
fn copy_readonly_view_range(
    rs: &ResultSet,
    filtered_rows: &[usize],
    visible_cols: &[usize],
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
    is_csv: bool,
    with_header: bool,
) -> String {
    let cols_slice: Vec<ColumnMeta> = if with_header {
        (c0..=c1)
            .filter_map(|dc| visible_cols.get(dc).and_then(|&oc| rs.columns.get(oc)).cloned())
            .collect()
    } else {
        Vec::new()
    };
    let mut sub_rows = Vec::new();
    for dr in r0..=r1 {
        let Some(&orig_r) = filtered_rows.get(dr) else {
            break;
        };
        let row_vec: Vec<&CellValue> = (c0..=c1)
            .filter_map(|dc| visible_cols.get(dc))
            .map(|&oc| rs.get(orig_r, oc).unwrap_or(&CellValue::Null))
            .collect();
        sub_rows.push(row_vec);
    }
    if is_csv {
        export_csv_with_header(&cols_slice, sub_rows, with_header)
    } else {
        export_tsv(&cols_slice, sub_rows, with_header)
    }
}

/// フィルタ・ソート後の読み取り専用グリッド選択範囲セル参照一覧を収集する（`IN (...)` 句用）。
fn collect_readonly_view_cells<'a>(
    rs: &'a ResultSet,
    filtered_rows: &[usize],
    visible_cols: &[usize],
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
) -> Vec<&'a CellValue> {
    let mut vals = Vec::new();
    for dr in r0..=r1 {
        let Some(&orig_r) = filtered_rows.get(dr) else {
            break;
        };
        for dc in c0..=c1 {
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
fn collect_editor_rect_cells<'a>(
    ge: &'a GridEditorState,
    display_rows: &[DisplayRowKind],
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
) -> Vec<&'a CellValue> {
    let mut vals = Vec::new();
    for dr in r0..=r1 {
        let Some(kind) = display_rows.get(dr) else {
            continue;
        };
        let lr = match *kind {
            DisplayRowKind::Existing { logical_row, .. }
            | DisplayRowKind::Inserted { logical_row } => logical_row,
        };
        for col in c0..=c1 {
            if col < ge.table.columns.len() {
                vals.push(ge.patch.cell_value(&ge.table, lr, col));
            }
        }
    }
    vals
}

/// 全列が NULL または空文字の行を一括削除（既存行は削除マーク・挿入行は除去）し、削除件数を返す。
fn delete_empty_rows(ge: &mut GridEditorState) -> usize {
    let display_rows = ge.patch.display_rows();
    let col_count = ge.table.columns.len();
    let mut targets = Vec::new();
    for kind in display_rows {
        let (lr, can_del) = match kind {
            DisplayRowKind::Existing {
                logical_row,
                marked_deleted,
            } => (
                logical_row,
                !marked_deleted && ge.table.can_edit_existing_row(logical_row),
            ),
            DisplayRowKind::Inserted { logical_row } => (logical_row, true),
        };
        if !can_del {
            continue;
        }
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
fn apply_transform_to_rect(
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
    tf: CellTransform,
) -> usize {
    let mut ops = Vec::new();
    for disp_r in r0..=r1 {
        let Some(kind) = display_rows.get(disp_r) else {
            continue;
        };
        let (lr, editable) = match *kind {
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
        for col in c0..=c1 {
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
#[allow(clippy::too_many_arguments)]
fn apply_sequence_to_rect(
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    r0: usize,
    r1: usize,
    c0: usize,
    c1: usize,
    start: i64,
    step: i64,
    prefix: &str,
) -> usize {
    let mut ops = Vec::new();
    let mut cur = start;
    for disp_r in r0..=r1 {
        let Some(kind) = display_rows.get(disp_r) else {
            continue;
        };
        let (lr, editable) = match *kind {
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
        for col in c0..=c1 {
            let Some(col_meta) = ge.table.columns.get(col) else {
                continue;
            };
            let old_val = ge.patch.cell_value(&ge.table, lr, col).clone();
            let text = if prefix.is_empty() {
                cur.to_string()
            } else {
                format!("{prefix}{cur}")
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
            cur = cur.saturating_add(step);
        }
    }
    let changed = ops.len();
    ge.patch.apply_batch(&ge.table, ops);
    changed
}

/// 選択範囲への連番入力モーダルを描画する。
fn render_sequence_dialog(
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
    if submitted.is_some() {
        *open = false;
    } else if !keep_open {
        *open = false;
    }
    submitted
}

/// 文字コード・区切り文字・囲み文字を指定して保存する詳細エクスポートダイアログ。
fn render_custom_export_dialog<F>(
    ctx: &egui::Context,
    open: &mut bool,
    opts: &mut ququ_core::ExportOptions,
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
                        ui.selectable_value(&mut opts.quote_char, Some('\''), "シングルクォート (')");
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
                            ui.selectable_value(
                                &mut opts.encoding,
                                ExportEncoding::Utf8Bom,
                                ExportEncoding::Utf8Bom.label(),
                            );
                            ui.selectable_value(
                                &mut opts.encoding,
                                ExportEncoding::Utf8,
                                ExportEncoding::Utf8.label(),
                            );
                            ui.selectable_value(
                                &mut opts.encoding,
                                ExportEncoding::ShiftJis,
                                ExportEncoding::ShiftJis.label(),
                            );
                            ui.selectable_value(
                                &mut opts.encoding,
                                ExportEncoding::EucJp,
                                ExportEncoding::EucJp.label(),
                            );
                            ui.selectable_value(
                                &mut opts.encoding,
                                ExportEncoding::Utf16LeBom,
                                ExportEncoding::Utf16LeBom.label(),
                            );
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

/// 読み取り専用結果セットの転置表示（単票ビューモード）を描画する。
#[allow(clippy::too_many_arguments)]
fn render_readonly_transposed_view(
    ui: &mut Ui,
    rs: &ResultSet,
    filtered_rows: &[usize],
    visible_cols: &[usize],
    view: &mut GridViewState,
    date_format: &str,
    theme: &AppTheme,
    notice: &mut Option<String>,
) {
    if filtered_rows.is_empty() {
        ui.label("表示するレコードがありません。");
        return;
    }
    view.transposed_row = view.transposed_row.min(filtered_rows.len() - 1);
    let disp_r = view.transposed_row;
    let orig_r = filtered_rows[disp_r];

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
                filtered_rows.len()
            ))
            .strong(),
        );
        if ui
            .add_enabled(
                disp_r + 1 < filtered_rows.len(),
                egui::Button::new("次の行 ▶"),
            )
            .clicked()
        {
            view.transposed_row = (disp_r + 1).min(filtered_rows.len() - 1);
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
            h.col(|ui| { ui.strong("カラム名"); });
            h.col(|ui| { ui.strong("型"); });
            h.col(|ui| { ui.strong("値"); });
            h.col(|ui| { ui.strong("操作"); });
        })
        .body(|body| {
            body.rows(24.0, visible_cols.len(), |mut row| {
                let orig_c = visible_cols[row.index()];
                let col_meta = &rs.columns[orig_c];
                let val = rs.get(orig_r, orig_c).unwrap_or(&CellValue::Null);
                val.write_display_into_with_date_format(&mut cell_buf, date_format);

                row.col(|ui| { ui.strong(col_meta.name.as_str()); });
                row.col(|ui| {
                    ui.label(RichText::new(col_meta.data_type.as_str()).small().color(theme.null_fg));
                });
                row.col(|ui| {
                    let rich = if val.is_null() {
                        RichText::new(&cell_buf).italics().color(theme.null_fg)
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
                        *notice = Some(format!("カラム「{}」の値をコピーしました。", col_meta.name));
                    }
                });
            });
        });
}

/// 編集グリッドの転置表示（単票ビューモード：縦 1 列フォーム直接編集）を描画する。
#[allow(clippy::too_many_arguments)]
fn render_editor_transposed_view(
    ui: &mut Ui,
    ge: &mut GridEditorState,
    display_rows: &[DisplayRowKind],
    view: &mut GridViewState,
    can_write_grid: bool,
    date_format: &str,
    theme: &AppTheme,
    notice: &mut Option<String>,
) {
    if display_rows.is_empty() {
        ui.label("表示するレコードがありません（「+ 行追加」で新規行を作成できます）。");
        return;
    }
    view.transposed_row = view.transposed_row.min(display_rows.len() - 1);
    let disp_r = view.transposed_row;
    let kind = display_rows[disp_r];
    let (logical_row, is_deleted, is_inserted) = match kind {
        DisplayRowKind::Existing {
            logical_row,
            marked_deleted,
        } => (logical_row, marked_deleted, false),
        DisplayRowKind::Inserted { logical_row } => (logical_row, false, true),
    };
    let row_editable =
        can_write_grid && (is_inserted || (!is_deleted && ge.table.can_edit_existing_row(logical_row)));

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
                display_rows.len()
            ))
            .strong(),
        );
        if ui
            .add_enabled(
                disp_r + 1 < display_rows.len(),
                egui::Button::new("次の行 ▶"),
            )
            .clicked()
        {
            view.transposed_row = (disp_r + 1).min(display_rows.len() - 1);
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
            h.col(|ui| { ui.strong("カラム名"); });
            h.col(|ui| { ui.strong("型"); });
            h.col(|ui| { ui.strong("値"); });
            h.col(|ui| { ui.strong("操作"); });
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
                    ui.label(RichText::new(col_meta.data_type.as_str()).small().color(theme.null_fg));
                });
                row.col(|ui| {
                    if matches!(val, CellValue::Bytes(_)) {
                        val.write_display_into_with_date_format(&mut cell_buf, date_format);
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
                        val.write_display_into_with_date_format(&mut cell_buf, date_format);
                        ui.label(RichText::new(&cell_buf).color(theme.null_fg));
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

/// 編集グリッドの指定セル内容で長文・LOB 編集ダイアログを開く。
fn open_lob_editor_for_cell(
    lob: &mut crate::state::LobEditorState,
    ge: &GridEditorState,
    logical_row: usize,
    col: usize,
    editable: bool,
) {
    let val = ge.patch.cell_value(&ge.table, logical_row, col);
    let col_meta = &ge.table.columns[col];
    let is_blob = matches!(val, CellValue::Bytes(_))
        || col_meta.data_type.to_ascii_uppercase().contains("BLOB")
        || col_meta.data_type.to_ascii_uppercase().contains("RAW");

    lob.open = true;
    lob.logical_row = logical_row;
    lob.col = col;
    lob.col_name = col_meta.name.to_string();
    lob.editable = editable;
    lob.is_blob = is_blob;
    match val {
        CellValue::Bytes(b) => {
            lob.blob_bytes = b.to_vec();
            lob.text_buffer.clear();
        }
        CellValue::Null => {
            lob.blob_bytes.clear();
            lob.text_buffer.clear();
        }
        other => {
            lob.blob_bytes.clear();
            lob.text_buffer = other.copy_str().into_owned();
        }
    }
}

/// 読み取り専用セルの詳細表示用に LOB ダイアログを開く。
fn open_lob_editor_readonly(
    lob: &mut crate::state::LobEditorState,
    col_name: &str,
    val: &CellValue,
) {
    lob.open = true;
    lob.logical_row = 0;
    lob.col = 0;
    lob.col_name = col_name.to_string();
    lob.editable = false;
    match val {
        CellValue::Bytes(b) => {
            lob.is_blob = true;
            lob.blob_bytes = b.to_vec();
            lob.text_buffer.clear();
        }
        CellValue::Null => {
            lob.is_blob = false;
            lob.blob_bytes.clear();
            lob.text_buffer = "<NULL>".to_string();
        }
        other => {
            lob.is_blob = false;
            lob.blob_bytes.clear();
            lob.text_buffer = other.copy_str().into_owned();
        }
    }
}

/// 長文テキスト（CLOB / JSON / XML）および BLOB バイナリ編集モーダルを描画する。
fn render_lob_editor_dialog(
    ctx: &egui::Context,
    lob: &mut crate::state::LobEditorState,
    notice: &mut Option<String>,
) -> Option<CellValue> {
    let mut open = lob.open;
    let mut result: Option<CellValue> = None;

    let title = if lob.is_blob {
        format!("BLOB バイナリビューア / 編集: {}", lob.col_name)
    } else {
        format!("長文 / CLOB / JSON エディタ: {}", lob.col_name)
    };

    egui::Window::new(title)
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([560.0, 400.0])
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            if lob.is_blob {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("サイズ: {} bytes", lob.blob_bytes.len())).strong(),
                    );
                    if lob.editable && ui.button("ファイルからインポート...").clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_file()
                        && let Ok(bytes) = fs::read(&path)
                    {
                        lob.blob_bytes = bytes;
                        *notice = Some(format!("BLOB を読み込みました: {}", path.display()));
                    }
                    if !lob.blob_bytes.is_empty() && ui.button("ファイルへエクスポート...").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_file_name(format!("{}.bin", lob.col_name))
                            .save_file()
                    {
                        match fs::write(&path, &lob.blob_bytes) {
                            Ok(()) => {
                                *notice = Some(format!(
                                    "BLOB を保存しました: {}",
                                    path.display()
                                ));
                            }
                            Err(e) => {
                                *notice = Some(format!("BLOB 保存に失敗しました: {e}"));
                            }
                        }
                    }
                });
                ui.separator();
                let mut dump = format_hex_dump(&lob.blob_bytes, 4096);
                egui::ScrollArea::both()
                    .id_salt("lob_hex_dump_scroll")
                    .max_height(280.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut dump)
                                .code_editor()
                                .desired_width(f32::INFINITY),
                        );
                    });
            } else {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} 文字 / {} 行 / {} bytes",
                            lob.text_buffer.chars().count(),
                            lob.text_buffer.lines().count().max(1),
                            lob.text_buffer.len()
                        ))
                        .small()
                        .color(Color32::GRAY),
                    );
                    if lob.editable && ui.small_button("JSON 整形").clicked() {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&lob.text_buffer)
                            && let Ok(pretty) = serde_json::to_string_pretty(&v)
                        {
                            lob.text_buffer = pretty;
                        } else {
                            *notice = Some("有効な JSON 形式ではないため整形できませんでした。".to_string());
                        }
                    }
                    if ui.small_button("コピー").clicked() {
                        ui.ctx().copy_text(lob.text_buffer.clone());
                        *notice = Some("テキストをコピーしました。".to_string());
                    }
                });
                ui.separator();
                egui::ScrollArea::both()
                    .id_salt("lob_text_scroll")
                    .max_height(280.0)
                    .show(ui, |ui| {
                        if lob.editable {
                            ui.add(
                                egui::TextEdit::multiline(&mut lob.text_buffer)
                                    .code_editor()
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(15),
                            );
                        } else {
                            let mut ro = lob.text_buffer.as_str();
                            ui.add(
                                egui::TextEdit::multiline(&mut ro)
                                    .code_editor()
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(15),
                            );
                        }
                    });
            }

            ui.separator();
            ui.horizontal(|ui| {
                if lob.editable {
                    if ui.button("NULL を設定").clicked() {
                        result = Some(CellValue::Null);
                    }
                    if ui.button("適用 (OK)").clicked() {
                        if lob.is_blob {
                            result = Some(CellValue::Bytes(lob.blob_bytes.clone().into()));
                        } else {
                            result = Some(CellValue::Text(lob.text_buffer.as_str().into()));
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("閉じる").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        lob.open = false;
                    }
                });
            });
        });

    if result.is_some() {
        lob.open = false;
    } else if !open {
        lob.open = false;
    }
    result
}

/// バイト列を 16 バイト幅の 16 進ダンプ＋ASCII プレビュー文字列へ整形する。
pub fn format_hex_dump(bytes: &[u8], max_bytes: usize) -> String {
    if bytes.is_empty() {
        return "(0 bytes)".to_string();
    }
    use std::fmt::Write as _;
    let limit = bytes.len().min(max_bytes);
    let mut out = String::new();
    for (row_idx, chunk) in bytes[..limit].chunks(16).enumerate() {
        let _ = write!(out, "{:08X}: ", row_idx * 16);
        for i in 0..16 {
            if let Some(&b) = chunk.get(i) {
                let _ = write!(out, "{b:02X} ");
            } else {
                out.push_str("   ");
            }
        }
        out.push('|');
        for &b in chunk {
            if (0x20..=0x7E).contains(&b) {
                out.push(b as char);
            } else {
                out.push('.');
            }
        }
        out.push_str("|\n");
    }
    if bytes.len() > limit {
        let _ = writeln!(out, "... ({} bytes 省略)", bytes.len() - limit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ququ_core::{CellValue, ColumnMeta};

    #[test]
    fn exports_tsv_with_excel_escaping_and_null_handling() {
        let mut rs = ResultSet::with_columns(vec![
            ColumnMeta {
                name: "ID".into(),
                data_type: "INT".into(),
                nullable: false,
            },
            ColumnMeta {
                name: "NOTE".into(),
                data_type: "TEXT".into(),
                nullable: true,
            },
        ]);
        rs.push_row(vec![
            CellValue::Int(1),
            CellValue::Text("a\"b\nc".into()),
        ]);
        rs.push_row(vec![CellValue::Int(2), CellValue::Null]);

        let tsv = result_set_to_tsv(&rs, true);
        assert_eq!(tsv, "ID\tNOTE\n1\t\"a\"\"b\nc\"\n2\t\n");
    }

    #[test]
    fn selection_events_support_drag_headers_and_right_click_preservation() {
        let mut anchor = None;
        let mut focus = None;
        let mut selecting = false;

        // ドラッグ開始と範囲拡張
        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::StartCell(1, 1),
        );
        assert!(selecting);
        assert_eq!(rect_from_points(anchor, focus), Some((1, 1, 1, 1)));

        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::DragHover(3, 2),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((1, 3, 1, 2)));

        // 選択範囲内の右クリックでは選択範囲が維持される
        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::RightClick(2, 2),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((1, 3, 1, 2)));

        // 選択範囲外の右クリックはそのセルへ切り替わる
        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::RightClick(0, 0),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((0, 0, 0, 0)));

        // 行ヘッダ・列ヘッダ・全選択
        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::SelectRow(2),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((2, 2, 0, 3)));

        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::SelectCol(1),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((0, 4, 1, 1)));

        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::SelectAll,
        );
        assert_eq!(rect_from_points(anchor, focus), Some((0, 4, 0, 3)));
    }

    #[test]
    fn copies_readonly_range_as_tsv_and_csv_with_optional_header() {
        let mut rs = ResultSet::with_columns(vec![
            ColumnMeta {
                name: "ID".into(),
                data_type: "INT".into(),
                nullable: false,
            },
            ColumnMeta {
                name: "NAME".into(),
                data_type: "TEXT".into(),
                nullable: true,
            },
        ]);
        rs.push_row(vec![CellValue::Int(1), CellValue::Text("A, B".into())]);
        rs.push_row(vec![CellValue::Int(2), CellValue::Null]);

        assert_eq!(copy_readonly_range(&rs, 0, 1, 0, 1, false, false), "1\tA, B\n2\t\n");
        assert_eq!(
            copy_readonly_range(&rs, 0, 1, 0, 1, false, true),
            "ID\tNAME\n1\tA, B\n2\t\n"
        );
        assert_eq!(
            copy_readonly_range(&rs, 0, 1, 0, 1, true, false),
            "1,\"A, B\"\n2,\n"
        );
        assert_eq!(
            copy_readonly_range(&rs, 0, 1, 0, 1, true, true),
            "ID,NAME\n1,\"A, B\"\n2,\n"
        );
    }

    #[test]
    fn transforms_strings_and_visualizes_invisibles() {
        assert_eq!(visualize_invisibles("a b\u{3000}\tc\n"), "a·b□→ c↵");
        assert_eq!(apply_string_transform("abc", CellTransform::ToUpper), "ABC");
        assert_eq!(apply_string_transform("ABC", CellTransform::ToLower), "abc");
        assert_eq!(
            apply_string_transform("ＡＢＣ　１２３", CellTransform::ToHalfWidth),
            "ABC 123"
        );
        assert_eq!(
            apply_string_transform("ABC 123", CellTransform::ToFullWidth),
            "ＡＢＣ\u{3000}１２３"
        );
        assert_eq!(
            apply_string_transform("  hi  ", CellTransform::Trim),
            "hi"
        );
    }

    #[test]
    fn filters_sorts_and_searches_readonly_view() {
        let mut rs = ResultSet::with_columns(vec![
            ColumnMeta {
                name: "ID".into(),
                data_type: "INT".into(),
                nullable: false,
            },
            ColumnMeta {
                name: "NAME".into(),
                data_type: "TEXT".into(),
                nullable: true,
            },
        ]);
        rs.push_row(vec![CellValue::Int(20), CellValue::Text("Beta".into())]);
        rs.push_row(vec![CellValue::Int(5), CellValue::Text("Alpha".into())]);
        rs.push_row(vec![CellValue::Null, CellValue::Text("Gamma".into())]);

        let visible = vec![0, 1];
        let sorted = compute_readonly_view_rows(&rs, &visible, "", Some(0), true, "YYYY-MM-DD HH:MM:SS");
        assert_eq!(sorted, vec![1, 0, 2]); // 5, 20, NULL(末尾)

        let filtered = compute_readonly_view_rows(&rs, &visible, "al", None, true, "YYYY-MM-DD HH:MM:SS");
        assert_eq!(filtered, vec![1]);

        let matches = find_readonly_search_matches(&rs, &sorted, &visible, "a", false, "YYYY-MM-DD HH:MM:SS");
        assert_eq!(matches, vec![(0, 1), (1, 1), (2, 1)]);
        let mut cur = 0;
        assert_eq!(advance_search_match(&matches, &mut cur, true), Some((1, 1)));
        assert_eq!(advance_search_match(&matches, &mut cur, false), Some((0, 1)));

        let dump = format_hex_dump(b"Hello\x00World", 64);
        assert!(dump.contains("00000000: 48 65 6C 6C 6F 00 57 6F 72 6C 64"));
        assert!(dump.contains("|Hello.World|"));
    }
}
