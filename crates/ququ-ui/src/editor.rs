//! 行番号ガター・カラムルーラー・シンタックスハイライト・括弧/現在行ハイライト・
//! 矩形選択・コード補完・検索置換パネルを備えた SQL エディタウィジェット。

use crate::state::{
    AppAction, CompletionItem, CompletionState, EditorOptions, FindReplaceState, RectSelection,
    SqlTab,
};
use crate::theme::AppTheme;
use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{Align, Color32, FontFamily, FontId, Key, Modifiers, RichText, TextFormat, Ui};
use ququ_core::SchemaObject;
use ququ_sql::{
    CompletionContext, TokenKind, analyze_completion_context, format_sql, parameter_hint_at_cursor,
    sql_builtin_functions, sql_keywords, tokenize,
};
use regex::{Regex, RegexBuilder};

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

/// 検索・置換パネルを描画する。
fn render_find_replace_bar(ui: &mut Ui, tab: &mut SqlTab, state: &mut FindReplaceState) {
    let matches = find_all_matches(&tab.text, state);
    let match_count = matches.len();
    let regex_err = if state.use_regex && !state.query.is_empty() {
        RegexBuilder::new(&state.query)
            .case_insensitive(!state.case_sensitive)
            .build()
            .err()
            .map(|e| e.to_string())
    } else {
        None
    };

    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("検索:");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.query)
                        .desired_width(220.0)
                        .hint_text("検索文字列..."),
                );

                // Ctrl+F などで開かれた直後に検索入力欄へ確実にフォーカスを移動する
                if state.focus_query_pending {
                    state.focus_query_pending = false;
                    resp.request_focus();
                }
                if resp.changed() {
                    state.last_match_idx = None;
                }

                let (enter_pressed, shift_held) =
                    ui.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.shift));
                let enter_nav = enter_pressed && (resp.has_focus() || resp.lost_focus());

                if ui.button("▲ 前へ").clicked() || (enter_nav && shift_held) {
                    jump_to_match(tab, state, &matches, false);
                }
                if ui.button("▼ 次へ").clicked() || (enter_nav && !shift_held) {
                    jump_to_match(tab, state, &matches, true);
                }

                if ui.checkbox(&mut state.case_sensitive, "大小区別").changed() {
                    state.last_match_idx = None;
                }
                if ui.checkbox(&mut state.use_regex, "正規表現").changed() {
                    state.last_match_idx = None;
                }
                ui.checkbox(&mut state.show_replace, "置換");

                if let Some(err) = regex_err {
                    ui.label(
                        RichText::new(format!("正規表現エラー: {err}"))
                            .small()
                            .color(Color32::from_rgb(220, 70, 70)),
                    );
                } else if !state.query.is_empty() {
                    ui.label(RichText::new(format!("{match_count} 件")).small().color(
                        if match_count == 0 {
                            Color32::from_rgb(200, 60, 60)
                        } else {
                            Color32::GRAY
                        },
                    ));
                }

                if !state.status_msg.is_empty() {
                    ui.label(
                        RichText::new(&state.status_msg)
                            .small()
                            .color(Color32::GRAY),
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("×").clicked() {
                        state.open = false;
                        state.status_msg.clear();
                    }
                });
            });

            if state.show_replace {
                ui.horizontal(|ui| {
                    ui.label("置換:");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.replace_with)
                            .desired_width(220.0)
                            .hint_text("置換後文字列..."),
                    );

                    if ui.button("1件置換").clicked() {
                        replace_current_or_next(tab, state, &matches);
                    }
                    if ui.button("すべて置換").clicked() {
                        replace_all_matches(tab, state, &matches);
                    }
                    ui.checkbox(&mut state.selection_only, "選択範囲内のみ");
                });
            }
        });
}

/// 10 桁ごとのカラムルーラー文字列を生成する（例: `....+....1....+....2`）。
pub fn build_column_ruler(width_cols: usize) -> String {
    let mut out = String::with_capacity(width_cols);
    for col in 1..=width_cols {
        if col % 10 == 0 {
            let d = (col / 10) % 10;
            out.push((b'0' + d as u8) as char);
        } else if col % 5 == 0 {
            out.push('+');
        } else {
            out.push('.');
        }
    }
    out
}

/// カーソル位置直前・直後の `(` / `)` に対応する括弧ペアのバイト位置 `(open, close)` を返す。
fn find_matching_paren_pair(text: &str, cursor_byte: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let cursor_byte = cursor_byte.min(bytes.len());
    let probe = if cursor_byte < bytes.len() && matches!(bytes[cursor_byte], b'(' | b')') {
        cursor_byte
    } else if cursor_byte > 0 && matches!(bytes[cursor_byte - 1], b'(' | b')') {
        cursor_byte - 1
    } else {
        return None;
    };

    if bytes[probe] == b'(' {
        let mut depth = 0usize;
        for (i, &b) in bytes.iter().enumerate().skip(probe) {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((probe, i));
                }
            }
        }
    } else {
        let mut depth = 0usize;
        for i in (0..=probe).rev() {
            if bytes[i] == b')' {
                depth += 1;
            } else if bytes[i] == b'(' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((i, probe));
                }
            }
        }
    }
    None
}

