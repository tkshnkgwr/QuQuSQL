//! UI 全体で共有する状態モデルおよびアプリ本体へのコマンド定義モジュール。

use ququ_core::{
    AppConfig, ColumnDetail, ConnectCredentials, ConnectionProfile, ConstraintDetail,
    CustomThemeFile, DbGrepHit, EnvironmentTier, ExportOptions, FilterHistory, IndexDetail,
    LineEnding, ObjectDetailTab, ObjectType, PrivilegeDetail, QueryHistoryEntry, QueryLogEntry,
    ResultSet, SchemaObject, SpecExportFormat, SqlLibNode, StoragePaths, TextEncoding,
    TriggerDetail, WindowState, scan_sql_lib_dir,
};
use ququ_sql::BindValue;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// SQL エディタ 1 タブ分の保持状態。
#[derive(Debug, Clone)]
pub struct SqlTab {
    /// タブの一意 ID
    pub id: usize,
    /// タブ見出し文字列
    pub title: String,
    /// 紐づくファイルパス（未保存タブは `None`）
    pub file_path: Option<PathBuf>,
    /// エディタ本文
    pub text: String,
    /// 未保存の変更があるか
    pub dirty: bool,
    /// カーソル位置（バイトオフセット）
    pub cursor_byte_offset: usize,
    /// カーソル行番号（1 始まり）
    pub cursor_line: usize,
    /// カーソル列番号（1 始まり）
    pub cursor_col: usize,
    /// 選択範囲のバイトオフセット区間
    pub selection_byte_range: Option<(usize, usize)>,
    /// ステータスバーに表示する文字コード・改行コード表記
    pub encoding_label: String,
    /// タブの保存用文字コード（`utf-8` / `utf-8-bom` 等）
    pub encoding: String,
    /// タブの保存用改行コード（`crlf` / `lf` / `cr`）
    pub line_ending: String,
}

impl SqlTab {
    /// 指定タイトルと初期テキストで新しいタブを生成する。
    pub fn new(id: usize, title: impl Into<String>, text: impl Into<String>) -> Self {
        Self::new_with_format(id, title, text, "utf-8", "crlf")
    }

    /// 文字コード・改行コード指定付きで新しいタブを生成する。
    pub fn new_with_format(
        id: usize,
        title: impl Into<String>,
        text: impl Into<String>,
        encoding: &str,
        line_ending: &str,
    ) -> Self {
        let enc = normalize_encoding(encoding);
        let eol = normalize_line_ending(line_ending);
        Self {
            id,
            title: title.into(),
            file_path: None,
            text: text.into(),
            dirty: false,
            cursor_byte_offset: 0,
            cursor_line: 1,
            cursor_col: 1,
            selection_byte_range: None,
            encoding_label: format_encoding_label(&enc, &eol),
            encoding: enc,
            line_ending: eol,
        }
    }

    /// 現在の文字コード・改行コードからステータス表示用ラベルを再計算する。
    pub fn refresh_encoding_label(&mut self) {
        self.encoding_label = format_encoding_label(&self.encoding, &self.line_ending);
    }
}

/// 文字コード識別子を正規化する。
pub fn normalize_encoding(enc: &str) -> String {
    TextEncoding::from_id(enc).as_id().to_string()
}

/// 改行コード識別子を正規化する。
pub fn normalize_line_ending(eol: &str) -> String {
    LineEnding::from_id(eol).as_id().to_string()
}

/// ステータスバー向けの「文字コード, 改行コード」ラベルを生成する。
pub fn format_encoding_label(encoding: &str, line_ending: &str) -> String {
    format!(
        "{}, {}",
        TextEncoding::from_id(encoding).label(),
        LineEnding::from_id(line_ending).label()
    )
}

/// エディタの検索・置換バーの状態。
#[derive(Debug, Clone, Default)]
pub struct FindReplaceState {
    /// パネルが開いているか
    pub open: bool,
    /// 置換行を表示するか
    pub show_replace: bool,
    /// 検索文字列
    pub query: String,
    /// 置換後文字列
    pub replace_with: String,
    /// 大文字・小文字を区別するか
    pub case_sensitive: bool,
    /// 正規表現モードが有効か
    pub use_regex: bool,
    /// 選択範囲内のみ置換するか
    pub selection_only: bool,
    /// 検索・置換結果のメッセージ
    pub status_msg: String,
    /// ジャンプ時にエディタへ反映待ちの選択範囲（バイトオフセット）
    pub pending_select_range: Option<(usize, usize)>,
    /// 検索入力欄へフォーカスを移動する予約フラグ（Ctrl+F 押下時など）
    pub focus_query_pending: bool,
    /// 直前にジャンプしたマッチのインデックス（前へ／次へで連続移動するため）
    pub last_match_idx: Option<usize>,
}

/// エディタの矩形選択範囲（1 始まりの行・文字桁）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectSelection {
    /// 始点行（1 始まり）
    pub anchor_line: usize,
    /// 始点列（1 始まり）
    pub anchor_col: usize,
    /// 終点行（1 始まり）
    pub focus_line: usize,
    /// 終点列（1 始まり）
    pub focus_col: usize,
}

impl RectSelection {
    /// 正規化された `(min_line, max_line, min_col, max_col)` を返す。
    pub fn bounds(self) -> (usize, usize, usize, usize) {
        (
            self.anchor_line.min(self.focus_line),
            self.anchor_line.max(self.focus_line),
            self.anchor_col.min(self.focus_col),
            self.anchor_col.max(self.focus_col),
        )
    }
}

/// SQL エディタ高度化機能（ルーラー・不可視文字可視化・矩形選択）の表示・操作状態。
#[derive(Debug, Clone)]
pub struct EditorOptions {
    /// 上部カラムルーラー（10 桁目盛り）を表示するか
    pub show_ruler: bool,
    /// 空白・全角スペース・タブ・改行記号を可視化するか
    pub show_invisibles: bool,
    /// 矩形選択範囲（`Alt + Shift + 矢印` 等でアクティブ）
    pub rect_selection: Option<RectSelection>,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            show_ruler: true,
            show_invisibles: false,
            rect_selection: None,
        }
    }
}

