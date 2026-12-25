//! SQL エディタのカラムルーラー生成・括弧対応探索・シンタックスハイライト生成。

use super::ops::floor_char_boundary;
use crate::state::RectSelection;
use crate::theme::AppTheme;
use egui::text::LayoutJob;
use egui::{Color32, FontId, TextFormat};
use ququ_sql::{TokenKind, tokenize};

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
pub(super) fn find_matching_paren_pair(text: &str, cursor_byte: usize) -> Option<(usize, usize)> {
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
pub(super) fn build_highlight_job(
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
