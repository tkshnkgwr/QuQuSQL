//! バックグラウンドスレッドで DB 接続を所有し、非同期的にコマンドを処理するワーカーモジュール。

use crate::session::{DbSession, DbSessionFactory};
use crossbeam_channel::{Receiver, Sender, unbounded};
use ququ_core::{
    ColumnDetail, ConnectCredentials, ConnectionProfile, ConstraintDetail, DbGrepHit,
    DbInfoSection, DbInfoSnapshot, DbType, IndexDetail, ObjectDetailTab, ObjectType,
    PrivilegeDetail, QueryOutcome, ResultSet, SchemaObject, SpecExportFormat, TableSpec,
    TriggerDetail,
};
use ququ_sql::{StatementKind, analyze_statement};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

/// UI スレッドから DB ワーカーへ送信する処理要求コマンド。
pub enum DbCommand {
    /// 指定したプロファイルと認証情報で DB へ接続する
    Connect {
        /// 接続プロファイル
        profile: ConnectionProfile,
        /// パスワードを含む一時認証情報
        credentials: ConnectCredentials,
        /// `tnsnames.ora` の探索パス上書き指定
        tns_admin_override: Option<String>,
    },
    /// 現在の接続を切断する
    Disconnect,
    /// 1 文の SQL を実行する
    ExecuteSql {
        /// 実行する SQL 文
        sql: String,
        /// SELECT 時の初期フェッチ上限行数
        fetch_limit: usize,
        /// 更新系（DML / DDL / COMMIT）実行を許可するか
        allow_write: bool,
    },
    /// 複数文の SQL スクリプトを先頭から順次一括実行する
    ExecuteScript {
        /// 実行する SQL 文一覧
        statements: Vec<String>,
        /// SELECT 時の初期フェッチ上限行数
        fetch_limit: usize,
        /// 更新系（DML / DDL / COMMIT）実行を許可するか
        allow_write: bool,
        /// エラー発生時に後続文の実行を中断するか
        stop_on_error: bool,
    },
    /// 結果セットの続きを追加フェッチする
    FetchMore {
        /// 元の SELECT 文
        sql: String,
        /// 取得済み行数オフセット
        offset: usize,
        /// 追加取得する最大行数（0 なら全件）
        limit: usize,
    },
    /// 明示的コミットを実行する
    Commit,
    /// 明示的ロールバックを実行する
    Rollback,
    /// スキーマ（owner）一覧を取得する
    LoadOwners,
    /// 指定スキーマ・種別のオブジェクト一覧を取得する
    LoadObjects {
        /// スキーマ名
        owner: String,
        /// オブジェクト種別
        object_type: ObjectType,
    },
    /// 指定テーブル・ビューのカラム詳細一覧を取得する
    LoadColumns {
        /// スキーマ名
        owner: String,
        /// テーブルまたはビュー名
        table_name: String,
    },
    /// 指定オブジェクトの DDL 文を取得する（エディタ貼り付け用）
    LoadDdl {
        /// スキーマ名
        owner: String,
        /// オブジェクト種別
        object_type: ObjectType,
        /// オブジェクト名
        name: String,
    },
    /// オブジェクト詳細ペインの指定タブ（Index / Constraint / R_Constraint / Trigger / Privilege / DDL）を取得する
    LoadObjectDetail {
        /// スキーマ名
        owner: String,
        /// オブジェクト種別
        object_type: ObjectType,
        /// オブジェクト名
        name: String,
        /// 取得対象のタブ種別
        tab: ObjectDetailTab,
    },
    /// OSqlGrid 直接編集向けにテーブルデータと ROWID を読み込む
    LoadTableForEdit {
        /// スキーマ名
        owner: String,
        /// テーブル名
        table_name: String,
        /// WHERE 句
        where_clause: String,
        /// ORDER BY 句
        order_by: String,
        /// 取得上限件数（0 で全件）
        fetch_limit: usize,
    },
    /// OSqlGrid で編集した差分 DML を SAVEPOINT 保護下で適用する
    ApplyGridDml {
        /// 適用するパラメータ化 DML 群
        dmls: Vec<ququ_core::ParameterizedDml>,
        /// 書き込み許可フラグ（読み取り専用セッション時は `false`）
        allow_write: bool,
    },
    /// 指定 SQL の実行計画（Explain Plan）を取得する
    ExplainPlan {
        /// 解析対象の SQL 文
        sql: String,
    },
    /// テーブル仕様書出力向けに複数テーブルの定義情報を一括取得する
    LoadTableSpecs {
        /// `(owner, table_name, comments)` 一覧
        targets: Vec<(String, String, String)>,
        /// 出力フォーマット種別
        format: SpecExportFormat,
    },
    /// コード補完（`alias.` カラム候補）向けに指定テーブルのカラム一覧を取得する
    LoadCompletionColumns {
        /// スキーマ名
        owner: String,
        /// テーブル名
        table_name: String,
    },
    /// DB 内 Grep（ソース・テーブル/カラム名・コメント横断検索）を実行する
    DbGrep {
        /// 検索対象スキーマ名（空なら全可視スキーマ）
        owner: String,
        /// 検索キーワード
        keyword: String,
    },
    /// 接続中データベースの詳細情報（バージョン・文字コード・メモリ・表領域・セッション等）を収集する
    LoadDbInfo {
        /// 接続中 DBMS 種別
        db_type: DbType,
    },
    /// ワーカースレッドを終了する
    Shutdown,
}

