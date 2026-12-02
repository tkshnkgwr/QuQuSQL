//! メインウィンドウ全体の 2×2 スプリットペイン・メニュー・ツールバー・本番警告バナーを描画するモジュール。

use crate::browser::{render_object_detail_pane, render_object_list_pane};
use crate::dialogs::{
    BindSubmitResult, open_disconnect_confirm, open_settings_dialog, render_bind_dialog,
    render_confirm_modal, render_login_dialog, render_settings_dialog, render_version_dialog,
};
use crate::editor::{
    format_active_sql, indent_selection, refresh_completion_items, render_editor_pane,
    toggle_block_comment, toggle_line_comment, transform_selection_case,
};
use crate::grid::render_result_grid;
use crate::state::{
    AppAction, BottomTab, ConfirmAction, ConfirmModal, SqlTab, UiState,
};
use crate::theme::{AppTheme, env_color, profile_accent_color};
use egui::{Align, Color32, Key, Modifiers, RichText, Sense, Ui};
use ququ_core::{
    LineEnding, SqlDialect, SqlLibNode, TextEncoding, detect_and_decode_text, encode_text,
};
use ququ_sql::{
    BindValue, BindValueType, StatementKind, analyze_statement, apply_bind_variables,
    extract_bind_directives_from_script, extract_bind_variables, is_dml_without_where,
    parameter_hint_at_cursor, split_statements, statement_at_offset,
};
use std::fs;

