//! メインウィンドウ全体の 2×2 スプリットペイン・メニュー・ツールバー・本番警告バナーを描画するモジュール。

mod bottom_panes;
mod execution;
mod tabs;

pub use bottom_panes::extract_error_location;

use bottom_panes::{
    render_db_grep_pane, render_explain_pane, render_history_pane, render_log_pane,
    render_sql_lib_pane,
};
use execution::{
    execute_single_sql_with_guards, request_commit, request_execute_current_sql,
    request_execute_script, request_execute_script_statements, request_explain_plan,
};
use tabs::{open_sql_file, render_sql_tab_bar, save_active_tab};

use crate::browser::{render_object_detail_pane, render_object_list_pane};
use crate::dialogs::{
    BindSubmitResult, open_disconnect_confirm, open_settings_dialog, render_bind_dialog,
    render_confirm_modal, render_login_dialog, render_settings_dialog, render_version_dialog,
};
use crate::editor::{
    EditorPaneContext, format_active_sql, indent_selection, refresh_completion_items,
    render_editor_pane, toggle_block_comment, toggle_line_comment, transform_selection_case,
};
use crate::grid::render_result_grid;
use crate::state::{AppAction, BottomTab, UiState};
use crate::theme::{AppTheme, env_color, profile_accent_color};
use egui::{Align, Color32, Key, Modifiers, RichText, Sense, Ui};
use ququ_core::{LineEnding, TextEncoding};
use ququ_sql::parameter_hint_at_cursor;