/// DB ワーカーから UI スレッドへ返却する実行結果イベント。
#[derive(Debug, Clone)]
pub enum DbEvent {
    /// DB 接続完了
    Connected {
        /// 接続したプロファイル ID
        profile_id: String,
        /// 接続先表示情報
        db_info: String,
    },
    /// DB 切断完了
    Disconnected,
    /// SQL 実行完了
    QueryFinished {
        /// 実行した SQL 文
        sql: String,
        /// 実行結果（行セット / 影響行数 / メッセージ）
        outcome: QueryOutcome,
        /// DDL 文を実行したかどうか（サイドバー自動再読込判定用）
        is_ddl: bool,
        /// 未コミット変更が残っているか
        has_uncommitted: bool,
        /// 未コミット操作件数
        uncommitted_count: usize,
    },
    /// 複数文スクリプトの一括実行完了
    ScriptFinished {
        /// 成功した文数
        succeeded_count: usize,
        /// 失敗した文数
        failed_count: usize,
        /// 実行対象の総文数
        total_count: usize,
        /// DDL 文が含まれていたか
        has_ddl: bool,
        /// 未コミット変更が残っているか
        has_uncommitted: bool,
        /// 未コミット操作件数
        uncommitted_count: usize,
    },
    /// 追加フェッチ完了
    FetchedMore {
        /// 追加取得した結果セット
        result: ResultSet,
    },
    /// コミット完了
    CommitFinished,
    /// ロールバック完了
    RollbackFinished,
    /// スキーマ一覧取得完了
    OwnersLoaded(Vec<String>),
    /// オブジェクト一覧取得完了
    ObjectsLoaded {
        /// スキーマ名
        owner: String,
        /// オブジェクト種別
        object_type: ObjectType,
        /// 取得したオブジェクト一覧
        objects: Vec<SchemaObject>,
    },
    /// カラム詳細取得完了
    ColumnsLoaded {
        /// スキーマ名
        owner: String,
        /// テーブル名
        table_name: String,
        /// 取得したカラム詳細一覧
        columns: Vec<ColumnDetail>,
    },
    /// DDL 取得完了（エディタ貼り付け用）
    DdlLoaded {
        /// 対象オブジェクト名
        name: String,
        /// 取得した DDL 文字列
        ddl: String,
    },
    /// インデックス詳細取得完了
    IndexesLoaded {
        /// スキーマ名
        owner: String,
        /// テーブル名
        table_name: String,
        /// インデックス一覧
        indexes: Vec<IndexDetail>,
    },
    /// 制約詳細取得完了（通常制約 / 被参照制約共通）
    ConstraintsLoaded {
        /// スキーマ名
        owner: String,
        /// テーブル名
        table_name: String,
        /// 被参照制約（`R_Constraint`）かどうか
        is_referencing: bool,
        /// 制約一覧
        constraints: Vec<ConstraintDetail>,
    },
    /// トリガ詳細取得完了
    TriggersLoaded {
        /// スキーマ名
        owner: String,
        /// テーブル名
        table_name: String,
        /// トリガ一覧
        triggers: Vec<TriggerDetail>,
    },
    /// 権限詳細取得完了
    PrivilegesLoaded {
        /// スキーマ名
        owner: String,
        /// オブジェクト名
        table_name: String,
        /// 権限一覧
        privileges: Vec<PrivilegeDetail>,
    },
    /// オブジェクト詳細ペイン向け DDL 取得完了
    DetailDdlLoaded {
        /// スキーマ名
        owner: String,
        /// オブジェクト名
        name: String,
        /// 取得した DDL 文字列
        ddl: String,
    },
    /// OSqlGrid 編集対象テーブルの読み込み完了
    EditableTableLoaded {
        /// 読み込んだテーブルデータと行キー
        table: ququ_core::EditableTableData,
    },
    /// OSqlGrid 変更差分の DB 反映完了
    GridApplyFinished {
        /// DB に反映された合計行数
        applied_rows: usize,
        /// 実行した DML 文数
        statement_count: usize,
        /// 未コミット変更が残っているか
        has_uncommitted: bool,
        /// 未コミット操作件数
        uncommitted_count: usize,
    },
    /// 実行計画（Explain Plan）取得完了
    ExplainPlanLoaded {
        /// 対象 SQL 文
        sql: String,
        /// 整形済み実行計画テキスト
        plan: String,
    },
    /// テーブル仕様書向け定義情報の一括取得完了
    TableSpecsLoaded {
        /// 取得したテーブル仕様書一覧
        specs: Vec<TableSpec>,
        /// 出力フォーマット種別
        format: SpecExportFormat,
    },
    /// コード補完向けカラム一覧取得完了
    CompletionColumnsLoaded {
        /// テーブル名
        table_name: String,
        /// カラム一覧
        columns: Vec<ColumnDetail>,
    },
    /// DB 内 Grep 完了
    DbGrepFinished {
        /// 検索キーワード
        keyword: String,
        /// ヒット一覧
        hits: Vec<DbGrepHit>,
    },
    /// データベース詳細情報の収集完了
    DbInfoLoaded(DbInfoSnapshot),
    /// DB 操作中のエラー通知
    Error {
        /// エラー発生元の処理コンテキスト
        context: String,
        /// エラーメッセージ詳細
        message: String,
    },
}

/// ドライバ固有のキャンセルフックをスレッド間で共有するための型エイリアス。
type CancelHookSlot = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

/// UI スレッドとは独立した専用ワーカースレッドで `DbSession` を所有・実行する管理構造体。
///
/// コマンド送信・イベント受信にはノンブロッキングな MPSC チャネルを用い、
/// 結果到着時には `repaint_callback` を通じて UI スレッドの再描画を即時トリガします。
pub struct DbWorker {
    /// UI スレッドからワーカーへのコマンド送信端
    cmd_tx: Sender<DbCommand>,
    /// ワーカーから UI スレッドへのイベント受信端
    event_rx: Receiver<DbEvent>,
    /// フェッチループやスクリプト反復で参照する共有キャンセルフラグ
    cancel_flag: Arc<AtomicBool>,
    /// ドライバ固有のブロッキング中断フック（接続中のみ設定）
    cancel_hook: CancelHookSlot,
    /// バックグラウンドワーカースレッドの結合ハンドル
    handle: Option<JoinHandle<()>>,
}

impl DbWorker {
    /// 専用ワーカースレッドを起動し、イベント通知時に `repaint_callback` を呼び出す。
    pub fn spawn(
        factory: Arc<dyn DbSessionFactory>,
        repaint_callback: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<DbCommand>();
        let (event_tx, event_rx) = unbounded::<DbEvent>();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_hook: CancelHookSlot = Arc::new(Mutex::new(None));

        let flag_for_thread = cancel_flag.clone();
        let hook_for_thread = cancel_hook.clone();
        let handle = thread::Builder::new()
            .name("ququ-db-worker".to_string())
            .spawn(move || {
                worker_loop(
                    factory,
                    cmd_rx,
                    event_tx,
                    repaint_callback,
                    flag_for_thread,
                    hook_for_thread,
                );
            })
            .expect("ququ-db-worker スレッドの起動に失敗しました");

        Self {
            cmd_tx,
            event_rx,
            cancel_flag,
            cancel_hook,
            handle: Some(handle),
        }
    }

    /// コマンドを非同期キューへ送信する。
    pub fn send(&self, cmd: DbCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    /// 現在実行中のクエリ／フェッチ／スクリプト実行へ途中キャンセル要求を送る。
    ///
    /// 共有 `cancel_flag` を立ててループを停止させるとともに、
    /// ドライバ固有の `cancel_hook`（例: SQLite `InterruptHandle::interrupt`）が登録されていれば即座に呼び出します。
    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        if let Ok(guard) = self.cancel_hook.lock()
            && let Some(hook) = guard.as_ref()
        {
            hook();
        }
    }

    /// 完了したイベントをノンブロッキングで 1 件取り出す。
    pub fn try_recv(&self) -> Option<DbEvent> {
        self.event_rx.try_recv().ok()
    }
}

