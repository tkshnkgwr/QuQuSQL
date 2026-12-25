//! 接続プロファイル・アプリケーション設定・ウィンドウ状態・保存パスの管理モジュール。

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// 接続先の環境区分。視覚識別および安全ガード（確認ダイアログ・Read-Only 初期接続）と連動する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EnvironmentTier {
    /// ローカル環境（検証用 DB 等）
    #[default]
    Local,
    /// 開発環境
    Development,
    /// 検証環境（ステージング）
    Staging,
    /// 本番環境（誤操作防止ガードが最大レベルで有効になる）
    Production,
}

impl EnvironmentTier {
    /// すべての環境区分の一覧を返す。
    pub fn all() -> &'static [Self] {
        &[
            Self::Local,
            Self::Development,
            Self::Staging,
            Self::Production,
        ]
    }

    /// UI 表示用の日本語ラベルを返す。
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "ローカル",
            Self::Development => "開発",
            Self::Staging => "検証",
            Self::Production => "本番",
        }
    }

    /// タイトルバーやバッジに表示する識別テキストを返す。
    pub fn badge_text(self) -> &'static str {
        match self {
            Self::Local => "[ローカル]",
            Self::Development => "[開発]",
            Self::Staging => "[検証]",
            Self::Production => "[⚠ 本番]",
        }
    }

    /// 環境区分に応じた推奨アクセントカラー（HEX 文字列）を返す。
    pub fn default_accent_hex(self) -> &'static str {
        match self {
            Self::Local => "#2DA44E",
            Self::Development => "#2F81F7",
            Self::Staging => "#BF8700",
            Self::Production => "#D1242F",
        }
    }

    /// 環境区分に応じた初期読み取り専用フラグの推奨値を返す（本番は `true`）。
    pub fn default_read_only(self) -> bool {
        matches!(self, Self::Production)
    }

    /// コミット時の確認ダイアログ表示の初期値を返す。
    pub fn default_confirm_on_commit(self) -> bool {
        matches!(self, Self::Staging | Self::Production)
    }

    /// DML / DDL 実行時の確認ダイアログ表示の初期値を返す。
    pub fn default_confirm_on_dml_ddl(self) -> bool {
        matches!(self, Self::Staging | Self::Production)
    }

    /// 本番環境かどうかを判定する。
    pub fn is_production(self) -> bool {
        matches!(self, Self::Production)
    }
}

/// 対応している RDBMS の種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DbType {
    /// ローカル検証用 SQLite
    #[default]
    Sqlite,
    /// Pure Rust ドライバ経由の Oracle Database
    Oracle,
    /// Pure Rust ドライバ経由の PostgreSQL（Phase 5-1 以降で接続実装予定）
    Postgres,
    /// Pure Rust ドライバ経由の MySQL / MariaDB（Phase 5-2 以降で接続実装予定）
    Mysql,
    /// Pure Rust ドライバ経由の SQL Server（Phase 5-3 以降で接続実装予定）
    Mssql,
}

impl DbType {
    /// 対応しているすべての RDBMS 種別一覧を返す。
    pub fn all() -> &'static [Self] {
        &[
            Self::Sqlite,
            Self::Oracle,
            Self::Postgres,
            Self::Mysql,
            Self::Mssql,
        ]
    }

    /// UI 表示用の RDBMS 名を返す。
    pub fn label(self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
            Self::Oracle => "Oracle",
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL",
            Self::Mssql => "SQL Server",
        }
    }

    /// この DB 種別に対応する SQL 方言を返す。
    pub fn to_dialect(self) -> crate::SqlDialect {
        match self {
            Self::Sqlite => crate::SqlDialect::Sqlite,
            Self::Oracle => crate::SqlDialect::Oracle,
            Self::Postgres => crate::SqlDialect::Postgres,
            Self::Mysql => crate::SqlDialect::Mysql,
            Self::Mssql => crate::SqlDialect::Mssql,
        }
    }

    /// 既定の接続ポート番号を返す（ファイルベースの SQLite は `0`）。
    pub fn default_port(self) -> u16 {
        match self {
            Self::Sqlite => 0,
            Self::Oracle => 1521,
            Self::Postgres => 5432,
            Self::Mysql => 3306,
            Self::Mssql => 1433,
        }
    }

    /// 接続時にパスワード入力が必要かどうかを返す。
    pub fn requires_password(self) -> bool {
        !matches!(self, Self::Sqlite)
    }

    /// ファイルベース（ローカルファイルパス指定）の DB かどうかを返す。
    pub fn is_file_based(self) -> bool {
        matches!(self, Self::Sqlite)
    }
}

/// TLS / SSL 接続モード（PostgreSQL / MySQL / SQL Server 共通）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SslMode {
    /// 暗号化を使用しない
    Disable,
    /// 可能であれば TLS を使用し、未対応なら平文接続を許容する
    #[default]
    Prefer,
    /// TLS 接続を必須とする
    Require,
}

