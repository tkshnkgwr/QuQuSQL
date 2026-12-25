//! 左下ペイン（実行ログ・実行計画・実行履歴・SQL ライブラリ・DB 内 Grep）およびエラー位置抽出を担うサブモジュール。

use super::tabs::decode_sql_bytes;
use crate::editor::offset_to_line_col;
use crate::state::{AppAction, SqlTab, UiState};
use crate::theme::AppTheme;
use egui::{Align, Key, RichText, Sense, Ui};
use ququ_core::SqlLibNode;
use regex::Regex;
use std::fs;
use std::sync::LazyLock;

static RE_ERR_LINE_COL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bline\s+(\d+)(?:\s*,\s*(?:column|col)\s+(\d+))?")
        .expect("valid line/column error regex")
});
static RE_ERR_JA_LINE_COL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d+)\s*行(?:目)?(?:\s*[,、]?\s*(\d+)\s*列)?")
        .expect("valid Japanese line/column error regex")
});
static RE_ERR_PG_POSITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bposition\s*:\s*(\d+)").expect("valid PostgreSQL position regex")
});
static RE_ERR_NEAR_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)near\s+(?:"([^"]+)"|'([^']+)')"#).expect("valid near token regex")
});

/// 左下ペインの実行ログタブを描画する（エラー行クリックでエディタジャンプ、右クリックでコピー・クリア）。
pub(super) fn render_log_pane(ui: &mut Ui, state: &mut UiState, theme: &AppTheme) {
    let mut copy_logs = false;
    let mut clear_logs = false;
    let mut jump_target: Option<(usize, usize)> = None;
    let editor_text = state
        .active_tab_ref()
        .map(|t| t.text.clone())
        .unwrap_or_default();
    let log_rect = ui.available_rect_before_wrap();

    egui::ScrollArea::both()
        .id_salt("query_log_scroll")
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.logs.is_empty() {
                ui.label(
                    RichText::new("実行ログはまだありません。（右クリックでメニュー表示）")
                        .small()
                        .color(theme.null_fg),
                );
            } else {
                for entry in &state.logs {
                    ui.label(
                        RichText::new(format!("-- {}", entry.timestamp))
                            .monospace()
                            .color(theme.log_timestamp),
                    );
                    ui.label(RichText::new(&entry.sql).monospace());
                    let summary_color = if entry.is_error {
                        theme.log_error
                    } else {
                        theme.identifier
                    };
                    if entry.is_error
                        && let Some((line, col)) =
                            extract_error_location(&entry.summary, &editor_text)
                    {
                        let resp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{}  [→ {}行 {}列へジャンプ]",
                                        entry.summary, line, col
                                    ))
                                    .monospace()
                                    .underline()
                                    .color(summary_color),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "クリックでエディタの {line} 行 {col} 列へ移動します"
                            ));
                        if resp.clicked() {
                            jump_target = Some((line, col));
                        }
                    } else {
                        ui.label(
                            RichText::new(&entry.summary)
                                .monospace()
                                .color(summary_color),
                        );
                    }
                    ui.label(
                        RichText::new(
                            "------------------------------------------------------------",
                        )
                        .monospace()
                        .color(theme.null_fg),
                    );
                }
            }
        });

    if let Some((line, col)) = jump_target {
        state.pending_editor_jump = Some((line, col));
        state.status_notice = Some(format!("エラー箇所 ({line} 行, {col} 列) へ移動しました。"));
    }

    // ペイン全体（右側の余白を含む）のどこを右クリックしてもメニューを開く
    let resp = ui.interact(
        log_rect,
        ui.scope_id().with("log_pane_context_area"),
        Sense::click(),
    );
    resp.context_menu(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if ui
            .add_enabled(!state.logs.is_empty(), egui::Button::new("ログのコピー"))
            .clicked()
        {
            copy_logs = true;
            ui.close();
        }
        if ui
            .add_enabled(!state.logs.is_empty(), egui::Button::new("ログのクリア"))
            .clicked()
        {
            clear_logs = true;
            ui.close();
        }
    });

    if copy_logs {
        let text = format_logs_text(&state.logs);
        ui.ctx().copy_text(text);
        state.status_notice = Some("実行ログをクリップボードへコピーしました。".to_string());
    }
    if clear_logs {
        state.logs.clear();
        state.status_notice = Some("実行ログをクリアしました。".to_string());
    }
}