/// コード補完ポップアップの 1 候補エントリ。
#[derive(Debug, Clone)]
pub struct CompletionItem {
    /// 表示ラベル
    pub label: String,
    /// 種別・コメント・シグネチャ等の補足説明
    pub detail: String,
    /// 確定時に挿入するテキスト
    pub insert_text: String,
}

/// コード補完ポップアップおよびパラメータヒントの状態。
#[derive(Debug, Clone, Default)]
pub struct CompletionState {
    /// 補完ポップアップ表示フラグ
    pub open: bool,
    /// 現在の補完候補一覧
    pub items: Vec<CompletionItem>,
    /// 選択中候補のインデックス
    pub selected_idx: usize,
    /// 確定時にカーソル直前から置換するバイト長（入力済みプレフィックス長）
    pub replace_prefix_len: usize,
    /// パラメータヒント表示テキスト（`Ctrl+Shift+Space`）
    pub param_hint: Option<String>,
    /// `alias.` カラム補完用のテーブル別カラムキャッシュ（キーは小文字テーブル名）
    pub column_cache: HashMap<String, Vec<ColumnDetail>>,
    /// DB へ非同期カラム取得要求済みのテーブル名集合
    pub requested_tables: HashSet<String>,
}

/// バインド変数入力モーダルの状態。
#[derive(Debug, Clone, Default)]
pub struct BindDialogState {
    /// モーダル表示フラグ
    pub open: bool,
    /// 展開対象の SQL（単文実行時）
    pub sql_template: String,
    /// 複数文スクリプト実行時か
    pub is_script: bool,
    /// スクリプト実行時のステートメント一覧
    pub script_statements: Vec<String>,
    /// 入力対象のバインド変数一覧（出現順）
    pub vars: Vec<(String, BindValue)>,
    /// 前回入力したバインド値の記憶マップ（キーは小文字変数名）
    pub last_values: HashMap<String, BindValue>,
}

/// 左下ペインのサブタブ種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomTab {
    /// 実行ログタブ
    Log,
    /// クエリ結果グリッドタブ
    Grid,
    /// 実行計画（Explain Plan）タブ
    Explain,
    /// SQL 実行履歴タブ
    History,
    /// SQL ライブラリタブ
    SqlLib,
    /// DB 内 Grep タブ
    DbGrep,
}

/// 確認モーダルで承認された後に実行するアクション種別。
#[derive(Debug, Clone)]
pub enum ConfirmAction {
    /// 本番環境または確認有効環境でのコミット実行
    ProductionCommit {
        /// 未コミット操作件数
        uncommitted_count: usize,
    },
    /// 本番環境または確認有効環境での更新・定義変更 SQL 実行
    ProductionSql {
        /// 実行予定の SQL 文
        sql: String,
        /// DDL かどうか
        is_ddl: bool,
        /// 未コミット変更が残っているか
        has_uncommitted: bool,
        /// 未コミット操作件数
        uncommitted_count: usize,
    },
    /// WHERE 句なしの UPDATE / DELETE 実行
    DmlWithoutWhere {
        /// 実行予定の SQL 文
        sql: String,
    },
    /// 未コミット変更が残っている状態での DDL 実行（暗黙コミット警告）
    ImplicitCommitDdl {
        /// 実行予定の DDL 文
        sql: String,
        /// 未コミット操作件数
        uncommitted_count: usize,
    },
    /// 未コミット変更がある状態でのアプリ終了
    ExitWithUncommitted {
        /// 未コミット操作件数
        uncommitted_count: usize,
    },
    /// 未コミット変更がある状態での DB 切断
    DisconnectWithUncommitted {
        /// 未コミット操作件数
        uncommitted_count: usize,
    },
    /// 複数文スクリプトの一括実行確認
    ExecuteScript {
        /// 実行予定の SQL 文一覧
        statements: Vec<String>,
        /// エラー発生時に後続文を停止するか
        stop_on_error: bool,
    },
    /// テーブル直接編集の差分 DML バッチ適用確認
    ApplyGridDml {
        /// 適用予定のパラメータ化 DML 群
        dmls: Vec<ququ_core::ParameterizedDml>,
    },
    /// 自動更新の適用完了後、未保存・未コミット状態でのアプリ再起動確認
    RestartAfterUpdate,
}

/// 誤操作防止のための確認モーダル表示状態。
#[derive(Debug, Clone)]
pub struct ConfirmModal {
    /// モーダルタイトル
    pub title: String,
    /// 警告・確認メッセージ
    pub message: String,
    /// 実行予定 SQL のプレビュー
    pub sql_preview: Option<String>,
    /// 本番環境や破壊的操作など危険度が高いか
    pub is_danger: bool,
    /// 確定ボタンの表示ラベル
    pub confirm_label: String,
    /// 承認時に実行するアクション
    pub action: ConfirmAction,
}

/// 接続・ログインダイアログの UI 状態。
#[derive(Debug, Clone)]
pub struct LoginDialogState {
    /// ダイアログ表示フラグ
    pub open: bool,
    /// 選択中の接続プロファイル ID
    pub selected_profile_id: Option<String>,
    /// 都度入力されたパスワード（メモリ内一時保持）
    pub password_input: String,
    /// 新規作成・編集中のプロファイル（編集モード時のみ `Some`）
    pub editing_profile: Option<ConnectionProfile>,
    /// 新規作成中か既存編集中か
    pub is_creating_new: bool,
    /// 接続エラー時のメッセージ
    pub error_msg: Option<String>,
    /// 本番セクションの展開状態（デフォルトは安全のため折りたたみ）
    pub production_expanded: bool,
    /// `tnsnames.ora` から読み込んだ TNS エイリアス候補一覧
    pub tns_entries: Vec<ququ_core::TnsEntry>,
    /// 読み込み元 `tnsnames.ora` のファイルパス（未検出時は `None`）
    pub tns_source_path: Option<String>,
    /// TNS 候補の初回読込済みフラグ
    pub tns_loaded: bool,
}

