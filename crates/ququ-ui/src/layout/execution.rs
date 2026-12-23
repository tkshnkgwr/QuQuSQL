//! SQL 単文実行・スクリプト一括実行・実行計画取得・トランザクション安全ガードを担うサブモジュール。

use crate::editor::clamp_char_range;
use crate::state::{AppAction, BottomTab, ConfirmAction, ConfirmModal, UiState};
use ququ_core::SqlDialect;
use ququ_sql::{
    BindValue, BindValueType, StatementKind, analyze_statement, apply_bind_variables,
    extract_bind_directives_from_script, extract_bind_variables, is_dml_without_where,
    split_statements, statement_at_offset,
};

/// カーソル位置または選択範囲の SQL の実行計画（Explain Plan）取得を要求する。
pub(super) fn request_explain_plan(state: &mut UiState, actions: &mut Vec<AppAction>) {
    let Some(tab) = state.active_tab_ref() else {
        return;
    };
    let raw = if let Some((a, b)) = tab
        .selection_byte_range
        .and_then(|r| clamp_char_range(&tab.text, r))
    {
        tab.text[a..b].trim().to_string()
    } else if let Some(stmt) = statement_at_offset(&tab.text, tab.cursor_byte_offset) {
        stmt.sql.to_string()
    } else {
        return;
    };
    let (clean, pre_binds) = extract_bind_directives_from_script(&raw);
    let sql = if pre_binds.is_empty() {
        clean.trim().to_string()
    } else {
        apply_bind_variables(&clean, &pre_binds, current_sql_dialect(state))
            .trim()
            .to_string()
    };
    if sql.is_empty() {
        return;
    }
    state.bottom_tab = BottomTab::Explain;
    actions.push(AppAction::ExplainPlan { sql });
}

/// 現在接続中プロファイルの SQL 方言（未接続時は SQLite）を返す。
fn current_sql_dialect(state: &UiState) -> SqlDialect {
    state
        .active_profile
        .as_ref()
        .map(|p| p.db_type.to_dialect())
        .unwrap_or(SqlDialect::Sqlite)
}

/// 選択範囲またはカーソル位置の SQL 文を抽出し、バインド変数検出・各種安全ガードを通した上で実行要求を発行する。
pub(super) fn request_execute_current_sql(state: &mut UiState, actions: &mut Vec<AppAction>) {
    let Some(tab) = state.active_tab_ref() else {
        return;
    };

    let raw_sql = if let Some((a, b)) = tab
        .selection_byte_range
        .and_then(|r| clamp_char_range(&tab.text, r))
    {
        let selected = tab.text[a..b].trim();
        // 選択範囲に複数文（`;` 区切り）が含まれている場合は、連続実行（エラー時停止）へ委譲する
        if split_statements(selected).len() > 1 {
            request_execute_script(state, actions);
            return;
        }
        selected.to_string()
    } else if let Some(stmt) = statement_at_offset(&tab.text, tab.cursor_byte_offset) {
        stmt.sql.to_string()
    } else {
        return;
    };

    // タブ全体の `!bind` ディレクティブを先に読み込み、対象文へ適用する
    let (_, tab_binds) = extract_bind_directives_from_script(&tab.text);
    let (clean_sql, local_binds) = extract_bind_directives_from_script(&raw_sql);
    let mut merged_binds = tab_binds;
    merged_binds.extend(local_binds);

    let dialect = current_sql_dialect(state);
    let sql_after_directives = if merged_binds.is_empty() {
        clean_sql.trim().to_string()
    } else {
        apply_bind_variables(&clean_sql, &merged_binds, dialect)
            .trim()
            .to_string()
    };

    if sql_after_directives.is_empty() {
        return;
    }

    // 未解決の `:var_name` バインド変数が残っていれば入力モーダルを開く
    let remaining_vars = extract_bind_variables(&sql_after_directives);
    if !remaining_vars.is_empty() {
        open_bind_dialog_for_single(state, sql_after_directives, remaining_vars);
        return;
    }

    execute_single_sql_with_guards(state, sql_after_directives, actions);
}

/// 単文実行向けのバインド変数入力モーダルを開く（前回入力値を復元）。
fn open_bind_dialog_for_single(state: &mut UiState, sql_template: String, var_names: Vec<String>) {
    let vars = var_names
        .into_iter()
        .map(|name| {
            let prev = state
                .bind_dialog
                .last_values
                .get(&name.to_ascii_lowercase())
                .cloned()
                .unwrap_or(BindValue {
                    value_type: BindValueType::String,
                    raw_value: String::new(),
                });
            (name, prev)
        })
        .collect();
    state.bind_dialog.is_script = false;
    state.bind_dialog.sql_template = sql_template;
    state.bind_dialog.script_statements.clear();
    state.bind_dialog.vars = vars;
    state.bind_dialog.open = true;
}