/// 左下ペイン：実行計画（Explain Plan）タブを描画する。
pub(super) fn render_explain_pane(ui: &mut Ui, state: &mut UiState, theme: &AppTheme) {
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                !state.explain_plan_text.is_empty(),
                egui::Button::new("コピー"),
            )
            .clicked()
        {
            ui.ctx().copy_text(state.explain_plan_text.clone());
            state.status_notice = Some("実行計画をクリップボードへコピーしました。".to_string());
        }
        if ui
            .add_enabled(
                !state.explain_plan_text.is_empty(),
                egui::Button::new("クリア"),
            )
            .clicked()
        {
            state.explain_plan_text.clear();
        }
        ui.label(
            RichText::new("F9 またはツールバー「実行計画」でカーソル位置の SQL を解析します")
                .small()
                .color(theme.null_fg),
        );
    });
    ui.separator();

    egui::ScrollArea::both()
        .id_salt("explain_plan_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.explain_plan_text.is_empty() {
                ui.label(
                    RichText::new("実行計画はまだ取得されていません。")
                        .small()
                        .color(theme.null_fg),
                );
            } else {
                let mut text_view = state.explain_plan_text.as_str();
                ui.add(
                    egui::TextEdit::multiline(&mut text_view)
                        .code_editor()
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY),
                );
            }
        });
}

/// 左下ペイン：SQL 実行履歴タブ（検索・挿入・新規タブで開く・クリア）を描画する。
pub(super) fn render_history_pane(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("検索:").small());
        ui.add(
            egui::TextEdit::singleline(&mut state.history_filter)
                .desired_width(240.0)
                .hint_text("SQL や接続先で絞り込み..."),
        );
        if !state.history_filter.is_empty() && ui.small_button("×").clicked() {
            state.history_filter.clear();
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled(
                    !state.query_history.is_empty(),
                    egui::Button::new("履歴クリア"),
                )
                .clicked()
            {
                actions.push(AppAction::ClearQueryHistory);
            }
        });
    });
    ui.separator();

    let needle = state.history_filter.trim().to_ascii_lowercase();
    let mut insert_sql: Option<String> = None;
    let mut open_new_tab_sql: Option<String> = None;
    let mut copy_sql: Option<String> = None;

    egui::ScrollArea::vertical()
        .id_salt("query_history_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let filtered: Vec<_> = state
                .query_history
                .iter()
                .filter(|h| {
                    needle.is_empty()
                        || h.sql.to_ascii_lowercase().contains(&needle)
                        || h.target.to_ascii_lowercase().contains(&needle)
                        || h.summary.to_ascii_lowercase().contains(&needle)
                })
                .collect();

            if filtered.is_empty() {
                ui.label(
                    RichText::new("一致する実行履歴はありません。")
                        .small()
                        .color(theme.null_fg),
                );
                return;
            }

            for entry in filtered {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(4, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{} [{}]", entry.executed_at, entry.target))
                                    .small()
                                    .color(theme.log_timestamp),
                            );
                            let sum_color = if entry.is_error {
                                theme.log_error
                            } else {
                                theme.null_fg
                            };
                            ui.label(RichText::new(&entry.summary).small().color(sum_color));
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("コピー").clicked() {
                                    copy_sql = Some(entry.sql.clone());
                                }
                                if ui.small_button("新規タブ").clicked() {
                                    open_new_tab_sql = Some(entry.sql.clone());
                                }
                                if ui.small_button("挿入").clicked() {
                                    insert_sql = Some(entry.sql.clone());
                                }
                            });
                        });
                        let preview = entry.sql.lines().take(3).collect::<Vec<_>>().join(" ");
                        if needle.is_empty() {
                            ui.label(RichText::new(preview).monospace().small());
                        } else {
                            let job = build_history_highlight_job(
                                &preview,
                                &needle,
                                ui.style()
                                    .text_styles
                                    .get(&egui::TextStyle::Small)
                                    .cloned()
                                    .unwrap_or_else(|| egui::FontId::monospace(12.0)),
                                ui.visuals().text_color(),
                                if theme.dark_mode {
                                    egui::Color32::from_rgba_unmultiplied(240, 180, 40, 120)
                                } else {
                                    egui::Color32::from_rgba_unmultiplied(255, 220, 80, 175)
                                },
                            );
                            ui.label(job);
                        }
                    });
                ui.separator();
            }
        });

    if let Some(sql) = insert_sql {
        state.insert_into_active_editor(&format!("{sql}\n"));
        state.status_notice = Some("履歴から SQL をエディタへ挿入しました。".to_string());
    }
    if let Some(sql) = open_new_tab_sql {
        state.add_tab_with_content("History.sql", sql, true);
        state.status_notice = Some("履歴から新規 SQL タブを開きました。".to_string());
    }
    if let Some(sql) = copy_sql {
        ui.ctx().copy_text(sql);
        state.status_notice = Some("履歴の SQL をコピーしました。".to_string());
    }
}

