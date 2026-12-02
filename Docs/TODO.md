# QuQuSQL 開発 TODO リスト

現在の実装状況と仕様書（[SPECIFICATION.md](./SPECIFICATION.md) / [GUI_DESIGN.md](./GUI_DESIGN.md) / [SETTINGS_DESIGN.md](./SETTINGS_DESIGN.md)）をコードベースと照合し、**これから着手する未実装項目**と**完了済み項目**を整理しています。

> **現在の到達点**: Phase 1（MVP 基盤）・Phase 2（OSqlGrid 直接編集）・Phase 1〜2 補完＆実用性強化・**Phase 3（OSqlEdit 高度化）** がすべて完了済み。次期フェーズは **Phase 4（運用強化・拡張）** です。

---

## 1. Phase 4：運用強化・拡張（次期フェーズ）

- [ ] **DB 内 Grep**: `USER_SOURCE` / `ALL_SOURCE`・テーブル/カラム名・コメントの横断検索
- [ ] **転置表示（単票ビューモード）＆長文・LOB 編集ダイアログ**: カラム数が多いレコードの縦 1 列編集、CLOB/JSON/XML ポップアップ編集、BLOB バイナリプレビュー・入出力
- [ ] **編集可能判定の高度化**: 更新可能ビュー判定（`USER_UPDATABLE_COLUMNS`）、仮想列の自動読み取り専用化
- [ ] **テーマ＆キーマップのカスタマイズ**: `themes/*.toml` 外部定義読込、`config.toml` `[keymap]` によるショートカット再割当
- [ ] **将来検討バックログ（初期スコープ外）**:
  - PL/SQL 開発支援（`DBMS_OUTPUT`・コンパイルエラー行ジャンプ・パッケージ編集）
  - OS 資格情報ストア連携によるパスワード暗号化保存（オプトイン）
  - DB サーバー監視ダッシュボード、マクロ機能、macOS / Linux 対応

---

## 2. 完了済みアーカイブ

### Phase 3：OSqlEdit 高度化（完了）
- [x] **SQL エディタ高度化 (`ququ-ui`)**:
  - 上部カラムルーラー（10 桁目盛り）、空白・タブ・全角スペース可視化、現在行ハイライト、括弧の対応ハイライト
  - 矩形選択（`Alt + Shift + 矢印`、矩形ハイライト・矩形コピー・矩形削除）
  - 行コメントトグル（`--` / `Ctrl+/`）、ブロックコメントトグル（`/* ... */`）、インデント一括増減、大文字・小文字変換、選択範囲内置換
  - タブ並べ替え（左へ移動／右へ移動）・タブ複製（タブ右クリックメニュー）
- [x] **コンテキスト認識コード補完＆パラメータヒント (`ququ-sql`, `ququ-ui`)**:
  - `Ctrl+Space` でコンテキストに応じた予約語・組み込み関数・`FROM`/`JOIN` 後テーブル（コメント併記）・`alias.` エイリアス解析によるカラム補完をポップアップ提示
  - `Ctrl+Shift+Space` で組み込み関数の引数シグネチャをパラメータヒント表示
- [x] **SQL 整形（フォーマッタ）(`ququ-sql`, `ququ-ui`)**:
  - `Ctrl+Shift+F`・ツールバー「SQL整形」・編集メニューからトークンベース SQL 整形を実行
- [x] **日本語レガシー文字コード自動判別・変換保存 (`ququ-core`, `ququ-ui`)**:
  - `encoding_rs` による UTF-8 / UTF-8 BOM / Shift_JIS (CP932) / EUC-JP 自動判別・変換保存、ステータスバーからの文字コード／改行コード（CRLF/LF/CR）切替、および詳細エクスポートでの Shift_JIS / EUC-JP 対応
- [x] **実行計画（Explain Plan）表示 (`ququ-db`, `ququ-db-oracle`, `ququ-db-sqlite`, `ququ-ui`)**:
  - `F9` / ツールバー「実行計画」で Oracle（`EXPLAIN PLAN` + `DBMS_XPLAN.DISPLAY`）・SQLite（`EXPLAIN QUERY PLAN` 階層インデント）を下部「実行計画」タブへ出力
