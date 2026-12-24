//! 接続・ログイン、設定、データベース情報、バインド変数入力、安全確認、およびバージョン情報の各モーダルダイアログ描画モジュール。

use crate::state::{AppAction, ConfirmAction, ConfirmModal, UiState};
use crate::theme::{AppTheme, env_color, parse_hex_color};
use egui::{Align, Color32, RichText, Stroke, Ui};
use ququ_core::{
    ConnectCredentials, ConnectionProfile, DbType, EnvironmentTier, OracleConnectMode, SslMode,
    find_tnsnames_path, parse_tnsnames, read_tnsnames_file,
};

/// 接続・ログインおよび接続プロファイル管理ダイアログを描画する。
pub fn render_login_dialog(
    ctx: &egui::Context,
    state: &mut UiState,
    _theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    if !state.login_dialog.open {
        return;
    }

    let mut open = state.login_dialog.open;
    egui::Window::new("データベース接続・ログイン")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([720.0, 480.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.columns(2, |cols| {
                // 左列：環境区分ごとの接続一覧（誤接続防止のため本番環境は赤枠分離）
                render_profile_list_column(&mut cols[0], state);

                // 右列：ログイン／プロファイル編集フォーム
                render_profile_detail_column(&mut cols[1], state, actions);
            });
        });

    // ダイアログが閉じられた場合、入力中のパスワード文字列をメモリ上から即座に消去する
    if !open {
        state.login_dialog.open = false;
        state.login_dialog.password_input.clear();
    }
}

/// 左列：環境区分ごとに整理された接続プロファイル一覧を描画する。
fn render_profile_list_column(ui: &mut Ui, state: &mut UiState) {
    ui.horizontal(|ui| {
        ui.heading("接続先一覧");
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.button("+ 新規作成").clicked() {
                let tmpl =
                    ConnectionProfile::new_template(EnvironmentTier::Development, DbType::Oracle);
                state.login_dialog.editing_profile = Some(tmpl);
                state.login_dialog.is_creating_new = true;
                state.login_dialog.error_msg = None;
            }
        });
    });
    ui.separator();

    egui::ScrollArea::vertical()
        .id_salt("login_profile_list")
        .max_height(390.0)
        .show(ui, |ui| {
            for tier in [
                EnvironmentTier::Local,
                EnvironmentTier::Development,
                EnvironmentTier::Staging,
            ] {
                render_tier_group(ui, state, tier);
            }

            // 本番環境は赤枠で物理的に分離し、不用意なクリックを防止する
            ui.add_space(6.0);
            let prod_color = env_color(EnvironmentTier::Production);
            egui::Frame::NONE
                .stroke(Stroke::new(1.5_f32, prod_color))
                .corner_radius(4.0)
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    let prod_profiles: Vec<ConnectionProfile> = state
                        .profiles
                        .iter()
                        .filter(|p| p.env == EnvironmentTier::Production)
                        .cloned()
                        .collect();

                    let header_text =
                        RichText::new(format!("⚠ 本番環境 ({}件) - 接続注意", prod_profiles.len()))
                            .color(prod_color)
                            .strong();

                    let collapsing = egui::CollapsingHeader::new(header_text)
                        .id_salt("prod_section_header")
                        .default_open(state.login_dialog.production_expanded)
                        .show(ui, |ui| {
                            if prod_profiles.is_empty() {
                                ui.label(RichText::new("登録なし").small().color(Color32::GRAY));
                            } else {
                                for prof in &prod_profiles {
                                    render_profile_row(ui, state, prof);
                                }
                            }
                        });
                    state.login_dialog.production_expanded = collapsing.fully_open();
                });
        });
}

/// 指定された環境区分に属する接続プロファイル一覧を描画する。
fn render_tier_group(ui: &mut Ui, state: &mut UiState, tier: EnvironmentTier) {
    let items: Vec<ConnectionProfile> = state
        .profiles
        .iter()
        .filter(|p| p.env == tier)
        .cloned()
        .collect();
    if items.is_empty() {
        return;
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let color = env_color(tier);
        egui::Frame::NONE
            .fill(color)
            .corner_radius(3.0)
            .inner_margin(egui::Margin::symmetric(5, 1))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(tier.label())
                        .small()
                        .strong()
                        .color(Color32::WHITE),
                );
            });
        ui.label(
            RichText::new(format!("({}件)", items.len()))
                .small()
                .color(Color32::GRAY),
        );
    });

    for prof in &items {
        render_profile_row(ui, state, prof);
    }
}

