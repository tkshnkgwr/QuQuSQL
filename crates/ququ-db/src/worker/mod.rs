//! バックグラウンドスレッドで DB 接続を所有し、非同期的にコマンドを処理するワーカーモジュール。

mod db_info;
mod messages;

pub use messages::{DbCommand, DbEvent};

use crate::session::{DbSession, DbSessionFactory};
use crossbeam_channel::{Receiver, Sender, unbounded};
use db_info::collect_db_info;
use ququ_core::{DbInfoSnapshot, ObjectDetailTab, QueryOutcome, TableSpec};
use ququ_sql::{StatementKind, analyze_statement};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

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
                let had_session = session.is_some();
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
                        if had_session {
                            send_event(&event_tx, repaint.as_ref(), DbEvent::Disconnected);
                        }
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
                    let total_count = statements.len();
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "スクリプト実行".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::ScriptFinished {
                            succeeded_count: 0,
                            failed_count: total_count,
                            total_count,
                            has_ddl: false,
                            has_uncommitted: false,
                            uncommitted_count: 0,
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
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "追加フェッチ".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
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
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "コミット".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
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
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "ロールバック".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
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
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "DDL取得".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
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
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "テーブル読込".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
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
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "グリッド反映".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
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
                    send_event(
                        &event_tx,
                        repaint.as_ref(),
                        DbEvent::Error {
                            context: "仕様書出力".to_string(),
                            message: "データベースに接続されていません。".to_string(),
                        },
                    );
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
        StatementKind::Query => sess
            .execute_query(&sql, fetch_limit)
            .map(QueryOutcome::Rows),
        StatementKind::Other => {
            if !allow_write && !sql.trim().is_empty() {
                Err(anyhow::anyhow!(
                    "読み取り専用モードのため、更新可能性のある SQL の実行はブロックされました。"
                ))
            } else {
                sess.execute_query(&sql, fetch_limit)
                    .map(QueryOutcome::Rows)
            }
        }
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
mod tests;
