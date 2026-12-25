//! worker モジュールの単体テスト。

use super::*;
use ququ_core::{
    ColumnDetail, ConnectCredentials, ConnectionProfile, DbGrepHit, DbType, EnvironmentTier,
    ObjectType, ResultSet, SchemaObject, SpecExportFormat,
};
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
    fn apply_dml_batch(&mut self, dmls: &[ququ_core::ParameterizedDml]) -> anyhow::Result<usize> {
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
    assert!(matches!(
        recv_event(&worker),
        DbEvent::ScriptFinished {
            succeeded_count: 0,
            failed_count: 1,
            total_count: 1,
            ..
        }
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

#[test]
fn worker_disconnected_commands_never_hang_and_reconnect_failure_emits_disconnected() {
    struct ToggleFailFactory {
        fail_connect: Arc<AtomicBool>,
        cancel_called: Arc<AtomicUsize>,
    }
    impl DbSessionFactory for ToggleFailFactory {
        fn connect(
            &self,
            _profile: &ConnectionProfile,
            _credentials: &ConnectCredentials,
            _tns_admin_override: Option<&str>,
        ) -> anyhow::Result<Box<dyn DbSession>> {
            if self.fail_connect.load(Ordering::SeqCst) {
                anyhow::bail!("再接続拒否シミュレーション");
            }
            Ok(Box::new(MockSession::new(Arc::clone(&self.cancel_called))))
        }
    }

    let fail_connect = Arc::new(AtomicBool::new(false));
    let factory = Arc::new(ToggleFailFactory {
        fail_connect: Arc::clone(&fail_connect),
        cancel_called: Arc::new(AtomicUsize::new(0)),
    });
    let worker = DbWorker::spawn(factory, Arc::new(|| {}));

    // 未接続時の ExecuteScript は Error + ScriptFinished の両方を返す
    worker.send(DbCommand::ExecuteScript {
        statements: vec!["SELECT 1".into(), "SELECT 2".into()],
        fetch_limit: 100,
        allow_write: false,
        stop_on_error: true,
    });
    assert!(matches!(recv_event(&worker), DbEvent::Error { .. }));
    assert!(matches!(
        recv_event(&worker),
        DbEvent::ScriptFinished {
            succeeded_count: 0,
            failed_count: 2,
            total_count: 2,
            ..
        }
    ));

    // 未接続時の各 busy コマンドも無応答にならない
    worker.send(DbCommand::FetchMore {
        sql: "SELECT 1".into(),
        offset: 0,
        limit: 10,
    });
    assert!(matches!(recv_event(&worker), DbEvent::Error { .. }));
    worker.send(DbCommand::Commit);
    assert!(matches!(recv_event(&worker), DbEvent::Error { .. }));
    worker.send(DbCommand::Rollback);
    assert!(matches!(recv_event(&worker), DbEvent::Error { .. }));
    worker.send(DbCommand::LoadTableForEdit {
        owner: "MOCK".into(),
        table_name: "T".into(),
        where_clause: String::new(),
        order_by: String::new(),
        fetch_limit: 10,
    });
    assert!(matches!(recv_event(&worker), DbEvent::Error { .. }));

    // 接続中に再接続が失敗すると Disconnected と Error の両方が返る
    let prof = ConnectionProfile::new_template(EnvironmentTier::Development, DbType::Oracle);
    worker.send(DbCommand::Connect {
        profile: prof.clone(),
        credentials: ConnectCredentials::default(),
        tns_admin_override: None,
    });
    assert!(matches!(recv_event(&worker), DbEvent::Connected { .. }));

    fail_connect.store(true, Ordering::SeqCst);
    worker.send(DbCommand::Connect {
        profile: prof,
        credentials: ConnectCredentials::default(),
        tns_admin_override: None,
    });
    assert!(matches!(recv_event(&worker), DbEvent::Disconnected));
    assert!(matches!(recv_event(&worker), DbEvent::Error { .. }));
}