impl SslMode {
    /// すべての SSL モード一覧を返す。
    pub fn all() -> &'static [Self] {
        &[Self::Disable, Self::Prefer, Self::Require]
    }

    /// UI 表示用のラベルを返す。
    pub fn label(self) -> &'static str {
        match self {
            Self::Disable => "無効 (Disable)",
            Self::Prefer => "優先 (Prefer)",
            Self::Require => "必須 (Require)",
        }
    }
}

/// Oracle への接続方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OracleConnectMode {
    /// ホスト・ポート・サービス名を直接指定する接続方式
    #[default]
    Direct,
    /// `tnsnames.ora` のエイリアス名で接続する方式
    Tns,
}

/// 接続プロファイル。
///
/// セキュリティ方針によりパスワードは絶対に保持・ディスク保存しない。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionProfile {
    /// プロファイル一意 ID
    pub id: String,
    /// 表示名
    pub name: String,
    /// 環境区分（本番・検証・開発・ローカル）
    #[serde(default)]
    pub env: EnvironmentTier,
    /// RDBMS 種別
    #[serde(default)]
    pub db_type: DbType,
    /// Oracle 接続方式
    #[serde(default)]
    pub connect_mode: OracleConnectMode,
    /// Oracle ホスト名
    #[serde(default)]
    pub host: String,
    /// Oracle ポート番号
    #[serde(default = "default_oracle_port")]
    pub port: u16,
    /// Oracle サービス名
    #[serde(default)]
    pub service_name: String,
    /// TNS エイリアス名
    #[serde(default)]
    pub tns_name: String,
    /// SQLite データベースファイルパス（`:memory:` も可）
    #[serde(default)]
    pub file_path: String,
    /// 接続先データベース名（PostgreSQL / MySQL / SQL Server 用）
    #[serde(default)]
    pub database: String,
    /// TLS / SSL 接続モード（PostgreSQL / MySQL / SQL Server 用）
    #[serde(default)]
    pub ssl_mode: SslMode,
    /// 自己署名証明書等のサーバー証明書検証をスキップするか（検証環境向けオプトイン）
    #[serde(default)]
    pub trust_server_certificate: bool,
    /// SQL Server 名前付きインスタンス名（省略時はホスト・ポートで接続）
    #[serde(default)]
    pub instance_name: String,
    /// 接続ユーザー名
    #[serde(default)]
    pub username: String,
    /// 初期接続を強制読み取り専用にするか
    #[serde(default)]
    pub read_only: bool,
    /// UI アクセントカラー（HEX 形式）
    #[serde(default)]
    pub accent_color: String,
    /// コミット実行前に確認ダイアログを出すか
    #[serde(default)]
    pub confirm_on_commit: bool,
    /// DML / DDL 実行前に確認ダイアログを出すか
    #[serde(default)]
    pub confirm_on_dml_ddl: bool,
}

fn default_oracle_port() -> u16 {
    1521
}

impl ConnectionProfile {
    /// 環境区分と DB 種別に応じたデフォルト値を持つ新規プロファイルを生成する。
    pub fn new_template(env: EnvironmentTier, db_type: DbType) -> Self {
        Self {
            id: format!("conn-{}", chrono::Local::now().format("%Y%m%d%H%M%S%3f")),
            name: match db_type {
                DbType::Sqlite => "新規SQLite接続".to_string(),
                DbType::Oracle => "新規Oracle接続".to_string(),
                DbType::Postgres => "新規PostgreSQL接続".to_string(),
                DbType::Mysql => "新規MySQL接続".to_string(),
                DbType::Mssql => "新規SQL Server接続".to_string(),
            },
            env,
            db_type,
            connect_mode: OracleConnectMode::Direct,
            host: "127.0.0.1".to_string(),
            port: db_type.default_port(),
            service_name: if db_type == DbType::Oracle {
                "FREEPDB1".to_string()
            } else {
                String::new()
            },
            tns_name: String::new(),
            file_path: String::new(),
            database: match db_type {
                DbType::Postgres => "postgres".to_string(),
                DbType::Mssql => "master".to_string(),
                _ => String::new(),
            },
            ssl_mode: SslMode::default(),
            trust_server_certificate: false,
            instance_name: String::new(),
            username: String::new(),
            read_only: env.default_read_only(),
            accent_color: env.default_accent_hex().to_string(),
            confirm_on_commit: env.default_confirm_on_commit(),
            confirm_on_dml_ddl: env.default_confirm_on_dml_ddl(),
        }
    }

    /// 指定した環境区分の推奨プリセット（色・安全ガード）をプロファイルへ適用する。
    pub fn apply_env_presets(&mut self, env: EnvironmentTier) {
        self.env = env;
        self.accent_color = env.default_accent_hex().to_string();
        self.read_only = env.default_read_only();
        self.confirm_on_commit = env.default_confirm_on_commit();
        self.confirm_on_dml_ddl = env.default_confirm_on_dml_ddl();
    }

