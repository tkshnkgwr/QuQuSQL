# QuQuSQL 開発 TODO リスト

現在の実装状況と仕様書（[SPECIFICATION.md](./SPECIFICATION.md) / [GUI_DESIGN.md](./GUI_DESIGN.md) / [SETTINGS_DESIGN.md](./SETTINGS_DESIGN.md)）をコードベースと照合し、**残りの細かなブラッシュアップ候補・将来バックログ**と**完了済み項目**を整理しています。

> **現在の到達点 (`v0.1.7-beta`)**: Phase 1（MVP 基盤）・Phase 2（OSqlGrid 直接編集）・Phase 1〜2 補完＆実用性強化・Phase 3（OSqlEdit 高度化）・**Phase 4（運用強化・拡張）** の全計画フェーズに加え、**Phase 5-0（マルチ DBMS 共通基盤整備）** が完了済みです！

---

## 1. 細かなブラッシュアップ候補（任意・中〜低優先度）

全主要フェーズ完了後、仕様書との照合で残っている細かな改善ポイントです。

- [ ] **OSqlGrid コピペ・行操作の細部強化 (`ququ-ui`)**
  - 1 セルコピー → 複数選択セルへの一括ペースト
  - 現在行の「上へ挿入」「下へ挿入」
  - 大量件数 DML 反映時の進捗インジケータ表示
- [ ] **テーブル仕様書の複数テーブル選択出力の拡張 (`ququ-core`, `ququ-app`, `ququ-ui`)**
  - オブジェクトパネルでテーブル名を複数選択した際、テーブル仕様書（Markdown / HTML / CSV）をテーブル名で作成し、選択テーブル分の個別ファイル出力か 1 ファイルへのまとめ出力かを選択できるようにする
  - 出力先が Excel ファイル（`.xlsx`）の場合はシート別に作成する
- [ ] **SQL エディタの `ropey` 独自エディタ本格移行 (`ququ-ui`)**
  - マウスによる `Alt + ドラッグ` 矩形選択、超巨大 SQL ファイル（数万行〜）の高速編集

---

## 2. 将来検討バックログ（初期スコープ外）

- [ ] **マルチ DBMS 対応（PostgreSQL / MySQL / SQL Server）**: Phase 5-0 共通基盤整備完了・Phase 5-1 以降は将来実装予定（[MULTI_DBMS_ROADMAP.md](./MULTI_DBMS_ROADMAP.md) 参照）
- [ ] **PL/SQL 開発支援（Oracle）**: `DBMS_OUTPUT` 出力・コンパイルエラー行ジャンプ・パッケージ編集
- [ ] **OS 資格情報ストア連携**: Windows Credential Manager 等によるパスワード暗号化保存（オプトイン）
- [ ] **DB サーバー監視ダッシュボード**: セッション・ロック・表領域監視
- [ ] **マクロ機能・macOS / Linux 対応**

---

## 3. 完了済みアーカイブ