- [x] **バインド変数対応 (`ququ-sql`, `ququ-ui`)**:
  - `:var_name` 自動検出、型・値入力モーダル（前回値記憶）、スクリプト内 `!bind` ディレクティブ対応
- [x] **テーブル仕様書（定義書）一括出力 (`ququ-core`, `ququ-db`, `ququ-ui`, `ququ-app`)**:
  - オブジェクト一覧の複数選択（`Ctrl+クリック` / `Shift+クリック` / フィルタ結果全選択）と、Pure Rust 生成 Excel（`.xlsx`）・Markdown（`.md`）・CSV（`.csv`）・HTML（`.html`）の一括出力
- [x] **オブジェクト DDL 編集ワークフロー (`ququ-ui`)**:
  - `DDL` タブの「✏ 新規タブで編集」から新規 SQL タブへ展開し、編集後に安全確認付きで反映可能
- [x] **SQL 実行履歴・自動ログ保存・SQL ライブラリ (`ququ-core`, `ququ-ui`, `ququ-app`)**:
  - SQL 実行履歴（`%LOCALAPPDATA%\QuQuSQL\cache\query_history.sqlite`）の永続化・検索・挿入・新規タブ展開・クリア
  - 日別ログファイル自動追記オプション（`AppConfig::auto_save_log` / `%LOCALAPPDATA%\QuQuSQL\logs\`）
  - SQL ライブラリ（`%APPDATA%\QuQuSQL\sql_lib\`）のツリー表示・検索・挿入・開く・フォルダを開く

### Phase 1〜2 補完・実用性強化（完了）
- [x] **クエリ実行の途中キャンセル機能**: `Esc` キー・ツールバー「⏹ 停止 (Esc)」・メニュー「実行中断」（SQLite `InterruptHandle` / Oracle バッチフェッチ＆スクリプト中断）
- [x] **エラー行・列番号からのエディタジャンプ**: 実行ログのエラー行クリックでエディタの該当行・列へカーソル移動
- [x] **オブジェクト詳細ペイン全 7 タブ実装**: `Column` / `Index` / `Constraint` / `R_Constraint` / `Trigger` / `Privilege` / `DDL` タブ（SQLite・Oracle 両対応）
- [x] **Oracle `get_ddl` 権限不足フォールバック再構築**: `DBMS_METADATA.GET_DDL` 失敗時のデータディクショナリ再構築
- [x] **SQL 実行結果グリッドから直接「編集モードで開く」導線**: 単一テーブル `SELECT` 自動判定（`WHERE` / `ORDER BY` 引き継ぎ）
- [x] **グリッドのキーボード操作＆一括編集強化**: 矢印・`Ctrl+矢印`・`Shift+矢印`・`Tab`・`Enter`・`Home`/`End` 移動、空行一括削除、選択範囲の一括変換（大文字/小文字・全角↔半角・トリム・連番入力モーダル）
- [x] **インメモリフィルタ＆ソート・グリッド内検索**: リアルタイム行フィルタ、列ヘッダ右クリック昇順/降順ソート、`F3` / `Shift+F3` セル検索ハイライト移動
- [x] **グリッド表示カスタマイズ・クリップボード／出力拡張**: 列幅自動調整・列固定（Freeze Panes）・列表示/非表示・不可視文字表示、`IN (...)` 句コピー、JSON / Markdown / 詳細エクスポート、`WHERE` / `ORDER BY` テーブル別履歴保存・復元（`filter_history.json`）
- [x] **ウィンドウ座標・最大化保存とマルチモニタ画面外脱出ガード**

### 未配線項目の解消・設定 UI 配線（v0.0.6-alpha 完了）
- [x] **設定ダイアログ UI・`AppConfig` 全項目接続・複数文スクリプト一括実行 UI・`tnsnames.ora` 候補選択 UI・プロファイルカスタムカラー編集・未コミット切断ガード**

### 確定済みの設計方針（すべて実装に反映済み）
- [x] **Oracle Pure Rust 接続 (`oracle-rs`)・SQLite (`rusqlite` bundled)・パスワード非保存・自動 COMMIT 禁止・本番環境ガード・`glow` バックエンド**
