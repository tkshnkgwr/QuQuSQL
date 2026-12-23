//! 右側のオブジェクトブラウザ（オブジェクト一覧ペイン・カラム詳細ペイン）の UI 実装モジュール。

use crate::state::{AppAction, UiState};
use crate::theme::AppTheme;
use egui::{Align, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use ququ_core::{ColumnDetail, ObjectDetailTab, ObjectType, SpecExportFormat};

/// 右上ペイン：スキーマ選択・オブジェクト種別・フィルタ・オブジェクト一覧を描画する。
pub fn render_object_list_pane(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let is_connected = state.active_profile.is_some();

    ui.vertical(|ui| {
        // owner / type / filter の操作ヘッダー部
        egui::Grid::new("obj_browser_controls")
            .num_columns(2)
            .spacing([6.0, 4.0])
            .show(ui, |ui| {
                ui.label("owner");
                let prev_owner = state.selected_owner.clone();
                egui::ComboBox::from_id_salt("owner_combo")
                    .selected_text(if state.selected_owner.is_empty() {
                        "(未選択)"
                    } else {
                        &state.selected_owner
                    })
                    .width(ui.available_width().max(100.0))
                    .show_ui(ui, |ui| {
                        for owner in &state.owners {
                            ui.selectable_value(&mut state.selected_owner, owner.clone(), owner);
                        }
                    });
                if is_connected
                    && state.selected_owner != prev_owner
                    && !state.selected_owner.is_empty()
                {
                    actions.push(AppAction::LoadObjects {
                        owner: state.selected_owner.clone(),
                        object_type: state.selected_object_type.clone(),
                    });
                }
                ui.end_row();

                ui.label("type");
                let prev_type = state.selected_object_type.clone();
                egui::ComboBox::from_id_salt("type_combo")
                    .selected_text(state.selected_object_type.as_str())
                    .width(ui.available_width().max(100.0))
                    .show_ui(ui, |ui| {
                        for ty in ObjectType::standard_types() {
                            ui.selectable_value(
                                &mut state.selected_object_type,
                                ty.clone(),
                                ty.as_str(),
                            );
                        }
                    });
                if is_connected
                    && state.selected_object_type != prev_type
                    && !state.selected_owner.is_empty()
                {
                    actions.push(AppAction::LoadObjects {
                        owner: state.selected_owner.clone(),
                        object_type: state.selected_object_type.clone(),
                    });
                }
                ui.end_row();

                ui.label("filter");
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 48.0).max(60.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.object_filter)
                            .desired_width(w)
                            .hint_text("絞り込み..."),
                    );
                    if ui.button("clear").clicked() {
                        state.object_filter.clear();
                    }
                });
                ui.end_row();
            });

        ui.separator();

        // フィルタ文字列に一致するオブジェクトのインデックスを抽出
        let filter_lower = state.object_filter.trim().to_ascii_lowercase();
        let filtered_indices: Vec<usize> = state
            .objects
            .iter()
            .enumerate()
            .filter(|(_, obj)| {
                filter_lower.is_empty()
                    || obj.name.to_ascii_lowercase().contains(&filter_lower)
                    || obj.comments.to_ascii_lowercase().contains(&filter_lower)
            })
            .map(|(i, _)| i)
            .collect();

        // 複数選択・テーブル仕様書一括出力バー
        let mut export_spec_format: Option<SpecExportFormat> = None;
        if is_connected && !filtered_indices.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .small_button("全選択")
                    .on_hover_text("フィルタ結果をすべて選択")
                    .clicked()
                {
                    state.selected_object_indices = filtered_indices.iter().copied().collect();
                }
                if !state.selected_object_indices.is_empty() && ui.small_button("解除").clicked()
                {
                    state.selected_object_indices.clear();
                }
                let sel_cnt = state.selected_object_indices.len();
                let spec_label = if sel_cnt > 1 {
                    format!("仕様書出力 ({sel_cnt}件)")
                } else {
                    "仕様書出力".to_string()
                };
                ui.menu_button(spec_label, |ui| {
                    for fmt in [
                        SpecExportFormat::ExcelXlsx,
                        SpecExportFormat::Markdown,
                        SpecExportFormat::Csv,
                        SpecExportFormat::Html,
                    ] {
                        if ui.button(fmt.label()).clicked() {
                            export_spec_format = Some(fmt);
                            ui.close();
                        }
                    }
                });
            });
            ui.separator();
        }

        let (ctrl_held, shift_held) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
        let mut clicked_obj: Option<(usize, usize)> = None; // (orig_idx, filtered_pos)
        let mut insert_text: Option<String> = None;
        let mut copy_text: Option<String> = None;
        let mut load_ddl_target: Option<(String, ObjectType, String)> = None;
        let mut full_select_target: Option<(usize, String, String)> = None;
        let mut edit_grid_target: Option<(String, String)> = None;

        TableBuilder::new(ui)
            .id_salt("object_list_table")
            .striped(true)
            .resizable(true)
            .cell_layout(egui::Layout::left_to_right(Align::Center))
            .column(Column::initial(160.0).at_least(80.0).clip(true))
            .column(Column::remainder().at_least(60.0).clip(true))
            .header(22.0, |mut header| {
                header.col(|ui| {
                    ui.add(
                        egui::Label::new(RichText::new("OBJECT_NAME").strong()).selectable(false),
                    );
                });
                header.col(|ui| {
                    ui.add(egui::Label::new(RichText::new("COMMENTS").strong()).selectable(false));
                });
            })
            .body(|body| {
                body.rows(20.0, filtered_indices.len(), |mut row| {
                    let filt_pos = row.index();
                    let orig_idx = filtered_indices[filt_pos];
                    let obj = &state.objects[orig_idx];
                    let is_selected = state.selected_object_idx == Some(orig_idx)
                        || state.selected_object_indices.contains(&orig_idx);

                    row.col(|ui| {
                        if is_selected {
                            ui.painter()
                                .rect_filled(ui.max_rect(), 0.0, theme.grid_selected_bg);
                        }
                        ui.add(egui::Label::new(RichText::new(&obj.name)).selectable(false));
                        // 文字の後ろの余白を含め、セル矩形全体でクリック・右クリック・指アイコンを受け付ける
                        let resp = ui
                            .interact(
                                ui.max_rect(),
                                ui.scope_id().with(("obj_cell", orig_idx, 0)),
                                Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            clicked_obj = Some((orig_idx, filt_pos));
                        }
                        if resp.double_clicked() {
                            insert_text = Some(obj.name.clone());
                        }
                        resp.context_menu(|ui| {
                            if matches!(obj.object_type, ObjectType::Table | ObjectType::View)
                                && ui.button("グリッドで開く").clicked()
                            {
                                edit_grid_target = Some((obj.owner.clone(), obj.name.clone()));
                                ui.close();
                            }
                            if ui.button("エディタへ名前挿入").clicked() {
                                insert_text = Some(obj.name.clone());
                                ui.close();
                            }
                            if ui.button("SELECT 文を挿入").clicked() {
                                insert_text = Some(format!("SELECT * FROM {};\n", obj.name));
                                ui.close();
                            }
                            if ui.button("SELECT 文を挿入 (全項目)").clicked() {
                                full_select_target =
                                    Some((orig_idx, obj.owner.clone(), obj.name.clone()));
                                ui.close();
                            }
                            if ui.button("DDL を取得").clicked() {
                                load_ddl_target = Some((
                                    obj.owner.clone(),
                                    obj.object_type.clone(),
                                    obj.name.clone(),
                                ));
                                ui.close();
                            }
                            ui.menu_button("テーブル仕様書を出力", |ui| {
                                for fmt in [
                                    SpecExportFormat::ExcelXlsx,
                                    SpecExportFormat::Markdown,
                                    SpecExportFormat::Csv,
                                    SpecExportFormat::Html,
                                ] {
                                    if ui.button(fmt.label()).clicked() {
                                        if !state.selected_object_indices.contains(&orig_idx) {
                                            state.selected_object_indices.clear();
                                            state.selected_object_indices.insert(orig_idx);
                                        }
                                        export_spec_format = Some(fmt);
                                        ui.close();
                                    }
                                }
                            });
                            ui.separator();
                            if ui.button("オブジェクト名をコピー").clicked() {
                                copy_text = Some(obj.name.clone());
                                ui.close();
                            }
                        });
                    });

                    row.col(|ui| {
                        if is_selected {
                            ui.painter()
                                .rect_filled(ui.max_rect(), 0.0, theme.grid_selected_bg);
                        }
                        ui.add(egui::Label::new(&obj.comments).selectable(false));
                        let resp = ui
                            .interact(
                                ui.max_rect(),
                                ui.scope_id().with(("obj_cell", orig_idx, 1)),
                                Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            clicked_obj = Some((orig_idx, filt_pos));
                        }
                        if resp.double_clicked() {
                            insert_text = Some(obj.name.clone());
                        }
                    });
                });
            });

        // クリック修飾キー（Ctrl / Shift / 単独）に応じた複数選択＆詳細ペイン更新
        if let Some((idx, filt_pos)) = clicked_obj {
            // SQL エディタからフォーカスを外し、以降のキーボード操作等でエディタのカーソルが連動しないようにする
            let list_focus_id = ui.make_persistent_id("object_list_table_focus");
            ui.memory_mut(|m| m.request_focus(list_focus_id));

            if ctrl_held {
                if !state.selected_object_indices.remove(&idx) {
                    state.selected_object_indices.insert(idx);
                }
            } else if shift_held
                && let Some(prev_idx) = state.selected_object_idx
                && let Some(prev_pos) = filtered_indices.iter().position(|&x| x == prev_idx)
            {
                let a = prev_pos.min(filt_pos);
                let b = prev_pos.max(filt_pos);
                for &fi in &filtered_indices[a..=b] {
                    state.selected_object_indices.insert(fi);
                }
            } else {
                state.selected_object_indices.clear();
                state.selected_object_indices.insert(idx);
            }

            if state.selected_object_idx != Some(idx) {
                state.selected_object_idx = Some(idx);
                state.detail_indexes.clear();
                state.detail_constraints.clear();
                state.detail_r_constraints.clear();
                state.detail_triggers.clear();
                state.detail_privileges.clear();
                state.detail_ddl.clear();
                if let Some(obj) = state.objects.get(idx) {
                    actions.push(AppAction::LoadColumns {
                        owner: obj.owner.clone(),
                        table_name: obj.name.clone(),
                    });
                    if state.active_detail_tab != ObjectDetailTab::Column {
                        actions.push(AppAction::LoadObjectDetail {
                            owner: obj.owner.clone(),
                            object_type: obj.object_type.clone(),
                            name: obj.name.clone(),
                            tab: state.active_detail_tab,
                        });
                    }
                }
            }
        }

        // テーブル仕様書の一括出力要求
        if let Some(format) = export_spec_format {
            let mut target_indices: Vec<usize> = if !state.selected_object_indices.is_empty() {
                state.selected_object_indices.iter().copied().collect()
            } else if let Some(idx) = state.selected_object_idx {
                vec![idx]
            } else {
                filtered_indices.clone()
            };
            target_indices.sort_unstable();
            let targets: Vec<(String, String, String)> = target_indices
                .into_iter()
                .filter_map(|i| state.objects.get(i))
                .map(|o| (o.owner.clone(), o.name.clone(), o.comments.clone()))
                .collect();
            if !targets.is_empty() {
                actions.push(AppAction::ExportTableSpecs { targets, format });
            }
        }

        // 右クリック「SELECT 文を挿入 (全項目)」の処理
        if let Some((idx, owner, table_name)) = full_select_target {
            if state.selected_object_idx == Some(idx) && !state.columns.is_empty() {
                let sql = format_full_select_sql(&table_name, &state.columns);
                state.insert_into_active_editor(&sql);
            } else {
                // カラム未取得のオブジェクトの場合は先にカラム取得を要求して到着後に挿入する
                state.selected_object_idx = Some(idx);
                actions.push(AppAction::InsertFullSelect { owner, table_name });
            }
        }

        // 右クリック「DDL を取得」の処理
        if let Some((owner, object_type, name)) = load_ddl_target {
            actions.push(AppAction::LoadDdl {
                owner,
                object_type,
                name,
            });
        }

        // 右クリック「グリッドで開く (OSqlGrid)」の処理
        if let Some((owner, table_name)) = edit_grid_target {
            state.bottom_tab = crate::state::BottomTab::Grid;
            actions.push(AppAction::LoadTableForEdit {
                owner,
                table_name,
                where_clause: String::new(),
                order_by: String::new(),
            });
        }

        if let Some(snippet) = insert_text {
            state.insert_into_active_editor(&snippet);
        }
        if let Some(txt) = copy_text {
            ui.ctx().copy_text(txt);
        }
    });
}