/// `ququ_sql::tokenize` の結果をもとに色付き `LayoutJob` を生成する。
///
/// 現在行ハイライト、対応括弧ハイライト、空白/タブ/全角スペース可視化、矩形選択範囲ハイライト、および検索ヒットハイライトを統合描画する。
fn build_highlight_job(
    text: &str,
    theme: &AppTheme,
    font_id: FontId,
    cursor_byte: usize,
    show_invisibles: bool,
    rect_sel: Option<RectSelection>,
    search_matches: &[(usize, usize)],
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let tokens = tokenize(text);

    // 現在行のバイト範囲を特定
    let safe_cur = floor_char_boundary(text, cursor_byte);
    let cur_line_start = text[..safe_cur].rfind('\n').map_or(0, |i| i + 1);
    let cur_line_end = text[safe_cur..]
        .find('\n')
        .map_or(text.len(), |rel| safe_cur + rel);

    let paren_pair = find_matching_paren_pair(text, safe_cur);
    let cur_line_bg = if theme.dark_mode {
        Color32::from_rgba_unmultiplied(255, 255, 255, 14)
    } else {
        Color32::from_rgba_unmultiplied(45, 125, 225, 18)
    };
    let paren_bg = if theme.dark_mode {
        Color32::from_rgba_unmultiplied(255, 200, 60, 75)
    } else {
        Color32::from_rgba_unmultiplied(255, 210, 60, 120)
    };
    let invis_bg = if theme.dark_mode {
        Color32::from_rgba_unmultiplied(120, 180, 255, 38)
    } else {
        Color32::from_rgba_unmultiplied(100, 160, 240, 45)
    };
    let rect_bg = if theme.dark_mode {
        Color32::from_rgba_unmultiplied(60, 140, 240, 90)
    } else {
        Color32::from_rgba_unmultiplied(60, 140, 240, 75)
    };
    let search_bg = if theme.dark_mode {
        Color32::from_rgba_unmultiplied(240, 180, 40, 110)
    } else {
        Color32::from_rgba_unmultiplied(255, 220, 80, 165)
    };

    let mut line_no = 1usize;
    let mut col_no = 1usize;

    for tok in tokens {
        let base_color = match tok.kind {
            TokenKind::Keyword => theme.keyword,
            TokenKind::StringLiteral => theme.string_lit,
            TokenKind::Number => theme.number_lit,
            TokenKind::Comment => theme.comment,
            TokenKind::BindVar => theme.bind_var,
            TokenKind::Operator | TokenKind::Punctuation => theme.operator,
            TokenKind::Identifier | TokenKind::Whitespace => theme.identifier,
        };

        let start = tok.range.start;
        let slice = &text[tok.range.clone()];

        // 特殊な背景オーバーレイが不要な単純トークンは一括 append して高速化する
        // （数千行の SQL でも 1 文字ずつの TextFormat 生成を避けて 60fps 描画を維持する）
        let touches_cur_line = tok.range.end > cur_line_start && tok.range.start <= cur_line_end;
        let touches_paren =
            paren_pair.is_some_and(|(a, b)| tok.range.contains(&a) || tok.range.contains(&b));
        let touches_search = search_matches
            .iter()
            .any(|&(s, e)| tok.range.end > s && tok.range.start < e);
        let needs_per_char = touches_paren
            || touches_search
            || rect_sel.is_some()
            || (show_invisibles && matches!(tok.kind, TokenKind::Whitespace));

        if !needs_per_char {
            let bg = if touches_cur_line && !slice.contains('\n') {
                cur_line_bg
            } else {
                Color32::TRANSPARENT
            };
            job.append(
                slice,
                0.0,
                TextFormat {
                    font_id: font_id.clone(),
                    color: base_color,
                    background: bg,
                    ..Default::default()
                },
            );
            for ch in slice.chars() {
                if ch == '\n' {
                    line_no += 1;
                    col_no = 1;
                } else {
                    col_no += 1;
                }
            }
            continue;
        }

        for (rel_idx, ch) in slice.char_indices() {
            let abs_idx = start + rel_idx;
            let ch_str = &slice[rel_idx..rel_idx + ch.len_utf8()];
            let in_rect = rect_sel.is_some_and(|rs| {
                let (l0, l1, c0, c1) = rs.bounds();
                line_no >= l0 && line_no <= l1 && col_no >= c0 && col_no <= c1
            });
            let is_paren = paren_pair.is_some_and(|(a, b)| abs_idx == a || abs_idx == b);
            let in_search = search_matches
                .iter()
                .any(|&(s, e)| abs_idx >= s && abs_idx < e);
            let is_invis = show_invisibles && matches!(ch, ' ' | '\t' | '\u{3000}');
            let in_cur_line = abs_idx >= cur_line_start && abs_idx <= cur_line_end && ch != '\n';

            let bg = if is_paren {
                paren_bg
            } else if in_search {
                search_bg
            } else if in_rect {
                rect_bg
            } else if is_invis {
                invis_bg
            } else if in_cur_line {
                cur_line_bg
            } else {
                Color32::TRANSPARENT
            };

            let underline = if is_invis && ch == '\u{3000}' {
                egui::Stroke::new(1.5_f32, Color32::from_rgb(220, 120, 40))
            } else {
                egui::Stroke::NONE
            };

            job.append(
                ch_str,
                0.0,
                TextFormat {
                    font_id: font_id.clone(),
                    color: base_color,
                    background: bg,
                    underline,
                    ..Default::default()
                },
            );

            if ch == '\n' {
                line_no += 1;
                col_no = 1;
            } else {
                col_no += 1;
            }
        }
    }
    job
}