impl Drop for DbWorker {
    fn drop(&mut self) {
        self.cancel();
        let _ = self.cmd_tx.send(DbCommand::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// イベントを送信し、UI の再描画を即座に要求する。
fn send_event(tx: &Sender<DbEvent>, repaint: &dyn Fn(), event: DbEvent) {
    let _ = tx.send(event);
    repaint();
}

/// ワーカースレッドのメインイベントループ。
///
/// 接続ライフサイクル（`Connect` / `Disconnect`）とキャンセルフラグの初期化を管理しつつ、
/// 各 `DbCommand` を同期 `DbSession` メソッドへ委譲して結果を `DbEvent` として返却する。
fn worker_loop(
    factory: Arc<dyn DbSessionFactory>,
    cmd_rx: Receiver<DbCommand>,
    event_tx: Sender<DbEvent>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    cancel_flag: Arc<AtomicBool>,
    cancel_hook: CancelHookSlot,
) {
    let mut session: Option<Box<dyn DbSession>> = None;

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            DbCommand::Shutdown => break,
            DbCommand::Connect {
                profile,
                credentials,
                tns_admin_override,
            } => {
                // 新規接続前に旧セッションの割り込みフックと接続本体を確実に解放する
                if let Ok(mut guard) = cancel_hook.lock() {
                    *guard = None;
                }
                session = None;
                match factory.connect(&profile, &credentials, tns_admin_override.as_deref()) {
                    Ok(mut s) => {
                        s.set_cancel_flag(cancel_flag.clone());
                        if let Ok(mut guard) = cancel_hook.lock() {
                            *guard = s.cancel_handle();
                        }
                        let db_info = s.db_info();
                        session = Some(s);
                        send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::Connected {
                                profile_id: profile.id,
                                db_info,
                            },
                        );
                    }
                    Err(e) => {
                        send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::Error {
                                context: "接続エラー".to_string(),
                                message: format!("{e:#}"),
                            },
                        );
                    }
                }
            }
            DbCommand::Disconnect => {
                if let Ok(mut guard) = cancel_hook.lock() {
                    *guard = None;
                }
                session = None;
                send_event(&event_tx, repaint.as_ref(), DbEvent::Disconnected);
            }
            DbCommand::ExecuteSql {
                sql,
                fetch_limit,
                allow_write,
            } => {
                cancel_flag.store(false, Ordering::SeqCst);
                let Some(sess) = session.as_mut() else {
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "SQL実行".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
                    continue;
                };

                let _ = run_single_sql(
                    sess.as_mut(),
                    sql,
                    fetch_limit,
                    allow_write,
                    &event_tx,
                    repaint.as_ref(),
                );
            }
            DbCommand::ExecuteScript {
                statements,
                fetch_limit,
                allow_write,
                stop_on_error,
            } => {
                cancel_flag.store(false, Ordering::SeqCst);
                let Some(sess) = session.as_mut() else {
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "スクリプト実行".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
                    continue;
                };

                let total_count = statements.len();
                let mut succeeded_count = 0usize;
                let mut failed_count = 0usize;
                let mut has_ddl = false;

                for sql in statements {
                    if cancel_flag.load(Ordering::SeqCst) {
                        send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::Error {
                                context: "スクリプト実行".to_string(),
                                message: "ユーザー操作によりスクリプト実行がキャンセルされました。"
                                    .to_string(),
                            },
                        );
                        failed_count += 1;
                        break;
                    }
                    match run_single_sql(
                        sess.as_mut(),
                        sql,
                        fetch_limit,
                        allow_write,
                        &event_tx,
                        repaint.as_ref(),
                    ) {
                        Ok(is_ddl) => {
                            succeeded_count += 1;
                            if is_ddl {
                                has_ddl = true;
                            }
                        }
                        Err(()) => {
                            failed_count += 1;
                            if stop_on_error || cancel_flag.load(Ordering::SeqCst) {
                                break;
                            }
                        }
                    }
                }

                send_event(
                    &event_tx,
                    repaint.as_ref(),
                    DbEvent::ScriptFinished {
                        succeeded_count,
                        failed_count,
                        total_count,
                        has_ddl,
                        has_uncommitted: sess.has_uncommitted_changes(),
                        uncommitted_count: sess.uncommitted_count(),
                    },
                );
            }
            DbCommand::FetchMore { sql, offset, limit } => {
                cancel_flag.store(false, Ordering::SeqCst);
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                match sess.fetch_more(&sql, offset, limit) {
                    Ok(result) => {
                        send_event(&event_tx, repaint.as_ref(), DbEvent::FetchedMore { result })
                    }
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "追加フェッチ".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::Commit => {
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                match sess.commit() {
                    Ok(()) => send_event(&event_tx, repaint.as_ref(), DbEvent::CommitFinished),
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "コミット".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::Rollback => {
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                match sess.rollback() {
                    Ok(()) => send_event(&event_tx, repaint.as_ref(), DbEvent::RollbackFinished),
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "ロールバック".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::LoadOwners => {
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                match sess.list_owners() {
                    Ok(owners) => {
                        send_event(&event_tx, repaint.as_ref(), DbEvent::OwnersLoaded(owners))
                    }
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "スキーマ一覧取得".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::LoadObjects { owner, object_type } => {
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                match sess.list_objects(&owner, &object_type) {
                    Ok(objects) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::ObjectsLoaded {
                            owner,
                            object_type,
                            objects,
                        },
                    ),
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "オブジェクト一覧取得".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::LoadColumns { owner, table_name } => {
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                match sess.list_columns(&owner, &table_name) {
                    Ok(columns) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::ColumnsLoaded {
                            owner,
                            table_name,
                            columns,
                        },
                    ),
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "カラム情報取得".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::LoadDdl {
                owner,
                object_type,
                name,
            } => {
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                match sess.get_ddl(&owner, &object_type, &name) {
                    Ok(ddl) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::DdlLoaded { name, ddl },
                    ),
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "DDL取得".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::LoadObjectDetail {
                owner,
                object_type,
                name,
                tab,
            } => {
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                match tab {
                    ObjectDetailTab::Column => match sess.list_columns(&owner, &name) {
                        Ok(columns) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::ColumnsLoaded {
                                owner,
                                table_name: name,
                                columns,
                            },
                        ),
                        Err(e) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::Error {
                                context: "カラム情報取得".to_string(),
                                message: format!("{e:#}"),
                            },
                        ),
                    },
                    ObjectDetailTab::Index => match sess.list_indexes(&owner, &name) {
                        Ok(indexes) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::IndexesLoaded {
                                owner,
                                table_name: name,
                                indexes,
                            },
                        ),
                        Err(e) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::Error {
                                context: "インデックス情報取得".to_string(),
                                message: format!("{e:#}"),
                            },
                        ),
                    },
                    ObjectDetailTab::Constraint => match sess.list_constraints(&owner, &name) {
                        Ok(constraints) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::ConstraintsLoaded {
                                owner,
                                table_name: name,
                                is_referencing: false,
                                constraints,
                            },
                        ),
                        Err(e) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::Error {
                                context: "制約情報取得".to_string(),
                                message: format!("{e:#}"),
                            },
                        ),
                    },
                    ObjectDetailTab::RConstraint => {
                        match sess.list_referencing_constraints(&owner, &name) {
                            Ok(constraints) => send_event(
                                &event_tx,
                                repaint.as_ref(),
                                DbEvent::ConstraintsLoaded {
                                    owner,
                                    table_name: name,
                                    is_referencing: true,
                                    constraints,
                                },
                            ),
                            Err(e) => send_event(
                                &event_tx,
                                repaint.as_ref(),
                                DbEvent::Error {
                                    context: "被参照制約情報取得".to_string(),
                                    message: format!("{e:#}"),
                                },
                            ),
                        }
                    }
                    ObjectDetailTab::Trigger => match sess.list_triggers(&owner, &name) {
                        Ok(triggers) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::TriggersLoaded {
                                owner,
                                table_name: name,
                                triggers,
                            },
                        ),
                        Err(e) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::Error {
                                context: "トリガ情報取得".to_string(),
                                message: format!("{e:#}"),
                            },
                        ),
                    },
                    ObjectDetailTab::Privilege => match sess.list_privileges(&owner, &name) {
                        Ok(privileges) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::PrivilegesLoaded {
                                owner,
                                table_name: name,
                                privileges,
                            },
                        ),
                        Err(e) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::Error {
                                context: "権限情報取得".to_string(),
                                message: format!("{e:#}"),
                            },
                        ),
                    },
                    ObjectDetailTab::Ddl => match sess.get_ddl(&owner, &object_type, &name) {
                        Ok(ddl) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::DetailDdlLoaded { owner, name, ddl },
                        ),
                        Err(e) => send_event(
                            &event_tx,
                            repaint.as_ref(),
                            DbEvent::Error {
                                context: "DDL取得".to_string(),
                                message: format!("{e:#}"),
                            },
                        ),
                    },
                }
            }
            DbCommand::LoadTableForEdit {
                owner,
                table_name,
                where_clause,
                order_by,
                fetch_limit,
            } => {
                cancel_flag.store(false, Ordering::SeqCst);
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                match sess.load_table_for_edit(
                    &owner,
                    &table_name,
                    &where_clause,
                    &order_by,
                    fetch_limit,
                ) {
                    Ok(table) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::EditableTableLoaded { table },
                    ),
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "テーブル読込".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::ApplyGridDml { dmls, allow_write } => {
                if !allow_write {
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "グリッド反映".to_string(),
                            message: "読み取り専用セッションのため、データの変更適用はブロックされました。"
                                .to_string(),
                        },
                    );
                    continue;
                }
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                let statement_count = dmls.len();
                match sess.apply_dml_batch(&dmls) {
                    Ok(applied_rows) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::GridApplyFinished {
                            applied_rows,
                            statement_count,
                            has_uncommitted: sess.has_uncommitted_changes(),
                            uncommitted_count: sess.uncommitted_count(),
                        },
                    ),
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "グリッド反映".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::ExplainPlan { sql } => {
                cancel_flag.store(false, Ordering::SeqCst);
                let Some(sess) = session.as_mut() else {
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "実行計画".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
                    continue;
                };
                match sess.explain_plan(&sql) {
                    Ok(plan) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::ExplainPlanLoaded { sql, plan },
                    ),
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "実行計画取得".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::LoadTableSpecs { targets, format } => {
                cancel_flag.store(false, Ordering::SeqCst);
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                let mut specs = Vec::with_capacity(targets.len());
                for (owner, name, comments) in targets {
                    if cancel_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    let columns = sess.list_columns(&owner, &name).unwrap_or_default();
                    let indexes = sess.list_indexes(&owner, &name).unwrap_or_default();
                    let constraints = sess.list_constraints(&owner, &name).unwrap_or_default();
                    specs.push(TableSpec {
                        owner,
                        name,
                        comments,
                        columns,
                        indexes,
                        constraints,
                    });
                }
                send_event(
                    &event_tx,
                    repaint.as_ref(),
                    DbEvent::TableSpecsLoaded { specs, format },
                );
            }
            DbCommand::LoadCompletionColumns { owner, table_name } => {
                let Some(sess) = session.as_mut() else {
                    continue;
                };
                if let Ok(columns) = sess.list_columns(&owner, &table_name) {
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::CompletionColumnsLoaded {
                            table_name,
                            columns,
                        },
                    );
                }
            }
            DbCommand::DbGrep { owner, keyword } => {
                cancel_flag.store(false, Ordering::SeqCst);
                let Some(sess) = session.as_mut() else {
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "DB内Grep".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
                    continue;
                };
                match sess.grep_database(&owner, &keyword) {
                    Ok(hits) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::DbGrepFinished { keyword, hits },
                    ),
                    Err(e) => send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "DB内Grep".to_string(),
                            message: format!("{e:#}"),
                        },
                    ),
                }
            }
            DbCommand::LoadDbInfo { db_type } => {
                let Some(sess) = session.as_mut() else {
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::DbInfoLoaded(DbInfoSnapshot::default()),
                    );
                    continue;
                };
                let snapshot = collect_db_info(sess.as_mut(), db_type);
                send_event(&event_tx, repaint.as_ref(), DbEvent::DbInfoLoaded(snapshot));
            }
        }
    }
}

