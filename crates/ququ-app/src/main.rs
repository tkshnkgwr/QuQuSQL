//! QuQuSQL デスクトップアプリケーションのエントリポイント。
//!
//! 以下の責務を担い、純粋 UI 層（`ququ-ui`）とバックグラウンド DB ワーカー（`ququ-db`）を仲介します。
//! - `mimalloc` グローバルアロケータおよび Windows 標準日本語フォントの初期化
//! - `eframe`（`glow` レンダラー）によるメインウィンドウ構築・位置/サイズ復元と画面外ガード
//! - `UnifiedDbFactory` を通じた SQLite / Oracle 統一接続および非同期 [`DbEvent`] の UI 状態反映
//! - [`AppAction`] のバックグラウンドコマンド・ファイル/履歴永続化へのディスパッチ
//! - 未コミット変更・未保存 SQL タブが存在する状態での安全な終了確認ガード
//! - SQL 実行履歴データベース（`query_history.sqlite`）の読み書き

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![warn(missing_docs)]

use anyhow::Result;
use common_lib::auto_update::egui_ui::{EguiAutoUpdater, UpdateUiState};
use common_lib::auto_update::{UpdateConfig, default_platform_asset_filter, restart_process};
use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use ququ_core::{
    AppConfig, ConnectCredentials, ConnectionProfile, DbType, QueryHistoryEntry, QueryOutcome,
    SpecExportFormat, StoragePaths, export_table_specs_csv, export_table_specs_html,
    export_table_specs_markdown, export_table_specs_xlsx, profile::ConnectionsFile,
    scan_sql_lib_dir,
};
use ququ_db::{DbCommand, DbEvent, DbSession, DbSessionFactory, DbWorker};
use ququ_db_oracle::OracleSession;
use ququ_db_sqlite::SqliteSession;
use ququ_ui::browser::format_full_select_sql;
use ququ_ui::dialogs::open_exit_confirm;
use ququ_ui::state::{BottomTab, GridEditorState};
use ququ_ui::{AppAction, AppTheme, UiState, render_main_ui};
use std::fs;
use std::path::Path;
use std::sync::Arc;

/// 高速描画・大量データ処理時のアロケーション遅延を抑えるグローバルアロケータ。
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// SQLite / Oracle 両対応の統一セッションファクトリ。
///
/// バックグラウンドの [`DbWorker`] スレッド内から呼び出され、
/// 接続プロファイルの [`DbType`] に応じた具象 [`DbSession`] を生成します。
struct UnifiedDbFactory;

impl DbSessionFactory for UnifiedDbFactory {
    fn connect(
        &self,
        profile: &ConnectionProfile,
        credentials: &ConnectCredentials,
        tns_admin_override: Option<&str>,
    ) -> Result<Box<dyn DbSession>> {
        match profile.db_type {
            DbType::Sqlite => Ok(Box::new(SqliteSession::open(&profile.file_path)?)),
            DbType::Oracle => Ok(Box::new(OracleSession::connect(
                profile,
                credentials,
                tns_admin_override,
            )?)),
            // PostgreSQL / MySQL / SQL Server は設計定義のみ先行しており、将来フェーズでドライバを追加予定
            DbType::Postgres | DbType::Mysql | DbType::Mssql => {
                anyhow::bail!(
                    "{} 接続ドライバは将来のフェーズで実装予定です（Docs/ja/MULTI_DBMS_ROADMAP.md 参照）",
                    profile.db_type.label()
                )
            }
        }
    }
}

/// アプリケーション全体の実行時コンテキスト。
///
/// `eframe::App` トレイトを実装し、UI 状態・バックグラウンド DB ワーカー・
/// スクリプト実行中フラグやテーマ変更検知用の前回キーを保持します。
struct QuQuApp {
    /// UI レイヤ全体で共有する状態モデル
    state: UiState,
    /// 専用スレッドで DB I/O を処理するバックグラウンドワーカー
    worker: DbWorker,
    /// 接続完了イベント到着時に `active_profile` へ確定反映するための一時保持プロファイル
    pending_profile: Option<ConnectionProfile>,
    /// テーマ再適用が必要かを判定する直近フレームの `(dark_mode, theme_name)`
    last_theme_key: (bool, String),
    /// 複数文スクリプト実行中フラグ（個別ステートメント完了のたびに `busy` を解除しないための制御用）
    script_running: bool,
    /// 起動直後のモニタ解像度ベース画面外ガードを 1 回だけ適用済みか
    position_guard_checked: bool,
    /// `common_lib` ベースのバックグラウンド自動更新コントローラ
    updater: EguiAutoUpdater,
    /// 前回 `updater` を構築した時点のプレリリース更新対象設定
    last_include_prerelease: bool,
}

/// 現在の設定と保存先パスから `common_lib::auto_update` 用の [`UpdateConfig`] を構築する。
fn build_update_config(config: &AppConfig, storage: Option<&StoragePaths>) -> UpdateConfig {
    let mut cfg = UpdateConfig::new(
        "tkshnkgwr",
        "QuQuSQL",
        env!("CARGO_PKG_VERSION"),
        "QuQuSQL.exe",
    )
    .with_asset_filter(default_platform_asset_filter())
    .with_include_prerelease(config.include_prerelease_updates)
    .with_require_checksum(true);

    if let Some(st) = storage {
        let _ = fs::create_dir_all(st.log_dir());
        cfg = cfg
            .with_cache_dir(st.update_cache_dir())
            .with_log_path(st.update_log_file());
    }
    cfg
}