/// メイン UI 全体を描画し、発生したユーザーアクション一覧を返す。
pub fn render_main_ui(ctx: &egui::Context, state: &mut UiState, theme: &AppTheme) -> Vec<AppAction> {
    let mut actions = Vec::new();

    handle_shortcuts(ctx, state, &mut actions);

    // 1. 最上部の環境識別アクセントライン + メニューバー
    egui::TopBottomPanel::top("menu_bar_panel").show(ctx, |ui| {
        if let Some(prof) = &state.active_profile {
            let accent = profile_accent_color(prof);
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 3.0), Sense::hover());
            ui.painter().rect_filled(rect, 0.0, accent);
        }

        egui::menu::bar(ui, |ui| {
            ui.menu_button("ファイル(F)", |ui| {
                if ui.button("新規 SQL タブ (Ctrl+N)").clicked() {
                    state.add_new_tab();
                    ui.close_menu();
                }
                if ui.button("SQL ファイルを開く... (Ctrl+O)").clicked() {
                    open_sql_file(state);
                    ui.close_menu();
                }
                if ui.button("保存 (Ctrl+S)").clicked() {
                    save_active_tab(state, false);
                    ui.close_menu();
                }
                if ui.button("名前を付けて保存...").clicked() {
                    save_active_tab(state, true);
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("終了").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    ui.close_menu();
                }
            });

            ui.menu_button("編集(E)", |ui| {
                if ui.button("検索... (Ctrl+F)").clicked() {
                    state.find_replace.open = true;
                    state.find_replace.show_replace = false;
                    ui.close_menu();
                }
                if ui.button("置換... (Ctrl+H)").clicked() {
                    state.find_replace.open = true;
                    state.find_replace.show_replace = true;
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("行コメント切替 (-- / Ctrl+/)").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        toggle_line_comment(tab);
                    }
                    ui.close_menu();
                }
                if ui.button("ブロックコメント切替 (/* ... */)").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        toggle_block_comment(tab);
                    }
                    ui.close_menu();
                }
                if ui.button("インデントを増やす").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        indent_selection(tab, false);
                    }
                    ui.close_menu();
                }
                if ui.button("インデントを減らす").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        indent_selection(tab, true);
                    }
                    ui.close_menu();
                }
                if ui.button("選択範囲を大文字へ変換").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        transform_selection_case(tab, true);
                    }
                    ui.close_menu();
                }
                if ui.button("選択範囲を小文字へ変換").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        transform_selection_case(tab, false);
                    }
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("SQL を整形 (Ctrl+Shift+F)").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        format_active_sql(tab);
                        state.status_notice = Some("SQL を整形しました。".to_string());
                    }
                    ui.close_menu();
                }
                if ui.button("コード補完を表示 (Ctrl+Space)").clicked() {
                    if let Some(tab) = state.tabs.get(state.active_tab) {
                        refresh_completion_items(
                            tab,
                            &mut state.completion,
                            &state.objects,
                            &state.selected_owner,
                            &mut actions,
                        );
                        state.completion.open = !state.completion.items.is_empty();
                        state.completion.selected_idx = 0;
                    }
                    ui.close_menu();
                }
                if ui.button("パラメータヒントを表示 (Ctrl+Shift+Space)").clicked() {
                    if let Some(tab) = state.active_tab_ref() {
                        state.completion.param_hint =
                            parameter_hint_at_cursor(&tab.text, tab.cursor_byte_offset)
                                .map(|h| format!("{} — {}", h.signature, h.description))
                                .or_else(|| {
                                    Some("カーソル位置に関数呼び出しが見つかりません。".to_string())
                                });
                    }
                    ui.close_menu();
                }
            });

            ui.menu_button("SQL(Q)", |ui| {
                let connected = state.active_profile.is_some();
                if ui
                    .add_enabled(
                        connected && !state.busy,
                        egui::Button::new("▶ 実行 (F5 / Ctrl+Enter)"),
                    )
                    .clicked()
                {
                    request_execute_current_sql(state, &mut actions);
                    ui.close_menu();
                }
                if ui
                    .add_enabled(
                        connected && !state.busy,
                        egui::Button::new("▶▶ スクリプト全体を実行 (Ctrl+Shift+Enter)"),
                    )
                    .clicked()
                {
                    request_execute_script(state, &mut actions);
                    ui.close_menu();
                }
                if ui
                    .add_enabled(state.busy, egui::Button::new("⏹ 実行中断 (Esc)"))
                    .clicked()
                {
                    actions.push(AppAction::CancelQuery);
                    ui.close_menu();
                }
                if ui
                    .add_enabled(
                        connected && !state.busy,
                        egui::Button::new("実行計画を表示 (F9)"),
                    )
                    .clicked()
                {
                    request_explain_plan(state, &mut actions);
                    ui.close_menu();
                }
                ui.separator();
                if ui
                    .add_enabled(
                        connected && !state.busy && !state.read_only_session,
                        egui::Button::new("Commit"),
                    )
                    .clicked()
                {
                    request_commit(state, &mut actions);
                    ui.close_menu();
                }
                if ui
                    .add_enabled(connected && !state.busy, egui::Button::new("Rollback"))
                    .clicked()
                {
                    actions.push(AppAction::Rollback);
                    ui.close_menu();
                }
            });

            ui.menu_button("表示(V)", |ui| {
                if ui
                    .checkbox(&mut state.window_state.show_browser, "オブジェクトブラウザ (F8)")
                    .clicked()
                {
                    ui.close_menu();
                }
                if ui
                    .checkbox(&mut state.editor_opts.show_ruler, "上部カラムルーラーを表示")
                    .clicked()
                {
                    ui.close_menu();
                }
                if ui
                    .checkbox(&mut state.editor_opts.show_invisibles, "空白・タブを可視化")
                    .clicked()
                {
                    ui.close_menu();
                }
                if ui
                    .checkbox(&mut state.config.dark_mode, "ダークテーマ")
                    .clicked()
                {
                    actions.push(AppAction::SaveConfig);
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("設定... (Ctrl+,)").clicked() {
                    open_settings_dialog(state);
                    ui.close_menu();
                }
            });

            ui.menu_button("接続(C)", |ui| {
                if ui.button("接続 / 切替...").clicked() {
                    state.login_dialog.open = true;
                    ui.close_menu();
                }
                if ui
                    .add_enabled(state.active_profile.is_some(), egui::Button::new("切断"))
                    .clicked()
                {
                    if state.uncommitted_count > 0 {
                        open_disconnect_confirm(state);
                    } else {
                        actions.push(AppAction::Disconnect);
                    }
                    ui.close_menu();
                }
            });

            ui.menu_button("ヘルプ(H)", |ui| {
                if ui.button("バージョン情報...").clicked() {
                    state.show_version_dialog = true;
                    ui.close_menu();
                }
            });
        });
    });

    // 2. 本番環境接続時の赤系常時警告バナー（誤爆防止の要）
    if let Some(prof) = state.active_profile.clone()
        && prof.env.is_production()
    {
        egui::TopBottomPanel::top("prod_warning_banner")
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgb(195, 25, 35))
                    .inner_margin(egui::Margin::symmetric(10, 5)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "⚠ 本番環境に接続中: {} ({})   [状態: {}]",
                            prof.name,
                            prof.display_target(),
                            if state.read_only_session {
                                "読み取り専用"
                            } else {
                                "更新許可 (注意!)"
                            }
                        ))
                        .strong()
                        .color(Color32::WHITE),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let toggle_text = if state.read_only_session {
                            "更新ロックを解除"
                        } else {
                            "読み取り専用に戻す"
                        };
                        if ui.button(RichText::new(toggle_text).small().strong()).clicked() {
                            state.read_only_session = !state.read_only_session;
                        }
                    });
                });
            });
    }

    // 3. ツールバー
    egui::TopBottomPanel::top("toolbar_panel").show(ctx, |ui| {
        ui.horizontal(|ui| {
            if ui.button("新規").clicked() {
                state.add_new_tab();
            }
            if ui.button("開く").clicked() {
                open_sql_file(state);
            }
            if ui.button("保存").clicked() {
                save_active_tab(state, false);
            }
            ui.separator();

            let connected = state.active_profile.is_some();
            if ui
                .add_enabled(connected && !state.busy, egui::Button::new("▶ 実行 (F5)"))
                .clicked()
            {
                request_execute_current_sql(state, &mut actions);
            }
            if ui
                .add_enabled(connected && !state.busy, egui::Button::new("▶▶ 全実行"))
                .on_hover_text("スクリプト全体を一括実行 (Ctrl+Shift+Enter)")
                .clicked()
            {
                request_execute_script(state, &mut actions);
            }
            if state.busy {
                let stop_btn = egui::Button::new(
                    RichText::new("⏹ 停止 (Esc)").color(Color32::WHITE).strong(),
                )
                .fill(Color32::from_rgb(200, 45, 45));
                if ui
                    .add(stop_btn)
                    .on_hover_text("実行中のクエリを中断します (Esc)")
                    .clicked()
                {
                    actions.push(AppAction::CancelQuery);
                }
            }
            if ui
                .add_enabled(
                    connected && !state.busy && !state.read_only_session,
                    egui::Button::new("Commit"),
                )
                .clicked()
            {
                request_commit(state, &mut actions);
            }
            if ui
                .add_enabled(connected && !state.busy, egui::Button::new("Rollback"))
                .clicked()
            {
                actions.push(AppAction::Rollback);
            }
            if ui
                .add_enabled(connected && !state.busy, egui::Button::new("実行計画"))
                .on_hover_text("カーソル位置の SQL の実行計画 (Explain Plan) を表示 (F9)")
                .clicked()
            {
                request_explain_plan(state, &mut actions);
            }
            ui.separator();

            if ui
                .button("SQL整形")
                .on_hover_text("選択範囲またはタブ全体の SQL を整形 (Ctrl+Shift+F)")
                .clicked()
            {
                if let Some(tab) = state.active_tab_mut() {
                    format_active_sql(tab);
                    state.status_notice = Some("SQL を整形しました。".to_string());
                }
            }
            if ui.button("検索/置換").clicked() {
                state.find_replace.open = !state.find_replace.open;
            }
            if ui.button("ブラウザ(F8)").clicked() {
                state.window_state.show_browser = !state.window_state.show_browser;
            }

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.button("設定...").clicked() {
                    open_settings_dialog(state);
                }
                if ui.button("接続設定...").clicked() {
                    state.login_dialog.open = true;
                }
                if let Some(prof) = &state.active_profile {
                    let badge_bg = profile_accent_color(prof);
                    egui::Frame::NONE
                        .fill(badge_bg)
                        .corner_radius(3.0)
                        .inner_margin(egui::Margin::symmetric(8, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("{} {}", prof.env.badge_text(), prof.name))
                                    .small()
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                        });
                }
            });
        });
    });

    // 4. 最下部ステータスバー
    egui::TopBottomPanel::bottom("status_bar_panel").show(ctx, |ui| {
        ui.horizontal(|ui| {
            let mut change_enc: Option<TextEncoding> = None;
            let mut change_eol: Option<LineEnding> = None;
            if let Some(tab) = state.active_tab_ref() {
                ui.menu_button(RichText::new(&tab.encoding_label).small(), |ui| {
                    ui.label(RichText::new("保存時の文字コード").small().strong());
                    let cur_enc = TextEncoding::from_id(&tab.encoding);
                    for &enc in TextEncoding::all() {
                        if ui.selectable_label(cur_enc == enc, enc.label()).clicked() {
                            change_enc = Some(enc);
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("保存時の改行コード").small().strong());
                    let cur_eol = LineEnding::from_id(&tab.line_ending);
                    for &eol in LineEnding::all() {
                        if ui.selectable_label(cur_eol == eol, eol.label()).clicked() {
                            change_eol = Some(eol);
                            ui.close_menu();
                        }
                    }
                });
                ui.separator();
            }
            if let Some(enc) = change_enc
                && let Some(tab) = state.active_tab_mut()
            {
                tab.encoding = enc.as_id().to_string();
                tab.refresh_encoding_label();
                tab.dirty = true;
                state.status_notice = Some(format!("文字コードを {} に変更しました。", enc.label()));
            }
            if let Some(eol) = change_eol
                && let Some(tab) = state.active_tab_mut()
            {
                tab.line_ending = eol.as_id().to_string();
                tab.refresh_encoding_label();
                tab.dirty = true;
                state.status_notice = Some(format!("改行コードを {} に変更しました。", eol.label()));
            }

            match &state.active_profile {
                Some(prof) => {
                    let label = format!("● {}", prof.display_target());
                    let color = if prof.env.is_production() {
                        Color32::from_rgb(209, 36, 47)
                    } else {
                        env_color(prof.env)
                    };
                    ui.label(RichText::new(label).small().strong().color(color));
                }
                None => {
                    ui.label(RichText::new("○ 未接続").small().color(Color32::GRAY));
                }
            }
            ui.separator();

            if state.uncommitted_count > 0 {
                ui.label(
                    RichText::new(format!("Tx: 未コミット ({}件)", state.uncommitted_count))
                        .small()
                        .strong()
                        .color(Color32::from_rgb(191, 100, 0)),
                );
            } else {
                ui.label(RichText::new("Tx: Clean").small().color(Color32::GRAY));
            }
            ui.separator();

            if state.busy {
                ui.spinner();
                ui.label(RichText::new("実行中...").small());
            } else if let Some(notice) = &state.status_notice {
                ui.label(RichText::new(notice).small());
            }

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if let Some(tab) = state.active_tab_ref() {
                    ui.label(
                        RichText::new(format!("{} 行, {} 列", tab.cursor_line, tab.cursor_col))
                            .small(),
                    );
                }
                if let Some(stats) = state.active_selection_stats() {
                    ui.separator();
                    let text = if stats.numeric_count > 0 {
                        let avg = stats.avg.unwrap_or(0.0);
                        let min = stats.min.unwrap_or(0.0);
                        let max = stats.max.unwrap_or(0.0);
                        format!(
                            "選択: {}セル (非NULL:{}) | 数値:{} | 合計:{} | 平均:{} | 最小:{} | 最大:{}",
                            stats.cell_count,
                            stats.non_null_count,
                            stats.numeric_count,
                            format_stat_num(stats.sum),
                            format_stat_num(avg),
                            format_stat_num(min),
                            format_stat_num(max),
                        )
                    } else {
                        format!(
                            "選択: {}セル (非NULL: {})",
                            stats.cell_count, stats.non_null_count
                        )
                    };
                    // 末尾の .0000 だけの整数見栄えを軽く調整する代わりにシンプルに表示
                    ui.label(RichText::new(text).small().color(Color32::from_rgb(0, 102, 180)));
                }
            });
        });
    });

    // 5. メイン 2×2 スプリットペイン
    egui::CentralPanel::default().show(ctx, |ui| {
        let total_rect = ui.available_rect_before_wrap();
        let splitter_thickness = 5.0;

        if state.window_state.show_browser {
            let left_w = (total_rect.width() * state.window_state.left_panel_ratio)
                .clamp(280.0, (total_rect.width() - 220.0).max(280.0));
            let split_x = total_rect.left() + left_w;
            let right_w = (total_rect.width() - left_w - splitter_thickness).max(160.0);

            let left_rect =
                egui::Rect::from_min_size(total_rect.min, egui::vec2(left_w, total_rect.height()));
            let v_split_rect = egui::Rect::from_min_size(
                egui::pos2(split_x, total_rect.top()),
                egui::vec2(splitter_thickness, total_rect.height()),
            );
            let right_rect = egui::Rect::from_min_size(
                egui::pos2(split_x + splitter_thickness, total_rect.top()),
                egui::vec2(right_w, total_rect.height()),
            );

            // 左エリア描画（固有の id_salt を付与してウィジェット ID 衝突を防止）
            ui.allocate_new_ui(
                egui::UiBuilder::new().id_salt("left_area").max_rect(left_rect),
                |ui| {
                    render_left_area(ui, state, theme, &mut actions);
                },
            );

            // 垂直スプリッタ操作
            let v_resp = ui.interact(v_split_rect, ui.id().with("main_v_splitter"), Sense::drag());
            ui.painter().rect_filled(v_split_rect, 0.0, theme.splitter_bg);
            if v_resp.hovered() || v_resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if v_resp.dragged() && total_rect.width() > 0.0 {
                let delta = v_resp.drag_delta().x / total_rect.width();
                state.window_state.left_panel_ratio =
                    (state.window_state.left_panel_ratio + delta).clamp(0.35, 0.85);
            }

            // 右エリア描画
            ui.allocate_new_ui(
                egui::UiBuilder::new().id_salt("right_area").max_rect(right_rect),
                |ui| {
                    render_right_area(ui, state, theme, &mut actions);
                },
            );
        } else {
            render_left_area(ui, state, theme, &mut actions);
        }
    });

    // 6. モーダル（接続ダイアログ・設定ダイアログ・バインド変数入力・安全確認・バージョン情報）
    render_login_dialog(ctx, state, theme, &mut actions);
    render_settings_dialog(ctx, state, &mut actions);
    if let Some(bind_res) = render_bind_dialog(ctx, state) {
        match bind_res {
            BindSubmitResult::Single(sql) => {
                execute_single_sql_with_guards(state, sql, &mut actions);
            }
            BindSubmitResult::Script(stmts) => {
                request_execute_script_statements(state, stmts, &mut actions);
            }
        }
    }
    render_confirm_modal(ctx, state, &mut actions);
    render_version_dialog(ctx, state);

    actions
}

