//! 安全確認モーダルおよび切断・終了確認ダイアログ。

use crate::state::{AppAction, ConfirmAction, ConfirmModal, UiState};
use egui::{Align, Color32, RichText, Stroke};

/// キャンセルボタンをデフォルトフォーカス（かつ Esc で閉じる）に固定する。
pub fn render_confirm_modal(
    ctx: &egui::Context,
    state: &mut UiState,
    actions: &mut Vec<AppAction>,
) {
    let Some(modal) = state.confirm_modal.clone() else {
        return;
    };

    let mut close_modal = false;
    let mut confirmed = false;

    let accent = if modal.is_danger {
        Color32::from_rgb(209, 36, 47)
    } else {
        Color32::from_rgb(191, 135, 0)
    };

    egui::Window::new(format!("⚠ {}", modal.title))
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .frame(egui::Frame::window(&ctx.global_style()).stroke(Stroke::new(2.0_f32, accent)))
        .show(ctx, |ui| {
            ui.label(RichText::new(&modal.message).strong());

            if let Some(sql) = &modal.sql_preview {
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .id_salt("confirm_sql_preview")
                    .max_height(130.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut sql.clone())
                                .font(egui::FontId::monospace(12.0))
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                    });
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                // キャンセルボタンを先頭かつデフォルトフォーカスに固定して誤爆を防止する
                let cancel_btn = ui.button("キャンセル (安全)");
                if cancel_btn.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close_modal = true;
                }
                if !cancel_btn.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    cancel_btn.request_focus();
                }

                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let ok_btn = egui::Button::new(
                        RichText::new(&modal.confirm_label)
                            .color(Color32::WHITE)
                            .strong(),
                    )
                    .fill(accent);
                    if ui.add(ok_btn).clicked() {
                        confirmed = true;
                        close_modal = true;
                    }
                });
            });
        });

    if confirmed {
        execute_confirmed_action(state, modal.action, actions);
    }
    if close_modal {
        state.confirm_modal = None;
    }
}

/// 確認モーダル承認後のアクションを `AppAction` へ変換して発行する。
fn execute_confirmed_action(
    state: &mut UiState,
    action: ConfirmAction,
    actions: &mut Vec<AppAction>,
) {
    match action {
        ConfirmAction::ProductionCommit { .. } => {
            actions.push(AppAction::Commit);
        }
        ConfirmAction::ProductionSql { sql, .. }
        | ConfirmAction::DmlWithoutWhere { sql }
        | ConfirmAction::ImplicitCommitDdl { sql, .. } => {
            actions.push(AppAction::ExecuteSql {
                sql,
                allow_write: !state.read_only_session,
            });
        }
        ConfirmAction::ExitWithUncommitted { .. } => {
            actions.push(AppAction::ConfirmExitClose);
        }
        ConfirmAction::DisconnectWithUncommitted { .. } => {
            actions.push(AppAction::Disconnect);
        }
        ConfirmAction::ExecuteScript {
            statements,
            stop_on_error,
        } => {
            actions.push(AppAction::ExecuteScript {
                statements,
                allow_write: !state.read_only_session,
                stop_on_error,
            });
        }
        ConfirmAction::ApplyGridDml { dmls } => {
            actions.push(AppAction::ApplyGridDml {
                dmls,
                allow_write: !state.read_only_session,
            });
        }
        ConfirmAction::RestartAfterUpdate => {
            actions.push(AppAction::RestartAfterUpdate);
        }
    }
}

/// 未コミット変更がある状態での DB 切断確認モーダルを開く。
pub fn open_disconnect_confirm(state: &mut UiState) {
    state.confirm_modal = Some(ConfirmModal {
        title: "未コミットの変更があります（切断確認）".to_string(),
        message: format!(
            "未コミットの DB 変更が {} 件あります。\nこのまま切断すると未コミットの変更はロールバックされます。切断してもよろしいですか？",
            state.uncommitted_count
        ),
        sql_preview: None,
        is_danger: state.is_production() || state.uncommitted_count > 0,
        confirm_label: "破棄して切断".to_string(),
        action: ConfirmAction::DisconnectWithUncommitted {
            uncommitted_count: state.uncommitted_count,
        },
    });
}

/// アプリ全体設定ダイアログを開き、キャンセル時の復元用バックアップを保存する。
///
/// 未コミット変更または未保存 SQL タブがある状態でのアプリ終了確認モーダルを開く。
pub fn open_exit_confirm(state: &mut UiState) {
    let dirty_tabs = state.dirty_tab_titles();
    let has_uncommitted = state.uncommitted_count > 0;
    let has_dirty_tabs = !dirty_tabs.is_empty();

    let title = match (has_uncommitted, has_dirty_tabs) {
        (true, true) => "未コミット変更と未保存の SQL タブがあります",
        (true, false) => "未コミットの変更があります",
        (false, true) => "未保存の SQL タブがあります",
        (false, false) => "終了確認",
    }
    .to_string();

    let mut lines = Vec::new();
    if has_uncommitted {
        lines.push(format!(
            "・未コミットの DB 変更が {} 件あります（終了するとロールバックされます）。",
            state.uncommitted_count
        ));
    }
    if has_dirty_tabs {
        lines.push(format!(
            "・未保存の SQL タブが {} 件あります: {}",
            dirty_tabs.len(),
            dirty_tabs.join(", ")
        ));
    }
    lines.push("このまま保存・コミットせずに終了してもよろしいですか？".to_string());

    state.confirm_modal = Some(ConfirmModal {
        title,
        message: lines.join("\n"),
        sql_preview: None,
        is_danger: state.is_production() || has_uncommitted,
        confirm_label: "破棄して終了".to_string(),
        action: ConfirmAction::ExitWithUncommitted {
            uncommitted_count: state.uncommitted_count,
        },
    });
}

/// 未コミット変更または未保存 SQL タブがある状態で、自動更新後の再起動確認モーダルを開く。
pub fn open_restart_after_update_confirm(state: &mut UiState) {
    let dirty_tabs = state.dirty_tab_titles();
    let has_uncommitted = state.uncommitted_count > 0;
    let has_dirty_tabs = !dirty_tabs.is_empty();

    let mut lines = Vec::new();
    if has_uncommitted {
        lines.push(format!(
            "・未コミットの DB 変更が {} 件あります（再起動するとロールバックされます）。",
            state.uncommitted_count
        ));
    }
    if has_dirty_tabs {
        lines.push(format!(
            "・未保存の SQL タブが {} 件あります: {}",
            dirty_tabs.len(),
            dirty_tabs.join(", ")
        ));
    }
    lines.push("このまま保存・コミットせずに再起動して最新版を適用しますか？".to_string());

    state.confirm_modal = Some(ConfirmModal {
        title: "アップデート適用に伴う再起動確認".to_string(),
        message: lines.join("\n"),
        sql_preview: None,
        is_danger: state.is_production() || has_uncommitted,
        confirm_label: "破棄して再起動".to_string(),
        action: ConfirmAction::RestartAfterUpdate,
    });
}
