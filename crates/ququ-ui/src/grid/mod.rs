//! 仮想スクロール対応の結果グリッドおよびテーブル直接編集 UI モジュール。
//!
//! SQL 実行結果（読み取り専用 `ResultSet`）の表示に加えて、
//! テーブル単位でのセル直接編集・行挿入/複製/削除マーク・Undo/Redo・
//! Excel 互換 TSV コピー＆ペースト・CSV/TSV/INSERT エクスポートを提供する。

mod editor;
mod export;
mod lob_modal;
mod readonly;
mod transform;

pub use lob_modal::format_hex_dump;
pub(crate) use readonly::icon_button_search;

use crate::state::{AppAction, GridViewState, UiState};
use crate::theme::AppTheme;
use egui::{Color32, Key, RichText, Ui};
use ququ_core::ColumnMeta;

/// グリッド表示座標上の矩形範囲 `(r0..=r1, c0..=c1)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CellRect {
    /// 開始行インデックス（包含）
    pub r0: usize,
    /// 終了行インデックス（包含）
    pub r1: usize,
    /// 開始列インデックス（包含）
    pub c0: usize,
    /// 終了列インデックス（包含）
    pub c1: usize,
}

impl CellRect {
    /// `(r0, r1, c0, c1)` タプルから [`CellRect`] を生成する。
    pub(super) fn from_tuple((r0, r1, c0, c1): (usize, usize, usize, usize)) -> Self {
        Self { r0, r1, c0, c1 }
    }
}

/// グリッド上のポインタ操作から生成される複数セル範囲選択イベント。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SelectionEvent {
    /// 左ボタン押下で単一セル選択／ドラッグ開始（Shift 押下時はアンカー維持）。
    StartCell(usize, usize),
    /// ドラッグ中に別セル上へポインタが入った際の終点追従。
    DragHover(usize, usize),
    /// 右クリック時（既存の選択範囲外なら単一セルへ切り替え、範囲内なら維持）。
    RightClick(usize, usize),
    /// 行番号 `#` ヘッダクリックによる行全体選択。
    SelectRow(usize),
    /// 列ヘッダクリックによる列全体選択。
    SelectCol(usize),
    /// 左上 `#` クリックによる全セル選択。
    SelectAll,
}

/// 選択始点・終点から昇順の矩形 `(min_row, max_row, min_col, max_col)` を計算する。
pub(super) fn rect_from_points(
    anchor: Option<(usize, usize)>,
    focus: Option<(usize, usize)>,
) -> Option<(usize, usize, usize, usize)> {
    let f = focus?;
    let a = anchor.unwrap_or(f);
    Some((a.0.min(f.0), a.0.max(f.0), a.1.min(f.1), a.1.max(f.1)))
}

/// 範囲選択イベントを選択状態へ反映する（読み取り専用・編集グリッド共通）。
pub(super) fn apply_selection_event(
    anchor: &mut Option<(usize, usize)>,
    focus: &mut Option<(usize, usize)>,
    is_selecting: &mut bool,
    row_count: usize,
    col_count: usize,
    shift_held: bool,
    event: SelectionEvent,
) {
    match event {
        SelectionEvent::StartCell(r, c) => {
            if shift_held && anchor.is_some() {
                *focus = Some((r, c));
            } else {
                *anchor = Some((r, c));
                *focus = Some((r, c));
            }
            *is_selecting = true;
        }
        SelectionEvent::DragHover(r, c) => {
            *focus = Some((r, c));
        }
        SelectionEvent::RightClick(r, c) => {
            let inside = rect_from_points(*anchor, *focus)
                .is_some_and(|(r0, r1, c0, c1)| r >= r0 && r <= r1 && c >= c0 && c <= c1);
            if !inside {
                *anchor = Some((r, c));
                *focus = Some((r, c));
            }
        }
        SelectionEvent::SelectRow(r) => {
            if col_count == 0 {
                return;
            }
            if shift_held && let Some(prev) = *anchor {
                *anchor = Some((prev.0, 0));
                *focus = Some((r, col_count - 1));
            } else {
                *anchor = Some((r, 0));
                *focus = Some((r, col_count - 1));
            }
        }
        SelectionEvent::SelectCol(c) => {
            if row_count == 0 {
                return;
            }
            if shift_held && let Some(prev) = *anchor {
                *anchor = Some((0, prev.1));
                *focus = Some((row_count - 1, c));
            } else {
                *anchor = Some((0, c));
                *focus = Some((row_count - 1, c));
            }
        }
        SelectionEvent::SelectAll => {
            if row_count > 0 && col_count > 0 {
                *anchor = Some((0, 0));
                *focus = Some((row_count - 1, col_count - 1));
            }
        }
    }
}