/// 1 文の展開済み SQL に対し、各種安全ガード（Read-Only・COMMIT・WHERE なし DML・暗黙コミット DDL・本番確認）を通して実行する。
///
/// ガードの優先順位:
/// 1. 読み取り専用セッション中の更新系 SQL 即時ブロック（確認モーダルすら出さずログへ記録）
/// 2. 本番環境または `confirm_on_commit` 有効時の `COMMIT` 確認
/// 3. `WHERE` 句なしの全件 `UPDATE` / `DELETE` 警告
/// 4. 未コミット変更が残っている状態での `DDL` 実行（暗黙コミット警告）
/// 5. 本番環境または `confirm_on_dml_ddl` 有効時の更新系実行確認
pub(super) fn execute_single_sql_with_guards(
    state: &mut UiState,
    sql_to_run: String,
    actions: &mut Vec<AppAction>,
) {
    if sql_to_run.is_empty() {
        return;
    }

    let kind = analyze_statement(&sql_to_run);
    let is_prod = state.is_production();
    let confirm_dml_ddl = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_dml_ddl);
    let confirm_commit = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_commit);

    // 読み取り専用セッション中の更新系 SQL ブロック
    if state.read_only_session
        && matches!(
            kind,
            StatementKind::Dml | StatementKind::Ddl | StatementKind::Commit
        )
    {
        state.push_log(
            sql_to_run,
            "エラー: 読み取り専用モードのため更新系 SQL はブロックされました。".to_string(),
            true,
            None,
        );
        state.bottom_tab = BottomTab::Log;
        return;
    }

    // COMMIT 文の確認ガード
    if kind == StatementKind::Commit && (is_prod || confirm_commit) {
        state.confirm_modal = Some(ConfirmModal {
            title: "コミットの確認".to_string(),
            message: if is_prod {
                format!(
                    "本番環境です。未コミットの変更（{}件）を本当にコミットしますか？",
                    state.uncommitted_count
                )
            } else {
                format!(
                    "未コミットの変更（{}件）をコミットしますか？",
                    state.uncommitted_count
                )
            },
            sql_preview: Some(sql_to_run),
            is_danger: is_prod,
            confirm_label: "コミットを実行".to_string(),
            action: ConfirmAction::ProductionCommit {
                uncommitted_count: state.uncommitted_count,
            },
        });
        return;
    }

    // WHERE 句なし UPDATE / DELETE の全件更新・削除ガード
    if kind == StatementKind::Dml
        && state.config.confirm_where_less_dml
        && is_dml_without_where(&sql_to_run)
    {
        state.confirm_modal = Some(ConfirmModal {
            title: "WHERE 句なしの更新/削除を検知".to_string(),
            message: if is_prod {
                "⚠ 本番環境で WHERE 句のない UPDATE / DELETE を実行しようとしています！全件が更新・削除される可能性があります。実行しますか？"
            } else {
                "WHERE 句のない UPDATE / DELETE を実行しようとしています。全件が対象になる可能性があります。実行しますか？"
            }
            .to_string(),
            sql_preview: Some(sql_to_run.clone()),
            is_danger: true,
            confirm_label: "このまま実行".to_string(),
            action: ConfirmAction::DmlWithoutWhere { sql: sql_to_run },
        });
        return;
    }

    // 未コミット変更が残っている状態での DDL 実行（暗黙コミット警告）
    if kind == StatementKind::Ddl && state.uncommitted_count > 0 {
        state.confirm_modal = Some(ConfirmModal {
            title: "DDL 実行による暗黙コミットの警告".to_string(),
            message: format!(
                "未コミットの変更が {} 件残っています。Oracle 等では DDL 実行時に直前までの変更が自動的にコミットされます。続行しますか？",
                state.uncommitted_count
            ),
            sql_preview: Some(sql_to_run.clone()),
            is_danger: is_prod,
            confirm_label: "DDL を実行".to_string(),
            action: ConfirmAction::ImplicitCommitDdl {
                sql: sql_to_run,
                uncommitted_count: state.uncommitted_count,
            },
        });
        return;
    }

    // 本番環境または確認有効環境での DML / DDL 実行前確認
    if matches!(kind, StatementKind::Dml | StatementKind::Ddl) && (is_prod || confirm_dml_ddl) {
        let is_ddl = kind == StatementKind::Ddl;
        state.confirm_modal = Some(ConfirmModal {
            title: if is_prod {
                "本番環境でのデータ更新・定義変更の確認".to_string()
            } else {
                "検証環境での更新・定義変更の確認".to_string()
            },
            message: if is_prod {
                "本番環境に対して更新系 SQL を実行しようとしています。内容を確認してください。"
            } else {
                "更新系 SQL を実行しようとしています。続行しますか？"
            }
            .to_string(),
            sql_preview: Some(sql_to_run.clone()),
            is_danger: is_prod,
            confirm_label: "実行する".to_string(),
            action: ConfirmAction::ProductionSql {
                sql: sql_to_run,
                is_ddl,
                has_uncommitted: state.uncommitted_count > 0,
                uncommitted_count: state.uncommitted_count,
            },
        });
        return;
    }

    actions.push(AppAction::ExecuteSql {
        sql: sql_to_run,
        allow_write: !state.read_only_session,
    });
}