impl QuQuApp {
    /// 設定・接続プロファイルを読み込み、DB ワーカーを起動して初期化する。
    ///
    /// 初期化順序:
    /// 1. Windows 日本語フォントを優先順で登録（文字化け・豆腐防止）
    /// 2. `config.toml` / `window.toml` / `connections.toml` を復元
    /// 3. ダーク/ライトおよび外部カスタムテーマを `egui::Context` へ適用
    /// 4. `request_repaint` コールバック付きで `DbWorker` を起動
    /// 5. 永続化済みの `query_history.sqlite` から最新 500 件をメモリへ展開
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_japanese_fonts(&cc.egui_ctx);

        let storage = StoragePaths::resolve();
        let config = storage
            .as_ref()
            .map(StoragePaths::load_config)
            .unwrap_or_default();
        let window_state = storage
            .as_ref()
            .map(StoragePaths::load_window_state)
            .unwrap_or_default();
        let connections = storage
            .as_ref()
            .map(StoragePaths::load_connections)
            .unwrap_or_default();

        let last_theme_key = (config.dark_mode, config.theme_name.clone());
        let initial_custom_theme = storage
            .as_ref()
            .and_then(|s| s.load_custom_theme(&config.theme_name));
        AppTheme::resolve(config.dark_mode, initial_custom_theme.as_ref())
            .apply_to_ctx(&cc.egui_ctx);