/// 下部ペインのグリッドタブを描画する（テーブル編集中は編集グリッドを優先表示）。
pub fn render_result_grid(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    if state.grid_editor.is_some() {
        editor::render_grid_editor(ui, state, theme, actions);
    } else {
        readonly::render_readonly_result_grid(ui, state, theme, actions);
    }
}

/// 矢印キー・`Ctrl+矢印`・`Shift+矢印`・`Tab`・`Enter`・`Home`/`End` によるセル移動を処理する。
pub(super) fn handle_grid_keyboard_nav(
    ui: &Ui,
    anchor: &mut Option<(usize, usize)>,
    focus: &mut Option<(usize, usize)>,
    row_count: usize,
    col_count: usize,
) {
    if row_count == 0 || col_count == 0 {
        return;
    }
    let Some((cur_r, cur_c)) = *focus else {
        return;
    };

    let (up, down, left, right, tab, enter, home, end, shift, ctrl) = ui.input(|i| {
        (
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::ArrowDown),
            i.key_pressed(Key::ArrowLeft),
            i.key_pressed(Key::ArrowRight),
            i.key_pressed(Key::Tab),
            i.key_pressed(Key::Enter),
            i.key_pressed(Key::Home),
            i.key_pressed(Key::End),
            i.modifiers.shift,
            i.modifiers.command,
        )
    });

    let max_r = row_count - 1;
    let max_c = col_count - 1;
    let next = if up {
        Some((if ctrl { 0 } else { cur_r.saturating_sub(1) }, cur_c))
    } else if down {
        Some((if ctrl { max_r } else { (cur_r + 1).min(max_r) }, cur_c))
    } else if left {
        Some((cur_r, if ctrl { 0 } else { cur_c.saturating_sub(1) }))
    } else if right {
        Some((cur_r, if ctrl { max_c } else { (cur_c + 1).min(max_c) }))
    } else if tab {
        if shift {
            if cur_c > 0 {
                Some((cur_r, cur_c - 1))
            } else if cur_r > 0 {
                Some((cur_r - 1, max_c))
            } else {
                Some((0, 0))
            }
        } else if cur_c < max_c {
            Some((cur_r, cur_c + 1))
        } else if cur_r < max_r {
            Some((cur_r + 1, 0))
        } else {
            Some((max_r, max_c))
        }
    } else if enter {
        if shift {
            Some((cur_r.saturating_sub(1), cur_c))
        } else {
            Some(((cur_r + 1).min(max_r), cur_c))
        }
    } else if home {
        Some((if ctrl { 0 } else { cur_r }, 0))
    } else if end {
        Some((if ctrl { max_r } else { cur_r }, max_c))
    } else {
        None
    };

    if let Some((nr, nc)) = next {
        *focus = Some((nr, nc));
        if !shift || tab || enter {
            *anchor = Some((nr, nc));
        }
    }
}

/// グリッド上部バーの「表示」カスタマイズメニューを描画する。
pub(super) fn render_grid_view_menu<F>(
    ui: &mut Ui,
    columns: &[ColumnMeta],
    view: &mut GridViewState,
    autofit_all: F,
) where
    F: FnOnce() -> Vec<(usize, f32)>,
{
    ui.menu_button("表示", |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if ui.button("全列幅を自動調整").clicked() {
            for (idx, w) in autofit_all() {
                view.col_widths.insert(idx, w);
            }
            view.layout_version = view.layout_version.wrapping_add(1);
            ui.close();
        }
        if ui.button("列幅をリセット").clicked() {
            view.col_widths.clear();
            view.layout_version = view.layout_version.wrapping_add(1);
            ui.close();
        }
        ui.separator();
        ui.checkbox(&mut view.show_invisible_chars, "不可視文字を表示 (· □ → ↵)");
        ui.separator();
        ui.menu_button(
            format!("列固定 (現在: 左{}列)", view.frozen_cols),
            |ui| {
                let max_freeze = columns.len().min(6);
                for n in 0..=max_freeze {
                    let label = if n == 0 {
                        "固定なし".to_string()
                    } else {
                        format!("左 {n} 列を固定")
                    };
                    if ui.selectable_label(view.frozen_cols == n, label).clicked() {
                        view.frozen_cols = n;
                        ui.close();
                    }
                }
            },
        );
        ui.menu_button("列の表示 / 非表示", |ui| {
            if !view.hidden_cols.is_empty() && ui.button("すべての列を表示").clicked() {
                view.hidden_cols.clear();
                view.layout_version = view.layout_version.wrapping_add(1);
            }
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    for (idx, col) in columns.iter().enumerate() {
                        let mut visible = !view.hidden_cols.contains(&idx);
                        if ui.checkbox(&mut visible, col.name.as_str()).changed() {
                            if visible {
                                view.hidden_cols.remove(&idx);
                            } else {
                                view.hidden_cols.insert(idx);
                            }
                            view.layout_version = view.layout_version.wrapping_add(1);
                        }
                    }
                });
        });
    });
}

