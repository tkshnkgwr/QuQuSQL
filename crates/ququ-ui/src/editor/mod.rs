//! 行番号ガター・カラムルーラー・シンタックスハイライト・括弧/現在行ハイライト・
//! 矩形選択・コード補完・検索置換パネルを備えた SQL エディタウィジェット。

mod highlight;
mod ops;
mod search;

pub use highlight::build_column_ruler;
pub(crate) use ops::{clamp_char_range, offset_to_line_col};
pub use ops::{
    delete_rect_text, extract_rect_text, format_active_sql, indent_selection,
    line_col_to_byte_offset, refresh_completion_items, toggle_block_comment, toggle_line_comment,
    transform_selection_case,
};

use highlight::build_highlight_job;
use ops::{apply_selected_completion, byte_to_char_idx, char_to_byte_idx};
use search::{find_all_matches, render_find_replace_bar};

use crate::state::{
    AppAction, CompletionState, EditorOptions, FindReplaceState, RectSelection, SqlTab,
};
use crate::theme::AppTheme;
use egui::text::{CCursor, CCursorRange};
use egui::{Align, Color32, FontFamily, FontId, Key, Modifiers, RichText, Ui};
use ququ_core::SchemaObject;
use ququ_sql::parameter_hint_at_cursor;

/// SQL エディタペイン描画（[`render_editor_pane`]）に必要な状態・設定の参照群。
pub struct EditorPaneContext<'a> {
    /// 描画対象の SQL タブ状態。
    pub tab: &'a mut SqlTab,
    /// 検索・置換パネルの状態。
    pub find_replace: &'a mut FindReplaceState,
    /// エディタ表示・矩形選択オプション。
    pub editor_opts: &'a mut EditorOptions,
    /// コード補完・パラメータヒント状態。
    pub completion: &'a mut CompletionState,
    /// 補完候補として参照する DB オブジェクト一覧。
    pub objects: &'a [SchemaObject],
    /// 現在選択中のスキーマ（オーナー）名。
    pub selected_owner: &'a str,
    /// エラーログ等から要求された保留中の `(行, 列)` ジャンプ先。
    pub pending_jump: &'a mut Option<(usize, usize)>,
    /// 適用中のカラーテーマ。
    pub theme: &'a AppTheme,
    /// エディタフォントサイズ（pt）。
    pub font_size: f32,
    /// モーダル表示中などにエディタ内ショートカットを抑止するか。
    pub shortcuts_blocked: bool,
}