/// 検索条件に応じた正規表現オブジェクトをコンパイルする。
fn compile_search_regex(state: &FindReplaceState) -> Option<Regex> {
    if state.query.is_empty() {
        return None;
    }
    let pattern = if state.use_regex {
        state.query.clone()
    } else {
        regex::escape(&state.query)
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!state.case_sensitive)
        .build()
        .ok()
}

/// エディタテキスト内の全マッチ位置（開始・終了バイトオフセット）を返す。
fn find_all_matches(text: &str, state: &FindReplaceState) -> Vec<(usize, usize)> {
    let Some(re) = compile_search_regex(state) else {
        return Vec::new();
    };
    re.find_iter(text).map(|m| (m.start(), m.end())).collect()
}

/// 次または前のマッチ箇所へカーソル・選択範囲をジャンプする。
fn jump_to_match(
    tab: &SqlTab,
    state: &mut FindReplaceState,
    matches: &[(usize, usize)],
    forward: bool,
) {
    if matches.is_empty() {
        state.last_match_idx = None;
        state.status_msg = "一致なし".to_string();
        return;
    }
    let next_idx = if let Some(idx) = state.last_match_idx.filter(|&i| i < matches.len()) {
        if forward {
            (idx + 1) % matches.len()
        } else {
            (idx + matches.len() - 1) % matches.len()
        }
    } else {
        let cur = tab.cursor_byte_offset;
        if forward {
            matches.iter().position(|(s, _)| *s >= cur).unwrap_or(0)
        } else {
            matches
                .iter()
                .rposition(|(_, e)| *e <= cur)
                .unwrap_or(matches.len() - 1)
        }
    };
    let (s, e) = matches[next_idx];
    state.last_match_idx = Some(next_idx);
    state.pending_select_range = Some((s, e));
    state.status_msg = format!("{} / {}", next_idx + 1, matches.len());
}

/// 現在選択中（または次の）マッチ箇所を 1 件だけ置換し、次の候補へ進む。
fn replace_current_or_next(
    tab: &mut SqlTab,
    state: &mut FindReplaceState,
    matches: &[(usize, usize)],
) {
    if matches.is_empty() {
        state.status_msg = "一致なし".to_string();
        return;
    }

    let chosen = tab
        .selection_byte_range
        .and_then(|r| clamp_char_range(&tab.text, r))
        .and_then(|sel| matches.iter().copied().find(|m| *m == sel))
        .or_else(|| {
            matches
                .iter()
                .copied()
                .find(|(s, _)| *s >= tab.cursor_byte_offset)
                .or_else(|| matches.first().copied())
        });

    if let Some((s, e)) = chosen {
        tab.text.replace_range(s..e, &state.replace_with);
        tab.dirty = true;
        let new_end = s + state.replace_with.len();
        tab.cursor_byte_offset = new_end;
        state.status_msg = "1件置換しました".to_string();

        let next_matches = find_all_matches(&tab.text, state);
        if let Some(&(ns, ne)) = next_matches
            .iter()
            .find(|(ms, _)| *ms >= new_end)
            .or_else(|| next_matches.first())
        {
            state.pending_select_range = Some((ns, ne));
        }
    }
}

/// すべてのマッチ箇所を後ろから順に一括置換する（選択範囲内置換に対応）。
///
/// バイト位置が前方の置換でズレるのを防ぐため、必ず末尾側のマッチから逆順に `replace_range` を適用する。
fn replace_all_matches(tab: &mut SqlTab, state: &mut FindReplaceState, matches: &[(usize, usize)]) {
    let target_matches: Vec<(usize, usize)> = if state.selection_only {
        if let Some((a, b)) = tab
            .selection_byte_range
            .and_then(|r| clamp_char_range(&tab.text, r))
        {
            matches
                .iter()
                .copied()
                .filter(|&(s, e)| s >= a && e <= b)
                .collect()
        } else {
            Vec::new()
        }
    } else {
        matches.to_vec()
    };

    if target_matches.is_empty() {
        state.status_msg = "一致なし".to_string();
        return;
    }
    let count = target_matches.len();
    for &(s, e) in target_matches.iter().rev() {
        tab.text.replace_range(s..e, &state.replace_with);
    }
    tab.dirty = true;
    state.status_msg = format!("{count} 件置換しました");
}