/// 実行履歴のプレビュー文字列内で検索語（大文字・小文字無視）に一致する箇所をハイライトした `LayoutJob` を生成する。
fn build_history_highlight_job(
    text: &str,
    needle_lower: &str,
    font_id: egui::FontId,
    fg: egui::Color32,
    hl_bg: egui::Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    if needle_lower.is_empty() {
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id,
                color: fg,
                ..Default::default()
            },
        );
        return job;
    }
    let mut rest = text;
    while !rest.is_empty() {
        let lower = rest.to_ascii_lowercase();
        if let Some(pos) = lower.find(needle_lower) {
            if pos > 0 {
                job.append(
                    &rest[..pos],
                    0.0,
                    egui::TextFormat {
                        font_id: font_id.clone(),
                        color: fg,
                        ..Default::default()
                    },
                );
            }
            let end = (pos + needle_lower.len()).min(rest.len());
            job.append(
                &rest[pos..end],
                0.0,
                egui::TextFormat {
                    font_id: font_id.clone(),
                    color: fg,
                    background: hl_bg,
                    ..Default::default()
                },
            );
            rest = &rest[end..];
        } else {
            job.append(
                rest,
                0.0,
                egui::TextFormat {
                    font_id,
                    color: fg,
                    ..Default::default()
                },
            );
            break;
        }
    }
    job
}

/// 左下ペイン：SQL ライブラリタブ（`%APPDATA%\QuQuSQL\sql_lib\` ツリー表示）を描画する。
pub(super) fn render_sql_lib_pane(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("検索:").small());
        ui.add(
            egui::TextEdit::singleline(&mut state.sql_lib_filter)
                .desired_width(200.0)
                .hint_text("ファイル名で絞り込み..."),
        );
        if ui.small_button("再読込").clicked() {
            actions.push(AppAction::RefreshSqlLib);
        }
        if ui.small_button("フォルダを開く").clicked() {
            actions.push(AppAction::OpenSqlLibDir);
        }
    });
    ui.separator();

    let filter = state.sql_lib_filter.trim().to_ascii_lowercase();
    let nodes = state.sql_lib_nodes.clone();
    let mut insert_path: Option<std::path::PathBuf> = None;
    let mut open_tab_path: Option<std::path::PathBuf> = None;

    egui::ScrollArea::vertical()
        .id_salt("sql_lib_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if nodes.is_empty() {
                ui.label(
                    RichText::new(
                        "SQL ライブラリ（%APPDATA%\\QuQuSQL\\sql_lib\\）に .sql ファイルがありません。「フォルダを開く」からファイルを配置して「再読込」を押してください。",
                    )
                    .small()
                    .color(theme.null_fg),
                );
                return;
            }
            render_sql_lib_nodes(ui, &nodes, &filter, &mut insert_path, &mut open_tab_path);
        });

    if let Some(path) = insert_path
        && let Ok(bytes) = fs::read(&path)
    {
        let (text, _, _) = decode_sql_bytes(&bytes, &state.config.default_line_ending);
        state.insert_into_active_editor(&text);
        state.status_notice = Some(format!(
            "SQL ライブラリ「{}」を挿入しました。",
            path.file_name().and_then(|s| s.to_str()).unwrap_or("")
        ));
    }
    if let Some(path) = open_tab_path
        && let Ok(bytes) = fs::read(&path)
    {
        let (text, enc, eol) = decode_sql_bytes(&bytes, &state.config.default_line_ending);
        let id = state.next_tab_id;
        state.next_tab_id += 1;
        let title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Lib.sql")
            .to_string();
        let mut tab = SqlTab::new_with_format(id, title, text, &enc, &eol);
        tab.file_path = Some(path);
        state.tabs.push(tab);
        state.active_tab = state.tabs.len() - 1;
    }
}

