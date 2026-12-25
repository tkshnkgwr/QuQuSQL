//! 接続・ログイン、設定、データベース情報、バインド変数入力、安全確認、およびバージョン情報の各モーダルダイアログ描画モジュール。

mod confirm;
mod db_info;
mod login;
mod settings;

pub use confirm::{
    open_disconnect_confirm, open_exit_confirm, open_restart_after_update_confirm,
    render_confirm_modal,
};
pub use db_info::render_db_info_dialog;
pub use login::render_login_dialog;
pub use settings::{open_settings_dialog, render_settings_dialog};

use crate::state::{AppAction, UiState};
use egui::{Align, Color32, RichText};

/// ヘルプメニューから開くバージョン情報ダイアログを描画する。
///
/// バージョン番号はソースにハードコーディングせず、`Cargo.toml` 由来の `state.app_version` を表示する。
pub fn render_version_dialog(
    ctx: &egui::Context,
    state: &mut UiState,
    actions: &mut Vec<AppAction>,
) {
    if !state.show_version_dialog {
        return;
    }

    let mut open = state.show_version_dialog;
    egui::Window::new("バージョン情報")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.heading("QuQuSQL");
            ui.label(
                RichText::new("Quick Query SQL Tools")
                    .small()
                    .color(Color32::GRAY),
            );
            ui.separator();

            egui::Grid::new("version_info_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("バージョン:");
                    ui.label(RichText::new(format!("v{}", state.app_version)).strong());
                    ui.end_row();

                    ui.label("ライセンス:");
                    ui.label("GPL-3.0-or-later");
                    ui.end_row();

                    ui.label("対応 RDBMS:");
                    ui.label("Oracle Database (Pure Rust) / SQLite");
                    ui.end_row();

                    ui.label("UI エンジン:");
                    ui.label("Rust + egui / eframe (glow)");
                    ui.end_row();
                });

            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.button("閉じる").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    state.show_version_dialog = false;
                }
                if ui.button("更新を確認").clicked() {
                    actions.push(AppAction::CheckForUpdates);
                    state.show_version_dialog = false;
                }
            });
        });

    if !open {
        state.show_version_dialog = false;
    }
}

/// バインド変数入力モーダル確定後に実行すべき展開済み SQL 結果。
pub enum BindSubmitResult {
    /// 単文 SQL の展開結果
    Single(String),
    /// 複数文スクリプトの展開結果
    Script(Vec<String>),
}

/// バインド変数（`:var_name`）の値・型を入力するモーダルを描画する。
pub fn render_bind_dialog(ctx: &egui::Context, state: &mut UiState) -> Option<BindSubmitResult> {
    if !state.bind_dialog.open {
        return None;
    }

    let mut open = state.bind_dialog.open;
    let mut execute_clicked = false;
    let mut cancel_clicked = false;

    let screen_rect = ctx.content_rect();
    let backdrop_alpha = if state.config.dark_mode { 140 } else { 90 };
    egui::Area::new(egui::Id::unique("bind_modal_backdrop_area"))
        .order(egui::Order::Middle)
        .fixed_pos(screen_rect.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen_rect, 0.0, Color32::from_black_alpha(backdrop_alpha));
            ui.allocate_response(screen_rect.size(), egui::Sense::click_and_drag());
        });

    egui::Window::new("バインド変数の入力")
        .order(egui::Order::Foreground)
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([460.0, 280.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(
                RichText::new("SQL 内のバインド変数（:name）に設定する型と値を入力してください（前回値を自動記憶します）。")
                    .small()
                    .color(Color32::GRAY),
            );
            ui.separator();

            egui::ScrollArea::vertical()
                .id_salt("bind_vars_scroll")
                .max_height(220.0)
                .show(ui, |ui| {
                    egui::Grid::new("bind_vars_grid")
                        .num_columns(3)
                        .spacing([10.0, 6.0])
                        .show(ui, |ui| {
                            ui.strong("変数名");
                            ui.strong("型");
                            ui.strong("値");
                            ui.end_row();

                            for (idx, (name, val)) in state.bind_dialog.vars.iter_mut().enumerate() {
                                ui.label(RichText::new(format!(":{name}")).monospace().strong());
                                egui::ComboBox::from_id_salt(("bind_ty", idx))
                                    .width(86.0)
                                    .selected_text(val.value_type.label())
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut val.value_type,
                                            ququ_sql::BindValueType::String,
                                            ququ_sql::BindValueType::String.label(),
                                        );
                                        ui.selectable_value(
                                            &mut val.value_type,
                                            ququ_sql::BindValueType::Number,
                                            ququ_sql::BindValueType::Number.label(),
                                        );
                                        ui.selectable_value(
                                            &mut val.value_type,
                                            ququ_sql::BindValueType::Null,
                                            ququ_sql::BindValueType::Null.label(),
                                        );
                                    });
                                let enabled = val.value_type != ququ_sql::BindValueType::Null;
                                ui.add_enabled(
                                    enabled,
                                    egui::TextEdit::singleline(&mut val.raw_value)
                                        .desired_width(210.0)
                                        .hint_text(if enabled { "値を入力..." } else { "NULL" }),
                                );
                                ui.end_row();
                            }
                        });
                });

            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.button("適用して実行").clicked() {
                    execute_clicked = true;
                }
                if ui.button("キャンセル").clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    cancel_clicked = true;
                }
            });
        });

    if execute_clicked {
        // 接続先 DB の SQL 方言に合わせて日付・文字列・数値リテラルへ展開し、
        // 次回入力時の利便性のために入力値を変数名（小文字正規化）キーで記憶する
        let dialect = state
            .active_profile
            .as_ref()
            .map(|p| p.db_type.to_dialect())
            .unwrap_or(ququ_core::SqlDialect::Sqlite);
        let mut map = std::collections::HashMap::new();
        for (name, val) in &state.bind_dialog.vars {
            let key = name.to_ascii_lowercase();
            state
                .bind_dialog
                .last_values
                .insert(key.clone(), val.clone());
            map.insert(key, val.clone());
        }
        state.bind_dialog.open = false;
        if state.bind_dialog.is_script {
            let expanded = state
                .bind_dialog
                .script_statements
                .iter()
                .map(|s| ququ_sql::apply_bind_variables(s, &map, dialect))
                .collect();
            return Some(BindSubmitResult::Script(expanded));
        } else {
            let expanded =
                ququ_sql::apply_bind_variables(&state.bind_dialog.sql_template, &map, dialect);
            return Some(BindSubmitResult::Single(expanded));
        }
    }

    if cancel_clicked || !open {
        state.bind_dialog.open = false;
    }
    None
}