impl Default for LoginDialogState {
    fn default() -> Self {
        Self {
            open: true,
            selected_profile_id: Some("default-sqlite-memory".to_string()),
            password_input: String::new(),
            editing_profile: None,
            is_creating_new: false,
            error_msg: None,
            production_expanded: false,
            tns_entries: Vec::new(),
            tns_source_path: None,
            tns_loaded: false,
        }
    }
}

/// アプリ全体設定ダイアログ（`config.toml` 編集）の UI 状態。
#[derive(Debug, Clone, Default)]
pub struct SettingsDialogState {
    /// ダイアログ表示フラグ
    pub open: bool,
    /// ダイアログを開く前の設定バックアップ（キャンセル時のロールバック用）
    pub backup: Option<AppConfig>,
    /// ダイアログを開く前のエディタ表示オプションバックアップ（キャンセル時のロールバック用）
    pub editor_opts_backup: Option<EditorOptions>,
}

/// UI 層から `ququ-app`（DB ワーカー連携層）へ発行するアクション。
#[derive(Debug)]
// `Connect` は接続時のみ生成され、公開バリアント形状を維持するため large_enum_variant を許容する。
#[allow(clippy::large_enum_variant)]
pub enum AppAction {
    /// 指定プロファイルへ接続
    Connect {
        /// 接続プロファイル
        profile: ConnectionProfile,
        /// パスワードを含む一時認証情報
        credentials: ConnectCredentials,
        /// `tnsnames.ora` の探索パス上書き指定
        tns_admin_override: Option<String>,
    },
    /// 切断
    Disconnect,
    /// 実行中のクエリ／スクリプト／フェッチを途中キャンセルする
    CancelQuery,
    /// SQL 実行
    ExecuteSql {
        /// 実行する SQL 文
        sql: String,
        /// 更新系実行を許可するか
        allow_write: bool,
    },
    /// 複数文スクリプトの一括実行
    ExecuteScript {
        /// 実行する SQL 文一覧
        statements: Vec<String>,
        /// 更新系実行を許可するか
        allow_write: bool,
        /// エラー発生時に後続文を停止するか
        stop_on_error: bool,
    },
    /// 結果セットの追加フェッチ
    FetchMore {
        /// 元の SELECT 文
        sql: String,
        /// 取得済み行数オフセット
        offset: usize,
        /// 追加取得する最大行数（0 なら全件）
        limit: usize,
    },
    /// コミット
    Commit,
    /// ロールバック
    Rollback,
    /// スキーマ一覧再読込
    LoadOwners,
    /// オブジェクト一覧読込
    LoadObjects {
        /// スキーマ名
        owner: String,
        /// オブジェクト種別
        object_type: ObjectType,
    },
    /// カラム詳細読込
    LoadColumns {
        /// スキーマ名
        owner: String,
        /// テーブルまたはビュー名
        table_name: String,
    },
    /// DDL を取得してエディタへ貼り付ける
    LoadDdl {
        /// スキーマ名
        owner: String,
        /// オブジェクト種別
        object_type: ObjectType,
        /// オブジェクト名
        name: String,
    },
    /// オブジェクト詳細ペインの指定タブデータを取得する
    LoadObjectDetail {
        /// スキーマ名
        owner: String,
        /// オブジェクト種別
        object_type: ObjectType,
        /// オブジェクト名
        name: String,
        /// 取得対象タブ
        tab: ObjectDetailTab,
    },
    /// カラム詳細を取得した後、全項目 SELECT 文をエディタへ挿入する
    InsertFullSelect {
        /// スキーマ名
        owner: String,
        /// テーブル名
        table_name: String,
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
    },
    /// OSqlGrid の差分 DML バッチを SAVEPOINT 保護下で DB へ適用する
    ApplyGridDml {
        /// パラメータ化 DML 群
        dmls: Vec<ququ_core::ParameterizedDml>,
        /// 書き込み許可フラグ
        allow_write: bool,
    },
    /// 接続プロファイル保存
    SaveProfiles,
    /// アプリ設定保存
    SaveConfig,
    /// テーブル編集グリッドの WHERE / ORDER BY 抽出条件履歴を保存
    SaveFilterHistory,
    /// 接続中データベースの詳細情報（バージョン・文字コード・メモリ・表領域等）を取得する
    LoadDbInfo,
    /// 指定 SQL の実行計画（Explain Plan）を取得する
    ExplainPlan {
        /// 解析対象の SQL 文
        sql: String,
    },
    /// 複数選択したテーブルの仕様書を指定形式で一括出力する
    ExportTableSpecs {
        /// `(owner, table_name, comments)` 一覧
        targets: Vec<(String, String, String)>,
        /// 出力形式
        format: SpecExportFormat,
    },
    /// コード補完（`alias.` カラム補完）用に指定テーブルのカラムを取得する
    LoadCompletionColumns {
        /// スキーマ名
        owner: String,
        /// テーブル名
        table_name: String,
    },
    /// SQL ライブラリディレクトリを再走査する
    RefreshSqlLib,
    /// SQL ライブラリディレクトリをエクスプローラーで開く
    OpenSqlLibDir,
    /// SQL 実行履歴を全件クリアする
    ClearQueryHistory,
    /// DB 内 Grep（ソース・テーブル/カラム名・コメント横断検索）を実行する
    DbGrep {
        /// 検索対象スキーマ名（空なら全スキーマ）
        owner: String,
        /// 検索キーワード
        keyword: String,
    },
    /// 外部テーマ一覧を再読込する
    ReloadThemes,
    /// サンプル外部テーマ（`themes/nord_sample.toml`）を生成する
    GenerateSampleTheme,
    /// 手動での最新バージョン確認を要求する
    CheckForUpdates,
    /// バイナリ置換完了後のアプリ再起動を要求する
    RestartAfterUpdate,
    /// 未コミット確認後の強制終了実行
    ConfirmExitClose,
}