/// 1 件の読み取り専用クエリを実行し、[`DbInfoSection`] へ変換する。
fn query_info_section(
    sess: &mut dyn DbSession,
    category_idx: usize,
    title: &str,
    sql: &str,
) -> DbInfoSection {
    match sess.execute_query(sql, 200) {
        Ok(rs) => {
            let columns: Vec<String> = rs.columns.iter().map(|c| c.name.to_string()).collect();
            let col_count = columns.len();
            let rows: Vec<Vec<String>> = if col_count > 0 {
                rs.cells
                    .chunks(col_count)
                    .take(rs.row_count)
                    .map(|chunk| chunk.iter().map(|v| v.display_str().into_owned()).collect())
                    .collect()
            } else {
                Vec::new()
            };
            DbInfoSection {
                category_idx,
                title: title.to_string(),
                columns,
                rows,
                error: None,
            }
        }
        Err(e) => DbInfoSection {
            category_idx,
            title: title.to_string(),
            columns: Vec::new(),
            rows: Vec::new(),
            error: Some(format!("{e:#}")),
        },
    }
}

/// 接続中セッションからデータベース詳細情報（バージョン・文字コード・メモリ・表領域・セッション等）を収集する。
fn collect_db_info(sess: &mut dyn DbSession, db_type: DbType) -> DbInfoSnapshot {
    let mut sections = Vec::new();
    match db_type {
        DbType::Oracle => {
            // 0. 概要・バージョン
            sections.push(query_info_section(
                sess,
                0,
                "バージョン (V$VERSION)",
                "SELECT BANNER FROM V$VERSION",
            ));
            let db_sec = query_info_section(
                sess,
                0,
                "データベース (V$DATABASE)",
                "SELECT NAME, OPEN_MODE, LOG_MODE, CREATED FROM V$DATABASE",
            );
            if db_sec.error.is_none() {
                sections.push(db_sec);
            } else {
                sections.push(query_info_section(
                    sess,
                    0,
                    "セッション環境 (USERENV)",
                    "SELECT SYS_CONTEXT('USERENV','DB_NAME') AS DB_NAME, SYS_CONTEXT('USERENV','INSTANCE_NAME') AS INSTANCE_NAME, SYS_CONTEXT('USERENV','SERVER_HOST') AS SERVER_HOST, SYS_CONTEXT('USERENV','CURRENT_SCHEMA') AS CURRENT_SCHEMA FROM DUAL",
                ));
            }

            // 1. 文字コード・ロケール
            sections.push(query_info_section(
                sess,
                1,
                "文字コード・ロケール (NLS_DATABASE_PARAMETERS)",
                "SELECT PARAMETER, VALUE FROM NLS_DATABASE_PARAMETERS WHERE PARAMETER IN ('NLS_CHARACTERSET','NLS_NCHAR_CHARACTERSET','NLS_LANGUAGE','NLS_TERRITORY','NLS_DATE_FORMAT','NLS_SORT') ORDER BY PARAMETER",
            ));

            // 2. メモリ情報
            sections.push(query_info_section(
                sess,
                2,
                "SGA (V$SGA)",
                "SELECT NAME, ROUND(VALUE / 1024 / 1024, 2) AS MB FROM V$SGA",
            ));
            sections.push(query_info_section(
                sess,
                2,
                "PGA (V$PGASTAT)",
                "SELECT NAME, ROUND(VALUE / 1024 / 1024, 2) AS MB FROM V$PGASTAT WHERE UNIT = 'bytes'",
            ));

            // 3. 表領域（DBA 権限があれば使用率込み、なければ USER_TABLESPACES へフォールバック）
            let dba_ts = query_info_section(
                sess,
                3,
                "表領域使用状況 (DBA_TABLESPACES)",
                "SELECT t.TABLESPACE_NAME, t.STATUS, t.CONTENTS, ROUND(NVL(d.TOTAL_MB,0), 1) AS TOTAL_MB, ROUND(NVL(d.TOTAL_MB,0) - NVL(f.FREE_MB,0), 1) AS USED_MB, ROUND(NVL(f.FREE_MB,0), 1) AS FREE_MB, CASE WHEN NVL(d.TOTAL_MB,0) > 0 THEN ROUND((NVL(d.TOTAL_MB,0) - NVL(f.FREE_MB,0)) / d.TOTAL_MB * 100, 1) ELSE 0 END AS USED_PCT FROM DBA_TABLESPACES t LEFT JOIN (SELECT TABLESPACE_NAME, SUM(BYTES)/1024/1024 AS TOTAL_MB FROM DBA_DATA_FILES GROUP BY TABLESPACE_NAME) d ON t.TABLESPACE_NAME = d.TABLESPACE_NAME LEFT JOIN (SELECT TABLESPACE_NAME, SUM(BYTES)/1024/1024 AS FREE_MB FROM DBA_FREE_SPACE GROUP BY TABLESPACE_NAME) f ON t.TABLESPACE_NAME = f.TABLESPACE_NAME ORDER BY t.TABLESPACE_NAME",
            );
            if dba_ts.error.is_none() {
                sections.push(dba_ts);
            } else {
                sections.push(query_info_section(
                    sess,
                    3,
                    "表領域一覧 (USER_TABLESPACES)",
                    "SELECT TABLESPACE_NAME, STATUS, CONTENTS, EXTENT_MANAGEMENT FROM USER_TABLESPACES ORDER BY TABLESPACE_NAME",
                ));
            }

            // 4. セッション・主要パラメータ
            sections.push(query_info_section(
                sess,
                4,
                "セッション集計 (V$SESSION)",
                "SELECT STATUS, COUNT(*) AS CNT FROM V$SESSION GROUP BY STATUS ORDER BY STATUS",
            ));
            sections.push(query_info_section(
                sess,
                4,
                "主要パラメータ (V$PARAMETER)",
                "SELECT NAME, VALUE FROM V$PARAMETER WHERE NAME IN ('processes','sessions','sga_target','pga_aggregate_target','open_cursors','db_block_size') ORDER BY NAME",
            ));
        }
        DbType::Sqlite => {
            // SQLite 向け
            sections.push(query_info_section(
                sess,
                0,
                "SQLite バージョン",
                "SELECT sqlite_version() AS VERSION",
            ));
            sections.push(query_info_section(
                sess,
                0,
                "ページ・ジャーナル設定",
                "SELECT (SELECT page_size FROM pragma_page_size) AS PAGE_SIZE, (SELECT page_count FROM pragma_page_count) AS PAGE_COUNT, (SELECT journal_mode FROM pragma_journal_mode) AS JOURNAL_MODE",
            ));
            sections.push(query_info_section(
                sess,
                1,
                "文字コード (PRAGMA encoding)",
                "PRAGMA encoding",
            ));
            sections.push(query_info_section(
                sess,
                2,
                "キャッシュ・メモリ設定",
                "SELECT (SELECT cache_size FROM pragma_cache_size) AS CACHE_SIZE, (SELECT mmap_size FROM pragma_mmap_size) AS MMAP_SIZE",
            ));
            sections.push(query_info_section(
                sess,
                3,
                "アタッチ済みデータベース (PRAGMA database_list)",
                "PRAGMA database_list",
            ));
            sections.push(query_info_section(
                sess,
                4,
                "コンパイルオプション (PRAGMA compile_options)",
                "PRAGMA compile_options",
            ));
        }
        other => {
            sections.push(DbInfoSection {
                category_idx: 0,
                title: format!("{} 詳細情報", other.label()),
                columns: Vec::new(),
                rows: Vec::new(),
                error: Some(format!(
                    "{} の詳細情報自動収集は今後のフェーズで対応予定です。",
                    other.label()
                )),
            });
        }
    }
    DbInfoSnapshot { sections }
}