/// 選択行（またはカーソル行）に対して `-- ` 行コメントのトグルを行う。
///
/// 空白のみの行を除いたすべての対象行がすでに `--` で始まっている場合のみ解除し、
/// 1 行でも非コメント行が混在していれば対象全行（空白行を除く）をコメント化する。
pub fn toggle_line_comment(tab: &mut SqlTab) {
    if let Some(range) = tab.selection_byte_range
        && clamp_char_range(&tab.text, range).is_none()
    {
        return;
    }
    let (start_b, end_b) =
        selected_line_byte_bounds(&tab.text, tab.selection_byte_range, tab.cursor_byte_offset);
    let block = &tab.text[start_b..end_b];
    let lines: Vec<&str> = block.split('\n').collect();
    let all_commented = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.trim_start().starts_with("--"));

    let updated: Vec<String> = lines
        .into_iter()
        .map(|l| {
            if l.trim().is_empty() {
                l.to_string()
            } else if all_commented {
                let lead_len = l.len() - l.trim_start().len();
                let trimmed = &l[lead_len..];
                let body = trimmed
                    .strip_prefix("-- ")
                    .or_else(|| trimmed.strip_prefix("--"))
                    .unwrap_or(trimmed);
                format!("{}{body}", &l[..lead_len])
            } else {
                format!("-- {l}")
            }
        })
        .collect();

    tab.text.replace_range(start_b..end_b, &updated.join("\n"));
    tab.dirty = true;
}

/// 選択範囲（未選択時はカーソル行）に対して `/* ... */` ブロックコメントのトグルを行う。
pub fn toggle_block_comment(tab: &mut SqlTab) {
    let (start_b, end_b) = match tab.selection_byte_range {
        Some(range) => {
            let Some(clamped) = clamp_char_range(&tab.text, range) else {
                return;
            };
            clamped
        }
        None => selected_line_byte_bounds(&tab.text, None, tab.cursor_byte_offset),
    };
    let slice = &tab.text[start_b..end_b];
    let trimmed = slice.trim();
    let replaced = if trimmed.starts_with("/*") && trimmed.ends_with("*/") && trimmed.len() >= 4 {
        trimmed[2..trimmed.len() - 2].trim().to_string()
    } else {
        format!("/* {slice} */")
    };
    tab.text.replace_range(start_b..end_b, &replaced);
    tab.dirty = true;
}

/// 選択行（またはカーソル行）のインデント（4 スペース）を一括増減する。
pub fn indent_selection(tab: &mut SqlTab, dedent: bool) {
    if let Some(range) = tab.selection_byte_range
        && clamp_char_range(&tab.text, range).is_none()
    {
        return;
    }
    let (start_b, end_b) =
        selected_line_byte_bounds(&tab.text, tab.selection_byte_range, tab.cursor_byte_offset);
    let block = &tab.text[start_b..end_b];
    let updated: Vec<String> = block
        .split('\n')
        .map(|l| {
            if dedent {
                if let Some(rest) = l.strip_prefix("    ") {
                    rest.to_string()
                } else if let Some(rest) = l.strip_prefix('\t') {
                    rest.to_string()
                } else {
                    l.trim_start_matches(' ').to_string()
                }
            } else {
                format!("    {l}")
            }
        })
        .collect();
    tab.text.replace_range(start_b..end_b, &updated.join("\n"));
    tab.dirty = true;
}

/// 選択範囲（未選択時はエディタ全体）を大文字または小文字へ変換する。
pub fn transform_selection_case(tab: &mut SqlTab, to_upper: bool) {
    let (start_b, end_b) = match tab.selection_byte_range {
        Some(range) => {
            let Some(clamped) = clamp_char_range(&tab.text, range) else {
                return;
            };
            clamped
        }
        None => (0, tab.text.len()),
    };
    let slice = &tab.text[start_b..end_b];
    let converted = if to_upper {
        slice.to_uppercase()
    } else {
        slice.to_lowercase()
    };
    tab.text.replace_range(start_b..end_b, &converted);
    tab.dirty = true;
}

/// アクティブタブの選択範囲（未選択時は全体）を SQL 整形する。
pub fn format_active_sql(tab: &mut SqlTab) {
    match tab.selection_byte_range {
        Some(range) => {
            let Some((a, b)) = clamp_char_range(&tab.text, range) else {
                return;
            };
            let formatted = format_sql(&tab.text[a..b]);
            tab.text.replace_range(a..b, &formatted);
        }
        None => {
            tab.text = format_sql(&tab.text);
        }
    }
    tab.dirty = true;
}