/// 長文テキスト・CLOB/JSON/XML・BLOB バイナリ編集ダイアログの UI 状態。
#[derive(Debug, Clone, Default)]
pub struct LobEditorState {
    /// ダイアログ表示フラグ
    pub open: bool,
    /// 対象論理行インデックス
    pub logical_row: usize,
    /// 対象列インデックス
    pub col: usize,
    /// カラム名
    pub col_name: String,
    /// 編集可能か（読み取り専用セッションや仮想列時は `false`）
    pub editable: bool,
    /// BLOB（バイナリ）モードか
    pub is_blob: bool,
    /// テキスト / CLOB / JSON / XML 編集バッファ
    pub text_buffer: String,
    /// BLOB バイナリデータバッファ
    pub blob_bytes: Vec<u8>,
}

/// グリッド表示カスタマイズ・インメモリフィルタ＆ソート・グリッド内検索・出力ダイアログの共通状態。
#[derive(Debug, Clone)]
pub struct GridViewState {
    /// グリッド内検索バー表示フラグ
    pub search_open: bool,
    /// グリッド内検索クエリ
    pub search_query: String,
    /// グリッド内検索で大文字・小文字を区別するか
    pub search_case_sensitive: bool,
    /// 現在フォーカス中の検索一致インデックス
    pub search_current_idx: usize,
    /// インメモリ行フィルタ文字列（空なら全行表示）
    pub filter_text: String,
    /// ソート対象列インデックス（`None` は元順）
    pub sort_col: Option<usize>,
    /// ソート昇順フラグ（`true`: 昇順、`false`: 降順）
    pub sort_ascending: bool,
    /// 左から固定表示（Freeze Panes）するデータ列数
    pub frozen_cols: usize,
    /// 非表示にしている列インデックス集合
    pub hidden_cols: HashSet<usize>,
    /// 列ごとのカスタム幅（自動調整やリセットで使用）
    pub col_widths: HashMap<usize, f32>,
    /// 列構成・幅変更時に `TableBuilder` ID を再生成するための世代番号
    pub layout_version: u64,
    /// セル内の不可視文字（スペース・タブ・改行）を可視化表示するか
    pub show_invisible_chars: bool,
    /// カスタムエクスポート（文字コード・囲み文字指定）ダイアログ表示フラグ
    pub custom_export_open: bool,
    /// カスタムエクスポート設定
    pub custom_export_options: ExportOptions,
    /// 連番入力ダイアログ表示フラグ（編集グリッド用）
    pub sequence_dialog_open: bool,
    /// 連番開始値
    pub sequence_start: i64,
    /// 連番増分ステップ
    pub sequence_step: i64,
    /// 連番接頭辞（空なら数値型として入力）
    pub sequence_prefix: String,
    /// 転置表示（単票ビューモード）が有効か
    pub transposed_mode: bool,
    /// 単票ビューで現在表示中の行インデックス
    pub transposed_row: usize,
    /// 長文テキスト・LOB 編集ダイアログ状態
    pub lob_editor: LobEditorState,
}

impl Default for GridViewState {
    fn default() -> Self {
        Self {
            search_open: false,
            search_query: String::new(),
            search_case_sensitive: false,
            search_current_idx: 0,
            filter_text: String::new(),
            sort_col: None,
            sort_ascending: true,
            frozen_cols: 0,
            hidden_cols: HashSet::new(),
            col_widths: HashMap::new(),
            layout_version: 0,
            show_invisible_chars: false,
            custom_export_open: false,
            custom_export_options: ExportOptions::default(),
            sequence_dialog_open: false,
            sequence_start: 1,
            sequence_step: 1,
            sequence_prefix: String::new(),
            transposed_mode: false,
            transposed_row: 0,
            lob_editor: LobEditorState::default(),
        }
    }
}

impl GridViewState {
    /// 新しい結果セットやテーブルを読み込んだ際にソート・非表示列・列幅をリセットする。
    pub fn reset_for_new_dataset(&mut self) {
        self.filter_text.clear();
        self.sort_col = None;
        self.sort_ascending = true;
        self.frozen_cols = 0;
        self.hidden_cols.clear();
        self.col_widths.clear();
        self.search_current_idx = 0;
        self.transposed_row = 0;
        self.lob_editor.open = false;
        self.layout_version = self.layout_version.wrapping_add(1);
    }
}

/// テーブル直接編集モードの状態（テーブルデータ・差分パッチ・選択矩形・インライン編集）。
#[derive(Debug, Clone)]
pub struct GridEditorState {
    /// 読み込んだテーブルデータと行識別キー
    pub table: ququ_core::EditableTableData,
    /// 差分変更および Undo/Redo スタック
    pub patch: ququ_core::GridPatch,
    /// フィルタ欄の WHERE 句入力文字列
    pub where_input: String,
    /// ソート欄の ORDER BY 句入力文字列
    pub order_input: String,
    /// 範囲選択の始点 `(display_row, col)`
    pub selection_anchor: Option<(usize, usize)>,
    /// 範囲選択の終点 `(display_row, col)`
    pub selection_focus: Option<(usize, usize)>,
    /// マウスドラッグによる複数セル範囲選択中かどうか
    pub is_selecting: bool,
    /// インライン編集中のセル座標 `(logical_row, col)`
    pub editing_cell: Option<(usize, usize)>,
    /// インライン編集中のテキストバッファ
    pub edit_buffer: String,
    /// 編集開始直後の初回フォーカス要求フラグ
    pub edit_just_started: bool,
}