    /// タイトルバーやステータスバーに表示する接続先識別文字列を生成する。
    pub fn display_target(&self) -> String {
        match self.db_type {
            DbType::Sqlite => {
                if self.file_path.trim().is_empty() || self.file_path == ":memory:" {
                    ":memory:".to_string()
                } else {
                    Path::new(&self.file_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&self.file_path)
                        .to_string()
                }
            }
            DbType::Oracle => {
                let db = match self.connect_mode {
                    OracleConnectMode::Direct => {
                        if self.service_name.is_empty() {
                            format!("{}:{}", self.host, self.port)
                        } else {
                            self.service_name.clone()
                        }
                    }
                    OracleConnectMode::Tns => self.tns_name.clone(),
                };
                if self.username.is_empty() {
                    db
                } else {
                    format!("{}@{}", self.username, db)
                }
            }
            DbType::Postgres | DbType::Mysql | DbType::Mssql => {
                let host_part =
                    if self.db_type == DbType::Mssql && !self.instance_name.trim().is_empty() {
                        format!("{}\\{}", self.host, self.instance_name.trim())
                    } else if self.port > 0 {
                        format!("{}:{}", self.host, self.port)
                    } else {
                        self.host.clone()
                    };
                let target = if self.database.trim().is_empty() {
                    host_part
                } else {
                    format!("{host_part}/{}", self.database.trim())
                };
                if self.username.is_empty() {
                    target
                } else {
                    format!("{}@{target}", self.username)
                }
            }
        }
    }
}

/// 接続時のみメモリ上で扱う認証情報（`Drop` 時に内容をゼロクリアする）。
#[derive(Clone, Default)]
pub struct ConnectCredentials {
    /// 都度入力されたパスワード
    pub password: Option<String>,
}

impl std::fmt::Debug for ConnectCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectCredentials")
            .field("password", &self.password.as_ref().map(|_| "***"))
            .finish()
    }
}

impl Drop for ConnectCredentials {
    fn drop(&mut self) {
        if let Some(ref mut pw) = self.password {
            // 安全のためメモリ上のパスワードを 0 で上書きしてから解放する
            // SAFETY: 書き込む値 `0u8` は有効な ASCII/UTF-8 バイト（NUL）であり、
            // 直後に `pw.clear()` で長さを 0 に戻すため `String` の UTF-8 不変条件を破らない。
            unsafe {
                for b in pw.as_bytes_mut() {
                    std::ptr::write_volatile(b, 0);
                }
            }
            pw.clear();
        }
    }
}

/// `connections.toml` のルート構造。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionsFile {
    /// 登録済み接続プロファイル一覧
    #[serde(default)]
    pub connections: Vec<ConnectionProfile>,
}

impl Default for ConnectionsFile {
    fn default() -> Self {
        let mut memory_sqlite =
            ConnectionProfile::new_template(EnvironmentTier::Local, DbType::Sqlite);
        memory_sqlite.id = "default-sqlite-memory".to_string();
        memory_sqlite.name = "インメモリ検証 (SQLite)".to_string();
        memory_sqlite.file_path = ":memory:".to_string();

        Self {
            connections: vec![memory_sqlite],
        }
    }
}

/// `config.toml` の `[keymap]` セクションで主要ショートカットをカスタマイズするための設定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeymapConfig {
    /// 単文 SQL 実行（既定: `F5`、併せて `Ctrl+Enter` も常に動作）
    pub execute_sql: String,
    /// スクリプト一括実行（既定: `Ctrl+Shift+Enter`）
    pub execute_script: String,
    /// 実行計画表示（既定: `F9`）
    pub explain_plan: String,
    /// SQL 整形（既定: `Ctrl+Shift+F`）
    pub format_sql: String,
    /// 行コメントトグル（既定: `Ctrl+/`）
    pub toggle_comment: String,
    /// 検索バーを開く（既定: `Ctrl+F`）
    pub find: String,
    /// 置換バーを開く（既定: `Ctrl+H`）
    pub replace: String,
    /// オブジェクトブラウザ表示切替（既定: `F8`）
    pub toggle_browser: String,
    /// 設定ダイアログを開く（既定: `Ctrl+,`）
    pub open_settings: String,
}

impl Default for KeymapConfig {
    fn default() -> Self {
        Self {
            execute_sql: "F5".to_string(),
            execute_script: "Ctrl+Shift+Enter".to_string(),
            explain_plan: "F9".to_string(),
            format_sql: "Ctrl+Shift+F".to_string(),
            toggle_comment: "Ctrl+/".to_string(),
            find: "Ctrl+F".to_string(),
            replace: "Ctrl+H".to_string(),
            toggle_browser: "F8".to_string(),
            open_settings: "Ctrl+,".to_string(),
        }
    }
}

/// `themes/*.toml` から読み込む外部カスタムカラーテーマ定義。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomThemeFile {
    /// テーマ表示名
    pub name: String,
    /// ダークベースかライトベースか
    pub dark_mode: bool,
    /// エディタ背景色（`#RRGGBB`）
    pub editor_bg: Option<String>,
    /// ガター背景色
    pub editor_gutter_bg: Option<String>,
    /// ガター文字色
    pub editor_gutter_fg: Option<String>,
    /// SQL キーワード色
    pub keyword: Option<String>,
    /// 文字列リテラル色
    pub string_lit: Option<String>,
    /// 数値リテラル色
    pub number_lit: Option<String>,
    /// コメント色
    pub comment: Option<String>,
    /// バインド変数色
    pub bind_var: Option<String>,
    /// 演算子・記号色
    pub operator: Option<String>,
    /// 通常識別子・本文文字色
    pub identifier: Option<String>,
    /// NULL 表示色
    pub null_fg: Option<String>,
    /// グリッド選択セル背景色
    pub grid_selected_bg: Option<String>,
}