/// 左側上下ペイン（上：SQL タブエディタ / 下：ログ・結果グリッド）を描画する。
fn render_left_area(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let rect = ui.available_rect_before_wrap();
    let splitter_h = 5.0;
    let top_h = (rect.height() * state.window_state.left_split_ratio)
        .clamp(120.0, (rect.height() - 120.0).max(120.0));
    let bottom_h = (rect.height() - top_h - splitter_h).max(100.0);

    let top_rect = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), top_h));
    let split_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.top() + top_h),
        egui::vec2(rect.width(), splitter_h),
    );
    let bottom_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.top() + top_h + splitter_h),
        egui::vec2(rect.width(), bottom_h),
    );

    // 左上ペイン：Zed 風タブバー（横移動ボタン・各タブ閉じるボタン）＋SQL エディタ
    ui.allocate_new_ui(
        egui::UiBuilder::new().id_salt("left_top_pane").max_rect(top_rect),
        |ui| {
            render_sql_tab_bar(ui, state, theme);
            ui.separator();

            let font_size = state.config.font_size;
            let active_idx = state.active_tab;
            if active_idx < state.tabs.len() {
                let mut find_replace = std::mem::take(&mut state.find_replace);
                let mut editor_opts = std::mem::take(&mut state.editor_opts);
                let mut completion = std::mem::take(&mut state.completion);
                let mut pending_jump = state.pending_editor_jump.take();
                let objects_snapshot = state.objects.clone();
                let selected_owner = state.selected_owner.clone();
                render_editor_pane(
                    ui,
                    &mut state.tabs[active_idx],
                    &mut find_replace,
                    &mut editor_opts,
                    &mut completion,
                    &objects_snapshot,
                    &selected_owner,
                    &mut pending_jump,
                    theme,
                    font_size,
                    actions,
                );
                state.find_replace = find_replace;
                state.editor_opts = editor_opts;
                state.completion = completion;
                state.pending_editor_jump = pending_jump;
            }
        },
    );

    // 左上下スプリッタ
    let h_resp = ui.interact(split_rect, ui.id().with("left_h_splitter"), Sense::drag());
    ui.painter().rect_filled(split_rect, 0.0, theme.splitter_bg);
    if h_resp.hovered() || h_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if h_resp.dragged() && rect.height() > 0.0 {
        let delta = h_resp.drag_delta().y / rect.height();
        state.window_state.left_split_ratio =
            (state.window_state.left_split_ratio + delta).clamp(0.2, 0.85);
    }

    // 左下ペイン：ログ / 結果グリッド / 実行計画 / 実行履歴 / SQL ライブラリ
    ui.allocate_new_ui(
        egui::UiBuilder::new().id_salt("left_bottom_pane").max_rect(bottom_rect),
        |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut state.bottom_tab, BottomTab::Log, "ログ");
                let grid_label = match &state.result {
                    Some(rs) => format!("結果グリッド ({}件)", rs.row_count),
                    None => "結果グリッド".to_string(),
                };
                ui.selectable_value(&mut state.bottom_tab, BottomTab::Grid, grid_label);
                ui.selectable_value(&mut state.bottom_tab, BottomTab::Explain, "実行計画");
                ui.selectable_value(
                    &mut state.bottom_tab,
                    BottomTab::History,
                    format!("実行履歴 ({})", state.query_history.len()),
                );
                ui.selectable_value(&mut state.bottom_tab, BottomTab::SqlLib, "SQLライブラリ");
                let grep_label = if state.db_grep_hits.is_empty() {
                    "DB Grep".to_string()
                } else {
                    format!("DB Grep ({})", state.db_grep_hits.len())
                };
                ui.selectable_value(&mut state.bottom_tab, BottomTab::DbGrep, grep_label);
            });
            ui.separator();

            match state.bottom_tab {
                BottomTab::Log => render_log_pane(ui, state, theme),
                BottomTab::Grid => render_result_grid(ui, state, theme, actions),
                BottomTab::Explain => render_explain_pane(ui, state, theme),
                BottomTab::History => render_history_pane(ui, state, theme, actions),
                BottomTab::SqlLib => render_sql_lib_pane(ui, state, theme, actions),
                BottomTab::DbGrep => render_db_grep_pane(ui, state, theme, actions),
            }
        },
    );
}

/// Zed 風の SQL タブバー（左右移動ボタン・横スクロール・各タブ閉じるボタン）を描画する。
fn render_sql_tab_bar(ui: &mut Ui, state: &mut UiState, theme: &AppTheme) {
    let tab_count = state.tabs.len();
    let mut switch_to = None;
    let mut close_idx = None;
    let mut dup_idx = None;
    let mut move_left_idx = None;
    let mut move_right_idx = None;
    let mut scroll_delta = 0.0_f32;
    let mut add_tab = false;

    let bar_bg = if theme.dark_mode {
        Color32::from_rgb(36, 39, 46)
    } else {
        Color32::from_rgb(236, 238, 242)
    };
    let inactive_bg = if theme.dark_mode {
        Color32::from_rgb(42, 46, 54)
    } else {
        Color32::from_rgb(228, 231, 236)
    };
    let border_color = theme.splitter_bg;
    let accent_color = Color32::from_rgb(56, 132, 244);

    egui::Frame::NONE
        .fill(bar_bg)
        .inner_margin(egui::Margin::symmetric(2, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;

                // Zed 風の左端横移動ボタン（← / →）
                let nav_btn_size = egui::vec2(22.0, 24.0);
                let left_btn = egui::Button::new(RichText::new("←").small())
                    .min_size(nav_btn_size)
                    .fill(inactive_bg);
                if ui
                    .add(left_btn)
                    .on_hover_text("タブを左へスクロール")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    scroll_delta -= 160.0;
                }

                let right_btn = egui::Button::new(RichText::new("→").small())
                    .min_size(nav_btn_size)
                    .fill(inactive_bg);
                if ui
                    .add(right_btn)
                    .on_hover_text("タブを右へスクロール")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    scroll_delta += 160.0;
                }

                // 右端の「+」ボタン分を除いた中央領域で横スクロールする
                let scroll_width = (ui.available_width() - 28.0).max(40.0);
                ui.allocate_ui(egui::vec2(scroll_width, 26.0), |ui| {
                    let target_offset = (state.tab_scroll_offset + scroll_delta).max(0.0);
                    let scroll_out = egui::ScrollArea::horizontal()
                        .id_salt("sql_tab_bar_scroll")
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                        )
                        .scroll_offset(egui::vec2(target_offset, 0.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (idx, tab) in state.tabs.iter().enumerate() {
                                    let is_active = state.active_tab == idx;
                                    let bg = if is_active {
                                        theme.editor_bg
                                    } else {
                                        inactive_bg
                                    };
                                    let title = if tab.dirty {
                                        format!("{} *", tab.title)
                                    } else {
                                        tab.title.clone()
                                    };

                                    let frame_resp = egui::Frame::NONE
                                        .fill(bg)
                                        .stroke(egui::Stroke::new(1.0_f32, border_color))
                                        .inner_margin(egui::Margin::symmetric(8, 3))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                let text_color = if is_active {
                                                    theme.identifier
                                                } else {
                                                    theme.null_fg
                                                };
                                                let lbl = ui
                                                    .add(
                                                        egui::Label::new(
                                                            RichText::new(title)
                                                                .small()
                                                                .color(text_color),
                                                        )
                                                        .selectable(false)
                                                        .sense(Sense::click()),
                                                    )
                                                    .on_hover_cursor(
                                                        egui::CursorIcon::PointingHand,
                                                    );
                                                if lbl.clicked() {
                                                    switch_to = Some(idx);
                                                }
                                                lbl.context_menu(|ui| {
                                                    if ui.button("タブを複製").clicked() {
                                                        dup_idx = Some(idx);
                                                        ui.close_menu();
                                                    }
                                                    if ui
                                                        .add_enabled(idx > 0, egui::Button::new("左へ移動"))
                                                        .clicked()
                                                    {
                                                        move_left_idx = Some(idx);
                                                        ui.close_menu();
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            idx + 1 < tab_count,
                                                            egui::Button::new("右へ移動"),
                                                        )
                                                        .clicked()
                                                    {
                                                        move_right_idx = Some(idx);
                                                        ui.close_menu();
                                                    }
                                                    ui.separator();
                                                    if ui
                                                        .add_enabled(
                                                            tab_count > 1,
                                                            egui::Button::new("タブを閉じる"),
                                                        )
                                                        .clicked()
                                                    {
                                                        close_idx = Some(idx);
                                                        ui.close_menu();
                                                    }
                                                });

                                                // Zed 風の各タブ閉じるボタン（×）
                                                let close_btn = egui::Button::new(
                                                    RichText::new("×").small().color(text_color),
                                                )
                                                .frame(false);
                                                if ui
                                                    .add_enabled(tab_count > 1, close_btn)
                                                    .on_hover_text("タブを閉じる")
                                                    .on_hover_cursor(
                                                        egui::CursorIcon::PointingHand,
                                                    )
                                                    .clicked()
                                                {
                                                    close_idx = Some(idx);
                                                }
                                            });
                                        });

                                    // アクティブタブの上辺にアクセントラインを描画する
                                    if is_active {
                                        let r = frame_resp.response.rect;
                                        ui.painter().line_segment(
                                            [
                                                egui::pos2(r.left(), r.top() + 1.0),
                                                egui::pos2(r.right(), r.top() + 1.0),
                                            ],
                                            egui::Stroke::new(2.0_f32, accent_color),
                                        );
                                    }
                                }
                            });
                        });
                    let max_scroll =
                        (scroll_out.content_size.x - scroll_out.inner_rect.width()).max(0.0);
                    state.tab_scroll_offset = scroll_out.state.offset.x.clamp(0.0, max_scroll);
                });

                if ui
                    .add(
                        egui::Button::new(RichText::new("+").small())
                            .min_size(nav_btn_size)
                            .fill(inactive_bg),
                    )
                    .on_hover_text("新しい SQL タブ")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    add_tab = true;
                }
            });
        });

    if let Some(i) = switch_to {
        state.active_tab = i;
    }
    if let Some(i) = dup_idx {
        state.duplicate_tab(i);
    }
    if let Some(i) = move_left_idx {
        state.move_tab_left(i);
    }
    if let Some(i) = move_right_idx {
        state.move_tab_right(i);
    }
    if let Some(i) = close_idx {
        state.close_tab(i);
    }
    if add_tab {
        state.add_new_tab();
        // 新規タブが見切れないよう右端方向へ少し寄せる
        state.tab_scroll_offset += 200.0;
    }
}