/// 矩形選択範囲のテキストを改行区切りで抽出する。
pub fn extract_rect_text(text: &str, rect: RectSelection) -> String {
    let (l0, l1, c0, c1) = rect.bounds();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    for line_no in l0..=l1 {
        let Some(line) = lines.get(line_no.saturating_sub(1)) else {
            break;
        };
        let slice: String = line
            .chars()
            .skip(c0.saturating_sub(1))
            .take(c1.saturating_sub(c0) + 1)
            .collect();
        out.push(slice);
    }
    out.join("\n")
}

/// 矩形選択範囲のテキストを削除する。
pub fn delete_rect_text(tab: &mut SqlTab, rect: RectSelection) {
    let (l0, l1, c0, c1) = rect.bounds();
    let mut lines: Vec<String> = tab.text.split('\n').map(str::to_string).collect();
    for line_no in l0..=l1 {
        let Some(line) = lines.get_mut(line_no.saturating_sub(1)) else {
            break;
        };
        let chars: Vec<char> = line.chars().collect();
        let start_c = c0.saturating_sub(1).min(chars.len());
        let end_c = c1.min(chars.len());
        if start_c < end_c {
            let mut new_line = String::new();
            for ch in &chars[..start_c] {
                new_line.push(*ch);
            }
            for ch in &chars[end_c..] {
                new_line.push(*ch);
            }
            *line = new_line;
        }
    }
    tab.text = lines.join("\n");
    tab.dirty = true;
}

/// カーソル位置のコンテキストに応じてコード補完候補リストを更新する。
pub fn refresh_completion_items(
    tab: &SqlTab,
    completion: &mut CompletionState,
    objects: &[SchemaObject],
    selected_owner: &str,
    actions: &mut Vec<AppAction>,
) {
    let (ctx, aliases) = analyze_completion_context(&tab.text, tab.cursor_byte_offset);
    completion.items.clear();

    match ctx {
        CompletionContext::AliasColumns { qualifier, prefix } => {
            completion.replace_prefix_len = prefix.len();
            let pref_lower = prefix.to_ascii_lowercase();
            let resolved_table = aliases
                .get(&qualifier.to_ascii_lowercase())
                .cloned()
                .unwrap_or(qualifier);
            let cache_key = resolved_table.to_ascii_lowercase();

            if let Some(cols) = completion.column_cache.get(&cache_key) {
                for c in cols {
                    if pref_lower.is_empty() || c.name.to_ascii_lowercase().starts_with(&pref_lower)
                    {
                        let detail = if c.comments.is_empty() {
                            c.data_type.clone()
                        } else {
                            format!("{} ({})", c.data_type, c.comments)
                        };
                        completion.items.push(CompletionItem {
                            label: c.name.clone(),
                            detail,
                            insert_text: c.name.clone(),
                        });
                    }
                }
            } else if !selected_owner.is_empty() && completion.requested_tables.insert(cache_key) {
                actions.push(AppAction::LoadCompletionColumns {
                    owner: selected_owner.to_string(),
                    table_name: resolved_table,
                });
            }
        }
        CompletionContext::TableName { prefix } => {
            completion.replace_prefix_len = prefix.len();
            let pref_lower = prefix.to_ascii_lowercase();
            for obj in objects {
                if pref_lower.is_empty() || obj.name.to_ascii_lowercase().starts_with(&pref_lower) {
                    let detail = if obj.comments.is_empty() {
                        obj.object_type.as_str().to_string()
                    } else {
                        format!("{} - {}", obj.object_type.as_str(), obj.comments)
                    };
                    completion.items.push(CompletionItem {
                        label: obj.name.clone(),
                        detail,
                        insert_text: obj.name.clone(),
                    });
                }
            }
        }
        CompletionContext::General { prefix } => {
            completion.replace_prefix_len = prefix.len();
            let pref_lower = prefix.to_ascii_lowercase();
            for &kw in sql_keywords() {
                if pref_lower.is_empty() || kw.to_ascii_lowercase().starts_with(&pref_lower) {
                    completion.items.push(CompletionItem {
                        label: kw.to_string(),
                        detail: "keyword".to_string(),
                        insert_text: kw.to_string(),
                    });
                }
            }
            for func in sql_builtin_functions() {
                if pref_lower.is_empty() || func.name.to_ascii_lowercase().starts_with(&pref_lower)
                {
                    completion.items.push(CompletionItem {
                        label: func.name.to_string(),
                        detail: format!("{} — {}", func.signature, func.description),
                        insert_text: format!("{}()", func.name),
                    });
                }
            }
            for obj in objects {
                if pref_lower.is_empty() || obj.name.to_ascii_lowercase().starts_with(&pref_lower) {
                    let detail = if obj.comments.is_empty() {
                        obj.object_type.as_str().to_string()
                    } else {
                        format!("{} - {}", obj.object_type.as_str(), obj.comments)
                    };
                    completion.items.push(CompletionItem {
                        label: obj.name.clone(),
                        detail,
                        insert_text: obj.name.clone(),
                    });
                }
            }
        }
    }

    if completion.items.len() > 60 {
        completion.items.truncate(60);
    }
}