/// `config.toml` に保存するアプリケーション全体設定。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// 新規タブ作成時のデフォルト文字コード
    pub default_encoding: String,
    /// デフォルト改行コード
    pub default_line_ending: String,
    /// ダークテーマ有効フラグ
    pub dark_mode: bool,
    /// 外部カスタムテーマ名（`themes/<name>.toml`。空なら既定ライト/ダーク）
    pub theme_name: String,
    /// エディタのフォントサイズ
    pub font_size: f32,
    /// 大量レコード取得時の初期フェッチ上限行数（デフォルト 1,000 行）
    pub default_fetch_limit: usize,
    /// 日時データのデフォルト表示フォーマット
    pub date_format: String,
    /// `tnsnames.ora` を探索するディレクトリ／ファイルの手動指定パス
    pub tns_admin_path: String,
    /// `WHERE` 句なしの UPDATE / DELETE 実行時に確認ダイアログを出すか
    pub confirm_where_less_dml: bool,
    /// 接続一覧で本番環境セクションをデフォルトで折りたたむか
    pub collapse_production_connections: bool,
    /// SQL 実行ログを日別ファイルへ自動追記保存するか
    pub auto_save_log: bool,
    /// 起動時にバックグラウンドで最新バージョンの自動確認を行うか
    pub auto_check_updates: bool,
    /// プレリリース版（alpha / beta / rc）も更新対象に含めるか
    pub include_prerelease_updates: bool,
    /// ショートカットキー割り当て設定（`[keymap]`）
    pub keymap: KeymapConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            default_encoding: "utf-8".to_string(),
            default_line_ending: "crlf".to_string(),
            dark_mode: false,
            theme_name: String::new(),
            font_size: 13.5,
            default_fetch_limit: 1000,
            date_format: "YYYY-MM-DD HH:MM:SS".to_string(),
            tns_admin_path: String::new(),
            confirm_where_less_dml: true,
            collapse_production_connections: true,
            auto_save_log: false,
            auto_check_updates: true,
            include_prerelease_updates: true,
            keymap: KeymapConfig::default(),
        }
    }
}

/// ウィンドウサイズ・座標・最大化状態と各スプリットペインの分割比率。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    /// ウィンドウ幅
    pub width: f32,
    /// ウィンドウ高さ
    pub height: f32,
    /// ウィンドウ左上 X 座標（未保存時は `None`）
    pub x: Option<f32>,
    /// ウィンドウ左上 Y 座標（未保存時は `None`）
    pub y: Option<f32>,
    /// 最大化状態か
    pub maximized: bool,
    /// 左右スプリット比率（左ペインの幅割合）
    pub left_panel_ratio: f32,
    /// 左エリア上下スプリット比率（エディタ高さ割合）
    pub left_split_ratio: f32,
    /// 右エリア上下スプリット比率（オブジェクト一覧高さ割合）
    pub right_split_ratio: f32,
    /// 右側オブジェクトブラウザの表示状態
    pub show_browser: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 1280.0,
            height: 820.0,
            x: None,
            y: None,
            maximized: false,
            left_panel_ratio: 0.68,
            left_split_ratio: 0.56,
            right_split_ratio: 0.55,
            show_browser: true,
        }
    }
}

impl WindowState {
    /// マルチモニタ構成変更などでウィンドウが画面外へ迷子にならないよう座標を検証・補正する。
    ///
    /// # 引数
    /// - `monitor_size`: 現在のプライマリモニタ等の解像度 `(幅, 高さ)`（取得不可時は `None`）
    ///
    /// # 仕様
    /// - 極端に大きい負座標（Windows 最小化時の `-32000` 等）や非有限値は破棄して `None` を返す。
    /// - モニタ解像度が判明している場合は画面内に少なくとも 120×80 px 以上収まるようクランプする。
    ///
    /// # 使用例
    ///
    /// ```
    /// use ququ_core::WindowState;
    ///
    /// let ws = WindowState { x: Some(-32000.0), y: Some(-32000.0), ..Default::default() };
    /// assert_eq!(ws.sanitized_position(Some((1920.0, 1080.0))), None);
    /// ```
    pub fn sanitized_position(&self, monitor_size: Option<(f32, f32)>) -> Option<(f32, f32)> {
        let (x, y) = (self.x?, self.y?);
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        // Windows 最小化時の退避座標（-32000 など）や異常値を除外する
        if !(-4000.0..=16000.0).contains(&x) || !(-2000.0..=8000.0).contains(&y) {
            return None;
        }
        if let Some((mw, mh)) = monitor_size
            && mw >= 320.0
            && mh >= 240.0
        {
            let w = self.width.max(320.0);
            let min_visible_x = 120.0_f32.min(w);
            // タイトルバーが完全に画面外へ消えないよう Y は 0 以上に制限
            let clamped_x = x.clamp(-(w - min_visible_x), (mw - min_visible_x).max(0.0));
            let clamped_y = y.clamp(0.0, (mh - 80.0).max(0.0));
            return Some((clamped_x, clamped_y));
        }
        Some((x, y.max(0.0)))
    }
}