### 品質・CI 改善・自動更新・UI ブラッシュアップ（v0.1.3-beta 〜 v0.1.7-beta 完了）
- [x] **プロジェクト検査・依存最新化・日英ドキュメント同期（`v0.1.7-beta`）**: `/project-inspector` ＆ `/docs-sync` に基づき、動的型混在ソートの全順序保証＆降順時 `NULL` 末尾固定、`checked_sub`・`saturating_add`・`i64::try_from` 安全化、Oracle `LIKE` エスケープ、`format_iso_datetime_into` の `MM` 判別修正と回帰テスト追加、`common_lib v0.7.0` 更新、日英ドキュメント同期を実施。
- [x] **リリース前総点検・モジュール分割（`v0.1.6-beta`）**: `/full-release-audit` による安全ガード・グリッド・DB ワーカー修正＆E2E 回帰テスト追加、`grid/editor.rs`・`ququ-db-oracle/src/lib.rs`・`editor.rs` のサブモジュール分割。
- [x] **自動更新機能実装（`v0.1.5-beta`）**: `common_lib v0.6.0`（`auto_update`, `egui`）を導入し、GitHub Releases 照会・SHA-256 検証付き自己置換・更新バッジ・設定/ヘルプ導線・`vivivi` 準拠 CI/Release ワークフローを整備。
- [x] **肥大ファイル段階分割（`v0.1.5-beta`）**: `ququ-ui/src/dialogs.rs`（5 サブモジュール化）および `ququ-db/src/worker.rs`（4 サブモジュール化）。
- [x] **Clippy 修正・プロジェクト検査対応 (`v0.1.4-beta`)**: `clippy::needless-borrow` 修正、`rust-version = "1.95"` 同期、`DbWorker::drop` キャンセル送信、`build_stored_zip` / `build_history_highlight_job` 境界ガード、デッドコード整理、`release.yml` 追加。
- [x] **検索ハイライト・UI ブラッシュアップ (`v0.1.3-beta`)**: `tnsnames.ora` 自動探索拡張、DB 情報ダイアログ刷新、DDL の新規 SQL タブ表示、エディタ/履歴検索ハイライト、SQL ライブラリポップアップ、線画アイコン統一。

### UI 刷新・DB 情報・操作性改善（v0.1.2-beta 完了）
- [x] **選択行の連続実行対応 (`ququ-sql`, `ququ-ui`)**: 選択範囲に `;` 区切りの複数 SQL 文（`INSERT` 連続実行等）が含まれる場合、`▶ 実行 (F5)` から自動で連続実行（エラー時停止・タブ全体 `!bind` マージ）へ委譲。
- [x] **ツールバー単色線画アイコン化・メニュー簡素化・Vivivi スタイル設定＆DB 情報画面 (`ququ-core`, `ququ-db`, `ququ-ui`, `ququ-app`)**: ツールバーを単色線画アイコン＋ツールチップへ統一、接続中 DB 情報のタイトルバー表示、Vivivi スタイル左右 2 ペイン設定画面、および Oracle / SQLite のバージョン・文字コード・メモリ・表領域・セッションを自動収集するデータベース情報画面を追加。
- [x] **`tnsnames.ora` 読み込み強化 (`ququ-core`, `ququ-db-oracle`, `ququ-ui`)**: UTF-8 / UTF-8 BOM / Shift-JIS (CP932) 自動判別、スペース入りカンマ区切り複数エイリアス全展開、`TNS_ADMIN` のファイル直指定・引用符トリム対応。

### Phase 5-0：マルチ DBMS 共通基盤整備（v0.1.1-beta 完了）
- [x] **方言抽象化・プロファイル拡張 (`ququ-core`)**: `DbType` / `SqlDialect` に `Postgres` / `Mysql` / `Mssql` を追加し、`to_dialect()` / `default_port()` / `requires_password()` / `is_file_based()` を集約。`ConnectionProfile` へ `database` / `ssl_mode`（`SslMode`） / `trust_server_certificate` / `instance_name` を `#[serde(default)]` で後方互換追加。`export`（`quote_identifier` / `format_sql_literal`）の 5 方言対応。
- [x] **差分 DML 生成・UI 5 方言対応 (`ququ-sql`, `ququ-ui`)**: `dml_gen`（プレースホルダ・`ctid` / `ROWID` / PK）の 5 方言対応、接続ダイアログ動的フォーム切替、実行ログのエラー行ジャンプパーサ 5 方言対応を実装。