/// SQL ライブラリツリーを再帰描画する補助関数。
fn render_sql_lib_nodes(
    ui: &mut Ui,
    nodes: &[SqlLibNode],
    filter: &str,
    insert_path: &mut Option<std::path::PathBuf>,
    open_tab_path: &mut Option<std::path::PathBuf>,
) {
    for node in nodes {
        match node {
            SqlLibNode::Dir { name, children, .. } => {
                egui::CollapsingHeader::new(format!("📁 {name}"))
                    .default_open(true)
                    .show(ui, |ui| {
                        render_sql_lib_nodes(ui, children, filter, insert_path, open_tab_path);
                    });
            }
            SqlLibNode::File { name, path } => {
                if !filter.is_empty() && !name.to_ascii_lowercase().contains(filter) {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("📄 {name}")).monospace().small());
                    if ui.small_button("挿入").clicked() {
                        *insert_path = Some(path.clone());
                    }
                    if ui.small_button("開く").clicked() {
                        *open_tab_path = Some(path.clone());
                    }
                });
            }
        }
    }
}

/// 左下ペイン：DB 内 Grep タブ（ソース・テーブル/カラム名・コメント横断検索）を描画する。
pub(super) fn render_db_grep_pane(
    ui: &mut Ui,
    state: &mut UiState,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let connected = state.active_profile.is_some();
    let mut trigger_search = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("キーワード:").small());
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.db_grep_keyword)
                .desired_width(240.0)
                .hint_text("テーブル名・カラム名・ソース内を検索..."),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            trigger_search = true;
        }
        if crate::grid::icon_button_search(ui, false, "横断検索を実行").clicked()
            && connected
            && !state.busy
            && !state.db_grep_keyword.trim().is_empty()
        {
            trigger_search = true;
        }
        if !state.db_grep_hits.is_empty() && ui.small_button("クリア").clicked() {
            state.db_grep_hits.clear();
        }
        ui.label(
            RichText::new(format!(
                "対象スキーマ: {}",
                if state.selected_owner.is_empty() {
                    "(全体)"
                } else {
                    &state.selected_owner
                }
            ))
            .small()
            .color(theme.null_fg),
        );
    });

    if trigger_search && connected && !state.busy && !state.db_grep_keyword.trim().is_empty() {
        actions.push(AppAction::DbGrep {
            owner: state.selected_owner.clone(),
            keyword: state.db_grep_keyword.trim().to_string(),
        });
    }

    ui.separator();

    if state.db_grep_hits.is_empty() {
        ui.label(
            RichText::new("検索キーワードを入力して「検索」アイコンを押すと、ソース・テーブル・カラム・コメントを横断検索します。")
                .small()
                .color(theme.null_fg),
        );
        return;
    }

    let mut load_ddl: Option<(String, ququ_core::ObjectType, String)> = None;
    let mut insert_name: Option<String> = None;

    egui_extras::TableBuilder::new(ui)
        .id_salt("db_grep_result_table")
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(Align::Center))
        .column(egui_extras::Column::initial(75.0).at_least(50.0).clip(true))
        .column(egui_extras::Column::initial(90.0).at_least(55.0).clip(true))
        .column(
            egui_extras::Column::initial(145.0)
                .at_least(70.0)
                .clip(true),
        )
        .column(egui_extras::Column::exact(48.0))
        .column(egui_extras::Column::remainder().at_least(120.0).clip(true))
        .column(egui_extras::Column::exact(105.0))
        .header(22.0, |mut h| {
            h.col(|ui| {
                ui.strong("区分");
            });
            h.col(|ui| {
                ui.strong("種別");
            });
            h.col(|ui| {
                ui.strong("オブジェクト名");
            });
            h.col(|ui| {
                ui.strong("行");
            });
            h.col(|ui| {
                ui.strong("一致内容");
            });
            h.col(|ui| {
                ui.strong("操作");
            });
        })
        .body(|body| {
            body.rows(22.0, state.db_grep_hits.len(), |mut row| {
                let hit = &state.db_grep_hits[row.index()];
                row.col(|ui| {
                    ui.label(RichText::new(&hit.category).small());
                });
                row.col(|ui| {
                    ui.label(RichText::new(&hit.object_type).small());
                });
                row.col(|ui| {
                    ui.strong(&hit.object_name);
                });
                row.col(|ui| {
                    if let Some(ln) = hit.line_no {
                        ui.label(RichText::new(ln.to_string()).small());
                    }
                });
                row.col(|ui| {
                    ui.label(RichText::new(&hit.matched_text).monospace().small());
                });
                row.col(|ui| {
                    if ui.small_button("挿入").clicked() {
                        insert_name = Some(hit.object_name.clone());
                    }
                    if ui.small_button("DDL").clicked() {
                        load_ddl = Some((
                            hit.owner.clone(),
                            ququ_core::ObjectType::from_db_str(&hit.object_type),
                            hit.object_name.clone(),
                        ));
                    }
                });
            });
        });

    if let Some(name) = insert_name {
        state.insert_into_active_editor(&name);
        state.status_notice = Some(format!("「{name}」をエディタへ挿入しました。"));
    }
    if let Some((owner, object_type, name)) = load_ddl {
        actions.push(AppAction::LoadDdl {
            owner,
            object_type,
            name,
        });
    }
}