/// 左下ペインの実行ログタブを描画する（エラー行クリックでエディタジャンプ、右クリックでコピー・クリア）。
fn render_log_pane(ui: &mut Ui, state: &mut UiState, theme: &AppTheme) {
    let mut copy_logs = false;
    let mut clear_logs = false;
    let mut jump_target: Option<(usize, usize)> = None;
    let editor_text = state
        .active_tab_ref()
        .map(|t| t.text.clone())
        .unwrap_or_default();
    let log_rect = ui.available_rect_before_wrap();

    egui::ScrollArea::both()
        .id_salt("query_log_scroll")
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.logs.is_empty() {
                ui.label(
                    RichText::new("実行ログはまだありません。（右クリックでメニュー表示）")
                        .small()
                        .color(theme.null_fg),
                );
            } else {
                for entry in &state.logs {
                    ui.label(
                        RichText::new(format!("-- {}", entry.timestamp))
                            .monospace()
                            .color(theme.log_timestamp),
                    );
                    ui.label(RichText::new(&entry.sql).monospace());
                    let summary_color = if entry.is_error {
                        theme.log_error
                    } else {
                        theme.identifier
                    };
                    if entry.is_error
                        && let Some((line, col)) =
                            extract_error_location(&entry.summary, &editor_text)
                    {
                        let resp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{}  [→ {}行 {}列へジャンプ]",
                                        entry.summary, line, col
                                    ))
                                    .monospace()
                                    .underline()
                                    .color(summary_color),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "クリックでエディタの {line} 行 {col} 列へ移動します"
                            ));
                        if resp.clicked() {
                            jump_target = Some((line, col));
                        }
                    } else {
                        ui.label(
                            RichText::new(&entry.summary)
                                .monospace()
                                .color(summary_color),
                        );
                    }
                    ui.label(
                        RichText::new(
                            "------------------------------------------------------------",
                        )
                        .monospace()
                        .color(theme.null_fg),
                    );
                }
            }
        });

    if let Some((line, col)) = jump_target {
        state.pending_editor_jump = Some((line, col));
        state.status_notice = Some(format!("エラー箇所 ({line} 行, {col} 列) へ移動しました。"));
    }

    // ペイン全体（右側の余白を含む）のどこを右クリックしてもメニューを開く
    let resp = ui.interact(
        log_rect,
        ui.id().with("log_pane_context_area"),
        Sense::click(),
    );
    resp.context_menu(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if ui
            .add_enabled(!state.logs.is_empty(), egui::Button::new("ログのコピー"))
            .clicked()
        {
            copy_logs = true;
            ui.close_menu();
        }
        if ui
            .add_enabled(!state.logs.is_empty(), egui::Button::new("ログのクリア"))
            .clicked()
        {
            clear_logs = true;
            ui.close_menu();
        }
    });

    if copy_logs {
        let text = format_logs_text(&state.logs);
        ui.ctx().copy_text(text);
        state.status_notice = Some("実行ログをクリップボードへコピーしました。".to_string());
    }
    if clear_logs {
        state.logs.clear();
        state.status_notice = Some("実行ログをクリアしました。".to_string());
    }
}

/// 左下ペイン：実行計画（Explain Plan）タブを描画する。
fn render_explain_pane(ui: &mut Ui, state: &mut UiState, theme: &AppTheme) {
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!state.explain_plan_text.is_empty(), egui::Button::new("コピー"))
            .clicked()
        {
            ui.ctx().copy_text(state.explain_plan_text.clone());
            state.status_notice = Some("実行計画をクリップボードへコピーしました。".to_string());
        }
        if ui
            .add_enabled(!state.explain_plan_text.is_empty(), egui::Button::new("クリア"))
            .clicked()
        {
            state.explain_plan_text.clear();
        }
        ui.label(
            RichText::new("F9 またはツールバー「実行計画」でカーソル位置の SQL を解析します")
                .small()
                .color(theme.null_fg),
        );
    });
    ui.separator();

    egui::ScrollArea::both()
        .id_salt("explain_plan_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.explain_plan_text.is_empty() {
                ui.label(
                    RichText::new("実行計画はまだ取得されていません。")
                        .small()
                        .color(theme.null_fg),
                );
            } else {
                let mut text_view = state.explain_plan_text.as_str();
                ui.add(
                    egui::TextEdit::multiline(&mut text_view)
                        .code_editor()
                        .frame(false)
                        .desired_width(f32::INFINITY),
                );
            }
        });
}

/// 左下ペイン：SQL 実行履歴タブ（検索・挿入・新規タブで開く・クリア）を描画する。
fn render_history_pane(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("検索:").small());
        ui.add(
            egui::TextEdit::singleline(&mut state.history_filter)
                .desired_width(240.0)
                .hint_text("SQL や接続先で絞り込み..."),
        );
        if !state.history_filter.is_empty() && ui.small_button("×").clicked() {
            state.history_filter.clear();
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled(!state.query_history.is_empty(), egui::Button::new("履歴クリア"))
                .clicked()
            {
                actions.push(AppAction::ClearQueryHistory);
            }
        });
    });
    ui.separator();

    let needle = state.history_filter.trim().to_ascii_lowercase();
    let mut insert_sql: Option<String> = None;
    let mut open_new_tab_sql: Option<String> = None;
    let mut copy_sql: Option<String> = None;

    egui::ScrollArea::vertical()
        .id_salt("query_history_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let filtered: Vec<_> = state
                .query_history
                .iter()
                .filter(|h| {
                    needle.is_empty()
                        || h.sql.to_ascii_lowercase().contains(&needle)
                        || h.target.to_ascii_lowercase().contains(&needle)
                        || h.summary.to_ascii_lowercase().contains(&needle)
                })
                .collect();

            if filtered.is_empty() {
                ui.label(
                    RichText::new("一致する実行履歴はありません。")
                        .small()
                        .color(theme.null_fg),
                );
                return;
            }

            for entry in filtered {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(4, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{} [{}]", entry.executed_at, entry.target))
                                    .small()
                                    .color(theme.log_timestamp),
                            );
                            let sum_color = if entry.is_error {
                                theme.log_error
                            } else {
                                theme.null_fg
                            };
                            ui.label(RichText::new(&entry.summary).small().color(sum_color));
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("コピー").clicked() {
                                    copy_sql = Some(entry.sql.clone());
                                }
                                if ui.small_button("新規タブ").clicked() {
                                    open_new_tab_sql = Some(entry.sql.clone());
                                }
                                if ui.small_button("挿入").clicked() {
                                    insert_sql = Some(entry.sql.clone());
                                }
                            });
                        });
                        let preview = entry.sql.lines().take(3).collect::<Vec<_>>().join(" ");
                        ui.label(RichText::new(preview).monospace().small());
                    });
                ui.separator();
            }
        });

    if let Some(sql) = insert_sql {
        state.insert_into_active_editor(&format!("{sql}\n"));
        state.status_notice = Some("履歴から SQL をエディタへ挿入しました。".to_string());
    }
    if let Some(sql) = open_new_tab_sql {
        state.add_tab_with_content("History.sql", sql, true);
        state.status_notice = Some("履歴から新規 SQL タブを開きました。".to_string());
    }
    if let Some(sql) = copy_sql {
        ui.ctx().copy_text(sql);
        state.status_notice = Some("履歴の SQL をコピーしました。".to_string());
    }
}