/// 接続プロファイル一覧の 1 行を描画する。
fn render_profile_row(ui: &mut Ui, state: &mut UiState, prof: &ConnectionProfile) {
    let selected = state.login_dialog.selected_profile_id.as_deref() == Some(&prof.id);
    let color = env_color(prof.env);
    let label = format!("{}  [{}]", prof.name, prof.db_type.label());

    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(4.0, 20.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 1.0, color);

        if ui.selectable_label(selected, label).clicked() {
            if !selected {
                state.login_dialog.password_input.clear();
            }
            state.login_dialog.selected_profile_id = Some(prof.id.clone());
            state.login_dialog.editing_profile = None;
            state.login_dialog.is_creating_new = false;
            state.login_dialog.error_msg = None;
        }
    });
}

/// 右列：選択中プロファイルの接続実行画面（または編集フォーム）を描画する。
fn render_profile_detail_column(ui: &mut Ui, state: &mut UiState, actions: &mut Vec<AppAction>) {
    if state.login_dialog.editing_profile.is_some() {
        render_profile_editor(ui, state, actions);
        return;
    }

    let selected = state
        .login_dialog
        .selected_profile_id
        .as_ref()
        .and_then(|id| state.profiles.iter().find(|p| &p.id == id))
        .cloned();

    let Some(prof) = selected else {
        ui.centered_and_justified(|ui| {
            ui.label("左の一覧から接続先を選択するか、「+ 新規作成」を押してください。");
        });
        return;
    };

    let color = env_color(prof.env);
    ui.horizontal(|ui| {
        egui::Frame::NONE
            .fill(color)
            .corner_radius(3.0)
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(prof.env.badge_text())
                        .strong()
                        .color(Color32::WHITE),
                );
            });
        ui.heading(&prof.name);
    });
    ui.separator();

    if prof.env.is_production() {
        egui::Frame::NONE
            .fill(Color32::from_rgb(255, 235, 233))
            .stroke(Stroke::new(1.0_f32, color))
            .corner_radius(4.0)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.label(
                    RichText::new("⚠ これは本番環境のプロファイルです。\n接続時は読み取り専用モードで開始され、コミットや更新時に必ず確認ダイアログが表示されます。")
                        .small()
                        .color(Color32::from_rgb(160, 20, 30)),
                );
            });
        ui.add_space(6.0);
    }

    egui::Grid::new("login_summary_grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("DB種別:");
            ui.label(prof.db_type.label());
            ui.end_row();

            ui.label("接続先:");
            ui.label(prof.display_target());
            ui.end_row();

            ui.label("初期モード:");
            ui.label(if prof.read_only {
                "読み取り専用 (Read-Only)"
            } else {
                "通常 (読み書き可)"
            });
            ui.end_row();
        });

    ui.add_space(8.0);

    if prof.db_type.requires_password() {
        ui.label("パスワード（接続時都度入力・ディスク保存なし）:");
        let pw_resp = ui.add(
            egui::TextEdit::singleline(&mut state.login_dialog.password_input)
                .password(true)
                .desired_width(f32::INFINITY)
                .hint_text("パスワードを入力..."),
        );
        if pw_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            trigger_connect(state, &prof, actions);
        }
        ui.add_space(8.0);
    }

    if let Some(err) = &state.login_dialog.error_msg {
        ui.label(RichText::new(err).color(Color32::from_rgb(209, 36, 47)));
        ui.add_space(4.0);
    }

    ui.horizontal(|ui| {
        let btn_text = if prof.env.is_production() {
            RichText::new("⚠ 本番環境へ接続")
                .color(Color32::WHITE)
                .strong()
        } else {
            RichText::new("接続").color(Color32::WHITE).strong()
        };
        let connect_btn = egui::Button::new(btn_text).fill(color);
        if ui.add(connect_btn).clicked() {
            trigger_connect(state, &prof, actions);
        }

        if ui.button("編集").clicked() {
            state.login_dialog.editing_profile = Some(prof.clone());
            state.login_dialog.is_creating_new = false;
            state.login_dialog.error_msg = None;
        }

        if state.profiles.len() > 1 && ui.button("削除").clicked() {
            state.profiles.retain(|p| p.id != prof.id);
            state.login_dialog.selected_profile_id = state.profiles.first().map(|p| p.id.clone());
            actions.push(AppAction::SaveProfiles);
        }
    });
}