/// 右下ペイン：選択中オブジェクトの詳細情報（Column / Index / Constraint / R_Constraint / Trigger / Privilege / DDL）を描画する。
pub fn render_object_detail_pane(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.vertical(|ui| {
        let prev_tab = state.active_detail_tab;
        egui::ScrollArea::horizontal()
            .id_salt("obj_detail_tabs_scroll")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for &tab in ObjectDetailTab::all() {
                        ui.selectable_value(&mut state.active_detail_tab, tab, tab.label());
                    }
                });
            });

        // タブ切替時、オブジェクト選択中なら該当タブのメタデータを非同期取得する
        if state.active_detail_tab != prev_tab
            && let Some(idx) = state.selected_object_idx
            && let Some(obj) = state.objects.get(idx)
        {
            actions.push(AppAction::LoadObjectDetail {
                owner: obj.owner.clone(),
                object_type: obj.object_type.clone(),
                name: obj.name.clone(),
                tab: state.active_detail_tab,
            });
        }

        if state.active_detail_tab != ObjectDetailTab::Ddl {
            ui.horizontal(|ui| {
                ui.label("filter");
                let w = (ui.available_width() - 48.0).max(60.0);
                ui.add(
                    egui::TextEdit::singleline(&mut state.column_filter)
                        .desired_width(w)
                        .hint_text("絞り込み..."),
                );
                if ui.button("clear").clicked() {
                    state.column_filter.clear();
                }
            });
        }

        ui.separator();

        match state.active_detail_tab {
            ObjectDetailTab::Column => render_column_detail_tab(ui, state, theme),
            ObjectDetailTab::Index => render_index_detail_tab(ui, state),
            ObjectDetailTab::Constraint => render_constraint_detail_tab(ui, state, false),
            ObjectDetailTab::RConstraint => render_constraint_detail_tab(ui, state, true),
            ObjectDetailTab::Trigger => render_trigger_detail_tab(ui, state),
            ObjectDetailTab::Privilege => render_privilege_detail_tab(ui, state),
            ObjectDetailTab::Ddl => render_ddl_detail_tab(ui, state, actions),
        }
    });
}

