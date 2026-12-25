//! SQL エディタの検索・置換バー UI および正規表現／リテラル検索ロジック。

use super::ops::clamp_char_range;
use crate::state::{FindReplaceState, SqlTab};
use egui::{Align, Color32, RichText, Ui};
use regex::{Regex, RegexBuilder};

/// 検索・置換パネルを描画する。
pub(super) fn render_find_replace_bar(ui: &mut Ui, tab: &mut SqlTab, state: &mut FindReplaceState) {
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

/// 検索条件に応じた正規表現オブジェクトをコンパイルする。
pub(super) fn compile_search_regex(state: &FindReplaceState) -> Option<Regex> {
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
pub(super) fn find_all_matches(text: &str, state: &FindReplaceState) -> Vec<(usize, usize)> {
    let Some(re) = compile_search_regex(state) else {
        return Vec::new();
    };
    re.find_iter(text).map(|m| (m.start(), m.end())).collect()
}

/// 次または前のマッチ箇所へカーソル・選択範囲をジャンプする。
pub(super) fn jump_to_match(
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
pub(super) fn replace_current_or_next(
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
pub(super) fn replace_all_matches(
    tab: &mut SqlTab,
    state: &mut FindReplaceState,
    matches: &[(usize, usize)],
) {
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