/// 実行ログ一覧をクリップボードコピー用のテキストへ整形する。
pub(super) fn format_logs_text(logs: &[ququ_core::QueryLogEntry]) -> String {
    let mut out = String::new();
    for entry in logs {
        out.push_str(&format!("-- {}\n", entry.timestamp));
        out.push_str(&entry.sql);
        if !entry.sql.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&entry.summary);
        out.push_str("\n------------------------------------------------------------\n");
    }
    out
}

/// エラーメッセージから 1 始まりの `(行, 列)` を抽出する。
///
/// Oracle の `line N, column M` / `line N` や汎用 `N行目`、PostgreSQL の `Position: N`、
/// さらに SQLite / MySQL 等の `near "TOKEN"` 形式については現在のエディタ本文から該当トークンの行・列位置を特定する。
pub fn extract_error_location(summary: &str, editor_text: &str) -> Option<(usize, usize)> {
    // 1. "line 12, column 5" / "line 12 col 5" / "line 12"
    if let Some(caps) = RE_ERR_LINE_COL.captures(summary)
        && let Ok(line) = caps[1].parse::<usize>()
    {
        let col = caps
            .get(2)
            .and_then(|m| m.as_str().parse::<usize>().ok())
            .unwrap_or(1);
        return Some((line.max(1), col.max(1)));
    }

    // 2. 日本語表記 "12行目 5列目" / "12行"
    if let Some(caps) = RE_ERR_JA_LINE_COL.captures(summary)
        && let Ok(line) = caps[1].parse::<usize>()
    {
        let col = caps
            .get(2)
            .and_then(|m| m.as_str().parse::<usize>().ok())
            .unwrap_or(1);
        return Some((line.max(1), col.max(1)));
    }

    // 3. PostgreSQL の `Position: N`（1始まり文字オフセット）
    if let Some(caps) = RE_ERR_PG_POSITION.captures(summary)
        && let Ok(pos) = caps[1].parse::<usize>()
        && pos > 0
        && !editor_text.is_empty()
    {
        let byte_idx = editor_text
            .char_indices()
            .nth(pos - 1)
            .map_or(editor_text.len(), |(idx, _)| idx);
        return Some(offset_to_line_col(editor_text, byte_idx));
    }

    // 4. SQLite の `near "xxx": syntax error` や MySQL 等の `near 'xxx'` トークン位置検索
    if let Some(caps) = RE_ERR_NEAR_TOKEN.captures(summary) {
        let token = caps
            .get(1)
            .or_else(|| caps.get(2))
            .map(|m| m.as_str())
            .unwrap_or("");
        if !token.is_empty()
            && let Some(byte_idx) = editor_text.find(token)
        {
            return Some(offset_to_line_col(editor_text, byte_idx));
        }
    }

    None
}