/// 詳細ペイン：`Column` タブを描画する。
fn render_column_detail_tab(ui: &mut Ui, state: &mut UiState, theme: &AppTheme) {
    let filter_lower = state.column_filter.trim().to_ascii_lowercase();
    let filtered: Vec<usize> = state
        .columns
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            filter_lower.is_empty()
                || c.name.to_ascii_lowercase().contains(&filter_lower)
                || c.comments.to_ascii_lowercase().contains(&filter_lower)
        })
        .map(|(i, _)| i)
        .collect();

    let mut new_col_selection: Option<usize> = None;
    let mut insert_col: Option<String> = None;
    let mut copy_col_name: Option<String> = None;
    let mut copy_all_cols = false;

    TableBuilder::new(ui)
        .id_salt("column_detail_table")
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::initial(120.0).at_least(60.0).clip(true))
        .column(Column::initial(85.0).at_least(50.0).clip(true))
        .column(Column::exact(46.0))
        .column(Column::exact(28.0))
        .column(Column::remainder().at_least(50.0).clip(true))
        .header(22.0, |mut header| {
            header.col(|ui| {
                ui.add(egui::Label::new(RichText::new("column name").strong()).selectable(false));
            });
            header.col(|ui| {
                ui.add(egui::Label::new(RichText::new("data type").strong()).selectable(false));
            });
            header.col(|ui| {
                ui.add(egui::Label::new(RichText::new("len").strong()).selectable(false));
            });
            header.col(|ui| {
                ui.add(egui::Label::new(RichText::new("n").strong()).selectable(false));
            });
            header.col(|ui| {
                ui.add(egui::Label::new(RichText::new("comments").strong()).selectable(false));
            });
        })
        .body(|body| {
            body.rows(20.0, filtered.len(), |mut row| {
                let orig_idx = filtered[row.index()];
                let col = &state.columns[orig_idx];
                let is_selected = state.selected_column_idx == Some(orig_idx);

                row.col(|ui| {
                    if is_selected {
                        ui.painter()
                            .rect_filled(ui.max_rect(), 0.0, theme.grid_selected_bg);
                    }
                    let label = if col.is_pk {
                        RichText::new(format!("* {}", col.name)).strong()
                    } else {
                        RichText::new(&col.name)
                    };
                    ui.add(egui::Label::new(label).selectable(false));
                    let resp = ui.interact(
                        ui.max_rect(),
                        ui.scope_id().with(("col_cell", orig_idx, 0)),
                        Sense::click(),
                    );
                    handle_column_cell_interaction(
                        resp,
                        orig_idx,
                        &col.name,
                        &mut new_col_selection,
                        &mut insert_col,
                        &mut copy_col_name,
                        &mut copy_all_cols,
                    );
                });
                row.col(|ui| {
                    if is_selected {
                        ui.painter()
                            .rect_filled(ui.max_rect(), 0.0, theme.grid_selected_bg);
                    }
                    ui.add(egui::Label::new(&col.data_type).selectable(false));
                    let resp = ui.interact(
                        ui.max_rect(),
                        ui.scope_id().with(("col_cell", orig_idx, 1)),
                        Sense::click(),
                    );
                    handle_column_cell_interaction(
                        resp,
                        orig_idx,
                        &col.name,
                        &mut new_col_selection,
                        &mut insert_col,
                        &mut copy_col_name,
                        &mut copy_all_cols,
                    );
                });
                row.col(|ui| {
                    if is_selected {
                        ui.painter()
                            .rect_filled(ui.max_rect(), 0.0, theme.grid_selected_bg);
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.add(egui::Label::new(&col.length).selectable(false));
                    });
                    let resp = ui.interact(
                        ui.max_rect(),
                        ui.scope_id().with(("col_cell", orig_idx, 2)),
                        Sense::click(),
                    );
                    handle_column_cell_interaction(
                        resp,
                        orig_idx,
                        &col.name,
                        &mut new_col_selection,
                        &mut insert_col,
                        &mut copy_col_name,
                        &mut copy_all_cols,
                    );
                });
                row.col(|ui| {
                    if is_selected {
                        ui.painter()
                            .rect_filled(ui.max_rect(), 0.0, theme.grid_selected_bg);
                    }
                    ui.add(
                        egui::Label::new(if col.nullable { "Y" } else { "N" }).selectable(false),
                    );
                    let resp = ui.interact(
                        ui.max_rect(),
                        ui.scope_id().with(("col_cell", orig_idx, 3)),
                        Sense::click(),
                    );
                    handle_column_cell_interaction(
                        resp,
                        orig_idx,
                        &col.name,
                        &mut new_col_selection,
                        &mut insert_col,
                        &mut copy_col_name,
                        &mut copy_all_cols,
                    );
                });
                row.col(|ui| {
                    if is_selected {
                        ui.painter()
                            .rect_filled(ui.max_rect(), 0.0, theme.grid_selected_bg);
                    }
                    ui.add(egui::Label::new(&col.comments).selectable(false));
                    let resp = ui.interact(
                        ui.max_rect(),
                        ui.scope_id().with(("col_cell", orig_idx, 4)),
                        Sense::click(),
                    );
                    handle_column_cell_interaction(
                        resp,
                        orig_idx,
                        &col.name,
                        &mut new_col_selection,
                        &mut insert_col,
                        &mut copy_col_name,
                        &mut copy_all_cols,
                    );
                });
            });
        });

    if let Some(idx) = new_col_selection {
        state.selected_column_idx = Some(idx);
    }
    if let Some(col_name) = insert_col {
        state.insert_into_active_editor(&col_name);
    }
    if let Some(name) = copy_col_name {
        ui.ctx().copy_text(name.clone());
        state.status_notice = Some(format!("カラム名「{name}」をコピーしました。"));
    }
    if copy_all_cols && !filtered.is_empty() {
        let joined = filtered
            .iter()
            .map(|&idx| state.columns[idx].name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        ui.ctx().copy_text(joined);
        state.status_notice = Some(format!(
            "表示中の全カラム名（{}件）をコピーしました。",
            filtered.len()
        ));
    }
}