### Phase 4：運用強化・拡張（v0.1.0-beta 完了）
- [x] **DB 内 Grep (`ququ-core`, `ququ-db`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`, `ququ-app`)**:
  - Oracle（`ALL_OBJECTS` / `ALL_TAB_COMMENTS` / `ALL_TAB_COLUMNS` / `ALL_COL_COMMENTS` / `ALL_SOURCE` 行番号付き）および SQLite（`sqlite_master` 定義ソース＋全テーブルカラム名）のキーワード横断検索
  - 下部「DB Grep」タブから結果閲覧・オブジェクト名挿入・DDL 取得へ即遷移
- [x] **転置表示（単票ビューモード）(`ququ-ui`)**:
  - 読み取り専用結果グリッドおよび編集グリッド双方に「📋 単票ビュー」トグルを追加（前後レコード移動・縦 1 列フォームでの直接編集・`NULL` 設定・詳細/LOB 起動対応）
- [x] **長文テキスト・LOB 編集ダイアログ (`ququ-ui`)**:
  - 長文・CLOB / JSON / XML のマルチラインポップアップ編集（文字数/行数/バイト数表示・JSON 整形・コピー・NULL 設定）
  - BLOB セルの 16 進ダンプ＋ASCII プレビュー、ファイルからのインポート／ファイルへのエクスポート
- [x] **編集可能判定の高度化 (`ququ-core`, `ququ-db-sqlite`, `ququ-db-oracle`, `ququ-ui`)**:
  - Oracle の仮想列（`ALL_TAB_COLS.VIRTUAL_COLUMN = 'YES'`）および更新可能ビュー（`ALL_UPDATABLE_COLUMNS`）判定、SQLite の生成列（`PRAGMA table_xinfo`）自動検出
  - 編集不可列へ `[RO]` バッジ表示＋インライン編集・NULL・変換・単票編集を自動ブロック
- [x] **テーマ＆キーマップのカスタマイズ (`ququ-core`, `ququ-ui`, `ququ-app`)**:
  - `themes/*.toml` 外部カスタムカラーテーマの読込・設定画面選択・サンプルテーマ自動生成（`nord_sample.toml`）
  - `config.toml` `[keymap]` による主要ショートカットの動的パース＆再割当（設定ダイアログ編集対応）

### Phase 3：OSqlEdit 高度化（v0.0.7-alpha 完了）
- [x] **SQL エディタ高度化**: カラムルーラー、空白/タブ/全角スペース可視化、現在行/対応括弧ハイライト、`Alt+Shift+矢印` 矩形選択、コメントトグル、インデント一括増減、大文字/小文字変換、選択範囲内置換、タブ複製・左右移動
- [x] **コンテキスト認識コード補完＆パラメータヒント**: `Ctrl+Space`（予約語・関数・テーブル・`alias.` カラム補完）、`Ctrl+Shift+Space`（関数シグネチャ）
- [x] **SQL 整形・文字コード変換・実行計画・バインド変数・テーブル仕様書一括出力（Pure Rust `.xlsx`/`.md`/`.csv`/`.html`）・DDL 新規タブ編集・SQL 実行履歴（`query_history.sqlite`）・自動ログ保存・SQL ライブラリ**

### Phase 1〜2 補完・実用性強化（v0.0.7-alpha 完了）
- [x] **途中キャンセル（`Esc`/停止ボタン）・エラー行ジャンプ・オブジェクト詳細全 7 タブ・Oracle DDL フォールバック再構築・結果グリッドから編集モード移行・キーボード操作＆一括変換・インメモリフィルタ/ソート/検索・表示カスタマイズ＆出力拡張・抽出条件履歴・ウィンドウ座標＆最大化復元＆画面外脱出ガード**

### Phase 1 MVP・Phase 2 OSqlGrid コア・設定 UI（v0.0.1〜v0.0.6-alpha 完了）
- [x] **7 クレート基盤・Oracle Pure Rust (`oracle-rs`) / SQLite (`rusqlite`)・パスワード非保存・手動トランザクション徹底・本番環境ガード・OSqlGrid 直接編集 (`GridPatch` / `SAVEPOINT` 保護バッチ適用)・設定ダイアログ UI・複数文スクリプト一括実行**
