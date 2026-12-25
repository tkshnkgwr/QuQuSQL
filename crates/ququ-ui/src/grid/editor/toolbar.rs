//! OSqlGrid 編集ツールバー・出力メニュー・WHERE/ORDER BY バー・反映確認モーダル生成。

use super::actions::auto_fit_editor_columns;
use crate::grid::export::{
    collect_active_rows, export_grid_csv, export_grid_insert_sql, export_grid_json,
    export_grid_markdown, export_grid_tsv, save_export_dialog,
};
use crate::grid::readonly;
use crate::grid::render_grid_view_menu;
use crate::grid::transform::delete_empty_rows;
use crate::state::{
    AppAction, ConfirmAction, ConfirmModal, GridEditorState, GridViewState, UiState,
};
use egui::{Align, Color32, Key, RichText, Ui};
use ququ_core::{DisplayRowKind, ParameterizedDml};
use ququ_sql::{format_dml_preview_script, generate_grid_dml};

/// 編集ツールバー描画の補助入力状態。
pub(super) struct EditorToolbarFlags {
    pub(super) can_write_grid: bool,
    pub(super) table_has_keys: bool,
    pub(super) is_production: bool,
    pub(super) read_only_session: bool,
    pub(super) busy: bool,
    pub(super) null_fg: Color32,
}

/// 編集ツールバーの出力状態まとめ。
pub(super) struct EditorToolbarOut<'a> {
    pub(super) keep_editor: &'a mut bool,
    pub(super) pending_confirm: &'a mut Option<ConfirmModal>,
    pub(super) notice: &'a mut Option<String>,
}

/// テーブル直接編集モードの上部アクションツールバーを描画する。
pub(super) fn render_editor_toolbar(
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

            if readonly::icon_button_form_view(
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

            if readonly::icon_button_search(ui, state.grid_view.search_open, "検索 (F3)").clicked()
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
pub(super) fn render_editor_where_bar(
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

/// 反映（Apply）実行前の確認モーダルを構築する。
pub(super) fn build_apply_confirm_modal(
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
