//! 接続・ログインおよび接続プロファイル管理ダイアログ。

use crate::state::{AppAction, UiState};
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
    let screen_rect = ctx.content_rect();
    let backdrop_alpha = if state.config.dark_mode { 140 } else { 90 };
    egui::Area::new(egui::Id::unique("login_modal_backdrop_area"))
        .order(egui::Order::Middle)
        .fixed_pos(screen_rect.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen_rect, 0.0, Color32::from_black_alpha(backdrop_alpha));
            ui.allocate_response(screen_rect.size(), egui::Sense::click_and_drag());
        });

    egui::Window::new("データベース接続・ログイン")
        .order(egui::Order::Foreground)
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