/// グリッド内検索バーを描画し、前後ジャンプ操作を選択セルへ反映する。
pub(super) fn render_grid_search_bar(
    ui: &mut Ui,
    view: &mut GridViewState,
    matches: &[(usize, usize)],
    anchor: &mut Option<(usize, usize)>,
    focus: &mut Option<(usize, usize)>,
) {
    let mut jump_dir: Option<bool> = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new("グリッド検索:").small());
        let resp = ui.add(
            egui::TextEdit::singleline(&mut view.search_query)
                .desired_width(180.0)
                .hint_text("セル内を検索..."),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            jump_dir = Some(true);
        }
        if ui.small_button("▲ 前へ (Shift+F3)").clicked() {
            jump_dir = Some(false);
        }
        if ui.small_button("▼ 次へ (F3)").clicked() {
            jump_dir = Some(true);
        }
        ui.checkbox(&mut view.search_case_sensitive, "大小区別");
        if !view.search_query.is_empty() {
            let msg = if matches.is_empty() {
                "0 件".to_string()
            } else {
                let cur = (view.search_current_idx % matches.len()) + 1;
                format!("{cur} / {} 件", matches.len())
            };
            ui.label(RichText::new(msg).small().color(Color32::GRAY));
        }
    });
    if let Some(forward) = jump_dir
        && let Some((r, c)) =
            readonly::advance_search_match(matches, &mut view.search_current_idx, forward)
    {
        *anchor = Some((r, c));
        *focus = Some((r, c));
    }
}