/// メイン UI 全体を描画し、発生したユーザーアクション一覧を返す。
pub fn render_main_ui(ui: &mut egui::Ui, state: &mut UiState, theme: &AppTheme) -> Vec<AppAction> {
    let ctx = &ui.ctx().clone();
    let mut actions = Vec::new();

    handle_shortcuts(ctx, state, &mut actions);

    // 1. 最上部の環境識別アクセントライン + メニューバー
    egui::Panel::top("menu_bar_panel").show(ui, |ui| {
        if let Some(prof) = &state.active_profile {
            let accent = profile_accent_color(prof);
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 3.0), Sense::hover());
            ui.painter().rect_filled(rect, 0.0, accent);
        }

        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("ファイル(F)", |ui| {
                if ui.button("新規 SQL タブ (Ctrl+N)").clicked() {
                    state.add_new_tab();
                    ui.close();
                }
                if ui.button("SQL ファイルを開く... (Ctrl+O)").clicked() {
                    open_sql_file(state);
                    ui.close();
                }
                if ui.button("保存 (Ctrl+S)").clicked() {
                    save_active_tab(state, false);
                    ui.close();
                }
                if ui.button("名前を付けて保存...").clicked() {
                    save_active_tab(state, true);
                    ui.close();
                }
                ui.separator();
                if ui.button("終了").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    ui.close();
                }
            });

            ui.menu_button("編集(E)", |ui| {
                if ui.button("検索... (Ctrl+F)").clicked() {
                    state.find_replace.open = true;
                    state.find_replace.show_replace = false;
                    ui.close();
                }
                if ui.button("置換... (Ctrl+H)").clicked() {
                    state.find_replace.open = true;
                    state.find_replace.show_replace = true;
                    ui.close();
                }
                ui.separator();
                if ui.button("行コメント切替 (-- / Ctrl+/)").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        toggle_line_comment(tab);
                    }
                    ui.close();
                }
                if ui.button("ブロックコメント切替 (/* ... */)").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        toggle_block_comment(tab);
                    }
                    ui.close();
                }
                if ui.button("インデントを増やす").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        indent_selection(tab, false);
                    }
                    ui.close();
                }
                if ui.button("インデントを減らす").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        indent_selection(tab, true);
                    }
                    ui.close();
                }
                if ui.button("選択範囲を大文字へ変換").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        transform_selection_case(tab, true);
                    }
                    ui.close();
                }
                if ui.button("選択範囲を小文字へ変換").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        transform_selection_case(tab, false);
                    }
                    ui.close();
                }
                ui.separator();
                if ui.button("SQL を整形 (Ctrl+Shift+F)").clicked() {
                    if let Some(tab) = state.active_tab_mut() {
                        format_active_sql(tab);
                        state.status_notice = Some("SQL を整形しました。".to_string());
                    }
                    ui.close();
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
                    ui.close();
                }
                if ui
                    .button("パラメータヒントを表示 (Ctrl+Shift+Space)")
                    .clicked()
                {
                    if let Some(tab) = state.active_tab_ref() {
                        state.completion.param_hint =
                            parameter_hint_at_cursor(&tab.text, tab.cursor_byte_offset)
                                .map(|h| format!("{} — {}", h.signature, h.description))
                                .or_else(|| {
                                    Some("カーソル位置に関数呼び出しが見つかりません。".to_string())
                                });
                    }
                    ui.close();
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
                    ui.close();
                }
                if ui
                    .add_enabled(
                        connected && !state.busy,
                        egui::Button::new("▶▶ スクリプト全体を実行 (Ctrl+Shift+Enter)"),
                    )
                    .clicked()
                {
                    request_execute_script(state, &mut actions);
                    ui.close();
                }
                if ui
                    .add_enabled(state.busy, egui::Button::new("⏹ 実行中断 (Esc)"))
                    .clicked()
                {
                    actions.push(AppAction::CancelQuery);
                    ui.close();
                }
                if ui
                    .add_enabled(
                        connected && !state.busy,
                        egui::Button::new("実行計画を表示 (F9)"),
                    )
                    .clicked()
                {
                    request_explain_plan(state, &mut actions);
                    ui.close();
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
                    ui.close();
                }
                if ui
                    .add_enabled(connected && !state.busy, egui::Button::new("Rollback"))
                    .clicked()
                {
                    actions.push(AppAction::Rollback);
                    ui.close();
                }
            });

            ui.menu_button("表示(V)", |ui| {
                if ui
                    .checkbox(
                        &mut state.window_state.show_browser,
                        "オブジェクトブラウザ (F8)",
                    )
                    .clicked()
                {
                    ui.close();
                }
                if ui
                    .checkbox(
                        &mut state.editor_opts.show_ruler,
                        "上部カラムルーラーを表示",
                    )
                    .clicked()
                {
                    ui.close();
                }
                if ui
                    .checkbox(&mut state.editor_opts.show_invisibles, "空白・タブを可視化")
                    .clicked()
                {
                    ui.close();
                }
                if ui
                    .checkbox(&mut state.config.dark_mode, "ダークテーマ")
                    .clicked()
                {
                    actions.push(AppAction::SaveConfig);
                    ui.close();
                }
                ui.separator();
                if ui.button("設定... (Ctrl+,)").clicked() {
                    open_settings_dialog(state);
                    ui.close();
                }
            });

            ui.menu_button("接続(C)", |ui| {
                if ui.button("接続 / 切替...").clicked() {
                    state.login_dialog.open = true;
                    ui.close();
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
                    ui.close();
                }
            });

            ui.menu_button("ヘルプ(H)", |ui| {
                if ui.button("バージョン情報...").clicked() {
                    state.show_version_dialog = true;
                    ui.close();
                }
            });
        });
    });

    // 2. 本番環境接続時の赤系常時警告バナー（誤爆防止の要）
    if let Some(prof) = state.active_profile.clone()
        && prof.env.is_production()
    {
        egui::Panel::top("prod_warning_banner")
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgb(195, 25, 35))
                    .inner_margin(egui::Margin::symmetric(10, 5)),
            )
            .show(ui, |ui| {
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
                        if ui
                            .button(RichText::new(toggle_text).small().strong())
                            .clicked()
                        {
                            state.read_only_session = !state.read_only_session;
                        }
                    });
                });
            });
    }

    // 3. ツールバー
    egui::Panel::top("toolbar_panel").show(ui, |ui| {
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
                let stop_btn =
                    egui::Button::new(RichText::new("⏹ 停止 (Esc)").color(Color32::WHITE).strong())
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
                && let Some(tab) = state.active_tab_mut()
            {
                format_active_sql(tab);
                state.status_notice = Some("SQL を整形しました。".to_string());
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
    egui::Panel::bottom("status_bar_panel").show(ui, |ui| {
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
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("保存時の改行コード").small().strong());
                    let cur_eol = LineEnding::from_id(&tab.line_ending);
                    for &eol in LineEnding::all() {
                        if ui.selectable_label(cur_eol == eol, eol.label()).clicked() {
                            change_eol = Some(eol);
                            ui.close();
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
    egui::CentralPanel::default().show(ui, |ui| {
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
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("left_area")
                    .max_rect(left_rect),
                |ui| {
                    render_left_area(ui, state, theme, &mut actions);
                },
            );

            // 垂直スプリッタ操作
            let v_resp = ui.interact(
                v_split_rect,
                ui.scope_id().with("main_v_splitter"),
                Sense::drag(),
            );
            ui.painter()
                .rect_filled(v_split_rect, 0.0, theme.splitter_bg);
            if v_resp.hovered() || v_resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if v_resp.dragged() && total_rect.width() > 0.0 {
                let delta = v_resp.drag_delta().x / total_rect.width();
                state.window_state.left_panel_ratio =
                    (state.window_state.left_panel_ratio + delta).clamp(0.35, 0.85);
            }

            // 右エリア描画
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("right_area")
                    .max_rect(right_rect),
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
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt("left_top_pane")
            .max_rect(top_rect),
        |ui| {
            render_sql_tab_bar(ui, state, theme);
            ui.separator();

            let font_size = state.config.font_size;
            let active_idx = state.active_tab;
            if active_idx < state.tabs.len() {
                // `state.tabs[active_idx]` の可変借用と同時に渡せるよう、周辺サブ状態を一旦ムーブアウトして描画後に書き戻す
                let mut find_replace = std::mem::take(&mut state.find_replace);
                let mut editor_opts = std::mem::take(&mut state.editor_opts);
                let mut completion = std::mem::take(&mut state.completion);
                let mut pending_jump = state.pending_editor_jump.take();
                let objects_snapshot = state.objects.clone();
                let selected_owner = state.selected_owner.clone();
                render_editor_pane(
                    ui,
                    EditorPaneContext {
                        tab: &mut state.tabs[active_idx],
                        find_replace: &mut find_replace,
                        editor_opts: &mut editor_opts,
                        completion: &mut completion,
                        objects: &objects_snapshot,
                        selected_owner: &selected_owner,
                        pending_jump: &mut pending_jump,
                        theme,
                        font_size,
                    },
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
    let h_resp = ui.interact(
        split_rect,
        ui.scope_id().with("left_h_splitter"),
        Sense::drag(),
    );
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
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt("left_bottom_pane")
            .max_rect(bottom_rect),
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

    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt("right_top_pane")
            .max_rect(top_rect),
        |ui| {
            render_object_list_pane(ui, state, theme, actions);
        },
    );

    let h_resp = ui.interact(
        split_rect,
        ui.scope_id().with("right_h_splitter"),
        Sense::drag(),
    );
    ui.painter().rect_filled(split_rect, 0.0, theme.splitter_bg);
    if h_resp.hovered() || h_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if h_resp.dragged() && rect.height() > 0.0 {
        let delta = h_resp.drag_delta().y / rect.height();
        state.window_state.right_split_ratio =
            (state.window_state.right_split_ratio + delta).clamp(0.2, 0.85);
    }

    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt("right_bottom_pane")
            .max_rect(bottom_rect),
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
///
/// 修飾キーなし（`F5`, `F8`, `F9` 等）は他の通常入力と衝突しにくいため `key_pressed` で検出し、
/// `Ctrl+Enter` 等の修飾キー付きショートカットは `egui::TextEdit` による改行挿入などを抑止するため `consume_key` で消費する。
fn consume_binding(i: &mut egui::InputState, spec: &str, fallback: (Modifiers, Key)) -> bool {
    let (mods, key) = parse_key_binding(spec).unwrap_or(fallback);
    if mods == Modifiers::NONE {
        i.key_pressed(key)
    } else {
        i.consume_key(mods, key)
    }
}

/// グローバルショートカットキー（`config.toml` `[keymap]` 準拠）を処理する。
///
/// 確認モーダルや接続/設定/バインド入力ダイアログが開いている間は、
/// モーダル外の SQL 実行やタブ操作が誤発動しないようすべてのショートカットを抑止する。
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
        let exec_script = consume_binding(
            i,
            &km.execute_script,
            (Modifiers::CTRL | Modifiers::SHIFT, Key::Enter),
        );
        let exec = consume_binding(i, &km.execute_sql, (Modifiers::NONE, Key::F5))
            || i.consume_key(Modifiers::CTRL, Key::Enter);
        let cancel = state.busy && i.key_pressed(Key::Escape);
        let explain = consume_binding(i, &km.explain_plan, (Modifiers::NONE, Key::F9));
        let fmt = consume_binding(
            i,
            &km.format_sql,
            (Modifiers::CTRL | Modifiers::SHIFT, Key::F),
        );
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
    use super::bottom_panes::format_logs_text;
    use super::tabs::{decode_sql_bytes, encode_sql_bytes};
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
        // PostgreSQL: LINE N / Position: N
        assert_eq!(
            extract_error_location(
                "ERROR: syntax error at or near \"bad_tok\"\nLINE 3: WHERE bad_tok = 1;",
                ""
            ),
            Some((3, 1))
        );
        assert_eq!(
            extract_error_location(
                "ERROR: column \"bad_tok\" does not exist\nPosition: 27",
                sql
            ),
            Some((3, 7))
        );
        // MySQL: near '...' / at line N
        assert_eq!(
            extract_error_location(
                "You have an error in your SQL syntax; near 'bad_tok = 1' at line 3",
                sql
            ),
            Some((3, 1))
        );
        assert_eq!(
            extract_error_location("You have an error in your SQL syntax near 'bad_tok'", sql),
            Some((3, 7))
        );
        // SQL Server: Msg ..., Line N
        assert_eq!(
            extract_error_location(
                "Msg 207, Level 16, State 1, Line 3\nInvalid column name 'bad_tok'.",
                ""
            ),
            Some((3, 1))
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