/// 接続要求アクションを発行し、入力中パスワードをムーブ後に消去する。
///
/// パスワードは一切ディスクへ保存せず、`std::mem::take` で `login_dialog.password_input` から
/// 取り出した上で `ConnectCredentials` 経由で一時的にバックグラウンドワーカーへ渡す。
fn trigger_connect(state: &mut UiState, prof: &ConnectionProfile, actions: &mut Vec<AppAction>) {
    let pw = if prof.db_type.requires_password() {
        Some(std::mem::take(&mut state.login_dialog.password_input))
    } else {
        None
    };
    let tns_override = if state.config.tns_admin_path.trim().is_empty() {
        None
    } else {
        Some(state.config.tns_admin_path.clone())
    };
    actions.push(AppAction::Connect {
        profile: prof.clone(),
        credentials: ConnectCredentials { password: pw },
        tns_admin_override: tns_override,
    });
    state.login_dialog.error_msg = None;
}

/// 接続プロファイルの新規作成・編集フォームを描画する。
fn render_profile_editor(ui: &mut Ui, state: &mut UiState, actions: &mut Vec<AppAction>) {
    let Some(mut edit) = state.login_dialog.editing_profile.take() else {
        return;
    };

    ui.heading(if state.login_dialog.is_creating_new {
        "新規接続プロファイル作成"
    } else {
        "接続プロファイル編集"
    });
    ui.separator();

    egui::ScrollArea::vertical()
        .id_salt("profile_editor_scroll")
        .max_height(340.0)
        .show(ui, |ui| {
            egui::Grid::new("profile_edit_grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("接続表示名:");
                    ui.text_edit_singleline(&mut edit.name);
                    ui.end_row();

                    ui.label("環境区分:");
                    let prev_env = edit.env;
                    egui::ComboBox::from_id_salt("edit_env_combo")
                        .selected_text(edit.env.badge_text())
                        .show_ui(ui, |ui| {
                            for &env in EnvironmentTier::all() {
                                ui.selectable_value(&mut edit.env, env, env.badge_text());
                            }
                        });
                    // 環境区分を切り替えた場合は安全プリセットを自動反映する
                    if edit.env != prev_env {
                        edit.apply_env_presets(edit.env);
                    }
                    ui.end_row();

                    ui.label("DB種別:");
                    let prev_db_type = edit.db_type;
                    egui::ComboBox::from_id_salt("edit_dbtype_combo")
                        .selected_text(edit.db_type.label())
                        .show_ui(ui, |ui| {
                            for &dt in DbType::all() {
                                ui.selectable_value(&mut edit.db_type, dt, dt.label());
                            }
                        });
                    if edit.db_type != prev_db_type {
                        edit.port = edit.db_type.default_port();
                        if edit.database.trim().is_empty() {
                            edit.database = match edit.db_type {
                                DbType::Postgres => "postgres".to_string(),
                                DbType::Mssql => "master".to_string(),
                                _ => String::new(),
                            };
                        }
                    }
                    ui.end_row();

                    match edit.db_type {
                        DbType::Sqlite => {
                            ui.label("DBファイル:");
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut edit.file_path)
                                        .desired_width(170.0)
                                        .hint_text(":memory: または .db パス"),
                                );
                                if ui.button("参照...").clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter("SQLite DB", &["db", "sqlite", "sqlite3"])
                                        .pick_file()
                                {
                                    edit.file_path = path.display().to_string();
                                }
                            });
                            ui.end_row();
                        }
                        DbType::Oracle => {
                            ui.label("接続方式:");
                            ui.horizontal(|ui| {
                                ui.radio_value(
                                    &mut edit.connect_mode,
                                    OracleConnectMode::Direct,
                                    "直接指定",
                                );
                                ui.radio_value(
                                    &mut edit.connect_mode,
                                    OracleConnectMode::Tns,
                                    "tnsnames.ora",
                                );
                            });
                            ui.end_row();

                            match edit.connect_mode {
                                OracleConnectMode::Direct => {
                                    ui.label("ホスト:");
                                    ui.text_edit_singleline(&mut edit.host);
                                    ui.end_row();

                                    ui.label("ポート:");
                                    let mut port_str = edit.port.to_string();
                                    if ui.text_edit_singleline(&mut port_str).changed()
                                        && let Ok(p) = port_str.trim().parse::<u16>()
                                    {
                                        edit.port = p;
                                    }
                                    ui.end_row();

                                    ui.label("サービス名:");
                                    ui.text_edit_singleline(&mut edit.service_name);
                                    ui.end_row();
                                }
                                OracleConnectMode::Tns => {
                                    if !state.login_dialog.tns_loaded {
                                        reload_tns_candidates(state);
                                    }
                                    ui.label("TNS 名:");
                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut edit.tns_name)
                                                    .desired_width(145.0)
                                                    .hint_text("エイリアス名..."),
                                            );
                                            if ui.button("再読込").clicked() {
                                                reload_tns_candidates(state);
                                            }
                                        });
                                        if !state.login_dialog.tns_entries.is_empty() {
                                            let selected_label = if edit.tns_name.trim().is_empty() {
                                                "候補から選択...".to_string()
                                            } else {
                                                edit.tns_name.clone()
                                            };
                                            egui::ComboBox::from_id_salt("tns_alias_combo")
                                                .selected_text(selected_label)
                                                .width(200.0)
                                                .show_ui(ui, |ui| {
                                                    for entry in &state.login_dialog.tns_entries {
                                                        let detail = entry
                                                            .service_name
                                                            .as_deref()
                                                            .or(entry.sid.as_deref())
                                                            .unwrap_or("");
                                                        let text = format!(
                                                            "{} ({}:{}/{})",
                                                            entry.alias, entry.host, entry.port, detail
                                                        );
                                                        ui.selectable_value(
                                                            &mut edit.tns_name,
                                                            entry.alias.clone(),
                                                            text,
                                                        );
                                                    }
                                                });
                                        }
                                        let hint = match &state.login_dialog.tns_source_path {
                                            Some(p) => format!(
                                                "読込元: {p} ({}件)",
                                                state.login_dialog.tns_entries.len()
                                            ),
                                            None => "tnsnames.ora 未検出（設定画面または TNS_ADMIN を確認）"
                                                .to_string(),
                                        };
                                        ui.label(RichText::new(hint).small().color(Color32::GRAY));
                                    });
                                    ui.end_row();
                                }
                            }

                            ui.label("ユーザー名:");
                            ui.text_edit_singleline(&mut edit.username);
                            ui.end_row();
                        }
                        DbType::Postgres | DbType::Mysql | DbType::Mssql => {
                            ui.label("ホスト:");
                            ui.text_edit_singleline(&mut edit.host);
                            ui.end_row();

                            ui.label("ポート:");
                            let mut port_str = edit.port.to_string();
                            if ui.text_edit_singleline(&mut port_str).changed()
                                && let Ok(p) = port_str.trim().parse::<u16>()
                            {
                                edit.port = p;
                            }
                            ui.end_row();

                            if edit.db_type == DbType::Mssql {
                                ui.label("インスタンス名:");
                                ui.add(
                                    egui::TextEdit::singleline(&mut edit.instance_name)
                                        .hint_text("任意 (省略時はホスト:ポート)"),
                                );
                                ui.end_row();
                            }

                            ui.label("データベース名:");
                            ui.text_edit_singleline(&mut edit.database);
                            ui.end_row();

                            ui.label("ユーザー名:");
                            ui.text_edit_singleline(&mut edit.username);
                            ui.end_row();

                            ui.label("SSL モード:");
                            egui::ComboBox::from_id_salt("edit_ssl_mode_combo")
                                .selected_text(edit.ssl_mode.label())
                                .show_ui(ui, |ui| {
                                    for &mode in SslMode::all() {
                                        ui.selectable_value(&mut edit.ssl_mode, mode, mode.label());
                                    }
                                });
                            ui.end_row();

                            ui.label("証明書検証:");
                            ui.checkbox(
                                &mut edit.trust_server_certificate,
                                "自己署名証明書を許可する (検証環境向け)",
                            );
                            ui.end_row();

                            ui.label("");
                            ui.label(
                                RichText::new("※ 接続ドライバは Phase 5 以降で実装予定（共通設定のみ先行保存可能）")
                                    .small()
                                    .color(Color32::GRAY),
                            );
                            ui.end_row();
                        }
                    }

                    ui.label("識別カラー:");
                    ui.horizontal(|ui| {
                        let mut c = parse_hex_color(&edit.accent_color, env_color(edit.env));
                        if ui.color_edit_button_srgba(&mut c).changed() {
                            edit.accent_color = format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut edit.accent_color)
                                .desired_width(82.0)
                                .hint_text("#RRGGBB"),
                        );
                        if ui.button("環境既定").clicked() {
                            edit.accent_color = edit.env.default_accent_hex().to_string();
                        }
                    });
                    ui.end_row();

                    ui.label("安全オプション:");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut edit.read_only, "読み取り専用 (Read-Only) で接続");
                        ui.checkbox(&mut edit.confirm_on_commit, "コミット時に確認ダイアログ");
                        ui.checkbox(&mut edit.confirm_on_dml_ddl, "DML / DDL 実行時に確認");
                    });
                    ui.end_row();
                });
        });

    ui.add_space(8.0);
    let mut keep_editing = true;
    ui.horizontal(|ui| {
        if ui.button("保存").clicked() {
            if edit.name.trim().is_empty() {
                edit.name = "無題の接続".to_string();
            }
            if let Some(existing) = state.profiles.iter_mut().find(|p| p.id == edit.id) {
                *existing = edit.clone();
            } else {
                state.profiles.push(edit.clone());
            }
            state.login_dialog.selected_profile_id = Some(edit.id.clone());
            if edit.env == EnvironmentTier::Production {
                state.login_dialog.production_expanded = true;
            }
            actions.push(AppAction::SaveProfiles);
            keep_editing = false;
        }
        if ui.button("キャンセル").clicked() {
            keep_editing = false;
        }
    });

    if keep_editing {
        state.login_dialog.editing_profile = Some(edit);
    }
}