/// 文字列の表示幅（ASCII / 全角文字を考慮した概算ピクセル単位）を返す。
pub(super) fn calc_display_units(s: &str) -> f32 {
    s.chars()
        .map(|ch| if ch.is_ascii() { 7.5 } else { 13.5 })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::export::{CopyFormat, copy_readonly_range, result_set_to_tsv};
    use super::readonly::{
        advance_search_match, compute_readonly_view_rows, find_readonly_search_matches,
    };
    use super::transform::{CellTransform, apply_string_transform, visualize_invisibles};
    use super::*;
    use ququ_core::{CellValue, ColumnMeta, ResultSet};

    #[test]
    fn exports_tsv_with_excel_escaping_and_null_handling() {
        let mut rs = ResultSet::with_columns(vec![
            ColumnMeta {
                name: "ID".into(),
                data_type: "INT".into(),
                nullable: false,
            },
            ColumnMeta {
                name: "NOTE".into(),
                data_type: "TEXT".into(),
                nullable: true,
            },
        ]);
        rs.push_row(vec![CellValue::Int(1), CellValue::Text("a\"b\nc".into())]);
        rs.push_row(vec![CellValue::Int(2), CellValue::Null]);

        let tsv = result_set_to_tsv(&rs, true);
        assert_eq!(tsv, "ID\tNOTE\n1\t\"a\"\"b\nc\"\n2\t\n");
    }

    #[test]
    fn selection_events_support_drag_headers_and_right_click_preservation() {
        let mut anchor = None;
        let mut focus = None;
        let mut selecting = false;

        // ドラッグ開始と範囲拡張
        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::StartCell(1, 1),
        );
        assert!(selecting);
        assert_eq!(rect_from_points(anchor, focus), Some((1, 1, 1, 1)));

        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::DragHover(3, 2),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((1, 3, 1, 2)));

        // 選択範囲内の右クリックでは選択範囲が維持される
        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::RightClick(2, 2),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((1, 3, 1, 2)));

        // 選択範囲外の右クリックはそのセルへ切り替わる
        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::RightClick(0, 0),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((0, 0, 0, 0)));

        // 行ヘッダ・列ヘッダ・全選択
        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::SelectRow(2),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((2, 2, 0, 3)));

        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::SelectCol(1),
        );
        assert_eq!(rect_from_points(anchor, focus), Some((0, 4, 1, 1)));

        apply_selection_event(
            &mut anchor,
            &mut focus,
            &mut selecting,
            5,
            4,
            false,
            SelectionEvent::SelectAll,
        );
        assert_eq!(rect_from_points(anchor, focus), Some((0, 4, 0, 3)));
    }

    #[test]
    fn copies_readonly_range_as_tsv_and_csv_with_optional_header() {
        let mut rs = ResultSet::with_columns(vec![
            ColumnMeta {
                name: "ID".into(),
                data_type: "INT".into(),
                nullable: false,
            },
            ColumnMeta {
                name: "NAME".into(),
                data_type: "TEXT".into(),
                nullable: true,
            },
        ]);
        rs.push_row(vec![CellValue::Int(1), CellValue::Text("A, B".into())]);
        rs.push_row(vec![CellValue::Int(2), CellValue::Null]);

        let rect = CellRect::from_tuple((0, 1, 0, 1));
        assert_eq!(
            copy_readonly_range(
                &rs,
                rect,
                CopyFormat {
                    is_csv: false,
                    with_header: false,
                },
            ),
            "1\tA, B\n2\t\n"
        );
        assert_eq!(
            copy_readonly_range(
                &rs,
                rect,
                CopyFormat {
                    is_csv: false,
                    with_header: true,
                },
            ),
            "ID\tNAME\n1\tA, B\n2\t\n"
        );
        assert_eq!(
            copy_readonly_range(
                &rs,
                rect,
                CopyFormat {
                    is_csv: true,
                    with_header: false,
                },
            ),
            "1,\"A, B\"\n2,\n"
        );
        assert_eq!(
            copy_readonly_range(
                &rs,
                rect,
                CopyFormat {
                    is_csv: true,
                    with_header: true,
                },
            ),
            "ID,NAME\n1,\"A, B\"\n2,\n"
        );
    }

    #[test]
    fn transforms_strings_and_visualizes_invisibles() {
        assert_eq!(visualize_invisibles("a b\u{3000}\tc\n"), "a·b□→ c↵");
        assert_eq!(apply_string_transform("abc", CellTransform::ToUpper), "ABC");
        assert_eq!(apply_string_transform("ABC", CellTransform::ToLower), "abc");
        assert_eq!(
            apply_string_transform("ＡＢＣ　１２３", CellTransform::ToHalfWidth),
            "ABC 123"
        );
        assert_eq!(
            apply_string_transform("ABC 123", CellTransform::ToFullWidth),
            "ＡＢＣ\u{3000}１２３"
        );
        assert_eq!(apply_string_transform("  hi  ", CellTransform::Trim), "hi");
    }

    #[test]
    fn filters_sorts_and_searches_readonly_view() {
        let mut rs = ResultSet::with_columns(vec![
            ColumnMeta {
                name: "ID".into(),
                data_type: "INT".into(),
                nullable: false,
            },
            ColumnMeta {
                name: "NAME".into(),
                data_type: "TEXT".into(),
                nullable: true,
            },
        ]);
        rs.push_row(vec![CellValue::Int(20), CellValue::Text("Beta".into())]);
        rs.push_row(vec![CellValue::Int(5), CellValue::Text("Alpha".into())]);
        rs.push_row(vec![CellValue::Null, CellValue::Text("Gamma".into())]);

        let visible = vec![0, 1];
        let sorted =
            compute_readonly_view_rows(&rs, &visible, "", Some(0), true, "YYYY-MM-DD HH:MM:SS");
        assert_eq!(sorted, vec![1, 0, 2]); // 5, 20, NULL(末尾)

        let filtered =
            compute_readonly_view_rows(&rs, &visible, "al", None, true, "YYYY-MM-DD HH:MM:SS");
        assert_eq!(filtered, vec![1]);

        let matches =
            find_readonly_search_matches(&rs, &sorted, &visible, "a", false, "YYYY-MM-DD HH:MM:SS");
        assert_eq!(matches, vec![(0, 1), (1, 1), (2, 1)]);
        let mut cur = 0;
        assert_eq!(advance_search_match(&matches, &mut cur, true), Some((1, 1)));
        assert_eq!(
            advance_search_match(&matches, &mut cur, false),
            Some((0, 1))
        );

        let dump = format_hex_dump(b"Hello\x00World", 64);
        assert!(dump.contains("00000000: 48 65 6C 6C 6F 00 57 6F 72 6C 64"));
        assert!(dump.contains("|Hello.World|"));
    }
}