/// 詳細ペイン：`Index` タブを描画する。
fn render_index_detail_tab(ui: &mut Ui, state: &mut UiState) {
    let filter_lower = state.column_filter.trim().to_ascii_lowercase();
    let rows: Vec<_> = state
        .detail_indexes
        .iter()
        .filter(|i| {
            filter_lower.is_empty()
                || i.name.to_ascii_lowercase().contains(&filter_lower)
                || i.columns.to_ascii_lowercase().contains(&filter_lower)
        })
        .collect();

    if rows.is_empty() {
        ui.label(RichText::new("インデックス情報はありません。").color(egui::Color32::GRAY));
        return;
    }

    TableBuilder::new(ui)
        .id_salt("index_detail_table")
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::initial(130.0).at_least(60.0).clip(true))
        .column(Column::initial(80.0).at_least(50.0).clip(true))
        .column(Column::initial(130.0).at_least(60.0).clip(true))
        .column(Column::remainder().at_least(50.0).clip(true))
        .header(22.0, |mut h| {
            h.col(|ui| {
                ui.strong("index name");
            });
            h.col(|ui| {
                ui.strong("unique");
            });
            h.col(|ui| {
                ui.strong("columns");
            });
            h.col(|ui| {
                ui.strong("status");
            });
        })
        .body(|body| {
            body.rows(20.0, rows.len(), |mut row| {
                let idx = rows[row.index()];
                row.col(|ui| {
                    ui.label(&idx.name);
                });
                row.col(|ui| {
                    ui.label(&idx.uniqueness);
                });
                row.col(|ui| {
                    ui.label(&idx.columns);
                });
                row.col(|ui| {
                    ui.label(&idx.status);
                });
            });
        });
}