impl GridEditorState {
    /// 読み込んだ [`ququ_core::EditableTableData`] から初期編集状態を構築する。
    pub fn from_table(table: ququ_core::EditableTableData) -> Self {
        let patch = ququ_core::GridPatch::new(table.result.row_count, table.columns.len());
        let where_input = table.where_clause.clone();
        let order_input = table.order_by.clone();
        Self {
            table,
            patch,
            where_input,
            order_input,
            selection_anchor: None,
            selection_focus: None,
            is_selecting: false,
            editing_cell: None,
            edit_buffer: String::new(),
            edit_just_started: false,
        }
    }

    /// 現在の矩形選択範囲 `(min_row, max_row, min_col, max_col)`（表示行基準）を返す。
    pub fn selected_rect(&self) -> Option<(usize, usize, usize, usize)> {
        let focus = self.selection_focus?;
        let anchor = self.selection_anchor.unwrap_or(focus);
        Some((
            anchor.0.min(focus.0),
            anchor.0.max(focus.0),
            anchor.1.min(focus.1),
            anchor.1.max(focus.1),
        ))
    }

    /// 選択範囲内のセル統計情報を計算する。
    pub fn selection_stats(&self) -> Option<ququ_core::SelectionStats> {
        let (r0, r1, c0, c1) = self.selected_rect()?;
        let display_rows = self.patch.display_rows();
        let mut cells = Vec::new();
        for disp_row in r0..=r1 {
            let Some(kind) = display_rows.get(disp_row) else {
                continue;
            };
            let logical_row = match *kind {
                ququ_core::DisplayRowKind::Existing { logical_row, .. }
                | ququ_core::DisplayRowKind::Inserted { logical_row } => logical_row,
            };
            for col in c0..=c1 {
                if col < self.table.columns.len() {
                    cells.push(self.patch.cell_value(&self.table, logical_row, col));
                }
            }
        }
        if cells.is_empty() {
            return None;
        }
        Some(ququ_core::compute_selection_stats(cells))
    }
}

/// QuQuSQL GUI 全体のアプリケーション状態。
pub struct UiState {
    /// Cargo.toml からビルド時に埋め込まれるアプリバージョン（ハードコーディング禁止）
    pub app_version: String,
    /// アプリ全体設定
    pub config: AppConfig,
    /// ウィンドウサイズ・ペイン分割比率
    pub window_state: WindowState,
    /// 設定ファイル保存パス
    pub storage: Option<StoragePaths>,
    /// 登録済み接続プロファイル一覧
    pub profiles: Vec<ConnectionProfile>,

    /// 現在接続中のプロファイル
    pub active_profile: Option<ConnectionProfile>,
    /// 接続先情報文字列
    pub db_info: Option<String>,
    /// 現在のセッションが読み取り専用状態か
    pub read_only_session: bool,
    /// 未コミット操作件数
    pub uncommitted_count: usize,
    /// 非同期 DB 処理実行中フラグ
    pub busy: bool,

    /// 開いている SQL エディタタブ一覧
    pub tabs: Vec<SqlTab>,
    /// アクティブなタブのインデックス
    pub active_tab: usize,
    /// タブバーの横スクロールオフセット
    pub tab_scroll_offset: f32,
    /// 次に割り当てるタブ ID
    pub next_tab_id: usize,
    /// 検索・置換パネル状態
    pub find_replace: FindReplaceState,
    /// SQL エディタ高度化オプション（ルーラー・不可視文字・矩形選択）
    pub editor_opts: EditorOptions,
    /// コード補完＆パラメータヒント状態
    pub completion: CompletionState,
    /// バインド変数入力モーダル状態
    pub bind_dialog: BindDialogState,

    /// 左下ペインの選択中サブタブ
    pub bottom_tab: BottomTab,
    /// SQL 実行ログ一覧
    pub logs: Vec<QueryLogEntry>,
    /// 最新の実行計画（Explain Plan）出力テキスト
    pub explain_plan_text: String,
    /// 永続化された SQL 実行履歴一覧
    pub query_history: Vec<QueryHistoryEntry>,
    /// SQL 実行履歴の検索フィルタ
    pub history_filter: String,
    /// SQL ライブラリのツリーノード一覧
    pub sql_lib_nodes: Vec<SqlLibNode>,
    /// SQL ライブラリの検索フィルタ
    pub sql_lib_filter: String,
    /// DB 内 Grep 検索キーワード
    pub db_grep_keyword: String,
    /// DB 内 Grep 結果ヒット一覧
    pub db_grep_hits: Vec<DbGrepHit>,
    /// 現在適用中の外部カスタムテーマ（未選択時は `None`）
    pub custom_theme: Option<CustomThemeFile>,
    /// `themes/*.toml` で利用可能な外部テーマ名一覧
    pub available_themes: Vec<String>,
    /// 最新の SELECT 結果セット
    pub result: Option<ResultSet>,
    /// 結果グリッドで選択中の終点セル `(row, col)`
    pub selected_cell: Option<(usize, usize)>,
    /// 結果グリッドで矩形選択する際の始点セル `(row, col)`
    pub selection_anchor: Option<(usize, usize)>,
    /// 結果グリッド上でマウスドラッグによる範囲選択中かどうか
    pub grid_selecting: bool,
    /// フィルタ・ソート・列非表示を反映済みの結果グリッド選択集計キャッシュ
    pub readonly_selection_stats_cache: Option<ququ_core::SelectionStats>,
    /// テーブル直接編集モードの状態（有効時はこちらを優先描画する）
    pub grid_editor: Option<GridEditorState>,
    /// グリッド表示カスタマイズ・インメモリ検索／フィルタ／ソート状態
    pub grid_view: GridViewState,
    /// テーブル編集グリッドの WHERE / ORDER BY 抽出条件履歴
    pub filter_history: FilterHistory,
    /// エラーログクリック等で予約されたエディタジャンプ先（1 始まりの `(line, col)`）
    pub pending_editor_jump: Option<(usize, usize)>,

