//! `editor` モジュールの単体テスト。

use super::*;
use crate::editor::highlight::find_matching_paren_pair;
use crate::editor::search::{find_all_matches, replace_all_matches, replace_current_or_next};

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