/// 詳細ペイン：`Constraint` / `R_Constraint` タブを描画する。
fn render_constraint_detail_tab(ui: &mut Ui, state: &mut UiState, is_referencing: bool) {
    let filter_lower = state.column_filter.trim().to_ascii_lowercase();
    let src = if is_referencing {
        &state.detail_r_constraints
    } else {
        &state.detail_constraints
    };
    let rows: Vec<_> = src
        .iter()
        .filter(|c| {
            filter_lower.is_empty()
                || c.name.to_ascii_lowercase().contains(&filter_lower)
                || c.columns.to_ascii_lowercase().contains(&filter_lower)
                || c.detail.to_ascii_lowercase().contains(&filter_lower)
        })
        .collect();

    if rows.is_empty() {
        let msg = if is_referencing {
            "このテーブルを参照している外部キー制約はありません。"
        } else {
            "制約情報はありません。"
        };
        ui.label(RichText::new(msg).color(egui::Color32::GRAY));
        return;
    }

    TableBuilder::new(ui)
        .id_salt(if is_referencing {
            "r_constraint_detail_table"
        } else {
            "constraint_detail_table"
        })
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::initial(120.0).at_least(60.0).clip(true))
        .column(Column::initial(90.0).at_least(50.0).clip(true))
        .column(Column::initial(110.0).at_least(50.0).clip(true))
        .column(Column::remainder().at_least(60.0).clip(true))
        .header(22.0, |mut h| {
            h.col(|ui| {
                ui.strong("name");
            });
            h.col(|ui| {
                ui.strong("type");
            });
            h.col(|ui| {
                ui.strong("columns");
            });
            h.col(|ui| {
                ui.strong("detail");
            });
        })
        .body(|body| {
            body.rows(20.0, rows.len(), |mut row| {
                let c = rows[row.index()];
                row.col(|ui| {
                    ui.label(&c.name);
                });
                row.col(|ui| {
                    ui.label(&c.constraint_type);
                });
                row.col(|ui| {
                    ui.label(&c.columns);
                });
                row.col(|ui| {
                    ui.label(&c.detail);
                });
            });
        });
}

