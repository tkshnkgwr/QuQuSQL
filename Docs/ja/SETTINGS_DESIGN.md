# QuQuSQL: 設定管理・接続プロファイル・テーマ設計書 (SETTINGS_DESIGN)

本書は、`QuQuSQL` における設定ファイルの永続化アーキテクチャ、接続プロファイル管理、テーマ・環境識別カラー、ウィンドウ状態記憶、および設定ダイアログ UI の仕様を定義します。

---

## 1. 設定・キャッシュのディレクトリ構成（Windows 標準準拠）

設定情報（バックアップ・同期対象）とキャッシュ情報（自動生成・再構築可能）を明確に分離し、Windows 標準ディレクトリに配置します（`directories` クレート経由で解決）。

```text
%APPDATA%\QuQuSQL\
├── config.toml                # 基本設定（エディタ・グリッド・文字コード・ショートカット等）
├── connections.toml           # 接続プロファイル一覧（※パスワードは保存しない）
├── themes\                    # 外部カスタムカラーテーマ定義（*.toml）
│   └── nord_sample.toml       # 初回起動時に自動生成されるサンプルテーマ（設定画面から選択可）
└── sql_lib\                   # SQL ライブラリ（ユーザー配置の定型 .sql ファイル群）

%LOCALAPPDATA%\QuQuSQL\cache\
├── window_state.json          # ウィンドウ位置・サイズ・最大化・ペイン分割比率
├── query_history.sqlite       # SQL 実行履歴・抽出条件履歴（軽量ローカル DB）
├── filter_history.json        # オブジェクト一覧・詳細のフィルタ入力履歴
├── update_cache\              # 自動更新の GitHub Releases 照会キャッシュ
└── logs\
    └── update.log             # 自動更新処理ログ（256 KiB ローテーション）
```

---

## 2. `config.toml` の設定設計

### 実装済み構造（`AppConfig`）
設定ダイアログ（`Ctrl+,`）および TOML ファイルで保存・編集できる実装済み項目です：

```toml
default_encoding = "utf-8"              # 新規タブ作成時の文字コード
default_line_ending = "crlf"            # デフォルト改行コード
dark_mode = false                       # false: ライトテーマ / true: ダークテーマ
theme_name = ""                         # 外部カスタムテーマ名（themes/<name>.toml。空時は既定ライト/ダーク）
font_size = 13.5                        # エディタフォントサイズ
default_fetch_limit = 1000              # 初期フェッチ上限行数（1,000行で一旦停止）
date_format = "YYYY-MM-DD HH:MM:SS"     # 日時表示フォーマット（デフォルト ISO 形式）
tns_admin_path = ""                     # tnsnames.ora 手動指定パス（空時は TNS_ADMIN 参照）
confirm_where_less_dml = true           # WHERE 句なし UPDATE / DELETE 実行前に確認
collapse_production_connections = true  # 接続一覧で本番セクションを初期折りたたみ
auto_save_log = false                   # SQL 実行ログを日別ファイルへ自動追記保存
auto_check_updates = true               # 起動時にバックグラウンドで自動更新確認を実行
include_prerelease_updates = true       # プレリリース版（alpha / beta / rc）も更新対象に含める

[keymap]                                # 主要ショートカットの動的再割当（実装済み）
execute_sql = "F5"                      # 単文実行（Ctrl+Enter も常に併用可能）
execute_script = "Ctrl+Shift+Enter"     # スクリプト一括実行
explain_plan = "F9"                     # 実行計画表示
format_sql = "Ctrl+Shift+F"             # SQL 整形
toggle_comment = "Ctrl+/"               # 行コメントトグル
find = "Ctrl+F"                         # 検索バー
replace = "Ctrl+H"                      # 置換バー
toggle_browser = "F8"                   # オブジェクトブラウザ表示切替
open_settings = "Ctrl+,"                # 設定ダイアログ
```

- **外部カスタムカラーテーマ（実装済み）**: `%APPDATA%\QuQuSQL\themes\*.toml`（`CustomThemeFile`）を読み込み、エディタ背景・ガター・キーワード・文字列・数値・コメント・バインド変数・演算子・選択背景などをカスタマイズ可能。未配置時はサンプルとして `nord_sample.toml` を自動生成。

### 将来拡張候補
今後の機能拡張に合わせて追加を検討している項目：
- エディタ関連：`tab_width`, `insert_spaces`
- グリッド・出力関連：`row_height`, `confirm_before_apply`, `default_spec_format`, `csv_delimiter`

---

## 3. 接続プロファイル設計 (`connections.toml`)

接続先ごとに **環境区分（`env`）** と **環境識別カラー**・**タイトル接頭辞** を持たせることで、「今本番に接続している」ことを視覚的に明確化し、環境区分に応じた確認ダイアログ・動作制約を自動適用します。
なお、初期フェーズの方針に従い、**パスワードはファイルに保存せず接続時に都度入力**します。