/// テーブル直接編集グリッドの `WHERE` / `ORDER BY` 抽出条件履歴（テーブルキーごとに保持）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterHistory {
    /// テーブルキー（`OWNER.TABLE` 小文字正規化）ごとの `WHERE` 句履歴（先頭が最新）
    pub where_by_table: std::collections::BTreeMap<String, Vec<String>>,
    /// テーブルキー（`OWNER.TABLE` 小文字正規化）ごとの `ORDER BY` 句履歴（先頭が最新）
    pub order_by_table: std::collections::BTreeMap<String, Vec<String>>,
}

impl FilterHistory {
    /// 1 テーブルあたり保持する履歴の最大件数。
    pub const MAX_PER_TABLE: usize = 20;

    /// `owner` と `table_name` から履歴マップ用の正規化キーを生成する。
    pub fn table_key(owner: &str, table_name: &str) -> String {
        if owner.trim().is_empty() {
            table_name.trim().to_ascii_lowercase()
        } else {
            format!(
                "{}.{}",
                owner.trim().to_ascii_lowercase(),
                table_name.trim().to_ascii_lowercase()
            )
        }
    }

    /// 指定テーブルの `WHERE` 句および `ORDER BY` 句を履歴の先頭へ記録する（空文字は無視・重複は先頭へ移動）。
    ///
    /// 1 テーブルあたりの最大保持件数は [`Self::MAX_PER_TABLE`]（20 件）です。
    ///
    /// # 使用例
    ///
    /// ```
    /// use ququ_core::FilterHistory;
    ///
    /// let mut hist = FilterHistory::default();
    /// hist.record("SCOTT", "EMP", "SAL > 1000", "EMPNO ASC");
    /// assert_eq!(hist.where_entries("scott", "emp"), &["SAL > 1000".to_string()]);
    /// ```
    pub fn record(&mut self, owner: &str, table_name: &str, where_clause: &str, order_by: &str) {
        let key = Self::table_key(owner, table_name);
        let w = where_clause.trim();
        if !w.is_empty() {
            push_unique_history(self.where_by_table.entry(key.clone()).or_default(), w);
        }
        let o = order_by.trim();
        if !o.is_empty() {
            push_unique_history(self.order_by_table.entry(key).or_default(), o);
        }
    }