/// 左下ペイン：SQL ライブラリタブ（`%APPDATA%\QuQuSQL\sql_lib\` ツリー表示）を描画する。
fn render_sql_lib_pane(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("検索:").small());
        ui.add(
            egui::TextEdit::singleline(&mut state.sql_lib_filter)
                .desired_width(200.0)
                .hint_text("ファイル名で絞り込み..."),
        );
        if ui.small_button("再読込").clicked() {
            actions.push(AppAction::RefreshSqlLib);
        }
        if ui.small_button("フォルダを開く").clicked() {
            actions.push(AppAction::OpenSqlLibDir);
        }
    });
    ui.separator();

    let filter = state.sql_lib_filter.trim().to_ascii_lowercase();
    let nodes = state.sql_lib_nodes.clone();
    let mut insert_path: Option<std::path::PathBuf> = None;
    let mut open_tab_path: Option<std::path::PathBuf> = None;

    egui::ScrollArea::vertical()
        .id_salt("sql_lib_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if nodes.is_empty() {
                ui.label(
                    RichText::new(
                        "SQL ライブラリ（%APPDATA%\\QuQuSQL\\sql_lib\\）に .sql ファイルがありません。「フォルダを開く」からファイルを配置して「再読込」を押してください。",
                    )
                    .small()
                    .color(theme.null_fg),
                );
                return;
            }
            render_sql_lib_nodes(ui, &nodes, &filter, &mut insert_path, &mut open_tab_path);
        });

    if let Some(path) = insert_path
        && let Ok(bytes) = fs::read(&path)
    {
        let (text, _, _) = decode_sql_bytes(&bytes, &state.config.default_line_ending);
        state.insert_into_active_editor(&text);
        state.status_notice = Some(format!(
            "SQL ライブラリ「{}」を挿入しました。",
            path.file_name().and_then(|s| s.to_str()).unwrap_or("")
        ));
    }
    if let Some(path) = open_tab_path
        && let Ok(bytes) = fs::read(&path)
    {
        let (text, enc, eol) = decode_sql_bytes(&bytes, &state.config.default_line_ending);
        let id = state.next_tab_id;
        state.next_tab_id += 1;
        let title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Lib.sql")
            .to_string();
        let mut tab = SqlTab::new_with_format(id, title, text, &enc, &eol);
        tab.file_path = Some(path);
        state.tabs.push(tab);
        state.active_tab = state.tabs.len() - 1;
    }
}

/// SQL ライブラリツリーを再帰描画する補助関数。
fn render_sql_lib_nodes(
    ui: &mut Ui,
    nodes: &[SqlLibNode],
    filter: &str,
    insert_path: &mut Option<std::path::PathBuf>,
    open_tab_path: &mut Option<std::path::PathBuf>,
) {
    for node in nodes {
        match node {
            SqlLibNode::Dir { name, children, .. } => {
                egui::CollapsingHeader::new(format!("📁 {name}"))
                    .default_open(true)
                    .show(ui, |ui| {
                        render_sql_lib_nodes(ui, children, filter, insert_path, open_tab_path);
                    });
            }
            SqlLibNode::File { name, path } => {
                if !filter.is_empty() && !name.to_ascii_lowercase().contains(filter) {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("📄 {name}")).monospace().small());
                    if ui.small_button("挿入").clicked() {
                        *insert_path = Some(path.clone());
                    }
                    if ui.small_button("開く").clicked() {
                        *open_tab_path = Some(path.clone());
                    }
                });
            }
        }
    }
}

/// 左下ペイン：DB 内 Grep タブ（ソース・テーブル/カラム名・コメント横断検索）を描画する。
fn render_db_grep_pane(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let connected = state.active_profile.is_some();
    let mut trigger_search = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("キーワード:").small());
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.db_grep_keyword)
                .desired_width(240.0)
                .hint_text("テーブル名・カラム名・ソース内を検索..."),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            trigger_search = true;
        }
        if ui
            .add_enabled(
                connected && !state.busy && !state.db_grep_keyword.trim().is_empty(),
                egui::Button::new("🔍 検索"),
            )
            .clicked()
        {
            trigger_search = true;
        }
        if !state.db_grep_hits.is_empty() && ui.small_button("クリア").clicked() {
            state.db_grep_hits.clear();
        }
        ui.label(
            RichText::new(format!(
                "対象スキーマ: {}",
                if state.selected_owner.is_empty() {
                    "(全体)"
                } else {
                    &state.selected_owner
                }
            ))
            .small()
            .color(theme.null_fg),
        );
    });

    if trigger_search && connected && !state.busy && !state.db_grep_keyword.trim().is_empty() {
        actions.push(AppAction::DbGrep {
            owner: state.selected_owner.clone(),
            keyword: state.db_grep_keyword.trim().to_string(),
        });
    }

    ui.separator();

    if state.db_grep_hits.is_empty() {
        ui.label(
            RichText::new("検索キーワードを入力して「🔍 検索」を押すと、ソース・テーブル・カラム・コメントを横断検索します。")
                .small()
                .color(theme.null_fg),
        );
        return;
    }

    let mut load_ddl: Option<(String, ququ_core::ObjectType, String)> = None;
    let mut insert_name: Option<String> = None;

    egui_extras::TableBuilder::new(ui)
        .id_salt("db_grep_result_table")
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(egui_extras::Column::initial(75.0).at_least(50.0).clip(true))
        .column(egui_extras::Column::initial(90.0).at_least(55.0).clip(true))
        .column(egui_extras::Column::initial(145.0).at_least(70.0).clip(true))
        .column(egui_extras::Column::exact(48.0))
        .column(egui_extras::Column::remainder().at_least(120.0).clip(true))
        .column(egui_extras::Column::exact(105.0))
        .header(22.0, |mut h| {
            h.col(|ui| { ui.strong("区分"); });
            h.col(|ui| { ui.strong("種別"); });
            h.col(|ui| { ui.strong("オブジェクト名"); });
            h.col(|ui| { ui.strong("行"); });
            h.col(|ui| { ui.strong("一致内容"); });
            h.col(|ui| { ui.strong("操作"); });
        })
        .body(|body| {
            body.rows(22.0, state.db_grep_hits.len(), |mut row| {
                let hit = &state.db_grep_hits[row.index()];
                row.col(|ui| { ui.label(RichText::new(&hit.category).small()); });
                row.col(|ui| { ui.label(RichText::new(&hit.object_type).small()); });
                row.col(|ui| { ui.strong(&hit.object_name); });
                row.col(|ui| {
                    if let Some(ln) = hit.line_no {
                        ui.label(RichText::new(ln.to_string()).small());
                    }
                });
                row.col(|ui| { ui.label(RichText::new(&hit.matched_text).monospace().small()); });
                row.col(|ui| {
                    if ui.small_button("挿入").clicked() {
                        insert_name = Some(hit.object_name.clone());
                    }
                    if ui.small_button("DDL").clicked() {
                        load_ddl = Some((
                            hit.owner.clone(),
                            ququ_core::ObjectType::from_db_str(&hit.object_type),
                            hit.object_name.clone(),
                        ));
                    }
                });
            });
        });

    if let Some(name) = insert_name {
        state.insert_into_active_editor(&name);
        state.status_notice = Some(format!("「{name}」をエディタへ挿入しました。"));
    }
    if let Some((owner, object_type, name)) = load_ddl {
        actions.push(AppAction::LoadDdl {
            owner,
            object_type,
            name,
        });
    }
}

/// 実行ログ一覧をクリップボードコピー用のテキストへ整形する。
fn format_logs_text(logs: &[ququ_core::QueryLogEntry]) -> String {
    let mut out = String::new();
    for entry in logs {
        out.push_str(&format!("-- {}\n", entry.timestamp));
        out.push_str(&entry.sql);
        if !entry.sql.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&entry.summary);
        out.push_str("\n------------------------------------------------------------\n");
    }
    out
}

/// 右側上下ペイン（上：オブジェクト一覧 / 下：カラム詳細）を描画する。
fn render_right_area(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let rect = ui.available_rect_before_wrap();
    let splitter_h = 5.0;
    let top_h = (rect.height() * state.window_state.right_split_ratio)
        .clamp(120.0, (rect.height() - 120.0).max(120.0));
    let bottom_h = (rect.height() - top_h - splitter_h).max(100.0);

    let top_rect = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), top_h));
    let split_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.top() + top_h),
        egui::vec2(rect.width(), splitter_h),
    );
    let bottom_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.top() + top_h + splitter_h),
        egui::vec2(rect.width(), bottom_h),
    );

    ui.allocate_new_ui(
        egui::UiBuilder::new().id_salt("right_top_pane").max_rect(top_rect),
        |ui| {
            render_object_list_pane(ui, state, theme, actions);
        },
    );

    let h_resp = ui.interact(split_rect, ui.id().with("right_h_splitter"), Sense::drag());
    ui.painter().rect_filled(split_rect, 0.0, theme.splitter_bg);
    if h_resp.hovered() || h_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if h_resp.dragged() && rect.height() > 0.0 {
        let delta = h_resp.drag_delta().y / rect.height();
        state.window_state.right_split_ratio =
            (state.window_state.right_split_ratio + delta).clamp(0.2, 0.85);
    }

    ui.allocate_new_ui(
        egui::UiBuilder::new().id_salt("right_bottom_pane").max_rect(bottom_rect),
        |ui| {
            render_object_detail_pane(ui, state, theme, actions);
        },
    );
}

