//! 各 RDBMS ドライバが実装する統一セッションおよびファクトリのトレイト定義。

use anyhow::Result;
use ququ_core::{
    ColumnDetail, ConnectCredentials, ConnectionProfile, ConstraintDetail, DbGrepHit, IndexDetail,
    ObjectType, PrivilegeDetail, ResultSet, SchemaObject, TriggerDetail,
};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// 各 RDBMS ドライバが実装する統一セッションインターフェース。
///
/// 実装側は原則として自動コミットを無効化（手動トランザクションを維持）し、
/// ユーザーの明示的な [`DbSession::commit`] / [`DbSession::rollback`] 操作でのみ変更を確定・破棄します。
pub trait DbSession: Send {
    /// クエリ実行中の中断用フック（SQLite の `InterruptHandle` 等）を返す。
    ///
    /// UI からのキャンセル要求時に [`DbSession::set_cancel_flag`] によるポーリング停止と併用され、
    /// ドライバ側のブロッキング I/O や実行中ステートメントを即座に割り込みます。
    fn cancel_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        None
    }

    /// フェッチループ等で参照するキャンセルフラグを設定する。
    ///
    /// ワーカーはコマンド開始時に `false` へリセットし、キャンセル要求時に `true` を書き込みます。
    fn set_cancel_flag(&mut self, _flag: Arc<AtomicBool>) {}

    /// SELECT 等の参照系クエリを実行し、最大 `fetch_limit` 件（0 なら全件）を返す。
    fn execute_query(&mut self, sql: &str, fetch_limit: usize) -> Result<ResultSet>;
    /// 既存クエリの続きを指定オフセット・件数で追加取得する。
    fn fetch_more(&mut self, sql: &str, offset: usize, limit: usize) -> Result<ResultSet>;
    /// INSERT / UPDATE / DELETE 等の DML を実行し、影響行数を返す。
    fn execute_dml(&mut self, sql: &str) -> Result<u64>;
    /// CREATE / ALTER / DROP 等の DDL を実行する。
    fn execute_ddl(&mut self, sql: &str) -> Result<()>;
    /// 現在のトランザクションを明示的にコミットする。
    fn commit(&mut self) -> Result<()>;
    /// 現在のトランザクションを明示的にロールバックする。
    fn rollback(&mut self) -> Result<()>;
    /// 未コミットの変更が残っているかを返す。
    fn has_uncommitted_changes(&self) -> bool;
    /// 未コミット操作件数を返す。
    fn uncommitted_count(&self) -> usize;

    /// 利用可能なスキーマ（owner）一覧を取得する。
    fn list_owners(&mut self) -> Result<Vec<String>>;
    /// 指定スキーマ・種別のオブジェクト一覧を取得する。
    fn list_objects(&mut self, owner: &str, object_type: &ObjectType) -> Result<Vec<SchemaObject>>;
    /// 指定テーブル・ビューのカラム詳細を取得する。
    fn list_columns(&mut self, owner: &str, table_name: &str) -> Result<Vec<ColumnDetail>>;
    /// 指定テーブルのインデックス一覧を取得する。
    fn list_indexes(&mut self, _owner: &str, _table_name: &str) -> Result<Vec<IndexDetail>> {
        Ok(Vec::new())
    }
    /// 指定テーブルの制約一覧を取得する。
    fn list_constraints(
        &mut self,
        _owner: &str,
        _table_name: &str,
    ) -> Result<Vec<ConstraintDetail>> {
        Ok(Vec::new())
    }
    /// 指定テーブルを参照している外部キー制約（R_Constraint）一覧を取得する。
    fn list_referencing_constraints(
        &mut self,
        _owner: &str,
        _table_name: &str,
    ) -> Result<Vec<ConstraintDetail>> {
        Ok(Vec::new())
    }
    /// 指定テーブルのトリガ一覧を取得する。
    fn list_triggers(&mut self, _owner: &str, _table_name: &str) -> Result<Vec<TriggerDetail>> {
        Ok(Vec::new())
    }
    /// 指定オブジェクトの権限一覧を取得する。
    fn list_privileges(&mut self, _owner: &str, _table_name: &str) -> Result<Vec<PrivilegeDetail>> {
        Ok(Vec::new())
    }
    /// 指定オブジェクトの CREATE DDL 文を取得する。
    fn get_ddl(&mut self, owner: &str, object_type: &ObjectType, name: &str) -> Result<String>;
    /// 指定 SQL 文の実行計画（Explain Plan）をインデントテキスト形式で取得する。
    fn explain_plan(&mut self, _sql: &str) -> Result<String> {
        anyhow::bail!("このドライバは実行計画の取得に対応していません。")
    }
    /// DB 内のソースコード・テーブル/カラム名・コメントをキーワード横断検索（DB 内 Grep）する。
    fn grep_database(&mut self, _owner: &str, _keyword: &str) -> Result<Vec<DbGrepHit>> {
        Ok(Vec::new())
    }
    /// OSqlGrid 直接編集向けにテーブルデータと行識別キー（ROWID 等）を取得する。
    ///
    /// ビューや ROWID 非対応テーブルなど行識別キーを取得できない場合でもエラーにせず、
    /// `row_keys` や `col_editable` を適切に読み取り専用として返却することが期待されます。
    fn load_table_for_edit(
        &mut self,
        owner: &str,
        table_name: &str,
        where_clause: &str,
        order_by: &str,
        fetch_limit: usize,
    ) -> Result<ququ_core::EditableTableData>;
    /// パラメータ化 DML バッチを SAVEPOINT 保護下で適用し、合計影響行数を返す（自動 COMMIT しない）。
    ///
    /// バッチ途中で SQL エラーや `expect_one_row` 整合性違反が発生した場合は、
    /// バッチ開始時の SAVEPOINT へロールバックして部分適用を防止する必要があります。
    fn apply_dml_batch(&mut self, dmls: &[ququ_core::ParameterizedDml]) -> Result<usize>;
    /// 接続先を表す表示用情報文字列を返す。
    fn db_info(&self) -> String;
}

/// 接続プロファイルと資格情報から `DbSession` を構築するファクトリ。
pub trait DbSessionFactory: Send + Sync {
    /// データベースへの接続を確立し、セッションオブジェクトを返す。
    fn connect(
        &self,
        profile: &ConnectionProfile,
        credentials: &ConnectCredentials,
        tns_admin_override: Option<&str>,
    ) -> Result<Box<dyn DbSession>>;
}
