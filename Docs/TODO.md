# QuQuSQL 開発 TODO リスト（v0.0.6-alpha 時点）

現在の実装状況（Phase 1 MVP・Phase 2 OSqlGrid コア完了）と仕様書（[SPECIFICATION.md](./SPECIFICATION.md) / [GUI_DESIGN.md](./GUI_DESIGN.md) / [SETTINGS_DESIGN.md](./SETTINGS_DESIGN.md)）をコードベースと照合し、**実装済みだが未配線の機能**・**既存フェーズの取りこぼし**・**今後の開発項目**を整理しています。

---

## 1. 最優先：実装済みだが使える状態になっていない・未配線の項目（完了）

コアやモデルに実装があるものの、UI やアプリ本体に配線されていない（または設定値が反映されていない）項目です。

- [x] **設定ダイアログ UI の実装 (`ququ-ui`, `ququ-app`)**
  - メニュー「表示(V) → 設定... (Ctrl+,)」およびツールバー「設定...」から `config.toml` 全項目を編集可能（ライブプレビュー・OK で保存・キャンセルでロールバック・既定値リセット対応）。
- [x] **`AppConfig` 未配線フィールドのロジック接続 (`ququ-core`, `ququ-ui`)**
  - `collapse_production_connections`: `UiState::new` および設定保存時に `login_dialog.production_expanded` へ反映。
  - `date_format`: `CellValue::write_display_into_with_date_format` を実装し、結果グリッドおよび編集グリッドの日時表示へ適用。
  - `default_encoding` / `default_line_ending`: 新規タブ作成時の初期設定反映、ファイル読込時の UTF-8 BOM・改行コード自動判別、保存時の BOM・CRLF/LF/CR 変換出力に対応。
- [x] **ウィンドウサイズ (`WindowState.width` / `height`) の保存書き戻し (`ququ-app`)**
  - `QuQuApp::update` 内で現在の `inner_rect` サイズを `window_state` へ同期するよう配線。
- [x] **複数文スクリプト一括実行の UI 配線 (`ququ-ui`, `ququ-db`, `ququ-app`)**
  - `ququ_sql::split_statements` を利用した「SQL(Q) → ▶▶ スクリプト全体を実行 (Ctrl+Shift+Enter)」およびツールバー「▶▶ 全実行」を実装（Read-Only・本番/検証・WHERE なし DML・暗黙コミット DDL の事前安全ガード＆エラー時停止・DDL 実行時サイドバー自動更新に対応）。
- [x] **`tnsnames.ora` エイリアス候補の選択 UI 配線 (`ququ-ui`)**
  - ログインダイアログの Oracle TNS モード編集画面へ `find_tnsnames_path` / `parse_tnsnames` による候補コンボボックス・再読込ボタン・読込元パス表示を追加。
- [x] **接続プロファイルのカスタムアクセントカラー編集 UI (`ququ-ui`)**
  - プロファイル編集画面へカラーピッカー・`#RRGGBB` 入力欄・「環境既定」リセットボタンを追加。
- [x] **未コミット変更がある状態での「切断」ガード (`ququ-ui`)**
  - 未コミット変更が残っている状態でメニュー「接続(C) → 切断」を押した際に、キャンセル既定の確認モーダル（`ConfirmAction::DisconnectWithUncommitted`）を表示するよう実装。

---

## 2. Phase 1〜2 補完・実用性強化（優先度：高）

Phase 1〜2 の範囲で未実装となっている実務上重要な項目です。

### セッション・実行制御
- [ ] **クエリ実行の途中キャンセル機能 (`ququ-db`, `ququ-db-oracle`, `ququ-db-sqlite`, `ququ-ui`)**
  - 長時間クエリ実行中に `Esc` または停止ボタンで中断できる仕組み（現在は `busy` 中にボタン無効化するのみ）。
- [ ] **エラー行・列番号からのエディタジャンプ (`ququ-ui`)**
  - 実行ログのエラー行クリックで該当行・列へカーソル移動する機能。