/// `config.toml` `[keymap]` の文字列（例: `"F5"`, `"Ctrl+Shift+F"`, `"Ctrl+,"`）を `(Modifiers, Key)` へパースする。
pub fn parse_key_binding(spec: &str) -> Option<(Modifiers, Key)> {
    let mut mods = Modifiers::NONE;
    let mut key: Option<Key> = None;
    for part in spec.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" => mods |= Modifiers::CTRL,
            "shift" => mods |= Modifiers::SHIFT,
            "alt" | "option" => mods |= Modifiers::ALT,
            "enter" | "return" => key = Some(Key::Enter),
            "esc" | "escape" => key = Some(Key::Escape),
            "space" => key = Some(Key::Space),
            "tab" => key = Some(Key::Tab),
            "/" | "slash" => key = Some(Key::Slash),
            "," | "comma" => key = Some(Key::Comma),
            "." | "period" => key = Some(Key::Period),
            "f1" => key = Some(Key::F1),
            "f2" => key = Some(Key::F2),
            "f3" => key = Some(Key::F3),
            "f4" => key = Some(Key::F4),
            "f5" => key = Some(Key::F5),
            "f6" => key = Some(Key::F6),
            "f7" => key = Some(Key::F7),
            "f8" => key = Some(Key::F8),
            "f9" => key = Some(Key::F9),
            "f10" => key = Some(Key::F10),
            "f11" => key = Some(Key::F11),
            "f12" => key = Some(Key::F12),
            other => {
                if other.len() == 1
                    && let Some(k) = Key::from_name(&other.to_ascii_uppercase())
                {
                    key = Some(k);
                }
            }
        }
    }
    key.map(|k| (mods, k))
}

/// 指定キーバインド文字列（不正時はフォールバック）を `InputState` から消費判定する。
fn consume_binding(i: &mut egui::InputState, spec: &str, fallback: (Modifiers, Key)) -> bool {
    let (mods, key) = parse_key_binding(spec).unwrap_or(fallback);
    if mods == Modifiers::NONE {
        i.key_pressed(key)
    } else {
        i.consume_key(mods, key)
    }
}

/// グローバルショートカットキー（`config.toml` `[keymap]` 準拠）を処理する。
fn handle_shortcuts(ctx: &egui::Context, state: &mut UiState, actions: &mut Vec<AppAction>) {
    if state.confirm_modal.is_some()
        || state.login_dialog.open
        || state.settings_dialog.open
        || state.bind_dialog.open
        || state.show_version_dialog
    {
        return;
    }

    let km = state.config.keymap.clone();
    let (
        exec_script_pressed,
        exec_pressed,
        cancel_pressed,
        explain_pressed,
        format_pressed,
        comment_pressed,
        find_pressed,
        replace_pressed,
        new_tab,
        open_file,
        save_file,
        open_settings,
        toggle_browser,
    ) = ctx.input_mut(|i| {
        let exec_script =
            consume_binding(i, &km.execute_script, (Modifiers::CTRL | Modifiers::SHIFT, Key::Enter));
        let exec = consume_binding(i, &km.execute_sql, (Modifiers::NONE, Key::F5))
            || i.consume_key(Modifiers::CTRL, Key::Enter);
        let cancel = state.busy && i.key_pressed(Key::Escape);
        let explain = consume_binding(i, &km.explain_plan, (Modifiers::NONE, Key::F9));
        let fmt = consume_binding(i, &km.format_sql, (Modifiers::CTRL | Modifiers::SHIFT, Key::F));
        let cmt = consume_binding(i, &km.toggle_comment, (Modifiers::CTRL, Key::Slash));
        let find = consume_binding(i, &km.find, (Modifiers::CTRL, Key::F));
        let repl = consume_binding(i, &km.replace, (Modifiers::CTRL, Key::H));
        let new_t = i.consume_key(Modifiers::CTRL, Key::N);
        let open_f = i.consume_key(Modifiers::CTRL, Key::O);
        let save_f = i.consume_key(Modifiers::CTRL, Key::S);
        let settings = consume_binding(i, &km.open_settings, (Modifiers::CTRL, Key::Comma));
        let tog_b = consume_binding(i, &km.toggle_browser, (Modifiers::NONE, Key::F8));
        (
            exec_script,
            exec,
            cancel,
            explain,
            fmt,
            cmt,
            find,
            repl,
            new_t,
            open_f,
            save_f,
            settings,
            tog_b,
        )
    });

    if cancel_pressed {
        actions.push(AppAction::CancelQuery);
    }
    if exec_script_pressed && state.active_profile.is_some() && !state.busy {
        request_execute_script(state, actions);
    } else if exec_pressed && state.active_profile.is_some() && !state.busy {
        request_execute_current_sql(state, actions);
    } else if explain_pressed && state.active_profile.is_some() && !state.busy {
        request_explain_plan(state, actions);
    }
    if format_pressed && let Some(tab) = state.active_tab_mut() {
        format_active_sql(tab);
        state.status_notice = Some("SQL を整形しました。".to_string());
    }
    if comment_pressed && let Some(tab) = state.active_tab_mut() {
        toggle_line_comment(tab);
    }
    if find_pressed {
        state.find_replace.open = true;
        state.find_replace.show_replace = false;
    }
    if replace_pressed {
        state.find_replace.open = true;
        state.find_replace.show_replace = true;
    }
    if new_tab {
        state.add_new_tab();
    }
    if open_file {
        open_sql_file(state);
    }
    if save_file {
        save_active_tab(state, false);
    }
    if open_settings {
        open_settings_dialog(state);
    }
    if toggle_browser {
        state.window_state.show_browser = !state.window_state.show_browser;
    }
}

/// カーソル位置または選択範囲の SQL の実行計画（Explain Plan）取得を要求する。
fn request_explain_plan(state: &mut UiState, actions: &mut Vec<AppAction>) {
    let Some(tab) = state.active_tab_ref() else {
        return;
    };
    let raw = if let Some((a, b)) = tab.selection_byte_range {
        tab.text[a.min(tab.text.len())..b.min(tab.text.len())]
            .trim()
            .to_string()
    } else if let Some(stmt) = statement_at_offset(&tab.text, tab.cursor_byte_offset) {
        stmt.sql.to_string()
    } else {
        return;
    };
    let (clean, pre_binds) = extract_bind_directives_from_script(&raw);
    let sql = if pre_binds.is_empty() {
        clean.trim().to_string()
    } else {
        apply_bind_variables(&clean, &pre_binds, current_sql_dialect(state))
            .trim()
            .to_string()
    };
    if sql.is_empty() {
        return;
    }
    state.bottom_tab = BottomTab::Explain;
    actions.push(AppAction::ExplainPlan { sql });
}