Phase 5-0 の後方互換拡張により、`db_type` として `sqlite` / `oracle` に加えて `postgres` / `mysql` / `mssql` のプロファイル定義と設定フォーム切替に対応しています（各新 DBMS の接続ドライバ実装は Phase 5-1 以降で順次提供予定）。新設フィールド（`database`, `ssl_mode`, `trust_server_certificate`, `instance_name`）はすべて `#[serde(default)]` 付きのため、既存の `connections.toml` もそのまま読み込めます。

```toml
[[connections]]
id = "dev-oracle"
name = "開発環境"
env = "development"                # production / staging / development / local
db_type = "oracle"                 # sqlite / oracle / postgres / mysql / mssql
connect_mode = "direct"            # Oracle: direct / tns
host = "127.0.0.1"
port = 1521
service_name = "FREEPDB1"
tns_name = ""                      # connect_mode = "tns" 時に使用
username = "USER1"
read_only = false
accent_color = "#2F81F7"           # 青系（開発環境）
confirm_on_commit = false
confirm_on_dml_ddl = false

[[connections]]
id = "stg-oracle"
name = "検証環境"
env = "staging"
db_type = "oracle"
connect_mode = "tns"
tns_name = "STG_DB"
username = "APP_USER"
read_only = false
accent_color = "#BF8700"           # 黄〜オレンジ系（検証環境）
confirm_on_commit = true
confirm_on_dml_ddl = true

[[connections]]
id = "prod-oracle"
name = "本番環境"
env = "production"                 # 本番：赤系警告バナー常時表示＋全確認ガード有効
db_type = "oracle"
connect_mode = "tns"
tns_name = "PROD_DB"
username = "APP_USER"
read_only = true                   # 本番はデフォルト読み取り専用で接続（必要時ロック解除）
accent_color = "#D1242F"           # 赤系（本番環境）
confirm_on_commit = true           # 本番はコミット時確認ダイアログ必須
confirm_on_dml_ddl = true          # 本番は DML / DDL 実行時確認ダイアログ必須

[[connections]]
id = "local-sqlite"
name = "ローカル検証 (SQLite)"
env = "local"
db_type = "sqlite"
file_path = "C:/work/sample.db"
accent_color = "#2DA44E"           # 緑系

[[connections]]
id = "dev-postgres"
name = "開発環境 (PostgreSQL)"
env = "development"
db_type = "postgres"               # postgres / mysql / mssql（Phase 5-0 設定拡張済み）
host = "127.0.0.1"
port = 5432
database = "postgres"              # PostgreSQL / MySQL / SQL Server 用接続先 DB 名
ssl_mode = "prefer"                # disable / prefer / require
trust_server_certificate = false   # 検証環境等の自己署名証明書許可オプトイン
username = "app_user"
read_only = false
accent_color = "#2F81F7"

[[connections]]
id = "dev-mssql"
name = "開発環境 (SQL Server)"
env = "development"
db_type = "mssql"
host = "127.0.0.1"
port = 1433
database = "master"
instance_name = ""                 # SQL Server 名前付きインスタンス（省略時は host:port）
ssl_mode = "prefer"
trust_server_certificate = true
username = "sa"
read_only = false
accent_color = "#2F81F7"
```

---

## 4. ウィンドウ・レイアウト状態記憶 (`window_state.json`)

- 実装済み保存項目（`WindowState`）：ウィンドウサイズ（`width`, `height`）、ウィンドウ座標（`x`, `y`）、最大化フラグ（`maximized`）、左右分割比率（`left_panel_ratio`）、左上下分割比率（`left_split_ratio`）、右上下分割比率（`right_split_ratio`）、オブジェクトブラウザ表示状態（`show_browser`）。
- マルチモニタ構成変更や最小化時の退避座標（`-32000` 等）でウィンドウが画面外へ迷子にならないよう、`WindowState::sanitized_position` による **画面外脱出ガード** を実装済み。

---

## 5. 設定ダイアログ UI（egui / Vivivi スタイル）

背景暗転バックドロップ付きの固定サイズ・左右 2 ペイン構成（左：カテゴリリスト、右：設定項目フォーム）のモーダルダイアログとして実装しています。
- カテゴリ：`1. 表示・エディタ` / `2. クエリ・接続` / `3. 安全ガード` / `4. キーマップ` / `5. アップデート`
- 変更時は即座に `egui::Context` のテーマ・フォントサイズ・ルーラー・非表示文字へ反映（ライブプレビュー）し、「保存 (OK)」で `config.toml` へ保存、「キャンセル」／`Esc`／`×` で `config` および `editor_opts` をロールバックします。