/// アクティブタブ全体（選択範囲がある場合は選択範囲内）をセミコロン区切りで分割し、
/// 安全ガードを通した上で複数文スクリプトを一括実行する。
pub(super) fn request_execute_script(state: &mut UiState, actions: &mut Vec<AppAction>) {
    let Some(tab) = state.active_tab_ref() else {
        return;
    };

    let source_text = if let Some((a, b)) = tab
        .selection_byte_range
        .and_then(|r| clamp_char_range(&tab.text, r))
    {
        &tab.text[a..b]
    } else {
        tab.text.as_str()
    };

    // タブ全体の `!bind` ディレクティブも取り込み、選択範囲内の `!bind` で上書きマージする
    let (_, tab_binds) = extract_bind_directives_from_script(&tab.text);
    let (clean_script, local_binds) = extract_bind_directives_from_script(source_text);
    let mut pre_binds = tab_binds;
    pre_binds.extend(local_binds);
    let dialect = current_sql_dialect(state);
    let applied_script = if pre_binds.is_empty() {
        clean_script
    } else {
        apply_bind_variables(&clean_script, &pre_binds, dialect)
    };

    let statements: Vec<String> = split_statements(&applied_script)
        .into_iter()
        .map(|s| s.sql.to_string())
        .filter(|s| !s.is_empty())
        .collect();

    if statements.is_empty() {
        state.status_notice = Some("実行対象の SQL 文がありません。".to_string());
        return;
    }

    // スクリプト内に未解決バインド変数が含まれていれば一括入力モーダルを開く
    let mut all_vars = Vec::new();
    let mut seen_vars = std::collections::HashSet::new();
    for s in &statements {
        for v in extract_bind_variables(s) {
            if seen_vars.insert(v.to_ascii_lowercase()) {
                all_vars.push(v);
            }
        }
    }
    if !all_vars.is_empty() {
        let vars = all_vars
            .into_iter()
            .map(|name| {
                let prev = state
                    .bind_dialog
                    .last_values
                    .get(&name.to_ascii_lowercase())
                    .cloned()
                    .unwrap_or(BindValue {
                        value_type: BindValueType::String,
                        raw_value: String::new(),
                    });
                (name, prev)
            })
            .collect();
        state.bind_dialog.is_script = true;
        state.bind_dialog.sql_template.clear();
        state.bind_dialog.script_statements = statements;
        state.bind_dialog.vars = vars;
        state.bind_dialog.open = true;
        return;
    }
    if statements.len() == 1 {
        // 1 文のみの場合は既存の単文ガードにそのまま委譲する
        let single = statements.into_iter().next().unwrap_or_default();
        let kind = analyze_statement(&single);
        if state.read_only_session
            && matches!(
                kind,
                StatementKind::Dml | StatementKind::Ddl | StatementKind::Commit
            )
        {
            state.push_log(
                single,
                "エラー: 読み取り専用モードのため更新系 SQL はブロックされました。".to_string(),
                true,
                None,
            );
            state.bottom_tab = BottomTab::Log;
            return;
        }
        // 単文実行と同じ安全チェックを通すため、選択・カーソル依存を避けて一括確認フローへ落とす
        request_execute_script_statements(state, vec![single], actions);
        return;
    }

    request_execute_script_statements(state, statements, actions);
}

