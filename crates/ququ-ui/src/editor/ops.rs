//! SQL エディタのテキスト編集操作・矩形選択・コード補完・UTF-8 境界座標変換ユーティリティ。

use crate::state::{AppAction, CompletionItem, CompletionState, RectSelection, SqlTab};
use ququ_core::SchemaObject;
use ququ_sql::{
    CompletionContext, analyze_completion_context, format_sql, sql_builtin_functions, sql_keywords,
};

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
pub(super) fn apply_selected_completion(tab: &mut SqlTab, completion: &mut CompletionState) {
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
pub(super) fn floor_char_boundary(s: &str, idx: usize) -> usize {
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
pub(super) fn selected_line_byte_bounds(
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
pub(super) fn byte_to_char_idx(s: &str, byte_idx: usize) -> usize {
    let clamped = floor_char_boundary(s, byte_idx);
    s[..clamped].chars().count()
}

/// UTF-8 文字インデックスをバイトインデックスへ変換する。
pub(super) fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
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