/// 1 文の SQL を実行し、結果イベント（成功時は `QueryFinished`、失敗時は `Error`）を送信する。
///
/// 戻り値 `Ok(is_ddl)` は成功かつ DDL 文であったか、`Err(())` は失敗を表す。
fn run_single_sql(
    sess: &mut dyn DbSession,
    sql: String,
    fetch_limit: usize,
    allow_write: bool,
    event_tx: &Sender<DbEvent>,
    repaint: &dyn Fn(),
) -> Result<bool, ()> {
    let kind = analyze_statement(&sql);
    let is_ddl = kind == StatementKind::Ddl;
    let start = Instant::now();

    // UI 側ガードに加え、ワーカー層でも Read-Only 時の更新系実行を二重防衛する。
    // なお ROLLBACK は変更の取り消し（安全側操作）であるため Read-Only 状態でも常に許可する。
    let res: anyhow::Result<QueryOutcome> = match kind {
        StatementKind::Query | StatementKind::Other => sess
            .execute_query(&sql, fetch_limit)
            .map(QueryOutcome::Rows),
        StatementKind::Dml => {
            if !allow_write {
                Err(anyhow::anyhow!(
                    "読み取り専用モードのため DML の実行はブロックされました。"
                ))
            } else {
                sess.execute_dml(&sql).map(|rows| QueryOutcome::Affected {
                    rows,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                })
            }
        }
        StatementKind::Ddl => {
            if !allow_write {
                Err(anyhow::anyhow!(
                    "読み取り専用モードのため DDL の実行はブロックされました。"
                ))
            } else {
                sess.execute_ddl(&sql).map(|()| QueryOutcome::Message {
                    text: "DDL を実行しました。".to_string(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                })
            }
        }
        StatementKind::Commit => {
            if !allow_write {
                Err(anyhow::anyhow!(
                    "読み取り専用モードのため COMMIT はブロックされました。"
                ))
            } else {
                sess.commit().map(|()| QueryOutcome::Message {
                    text: "コミットしました。".to_string(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                })
            }
        }
        StatementKind::Rollback => sess.rollback().map(|()| QueryOutcome::Message {
            text: "ロールバックしました。".to_string(),
            elapsed_ms: start.elapsed().as_millis() as u64,
        }),
    };

    match res {
        Ok(outcome) => {
            send_event(
                event_tx,
                repaint,
                DbEvent::QueryFinished {
                    sql,
                    outcome,
                    is_ddl,
                    has_uncommitted: sess.has_uncommitted_changes(),
                    uncommitted_count: sess.uncommitted_count(),
                },
            );
            Ok(is_ddl)
        }
        Err(e) => {
            send_event(
                event_tx,
                repaint,
                DbEvent::Error {
                    context: format!("SQL実行: {}", truncate_sql(&sql)),
                    message: format!("{e:#}"),
                },
            );
            Err(())
        }
    }
}

/// エラーログ表示向けに SQL 文字列を先頭 60 文字までに省略整形する。
fn truncate_sql(sql: &str) -> String {
    let single_line = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.chars().count() > 60 {
        let prefix: String = single_line.chars().take(60).collect();
        format!("{prefix}...")
    } else {
        single_line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ququ_core::{DbType, EnvironmentTier};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct MockSession {
        uncommitted: usize,
        cancel_flag: Option<Arc<AtomicBool>>,
        cancel_called: Arc<AtomicUsize>,
        fail_explain: bool,
        fail_grep: bool,
    }

    impl MockSession {
        fn new(cancel_called: Arc<AtomicUsize>) -> Self {
            Self {
                uncommitted: 0,
                cancel_flag: None,
                cancel_called,
                fail_explain: false,
                fail_grep: false,
            }
        }
    }

    impl DbSession for MockSession {
        fn cancel_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
            let called = Arc::clone(&self.cancel_called);
            Some(Arc::new(move || {
                called.fetch_add(1, Ordering::SeqCst);
            }))
        }
        fn set_cancel_flag(&mut self, flag: Arc<AtomicBool>) {
            self.cancel_flag = Some(flag);
        }
        fn execute_query(&mut self, sql: &str, _fetch_limit: usize) -> anyhow::Result<ResultSet> {
            if sql.contains("TRIGGER_CANCEL")
                && let Some(flag) = &self.cancel_flag
            {
                flag.store(true, Ordering::SeqCst);
            }
            let mut rs = ResultSet::empty(1);
            rs.source_sql = Some(sql.to_string());
            Ok(rs)
        }
        fn fetch_more(
            &mut self,
            _sql: &str,
            _offset: usize,
            _limit: usize,
        ) -> anyhow::Result<ResultSet> {
            Ok(ResultSet::empty(1))
        }
        fn execute_dml(&mut self, _sql: &str) -> anyhow::Result<u64> {
            self.uncommitted += 1;
            Ok(1)
        }
        fn execute_ddl(&mut self, _sql: &str) -> anyhow::Result<()> {
            self.uncommitted = 0;
            Ok(())
        }
        fn commit(&mut self) -> anyhow::Result<()> {
            self.uncommitted = 0;
            Ok(())
        }
        fn rollback(&mut self) -> anyhow::Result<()> {
            self.uncommitted = 0;
            Ok(())
        }
        fn has_uncommitted_changes(&self) -> bool {
            self.uncommitted > 0
        }
        fn uncommitted_count(&self) -> usize {
            self.uncommitted
        }
        fn list_owners(&mut self) -> anyhow::Result<Vec<String>> {
            Ok(vec!["MOCK".to_string()])
        }
        fn list_objects(
            &mut self,
            owner: &str,
            object_type: &ObjectType,
        ) -> anyhow::Result<Vec<SchemaObject>> {
            Ok(vec![SchemaObject {
                owner: owner.to_string(),
                name: "TEST_TBL".to_string(),
                object_type: object_type.clone(),
                comments: String::new(),
            }])
        }
        fn list_columns(
            &mut self,
            _owner: &str,
            _table_name: &str,
        ) -> anyhow::Result<Vec<ColumnDetail>> {
            Ok(vec![ColumnDetail {
                name: "ID".to_string(),
                data_type: "NUMBER".to_string(),
                length: "10".to_string(),
                nullable: false,
                is_pk: true,
                comments: String::new(),
            }])
        }
        fn get_ddl(
            &mut self,
            owner: &str,
            _object_type: &ObjectType,
            name: &str,
        ) -> anyhow::Result<String> {
            Ok(format!("CREATE TABLE {owner}.{name} (ID NUMBER)"))
        }
        fn explain_plan(&mut self, sql: &str) -> anyhow::Result<String> {
            if self.fail_explain {
                anyhow::bail!("explain failure")
            }
            Ok(format!("PLAN FOR: {sql}"))
        }
        fn grep_database(&mut self, owner: &str, keyword: &str) -> anyhow::Result<Vec<DbGrepHit>> {
            if self.fail_grep {
                anyhow::bail!("grep failure")
            }
            Ok(vec![DbGrepHit {
                owner: owner.to_string(),
                object_name: "TEST_TBL".to_string(),
                object_type: "TABLE".to_string(),
                category: "OBJECT".to_string(),
                line_no: None,
                matched_text: keyword.to_string(),
            }])
        }
        fn load_table_for_edit(
            &mut self,
            owner: &str,
            table_name: &str,
            where_clause: &str,
            order_by: &str,
            _fetch_limit: usize,
        ) -> anyhow::Result<ququ_core::EditableTableData> {
            Ok(ququ_core::EditableTableData {
                dialect: ququ_core::SqlDialect::Sqlite,
                owner: owner.to_string(),
                table_name: table_name.to_string(),
                where_clause: where_clause.to_string(),
                order_by: order_by.to_string(),
                columns: Vec::new(),
                col_editable: Vec::new(),
                row_keys: Vec::new(),
                result: ResultSet::empty(0),
            })
        }
        fn apply_dml_batch(
            &mut self,
            dmls: &[ququ_core::ParameterizedDml],
        ) -> anyhow::Result<usize> {
            self.uncommitted += dmls.len();
            Ok(dmls.len())
        }
        fn db_info(&self) -> String {
            "MockDB".to_string()
        }
    }

    struct MockFactory {
        cancel_called: Arc<AtomicUsize>,
        fail_connect: bool,
        fail_explain: bool,
        fail_grep: bool,
    }

    impl MockFactory {
        fn new() -> Self {
            Self {
                cancel_called: Arc::new(AtomicUsize::new(0)),
                fail_connect: false,
                fail_explain: false,
                fail_grep: false,
            }
        }
    }

    impl DbSessionFactory for MockFactory {
        fn connect(
            &self,
            _profile: &ConnectionProfile,
            _credentials: &ConnectCredentials,
            _tns_admin_override: Option<&str>,
        ) -> anyhow::Result<Box<dyn DbSession>> {
            if self.fail_connect {
                anyhow::bail!("接続拒否シミュレーション");
            }
            let mut s = MockSession::new(Arc::clone(&self.cancel_called));
            s.fail_explain = self.fail_explain;
            s.fail_grep = self.fail_grep;
            Ok(Box::new(s))
        }
    }

    fn recv_event(worker: &DbWorker) -> DbEvent {
        for _ in 0..100 {
            if let Some(ev) = worker.try_recv() {
                return ev;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("タイムアウト: DbWorker からイベントが返りませんでした");
    }

    #[test]
    fn worker_blocks_writes_when_readonly_and_tracks_ddl_flag() {
        let repaints = Arc::new(AtomicUsize::new(0));
        let repaints_clone = Arc::clone(&repaints);
        let worker = DbWorker::spawn(
            Arc::new(MockFactory::new()),
            Arc::new(move || {
                repaints_clone.fetch_add(1, Ordering::SeqCst);
            }),
        );

        let prof = ConnectionProfile::new_template(EnvironmentTier::Production, DbType::Oracle);
        worker.send(DbCommand::Connect {
            profile: prof,
            credentials: ConnectCredentials::default(),
            tns_admin_override: None,
        });
        assert!(matches!(recv_event(&worker), DbEvent::Connected { .. }));

        // allow_write = false のとき DML / DDL / COMMIT はワーカー層で拒否される
        for dangerous_sql in [
            "INSERT INTO T VALUES (1)",
            "CREATE TABLE T (ID INT)",
            "COMMIT",
        ] {
            worker.send(DbCommand::ExecuteSql {
                sql: dangerous_sql.to_string(),
                fetch_limit: 1000,
                allow_write: false,
            });
            assert!(matches!(recv_event(&worker), DbEvent::Error { .. }));
        }

        // allow_write = true で DDL を実行すると is_ddl = true が返る
        worker.send(DbCommand::ExecuteSql {
            sql: "CREATE TABLE TEST_TBL (ID NUMBER)".to_string(),
            fetch_limit: 1000,
            allow_write: true,
        });
        match recv_event(&worker) {
            DbEvent::QueryFinished { is_ddl, .. } => assert!(is_ddl),
            other => panic!("unexpected event: {other:?}"),
        }

        // LoadDdl で DDL 文字列が取得できる
        worker.send(DbCommand::LoadDdl {
            owner: "MOCK".to_string(),
            object_type: ObjectType::Table,
            name: "TEST_TBL".to_string(),
        });
        match recv_event(&worker) {
            DbEvent::DdlLoaded { name, ddl } => {
                assert_eq!(name, "TEST_TBL");
                assert!(ddl.contains("CREATE TABLE MOCK.TEST_TBL"));
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // ApplyGridDml は読み取り専用時にブロックされ、許可時に適用完了イベントを返す
        let sample_dml = vec![ququ_core::ParameterizedDml {
            sql: "UPDATE MOCK.TEST_TBL SET NAME = ?1 WHERE rowid = ?2".to_string(),
            params: vec![
                ququ_core::CellValue::Text("A".into()),
                ququ_core::CellValue::Int(1),
            ],
            preview_sql: "UPDATE MOCK.TEST_TBL SET NAME = 'A' WHERE rowid = 1;".to_string(),
            expect_one_row: true,
        }];
        worker.send(DbCommand::ApplyGridDml {
            dmls: sample_dml.clone(),
            allow_write: false,
        });
        match recv_event(&worker) {
            DbEvent::Error { context, message } => {
                assert_eq!(context, "グリッド反映");
                assert!(message.contains("読み取り専用"));
            }
            other => panic!("unexpected event: {other:?}"),
        }

        worker.send(DbCommand::ApplyGridDml {
            dmls: sample_dml,
            allow_write: true,
        });
        match recv_event(&worker) {
            DbEvent::GridApplyFinished {
                applied_rows,
                statement_count,
                has_uncommitted,
                uncommitted_count,
            } => {
                assert_eq!(applied_rows, 1);
                assert_eq!(statement_count, 1);
                assert!(has_uncommitted);
                assert_eq!(uncommitted_count, 1);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // ExecuteScript で複数文を順次実行し、エラー時停止も機能することを確認
        worker.send(DbCommand::ExecuteScript {
            statements: vec![
                "SELECT 1".to_string(),
                "INSERT INTO T VALUES (1)".to_string(),
                "SELECT 2".to_string(),
            ],
            fetch_limit: 1000,
            allow_write: false,
            stop_on_error: true,
        });
        assert!(matches!(recv_event(&worker), DbEvent::QueryFinished { .. }));
        assert!(matches!(recv_event(&worker), DbEvent::Error { .. }));
        match recv_event(&worker) {
            DbEvent::ScriptFinished {
                succeeded_count,
                failed_count,
                total_count,
                ..
            } => {
                assert_eq!(succeeded_count, 1);
                assert_eq!(failed_count, 1);
                assert_eq!(total_count, 3);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        assert!(repaints.load(Ordering::SeqCst) >= 5);
    }

    #[test]
    fn worker_reports_errors_when_disconnected_or_connect_fails() {
        let mut fail_factory = MockFactory::new();
        fail_factory.fail_connect = true;
        let worker = DbWorker::spawn(Arc::new(fail_factory), Arc::new(|| {}));

        // 未接続状態で ExecuteSql / ExecuteScript / ExplainPlan / DbGrep を送るとエラー応答が返る
        worker.send(DbCommand::ExecuteSql {
            sql: "SELECT 1".to_string(),
            fetch_limit: 100,
            allow_write: false,
        });
        match recv_event(&worker) {
            DbEvent::Error { context, message } => {
                assert_eq!(context, "SQL実行");
                assert!(message.contains("接続されていません"));
            }
            other => panic!("unexpected event: {other:?}"),
        }

        worker.send(DbCommand::ExecuteScript {
            statements: vec!["SELECT 1".to_string()],
            fetch_limit: 100,
            allow_write: false,
            stop_on_error: true,
        });
        assert!(matches!(
            recv_event(&worker),
            DbEvent::Error { context, .. } if context == "スクリプト実行"
        ));

        worker.send(DbCommand::ExplainPlan {
            sql: "SELECT 1".to_string(),
        });
        assert!(matches!(
            recv_event(&worker),
            DbEvent::Error { context, .. } if context == "実行計画"
        ));

        worker.send(DbCommand::DbGrep {
            owner: "MOCK".to_string(),
            keyword: "ID".to_string(),
        });
        assert!(matches!(
            recv_event(&worker),
            DbEvent::Error { context, .. } if context == "DB内Grep"
        ));

        // 接続失敗時は context == "接続エラー" が返る
        let prof = ConnectionProfile::new_template(EnvironmentTier::Development, DbType::Oracle);
        worker.send(DbCommand::Connect {
            profile: prof,
            credentials: ConnectCredentials::default(),
            tns_admin_override: None,
        });
        match recv_event(&worker) {
            DbEvent::Error { context, message } => {
                assert_eq!(context, "接続エラー");
                assert!(message.contains("接続拒否シミュレーション"));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn worker_tracks_uncommitted_count_commit_rollback_and_readonly_rollback() {
        let worker = DbWorker::spawn(Arc::new(MockFactory::new()), Arc::new(|| {}));
        let prof = ConnectionProfile::new_template(EnvironmentTier::Development, DbType::Oracle);
        worker.send(DbCommand::Connect {
            profile: prof,
            credentials: ConnectCredentials::default(),
            tns_admin_override: None,
        });
        assert!(matches!(recv_event(&worker), DbEvent::Connected { .. }));

        // DML を 2 回実行すると未コミット件数が 2 になる
        for _ in 0..2 {
            worker.send(DbCommand::ExecuteSql {
                sql: "INSERT INTO T VALUES (1)".to_string(),
                fetch_limit: 100,
                allow_write: true,
            });
            match recv_event(&worker) {
                DbEvent::QueryFinished {
                    is_ddl,
                    has_uncommitted,
                    uncommitted_count,
                    ..
                } => {
                    assert!(!is_ddl);
                    assert!(has_uncommitted);
                    assert!(uncommitted_count >= 1);
                }
                other => panic!("unexpected event: {other:?}"),
            }
        }

        // 明示的 Commit で未コミット件数が 0 に戻る
        worker.send(DbCommand::Commit);
        assert!(matches!(recv_event(&worker), DbEvent::CommitFinished));

        worker.send(DbCommand::ExecuteSql {
            sql: "SELECT 1".to_string(),
            fetch_limit: 100,
            allow_write: false,
        });
        match recv_event(&worker) {
            DbEvent::QueryFinished {
                has_uncommitted,
                uncommitted_count,
                ..
            } => {
                assert!(!has_uncommitted);
                assert_eq!(uncommitted_count, 0);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // DML 後に SQL ROLLBACK を allow_write = false で実行しても安全操作として許可され、未コミットが 0 に戻る
        worker.send(DbCommand::ExecuteSql {
            sql: "UPDATE T SET A = 1 WHERE ID = 1".to_string(),
            fetch_limit: 100,
            allow_write: true,
        });
        assert!(matches!(
            recv_event(&worker),
            DbEvent::QueryFinished {
                has_uncommitted: true,
                uncommitted_count: 1,
                ..
            }
        ));

        worker.send(DbCommand::ExecuteSql {
            sql: "ROLLBACK".to_string(),
            fetch_limit: 100,
            allow_write: false,
        });
        match recv_event(&worker) {
            DbEvent::QueryFinished {
                has_uncommitted,
                uncommitted_count,
                ..
            } => {
                assert!(!has_uncommitted);
                assert_eq!(uncommitted_count, 0);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn worker_script_continues_on_error_when_stop_on_error_false_and_supports_cancel() {
        let factory = Arc::new(MockFactory::new());
        let cancel_called = Arc::clone(&factory.cancel_called);
        let worker = DbWorker::spawn(factory, Arc::new(|| {}));

        let prof = ConnectionProfile::new_template(EnvironmentTier::Development, DbType::Oracle);
        worker.send(DbCommand::Connect {
            profile: prof,
            credentials: ConnectCredentials::default(),
            tns_admin_override: None,
        });
        assert!(matches!(recv_event(&worker), DbEvent::Connected { .. }));

        // stop_on_error = false の場合、途中エラー後も後続文が実行される
        worker.send(DbCommand::ExecuteScript {
            statements: vec![
                "SELECT 1".to_string(),
                "DELETE FROM T".to_string(),
                "SELECT 2".to_string(),
            ],
            fetch_limit: 100,
            allow_write: false,
            stop_on_error: false,
        });
        assert!(matches!(recv_event(&worker), DbEvent::QueryFinished { .. }));
        assert!(matches!(recv_event(&worker), DbEvent::Error { .. }));
        assert!(matches!(recv_event(&worker), DbEvent::QueryFinished { .. }));
        match recv_event(&worker) {
            DbEvent::ScriptFinished {
                succeeded_count,
                failed_count,
                total_count,
                has_ddl,
                ..
            } => {
                assert_eq!(succeeded_count, 2);
                assert_eq!(failed_count, 1);
                assert_eq!(total_count, 3);
                assert!(!has_ddl);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // スクリプト内でキャンセルフラグが立つと後続文が中断される
        worker.send(DbCommand::ExecuteScript {
            statements: vec![
                "SELECT 'TRIGGER_CANCEL'".to_string(),
                "SELECT 2".to_string(),
            ],
            fetch_limit: 100,
            allow_write: true,
            stop_on_error: true,
        });
        assert!(matches!(recv_event(&worker), DbEvent::QueryFinished { .. }));
        assert!(matches!(
            recv_event(&worker),
            DbEvent::Error { message, .. } if message.contains("キャンセル")
        ));
        match recv_event(&worker) {
            DbEvent::ScriptFinished {
                succeeded_count,
                failed_count,
                total_count,
                ..
            } => {
                assert_eq!(succeeded_count, 1);
                assert_eq!(failed_count, 1);
                assert_eq!(total_count, 2);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // cancel() がドライバの cancel_hook を呼び出すこと
        worker.cancel();
        assert_eq!(cancel_called.load(Ordering::SeqCst), 1);

        // 次の単発 SQL 開始時には cancel_flag が false へリセットされて正常完了する
        worker.send(DbCommand::ExecuteSql {
            sql: "CREATE INDEX IDX_1 ON T(ID)".to_string(),
            fetch_limit: 100,
            allow_write: true,
        });
        assert!(matches!(
            recv_event(&worker),
            DbEvent::QueryFinished { is_ddl: true, .. }
        ));
    }

    #[test]
    fn worker_handles_metadata_explain_grep_specs_and_driver_errors() {
        let mut factory = MockFactory::new();
        factory.fail_explain = true;
        factory.fail_grep = true;
        let worker = DbWorker::spawn(Arc::new(factory), Arc::new(|| {}));

        let prof = ConnectionProfile::new_template(EnvironmentTier::Development, DbType::Oracle);
        worker.send(DbCommand::Connect {
            profile: prof,
            credentials: ConnectCredentials::default(),
            tns_admin_override: None,
        });
        assert!(matches!(recv_event(&worker), DbEvent::Connected { .. }));

        worker.send(DbCommand::LoadOwners);
        assert!(matches!(recv_event(&worker), DbEvent::OwnersLoaded(v) if v == vec!["MOCK"]));

        worker.send(DbCommand::LoadObjects {
            owner: "MOCK".to_string(),
            object_type: ObjectType::Table,
        });
        assert!(matches!(
            recv_event(&worker),
            DbEvent::ObjectsLoaded { objects, .. } if objects.len() == 1
        ));

        for tab in [
            ObjectDetailTab::Column,
            ObjectDetailTab::Index,
            ObjectDetailTab::Constraint,
            ObjectDetailTab::RConstraint,
            ObjectDetailTab::Trigger,
            ObjectDetailTab::Privilege,
            ObjectDetailTab::Ddl,
        ] {
            worker.send(DbCommand::LoadObjectDetail {
                owner: "MOCK".to_string(),
                object_type: ObjectType::Table,
                name: "TEST_TBL".to_string(),
                tab,
            });
            let ev = recv_event(&worker);
            assert!(
                !matches!(ev, DbEvent::Error { .. }),
                "unexpected error for tab {tab:?}: {ev:?}"
            );
        }

        worker.send(DbCommand::ExplainPlan {
            sql: "SELECT 1".to_string(),
        });
        assert!(matches!(
            recv_event(&worker),
            DbEvent::Error { context, .. } if context == "実行計画取得"
        ));

        worker.send(DbCommand::DbGrep {
            owner: "MOCK".to_string(),
            keyword: "TEST".to_string(),
        });
        assert!(matches!(
            recv_event(&worker),
            DbEvent::Error { context, .. } if context == "DB内Grep"
        ));

        worker.send(DbCommand::LoadTableSpecs {
            targets: vec![("MOCK".into(), "TEST_TBL".into(), "コメント".into())],
            format: SpecExportFormat::Markdown,
        });
        match recv_event(&worker) {
            DbEvent::TableSpecsLoaded { specs, format } => {
                assert_eq!(specs.len(), 1);
                assert_eq!(specs[0].columns.len(), 1);
                assert_eq!(format, SpecExportFormat::Markdown);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        worker.send(DbCommand::Disconnect);
        assert!(matches!(recv_event(&worker), DbEvent::Disconnected));
    }
}