### オブジェクトブラウザ・DDL
- [ ] **オブジェクト詳細ペインの残りタブ実装 (`ququ-db`, `ququ-db-oracle`, `ququ-db-sqlite`, `ququ-ui`)**
  - 現在は `Column` タブのみ実装済み。`Index` / `Constraint` / `R_Constraint` / `Trigger` / `Privilege` / `DDL(Source)` タブを追加する。
- [ ] **Oracle `get_ddl` 権限不足時のフォールバック再構築 (`ququ-db-oracle`)**
  - `DBMS_METADATA.GET_DDL` が権限エラーになった際、`ALL_TAB_COLUMNS` / `ALL_CONSTRAINTS` / `ALL_INDEXES` / `ALL_VIEWS` 等から DDL を再構築するフォールバック。

### OSqlGrid（表データ閲覧・編集）
- [ ] **SQL 実行結果グリッドから直接「編集モードで開く」導線 (`ququ-ui`)**
  - 現在はオブジェクト一覧右クリックからのみ編集可能。単一テーブル `SELECT` 結果から編集グリッドへ移行できるようにする。
- [ ] **グリッドのキーボード操作強化 (`ququ-ui`)**
  - 矢印キー・`Tab`・`Enter`・`Home`/`End`・`Ctrl+矢印` によるセル移動、空行一括削除、選択範囲の一括変換（大文字/小文字・全角/半角・トリム・連番入力）。
- [ ] **インメモリフィルタ＆ソート・グリッド内検索 (`ququ-ui`)**
  - 取得済みデータの列ソート・フィルタ、および `F3` / `Shift+F3` によるセル検索ハイライト移動。
- [ ] **グリッド表示カスタマイズ・クリップボード／出力拡張 (`ququ-core`, `ququ-ui`)**
  - 列幅自動調整（ダブルクリック／一括）・列固定（Freeze Panes）・列の表示/非表示・セル内不可視文字表示。
  - `IN (...)` 句コピー、JSON / Markdown テーブルエクスポート、文字コード・囲み文字指定エクスポート。
  - 抽出条件（`WHERE` / `ORDER BY`）の履歴保存・復元。
- [ ] **ウィンドウ座標・最大化保存とマルチモニタ画面外脱出ガード (`ququ-core`, `ququ-app`)**

---

## 3. Phase 3：OSqlEdit 高度化（次期メインフェーズ）

- [ ] **SQL エディタ高度化（`ropey` 独自エディタへの段階移行）**
  - 矩形選択（`Alt + ドラッグ` / `Alt + Shift + 矢印`）
  - 上部カラムルーラー（10 桁目盛り）、半角/全角スペース・タブ・改行記号の可視化
  - 括弧の対応ハイライト、現在行ハイライト
  - コメントアウト / 解除トグル（`--` / `/* ... */`）、インデント一括増減、大文字・小文字変換、選択範囲内置換
  - タブ並べ替え・複製
- [ ] **コンテキスト認識コード補完 (`ququ-sql`, `ququ-ui`)**
  - SQL 予約語・組み込み関数補完
  - `FROM` / `JOIN` 句後のテーブル・ビュー・シノニム補完（コメント併記）
  - テーブル別名（エイリアス）解析による `alias.` カラム補完
  - パラメータヒント（`Ctrl + Shift + Space`）
- [ ] **実行計画（Explain Plan）表示 (`ququ-db`, `ququ-db-oracle`, `ququ-db-sqlite`, `ququ-ui`)**
  - Oracle：`EXPLAIN PLAN` / `DBMS_XPLAN` のインデントテキスト出力
  - SQLite：`EXPLAIN QUERY PLAN` の出力
- [ ] **バインド変数対応 (`ququ-sql`, `ququ-db`, `ququ-ui`)**
  - `:var_name` の自動検出、値・型入力ダイアログ（前回値記憶）、スクリプト内 `!bind` コマンド対応