        let ctx_clone = cc.egui_ctx.clone();
        let repaint_cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            ctx_clone.request_repaint();
        });
        let worker = DbWorker::spawn(Arc::new(UnifiedDbFactory), repaint_cb);

        let last_include_prerelease = config.include_prerelease_updates;
        let updater = EguiAutoUpdater::new(build_update_config(&config, storage.as_ref()));
        updater.cleanup_old_binaries_on_startup();
        if config.auto_check_updates {
            updater.check_in_background(cc.egui_ctx.clone(), false);
        }

        let mut state = UiState::new(config, window_state, connections.connections, storage);
        if let Some(st) = &state.storage {
            state.query_history = load_query_history_from_sqlite(&st.query_history_db());
        }
        Self {
            state,
            worker,
            pending_profile: None,
            last_theme_key,
            script_running: false,
            position_guard_checked: false,
            updater,
            last_include_prerelease,
        }
    }

    /// 実行履歴（`query_history.sqlite`）への保存および自動ログファイル追記を実行する。
    ///
    /// メモリ上の `state.query_history` は先頭挿入のうえ最新 500 件に制限し、
    /// 長時間運用時の UI 描画コスト・メモリ膨張を防止する。
    fn persist_history_and_log(
        &mut self,
        sql: &str,
        summary: &str,
        is_error: bool,
        elapsed_ms: Option<u64>,
    ) {
        let executed_at = chrono::Local::now().format("%Y/%m/%d %H:%M:%S").to_string();
        let target = self
            .state
            .active_profile
            .as_ref()
            .map(ConnectionProfile::display_target)
            .unwrap_or_else(|| "未接続".to_string());

        if let Some(st) = &self.state.storage {
            if let Ok(id) = insert_query_history_sqlite(
                &st.query_history_db(),
                &executed_at,
                &target,
                sql,
                summary,
                is_error,
                elapsed_ms,
            ) {
                self.state.query_history.insert(
                    0,
                    QueryHistoryEntry {
                        id,
                        executed_at: executed_at.clone(),
                        target: target.clone(),
                        sql: sql.to_string(),
                        summary: summary.to_string(),
                        is_error,
                        elapsed_ms,
                    },
                );
                if self.state.query_history.len() > 500 {
                    self.state.query_history.truncate(500);
                }
            }
            if self.state.config.auto_save_log {
                let _ = st.append_auto_log(&executed_at, &target, sql, summary);
            }
        }
    }

    /// バックグラウンド DB ワーカーから届いたイベントを処理し UI 状態へ反映する。
    ///
    /// 1 フレーム内でキューに溜まっているすべてのイベントをドレインする。
    /// `script_running` 中は各文ごとの `QueryFinished` / `Error` で `busy` を落とさず、
    /// 最終的な `ScriptFinished` 到着時に初めて `busy = false` へ戻す。
    fn process_db_events(&mut self, ctx: &egui::Context) {
        while let Some(ev) = self.worker.try_recv() {
            let clears_busy = matches!(
                ev,
                DbEvent::Connected { .. }
                    | DbEvent::Disconnected
                    | DbEvent::QueryFinished { .. }
                    | DbEvent::FetchedMore { .. }
                    | DbEvent::CommitFinished
                    | DbEvent::RollbackFinished
                    | DbEvent::DdlLoaded { .. }
                    | DbEvent::EditableTableLoaded { .. }
                    | DbEvent::GridApplyFinished { .. }
                    | DbEvent::ExplainPlanLoaded { .. }
                    | DbEvent::TableSpecsLoaded { .. }
                    | DbEvent::DbGrepFinished { .. }
                    | DbEvent::Error { .. }
            );
            if clears_busy && !self.script_running {
                self.state.busy = false;
            }
            match ev {
                DbEvent::Connected {
                    profile_id,
                    db_info,
                } => {
                    if let Some(prof) = self.pending_profile.take().or_else(|| {
                        self.state
                            .profiles
                            .iter()
                            .find(|p| p.id == profile_id)
                            .cloned()
                    }) {
                        self.state.read_only_session = prof.read_only;
                        self.state.active_profile = Some(prof);
                    }
                    self.state.db_info = Some(db_info.clone());
                    self.state.db_info_snapshot = None;
                    self.state.db_info_loading = false;
                    self.state.uncommitted_count = 0;
                    self.state.login_dialog.open = false;
                    self.state.login_dialog.error_msg = None;
                    self.state.owners.clear();
                    self.state.objects.clear();
                    self.state.columns.clear();
                    self.state.selected_object_idx = None;
                    self.state.selected_column_idx = None;
                    self.state.pending_select_insert_table = None;
                    self.state.status_notice = Some(format!("接続しました: {db_info}"));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.state.window_title()));
                    self.worker.send(DbCommand::LoadOwners);
                }
                DbEvent::Disconnected => {
                    self.state.active_profile = None;
                    self.state.read_only_session = false;
                    self.state.db_info = None;
                    self.state.db_info_snapshot = None;
                    self.state.db_info_loading = false;
                    self.state.uncommitted_count = 0;
                    self.state.owners.clear();
                    self.state.objects.clear();
                    self.state.selected_object_idx = None;
                    self.state.selected_object_indices.clear();
                    self.state.columns.clear();
                    self.state.detail_indexes.clear();
                    self.state.detail_constraints.clear();
                    self.state.detail_r_constraints.clear();
                    self.state.detail_triggers.clear();
                    self.state.detail_privileges.clear();
                    self.state.detail_ddl.clear();
                    self.state.selected_column_idx = None;
                    self.state.pending_select_insert_table = None;
                    self.state.grid_editor = None;
                    self.script_running = false;
                    self.state.busy = false;
                    self.state.status_notice = Some("切断しました。".to_string());
                    ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.state.window_title()));
                }
                DbEvent::QueryFinished {
                    sql,
                    outcome,
                    is_ddl,
                    has_uncommitted: _,
                    uncommitted_count,
                } => {
                    self.state.uncommitted_count = uncommitted_count;
                    match outcome {
                        QueryOutcome::Rows(rs) => {
                            let msg = format!(
                                "{} 件選択されました ({} msec.)",
                                rs.row_count, rs.elapsed_ms
                            );
                            let elapsed = rs.elapsed_ms;
                            self.persist_history_and_log(&sql, &msg, false, Some(elapsed));
                            self.state.push_log(sql, msg.clone(), false, Some(elapsed));
                            self.state.result = Some(rs);
                            self.state.selected_cell = None;
                            self.state.selection_anchor = None;
                            self.state.grid_editor = None;
                            self.state.grid_view.reset_for_new_dataset();
                            self.state.bottom_tab = BottomTab::Grid;
                            self.state.status_notice = Some(msg);
                        }
                        QueryOutcome::Affected { rows, elapsed_ms } => {
                            let msg = format!("{rows} 件処理しました ({elapsed_ms} msec.)");
                            self.persist_history_and_log(&sql, &msg, false, Some(elapsed_ms));
                            self.state
                                .push_log(sql, msg.clone(), false, Some(elapsed_ms));
                            self.state.bottom_tab = BottomTab::Log;
                            self.state.status_notice = Some(msg);
                        }
                        QueryOutcome::Message { text, elapsed_ms } => {
                            let msg = format!("{text} ({elapsed_ms} msec.)");
                            self.persist_history_and_log(&sql, &msg, false, Some(elapsed_ms));
                            self.state
                                .push_log(sql, msg.clone(), false, Some(elapsed_ms));
                            self.state.bottom_tab = BottomTab::Log;
                            self.state.status_notice = Some(msg);
                        }
                    }

                    // DDL 実行時にサイドバーのオブジェクト一覧が表示中であれば自動で再読込する
                    if is_ddl
                        && !self.script_running
                        && self.state.window_state.show_browser
                        && !self.state.selected_owner.is_empty()
                    {
                        self.worker.send(DbCommand::LoadObjects {
                            owner: self.state.selected_owner.clone(),
                            object_type: self.state.selected_object_type.clone(),
                        });
                    }
                }
                DbEvent::ScriptFinished {
                    succeeded_count,
                    failed_count,
                    total_count,
                    has_ddl,
                    has_uncommitted: _,
                    uncommitted_count,
                } => {
                    self.script_running = false;
                    self.state.busy = false;
                    self.state.uncommitted_count = uncommitted_count;
                    let msg = if failed_count == 0 {
                        format!(
                            "スクリプト一括実行完了: {succeeded_count}/{total_count} 文すべて成功しました。"
                        )
                    } else {
                        format!(
                            "スクリプト一括実行中断: {succeeded_count}/{total_count} 文成功 / {failed_count} 件エラー"
                        )
                    };
                    self.state.push_log(
                        format!("スクリプト一括実行 ({total_count} 文)"),
                        msg.clone(),
                        failed_count > 0,
                        None,
                    );
                    self.state.status_notice = Some(msg);

                    if has_ddl
                        && self.state.window_state.show_browser
                        && !self.state.selected_owner.is_empty()
                    {
                        self.worker.send(DbCommand::LoadObjects {
                            owner: self.state.selected_owner.clone(),
                            object_type: self.state.selected_object_type.clone(),
                        });
                    }
                }
                DbEvent::FetchedMore { result } => {
                    let added = result.row_count;
                    if let Some(existing) = self.state.result.as_mut() {
                        existing.append(result);
                        self.state.status_notice =
                            Some(format!("追加取得しました (計 {} 件)", existing.row_count));
                    } else {
                        self.state.result = Some(result);
                        self.state.status_notice = Some(format!("{added} 件取得しました。"));
                    }
                }
                DbEvent::CommitFinished => {
                    self.state.uncommitted_count = 0;
                    self.state.push_log(
                        "COMMIT".to_string(),
                        "トランザクションをコミットしました。".to_string(),
                        false,
                        None,
                    );
                    self.state.status_notice = Some("コミット完了".to_string());
                }
                DbEvent::RollbackFinished => {
                    self.state.uncommitted_count = 0;
                    self.state.push_log(
                        "ROLLBACK".to_string(),
                        "トランザクションをロールバックしました。".to_string(),
                        false,
                        None,
                    );
                    self.state.status_notice = Some("ロールバック完了".to_string());
                    // テーブル編集グリッドが開いていれば未反映変更を破棄し、ロールバック後の DB 状態を再読込する
                    if let Some(ge) = self.state.grid_editor.as_mut() {
                        ge.patch.clear();
                        ge.editing_cell = None;
                        let owner = ge.table.owner.clone();
                        let table_name = ge.table.table_name.clone();
                        let where_clause = ge.where_input.clone();
                        let order_by = ge.order_input.clone();
                        self.state.busy = true;
                        self.worker.send(DbCommand::LoadTableForEdit {
                            owner,
                            table_name,
                            where_clause,
                            order_by,
                            fetch_limit: self.state.config.default_fetch_limit,
                        });
                    }
                }
                DbEvent::OwnersLoaded(owners) => {
                    let default_owner = self
                        .state
                        .active_profile
                        .as_ref()
                        .map(|p| p.username.trim().to_ascii_uppercase())
                        .filter(|u| owners.iter().any(|o| o.eq_ignore_ascii_case(u)))
                        .or_else(|| owners.first().cloned())
                        .unwrap_or_default();
                    self.state.owners = owners;
                    self.state.selected_owner = default_owner.clone();
                    if !default_owner.is_empty() {
                        self.worker.send(DbCommand::LoadObjects {
                            owner: default_owner,
                            object_type: self.state.selected_object_type.clone(),
                        });
                    }
                }
                DbEvent::ObjectsLoaded {
                    owner,
                    object_type,
                    objects,
                } => {
                    self.state.selected_owner = owner;
                    self.state.selected_object_type = object_type;
                    self.state.objects = objects;
                    self.state.selected_object_idx = None;
                    self.state.selected_object_indices.clear();
                    self.state.columns.clear();
                    self.state.detail_indexes.clear();
                    self.state.detail_constraints.clear();
                    self.state.detail_r_constraints.clear();
                    self.state.detail_triggers.clear();
                    self.state.detail_privileges.clear();
                    self.state.detail_ddl.clear();
                    self.state.selected_column_idx = None;
                }
                DbEvent::ColumnsLoaded {
                    owner: _,
                    table_name,
                    columns,
                } => {
                    self.state
                        .completion
                        .column_cache
                        .insert(table_name.to_ascii_lowercase(), columns.clone());
                    self.state.columns = columns;
                    self.state.selected_column_idx = None;
                    // 右クリック「SELECT 文を挿入 (全項目)」の待機中テーブルであればここでエディタへ展開する
                    if let Some(pending_table) = self.state.pending_select_insert_table.take()
                        && pending_table.eq_ignore_ascii_case(&table_name)
                    {
                        let sql = format_full_select_sql(&table_name, &self.state.columns);
                        self.state.insert_into_active_editor(&sql);
                        self.state.status_notice =
                            Some(format!("{table_name} の全項目 SELECT 文を挿入しました。"));
                    }
                }
                DbEvent::DdlLoaded { name, ddl } => {
                    // 取得した DDL を整形して新規 SQL タブで開く
                    let trimmed = ddl.trim();
                    let snippet = if trimmed.is_empty() {
                        format!("-- DDL が見つかりません: {name}\n")
                    } else if trimmed.ends_with(';') {
                        format!("{trimmed}\n")
                    } else {
                        format!("{trimmed};\n")
                    };
                    let title = format!("{name}_ddl.sql");
                    self.state.add_tab_with_content(title, snippet, true);
                    self.state.status_notice =
                        Some(format!("{name} の DDL を新規タブで開きました。"));
                }
                DbEvent::IndexesLoaded {
                    owner: _,
                    table_name: _,
                    indexes,
                } => {
                    self.state.detail_indexes = indexes;
                }
                DbEvent::ConstraintsLoaded {
                    owner: _,
                    table_name: _,
                    is_referencing,
                    constraints,
                } => {
                    if is_referencing {
                        self.state.detail_r_constraints = constraints;
                    } else {
                        self.state.detail_constraints = constraints;
                    }
                }
                DbEvent::TriggersLoaded {
                    owner: _,
                    table_name: _,
                    triggers,
                } => {
                    self.state.detail_triggers = triggers;
                }
                DbEvent::PrivilegesLoaded {
                    owner: _,
                    table_name: _,
                    privileges,
                } => {
                    self.state.detail_privileges = privileges;
                }
                DbEvent::DetailDdlLoaded {
                    owner: _,
                    name: _,
                    ddl,
                } => {
                    self.state.detail_ddl = ddl;
                }
                DbEvent::EditableTableLoaded { table } => {
                    let msg = format!(
                        "テーブル読込: {}.{} ({} 件, {} ms)",
                        table.owner,
                        table.table_name,
                        table.result.row_count,
                        table.result.elapsed_ms
                    );
                    self.state.push_log(
                        table.result.source_sql.clone().unwrap_or_default(),
                        msg.clone(),
                        false,
                        Some(table.result.elapsed_ms),
                    );
                    self.state.grid_editor = Some(GridEditorState::from_table(table));
                    self.state.grid_view.reset_for_new_dataset();
                    self.state.bottom_tab = BottomTab::Grid;
                    self.state.status_notice = Some(msg);
                }
                DbEvent::GridApplyFinished {
                    applied_rows,
                    statement_count,
                    has_uncommitted: _,
                    uncommitted_count,
                } => {
                    self.state.uncommitted_count = uncommitted_count;
                    let msg = format!(
                        "テーブル変更反映完了: {statement_count} 文 / {applied_rows} 行を適用しました（未コミット: {uncommitted_count}件）"
                    );
                    self.state
                        .push_log("テーブル変更反映".to_string(), msg.clone(), false, None);
                    self.state.status_notice = Some(msg);
                    // 反映成功後はパッチを初期化し、最新 ROWID・DB 値で再読込する（自動 COMMIT しない）
                    if let Some(ge) = self.state.grid_editor.as_mut() {
                        ge.patch.clear();
                        let owner = ge.table.owner.clone();
                        let table_name = ge.table.table_name.clone();
                        let where_clause = ge.where_input.clone();
                        let order_by = ge.order_input.clone();
                        self.state.busy = true;
                        self.worker.send(DbCommand::LoadTableForEdit {
                            owner,
                            table_name,
                            where_clause,
                            order_by,
                            fetch_limit: self.state.config.default_fetch_limit,
                        });
                    }
                }
                DbEvent::ExplainPlanLoaded { sql, plan } => {
                    self.state.explain_plan_text = format!("-- SQL:\n{sql}\n\n{plan}");
                    self.state.bottom_tab = BottomTab::Explain;
                    self.state.status_notice = Some("実行計画を取得しました。".to_string());
                }
                DbEvent::TableSpecsLoaded { specs, format } => {
                    if specs.is_empty() {
                        self.state.status_notice =
                            Some("出力対象のテーブル定義が見つかりませんでした。".to_string());
                    } else {
                        let default_name = format!("table_specs.{}", format.extension());
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter(format.label(), &[format.extension()])
                            .set_file_name(&default_name)
                            .save_file()
                        {
                            let bytes: Vec<u8> = match format {
                                SpecExportFormat::ExcelXlsx => export_table_specs_xlsx(&specs),
                                SpecExportFormat::Markdown => {
                                    export_table_specs_markdown(&specs).into_bytes()
                                }
                                SpecExportFormat::Csv => {
                                    let mut b = vec![0xEF, 0xBB, 0xBF];
                                    b.extend_from_slice(export_table_specs_csv(&specs).as_bytes());
                                    b
                                }
                                SpecExportFormat::Html => {
                                    export_table_specs_html(&specs).into_bytes()
                                }
                            };
                            self.state.status_notice = match fs::write(&path, bytes) {
                                Ok(()) => Some(format!(
                                    "テーブル仕様書 ({} 件) を出力しました: {}",
                                    specs.len(),
                                    path.display()
                                )),
                                Err(e) => Some(format!("仕様書の保存に失敗しました: {e}")),
                            };
                        }
                    }
                }
                DbEvent::CompletionColumnsLoaded {
                    table_name,
                    columns,
                } => {
                    self.state
                        .completion
                        .column_cache
                        .insert(table_name.to_ascii_lowercase(), columns);
                }
                DbEvent::DbGrepFinished { keyword, hits } => {
                    let count = hits.len();
                    self.state.db_grep_hits = hits;
                    self.state.bottom_tab = BottomTab::DbGrep;
                    self.state.status_notice = Some(format!(
                        "DB 内 Grep「{keyword}」: {count} 件ヒットしました。"
                    ));
                }
                DbEvent::DbInfoLoaded(snapshot) => {
                    self.state.db_info_snapshot = Some(snapshot);
                    self.state.db_info_loading = false;
                }
                DbEvent::Error { context, message } => {
                    if context == "接続エラー" {
                        self.pending_profile = None;
                        self.state.login_dialog.error_msg = Some(message.clone());
                    }
                    self.state.pending_select_insert_table = None;
                    let err_summary = format!("Error: {message}");
                    self.persist_history_and_log(&context, &err_summary, true, None);
                    self.state.push_log(context, err_summary, true, None);
                    self.state.bottom_tab = BottomTab::Log;
                    self.state.status_notice = Some("エラーが発生しました（ログ確認）".to_string());
                }
            }
        }
    }

    /// UI 層から受け取ったアクションを DB ワーカーコマンドや永続化処理へ振り分ける。
    ///
    /// DB アクセスを伴う操作は原則 `self.state.busy = true` を立てた上で非同期送信し、
    /// UI スレッドでのブロッキングを発生させない（テーブル仕様書の保存先ファイルダイアログ等のみ結果到着後に開く）。
    fn dispatch_actions(&mut self, ctx: &egui::Context, actions: Vec<AppAction>) {
        for action in actions {
            match action {
                AppAction::Connect {
                    profile,
                    credentials,
                    tns_admin_override,
                } => {
                    self.pending_profile = Some(profile.clone());
                    self.state.busy = true;
                    self.worker.send(DbCommand::Connect {
                        profile,
                        credentials,
                        tns_admin_override,
                    });
                }
                AppAction::Disconnect => {
                    self.worker.send(DbCommand::Disconnect);
                }
                AppAction::CancelQuery => {
                    self.worker.cancel();
                    self.state.status_notice = Some("クエリ中断を要求しました...".to_string());
                }
                AppAction::ExecuteSql { sql, allow_write } => {
                    self.state.busy = true;
                    self.worker.send(DbCommand::ExecuteSql {
                        sql,
                        fetch_limit: self.state.config.default_fetch_limit,
                        allow_write,
                    });
                }
                AppAction::ExecuteScript {
                    statements,
                    allow_write,
                    stop_on_error,
                } => {
                    self.script_running = true;
                    self.state.busy = true;
                    self.worker.send(DbCommand::ExecuteScript {
                        statements,
                        fetch_limit: self.state.config.default_fetch_limit,
                        allow_write,
                        stop_on_error,
                    });
                }
                AppAction::FetchMore { sql, offset, limit } => {
                    self.state.busy = true;
                    self.worker
                        .send(DbCommand::FetchMore { sql, offset, limit });
                }
                AppAction::Commit => {
                    self.state.busy = true;
                    self.worker.send(DbCommand::Commit);
                }
                AppAction::Rollback => {
                    self.state.busy = true;
                    self.worker.send(DbCommand::Rollback);
                }
                AppAction::LoadOwners => {
                    self.worker.send(DbCommand::LoadOwners);
                }
                AppAction::LoadObjects { owner, object_type } => {
                    self.worker
                        .send(DbCommand::LoadObjects { owner, object_type });
                }
                AppAction::LoadColumns { owner, table_name } => {
                    self.worker
                        .send(DbCommand::LoadColumns { owner, table_name });
                }
                AppAction::LoadDdl {
                    owner,
                    object_type,
                    name,
                } => {
                    self.state.busy = true;
                    self.worker.send(DbCommand::LoadDdl {
                        owner,
                        object_type,
                        name,
                    });
                }
                AppAction::LoadObjectDetail {
                    owner,
                    object_type,
                    name,
                    tab,
                } => {
                    self.worker.send(DbCommand::LoadObjectDetail {
                        owner,
                        object_type,
                        name,
                        tab,
                    });
                }
                AppAction::InsertFullSelect { owner, table_name } => {
                    self.state.pending_select_insert_table = Some(table_name.clone());
                    self.worker
                        .send(DbCommand::LoadColumns { owner, table_name });
                }
                AppAction::LoadTableForEdit {
                    owner,
                    table_name,
                    where_clause,
                    order_by,
                } => {
                    self.state.busy = true;
                    self.worker.send(DbCommand::LoadTableForEdit {
                        owner,
                        table_name,
                        where_clause,
                        order_by,
                        fetch_limit: self.state.config.default_fetch_limit,
                    });
                }
                AppAction::ApplyGridDml { dmls, allow_write } => {
                    self.state.busy = true;
                    self.worker
                        .send(DbCommand::ApplyGridDml { dmls, allow_write });
                }
                AppAction::SaveProfiles => {
                    if let Some(storage) = &self.state.storage {
                        let file = ConnectionsFile {
                            connections: self.state.profiles.clone(),
                        };
                        let _ = storage.save_connections(&file);
                    }
                }
                AppAction::SaveConfig => {
                    if let Some(storage) = &self.state.storage {
                        let _ = storage.save_config(&self.state.config);
                    }
                    if self.last_include_prerelease != self.state.config.include_prerelease_updates
                        && !matches!(
                            self.updater.ui_state(),
                            UpdateUiState::Installing { .. } | UpdateUiState::ReadyToRestart { .. }
                        )
                    {
                        self.last_include_prerelease = self.state.config.include_prerelease_updates;
                        self.updater = EguiAutoUpdater::new(build_update_config(
                            &self.state.config,
                            self.state.storage.as_ref(),
                        ));
                    }
                }
                AppAction::SaveFilterHistory => {
                    if let Some(storage) = &self.state.storage {
                        let _ = storage.save_filter_history(&self.state.filter_history);
                    }
                }
                AppAction::ExplainPlan { sql } => {
                    self.state.busy = true;
                    self.worker.send(DbCommand::ExplainPlan { sql });
                }
                AppAction::ExportTableSpecs { targets, format } => {
                    self.state.busy = true;
                    self.state.status_notice = Some(format!(
                        "テーブル仕様書 ({} 件) の定義情報を取得中...",
                        targets.len()
                    ));
                    self.worker
                        .send(DbCommand::LoadTableSpecs { targets, format });
                }
                AppAction::LoadCompletionColumns { owner, table_name } => {
                    self.worker
                        .send(DbCommand::LoadCompletionColumns { owner, table_name });
                }
                AppAction::LoadDbInfo => {
                    if let Some(prof) = &self.state.active_profile {
                        self.state.db_info_loading = true;
                        self.worker.send(DbCommand::LoadDbInfo {
                            db_type: prof.db_type,
                        });
                    }
                }
                AppAction::RefreshSqlLib => {
                    if let Some(storage) = &self.state.storage {
                        let dir = storage.sql_lib_dir();
                        let _ = fs::create_dir_all(&dir);
                        self.state.sql_lib_nodes = scan_sql_lib_dir(&dir);
                        self.state.status_notice =
                            Some("SQL ライブラリを再読込しました。".to_string());
                    }
                }
                AppAction::OpenSqlLibDir => {
                    if let Some(storage) = &self.state.storage {
                        let dir = storage.sql_lib_dir();
                        let _ = fs::create_dir_all(&dir);
                        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                    }
                }
                AppAction::ClearQueryHistory => {
                    self.state.query_history.clear();
                    if let Some(storage) = &self.state.storage {
                        let _ = clear_query_history_sqlite(&storage.query_history_db());
                    }
                    self.state.status_notice = Some("SQL 実行履歴をクリアしました。".to_string());
                }
                AppAction::DbGrep { owner, keyword } => {
                    self.state.busy = true;
                    self.worker.send(DbCommand::DbGrep { owner, keyword });
                }
                AppAction::ReloadThemes => {
                    if let Some(storage) = &self.state.storage {
                        self.state.available_themes = storage.list_theme_names();
                        self.state.custom_theme =
                            storage.load_custom_theme(&self.state.config.theme_name);
                    }
                }
                AppAction::GenerateSampleTheme => {
                    if let Some(storage) = &self.state.storage {
                        match storage.save_sample_theme() {
                            Ok(path) => {
                                self.state.available_themes = storage.list_theme_names();
                                self.state.config.theme_name = "nord_sample".to_string();
                                self.state.custom_theme =
                                    storage.load_custom_theme(&self.state.config.theme_name);
                                self.state.status_notice = Some(format!(
                                    "サンプルテーマを生成しました: {}",
                                    path.display()
                                ));
                            }
                            Err(e) => {
                                self.state.status_notice =
                                    Some(format!("サンプルテーマの生成に失敗しました: {e}"));
                            }
                        }
                    }
                }
                AppAction::CheckForUpdates => {
                    if self.last_include_prerelease != self.state.config.include_prerelease_updates
                        && !matches!(
                            self.updater.ui_state(),
                            UpdateUiState::Installing { .. } | UpdateUiState::ReadyToRestart { .. }
                        )
                    {
                        self.last_include_prerelease = self.state.config.include_prerelease_updates;
                        self.updater = EguiAutoUpdater::new(build_update_config(
                            &self.state.config,
                            self.state.storage.as_ref(),
                        ));
                    }
                    self.updater.check_in_background(ctx.clone(), true);
                }
                AppAction::RestartAfterUpdate => {
                    self.worker.send(DbCommand::Disconnect);
                    if let Some(storage) = &self.state.storage {
                        let _ = storage.save_window_state(&self.state.window_state);
                        let _ = storage.save_config(&self.state.config);
                        let _ = storage.save_filter_history(&self.state.filter_history);
                    }
                    restart_process();
                }
                AppAction::ConfirmExitClose => {
                    self.state.allow_force_exit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}

impl eframe::App for QuQuApp {
    /// 毎フレーム（イベント駆動）で DB イベント処理・終了ガード・UI 描画を実行する。
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.process_db_events(ctx);

        let cur_theme_key = (
            self.state.config.dark_mode,
            self.state.config.theme_name.clone(),
        );
        if self.last_theme_key != cur_theme_key {
            self.last_theme_key = cur_theme_key;
            if let Some(storage) = &self.state.storage {
                self.state.custom_theme = storage.load_custom_theme(&self.state.config.theme_name);
            }
            AppTheme::resolve(
                self.state.config.dark_mode,
                self.state.custom_theme.as_ref(),
            )
            .apply_to_ctx(ctx);
        }

        // 現在のウィンドウサイズ・座標・最大化状態を WindowState へ同期する
        let (inner_rect, outer_rect, maximized, minimized, monitor_size) = ctx.input(|i| {
            let vp = i.viewport();
            (
                vp.inner_rect,
                vp.outer_rect,
                vp.maximized.unwrap_or(false),
                vp.minimized.unwrap_or(false),
                vp.monitor_size,
            )
        });

        // 起動直後にモニタ解像度に対する画面外脱出ガードを 1 回だけ適用する。
        // マルチモニタ環境で外部ディスプレイを外した後などにウィンドウが画面外へ消えるのを防ぐ。
        if !self.position_guard_checked
            && let Some(ms) = monitor_size
        {
            self.position_guard_checked = true;
            if !maximized
                && let Some(orig) = outer_rect
                && let Some((sx, sy)) = self
                    .state
                    .window_state
                    .sanitized_position(Some((ms.x, ms.y)))
                && ((orig.min.x - sx).abs() > 2.0 || (orig.min.y - sy).abs() > 2.0)
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(sx, sy)));
            }
        }

        if !minimized {
            self.state.window_state.maximized = maximized;
            if !maximized {
                if let Some(rect) = inner_rect {
                    let w = rect.width();
                    let h = rect.height();
                    if w >= 200.0 && h >= 200.0 {
                        self.state.window_state.width = w;
                        self.state.window_state.height = h;
                    }
                }
                if let Some(rect) = outer_rect
                    && rect.min.x.is_finite()
                    && rect.min.y.is_finite()
                    && (-4000.0..=16000.0).contains(&rect.min.x)
                    && (-2000.0..=8000.0).contains(&rect.min.y)
                {
                    self.state.window_state.x = Some(rect.min.x);
                    self.state.window_state.y = Some(rect.min.y);
                }
            }
        }

        // 未コミット変更または未保存 SQL タブがある状態でのウィンドウ終了をガードする。
        // close_requested() 検知時に即座に CancelClose を返して確認モーダルを表示し、
        // ユーザーが「破棄して終了」を承認した場合のみ allow_force_exit = true として再クローズを許可する。
        if ctx.input(|i| i.viewport().close_requested())
            && !self.state.allow_force_exit
            && self.state.has_unsaved_work()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            open_exit_confirm(&mut self.state);
        }

        let theme = AppTheme::resolve(
            self.state.config.dark_mode,
            self.state.custom_theme.as_ref(),
        );
        let actions = render_main_ui(ui, &mut self.state, &theme, &self.updater);
        if !actions.is_empty() {
            self.dispatch_actions(ctx, actions);
        }

        ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.state.window_title()));
    }

    /// アプリ終了時にウィンドウサイズ・ペイン分割比・設定・抽出履歴を保存する。
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(storage) = &self.state.storage {
            let _ = storage.save_window_state(&self.state.window_state);
            let _ = storage.save_config(&self.state.config);
            let _ = storage.save_filter_history(&self.state.filter_history);
        }
    }
}