/// 選択中のコード補完候補をエディタのカーソル位置へ確定挿入する。
fn apply_selected_completion(tab: &mut SqlTab, completion: &mut CompletionState) {
    let Some(item) = completion.items.get(completion.selected_idx).cloned() else {
        completion.open = false;
        return;
    };
    let end = floor_char_boundary(&tab.text, tab.cursor_byte_offset);
    let start = floor_char_boundary(&tab.text, end.saturating_sub(completion.replace_prefix_len));
    if tab.text.is_char_boundary(start) && tab.text.is_char_boundary(end) {
        tab.text.replace_range(start..end, &item.insert_text);
        tab.cursor_byte_offset = start + item.insert_text.len();
        tab.dirty = true;
    }
    completion.open = false;
}

/// Rust 1.85 互換でバイトインデックスを直前の UTF-8 文字境界へ丸める。
#[inline]
fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// バイト範囲をテキスト長と UTF-8 文字境界へ安全にクランプする。
///
/// 開始位置が終了位置以上となる空・逆転範囲は無効とみなし `None` を返す。
pub(crate) fn clamp_char_range(text: &str, range: (usize, usize)) -> Option<(usize, usize)> {
    if range.0 > range.1 {
        return None;
    }
    let start = floor_char_boundary(text, range.0);
    let end = floor_char_boundary(text, range.1);
    if start >= end {
        None
    } else {
        Some((start, end))
    }
}

/// 選択範囲またはカーソル位置を含む行全体のバイト区間 `(line_start, line_end)` を返す。
fn selected_line_byte_bounds(
    text: &str,
    sel: Option<(usize, usize)>,
    cursor: usize,
) -> (usize, usize) {
    let (a, b) = sel
        .and_then(|r| clamp_char_range(text, r))
        .unwrap_or_else(|| {
            let c = floor_char_boundary(text, cursor);
            (c, c)
        });
    let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
    let end = text[b..].find('\n').map_or(text.len(), |rel| b + rel);
    (start, end)
}

/// バイトインデックスを UTF-8 文字インデックス（`CCursor` 用）へ変換する。
fn byte_to_char_idx(s: &str, byte_idx: usize) -> usize {
    let clamped = floor_char_boundary(s, byte_idx);
    s[..clamped].chars().count()
}

/// UTF-8 文字インデックスをバイトインデックスへ変換する。
fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(byte_i, _)| byte_i)
}

/// 1 始まりの `(行, 列)` からバイトオフセットを計算する（範囲外は末尾・行末へクランプ）。
pub fn line_col_to_byte_offset(s: &str, line: usize, col: usize) -> usize {
    let target_line = line.max(1);
    let target_col = col.max(1);
    let mut cur_line = 1usize;
    let mut line_start = 0usize;

    for (idx, ch) in s.char_indices() {
        if cur_line == target_line {
            break;
        }
        if ch == '\n' {
            cur_line += 1;
            line_start = idx + 1;
        }
    }
    if cur_line < target_line {
        return s.len();
    }

    let rest = &s[line_start..];
    let line_end = rest.find('\n').unwrap_or(rest.len());
    let line_slice = &rest[..line_end];
    let col_byte = line_slice
        .char_indices()
        .nth(target_col - 1)
        .map_or(line_slice.len(), |(i, _)| i);
    line_start + col_byte
}

