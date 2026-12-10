//! SQL タブバーの描画および SQL ファイルの開く・保存・文字コード変換を担うサブモジュール。

use crate::state::{SqlTab, UiState};
use crate::theme::AppTheme;
use egui::{Color32, RichText, Sense, Ui};
use ququ_core::{LineEnding, TextEncoding, detect_and_decode_text, encode_text};
use std::fs;

/// Zed 風の SQL タブバー（左右移動ボタン・横スクロール・各タブ閉じるボタン）を描画する。
pub(super) fn render_sql_tab_bar(ui: &mut Ui, state: &mut UiState, theme: &AppTheme) {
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
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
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
                                                        ui.close();
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            idx > 0,
                                                            egui::Button::new("左へ移動"),
                                                        )
                                                        .clicked()
                                                    {
                                                        move_left_idx = Some(idx);
                                                        ui.close();
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            idx + 1 < tab_count,
                                                            egui::Button::new("右へ移動"),
                                                        )
                                                        .clicked()
                                                    {
                                                        move_right_idx = Some(idx);
                                                        ui.close();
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
                                                        ui.close();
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
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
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
                    state.tab_scroll_offset =
                        scroll_out.state.clamped_offset().x.clamp(0.0, max_scroll);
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

/// SQL ファイル選択ダイアログを開き、BOM・改行コードを判別して新しいタブとして読み込む。
pub(super) fn open_sql_file(state: &mut UiState) {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("SQL ファイル", &["sql", "txt"])
        .pick_file()
    else {
        return;
    };

    if let Ok(bytes) = fs::read(&path) {
        let (text, encoding, line_ending) =
            decode_sql_bytes(&bytes, &state.config.default_line_ending);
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
pub(super) fn save_active_tab(state: &mut UiState, force_dialog: bool) {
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
pub(super) fn decode_sql_bytes(bytes: &[u8], fallback_eol: &str) -> (String, String, String) {
    let (text, enc, eol) = detect_and_decode_text(bytes, fallback_eol);
    (text, enc.as_id().to_string(), eol.as_id().to_string())
}

/// エディタ本文を指定の文字コード（UTF-8 / UTF-8 BOM / Shift_JIS / EUC-JP）および改行コード（CRLF / LF / CR）へ変換する。
pub(super) fn encode_sql_bytes(text: &str, encoding: &str, line_ending: &str) -> Vec<u8> {
    encode_text(
        text,
        TextEncoding::from_id(encoding),
        LineEnding::from_id(line_ending),
    )
}