fn current_sql_dialect(state: &UiState) -> SqlDialect {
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

/// 選択範囲またはカーソル位置の SQL 文を抽出し、バインド変数検出・各種安全ガードを通した上で実行要求を発行する。
fn request_execute_current_sql(state: &mut UiState, actions: &mut Vec<AppAction>) {
    let Some(tab) = state.active_tab_ref() else {
        return;
    };

    let raw_sql = if let Some((a, b)) = tab.selection_byte_range {
        tab.text[a.min(tab.text.len())..b.min(tab.text.len())]
            .trim()
            .to_string()
    } else if let Some(stmt) = statement_at_offset(&tab.text, tab.cursor_byte_offset) {
        stmt.sql.to_string()
    } else {
        return;
    };

    // タブ全体の `!bind` ディレクティブを先に読み込み、対象文へ適用する
    let (_, tab_binds) = extract_bind_directives_from_script(&tab.text);
    let (clean_sql, local_binds) = extract_bind_directives_from_script(&raw_sql);
    let mut merged_binds = tab_binds;
    merged_binds.extend(local_binds);

    let dialect = current_sql_dialect(state);
    let sql_after_directives = if merged_binds.is_empty() {
        clean_sql.trim().to_string()
    } else {
        apply_bind_variables(&clean_sql, &merged_binds, dialect)
            .trim()
            .to_string()
    };

    if sql_after_directives.is_empty() {
        return;
    }

    // 未解決の `:var_name` バインド変数が残っていれば入力モーダルを開く
    let remaining_vars = extract_bind_variables(&sql_after_directives);
    if !remaining_vars.is_empty() {
        open_bind_dialog_for_single(state, sql_after_directives, remaining_vars);
        return;
    }

    execute_single_sql_with_guards(state, sql_after_directives, actions);
}

/// 単文実行向けのバインド変数入力モーダルを開く（前回入力値を復元）。
fn open_bind_dialog_for_single(state: &mut UiState, sql_template: String, var_names: Vec<String>) {
    let vars = var_names
        .into_iter()
        .map(|name| {
            let prev = state
                .bind_dialog
                .last_values
                .get(&name.to_ascii_lowercase())
                .cloned()
                .unwrap_or(BindValue {
                    value_type: BindValueType::String,
                    raw_value: String::new(),
                });
            (name, prev)
        })
        .collect();
    state.bind_dialog.is_script = false;
    state.bind_dialog.sql_template = sql_template;
    state.bind_dialog.script_statements.clear();
    state.bind_dialog.vars = vars;
    state.bind_dialog.open = true;
}

/// 1 文の展開済み SQL に対し、各種安全ガード（Read-Only・COMMIT・WHERE なし DML・暗黙コミット DDL・本番確認）を通して実行する。
fn execute_single_sql_with_guards(
    state: &mut UiState,
    sql_to_run: String,
    actions: &mut Vec<AppAction>,
) {
    if sql_to_run.is_empty() {
        return;
    }

    let kind = analyze_statement(&sql_to_run);
    let is_prod = state.is_production();
    let confirm_dml_ddl = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_dml_ddl);
    let confirm_commit = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_commit);

    // 読み取り専用セッション中の更新系 SQL ブロック
    if state.read_only_session
        && matches!(
            kind,
            StatementKind::Dml | StatementKind::Ddl | StatementKind::Commit
        )
    {
        state.push_log(
            sql_to_run,
            "エラー: 読み取り専用モードのため更新系 SQL はブロックされました。".to_string(),
            true,
            None,
        );
        state.bottom_tab = BottomTab::Log;
        return;
    }

    // COMMIT 文の確認ガード
    if kind == StatementKind::Commit && (is_prod || confirm_commit) {
        state.confirm_modal = Some(ConfirmModal {
            title: "コミットの確認".to_string(),
            message: if is_prod {
                format!(
                    "本番環境です。未コミットの変更（{}件）を本当にコミットしますか？",
                    state.uncommitted_count
                )
            } else {
                format!(
                    "未コミットの変更（{}件）をコミットしますか？",
                    state.uncommitted_count
                )
            },
            sql_preview: Some(sql_to_run),
            is_danger: is_prod,
            confirm_label: "コミットを実行".to_string(),
            action: ConfirmAction::ProductionCommit {
                uncommitted_count: state.uncommitted_count,
            },
        });
        return;
    }

    // WHERE 句なし UPDATE / DELETE の全件更新・削除ガード
    if kind == StatementKind::Dml
        && state.config.confirm_where_less_dml
        && is_dml_without_where(&sql_to_run)
    {
        state.confirm_modal = Some(ConfirmModal {
            title: "WHERE 句なしの更新/削除を検知".to_string(),
            message: if is_prod {
                "⚠ 本番環境で WHERE 句のない UPDATE / DELETE を実行しようとしています！全件が更新・削除される可能性があります。実行しますか？"
            } else {
                "WHERE 句のない UPDATE / DELETE を実行しようとしています。全件が対象になる可能性があります。実行しますか？"
            }
            .to_string(),
            sql_preview: Some(sql_to_run.clone()),
            is_danger: true,
            confirm_label: "このまま実行".to_string(),
            action: ConfirmAction::DmlWithoutWhere { sql: sql_to_run },
        });
        return;
    }

    // 未コミット変更が残っている状態での DDL 実行（暗黙コミット警告）
    if kind == StatementKind::Ddl && state.uncommitted_count > 0 {
        state.confirm_modal = Some(ConfirmModal {
            title: "DDL 実行による暗黙コミットの警告".to_string(),
            message: format!(
                "未コミットの変更が {} 件残っています。Oracle 等では DDL 実行時に直前までの変更が自動的にコミットされます。続行しますか？",
                state.uncommitted_count
            ),
            sql_preview: Some(sql_to_run.clone()),
            is_danger: is_prod,
            confirm_label: "DDL を実行".to_string(),
            action: ConfirmAction::ImplicitCommitDdl {
                sql: sql_to_run,
                uncommitted_count: state.uncommitted_count,
            },
        });
        return;
    }

    // 本番環境または確認有効環境での DML / DDL 実行前確認
    if matches!(kind, StatementKind::Dml | StatementKind::Ddl) && (is_prod || confirm_dml_ddl) {
        let is_ddl = kind == StatementKind::Ddl;
        state.confirm_modal = Some(ConfirmModal {
            title: if is_prod {
                "本番環境でのデータ更新・定義変更の確認".to_string()
            } else {
                "検証環境での更新・定義変更の確認".to_string()
            },
            message: if is_prod {
                "本番環境に対して更新系 SQL を実行しようとしています。内容を確認してください。"
            } else {
                "更新系 SQL を実行しようとしています。続行しますか？"
            }
            .to_string(),
            sql_preview: Some(sql_to_run.clone()),
            is_danger: is_prod,
            confirm_label: "実行する".to_string(),
            action: ConfirmAction::ProductionSql {
                sql: sql_to_run,
                is_ddl,
                has_uncommitted: state.uncommitted_count > 0,
                uncommitted_count: state.uncommitted_count,
            },
        });
        return;
    }

    actions.push(AppAction::ExecuteSql {
        sql: sql_to_run,
        allow_write: !state.read_only_session,
    });
}

/// アクティブタブ全体（選択範囲がある場合は選択範囲内）をセミコロン区切りで分割し、
/// 安全ガードを通した上で複数文スクリプトを一括実行する。
fn request_execute_script(state: &mut UiState, actions: &mut Vec<AppAction>) {
    let Some(tab) = state.active_tab_ref() else {
        return;
    };

    let source_text = if let Some((a, b)) = tab.selection_byte_range {
        &tab.text[a.min(tab.text.len())..b.min(tab.text.len())]
    } else {
        tab.text.as_str()
    };

    let (clean_script, pre_binds) = extract_bind_directives_from_script(source_text);
    let dialect = current_sql_dialect(state);
    let applied_script = if pre_binds.is_empty() {
        clean_script
    } else {
        apply_bind_variables(&clean_script, &pre_binds, dialect)
    };

    let statements: Vec<String> = split_statements(&applied_script)
        .into_iter()
        .map(|s| s.sql.to_string())
        .filter(|s| !s.is_empty())
        .collect();

    if statements.is_empty() {
        state.status_notice = Some("実行対象の SQL 文がありません。".to_string());
        return;
    }

    // スクリプト内に未解決バインド変数が含まれていれば一括入力モーダルを開く
    let mut all_vars = Vec::new();
    let mut seen_vars = std::collections::HashSet::new();
    for s in &statements {
        for v in extract_bind_variables(s) {
            if seen_vars.insert(v.to_ascii_lowercase()) {
                all_vars.push(v);
            }
        }
    }
    if !all_vars.is_empty() {
        let vars = all_vars
            .into_iter()
            .map(|name| {
                let prev = state
                    .bind_dialog
                    .last_values
                    .get(&name.to_ascii_lowercase())
                    .cloned()
                    .unwrap_or(BindValue {
                        value_type: BindValueType::String,
                        raw_value: String::new(),
                    });
                (name, prev)
            })
            .collect();
        state.bind_dialog.is_script = true;
        state.bind_dialog.sql_template.clear();
        state.bind_dialog.script_statements = statements;
        state.bind_dialog.vars = vars;
        state.bind_dialog.open = true;
        return;
    }
    if statements.len() == 1 {
        // 1 文のみの場合は既存の単文ガードにそのまま委譲する
        let single = statements.into_iter().next().unwrap_or_default();
        let kind = analyze_statement(&single);
        if state.read_only_session
            && matches!(
                kind,
                StatementKind::Dml | StatementKind::Ddl | StatementKind::Commit
            )
        {
            state.push_log(
                single,
                "エラー: 読み取り専用モードのため更新系 SQL はブロックされました。".to_string(),
                true,
                None,
            );
            state.bottom_tab = BottomTab::Log;
            return;
        }
        // 単文実行と同じ安全チェックを通すため、選択・カーソル依存を避けて一括確認フローへ落とす
        request_execute_script_statements(state, vec![single], actions);
        return;
    }

    request_execute_script_statements(state, statements, actions);
}

/// 分割済み SQL 文列に対して各種安全ガードを検証し、確認モーダルまたは一括実行アクションを発行する。
fn request_execute_script_statements(
    state: &mut UiState,
    statements: Vec<String>,
    actions: &mut Vec<AppAction>,
) {
    let mut has_write = false;
    let mut has_dml = false;
    let mut has_ddl = false;
    let mut has_commit = false;
    let mut has_where_less_dml = false;

    for sql in &statements {
        let kind = analyze_statement(sql);
        match kind {
            StatementKind::Dml => {
                has_write = true;
                has_dml = true;
                if is_dml_without_where(sql) {
                    has_where_less_dml = true;
                }
            }
            StatementKind::Ddl => {
                has_write = true;
                has_ddl = true;
            }
            StatementKind::Commit => {
                has_write = true;
                has_commit = true;
            }
            StatementKind::Query | StatementKind::Rollback | StatementKind::Other => {}
        }
    }

    if state.read_only_session && has_write {
        state.push_log(
            format!("スクリプト一括実行 ({} 文)", statements.len()),
            "エラー: 読み取り専用モードのため更新系 SQL を含むスクリプトはブロックされました。"
                .to_string(),
            true,
            None,
        );
        state.bottom_tab = BottomTab::Log;
        return;
    }

    let is_prod = state.is_production();
    let confirm_dml_ddl = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_dml_ddl);
    let confirm_commit = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_commit);

    let mut warnings = Vec::new();
    if has_where_less_dml && state.config.confirm_where_less_dml {
        warnings.push("・WHERE 句のない UPDATE / DELETE 文が含まれています（全件更新・削除の恐れ）。");
    }
    if has_ddl && (state.uncommitted_count > 0 || has_dml) {
        warnings.push("・DDL 文が含まれており、Oracle 等では暗黙コミットが発生します。");
    }
    if has_commit && (is_prod || confirm_commit) {
        warnings.push("・スクリプト内に COMMIT 文が含まれています。");
    }
    if (has_dml || has_ddl) && (is_prod || confirm_dml_ddl) {
        if is_prod {
            warnings.push("・⚠ 本番環境に対して更新系 SQL を一括実行しようとしています。");
        } else {
            warnings.push("・更新系 SQL を含むスクリプトを実行しようとしています。");
        }
    }

    if !warnings.is_empty() {
        let preview = statements
            .iter()
            .enumerate()
            .map(|(i, s)| format!("-- [{}]\n{};", i + 1, s))
            .collect::<Vec<_>>()
            .join("\n\n");
        state.confirm_modal = Some(ConfirmModal {
            title: format!("スクリプト一括実行の確認 ({} 文)", statements.len()),
            message: format!(
                "{}\n\nエラー発生時は後続文を停止して中断します。実行しますか？",
                warnings.join("\n")
            ),
            sql_preview: Some(preview),
            is_danger: is_prod || has_where_less_dml,
            confirm_label: format!("{} 文を一括実行", statements.len()),
            action: ConfirmAction::ExecuteScript {
                statements,
                stop_on_error: true,
            },
        });
        return;
    }

    actions.push(AppAction::ExecuteScript {
        statements,
        allow_write: !state.read_only_session,
        stop_on_error: true,
    });
}

