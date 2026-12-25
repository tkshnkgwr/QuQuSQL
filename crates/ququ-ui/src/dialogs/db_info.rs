//! データベース情報ダイアログ（カード風レイアウト＆カラーヘッダ）。

use crate::state::{AppAction, UiState};
use egui::{Align, Color32, RichText};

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
