//! 詳細設定ダイアログ（Vivivi スタイル 2 ペイン構成）。

use crate::state::{AppAction, UiState};
use egui::{Align, Color32, RichText};

/// ライブプレビュー対応）、キャンセル時に元の状態へ巻き戻せるよう開き際にスナップショットを取る。
pub fn open_settings_dialog(state: &mut UiState) {
    if !state.settings_dialog.open {
        state.settings_dialog.backup = Some(state.config.clone());
        state.settings_dialog.editor_opts_backup = Some(state.editor_opts.clone());
        state.settings_dialog.open = true;
    }
}

/// アプリ全体設定ダイアログ（`config.toml` 全項目編集・ライブプレビュー対応）を描画する。
pub fn render_settings_dialog(
    ctx: &egui::Context,
    state: &mut UiState,
    actions: &mut Vec<AppAction>,
) {
    if !state.settings_dialog.open {
        return;
    }

    let mut open = state.settings_dialog.open;
    let mut save_clicked = false;
    let mut cancel_clicked = false;

    let screen_rect = ctx.content_rect();
    let backdrop_alpha = if state.config.dark_mode { 140 } else { 90 };
    egui::Area::new(egui::Id::unique("settings_modal_backdrop_area"))
        .order(egui::Order::Middle)
        .fixed_pos(screen_rect.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen_rect, 0.0, Color32::from_black_alpha(backdrop_alpha));
            ui.allocate_response(screen_rect.size(), egui::Sense::click_and_drag());
        });

    let cat_id = egui::Id::unique("settings_selected_category");
    let mut selected_cat: usize = ctx.data_mut(|d| d.get_temp::<usize>(cat_id).unwrap_or(0));
    let categories = [
        "1. 表示・エディタ",
        "2. クエリ・接続",
        "3. 安全ガード",
        "4. キーマップ",
        "5. アップデート",
    ];

    const LEFT_PANE_W: f32 = 160.0;
    let dialog_width = (screen_rect.width() - 48.0).clamp(460.0, 720.0);
    let dialog_height = (screen_rect.height() - 48.0).clamp(340.0, 480.0);
    let default_pos = egui::pos2(
        (screen_rect.center().x - dialog_width * 0.5).max(16.0),
        (screen_rect.center().y - dialog_height * 0.5).max(16.0),
    );

    egui::Window::new("設定 (config.toml)")
        .id(egui::Id::unique("ququ_settings_modal_v2"))
        .order(egui::Order::Foreground)
        .default_pos(default_pos)
        .open(&mut open)
        .fixed_size([dialog_width, dialog_height])
        .min_width(dialog_width)
        .max_width(dialog_width)
        .min_height(dialog_height)
        .max_height(dialog_height)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.vertical(|ui| {
                // 上部・中央：左右 2 ペイン領域（Vivivi スタイル）
                let available_height = (ui.available_height() - 40.0).max(200.0);
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(ui.available_width(), available_height),
                    egui::Layout::left_to_right(Align::TOP),
                    |ui| {
                        // 左ペイン：カテゴリ一覧（幅固定・行幅いっぱい）
                        ui.allocate_ui_with_layout(
                            egui::Vec2::new(LEFT_PANE_W, available_height),
                            egui::Layout::top_down_justified(Align::LEFT),
                            |ui| {
                                ui.set_width(LEFT_PANE_W);
                                for (idx, name) in categories.iter().enumerate() {
                                    if ui
                                        .selectable_label(selected_cat == idx, *name)
                                        .clicked()
                                    {
                                        selected_cat = idx;
                                    }
                                }
                            },
                        );

                        ui.separator();

                        // 右ペイン：選択カテゴリの詳細設定（明示的に top_down＋折り返し）
                        let right_pane_width =
                            (dialog_width - LEFT_PANE_W - 44.0).max(240.0);
                        ui.allocate_ui_with_layout(
                            egui::Vec2::new(right_pane_width, available_height),
                            egui::Layout::top_down(Align::LEFT),
                            |ui| {
                                ui.set_width(right_pane_width);
                                ui.set_max_width(right_pane_width);
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                egui::ScrollArea::vertical()
                                    .id_salt("settings_dialog_scroll")
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let inner_w = (right_pane_width - 14.0).max(220.0);
                                        ui.set_width(inner_w);
                                        ui.set_max_width(inner_w);
                                        ui.vertical(|ui| match selected_cat {
                                            0 => {
                                                ui.heading("表示・エディタ");
                                                ui.add_space(4.0);
                                                egui::Grid::new("settings_display_grid")
                                                    .num_columns(2)
                                                    .min_col_width(145.0)
                                                    .spacing([12.0, 6.0])
                                                    .show(ui, |ui| {
                                                        ui.style_mut().wrap_mode =
                                                            Some(egui::TextWrapMode::Extend);
                                                        ui.label("テーマ:");
                                                        ui.checkbox(
                                                            &mut state.config.dark_mode,
                                                            "ダークテーマを有効にする",
                                                        );
                                                        ui.end_row();

                                                        ui.label("ルーラー:");
                                                        ui.checkbox(
                                                            &mut state.editor_opts.show_ruler,
                                                            "上部カラムルーラーを表示",
                                                        );
                                                        ui.end_row();

                                                        ui.label("非表示文字:");
                                                        ui.checkbox(
                                                            &mut state.editor_opts.show_invisibles,
                                                            "空白・タブ・全角スペースを可視化",
                                                        );
                                                        ui.end_row();

                                                        ui.label("外部カスタムテーマ:");
                                                        ui.horizontal_wrapped(|ui| {
                                                            let selected_label = if state
                                                                .config
                                                                .theme_name
                                                                .is_empty()
                                                            {
                                                                "(既定テーマ)".to_string()
                                                            } else {
                                                                state.config.theme_name.clone()
                                                            };
                                                            let prev_theme =
                                                                state.config.theme_name.clone();
                                                            egui::ComboBox::from_id_salt(
                                                                "settings_custom_theme_combo",
                                                            )
                                                            .selected_text(selected_label)
                                                            .width(140.0)
                                                            .show_ui(ui, |ui| {
                                                                ui.selectable_value(
                                                                    &mut state.config.theme_name,
                                                                    String::new(),
                                                                    "(既定テーマ)",
                                                                );
                                                                for name in &state.available_themes
                                                                {
                                                                    ui.selectable_value(
                                                                        &mut state
                                                                            .config
                                                                            .theme_name,
                                                                        name.clone(),
                                                                        name,
                                                                    );
                                                                }
                                                            });
                                                            if state.config.theme_name != prev_theme
                                                            {
                                                                actions
                                                                    .push(AppAction::ReloadThemes);
                                                            }
                                                            if ui.small_button("再読込").clicked() {
                                                                actions
                                                                    .push(AppAction::ReloadThemes);
                                                            }
                                                            if ui
                                                                .small_button("サンプル生成")
                                                                .on_hover_text(
                                                                    "themes/nord_sample.toml を生成します",
                                                                )
                                                                .clicked()
                                                            {
                                                                actions.push(
                                                                    AppAction::GenerateSampleTheme,
                                                                );
                                                            }
                                                        });
                                                        ui.end_row();

                                                        ui.label("フォントサイズ:");
                                                        ui.add(
                                                            egui::DragValue::new(
                                                                &mut state.config.font_size,
                                                            )
                                                            .range(9.0..=28.0)
                                                            .speed(0.5)
                                                            .suffix(" pt"),
                                                        );
                                                        ui.end_row();

                                                        ui.label("新規タブ文字コード:");
                                                        egui::ComboBox::from_id_salt(
                                                            "settings_encoding_combo",
                                                        )
                                                        .selected_text(
                                                            ququ_core::TextEncoding::from_id(
                                                                &state.config.default_encoding,
                                                            )
                                                            .label(),
                                                        )
                                                        .show_ui(ui, |ui| {
                                                            for &enc in
                                                                ququ_core::TextEncoding::all()
                                                            {
                                                                ui.selectable_value(
                                                                    &mut state
                                                                        .config
                                                                        .default_encoding,
                                                                    enc.as_id().to_string(),
                                                                    enc.label(),
                                                                );
                                                            }
                                                        });
                                                        ui.end_row();

                                                        ui.label("新規タブ改行コード:");
                                                        egui::ComboBox::from_id_salt(
                                                            "settings_eol_combo",
                                                        )
                                                        .selected_text(
                                                            match state
                                                                .config
                                                                .default_line_ending
                                                                .as_str()
                                                            {
                                                                "lf" => "LF (\\n)",
                                                                "cr" => "CR (\\r)",
                                                                _ => "CRLF (\\r\\n)",
                                                            },
                                                        )
                                                        .show_ui(ui, |ui| {
                                                            ui.selectable_value(
                                                                &mut state
                                                                    .config
                                                                    .default_line_ending,
                                                                "crlf".to_string(),
                                                                "CRLF (\\r\\n)",
                                                            );
                                                            ui.selectable_value(
                                                                &mut state
                                                                    .config
                                                                    .default_line_ending,
                                                                "lf".to_string(),
                                                                "LF (\\n)",
                                                            );
                                                            ui.selectable_value(
                                                                &mut state
                                                                    .config
                                                                    .default_line_ending,
                                                                "cr".to_string(),
                                                                "CR (\\r)",
                                                            );
                                                        });
                                                        ui.end_row();
                                                    });
                                            }
                                            1 => {
                                                ui.heading("クエリ・接続");
                                                ui.add_space(4.0);
                                                egui::Grid::new("settings_query_grid")
                                                    .num_columns(2)
                                                    .min_col_width(145.0)
                                                    .spacing([12.0, 6.0])
                                                    .show(ui, |ui| {
                                                        ui.style_mut().wrap_mode =
                                                            Some(egui::TextWrapMode::Extend);
                                                        ui.label("初期フェッチ上限:");
                                                        ui.horizontal(|ui| {
                                                            ui.add(
                                                                egui::DragValue::new(
                                                                    &mut state
                                                                        .config
                                                                        .default_fetch_limit,
                                                                )
                                                                .range(0..=1_000_000)
                                                                .speed(100),
                                                            );
                                                            ui.label(
                                                                RichText::new("(0 で全件)")
                                                                    .small()
                                                                    .color(Color32::GRAY),
                                                            );
                                                        });
                                                        ui.end_row();

                                                        ui.label("日時フォーマット:");
                                                        ui.vertical(|ui| {
                                                            ui.add(
                                                                egui::TextEdit::singleline(
                                                                    &mut state.config.date_format,
                                                                )
                                                                .desired_width(210.0)
                                                                .hint_text("YYYY-MM-DD HH:MM:SS"),
                                                            );
                                                            ui.horizontal_wrapped(|ui| {
                                                                for preset in [
                                                                    "YYYY-MM-DD HH:MM:SS",
                                                                    "YYYY/MM/DD HH:MM:SS",
                                                                    "YYYY-MM-DD",
                                                                ] {
                                                                    if ui
                                                                        .small_button(preset)
                                                                        .clicked()
                                                                    {
                                                                        state.config.date_format =
                                                                            preset.to_string();
                                                                    }
                                                                }
                                                            });
                                                        });
                                                        ui.end_row();

                                                        ui.label("tnsnames.ora:");
                                                        ui.vertical(|ui| {
                                                            ui.add(
                                                                egui::TextEdit::singleline(
                                                                    &mut state
                                                                        .config
                                                                        .tns_admin_path,
                                                                )
                                                                .desired_width(260.0)
                                                                .hint_text(
                                                                    "空欄時は TNS_ADMIN を参照",
                                                                ),
                                                            );
                                                            ui.horizontal(|ui| {
                                                                if ui
                                                                    .small_button("ファイル...")
                                                                    .clicked()
                                                                    && let Some(path) =
                                                                        rfd::FileDialog::new()
                                                                            .add_filter(
                                                                                "TNS 設定",
                                                                                &["ora"],
                                                                            )
                                                                            .pick_file()
                                                                {
                                                                    state.config.tns_admin_path =
                                                                        path.display().to_string();
                                                                    state.login_dialog.tns_loaded =
                                                                        false;
                                                                }
                                                                if ui
                                                                    .small_button("フォルダ...")
                                                                    .clicked()
                                                                    && let Some(dir) =
                                                                        rfd::FileDialog::new()
                                                                            .pick_folder()
                                                                {
                                                                    state.config.tns_admin_path =
                                                                        dir.display().to_string();
                                                                    state.login_dialog.tns_loaded =
                                                                        false;
                                                                }
                                                            });
                                                        });
                                                        ui.end_row();
                                                    });
                                            }
                                            2 => {
                                                ui.heading("安全ガード");
                                                ui.add_space(6.0);
                                                ui.checkbox(
                                                    &mut state.config.confirm_where_less_dml,
                                                    "WHERE 句なしの UPDATE / DELETE 実行前に確認ダイアログを表示",
                                                );
                                                ui.add_space(4.0);
                                                ui.checkbox(
                                                    &mut state
                                                        .config
                                                        .collapse_production_connections,
                                                    "ログイン画面で本番環境セクションを初期折りたたみ状態にする",
                                                );
                                                ui.add_space(4.0);
                                                ui.checkbox(
                                                    &mut state.config.auto_save_log,
                                                    "SQL 実行ログを日別ファイルへ自動追記保存する (%LOCALAPPDATA%\\QuQuSQL\\logs)",
                                                );
                                            }
                                            3 => {
                                                ui.heading("キーマップ ([keymap])");
                                                ui.add_space(4.0);
                                                ui.label(
                                                    RichText::new(
                                                        "例: F5, F8, F9, Ctrl+Enter, Ctrl+Shift+F, Ctrl+/, Ctrl+,",
                                                    )
                                                    .small()
                                                    .color(Color32::GRAY),
                                                );
                                                ui.add_space(4.0);
                                                egui::Grid::new("settings_keymap_grid")
                                                    .num_columns(2)
                                                    .min_col_width(145.0)
                                                    .spacing([12.0, 4.0])
                                                    .show(ui, |ui| {
                                                        ui.style_mut().wrap_mode =
                                                            Some(egui::TextWrapMode::Extend);
                                                        let km = &mut state.config.keymap;
                                                        for (label, slot) in [
                                                            ("SQL 実行:", &mut km.execute_sql),
                                                            (
                                                                "スクリプト全実行:",
                                                                &mut km.execute_script,
                                                            ),
                                                            ("実行計画:", &mut km.explain_plan),
                                                            ("SQL 整形:", &mut km.format_sql),
                                                            (
                                                                "行コメント切替:",
                                                                &mut km.toggle_comment,
                                                            ),
                                                            ("検索:", &mut km.find),
                                                            ("置換:", &mut km.replace),
                                                            (
                                                                "ブラウザ表示切替:",
                                                                &mut km.toggle_browser,
                                                            ),
                                                            ("設定を開く:", &mut km.open_settings),
                                                        ] {
                                                            ui.label(label);
                                                            ui.add(
                                                                egui::TextEdit::singleline(slot)
                                                                    .desired_width(170.0),
                                                            );
                                                            ui.end_row();
                                                        }
                                                    });
                                            }
                                            _ => {
                                                ui.heading("アップデート");
                                                ui.add_space(6.0);
                                                ui.checkbox(
                                                    &mut state.config.auto_check_updates,
                                                    "起動時に最新バージョンを自動確認する",
                                                );
                                                ui.add_space(4.0);
                                                ui.checkbox(
                                                    &mut state.config.include_prerelease_updates,
                                                    "プレリリース版（alpha / beta / rc）も更新対象に含める",
                                                );
                                                ui.add_space(10.0);
                                                if ui.button("今すぐ更新を確認").clicked() {
                                                    actions.push(AppAction::CheckForUpdates);
                                                }
                                                ui.add_space(10.0);
                                                if let Some(storage) = &state.storage {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "更新ログ: {}",
                                                            storage.update_log_file().display()
                                                        ))
                                                        .small()
                                                        .color(Color32::GRAY),
                                                    );
                                                }
                                            }
                                        });
                                    });
                            },
                        );
                    },
                );

                ctx.data_mut(|d| d.insert_temp(cat_id, selected_cat));

                ui.separator();

                // 最下部：アクションボタンバー（常に表示）
                ui.horizontal(|ui| {
                    if ui.button("既定値に戻す").clicked() {
                        state.config = ququ_core::AppConfig::default();
                        state.editor_opts.show_ruler = true;
                        state.editor_opts.show_invisibles = false;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("保存 (OK)").clicked() {
                            save_clicked = true;
                        }
                        if ui.button("キャンセル").clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            cancel_clicked = true;
                        }
                    });
                });
            });
        });

    if save_clicked {
        // 保存確定時はバックアップを破棄し、本番展開初期状態や TNS キャッシュを再評価する
        state.login_dialog.production_expanded = !state.config.collapse_production_connections;
        state.login_dialog.tns_loaded = false;
        state.settings_dialog.backup = None;
        state.settings_dialog.editor_opts_backup = None;
        state.settings_dialog.open = false;
        actions.push(AppAction::SaveConfig);
        state.status_notice = Some("設定を保存しました。".to_string());
    } else if cancel_clicked || !open {
        // キャンセル・Esc・×ボタンで閉じた場合は編集前スナップショットへロールバックする
        if let Some(prev) = state.settings_dialog.backup.take() {
            state.config = prev;
        }
        if let Some(prev_opts) = state.settings_dialog.editor_opts_backup.take() {
            state.editor_opts = prev_opts;
        }
        state.settings_dialog.open = false;
    }
}