/// 左上ペインの SQL エディタ本体・検索置換バー・矩形選択バー・補完ポップアップを描画する。
pub fn render_editor_pane(ui: &mut Ui, ctx: EditorPaneContext<'_>, actions: &mut Vec<AppAction>) {
    let EditorPaneContext {
        tab,
        find_replace,
        editor_opts,
        completion,
        objects,
        selected_owner,
        pending_jump,
        theme,
        font_size,
        shortcuts_blocked,
    } = ctx;
    // 検索・置換パネル（選択範囲内置換対応）
    if find_replace.open {
        render_find_replace_bar(ui, tab, find_replace);
        ui.separator();
    }

    // 矩形選択アクティブ時の操作バー
    if let Some(rect) = editor_opts.rect_selection {
        let mut clear_rect = false;
        let mut copy_rect = false;
        let mut delete_rect = false;
        let (l0, l1, c0, c1) = rect.bounds();
        egui::Frame::NONE
            .fill(if theme.dark_mode {
                Color32::from_rgb(45, 55, 72)
            } else {
                Color32::from_rgb(225, 238, 255)
            })
            .inner_margin(egui::Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "矩形選択: {l0}〜{l1}行 / {c0}〜{c1}桁 (Alt+Shift+矢印で拡張)"
                        ))
                        .small()
                        .strong(),
                    );
                    if ui.small_button("矩形コピー").clicked() {
                        copy_rect = true;
                    }
                    if ui.small_button("矩形削除").clicked() {
                        delete_rect = true;
                    }
                    if ui.small_button("解除 (Esc)").clicked() {
                        clear_rect = true;
                    }
                });
            });
        if copy_rect {
            let extracted = extract_rect_text(&tab.text, rect);
            ui.ctx().copy_text(extracted);
        }
        if delete_rect {
            delete_rect_text(tab, rect);
            clear_rect = true;
        }
        if clear_rect {
            editor_opts.rect_selection = None;
        }
        ui.separator();
    }

    // パラメータヒント表示バー（Ctrl+Shift+Space）
    if let Some(hint) = completion.param_hint.clone() {
        egui::Frame::NONE
            .fill(if theme.dark_mode {
                Color32::from_rgb(40, 48, 60)
            } else {
                Color32::from_rgb(245, 248, 255)
            })
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("💡 {hint}")).small().monospace());
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("×").clicked() {
                            completion.param_hint = None;
                        }
                    });
                });
            });
    }

    let editor_id = ui.make_persistent_id(format!("sql_editor_{}", tab.id));

    // エディタ専用ショートカット（補完 Ctrl+Space / ヒント Ctrl+Shift+Space / 矩形選択 Alt+Shift+矢印 / 補完操作）
    // ※ TextEdit 本体が Tab / Enter / 矢印キーを消費する前に横取りする必要があるため、描画前に先に consume_key を行う。
    let (trigger_comp, trigger_hint, rect_dir, esc_pressed, comp_up, comp_down, comp_accept) =
        if shortcuts_blocked {
            (false, false, None, false, false, false, false)
        } else {
            ui.input_mut(|i| {
                let comp = i.consume_key(Modifiers::CTRL, Key::Space);
                let hint = i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Space);
                let rdir = if i.modifiers.alt && i.modifiers.shift {
                    if i.key_pressed(Key::ArrowUp) {
                        Some((-1isize, 0isize))
                    } else if i.key_pressed(Key::ArrowDown) {
                        Some((1, 0))
                    } else if i.key_pressed(Key::ArrowLeft) {
                        Some((0, -1))
                    } else if i.key_pressed(Key::ArrowRight) {
                        Some((0, 1))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let esc = i.key_pressed(Key::Escape);
                let cu = completion.open && i.consume_key(Modifiers::NONE, Key::ArrowUp);
                let cd = completion.open && i.consume_key(Modifiers::NONE, Key::ArrowDown);
                let ca = completion.open
                    && (i.consume_key(Modifiers::NONE, Key::Tab)
                        || i.consume_key(Modifiers::NONE, Key::Enter));
                (comp, hint, rdir, esc, cu, cd, ca)
            })
        };

    if esc_pressed {
        completion.open = false;
        completion.param_hint = None;
        editor_opts.rect_selection = None;
    }

    if let Some((dl, dc)) = rect_dir {
        let line_count = tab.text.split('\n').count().max(1);
        let rect = editor_opts.rect_selection.get_or_insert(RectSelection {
            anchor_line: tab.cursor_line.max(1),
            anchor_col: tab.cursor_col.max(1),
            focus_line: tab.cursor_line.max(1),
            focus_col: tab.cursor_col.max(1),
        });
        rect.focus_line = (rect.focus_line as isize + dl).clamp(1, line_count as isize) as usize;
        rect.focus_col = (rect.focus_col as isize + dc).max(1) as usize;
    }

    if trigger_hint {
        if let Some(hint) = parameter_hint_at_cursor(&tab.text, tab.cursor_byte_offset) {
            completion.param_hint = Some(format!("{} — {}", hint.signature, hint.description));
        } else {
            completion.param_hint =
                Some("カーソル位置に関数呼び出しが見つかりません。".to_string());
        }
    }

    if trigger_comp {
        refresh_completion_items(tab, completion, objects, selected_owner, actions);
        completion.open = !completion.items.is_empty();
        completion.selected_idx = 0;
    }

    if completion.open && !completion.items.is_empty() {
        if comp_up {
            completion.selected_idx = if completion.selected_idx == 0 {
                completion.items.len() - 1
            } else {
                completion.selected_idx - 1
            };
        }
        if comp_down {
            completion.selected_idx = (completion.selected_idx + 1) % completion.items.len();
        }
        if comp_accept {
            apply_selected_completion(tab, completion);
        }
    }

    // エラーログクリック等からの行・列ジャンプ要求をカーソルへ反映する
    if let Some((line, col)) = pending_jump.take() {
        let byte_off = line_col_to_byte_offset(&tab.text, line, col);
        let c_idx = byte_to_char_idx(&tab.text, byte_off);
        tab.cursor_byte_offset = byte_off;
        tab.cursor_line = line.max(1);
        tab.cursor_col = col.max(1);
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), editor_id) {
            state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(c_idx))));
            state.store(ui.ctx(), editor_id);
        }
        ui.memory_mut(|m| m.request_focus(editor_id));
    }

    // 検索ジャンプ等で予約された選択範囲をカーソル状態へ反映する
    if let Some((start_b, end_b)) = find_replace.pending_select_range.take() {
        let c_start = byte_to_char_idx(&tab.text, start_b);
        let c_end = byte_to_char_idx(&tab.text, end_b);
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), editor_id) {
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(c_start),
                CCursor::new(c_end),
            )));
            state.store(ui.ctx(), editor_id);
        }
        ui.memory_mut(|m| m.request_focus(editor_id));
    }

    let font_id = FontId::new(font_size, FontFamily::Monospace);
    let line_count = tab.text.split('\n').count().max(1);
    let gutter_digits = line_count.to_string().len().max(3);
    let gutter_width = (gutter_digits as f32) * (font_size * 0.65) + 14.0;
    let cursor_byte = tab.cursor_byte_offset;
    let show_invis = editor_opts.show_invisibles;
    let rect_sel = editor_opts.rect_selection;

    egui::Frame::NONE.fill(theme.editor_bg).show(ui, |ui| {
        // 上部カラムルーラー（10 桁目盛り）
        if editor_opts.show_ruler {
            egui::Frame::NONE
                .fill(theme.editor_gutter_bg)
                .inner_margin(egui::Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(gutter_width + 4.0);
                        let ruler = build_column_ruler(140);
                        ui.add(
                            egui::Label::new(
                                RichText::new(ruler)
                                    .font(font_id.clone())
                                    .color(theme.editor_gutter_fg),
                            )
                            .selectable(false),
                        );
                    });
                });
        }

        egui::ScrollArea::both()
            .id_salt(format!("editor_scroll_{}", tab.id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    // 左ガター：行番号（現在行はマーカー強調）
                    let mut line_nums = String::with_capacity(line_count * 6);
                    for idx in 1..=line_count {
                        if idx > 1 {
                            line_nums.push('\n');
                        }
                        let mark = if idx == tab.cursor_line { ">" } else { " " };
                        line_nums.push_str(&format!("{mark}{idx:>gutter_digits$}"));
                    }

                    egui::Frame::NONE
                        .fill(theme.editor_gutter_bg)
                        .inner_margin(egui::Margin::symmetric(4, 4))
                        .show(ui, |ui| {
                            ui.set_min_width(gutter_width);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(line_nums)
                                        .font(font_id.clone())
                                        .color(theme.editor_gutter_fg),
                                )
                                .selectable(false),
                            );
                        });

                    // SQL シンタックスハイライト＋現在行・対応括弧・不可視文字・矩形選択・検索ヒットハイライト用 Layouter
                    let theme_clone = theme.clone();
                    let font_clone = font_id.clone();
                    let search_matches = if find_replace.open && !find_replace.query.is_empty() {
                        find_all_matches(&tab.text, find_replace)
                    } else {
                        Vec::new()
                    };
                    let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
                        let mut job = build_highlight_job(
                            text.as_str(),
                            &theme_clone,
                            font_clone.clone(),
                            cursor_byte,
                            show_invis,
                            rect_sel,
                            &search_matches,
                        );
                        job.wrap.max_width = wrap_width;
                        ui.fonts_mut(|f| f.layout_job(job))
                    };

                    let output = egui::TextEdit::multiline(&mut tab.text)
                        .id(editor_id)
                        .font(font_id)
                        .code_editor()
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY)
                        .desired_rows(20)
                        .lock_focus(true)
                        .layouter(&mut layouter)
                        .show(ui);

                    if output.response.changed() {
                        tab.dirty = true;
                        // 補完が開いている場合は入力に追従して絞り込む
                        if completion.open {
                            refresh_completion_items(
                                tab,
                                completion,
                                objects,
                                selected_owner,
                                actions,
                            );
                            if completion.items.is_empty() {
                                completion.open = false;
                            } else {
                                completion.selected_idx =
                                    completion.selected_idx.min(completion.items.len() - 1);
                            }
                        }
                    }

                    // 現在のカーソル位置・選択範囲をバイトオフセットへ変換して保持する
                    if let Some(range) = output.cursor_range {
                        let primary: usize = range.primary.index.into();
                        let secondary: usize = range.secondary.index.into();
                        let byte_off = char_to_byte_idx(&tab.text, primary);
                        tab.cursor_byte_offset = byte_off;
                        let (line, col) = offset_to_line_col(&tab.text, byte_off);
                        tab.cursor_line = line;
                        tab.cursor_col = col;

                        if primary != secondary {
                            let a = char_to_byte_idx(&tab.text, primary.min(secondary));
                            let b = char_to_byte_idx(&tab.text, primary.max(secondary));
                            tab.selection_byte_range = Some((a, b));
                        } else {
                            tab.selection_byte_range = None;
                        }
                    }
                });
            });
    });

    // コード補完ポップアップパネル（アクティブ時のみ表示）
    if completion.open && !completion.items.is_empty() {
        let mut picked: Option<usize> = None;
        egui::Frame::NONE
            .fill(if theme.dark_mode {
                Color32::from_rgb(35, 39, 46)
            } else {
                Color32::from_rgb(248, 250, 253)
            })
            .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(56, 132, 244)))
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("コード補完 (↑↓選択 / Tab・Enter確定 / Esc閉じる)")
                            .small()
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("×").clicked() {
                            completion.open = false;
                        }
                    });
                });
                egui::ScrollArea::vertical()
                    .id_salt("completion_popup_scroll")
                    .max_height(140.0)
                    .show(ui, |ui| {
                        for (idx, item) in completion.items.iter().enumerate() {
                            let selected = idx == completion.selected_idx;
                            let text = if item.detail.is_empty() {
                                item.label.clone()
                            } else {
                                format!("{}   — {}", item.label, item.detail)
                            };
                            if ui
                                .selectable_label(selected, RichText::new(text).monospace().small())
                                .clicked()
                            {
                                picked = Some(idx);
                            }
                        }
                    });
            });
        if let Some(idx) = picked {
            completion.selected_idx = idx;
            apply_selected_completion(tab, completion);
        }
    }
}

#[cfg(test)]
mod tests;