    /// スキーマ一覧
    pub owners: Vec<String>,
    /// 選択中スキーマ
    pub selected_owner: String,
    /// 選択中オブジェクト種別
    pub selected_object_type: ObjectType,
    /// オブジェクト一覧のフィルタ文字列
    pub object_filter: String,
    /// 取得済みオブジェクト一覧
    pub objects: Vec<SchemaObject>,
    /// 選択中のオブジェクトインデックス（詳細ペイン表示対象）
    pub selected_object_idx: Option<usize>,
    /// 複数選択中のオブジェクトインデックス集合（仕様書一括出力用）
    pub selected_object_indices: HashSet<usize>,

    /// オブジェクト詳細ペインの選択中タブ
    pub active_detail_tab: ObjectDetailTab,
    /// カラム・詳細ペインのフィルタ文字列
    pub column_filter: String,
    /// 選択中オブジェクトのカラム一覧
    pub columns: Vec<ColumnDetail>,
    /// 選択中オブジェクトのインデックス一覧
    pub detail_indexes: Vec<IndexDetail>,
    /// 選択中オブジェクトの制約一覧
    pub detail_constraints: Vec<ConstraintDetail>,
    /// 選択中オブジェクトの被参照制約一覧（`R_Constraint`）
    pub detail_r_constraints: Vec<ConstraintDetail>,
    /// 選択中オブジェクトのトリガ一覧
    pub detail_triggers: Vec<TriggerDetail>,
    /// 選択中オブジェクトの権限一覧
    pub detail_privileges: Vec<PrivilegeDetail>,
    /// 選択中オブジェクトの DDL 定義テキスト
    pub detail_ddl: String,
    /// カラム詳細ペインで選択中のカラムインデックス
    pub selected_column_idx: Option<usize>,
    /// カラム読込完了後に全項目 SELECT 文を挿入待ちのテーブル名
    pub pending_select_insert_table: Option<String>,

    /// 接続・ログインダイアログ状態
    pub login_dialog: LoginDialogState,
    /// 設定ダイアログ状態
    pub settings_dialog: SettingsDialogState,
    /// バージョン情報ダイアログ表示フラグ
    pub show_version_dialog: bool,
    /// データベース情報ダイアログの表示状態。
    pub show_db_info_dialog: bool,
    /// SQL ライブラリポップアップダイアログの表示状態。
    pub show_sql_lib_dialog: bool,
    /// 接続中データベースから取得済みの詳細情報スナップショット。
    pub db_info_snapshot: Option<ququ_core::DbInfoSnapshot>,
    /// データベース詳細情報の取得中フラグ。
    pub db_info_loading: bool,
    /// 表示中の安全確認モーダル
    pub confirm_modal: Option<ConfirmModal>,
    /// 終了確認中フラグ
    pub pending_exit: bool,
    /// 未コミット警告承認後の強制終了許可フラグ
    pub allow_force_exit: bool,
    /// ステータスバーの一時通知メッセージ
    pub status_notice: Option<String>,
}

impl UiState {
    /// 初期状態を構築する（バージョンは `CARGO_PKG_VERSION` から取得）。
    pub fn new(
        config: AppConfig,
        window_state: WindowState,
        profiles: Vec<ConnectionProfile>,
        storage: Option<StoragePaths>,
    ) -> Self {
        let initial_tab = SqlTab::new_with_format(
            1,
            "Query1.sql",
            "-- QuQuSQL へようこそ！\n-- Ctrl+Enter または F5 でカーソル位置の SQL を実行します。\n",
            &config.default_encoding,
            &config.default_line_ending,
        );

        let default_selected = profiles.first().map(|p| p.id.clone());
        let filter_history = storage
            .as_ref()
            .map(StoragePaths::load_filter_history)
            .unwrap_or_default();
        let sql_lib_nodes = storage
            .as_ref()
            .map(|s| scan_sql_lib_dir(&s.sql_lib_dir()))
            .unwrap_or_default();
        let available_themes = storage
            .as_ref()
            .map(StoragePaths::list_theme_names)
            .unwrap_or_default();
        let custom_theme = storage
            .as_ref()
            .and_then(|s| s.load_custom_theme(&config.theme_name));
        let login_dialog = LoginDialogState {
            open: true,
            selected_profile_id: default_selected,
            production_expanded: !config.collapse_production_connections,
            ..Default::default()
        };

        Self {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            config,
            window_state,
            storage,
            profiles,
            active_profile: None,
            db_info: None,
            read_only_session: true,
            uncommitted_count: 0,
            busy: false,
            tabs: vec![initial_tab],
            active_tab: 0,
            tab_scroll_offset: 0.0,
            next_tab_id: 2,
            find_replace: FindReplaceState::default(),
            editor_opts: EditorOptions::default(),
            completion: CompletionState::default(),
            bind_dialog: BindDialogState::default(),
            bottom_tab: BottomTab::Log,
            logs: Vec::new(),
            explain_plan_text: String::new(),
            query_history: Vec::new(),
            history_filter: String::new(),
            sql_lib_nodes,
            sql_lib_filter: String::new(),
            db_grep_keyword: String::new(),
            db_grep_hits: Vec::new(),
            custom_theme,
            available_themes,
            result: None,
            selected_cell: None,
            selection_anchor: None,
            grid_selecting: false,
            readonly_selection_stats_cache: None,
            grid_editor: None,
            grid_view: GridViewState::default(),
            filter_history,
            pending_editor_jump: None,
            owners: Vec::new(),
            selected_owner: String::new(),
            selected_object_type: ObjectType::Table,
            object_filter: String::new(),
            objects: Vec::new(),
            selected_object_idx: None,
            selected_object_indices: HashSet::new(),
            active_detail_tab: ObjectDetailTab::Column,
            column_filter: String::new(),
            columns: Vec::new(),
            detail_indexes: Vec::new(),
            detail_constraints: Vec::new(),
            detail_r_constraints: Vec::new(),
            detail_triggers: Vec::new(),
            detail_privileges: Vec::new(),
            detail_ddl: String::new(),
            selected_column_idx: None,
            pending_select_insert_table: None,
            login_dialog,
            settings_dialog: SettingsDialogState::default(),
            show_version_dialog: false,
            show_db_info_dialog: false,
            show_sql_lib_dialog: false,
            db_info_snapshot: None,
            db_info_loading: false,
            confirm_modal: None,
            pending_exit: false,
            allow_force_exit: false,
            status_notice: None,
        }
    }