/// 分割済み SQL 文列に対して各種安全ガードを検証し、確認モーダルまたは一括実行アクションを発行する。
///
/// 複数文のうち 1 文でも書き込み操作を含めば Read-Only 時に一括ブロックし、
/// 複数の危険要素（WHERE なし DML・DDL 暗黙コミット・COMMIT・本番更新）がある場合は
/// 警告箇条書きを集約して 1 回の確認モーダルへまとめて提示する。
pub(super) fn request_execute_script_statements(
    state: &mut UiState,
    statements: Vec<String>,
    actions: &mut Vec<AppAction>,
) {
    let mut has_write = false;
    let mut has_dml = false;
    let mut has_ddl = false;
    let mut has_commit = false;
    let mut has_where_less_dml = false;

    for sql in &statements {
        let kind = analyze_statement(sql);
        match kind {
            StatementKind::Dml => {
                has_write = true;
                has_dml = true;
                if is_dml_without_where(sql) {
                    has_where_less_dml = true;
                }
            }
            StatementKind::Ddl => {
                has_write = true;
                has_ddl = true;
            }
            StatementKind::Commit => {
                has_write = true;
                has_commit = true;
            }
            StatementKind::Query | StatementKind::Rollback | StatementKind::Other => {}
        }
    }

    if state.read_only_session && has_write {
        state.push_log(
            format!("スクリプト一括実行 ({} 文)", statements.len()),
            "エラー: 読み取り専用モードのため更新系 SQL を含むスクリプトはブロックされました。"
                .to_string(),
            true,
            None,
        );
        state.bottom_tab = BottomTab::Log;
        return;
    }

    let is_prod = state.is_production();
    let confirm_dml_ddl = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_dml_ddl);
    let confirm_commit = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_commit);

    let mut warnings = Vec::new();
    if has_where_less_dml && state.config.confirm_where_less_dml {
        warnings
            .push("・WHERE 句のない UPDATE / DELETE 文が含まれています（全件更新・削除の恐れ）。");
    }
    if has_ddl && (state.uncommitted_count > 0 || has_dml) {
        warnings.push("・DDL 文が含まれており、Oracle 等では暗黙コミットが発生します。");
    }
    if has_commit && (is_prod || confirm_commit) {
        warnings.push("・スクリプト内に COMMIT 文が含まれています。");
    }
    if (has_dml || has_ddl) && (is_prod || confirm_dml_ddl) {
        if is_prod {
            warnings.push("・⚠ 本番環境に対して更新系 SQL を一括実行しようとしています。");
        } else {
            warnings.push("・更新系 SQL を含むスクリプトを実行しようとしています。");
        }
    }

    if !warnings.is_empty() {
        let preview = statements
            .iter()
            .enumerate()
            .map(|(i, s)| format!("-- [{}]\n{};", i + 1, s))
            .collect::<Vec<_>>()
            .join("\n\n");
        state.confirm_modal = Some(ConfirmModal {
            title: format!("スクリプト一括実行の確認 ({} 文)", statements.len()),
            message: format!(
                "{}\n\nエラー発生時は後続文を停止して中断します。実行しますか？",
                warnings.join("\n")
            ),
            sql_preview: Some(preview),
            is_danger: is_prod || has_where_less_dml,
            confirm_label: format!("{} 文を一括実行", statements.len()),
            action: ConfirmAction::ExecuteScript {
                statements,
                stop_on_error: true,
            },
        });
        return;
    }

    actions.push(AppAction::ExecuteScript {
        statements,
        allow_write: !state.read_only_session,
        stop_on_error: true,
    });
}

/// ツールバーやメニューからのコミット押下時に確認ガードを通す。
#[allow(dead_code)]
pub(super) fn request_commit(state: &mut UiState, actions: &mut Vec<AppAction>) {
    let is_prod = state.is_production();
    let confirm_commit = state
        .active_profile
        .as_ref()
        .is_some_and(|p| p.confirm_on_commit);

    if is_prod || confirm_commit {
        state.confirm_modal = Some(ConfirmModal {
            title: "コミットの確認".to_string(),
            message: if is_prod {
                format!(
                    "⚠ 本番環境です。未コミットの変更（{}件）を本当にコミットしますか？",
                    state.uncommitted_count
                )
            } else {
                format!(
                    "未コミットの変更（{}件）をコミットしますか？",
                    state.uncommitted_count
                )
            },
            sql_preview: Some("COMMIT;".to_string()),
            is_danger: is_prod,
            confirm_label: "コミットを実行".to_string(),
            action: ConfirmAction::ProductionCommit {
                uncommitted_count: state.uncommitted_count,
            },
        });
    } else {
        actions.push(AppAction::Commit);
    }
}