/// Windows システム標準の日本語フォントを優先順で探索し `egui` へ登録する。
///
/// 視認性の高いユニバーサルデザインフォント（BIZ-UDGothic）を最優先し、
/// 見つからない場合はメイリオ・游ゴシック・MS ゴシックへフォールバックする。
/// `Proportional` は先頭挿入、`Monospace` は末尾フォールバック追加とすることで
/// 等幅英数字の見やすさを維持しつつ日本語の豆腐（□）化を防ぐ。
fn setup_japanese_fonts(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\BIZ-UDGothicR.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\msgothic.ttc",
    ];

    for path in candidates {
        if Path::new(path).is_file()
            && let Ok(bytes) = fs::read(path)
        {
            let mut fonts = FontDefinitions::default();
            fonts.font_data.insert(
                "jp_system".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );

            if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                fam.insert(0, "jp_system".to_owned());
            }
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                fam.push("jp_system".to_owned());
            }
            ctx.set_fonts(fonts);
            break;
        }
    }
}

/// SQL 実行履歴データベース（`query_history.sqlite`）を開いてテーブルを初期化する。
fn open_history_db(path: &Path) -> Result<rusqlite::Connection> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let conn = rusqlite::Connection::open(path)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS query_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            executed_at TEXT NOT NULL,
            target TEXT NOT NULL,
            sql TEXT NOT NULL,
            summary TEXT NOT NULL,
            is_error INTEGER NOT NULL,
            elapsed_ms INTEGER
        );",
    )?;
    Ok(conn)
}

