//! DB ワーカーと UI スレッド間で送受信するコマンド／イベント型定義。

use ququ_core::{
    ColumnDetail, ConnectCredentials, ConnectionProfile, ConstraintDetail, DbGrepHit,
    DbInfoSnapshot, DbType, IndexDetail, ObjectDetailTab, ObjectType, PrivilegeDetail,
    QueryOutcome, ResultSet, SchemaObject, SpecExportFormat, TableSpec, TriggerDetail,
};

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