/// 詳細ペイン：`Trigger` タブを描画する。
fn render_trigger_detail_tab(ui: &mut Ui, state: &mut UiState) {
    let filter_lower = state.column_filter.trim().to_ascii_lowercase();
    let rows: Vec<_> = state
        .detail_triggers
        .iter()
        .filter(|t| {
            filter_lower.is_empty()
                || t.name.to_ascii_lowercase().contains(&filter_lower)
                || t.triggering_event
                    .to_ascii_lowercase()
                    .contains(&filter_lower)
        })
        .collect();

    if rows.is_empty() {
        ui.label(RichText::new("トリガ情報はありません。").color(egui::Color32::GRAY));
        return;
    }

    TableBuilder::new(ui)
        .id_salt("trigger_detail_table")
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::initial(130.0).at_least(60.0).clip(true))
        .column(Column::initial(95.0).at_least(50.0).clip(true))
        .column(Column::initial(95.0).at_least(50.0).clip(true))
        .column(Column::remainder().at_least(50.0).clip(true))
        .header(22.0, |mut h| {
            h.col(|ui| {
                ui.strong("trigger name");
            });
            h.col(|ui| {
                ui.strong("type");
            });
            h.col(|ui| {
                ui.strong("event");
            });
            h.col(|ui| {
                ui.strong("status");
            });
        })
        .body(|body| {
            body.rows(20.0, rows.len(), |mut row| {
                let t = rows[row.index()];
                row.col(|ui| {
                    ui.label(&t.name);
                });
                row.col(|ui| {
                    ui.label(&t.trigger_type);
                });
                row.col(|ui| {
                    ui.label(&t.triggering_event);
                });
                row.col(|ui| {
                    ui.label(&t.status);
                });
            });
        });
}