/// 安全確認モーダルを描画する。
///
/// 誤って Enter キーを連打しても確定されないよう、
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
    }
}

/// `tnsnames.ora` を探索・パースし、ログインダイアログの TNS 候補キャッシュを更新する。
fn reload_tns_candidates(state: &mut UiState) {
    state.login_dialog.tns_loaded = true;
    state.login_dialog.tns_entries.clear();
    state.login_dialog.tns_source_path = None;

    let override_path = if state.config.tns_admin_path.trim().is_empty() {
        None
    } else {
        Some(state.config.tns_admin_path.as_str())
    };
    let Some(path) = find_tnsnames_path(override_path) else {
        return;
    };
    if let Ok(content) = read_tnsnames_file(&path) {
        state.login_dialog.tns_entries = parse_tnsnames(&content);
        state.login_dialog.tns_source_path = Some(path.display().to_string());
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
/// 編集中の設定は `state.config` へ直接反映されるため（フォントサイズやダークテーマ等の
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
                                            _ => {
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

/// データベース情報ダイアログ（Vivivi スタイル：左カテゴリ一覧｜右詳細ペイン）を描画する。
pub fn render_db_info_dialog(
    ctx: &egui::Context,
    state: &mut UiState,
    actions: &mut Vec<AppAction>,
) {
    if !state.show_db_info_dialog {
        return;
    }

    // 未取得かつ読込中でなければ自動でバックグラウンド取得を開始する
    if state.active_profile.is_some() && state.db_info_snapshot.is_none() && !state.db_info_loading
    {
        actions.push(AppAction::LoadDbInfo);
    }

    let mut open = state.show_db_info_dialog;
    let mut close_clicked = false;
    let mut reload_clicked = false;

    let screen_rect = ctx.content_rect();
    let backdrop_alpha = if state.config.dark_mode { 140 } else { 90 };
    egui::Area::new(egui::Id::unique("db_info_modal_backdrop_area"))
        .order(egui::Order::Middle)
        .fixed_pos(screen_rect.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen_rect, 0.0, Color32::from_black_alpha(backdrop_alpha));
            ui.allocate_response(screen_rect.size(), egui::Sense::click_and_drag());
        });

    let cat_id = egui::Id::unique("db_info_selected_category");
    let mut selected_cat: usize = ctx.data_mut(|d| d.get_temp::<usize>(cat_id).unwrap_or(0));
    let categories = [
        "1. 概要・バージョン",
        "2. 文字コード・ロケール",
        "3. メモリ情報",
        "4. 表領域",
        "5. セッション・パラメータ",
    ];

    const LEFT_PANE_W: f32 = 195.0;
    let dialog_width = (screen_rect.width() - 48.0).clamp(520.0, 780.0);
    let dialog_height = (screen_rect.height() - 48.0).clamp(360.0, 500.0);
    let default_pos = egui::pos2(
        (screen_rect.center().x - dialog_width * 0.5).max(16.0),
        (screen_rect.center().y - dialog_height * 0.5).max(16.0),
    );

    egui::Window::new("データベース情報")
        .id(egui::Id::unique("ququ_db_info_modal_v2"))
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
            let Some(prof) = state.active_profile.clone() else {
                ui.label("データベースに接続されていません。");
                return;
            };

            ui.vertical(|ui| {
                let available_height = (ui.available_height() - 40.0).max(200.0);
                ui.allocate_ui_with_layout(
                    egui::Vec2::new(ui.available_width(), available_height),
                    egui::Layout::left_to_right(Align::TOP),
                    |ui| {
                        // 左ペイン：カテゴリ一覧
                        ui.allocate_ui_with_layout(
                            egui::Vec2::new(LEFT_PANE_W, available_height),
                            egui::Layout::top_down_justified(Align::LEFT),
                            |ui| {
                                ui.set_width(LEFT_PANE_W);
                                for (idx, name) in categories.iter().enumerate() {
                                    if ui.selectable_label(selected_cat == idx, *name).clicked() {
                                        selected_cat = idx;
                                    }
                                }
                            },
                        );

                        ui.separator();

                        // 右ペイン：選択カテゴリの詳細（実データ表表示）
                        let right_pane_width = (dialog_width - LEFT_PANE_W - 44.0).max(240.0);
                        ui.allocate_ui_with_layout(
                            egui::Vec2::new(right_pane_width, available_height),
                            egui::Layout::top_down(Align::LEFT),
                            |ui| {
                                ui.set_width(right_pane_width);
                                ui.set_max_width(right_pane_width);
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                egui::ScrollArea::both()
                                    .id_salt("db_info_dialog_scroll")
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.heading(
                                                categories
                                                    .get(selected_cat)
                                                    .copied()
                                                    .unwrap_or("データベース情報"),
                                            );
                                            ui.add_space(6.0);

                                            // カテゴリ 0 の先頭にはプロファイル基本情報をカード表示
                                            if selected_cat == 0 {
                                                egui::Frame::group(ui.style())
                                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                                    .corner_radius(6.0)
                                                    .show(ui, |ui| {
                                                        ui.set_min_width(
                                                            (right_pane_width - 36.0).max(200.0),
                                                        );
                                                        ui.label(
                                                            RichText::new("接続プロファイル")
                                                                .strong()
                                                                .size(13.0),
                                                        );
                                                        ui.add_space(2.0);
                                                        ui.separator();
                                                        ui.add_space(4.0);
                                                        egui::Grid::new("db_info_overview_grid")
                                                            .num_columns(2)
                                                            .min_col_width(130.0)
                                                            .spacing([16.0, 6.0])
                                                            .striped(true)
                                                            .show(ui, |ui| {
                                                                ui.style_mut().wrap_mode =
                                                                    Some(egui::TextWrapMode::Extend);
                                                                let kv = [
                                                                    ("接続名", prof.name.as_str()),
                                                                    ("環境", prof.env.badge_text()),
                                                                    ("DBMS", prof.db_type.label()),
                                                                ];
                                                                for (k, v) in kv {
                                                                    ui.label(
                                                                        RichText::new(k)
                                                                            .color(Color32::GRAY)
                                                                            .small(),
                                                                    );
                                                                    ui.label(
                                                                        RichText::new(v).strong(),
                                                                    );
                                                                    ui.end_row();
                                                                }
                                                                ui.label(
                                                                    RichText::new("接続先")
                                                                        .color(Color32::GRAY)
                                                                        .small(),
                                                                );
                                                                ui.label(prof.display_target());
                                                                ui.end_row();
                                                                ui.label(
                                                                    RichText::new(
                                                                        "ユーザー / スキーマ",
                                                                    )
                                                                    .color(Color32::GRAY)
                                                                    .small(),
                                                                );
                                                                ui.label(if prof.username.is_empty()
                                                                {
                                                                    "(なし)"
                                                                } else {
                                                                    &prof.username
                                                                });
                                                                ui.end_row();
                                                                ui.label(
                                                                    RichText::new("セッション状態")
                                                                        .color(Color32::GRAY)
                                                                        .small(),
                                                                );
                                                                ui.label(if state.read_only_session
                                                                {
                                                                    "読み取り専用"
                                                                } else {
                                                                    "更新許可"
                                                                });
                                                                ui.end_row();
                                                            });
                                                    });
                                                ui.add_space(10.0);
                                            }

                                            if state.db_info_loading {
                                                ui.horizontal(|ui| {
                                                    ui.spinner();
                                                    ui.label("データベース情報を取得中...");
                                                });
                                            } else if let Some(snapshot) = &state.db_info_snapshot {
                                                let matching: Vec<_> = snapshot
                                                    .sections
                                                    .iter()
                                                    .enumerate()
                                                    .filter(|(_, s)| s.category_idx == selected_cat)
                                                    .collect();
                                                if matching.is_empty() {
                                                    ui.label(
                                                        RichText::new("表示できる情報はありません。")
                                                            .color(Color32::GRAY),
                                                    );
                                                }
                                                let header_color = if state.config.dark_mode {
                                                    Color32::from_rgb(150, 195, 255)
                                                } else {
                                                    Color32::from_rgb(30, 85, 165)
                                                };
                                                for (sec_idx, sec) in matching {
                                                    egui::Frame::group(ui.style())
                                                        .inner_margin(egui::Margin::symmetric(
                                                            10, 8,
                                                        ))
                                                        .corner_radius(6.0)
                                                        .show(ui, |ui| {
                                                            ui.set_min_width(
                                                                (right_pane_width - 36.0)
                                                                    .max(200.0),
                                                            );
                                                            ui.label(
                                                                RichText::new(&sec.title)
                                                                    .strong()
                                                                    .size(13.0),
                                                            );
                                                            ui.add_space(2.0);
                                                            ui.separator();
                                                            ui.add_space(4.0);
                                                            if let Some(err) = &sec.error {
                                                                ui.label(
                                                                    RichText::new(format!(
                                                                        "取得不可（権限不足または未対応）: {err}"
                                                                    ))
                                                                    .small()
                                                                    .color(Color32::from_rgb(
                                                                        210, 120, 60,
                                                                    )),
                                                                );
                                                            } else if sec.rows.is_empty() {
                                                                ui.label(
                                                                    RichText::new("(データなし)")
                                                                        .small()
                                                                        .color(Color32::GRAY),
                                                                );
                                                            } else {
                                                                egui::Grid::new((
                                                                    "db_info_sec_grid",
                                                                    sec_idx,
                                                                ))
                                                                .striped(true)
                                                                .num_columns(
                                                                    sec.columns.len().max(1),
                                                                )
                                                                .min_col_width(80.0)
                                                                .spacing([18.0, 5.0])
                                                                .show(ui, |ui| {
                                                                    ui.style_mut().wrap_mode =
                                                                        Some(egui::TextWrapMode::Extend);
                                                                    for col in &sec.columns {
                                                                        ui.label(
                                                                            RichText::new(col)
                                                                                .strong()
                                                                                .small()
                                                                                .color(
                                                                                    header_color,
                                                                                ),
                                                                        );
                                                                    }
                                                                    ui.end_row();
                                                                    for row in &sec.rows {
                                                                        for cell in row {
                                                                            ui.label(cell);
                                                                        }
                                                                        ui.end_row();
                                                                    }
                                                                });
                                                            }
                                                        });
                                                    ui.add_space(10.0);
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
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!state.db_info_loading, egui::Button::new("再読込"))
                        .clicked()
                    {
                        reload_clicked = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("閉じる").clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            close_clicked = true;
                        }
                    });
                });
            });
        });

    if reload_clicked {
        actions.push(AppAction::LoadDbInfo);
    }
    if close_clicked || !open {
        state.show_db_info_dialog = false;
    }
}

/// ヘルプメニューから開くバージョン情報ダイアログを描画する。
///
/// バージョン番号はソースにハードコーディングせず、`Cargo.toml` 由来の `state.app_version` を表示する。
pub fn render_version_dialog(ctx: &egui::Context, state: &mut UiState) {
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

    egui::Window::new("バインド変数の入力")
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