/// バイトオフセットから 1 始まりの `(行, 列)` を計算する。
pub(crate) fn offset_to_line_col(s: &str, byte_offset: usize) -> (usize, usize) {
    let safe = floor_char_boundary(s, byte_offset);
    let prefix = &s[..safe];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
    let last_nl = prefix.rfind('\n').map_or(0, |idx| idx + 1);
    let col = prefix[last_nl..].chars().count() + 1;
    (line, col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_replaces_case_insensitive_and_regex() {
        let mut tab = SqlTab::new(1, "q.sql", "select A, a_id from dual;");
        let mut fr = FindReplaceState {
            open: true,
            show_replace: true,
            query: "a".to_string(),
            replace_with: "b".to_string(),
            case_sensitive: false,
            use_regex: false,
            ..Default::default()
        };

        let matches = find_all_matches(&tab.text, &fr);
        assert_eq!(matches.len(), 3); // "A", "a", "a"(dual)

        fr.case_sensitive = true;
        let cs_matches = find_all_matches(&tab.text, &fr);
        assert_eq!(cs_matches.len(), 2);

        replace_all_matches(&mut tab, &mut fr, &cs_matches);
        assert_eq!(tab.text, "select A, b_id from dubl;");
        assert!(tab.dirty);

        let re_fr = FindReplaceState {
            query: r"\b[A-Z]\b".to_string(),
            case_sensitive: true,
            use_regex: true,
            ..Default::default()
        };
        assert_eq!(find_all_matches(&tab.text, &re_fr).len(), 1);
    }

    #[test]
    fn replaces_single_match_and_computes_japanese_line_col() {
        let mut tab = SqlTab::new(
            1,
            "q.sql",
            "SELECT 'あいう' FROM t;\nSELECT 'あいう' FROM u;",
        );
        let mut fr = FindReplaceState {
            query: "あいう".to_string(),
            replace_with: "かきくけこ".to_string(),
            ..Default::default()
        };
        let matches = find_all_matches(&tab.text, &fr);
        replace_current_or_next(&mut tab, &mut fr, &matches);
        assert!(tab.text.starts_with("SELECT 'かきくけこ' FROM t;"));

        let second_line_start = tab.text.find("SELECT 'あいう'").unwrap();
        assert_eq!(offset_to_line_col(&tab.text, second_line_start), (2, 1));
        assert_eq!(line_col_to_byte_offset(&tab.text, 2, 1), second_line_start);
        assert_eq!(line_col_to_byte_offset(&tab.text, 1, 9), "SELECT '".len());
    }

    #[test]
    fn toggles_comments_indents_and_handles_rect_selection() {
        let mut tab = SqlTab::new(1, "q.sql", "SELECT 1\nFROM DUAL");
        tab.selection_byte_range = Some((0, tab.text.len()));
        toggle_line_comment(&mut tab);
        assert_eq!(tab.text, "-- SELECT 1\n-- FROM DUAL");
        tab.selection_byte_range = Some((0, tab.text.len()));
        toggle_line_comment(&mut tab);
        assert_eq!(tab.text, "SELECT 1\nFROM DUAL");

        tab.selection_byte_range = Some((0, tab.text.len()));
        indent_selection(&mut tab, false);
        assert_eq!(tab.text, "    SELECT 1\n    FROM DUAL");
        tab.selection_byte_range = Some((0, tab.text.len()));
        indent_selection(&mut tab, true);
        assert_eq!(tab.text, "SELECT 1\nFROM DUAL");

        let rect = RectSelection {
            anchor_line: 1,
            anchor_col: 1,
            focus_line: 2,
            focus_col: 4,
        };
        assert_eq!(extract_rect_text(&tab.text, rect), "SELE\nFROM");
        delete_rect_text(&mut tab, rect);
        assert_eq!(tab.text, "CT 1\n DUAL");

        assert_eq!(build_column_ruler(20), "....+....1....+....2");
        assert_eq!(find_matching_paren_pair("a(b(c))", 1), Some((1, 6)));
    }

    #[test]
    fn toggle_line_and_block_comments_handle_blank_lines_and_cursor_line() {
        // 空白行を含む複数行: 空白行は "-- " を付けずにトグルされる
        let mut tab = SqlTab::new(1, "q.sql", "SELECT 1\n\nFROM dual");
        tab.selection_byte_range = Some((0, tab.text.len()));
        toggle_line_comment(&mut tab);
        assert_eq!(tab.text, "-- SELECT 1\n\n-- FROM dual");

        // インデント付き行のコメント解除でもインデントを保持する
        tab.text = "    -- SELECT 1\n--FROM dual".to_string();
        tab.selection_byte_range = Some((0, tab.text.len()));
        toggle_line_comment(&mut tab);
        assert_eq!(tab.text, "    SELECT 1\nFROM dual");

        // 選択範囲なし時はカーソルがある行のみトグルする
        tab.selection_byte_range = None;
        tab.cursor_byte_offset = tab.text.find("FROM").unwrap();
        toggle_line_comment(&mut tab);
        assert_eq!(tab.text, "    SELECT 1\n-- FROM dual");

        // ブロックコメント: 選択範囲の付与と解除
        let mut btab = SqlTab::new(2, "b.sql", "SELECT col_a, col_b FROM t");
        let start = btab.text.find("col_a").unwrap();
        let end = start + "col_a, col_b".len();
        btab.selection_byte_range = Some((start, end));
        toggle_block_comment(&mut btab);
        assert_eq!(btab.text, "SELECT /* col_a, col_b */ FROM t");

        let c_start = btab.text.find("/*").unwrap();
        let c_end = btab.text.find("*/").unwrap() + 2;
        btab.selection_byte_range = Some((c_start, c_end));
        toggle_block_comment(&mut btab);
        assert_eq!(btab.text, "SELECT col_a, col_b FROM t");

        // 選択範囲なし時はカーソル行全体をブロックコメント化する
        btab.selection_byte_range = None;
        btab.cursor_byte_offset = 0;
        toggle_block_comment(&mut btab);
        assert_eq!(btab.text, "/* SELECT col_a, col_b FROM t */");
    }

    #[test]
    fn transform_case_and_selection_only_replace_respect_bounds() {
        // 選択範囲ありなら該当部分のみ大文字/小文字変換
        let mut tab = SqlTab::new(1, "q.sql", "select foo, bar from tbl");
        let s = tab.text.find("foo").unwrap();
        let e = s + "foo, bar".len();
        tab.selection_byte_range = Some((s, e));
        transform_selection_case(&mut tab, true);
        assert_eq!(tab.text, "select FOO, BAR from tbl");

        // 未選択時はテキスト全体を変換
        tab.selection_byte_range = None;
        transform_selection_case(&mut tab, false);
        assert_eq!(tab.text, "select foo, bar from tbl");

        // selection_only = true かつ選択なし時は何も置換しない
        let mut fr = FindReplaceState {
            query: "foo".to_string(),
            replace_with: "baz".to_string(),
            selection_only: true,
            ..Default::default()
        };
        tab.text = "foo 1 foo 2 foo 3".to_string();
        let matches = find_all_matches(&tab.text, &fr);
        replace_all_matches(&mut tab, &mut fr, &matches);
        assert_eq!(tab.text, "foo 1 foo 2 foo 3");
        assert_eq!(fr.status_msg, "一致なし");

        // 2 番目の "foo" を含む部分だけ選択して置換
        let sel_start = tab.text.find("1 foo").unwrap();
        let sel_end = tab.text.find(" 2").unwrap();
        tab.selection_byte_range = Some((sel_start, sel_end));
        replace_all_matches(&mut tab, &mut fr, &matches);
        assert_eq!(tab.text, "foo 1 baz 2 foo 3");
        assert_eq!(fr.status_msg, "1 件置換しました");
    }

    #[test]
    fn indent_rect_japanese_and_paren_edge_cases() {
        // タブや 4 スペース未満インデントのデデント
        let mut tab = SqlTab::new(1, "q.sql", "\tSELECT 1\n  FROM t");
        tab.selection_byte_range = Some((0, tab.text.len()));
        indent_selection(&mut tab, true);
        assert_eq!(tab.text, "SELECT 1\nFROM t");

        // 日本語マルチバイト文字を含む逆方向矩形選択（anchor > focus）
        let mut jtab = SqlTab::new(2, "j.sql", "あいうえお\nかきくけこ");
        let rect = RectSelection {
            anchor_line: 2,
            anchor_col: 4,
            focus_line: 1,
            focus_col: 2,
        };
        assert_eq!(extract_rect_text(&jtab.text, rect), "いうえ\nきくけ");
        delete_rect_text(&mut jtab, rect);
        assert_eq!(jtab.text, "あお\nかこ");

        // 閉じ括弧からの逆方向探索および対応括弧なしの None
        assert_eq!(find_matching_paren_pair("fn(a, (b))", 9), Some((2, 9)));
        assert_eq!(find_matching_paren_pair("fn(a, b", 2), None);
    }

    #[test]
    fn guards_against_out_of_bounds_and_mid_utf8_offsets() {
        // UTF-8 マルチバイト文字の途中バイトオフセット・範囲外オフセットでもパニックしない
        let jp = "あいう\nえお";
        // "あ" (0..3), "い" (3..6), "う" (6..9), '\n' (9..10), "え" (10..13), "お" (13..16)
        assert_eq!(offset_to_line_col(jp, 1), (1, 1));
        assert_eq!(offset_to_line_col(jp, 4), (1, 2));
        assert_eq!(offset_to_line_col(jp, 11), (2, 1));
        assert_eq!(offset_to_line_col(jp, 999), (2, 3));
        assert_eq!(offset_to_line_col(jp, usize::MAX), (2, 3));

        // find_matching_paren_pair の範囲外 cursor_byte でもパニックしない
        assert_eq!(find_matching_paren_pair("SELECT 1", 999), None);
        assert_eq!(find_matching_paren_pair("SELECT 1", usize::MAX), None);
        assert_eq!(find_matching_paren_pair("", 10), None);
        assert_eq!(find_matching_paren_pair("a(b)", 100), Some((1, 3)));

        // 不正・範囲外・逆転・文字境界途中の selection_byte_range でも編集操作がパニックしない
        for invalid in [(100, 200), (5, 2), (1, 2)] {
            let mut tab = SqlTab::new(1, "u.sql", "あいう");
            tab.selection_byte_range = Some(invalid);
            toggle_block_comment(&mut tab);
            assert_eq!(tab.text, "あいう");
            toggle_line_comment(&mut tab);
            assert_eq!(tab.text, "あいう");
            indent_selection(&mut tab, false);
            assert_eq!(tab.text, "あいう");
            transform_selection_case(&mut tab, true);
            assert_eq!(tab.text, "あいう");
            format_active_sql(&mut tab);
            assert_eq!(tab.text, "あいう");
        }

        // 文字境界途中〜範囲外に跨る選択範囲は安全に境界クランプされる
        let mut tab = SqlTab::new(2, "u2.sql", "あselect ");
        // "あ" は 0..3 バイトなので開始 1 は 0 へ丸められ、終了 100 は末尾へクランプされる
        tab.selection_byte_range = Some((1, 100));
        transform_selection_case(&mut tab, true);
        assert_eq!(tab.text, "あSELECT ");
    }
}