/// 詳細ペイン：`Privilege` タブを描画する。
fn render_privilege_detail_tab(ui: &mut Ui, state: &mut UiState) {
    let filter_lower = state.column_filter.trim().to_ascii_lowercase();
    let rows: Vec<_> = state
        .detail_privileges
        .iter()
        .filter(|p| {
            filter_lower.is_empty()
                || p.grantee.to_ascii_lowercase().contains(&filter_lower)
                || p.privilege.to_ascii_lowercase().contains(&filter_lower)
        })
        .collect();

    if rows.is_empty() {
        ui.label(RichText::new("権限情報はありません。").color(egui::Color32::GRAY));
        return;
    }

    TableBuilder::new(ui)
        .id_salt("privilege_detail_table")
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(Column::initial(110.0).at_least(50.0).clip(true))
        .column(Column::initial(100.0).at_least(50.0).clip(true))
        .column(Column::initial(95.0).at_least(50.0).clip(true))
        .column(Column::remainder().at_least(40.0).clip(true))
        .header(22.0, |mut h| {
            h.col(|ui| {
                ui.strong("grantee");
            });
            h.col(|ui| {
                ui.strong("privilege");
            });
            h.col(|ui| {
                ui.strong("grantor");
            });
            h.col(|ui| {
                ui.strong("grantable");
            });
        })
        .body(|body| {
            body.rows(20.0, rows.len(), |mut row| {
                let p = rows[row.index()];
                row.col(|ui| {
                    ui.label(&p.grantee);
                });
                row.col(|ui| {
                    ui.label(&p.privilege);
                });
                row.col(|ui| {
                    ui.label(&p.grantor);
                });
                row.col(|ui| {
                    ui.label(&p.grantable);
                });
            });
        });
}