- [ ] **SQL 整形（フォーマッタ）(`ququ-sql`, `ququ-ui`)**
- [ ] **文字コード自動判別・変換保存＆改行コード変換 (`ququ-core`, `ququ-ui`)**
  - UTF-8 / UTF-8 BOM / Shift_JIS (CP932) / EUC-JP の自動判別・変換保存、CRLF / LF / CR 切替
- [ ] **テーブル仕様書（定義書）一括出力 (`ququ-core`, `ququ-db`, `ququ-ui`)**
  - オブジェクト一覧の複数選択対応（`Ctrl+クリック` / `Shift+クリック` / フィルタ結果全選択）
  - Excel（`.xlsx`：Pure Rust 生成）・Markdown（`.md`）・CSV / HTML 出力
- [ ] **オブジェクト DDL 編集ワークフロー (`ququ-ui`)**
  - `DDL(Source)` タブからの新規 SQL タブ展開・編集・安全確認付き反映
- [ ] **履歴・SQL ライブラリの永続化 (`ququ-core`, `ququ-ui`)**
  - SQL 実行履歴（`%LOCALAPPDATA%\QuQuSQL\cache\query_history.sqlite`）の保存・検索・再利用
  - フィルタ入力履歴（`filter_history.json`）、実行ログ自動ファイル保存オプション
  - SQL ライブラリ（`%APPDATA%\QuQuSQL\sql_lib\` のツリー表示・挿入・実行）

---

## 4. Phase 4：運用強化・拡張（将来フェーズ）

- [ ] **DB 内 Grep**: `USER_SOURCE` / `ALL_SOURCE`・テーブル/カラム名・コメントの横断検索
- [ ] **転置表示（単票ビューモード）＆長文・LOB 編集ダイアログ**: カラム数が多いレコードの縦 1 列編集、CLOB/JSON/XML ポップアップ編集、BLOB バイナリプレビュー・入出力
- [ ] **編集可能判定の高度化**: 更新可能ビュー判定（`USER_UPDATABLE_COLUMNS`）、仮想列の自動読み取り専用化
- [ ] **テーマ＆キーマップのカスタマイズ**: `themes/*.toml` 外部定義読込、`config.toml` `[keymap]` によるショートカット再割当
- [ ] **将来検討バックログ（初期スコープ外）**:
  - PL/SQL 開発支援（`DBMS_OUTPUT`・コンパイルエラー行ジャンプ・パッケージ編集）
  - OS 資格情報ストア連携によるパスワード暗号化保存（オプトイン）
  - DB サーバー監視ダッシュボード、マクロ機能、macOS / Linux 対応

---

## 5. 確定済みの設計方針（アーカイブ）

Phase 1 着手前に確定した基本方針です（すべて実装に反映済み）：

- [x] **Oracle 接続方式**: Pure Rust（`oracle-rs`）＋ `tnsnames.ora` 独自パーサ
- [x] **初期対応 DBMS**: Oracle Database + SQLite（`rusqlite` bundled）
- [x] **エディタ基盤**: Phase 1 は `egui::TextEdit` ＋カスタム `Layouter` → Phase 3 で `ropey` 独自エディタへ段階移行
- [x] **初期優先度**: データ操作 SQL（SELECT/INSERT/UPDATE/DELETE）＋Commit/Rollback＋検索置換を最優先、パスワードは都度入力、デフォルト UTF-8、実行計画はインデントテキスト方式
- [x] **ターゲット OS**: Windows 10/11 (x86_64) 優先、システムフォント活用、`%APPDATA%` / `%LOCALAPPDATA%` 準拠
- [x] **セッション・型・描画規約**: 1 ウィンドウ＝1 接続、DATE は ISO 形式、NUMBER は `Decimal(CompactString)` 厳密保持、セミコロン区切り、デフォルト 1,000 行フェッチ上限、`glow` バックエンド