/// `query_history.sqlite` から最新 500 件の実行履歴を読み込む。
fn load_query_history_from_sqlite(path: &Path) -> Vec<QueryHistoryEntry> {
    let Ok(conn) = open_history_db(path) else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, executed_at, target, sql, summary, is_error, elapsed_ms \
         FROM query_history ORDER BY id DESC LIMIT 500",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        let is_err: i64 = row.get(5)?;
        let elapsed: Option<i64> = row.get(6)?;
        Ok(QueryHistoryEntry {
            id: row.get(0)?,
            executed_at: row.get(1)?,
            target: row.get(2)?,
            sql: row.get(3)?,
            summary: row.get(4)?,
            is_error: is_err != 0,
            elapsed_ms: elapsed.map(|v| v.max(0) as u64),
        })
    }) else {
        return Vec::new();
    };
    rows.filter_map(std::result::Result::ok).collect()
}

/// `query_history.sqlite` へ実行履歴を 1 件追記し、割り当てられた ID を返す。
fn insert_query_history_sqlite(
    path: &Path,
    executed_at: &str,
    target: &str,
    sql: &str,
    summary: &str,
    is_error: bool,
    elapsed_ms: Option<u64>,
) -> Result<i64> {
    let conn = open_history_db(path)?;
    conn.execute(
        "INSERT INTO query_history (executed_at, target, sql, summary, is_error, elapsed_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            executed_at,
            target,
            sql,
            summary,
            if is_error { 1i64 } else { 0i64 },
            elapsed_ms.map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// `query_history.sqlite` の全履歴を削除する。
fn clear_query_history_sqlite(path: &Path) -> Result<()> {
    let conn = open_history_db(path)?;
    conn.execute("DELETE FROM query_history", [])?;
    Ok(())
}

/// アプリケーション起動エントリポイント（描画バックエンド: `glow`）。
fn main() -> eframe::Result<()> {
    let initial_ws = StoragePaths::resolve()
        .map(|s| s.load_window_state())
        .unwrap_or_default();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("QuQuSQL")
        .with_inner_size([initial_ws.width.max(860.0), initial_ws.height.max(560.0)])
        .with_min_inner_size([860.0, 560.0])
        .with_maximized(initial_ws.maximized);

    if let Some((x, y)) = initial_ws.sanitized_position(None) {
        viewport = viewport.with_position([x, y]);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "QuQuSQL",
        native_options,
        Box::new(|cc| Ok(Box::new(QuQuApp::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ququ_core::EnvironmentTier;

    #[test]
    fn query_history_sqlite_records_and_loads_newest_first() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_dir = std::env::temp_dir().join(format!(
            "ququsql_history_test_{}_{}",
            std::process::id(),
            nanos
        ));
        let db_path = temp_dir.join("query_history.sqlite");

        // open_history_db で親ディレクトリとテーブルが初期化される
        let conn = open_history_db(&db_path).expect("履歴 DB 初期化に成功すること");
        drop(conn);

        let id1 = insert_query_history_sqlite(
            &db_path,
            "2026/12/10 10:00:00",
            ":memory:",
            "SELECT 1",
            "1 件選択されました (5 msec.)",
            false,
            Some(5),
        )
        .expect("1件目の履歴登録に成功すること");

        let id2 = insert_query_history_sqlite(
            &db_path,
            "2026/12/10 10:01:00",
            ":memory:",
            "SELECT * FROM missing_tbl",
            "Error: no such table: missing_tbl",
            true,
            None,
        )
        .expect("2件目の履歴登録に成功すること");

        assert!(id2 > id1);

        let entries = load_query_history_from_sqlite(&db_path);
        assert_eq!(entries.len(), 2);

        // 新しい順（id DESC）で取得され、is_error / elapsed_ms が保持されること
        assert_eq!(entries[0].id, id2);
        assert_eq!(entries[0].sql, "SELECT * FROM missing_tbl");
        assert!(entries[0].is_error);
        assert_eq!(entries[0].elapsed_ms, None);

        assert_eq!(entries[1].id, id1);
        assert_eq!(entries[1].sql, "SELECT 1");
        assert!(!entries[1].is_error);
        assert_eq!(entries[1].elapsed_ms, Some(5));

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn unified_db_factory_connects_sqlite_and_rejects_unimplemented_db_types() {
        let factory = UnifiedDbFactory;
        let creds = ConnectCredentials::default();

        let mut sqlite_prof =
            ConnectionProfile::new_template(EnvironmentTier::Local, DbType::Sqlite);
        sqlite_prof.file_path = ":memory:".to_string();
        let sess = factory
            .connect(&sqlite_prof, &creds, None)
            .expect("SQLite :memory: 接続に成功すること");
        assert!(!sess.db_info().is_empty());

        for db_type in [DbType::Postgres, DbType::Mysql, DbType::Mssql] {
            let prof = ConnectionProfile::new_template(EnvironmentTier::Development, db_type);
            let err = match factory.connect(&prof, &creds, None) {
                Ok(_) => panic!("{} は未実装エラーになるはず", db_type.label()),
                Err(e) => e,
            };
            let msg = err.to_string();
            assert!(
                msg.contains("将来のフェーズで実装予定"),
                "{} のエラーメッセージが想定外: {msg}",
                db_type.label()
            );
        }
    }
}