/// 詳細ペイン：`DDL` タブを描画する（コピー・エディタ挿入・新規 SQL タブ編集・再取得ボタン付き）。
fn render_ddl_detail_tab(ui: &mut Ui, state: &mut UiState, actions: &mut Vec<AppAction>) {
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                !state.detail_ddl.is_empty(),
                egui::Button::new("✏ 新規タブで編集"),
            )
            .on_hover_text("DDL を新規 SQL タブへ展開し、編集後に安全確認付きで反映できます")
            .clicked()
        {
            let obj_name = state
                .selected_object_idx
                .and_then(|i| state.objects.get(i))
                .map(|o| o.name.clone())
                .unwrap_or_else(|| "DDL".to_string());
            let ddl = state.detail_ddl.trim().to_string();
            state.add_tab_with_content(format!("{obj_name}_ddl.sql"), format!("{ddl}\n"), true);
            state.status_notice = Some(format!(
                "{obj_name} の DDL を新規タブで開きました（F5 / Ctrl+Enter で安全確認付き実行）。"
            ));
        }
        if ui
            .add_enabled(!state.detail_ddl.is_empty(), egui::Button::new("コピー"))
            .clicked()
        {
            ui.ctx().copy_text(state.detail_ddl.clone());
            state.status_notice = Some("DDL をクリップボードへコピーしました。".to_string());
        }
        if ui
            .add_enabled(
                !state.detail_ddl.is_empty(),
                egui::Button::new("エディタへ挿入"),
            )
            .clicked()
        {
            let ddl = state.detail_ddl.clone();
            state.insert_into_active_editor(&format!("{}\n", ddl.trim()));
            state.status_notice = Some("DDL をアクティブエディタへ挿入しました。".to_string());
        }
        if ui.button("再取得").clicked()
            && let Some(idx) = state.selected_object_idx
            && let Some(obj) = state.objects.get(idx)
        {
            actions.push(AppAction::LoadObjectDetail {
                owner: obj.owner.clone(),
                object_type: obj.object_type.clone(),
                name: obj.name.clone(),
                tab: ObjectDetailTab::Ddl,
            });
        }
    });
    ui.separator();

    egui::ScrollArea::both()
        .id_salt("detail_ddl_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.detail_ddl.is_empty() {
                ui.label(
                    RichText::new("オブジェクトを選択すると DDL 定義が表示されます。")
                        .color(egui::Color32::GRAY),
                );
            } else {
                let mut text_view = state.detail_ddl.as_str();
                ui.add(
                    egui::TextEdit::multiline(&mut text_view)
                        .code_editor()
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY),
                );
            }
        });
}

/// カラム詳細テーブルのセルクリック・ダブルクリック・右クリックメニューを共通処理する。
fn handle_column_cell_interaction(
    resp: egui::Response,
    orig_idx: usize,
    col_name: &str,
    new_col_selection: &mut Option<usize>,
    insert_col: &mut Option<String>,
    copy_col_name: &mut Option<String>,
    copy_all_cols: &mut bool,
) {
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() || resp.secondary_clicked() {
        *new_col_selection = Some(orig_idx);
    }
    if resp.double_clicked() {
        *insert_col = Some(col_name.to_string());
    }
    resp.context_menu(|ui| {
        if ui.button("カラム名をコピー").clicked() {
            *copy_col_name = Some(col_name.to_string());
            ui.close();
        }
        if ui.button("エディタへカラム名を挿入").clicked() {
            *insert_col = Some(col_name.to_string());
            ui.close();
        }
        ui.separator();
        if ui.button("全カラム名をコピー (カンマ区切り)").clicked() {
            *copy_all_cols = true;
            ui.close();
        }
    });
}

/// カラム一覧から全項目を展開した整形済み SELECT 文を生成する。
pub fn format_full_select_sql(table_name: &str, columns: &[ColumnDetail]) -> String {
    if columns.is_empty() {
        return format!("SELECT * FROM {table_name};\n");
    }
    let cols_block = columns
        .iter()
        .map(|c| format!("    {}", c.name))
        .collect::<Vec<_>>()
        .join(",\n");
    format!("SELECT\n{cols_block}\nFROM {table_name};\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_full_select_with_all_columns() {
        let cols = vec![
            ColumnDetail {
                name: "ID".to_string(),
                data_type: "NUMBER".to_string(),
                length: "10".to_string(),
                nullable: false,
                is_pk: true,
                comments: String::new(),
            },
            ColumnDetail {
                name: "USER_NAME".to_string(),
                data_type: "VARCHAR2".to_string(),
                length: "100".to_string(),
                nullable: true,
                is_pk: false,
                comments: String::new(),
            },
        ];
        let sql = format_full_select_sql("USERS", &cols);
        assert_eq!(sql, "SELECT\n    ID,\n    USER_NAME\nFROM USERS;\n");
    }

    #[test]
    fn falls_back_to_star_when_columns_empty() {
        assert_eq!(
            format_full_select_sql("EMPTY_TBL", &[]),
            "SELECT * FROM EMPTY_TBL;\n"
        );
    }
}