    /// 指定テーブルの `WHERE` 句履歴スライスを返す。
    pub fn where_entries(&self, owner: &str, table_name: &str) -> &[String] {
        let key = Self::table_key(owner, table_name);
        self.where_by_table
            .get(&key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// 指定テーブルの `ORDER BY` 句履歴スライスを返す。
    pub fn order_entries(&self, owner: &str, table_name: &str) -> &[String] {
        let key = Self::table_key(owner, table_name);
        self.order_by_table
            .get(&key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

/// 履歴配列の先頭へ重複排除しながら追加し、最大件数で打ち切る補助関数。
fn push_unique_history(list: &mut Vec<String>, item: &str) {
    list.retain(|existing| existing != item);
    list.insert(0, item.to_string());
    if list.len() > FilterHistory::MAX_PER_TABLE {
        list.truncate(FilterHistory::MAX_PER_TABLE);
    }
}

/// Windows 標準ディレクトリ（`%APPDATA%` / `%LOCALAPPDATA%`）配下の設定・キャッシュ保存パス。
#[derive(Debug, Clone)]
pub struct StoragePaths {
    /// 設定ファイル保存ディレクトリ
    pub config_dir: PathBuf,
    /// キャッシュファイル保存ディレクトリ
    pub cache_dir: PathBuf,
}

impl StoragePaths {
    /// OS 標準のアプリケーションディレクトリを解決する。
    pub fn resolve() -> Option<Self> {
        let dirs = ProjectDirs::from("", "", "QuQuSQL")?;
        Some(Self {
            config_dir: dirs.config_dir().to_path_buf(),
            cache_dir: dirs.cache_dir().to_path_buf(),
        })
    }

    /// `config.toml` のパスを返す。
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    /// `connections.toml` のパスを返す。
    pub fn connections_file(&self) -> PathBuf {
        self.config_dir.join("connections.toml")
    }

    /// `window_state.json` のパスを返す。
    pub fn window_state_file(&self) -> PathBuf {
        self.cache_dir.join("window_state.json")
    }

    /// `filter_history.json` のパスを返す。
    pub fn filter_history_file(&self) -> PathBuf {
        self.cache_dir.join("filter_history.json")
    }

    /// SQL 実行履歴 SQLite データベース（`query_history.sqlite`）のパスを返す。
    pub fn query_history_db(&self) -> PathBuf {
        self.cache_dir.join("query_history.sqlite")
    }

    /// SQL ライブラリディレクトリ（`%APPDATA%\QuQuSQL\sql_lib`）のパスを返す。
    pub fn sql_lib_dir(&self) -> PathBuf {
        self.config_dir.join("sql_lib")
    }

    /// 外部カスタムテーマディレクトリ（`%APPDATA%\QuQuSQL\themes`）のパスを返す。
    pub fn themes_dir(&self) -> PathBuf {
        self.config_dir.join("themes")
    }

    /// `themes/*.toml` に配置されたカスタムテーマ名（拡張子除く）一覧を返す。
    pub fn list_theme_names(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.themes_dir()) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("toml")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                names.push(stem.to_string());
            }
        }
        names.sort();
        names
    }

    /// 指定名の外部カスタムテーマ（`themes/<name>.toml`）を読み込む。
    pub fn load_custom_theme(&self, name: &str) -> Option<CustomThemeFile> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let path = self.themes_dir().join(format!("{trimmed}.toml"));
        let content = fs::read_to_string(path).ok()?;
        toml::from_str(&content).ok()
    }

    /// 編集ベースとなるサンプルテーマ（`themes/nord_sample.toml`）を書き出す。
    pub fn save_sample_theme(&self) -> std::io::Result<PathBuf> {
        let dir = self.themes_dir();
        fs::create_dir_all(&dir)?;
        let path = dir.join("nord_sample.toml");
        let sample = CustomThemeFile {
            name: "Nord Sample".to_string(),
            dark_mode: true,
            editor_bg: Some("#2E3440".to_string()),
            editor_gutter_bg: Some("#262B35".to_string()),
            editor_gutter_fg: Some("#7B88A1".to_string()),
            keyword: Some("#81A1C1".to_string()),
            string_lit: Some("#A3BE8C".to_string()),
            number_lit: Some("#B48EAD".to_string()),
            comment: Some("#616E88".to_string()),
            bind_var: Some("#EBCB8B".to_string()),
            operator: Some("#88C0D0".to_string()),
            identifier: Some("#ECEFF4".to_string()),
            null_fg: Some("#6F7A8F".to_string()),
            grid_selected_bg: Some("#434C5E".to_string()),
        };
        let text = toml::to_string_pretty(&sample)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(&path, text)?;
        Ok(path)
    }

    /// 自動ログ保存用ディレクトリ（`%LOCALAPPDATA%\QuQuSQL\logs`）のパスを返す。
    pub fn log_dir(&self) -> PathBuf {
        self.cache_dir.join("logs")
    }

    /// 自動更新の照会キャッシュディレクトリ（`%LOCALAPPDATA%\QuQuSQL\update_cache`）のパスを返す。
    pub fn update_cache_dir(&self) -> PathBuf {
        self.cache_dir.join("update_cache")
    }

    /// 自動更新処理ログファイル（`%LOCALAPPDATA%\QuQuSQL\logs\update.log`）のパスを返す。
    pub fn update_log_file(&self) -> PathBuf {
        self.log_dir().join("update.log")
    }

    /// 実行ログを日別ファイル（`ququsql_YYYYMMDD.log`）へ追記する。
    pub fn append_auto_log(
        &self,
        timestamp: &str,
        target: &str,
        sql: &str,
        summary: &str,
    ) -> std::io::Result<()> {
        let dir = self.log_dir();
        fs::create_dir_all(&dir)?;
        let date_tag = chrono::Local::now().format("%Y%m%d").to_string();
        let path = dir.join(format!("ququsql_{date_tag}.log"));
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        writeln!(file, "-- {timestamp} [{target}]")?;
        writeln!(file, "{sql}")?;
        writeln!(file, "{summary}")?;
        writeln!(
            file,
            "------------------------------------------------------------"
        )?;
        Ok(())
    }

    /// `config.toml` を読み込む（存在しない・不正な場合はデフォルト値）。
    pub fn load_config(&self) -> AppConfig {
        fs::read_to_string(self.config_file())
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// `config.toml` へ設定を保存する。
    pub fn save_config(&self, config: &AppConfig) -> std::io::Result<()> {
        fs::create_dir_all(&self.config_dir)?;
        let content = toml::to_string_pretty(config)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(self.config_file(), content)
    }

    /// `connections.toml` を読み込む。
    pub fn load_connections(&self) -> ConnectionsFile {
        fs::read_to_string(self.connections_file())
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// `connections.toml` へ接続プロファイル一覧を保存する。
    pub fn save_connections(&self, data: &ConnectionsFile) -> std::io::Result<()> {
        fs::create_dir_all(&self.config_dir)?;
        let content = toml::to_string_pretty(data)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(self.connections_file(), content)
    }

    /// `window_state.json` を読み込む。
    pub fn load_window_state(&self) -> WindowState {
        fs::read_to_string(self.window_state_file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// `window_state.json` へウィンドウ状態を保存する。
    pub fn save_window_state(&self, state: &WindowState) -> std::io::Result<()> {
        fs::create_dir_all(&self.cache_dir)?;
        let content = serde_json::to_string_pretty(state)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(self.window_state_file(), content)
    }

    /// `filter_history.json` を読み込む。
    pub fn load_filter_history(&self) -> FilterHistory {
        fs::read_to_string(self.filter_history_file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// `filter_history.json` へ抽出条件履歴を保存する。
    pub fn save_filter_history(&self, history: &FilterHistory) -> std::io::Result<()> {
        fs::create_dir_all(&self.cache_dir)?;
        let content = serde_json::to_string_pretty(history)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(self.filter_history_file(), content)
    }
}

/// 永続化された SQL 実行履歴 1 件分のエントリ。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryHistoryEntry {
    /// 一意 ID
    pub id: i64,
    /// 実行日時（`YYYY/MM/DD HH:MM:SS`）
    pub executed_at: String,
    /// 接続先ターゲット表示名
    pub target: String,
    /// 実行した SQL 文
    pub sql: String,
    /// 実行結果サマリ
    pub summary: String,
    /// エラーだったかどうか
    pub is_error: bool,
    /// 実行時間（ミリ秒）
    pub elapsed_ms: Option<u64>,
}

/// SQL ライブラリディレクトリ内のツリーノード。
#[derive(Debug, Clone)]
pub enum SqlLibNode {
    /// サブディレクトリ
    Dir {
        /// ディレクトリ名
        name: String,
        /// フルパス
        path: PathBuf,
        /// 子要素一覧
        children: Vec<SqlLibNode>,
    },
    /// SQL ファイル
    File {
        /// ファイル名
        name: String,
        /// フルパス
        path: PathBuf,
    },
}

/// 指定ディレクトリ配下の `.sql` / `.txt` ファイルを再帰的に走査してツリーを構築する。
///
/// 各階層ではサブディレクトリを名前昇順に先頭へ配置し、続けて `.sql` / `.txt` ファイルを名前昇順で配置します。
/// 指定ディレクトリが存在しない・読み取れない場合は空の `Vec` を返します。
pub fn scan_sql_lib_dir(root: &Path) -> Vec<SqlLibNode> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            let children = scan_sql_lib_dir(&path);
            dirs.push(SqlLibNode::Dir {
                name,
                path,
                children,
            });
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sql") || ext.eq_ignore_ascii_case("txt"))
        {
            files.push(SqlLibNode::File { name, path });
        }
    }
    dirs.sort_by(|a, b| match (a, b) {
        (SqlLibNode::Dir { name: na, .. }, SqlLibNode::Dir { name: nb, .. }) => na.cmp(nb),
        _ => std::cmp::Ordering::Equal,
    });
    files.sort_by(|a, b| match (a, b) {
        (SqlLibNode::File { name: na, .. }, SqlLibNode::File { name: nb, .. }) => na.cmp(nb),
        _ => std::cmp::Ordering::Equal,
    });
    dirs.extend(files);
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_preset_enables_strict_safety_guards() {
        let p = ConnectionProfile::new_template(EnvironmentTier::Production, DbType::Oracle);
        assert!(p.read_only);
        assert!(p.confirm_on_commit);
        assert!(p.confirm_on_dml_ddl);
        assert_eq!(p.accent_color, "#D1242F");
    }

    #[test]
    fn connection_profile_never_serializes_password() {
        let profile = ConnectionProfile::new_template(EnvironmentTier::Development, DbType::Oracle);
        let toml_text = toml::to_string_pretty(&profile).unwrap();
        assert!(!toml_text.contains("password"));
    }

    #[test]
    fn apply_env_presets_and_display_target() {
        let mut prof = ConnectionProfile::new_template(EnvironmentTier::Local, DbType::Oracle);
        assert!(!prof.read_only);
        prof.apply_env_presets(EnvironmentTier::Production);
        assert!(prof.read_only);
        assert!(prof.confirm_on_commit);
        assert!(prof.confirm_on_dml_ddl);
        assert_eq!(prof.accent_color, "#D1242F");

        prof.username = "SCOTT".to_string();
        prof.service_name = "ORCL".to_string();
        assert_eq!(prof.display_target(), "SCOTT@ORCL");

        prof.connect_mode = OracleConnectMode::Tns;
        prof.tns_name = "PROD_TNS".to_string();
        assert_eq!(prof.display_target(), "SCOTT@PROD_TNS");

        let mut sqlite = ConnectionProfile::new_template(EnvironmentTier::Local, DbType::Sqlite);
        sqlite.file_path = "C:/work/test.db".to_string();
        assert_eq!(sqlite.display_target(), "test.db");
    }

    #[test]
    fn sanitizes_offscreen_window_positions() {
        let mut ws = WindowState {
            width: 1000.0,
            height: 700.0,
            x: Some(-32000.0),
            y: Some(-32000.0),
            ..Default::default()
        };
        assert_eq!(ws.sanitized_position(Some((1920.0, 1080.0))), None);

        ws.x = Some(2500.0);
        ws.y = Some(1200.0);
        let pos = ws.sanitized_position(Some((1920.0, 1080.0))).unwrap();
        assert!(pos.0 <= 1800.0);
        assert!(pos.1 <= 1000.0);
    }

    #[test]
    fn filter_history_deduplicates_and_caps_entries() {
        let mut hist = FilterHistory::default();
        hist.record("MAIN", "USERS", "id > 10", "id DESC");
        hist.record("main", "users", "id > 20", "id DESC");
        hist.record("main", "users", "id > 10", "");
        assert_eq!(
            hist.where_entries("main", "users"),
            &["id > 10".to_string(), "id > 20".to_string()]
        );
        assert_eq!(
            hist.order_entries("main", "users"),
            &["id DESC".to_string()]
        );
    }

    #[test]
    fn deserializes_legacy_profile_and_formats_multi_dbms_targets() {
        let legacy_toml = r#"
id = "legacy-1"
name = "旧形式プロファイル"
env = "development"
db_type = "oracle"
host = "db.example.local"
port = 1521
service_name = "ORCL"
username = "devuser"
"#;
        let parsed: ConnectionProfile = toml::from_str(legacy_toml).unwrap();
        assert_eq!(parsed.database, "");
        assert_eq!(parsed.ssl_mode, SslMode::Prefer);
        assert!(!parsed.trust_server_certificate);
        assert_eq!(parsed.instance_name, "");

        assert_eq!(DbType::Postgres.default_port(), 5432);
        assert_eq!(DbType::Mysql.default_port(), 3306);
        assert_eq!(DbType::Mssql.default_port(), 1433);
        assert!(!DbType::Sqlite.requires_password());
        assert!(DbType::Postgres.requires_password());
        assert_eq!(DbType::Mysql.to_dialect(), crate::SqlDialect::Mysql);

        let mut pg = ConnectionProfile::new_template(EnvironmentTier::Local, DbType::Postgres);
        pg.username = "app".to_string();
        assert_eq!(pg.display_target(), "app@127.0.0.1:5432/postgres");

        let mut mssql = ConnectionProfile::new_template(EnvironmentTier::Staging, DbType::Mssql);
        mssql.host = "sqlhost".to_string();
        mssql.instance_name = "SQLEXPRESS".to_string();
        mssql.username = "sa".to_string();
        assert_eq!(mssql.display_target(), "sa@sqlhost\\SQLEXPRESS/master");
    }

    #[test]
    fn filter_history_truncates_at_max_and_scans_sql_lib_and_storage() {
        let mut hist = FilterHistory::default();
        for i in 0..25 {
            hist.record("", "ITEMS", &format!("id = {i}"), "");
        }
        let entries = hist.where_entries("", "items");
        assert_eq!(entries.len(), FilterHistory::MAX_PER_TABLE);
        assert_eq!(entries[0], "id = 24");

        let base = std::env::temp_dir().join(format!("ququ_profile_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let paths = StoragePaths {
            config_dir: base.join("config"),
            cache_dir: base.join("cache"),
        };

        let cfg = AppConfig::default();
        paths.save_config(&cfg).unwrap();
        let loaded = paths.load_config();
        assert_eq!(loaded.default_fetch_limit, 1000);
        assert!(loaded.auto_check_updates);
        assert!(loaded.include_prerelease_updates);

        // 旧フォーマット（自動更新フィールド欠落）からの後方互換デシリアライズ確認
        let legacy: AppConfig = toml::from_str("dark_mode = true\n").unwrap();
        assert!(legacy.dark_mode);
        assert!(legacy.auto_check_updates);
        assert!(legacy.include_prerelease_updates);

        assert!(paths.update_cache_dir().ends_with("update_cache"));
        assert!(paths.update_log_file().ends_with("update.log"));

        // ConnectCredentials の Debug 出力でパスワードが平文露出しないこと
        let creds = ConnectCredentials {
            password: Some("super_secret".to_string()),
        };
        let dbg = format!("{creds:?}");
        assert!(!dbg.contains("super_secret"));
        assert!(dbg.contains("***"));

        let sample_path = paths.save_sample_theme().unwrap();
        assert!(sample_path.is_file());
        assert_eq!(paths.list_theme_names(), vec!["nord_sample".to_string()]);
        assert_eq!(
            paths.load_custom_theme("nord_sample").unwrap().name,
            "Nord Sample"
        );
        assert!(paths.load_custom_theme("   ").is_none());

        // SQL ライブラリ走査（.sql/.txt のみ対象、ディレクトリ先頭）
        let lib_dir = paths.sql_lib_dir();
        fs::create_dir_all(lib_dir.join("sub")).unwrap();
        fs::write(lib_dir.join("b.sql"), "SELECT 1;").unwrap();
        fs::write(lib_dir.join("a.txt"), "note").unwrap();
        fs::write(lib_dir.join("ignore.png"), "bin").unwrap();
        fs::write(lib_dir.join("sub").join("inner.SQL"), "SELECT 2;").unwrap();

        let tree = scan_sql_lib_dir(&lib_dir);
        assert_eq!(tree.len(), 3);
        assert!(
            matches!(&tree[0], SqlLibNode::Dir { name, children, .. } if name == "sub" && children.len() == 1)
        );
        assert!(matches!(&tree[1], SqlLibNode::File { name, .. } if name == "a.txt"));
        assert!(matches!(&tree[2], SqlLibNode::File { name, .. } if name == "b.sql"));

        let _ = fs::remove_dir_all(&base);
    }
}