/// ツールバーやメニューからのコミット押下時に確認ガードを通す。
fn request_commit(state: &mut UiState, actions: &mut Vec<AppAction>) {
    let is_prod = state.is_production();
    let confirm_commit = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_commit);

    if is_prod || confirm_commit {
        state.confirm_modal = Some(ConfirmModal {
            title: "コミットの確認".to_string(),
            message: if is_prod {
                format!(
                    "⚠ 本番環境です。未コミットの変更（{}件）を本当にコミットしますか？",
                    state.uncommitted_count
                )
            } else {
                format!(
                    "未コミットの変更（{}件）をコミットしますか？",
                    state.uncommitted_count
                )
            },
            sql_preview: Some("COMMIT;".to_string()),
            is_danger: is_prod,
            confirm_label: "コミットを実行".to_string(),
            action: ConfirmAction::ProductionCommit {
                uncommitted_count: state.uncommitted_count,
            },
        });
    } else {
        actions.push(AppAction::Commit);
    }
}

/// SQL ファイル選択ダイアログを開き、BOM・改行コードを判別して新しいタブとして読み込む。
fn open_sql_file(state: &mut UiState) {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("SQL ファイル", &["sql", "txt"])
        .pick_file()
    else {
        return;
    };

    if let Ok(bytes) = fs::read(&path) {
        let (text, encoding, line_ending) = decode_sql_bytes(&bytes, &state.config.default_line_ending);
        let id = state.next_tab_id;
        state.next_tab_id += 1;
        let title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Query.sql")
            .to_string();
        let mut tab = SqlTab::new_with_format(id, title, text, &encoding, &line_ending);
        tab.file_path = Some(path);
        state.tabs.push(tab);
        state.active_tab = state.tabs.len() - 1;
    }
}

/// アクティブな SQL タブの内容をタブの文字コード・改行コード設定に従ってファイルへ保存する。
fn save_active_tab(state: &mut UiState, force_dialog: bool) {
    let Some(tab) = state.active_tab_mut() else {
        return;
    };

    let target = if force_dialog || tab.file_path.is_none() {
        rfd::FileDialog::new()
            .add_filter("SQL ファイル", &["sql", "txt"])
            .set_file_name(&tab.title)
            .save_file()
    } else {
        tab.file_path.clone()
    };

    if let Some(path) = target {
        let encoded = encode_sql_bytes(&tab.text, &tab.encoding, &tab.line_ending);
        if fs::write(&path, encoded).is_ok() {
            tab.title = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&tab.title)
                .to_string();
            tab.file_path = Some(path);
            tab.dirty = false;
            tab.refresh_encoding_label();
            state.status_notice = Some("ファイルを保存しました。".to_string());
        }
    }
}

/// 読み込んだバイト列から文字コード（UTF-8 / UTF-8 BOM / Shift_JIS / EUC-JP）と改行コードを自動判別し、エディタ内部表現（LF）へ変換する。
fn decode_sql_bytes(bytes: &[u8], fallback_eol: &str) -> (String, String, String) {
    let (text, enc, eol) = detect_and_decode_text(bytes, fallback_eol);
    (text, enc.as_id().to_string(), eol.as_id().to_string())
}

/// エディタ本文を指定の文字コード（UTF-8 / UTF-8 BOM / Shift_JIS / EUC-JP）および改行コード（CRLF / LF / CR）へ変換する。
fn encode_sql_bytes(text: &str, encoding: &str, line_ending: &str) -> Vec<u8> {
    encode_text(
        text,
        TextEncoding::from_id(encoding),
        LineEnding::from_id(line_ending),
    )
}

/// エラーメッセージから 1 始まりの `(行, 列)` を抽出する。
///
/// Oracle の `line N, column M` / `line N` や汎用 `N行目`、さらに SQLite の `near "TOKEN"`
/// 形式については現在のエディタ本文から該当トークンの行・列位置を特定する。
pub fn extract_error_location(summary: &str, editor_text: &str) -> Option<(usize, usize)> {
    // 1. "line 12, column 5" / "line 12 col 5" / "line 12"
    if let Ok(re) = regex::Regex::new(r"(?i)\bline\s+(\d+)(?:\s*,\s*(?:column|col)\s+(\d+))?")
        && let Some(caps) = re.captures(summary)
        && let Ok(line) = caps[1].parse::<usize>()
    {
        let col = caps
            .get(2)
            .and_then(|m| m.as_str().parse::<usize>().ok())
            .unwrap_or(1);
        return Some((line.max(1), col.max(1)));
    }

    // 2. 日本語表記 "12行目 5列目" / "12行"
    if let Ok(re) = regex::Regex::new(r"(\d+)\s*行(?:目)?(?:\s*[,、]?\s*(\d+)\s*列)?")
        && let Some(caps) = re.captures(summary)
        && let Ok(line) = caps[1].parse::<usize>()
    {
        let col = caps
            .get(2)
            .and_then(|m| m.as_str().parse::<usize>().ok())
            .unwrap_or(1);
        return Some((line.max(1), col.max(1)));
    }

    // 3. SQLite の `near "xxx": syntax error` や `no such column: xxx` のトークン位置検索
    if let Ok(re) = regex::Regex::new(r#"(?i)near\s+"([^"]+)""#)
        && let Some(caps) = re.captures(summary)
    {
        let token = &caps[1];
        if !token.is_empty()
            && let Some(byte_idx) = editor_text.find(token)
        {
            return Some(byte_offset_to_line_col(editor_text, byte_idx));
        }
    }

    None
}

/// バイトオフセットから 1 始まりの `(行, 列)` を算出する補助関数。
fn byte_offset_to_line_col(s: &str, byte_offset: usize) -> (usize, usize) {
    let prefix = &s[..byte_offset.min(s.len())];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
    let last_nl = prefix.rfind('\n').map_or(0, |idx| idx + 1);
    let col = prefix[last_nl..].chars().count() + 1;
    (line, col)
}

/// 選択統計の浮動小数点数を小数点以下最大 4 桁で整形し、末尾の冗長なゼロを省く。
fn format_stat_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_logs_for_clipboard_copy() {
        let logs = vec![ququ_core::QueryLogEntry {
            timestamp: "2026/11/27 17:00:00".to_string(),
            sql: "SELECT 1".to_string(),
            summary: "1 件選択されました".to_string(),
            is_error: false,
            elapsed_ms: Some(1),
        }];
        let txt = format_logs_text(&logs);
        assert!(txt.contains("-- 2026/11/27 17:00:00"));
        assert!(txt.contains("SELECT 1"));
        assert!(txt.contains("1 件選択されました"));
    }

    #[test]
    fn encodes_and_decodes_utf8_bom_and_line_endings() {
        let bytes = encode_sql_bytes("SELECT 1;\nSELECT 2;", "utf-8-bom", "crlf");
        assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert!(bytes.ends_with(b"SELECT 1;\r\nSELECT 2;"));

        let (text, enc, eol) = decode_sql_bytes(&bytes, "lf");
        assert_eq!(text, "SELECT 1;\nSELECT 2;");
        assert_eq!(enc, "utf-8-bom");
        assert_eq!(eol, "crlf");

        let lf_bytes = encode_sql_bytes("A\r\nB", "utf-8", "lf");
        assert_eq!(lf_bytes, b"A\nB");
    }

    #[test]
    fn extracts_error_locations_from_oracle_and_sqlite_messages() {
        assert_eq!(
            extract_error_location("ORA-00904: invalid identifier at line 3, column 15", ""),
            Some((3, 15))
        );
        assert_eq!(
            extract_error_location("ORA-06550: line 10: PLS-00103", ""),
            Some((10, 1))
        );
        assert_eq!(
            extract_error_location("エラー: 4行目 8列目で構文エラー", ""),
            Some((4, 8))
        );
        let sql = "SELECT *\nFROM users\nWHERE bad_tok = 1;";
        assert_eq!(
            extract_error_location(r#"near "bad_tok": syntax error"#, sql),
            Some((3, 7))
        );
    }

    #[test]
    fn parses_custom_keymap_bindings() {
        assert_eq!(parse_key_binding("F5"), Some((Modifiers::NONE, Key::F5)));
        assert_eq!(
            parse_key_binding("Ctrl+Shift+F"),
            Some((Modifiers::CTRL | Modifiers::SHIFT, Key::F))
        );
        assert_eq!(
            parse_key_binding("Ctrl+,"),
            Some((Modifiers::CTRL, Key::Comma))
        );
        assert_eq!(
            parse_key_binding("Ctrl+/"),
            Some((Modifiers::CTRL, Key::Slash))
        );
        assert_eq!(parse_key_binding("invalid-key"), None);
    }
}
