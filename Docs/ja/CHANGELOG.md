# QuQuSQL: 変更履歴 (CHANGELOG)

本プロジェクトのすべての主要な変更を記録します。フォーマットは [Keep a Changelog](https://keepachangelog.com/) に準拠し、バージョン番号は [セマンティックバージョニング (SemVer)](https://semver.org/) を採用しています。

---

## [Unreleased]

---

## [0.1.7-beta] - 2026-12-28

### Changed
- **共有クレート最新化・日英ドキュメント同期 (`/project-inspector`, `/docs-sync`)**:
  - `common_lib` を `v0.6.0` から **`v0.7.0`** へ更新。
  - 日英の `SETTINGS_DESIGN.md`（`5. アップデート` カテゴリ追記）、`GUI_DESIGN.md`（`アップデートを確認...` メニュー・通知バッジ追記および EN 表整列修正）、`ARCHITECTURE.md`（自動更新責務追記）、`TESTING.md`（CI 準拠の `clippy` / `doc` コマンド統一）、`README.md` / `README_JA.md` を同期し、全 24 Markdown ファイルのテーブルを垂直整列。

### Fixed
- **安全性・境界値・検索精度の修正と回帰テスト追加**:
  - 読み取り専用グリッド（`crates/ququ-ui/src/grid/readonly.rs`）の動的型混在ソートで推移律が破綻しないよう型カテゴリランクおよび `compare_i64_f64`（`-0.0`・`±NaN`・`±inf`・巨大 `i64` 対応）を導入し、降順ソート時も `NULL` を常に末尾へ固定。全順序検証テストを追加。
  - `GridEditBuffer::apply_op`（`crates/ququ-core/src/grid_edit.rs`）の 3 箇所の減算を `checked_sub` で安全化。
  - Oracle `grep_database`（`crates/ququ-db-oracle/src/lib.rs`）に `escape_oracle_like_pattern` を導入し、全 5 箇所の `LIKE :1` へ `ESCAPE '\'` を付与。`total_affected` 加算を `saturating_add` + `usize::try_from` に安全化し、単体テストを追加。
  - `format_iso_datetime_into`（`crates/ququ-core/src/value.rs`）で `HH` / `HH24` 出力後の `MM` を分として扱うよう修正し、単体テストを追加。
  - クエリ履歴保存（`crates/ququ-app/src/main.rs`）の `elapsed_ms` 変換を `i64::try_from(...).unwrap_or(i64::MAX)` へ安全化。

---

## [0.1.6-beta] - 2026-12-25

### Changed
- **肥大ファイル段階分割リファクタリング (`ququ-ui`, `ququ-db-oracle`)**:
  - `crates/ququ-ui/src/grid/editor.rs`（1,671 行）を 4 サブモジュール（`mod.rs`, `toolbar.rs`, `actions.rs`, `transposed.rs`）へ分割。
  - `crates/ququ-db-oracle/src/lib.rs`（1,650 行）から `config.rs` / `ddl.rs` / `convert.rs` / `tests.rs` を分離。
  - `crates/ququ-ui/src/editor.rs`（1,517 行）を 5 サブモジュール（`mod.rs`, `highlight.rs`, `search.rs`, `ops.rs`, `tests.rs`）へ分割。

### Fixed
- **リリース前総点検 (`/full-release-audit`) に伴う一括修正・回帰テスト強化**:
  - モーダル／ポップアップ（SQL ライブラリ・LOB エディタ等）表示中のショートカット貫通抑止（`UiState::has_blocking_modal`）と確認/バインド/ログインダイアログへの背景クリック遮断暗幕追加。
  - `StatementKind::Other`（`REPLACE` / `CALL` / `EXEC` / `BEGIN` / `DECLARE` / `VACUUM` / `ATTACH` / `DETACH`）の分類・フェイルクローズ化による Read-Only / 本番ガード強化、`ProductionCommit` 承認時の Read-Only 再検証。
  - 未接続時の `ExecuteScript` 等による `busy` / `script_running` 固着解消、再接続失敗時の `Disconnected` 通知、`process_db_events` の `busy` 誤解除防止、`Disconnected` / `ObjectsLoaded` 時の状態クリア徹底。
  - 結果グリッドのフィルタ/ソート/列非表示適用時の選択座標クランプ・正確な論理座標集計キャッシュ・右クリック TSV コピーのエスケープ統一、編集グリッドの編集不可列ガード（ペースト・変換・連番・複製・DML生成）および単票ビュー座標修正。
  - SQLite `load_table_for_edit` のキャンセル対応と `apply_dml_batch` 失敗時の空トランザクション残留防止、`spec_export` の大文字・小文字シート名重複・XML 禁止制御文字対策、`ConnectCredentials` の `Debug` パスワードマスク化、UTF-8 挿入境界保護。
  - `ququ-ui` の生キーイベント流し込み E2E 回帰テストおよび `ququ-db` / `ququ-sql` / `ququ-core` の境界値テストを追加。

---

## [0.1.5-beta] - 2026-12-25

### Added
- **自動更新機能 (`common_lib`, `ququ-core`, `ququ-ui`, `ququ-app`, `.github`)**:
  - 共有クレート `common_lib`（`v0.6.0`, `features = ["auto_update", "egui"]`）を導入し、GitHub Releases 照会・SHA-256 検証付きバックグラウンドダウンロード・Windows インプレース置換（脱皮スワップ）・`update.log` 出力に対応。
  - メニューバー右端にピル型の更新通知バッジ、`ヘルプ(H) → アップデートを確認...`、バージョン情報ダイアログの「更新を確認」ボタン、設定画面の `5. アップデート` カテゴリ（自動確認・プレリリース対象設定・今すぐ確認）を追加。
  - 未保存 SQL タブまたは未コミット変更がある状態での再起動時に安全確認モーダルを表示。
  - `.github/workflows/release.yml` の配布アーカイブ名を `windows-x86_64` に統一し、`.sha256` チェックサム添付に対応。

### Changed
- **構造リファクタリング (`ququ-ui`, `ququ-db`)**:
  - `crates/ququ-ui/src/dialogs.rs`（1,821 行）を機能別 5 サブモジュール（`mod.rs`, `login.rs`, `confirm.rs`, `settings.rs`, `db_info.rs`）へ分割。
  - `crates/ququ-db/src/worker.rs`（2,006 行）を責務別 4 サブモジュール（`mod.rs`, `messages.rs`, `db_info.rs`, `tests.rs`）へ分割。

---

## [0.1.4-beta] - 2026-12-25

### Fixed
- **Clippy エラー修正 (`ququ-ui`)**:
  - `render_sql_lib_pane` 呼び出し時の不要な参照 `&theme` を `theme` に修正し、GitHub Actions CI の `clippy::needless-borrow` エラーを解消。
- **プロジェクト全体検査に伴う改善 (`ququ-core`, `ququ-db`, `ququ-ui`, `ququ-app`, `.github`)**:
  - `Cargo.toml` の `rust-version` を依存クレート実 MSRV に合わせて `1.95` へ更新。
  - `DbWorker::drop` でのキャンセル送信追加、`build_stored_zip` の名前長スライス整合、`build_history_highlight_job` の空文字ガード追加、未使用 `request_commit` 削除、GitHub Releases 自動ビルドワークフロー（`release.yml`）追加。

---

## [0.1.3-beta] - 2026-12-24

### Added
- **UI/UX 改善・検索ハイライト拡充 (`ququ-core`, `ququ-ui`)**:
  - `tnsnames.ora` の自動探索範囲を拡張。
  - データベース情報ダイアログをカード風レイアウト＆カラーヘッダへ刷新。
  - オブジェクトブラウザの「DDL を取得」を新規 SQL タブ表示へ変更。
  - SQL エディタ検索ハイライト＆正規表現エラー表示、実行履歴の検索ハイライト、SQL ライブラリのポップアップ表示、結果/編集/DB Grep の線画アイコン化、タブ角丸廃止を実施。

---

## [0.1.2-beta] - 2026-12-23

### Added
- **データベース情報ダイアログ (`ququ-core`, `ququ-db`, `ququ-ui`, `ququ-app`)**:
  - ツールバー（DB シリンダーアイコン）および `接続(C) → データベース情報...` から開く Vivivi スタイル左右 2 ペイン構成の専用画面を追加。
  - Oracle（`V$VERSION` / `V$DATABASE` / `NLS_DATABASE_PARAMETERS` / `V$SGA` / `V$PGASTAT` / `DBA_TABLESPACES`・`USER_TABLESPACES` / `V$SESSION` / `V$PARAMETER`）および SQLite（バージョン・`PRAGMA` 群）の実データをバックグラウンドで自動収集し表形式で表示（権限不足時は自動フォールバック）。
- **選択範囲の複数 SQL 連続実行 (`ququ-ui`)**:
  - `▶ 実行 (F5)` 時に選択範囲へセミコロン区切りの複数 SQL（連続 `INSERT` 等）が含まれる場合、自動で連続実行（エラー時停止・タブ全体 `!bind` マージ対応）へ委譲するよう拡張。

### Changed
- **ツールバー＆メニューバー刷新 (`ququ-ui`)**:
  - ツールバーの「新規」「開く」「保存」「実行」「停止」「実行計画」「詳細設定（歯車）」「接続設定（プラグ）」「データベース情報（シリンダー）」「ブラウザ表示（最右端）」を単色線画アイコン＋ツールチップへ統一。
  - 不要ボタン（SQL整形・検索/置換・全実行・Commit・Rollback）および `表示(V)` メニュー・`SQL` メニュー内 Commit/Rollback を整理し、ルーラー・非表示文字・ダークテーマ切替を設定画面へ統合。
- **設定画面の Vivivi スタイル化 (`ququ-ui`)**:
  - 左右 2 ペイン固定サイズモーダル（4 カテゴリ：表示・エディタ / クエリ・接続 / 安全ガード / キーマップ）＋半透明バックドロップへ刷新し、キャンセル時の `editor_opts` ロールバックにも対応。
- **依存クレート最新化 (`Cargo.lock`)**:
  - `cargo update` により `egui` / `eframe` `0.38.1`、`tokio` `1.55.0`、`rustls` `0.23.49`、`cc` `1.15.0` 等へ最新化。

### Fixed
- **`tnsnames.ora` 読み込み・パース強化 (`ququ-core`, `ququ-db-oracle`, `ququ-ui`)**:
  - UTF-8 / UTF-8 BOM / Shift-JIS (CP932) の自動判別読込、スペース入りカンマ区切り複数エイリアスの全展開、`TNS_ADMIN` のファイル直指定・引用符トリム、`LazyLock` による正規表現キャッシュを実装。
- **UI 操作・描画バグ修正 (`ququ-ui`)**:
  - オブジェクト一覧クリック時にフォーカスを一覧側へ移し、SQL エディタのカーソルが連動して動く不具合を修正。
  - 左右スプリットペインへ `set_clip_rect` を追加し、オブジェクトブラウザがエディタ上へ透けて重なる描画崩れを修正。
  - データベース情報ダイアログ表示中のグローバルショートカット抑止漏れ、および `query_info_section` のスライス境界安全性を修正。

---

## [0.1.1-beta] - 2026-12-10

### Added (Phase 5-0: マルチ DBMS 共通基盤整備 ＆ CI/品質整備)
- **`ququ-core` 方言抽象化・接続設定拡張**:
  - `DbType` / `SqlDialect` に `Postgres` / `Mysql` / `Mssql` を追加し、5 方言（SQLite / Oracle / PostgreSQL / MySQL / SQL Server）対応と `to_dialect()` / `default_port()` / `requires_password()` / `is_file_based()` を集約。
  - `ConnectionProfile` へ `database` / `ssl_mode`（`SslMode`） / `trust_server_certificate` / `instance_name` を `#[serde(default)]` 付きで後方互換拡張。
  - `ququ-core::export`（`quote_identifier` / `format_sql_literal`）を 5 方言対応へ拡張。
- **`ququ-sql` / `ququ-ui` の 5 方言対応**:
  - `ququ-sql::dml_gen` のプレースホルダ・`ctid` / `ROWID` / PK 行識別を 5 方言対応へ拡張。
  - `ququ-ui` の接続設定ダイアログ動的フォーム切替（SQLite / Oracle / PostgreSQL / MySQL / SQL Server）と実行ログのエラー行ジャンプパーサを 5 方言対応へ拡張。
- **リポジトリ基盤・テスト・RustDoc 拡充**:
  - `.github/workflows/ci.yml`（`fmt` / `clippy` / `doc --document-private-items` / `test`）および `.gitattributes` を新設。
  - 全クレートの単体テスト（計 103 件）・Doctest（計 38 件）・RustDoc コメント（`#![warn(missing_docs)]` 100% 網羅）を拡充。

### Changed (依存クレート最新化・日英ドキュメント分離・リファクタリング)
- **依存クレート最新化 (`Cargo.toml`)**:
  - ワークスペース依存を最新安定版へ更新（`egui` / `eframe` / `egui_extras` `0.38`、`rusqlite` `0.43`、`toml` `1.2`、`directories` `6`、`rfd` `0.18` 等）、および `rust-version = "1.85"` 等のメタデータ整備。
- **日英ドキュメント分離整備 (`README.md`, `README_JA.md`, `Docs/en/`, `Docs/ja/`)**:
  - ルート `README.md`（英語）と `README_JA.md`（日本語）を分離し、`Docs/` 配下を `Docs/en/` と `Docs/ja/` へ全面分離（言語ハブ `Docs/README.md` を追加）。
- **構造改善 (`ququ-ui`)**:
  - `grid.rs`（6 ファイル）および `layout.rs`（4 ファイル）を機能別サブモジュールへ分割し、`#[allow(clippy::too_many_arguments)]` を全廃。

### Fixed (安全性・境界チェック)
- **UTF-8 / スライス境界ガードの強化**:
  - `parse_hex_color` (`theme.rs`)・`format_iso_datetime_into` (`value.rs`) の非 ASCII 混在によるスライス境界パニックを防止。
  - `editor.rs` の `find_matching_paren_pair`・`offset_to_line_col`（MSRV 1.85 互換 `floor_char_boundary`）・`clamp_char_range` により境界外スライスを防止。
  - `spec_export.rs` の ZIP ヘッダ長キャストを `u16::try_from` で安全化。

---

## [0.1.0-beta] - 2026-12-02

### Added (Phase 4: 運用強化・拡張 — 全計画フェーズ完了・ベータ版リリース)
- **DB 内 Grep (`ququ-core`, `ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app`)**:
  - Oracle（`ALL_OBJECTS` / `ALL_TAB_COMMENTS` / `ALL_TAB_COLUMNS` / `ALL_COL_COMMENTS` / `ALL_SOURCE` 行番号付き）および SQLite（`sqlite_master` 定義ソース＋全テーブルカラム名）のキーワード横断検索機能を追加。
  - 下部ペイン「DB Grep」タブから一致一覧を閲覧し、オブジェクト名挿入および DDL 取得へ即遷移可能。
- **転置表示（単票ビューモード）(`ququ-ui`)**:
  - 読み取り専用結果グリッドおよびテーブル直接編集グリッド双方に「📋 単票ビュー」トグルを追加。
  - 前後レコード移動、縦 1 列フォームでの閲覧・直接編集・`NULL` 設定・詳細/LOB エディタ起動に対応。
- **長文テキスト・LOB 編集ダイアログ (`ququ-ui`)**:
  - 長文・CLOB / JSON / XML のマルチラインポップアップ編集（文字数・行数・バイト数表示、JSON 自動整形、コピー、`NULL` 設定）を追加。
  - BLOB セルの 16 進ダンプ＋ASCII プレビュー、ファイルからのインポート／ファイルへのエクスポートに対応。
- **編集可能判定の高度化 (`ququ-core`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`)**:
  - Oracle の仮想列（`ALL_TAB_COLS.VIRTUAL_COLUMN = 'YES'`）および更新可能ビュー（`ALL_UPDATABLE_COLUMNS`）、SQLite の生成列（`PRAGMA table_xinfo`）を自動検出し、読み取り専用列（`[RO]` バッジ表示＋編集ブロック）として保護。
- **外部テーマ＆キーマップカスタマイズ (`ququ-core`, `ququ-ui`, `ququ-app`)**:
  - `themes/*.toml` の外部カスタムカラーテーマ読込・設定画面選択・サンプルテーマ生成（`nord_sample.toml`）を追加。
  - `config.toml` `[keymap]` による主要ショートカットの動的パース＆再割当（設定ダイアログ編集対応）を実装。

---

## [0.0.7-alpha] - 2026-12-02

### Added (Phase 1〜2 補完＆実用性強化・Phase 3 OSqlEdit 高度化)
- **セッション・実行制御の強化 (`ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app`)**:
  - クエリ実行・追加フェッチ・スクリプト実行の途中キャンセル機能（`Esc` キー・ツールバー「⏹ 停止 (Esc)」・SQLite `InterruptHandle`・Oracle バッチ中断）。
  - 実行ログのエラー行クリックによるエディタ該当行・列ジャンプ（Oracle `line N, column M` / 日本語表記 / SQLite `near "..."` 対応）。
  - 実行計画（Explain Plan）取得・表示機能（`F9` / ツールバー「実行計画」：Oracle `DBMS_XPLAN`・SQLite `EXPLAIN QUERY PLAN` 階層インデント）。
  - バインド変数（`:var_name`）自動検出、型・値入力モーダル（前回値記憶）、およびスクリプト内 `!bind` ディレクティブ対応。
- **オブジェクトブラウザ・DDL・仕様書出力 (`ququ-core`, `ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app`)**:
  - オブジェクト詳細ペインの全 7 タブ実装（`Column` / `Index` / `Constraint` / `R_Constraint` / `Trigger` / `Privilege` / `DDL`）。
  - Oracle `DBMS_METADATA.GET_DDL` 権限不足時のデータディクショナリ（`ALL_TAB_COLUMNS` / `ALL_CONSTRAINTS` / `ALL_INDEXES` / `ALL_VIEWS` / `ALL_SEQUENCES` / `ALL_SOURCE`）からの DDL フォールバック再構築。
  - オブジェクト DDL の「新規タブで編集」ワークフローを追加。
  - オブジェクト一覧の複数選択（`Ctrl+クリック` / `Shift+クリック` / フィルタ結果全選択）と、Pure Rust 生成 Excel（`.xlsx`）・Markdown（`.md`）・CSV（`.csv`）・HTML（`.html`）でのテーブル仕様書一括出力を実装。
- **SQL エディタ高度化 (`ququ-core`, `ququ-sql`, `ququ-ui`)**:
  - 上部カラムルーラー（10 桁目盛り）、空白・タブ・全角スペース可視化、現在行ハイライト、括弧の対応ハイライト、矩形選択（`Alt + Shift + 矢印`・矩形コピー/削除）。
  - 行コメントトグル（`--` / `Ctrl+/`）、ブロックコメントトグル（`/* ... */`）、インデント一括増減、大文字・小文字変換、選択範囲内置換、タブ複製・左右移動。
  - コンテキスト認識コード補完（`Ctrl+Space`：予約語・組み込み関数・テーブル・`alias.` カラム補完）＆パラメータヒント（`Ctrl+Shift+Space`）。
  - トークンベース SQL 整形フォーマッタ（`Ctrl+Shift+F` / ツールバー「SQL整形」）。
  - `encoding_rs` による UTF-8 / UTF-8 BOM / Shift_JIS (CP932) / EUC-JP 自動判別・変換保存およびステータスバーからの文字コード／改行コード切替。
- **OSqlGrid 強化・履歴・SQL ライブラリ・ウィンドウ復元 (`ququ-core`, `ququ-sql`, `ququ-ui`, `ququ-app`)**:
  - 単一テーブル `SELECT` 結果グリッドから直接「編集モードで開く」導線（`WHERE` / `ORDER BY` 引き継ぎ）。
  - グリッドのキーボードナビゲーション（矢印・`Ctrl+矢印`・`Shift+矢印`・`Tab`・`Enter`・`Home`/`End`）、空行一括削除、選択範囲の一括変換（大文字/小文字・全角↔半角・トリム・連番入力モーダル）。
  - インメモリ行フィルタ、列ヘッダ右クリック昇順/降順ソート、グリッド内検索（`F3` / `Shift+F3`）。
  - 列幅自動調整（ダブルクリック／一括／リセット）、列固定（Freeze Panes）、列の表示/非表示、セル内不可視文字表示、`IN (...)` 句コピー、JSON / Markdown / 詳細エクスポート（区切り文字・囲み文字・文字コード・改行コード指定）。
  - テーブル抽出条件履歴（`filter_history.json`）、SQL 実行履歴（`query_history.sqlite`）、日別ログ自動保存オプション（`AppConfig::auto_save_log`）、SQL ライブラリ（`%APPDATA%\QuQuSQL\sql_lib\`）ツリー表示。
  - ウィンドウ座標・最大化状態の保存復元とマルチモニタ画面外脱出ガード。
- **ドキュメント更新 (`README.md`, `Docs/TODO.md`)**:
  - `README.md` に `cargo install` 詳細手順（タグ指定・上書き更新・アンインストール）を追記し、`Docs/TODO.md` を Phase 3 完了状態へ整理。

---

## [0.0.6-alpha] - 2026-12-01

### Added / Fixed (未配線機能の解消・設定ダイアログ・スクリプト一括実行)
- **設定ダイアログ UI (`ququ-ui`, `ququ-app`)**:
  - メニュー「表示(V) → 設定... (`Ctrl+,`)」およびツールバー「設定...」から `config.toml` 全項目をライブプレビュー付きで編集・保存・キャンセル復元できる設定画面を追加。
- **`AppConfig` 未配線項目の接続 (`ququ-core`, `ququ-ui`)**:
  - `date_format` による日時表示書式整形（`CellValue::write_display_into_with_date_format`）を結果グリッド・編集グリッドへ適用。
  - `collapse_production_connections` をログイン画面の本番セクション初期折りたたみ状態へ連動。
  - `default_encoding` / `default_line_ending` を新規タブ作成・ファイル読込（UTF-8 BOM / 改行コード判別）・保存（BOM / CRLF / LF / CR 変換）へ連動。
- **複数文スクリプト一括実行 (`ququ-db`, `ququ-ui`, `ququ-app`)**:
  - `DbCommand::ExecuteScript` / `DbEvent::ScriptFinished` とメニュー「SQL(Q) → ▶▶ スクリプト全体を実行 (`Ctrl+Shift+Enter`)」・ツールバー「▶▶ 全実行」を追加（全ステートメントに対する事前安全ガード・エラー時停止・DDL 実行時サイドバー自動更新対応）。
- **接続・安全ガード・状態保存の強化 (`ququ-ui`, `ququ-app`)**:
  - ログイン画面の Oracle TNS モード編集フォームに `tnsnames.ora` エイリアス候補コンボボックス・再読込・読込元パス表示を追加。
  - 接続プロファイル編集画面にカスタムアクセントカラー（カラーピッカー・HEX 入力・環境既定リセット）を追加。
  - 未コミット変更が残っている状態での「接続(C) → 切断」にキャンセル既定の確認モーダルを追加。
  - ウィンドウサイズ（`WindowState.width` / `height`）を実行中に同期し、終了時保存・次回起動時復元が機能するよう修正。
- **ドキュメント更新 (`Docs/TODO.md`)**:
  - 現時点の実装状況と仕様書を照合し、`Docs/TODO.md` を最新のタスク一覧へ刷新。

---

## [0.0.5-alpha] - 2026-11-27

### Changed
- **ライセンス変更 (`Cargo.toml`, `LICENSE`, `README.md`)**: プロジェクトのライセンスを `GPL-3.0-or-later`（GNU General Public License v3.0 or later）へ統一し、ルートに `LICENSE` ファイルを追加。
- **プロジェクトルート `README.md` 刷新**: バッジ、開発方針、主な特徴、7 クレート構成の Mermaid アーキテクチャ図・責務表、ビルド／テスト手順、ドキュメント一覧を整備。

---

## [0.0.4-alpha] - 2026-11-27

### Added (Phase 2: テーブル直接編集・UI 強化)
- **直接編集モデル・エクスポート基盤 (`ququ-core`)**:
  - `EditableTableData`, `RowKey`, `GridPatch`（セル編集・行追加/複製/削除マーク・ステップ単位 Undo/Redo・矩形選択統計 `SelectionStats`）を追加。
  - `parse_tsv`（Excel 形式クォート・セル内改行対応）、`export_csv`、`export_csv_with_header`、`export_tsv`、`export_insert_sql`、`format_sql_literal` を実装。
- **最小差分パラメータ化 DML 生成 (`ququ-sql`)**:
  - `generate_grid_dml` により削除（DELETE）→ 変更列のみ最小更新（UPDATE）→ 新規挿入（INSERT）をパラメータ化 SQL（SQLite `?n` / Oracle `:n` + `CHARTOROWID`）および確認モーダル用プレビュー文として生成。
- **SAVEPOINT 保護下のバッチ適用 (`ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`)**:
  - `DbSession::load_table_for_edit` と `DbSession::apply_dml_batch` を追加し、`SAVEPOINT ququ_grid_apply` と厳密 1 行更新/削除検証（失敗時は全バッチロールバック、自動 `COMMIT` なし）を実装。
  - 読み取り専用セッション時の `ApplyGridDml` ブロックを追加。
- **グリッド編集・範囲コピー・UI/UX 改善 (`ququ-ui`, `ququ-app`)**:
  - オブジェクトブラウザ右クリック「グリッドで開く」、`WHERE` / `ORDER BY` 絞り込み再読込、セルインライン編集（ダブルクリック / `F2`）・`NULL` 設定（`Del`）・行追加/複製/削除・`Undo`/`Redo`・差分セル着色（更新黄・挿入緑・削除赤）、適用前 SQL プレビュー確認モーダル、`Rollback` 後の自動再読込に対応。
  - マウスドラッグ・`Shift+クリック`・行/列ヘッダクリックによる複数セル矩形選択、リアルタイム集計（セル数・数値件数・合計・平均・最小・最大）、選択範囲の TSV / CSV コピー（カラム名あり／なし両対応）、CSV / TSV / INSERT 文ファイル保存を追加。
  - サイドバーのカラム詳細で右クリックによる「カラム名をコピー」「全カラム名をコピー (カンマ区切り)」を追加。
  - ログペインの右クリックメニュー（「ログのコピー」「ログのクリア」）を追加し、ペイン全体（右側余白含む）で右クリックが反応するよう改善。
  - Zed 風の SQL タブバー（左右横移動ボタン `←`/`→`・横スクロール・各タブの `×` 閉じるボタン）と、アプリ終了時の未保存 SQL タブ警告を追加し、豆腐文字（`✕`）を解消。

---

## [0.0.3-alpha] - 2026-11-27

### Fixed / Improved
- **SQLite カラム長 (`len`) 表示対応 (`ququ-db-sqlite`)**: `PRAGMA table_info` の型文字列（例：`char(20)`、`number(10, 2)`）から型名と長さ部分を分離し、詳細ペインの `len` 列へ表示するよう改善（単体テスト追加）。
- **結果グリッドの数値右寄せ＆セル全体クリック対応 (`ququ-ui`)**: 数値型（`Int` / `Float` / `Decimal`）および行番号 `#` 列を右寄せ描画し、セル矩形全体でクリック選択・右クリックメニューが反応するよう改善。
- **サイドバー行全体選択・ホバー改善 (`ququ-ui`, `ququ-app`)**: オブジェクト一覧・カラム詳細の各セルで文字の後ろの余白を含めてクリック選択・ダブルクリック挿入・右クリック・指アイコンホバーが効くよう改善し、カラム詳細の選択行ハイライトを追加。

---

## [0.0.2-alpha] - 2026-11-27

### Added
- **メニュー「ヘルプ(H)」→「バージョン情報...」**（バージョン番号は `CARGO_PKG_VERSION` を参照しソース内ハードコーディングを排除）。
- **DDL 実行時のサイドバー自動更新**（サイドバー表示中に `CREATE TABLE` 等の DDL を実行するとオブジェクト一覧を自動再読込）。
- **オブジェクト一覧右クリックメニュー拡充**:
  - 「DDL を取得」（取得した DDL をアクティブな SQL エディタへ貼り付け）。
  - 「SELECT 文を挿入 (全項目)」（対象テーブルの全カラムを展開した整形済み `SELECT` 文を挿入）。
- **テスト・ドキュメント拡充**:
  - 全 24 本の Rust ソースファイルへ日本語ドキュメントコメント（`//!` / `///`）および処理コメントを整備。
  - 全 6 ライブラリクレートへ `#![warn(missing_docs)]` を適用し、`ququ-core` / `ququ-sql` に Doctest を追加。
  - `ququ-core` / `ququ-sql` / `ququ-db`（モックワーカー結合テスト）/ `ququ-db-sqlite` / `ququ-db-oracle` / `ququ-ui` の単体・結合テストを拡充。
  - `Docs/` 配下の仕様書・設計書を現在の実装内容へ同期最新化。

---

## [0.0.1-alpha] - 2026-11-27

### Added
- **Phase 1 MVP（7 クレート構成のマルチクレート Workspace と基盤実装）**:
  - **マルチクレート骨格 (`Cargo.toml`)**: `ququ-core`, `ququ-sql`, `ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app` の 7 クレート構成とハイブリッド最適化プロファイルを整備。
  - **省メモリコア＆設定 (`ququ-core`)**: 1 次元フラット配列 `ResultSet`、`Decimal(CompactString)` による高精度 `NUMBER` 保持、パスワード非保存・メモリゼロクリア付き接続プロファイル、環境区分（`Local` / `Development` / `Staging` / `Production`）、`tnsnames.ora` パーサを実装。
  - **SQL 解析・安全判定 (`ququ-sql`)**: SQL トークナイザ、セミコロン `;` 区切りの文分割＆カーソル位置抽出、`StatementKind` 判定、`WHERE` 句なし `UPDATE` / `DELETE` 検知を実装。
  - **非同期 DB ワーカー＆ドライバ (`ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`)**: UI 非ブロッキングの専用 DB ワーカー、SQLite 手動トランザクション（`BEGIN TRANSACTION` / 明示 `COMMIT` / `ROLLBACK`）、Pure Rust Oracle ドライバ（`oracle-rs`、ISO 日時・`NUMBER` 厳密保持・カーソル追加フェッチ・メタデータ取得）を実装。
  - **GUI＆誤操作防止 UI (`ququ-ui`, `ququ-app`)**: `eframe` (`glow`) + `mimalloc` + Windows 日本語フォント読込による 2×2 スプリットペイン、行番号・SQL ハイライト・検索＆置換バー、仮想スクロール結果グリッド、環境別セクション分離ログイン（本番赤枠折りたたみ＋接続ボタン警告化）、本番接続時の赤系常時警告バナー＋Read-Only 初期接続、キャンセル固定の安全確認モーダルを実装。

### Fixed
- 2×2 スプリットペイン間のウィジェット ID 衝突を各ペイン固有の `id_salt` で解消 (`ququ-ui`)。
- サイドバーのオブジェクト一覧・カラム詳細ホバー時のカーソルを指アイコン（ポインター）に変更 (`ququ-ui`)。

---

### Added (Docs)
- **仕様・設計ドキュメント一式を作成 (`Docs/`)**:
  - `SPECIFICATION.md`: 製品要件・非機能要件（高速起動・省メモリ）・OSqlEdit / OSqlGrid 統合機能仕様・テーブル仕様書出力・オブジェクト DDL 編集・Phase 1〜4 ロードマップを策定。
  - `GUI_DESIGN.md`: 2×2 スプリットペイン構成、タブ設計、編集状態カラーリング、ショートカット一覧を定義。
  - `ARCHITECTURE.md`: Cargo Workspace による 7 クレート構成、Pure Rust Oracle (`oracle-rs`) + SQLite 戦略、省メモリデータ構造・非同期ワーカー設計を策定。
  - `SETTINGS_DESIGN.md`: Windows 標準ディレクトリ構成、`config.toml` / `connections.toml` / `window_state.json` 仕様を定義。
  - `DEVELOPMENT.md`: 開発環境セットアップ、ハイブリッド最適化ビルドプロファイル、クレート境界規約を整備。
  - `TESTING.md`: クレート別テスト戦略・パフォーマンス計測基準を定義。
  - `SECURITY.md`: メモリ安全性・パスワード非保存・本番誤操作防止ポリシーを定義。
  - `TODO.md`: 実装前の全確認項目（Oracle Pure Rust、Oracle+SQLite、`TextEdit` 段階移行、初期スコープ、Windows 優先）を確定記録。