    /// 現在アクティブなタブへの不変参照を返す。
    pub fn active_tab_ref(&self) -> Option<&SqlTab> {
        self.tabs.get(self.active_tab)
    }

    /// 現在アクティブなタブへの可変参照を返す。
    pub fn active_tab_mut(&mut self) -> Option<&mut SqlTab> {
        self.tabs.get_mut(self.active_tab)
    }

    /// 新しい空の SQL タブを追加してフォーカスを移す。
    pub fn add_new_tab(&mut self) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let tab = SqlTab::new_with_format(
            id,
            format!("Query{id}.sql"),
            "",
            &self.config.default_encoding,
            &self.config.default_line_ending,
        );
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
    }

    /// 指定タイトル・本文を持つ新しい SQL タブを追加してフォーカスを移す。
    pub fn add_tab_with_content(
        &mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        dirty: bool,
    ) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut tab = SqlTab::new_with_format(
            id,
            title,
            text,
            &self.config.default_encoding,
            &self.config.default_line_ending,
        );
        tab.dirty = dirty;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
    }

    /// 指定インデックスのタブを複製して直後に挿入し、フォーカスを移す。
    ///
    /// 複製直後は元ファイルへの上書きを防ぐため `file_path` を持たせず `dirty = true` とする。
    pub fn duplicate_tab(&mut self, index: usize) {
        let Some(src) = self.tabs.get(index).cloned() else {
            return;
        };
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut copy = SqlTab::new_with_format(
            id,
            format!("{}_copy", src.title),
            src.text,
            &src.encoding,
            &src.line_ending,
        );
        copy.dirty = true;
        let insert_pos = (index + 1).min(self.tabs.len());
        self.tabs.insert(insert_pos, copy);
        self.active_tab = insert_pos;
    }

    /// 指定インデックスのタブを左へ 1 つ移動する。
    ///
    /// 移動元または隣接先がアクティブタブである場合、`active_tab` インデックスも同期して追従させる。
    pub fn move_tab_left(&mut self, index: usize) {
        if index > 0 && index < self.tabs.len() {
            self.tabs.swap(index - 1, index);
            if self.active_tab == index {
                self.active_tab = index - 1;
            } else if self.active_tab == index - 1 {
                self.active_tab = index;
            }
        }
    }

    /// 指定インデックスのタブを右へ 1 つ移動する。
    ///
    /// 移動元または隣接先がアクティブタブである場合、`active_tab` インデックスも同期して追従させる。
    pub fn move_tab_right(&mut self, index: usize) {
        if index + 1 < self.tabs.len() {
            self.tabs.swap(index, index + 1);
            if self.active_tab == index {
                self.active_tab = index + 1;
            } else if self.active_tab == index + 1 {
                self.active_tab = index;
            }
        }
    }

    /// 指定インデックスのタブを閉じる（最後の 1 タブは閉じない）。
    ///
    /// タブ削除後に `active_tab` が範囲外になった場合は末尾タブへクランプする。
    pub fn close_tab(&mut self, index: usize) {
        if self.tabs.len() <= 1 || index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
    }

    /// アクティブな SQL エディタのカーソル位置へテキストを挿入する。
    /// モーダルまたは操作を遮断するポップアップが表示中かどうかを返す。
    pub fn has_blocking_modal(&self) -> bool {
        self.confirm_modal.is_some()
            || self.login_dialog.open
            || self.settings_dialog.open
            || self.bind_dialog.open
            || self.show_version_dialog
            || self.show_db_info_dialog
            || self.show_sql_lib_dialog
            || self.grid_view.lob_editor.open
            || self.grid_view.custom_export_open
            || self.grid_view.sequence_dialog_open
    }

    /// 現在アクティブな SQL タブのカーソル位置へ文字列を挿入し、未保存マークを付ける。
    pub fn insert_into_active_editor(&mut self, snippet: &str) {
        if let Some(tab) = self.active_tab_mut() {
            let mut pos = tab.cursor_byte_offset.min(tab.text.len());
            while pos > 0 && !tab.text.is_char_boundary(pos) {
                pos -= 1;
            }
            tab.text.insert_str(pos, snippet);
            tab.cursor_byte_offset = pos + snippet.len();
            tab.dirty = true;
        }
    }

    /// 現在接続中のプロファイルが本番環境かどうかを返す。
    pub fn is_production(&self) -> bool {
        self.active_profile
            .as_ref()
            .is_some_and(|p| p.env == EnvironmentTier::Production)
    }

    /// 未保存（`dirty == true`）の SQL タブタイトル一覧を返す。
    pub fn dirty_tab_titles(&self) -> Vec<String> {
        self.tabs
            .iter()
            .filter(|t| t.dirty)
            .map(|t| t.title.clone())
            .collect()
    }

    /// 未コミット変更・未保存 SQL タブ・未適用のグリッド編集が存在するかを返す（終了確認ガード用）。
    pub fn has_unsaved_work(&self) -> bool {
        self.uncommitted_count > 0
            || self.tabs.iter().any(|t| t.dirty)
            || self
                .grid_editor
                .as_ref()
                .is_some_and(|ge| ge.patch.has_changes())
    }

    /// 実行ログエントリを追加する（最大 500 件まで保持）。
    pub fn push_log(
        &mut self,
        sql: String,
        summary: String,
        is_error: bool,
        elapsed_ms: Option<u64>,
    ) {
        let timestamp = chrono::Local::now().format("%Y/%m/%d %H:%M:%S").to_string();
        self.logs.push(QueryLogEntry {
            timestamp,
            sql,
            summary,
            is_error,
            elapsed_ms,
        });
        if self.logs.len() > 500 {
            let drain = self.logs.len() - 500;
            self.logs.drain(0..drain);
        }
    }

    /// 環境区分と接続先・アクティブタブ名を含むウィンドウタイトル文字列を生成する。
    pub fn window_title(&self) -> String {
        let tab_label = self
            .active_tab_ref()
            .map(|t| {
                if t.dirty {
                    format!("{} *", t.title)
                } else {
                    t.title.clone()
                }
            })
            .unwrap_or_else(|| "Query".to_string());

        match &self.active_profile {
            Some(p) => format!(
                "{} {} ({}) - QuQuSQL - [{}]",
                p.env.badge_text(),
                p.name,
                p.display_target(),
                tab_label
            ),
            None => format!("(未接続) - QuQuSQL - [{tab_label}]"),
        }
    }

    /// 現在表示中のグリッド（OSqlGrid または SQL 結果グリッド）における選択矩形の統計情報を返す。
    pub fn active_selection_stats(&self) -> Option<ququ_core::SelectionStats> {
        if let Some(ge) = &self.grid_editor {
            return ge.selection_stats();
        }
        self.readonly_selection_stats_cache.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_state() -> UiState {
        UiState::new(
            AppConfig::default(),
            WindowState::default(),
            Vec::new(),
            None,
        )
    }

    #[test]
    fn tab_add_duplicate_move_and_close_update_active_index() {
        let mut st = make_state();
        assert_eq!(st.tabs.len(), 1);
        assert_eq!(st.active_tab, 0);

        // タブ追加（空タブ・内容指定タブ）
        st.add_new_tab();
        assert_eq!(st.tabs.len(), 2);
        assert_eq!(st.active_tab, 1);
        assert_eq!(st.tabs[1].title, "Query2.sql");

        st.add_tab_with_content("Custom.sql", "SELECT 42;", true);
        assert_eq!(st.tabs.len(), 3);
        assert_eq!(st.active_tab, 2);
        assert!(st.tabs[2].dirty);

        // タブ複製（直後に挿入され dirty = true, file_path = None になる）
        st.duplicate_tab(0);
        assert_eq!(st.tabs.len(), 4);
        assert_eq!(st.active_tab, 1);
        assert_eq!(st.tabs[1].title, "Query1.sql_copy");
        assert!(st.tabs[1].dirty);
        assert!(st.tabs[1].file_path.is_none());

        // 範囲外インデックスの複製は無視される
        st.duplicate_tab(99);
        assert_eq!(st.tabs.len(), 4);

        // 右移動・左移動でアクティブタブ追従と境界ガードを確認
        st.move_tab_right(1);
        assert_eq!(st.active_tab, 2);
        assert_eq!(st.tabs[2].title, "Query1.sql_copy");

        // 隣接タブ側を動かした際も active_tab が追従する
        st.move_tab_left(2);
        assert_eq!(st.active_tab, 1);
        st.move_tab_right(0); // 0 と 1 を入れ替え → active_tab は 1 から 0 へ
        assert_eq!(st.active_tab, 0);

        // 左端・右端を超えた移動は無操作
        st.move_tab_left(0);
        assert_eq!(st.active_tab, 0);
        st.move_tab_right(3);
        assert_eq!(st.active_tab, 0);

        // 末尾削除時の active_tab クランプと最後の 1 タブ保護
        st.active_tab = 3;
        st.close_tab(3);
        assert_eq!(st.tabs.len(), 3);
        assert_eq!(st.active_tab, 2);

        st.close_tab(0);
        st.close_tab(0);
        assert_eq!(st.tabs.len(), 1);
        // 最後の 1 タブは閉じられない
        st.close_tab(0);
        assert_eq!(st.tabs.len(), 1);
        assert_eq!(st.active_tab, 0);
    }

    #[test]
    fn unsaved_work_detects_dirty_tabs_and_uncommitted_changes() {
        let mut st = make_state();
        assert!(!st.has_unsaved_work());
        assert!(st.dirty_tab_titles().is_empty());

        // 未コミット変更のみある場合
        st.uncommitted_count = 2;
        assert!(st.has_unsaved_work());
        assert!(st.dirty_tab_titles().is_empty());

        // 未コミットが 0 でも dirty タブがあれば true
        st.uncommitted_count = 0;
        st.insert_into_active_editor("SELECT 1;");
        assert!(st.has_unsaved_work());
        assert_eq!(st.dirty_tab_titles(), vec!["Query1.sql"]);
        assert!(st.window_title().contains("Query1.sql *"));

        // 保存済みに戻すと再び false
        st.tabs[0].dirty = false;
        assert!(!st.has_unsaved_work());
        assert!(st.dirty_tab_titles().is_empty());
    }

    #[test]
    fn push_log_caps_entries_at_500_and_window_title_shows_profile_badge() {
        let mut st = make_state();
        assert!(st.window_title().starts_with("(未接続) - QuQuSQL"));

        let mut prof =
            ConnectionProfile::new_template(EnvironmentTier::Production, ququ_core::DbType::Oracle);
        prof.name = "PROD_DB".to_string();
        prof.host = "prod.example".to_string();
        prof.service_name = "ORCL".to_string();
        st.active_profile = Some(prof);
        assert!(st.is_production());
        let title = st.window_title();
        assert!(title.contains("PROD_DB"));
        assert!(title.contains("QuQuSQL"));

        for i in 0..520 {
            st.push_log(format!("SELECT {i}"), "ok".to_string(), false, Some(1));
        }
        assert_eq!(st.logs.len(), 500);
        assert_eq!(st.logs.first().unwrap().sql, "SELECT 20");
        assert_eq!(st.logs.last().unwrap().sql, "SELECT 519");
    }
}
