# QuQuSQL ドキュメントハブ (`Docs/`)

**QuQuSQL (Quick Query SQL Tools)** は、Rust と `egui` で構築する超高速・省メモリなネイティブ SQL エディタ兼データグリッド編集ツールです。
定番ツールである **OSqlEdit** の軽快な SQL 開発体験と **OSqlGrid** の Excel ライクなデータ直接編集機能を単一アプリケーションに統合し、高速起動・低メモリ消費・誤操作防止を徹底した設計を目指します。

---

## ドキュメント一覧

### 要件・設計仕様書
| ファイル | 内容 | 主な記載事項 |
| :--- | :--- | :--- |
| [SPECIFICATION.md](./SPECIFICATION.md) | **製品要件・機能仕様書** | コンセプト、非機能要件（起動時間・メモリ目標）、OSqlEdit / OSqlGrid 統合機能、テーブル仕様書出力、DDL 編集、対応 DBMS、ロードマップ |
| [GUI_DESIGN.md](./GUI_DESIGN.md) | **画面・UI/UX 設計書** | 2×2 スプリットペイン構成、各ペインの詳細仕様、グリッド編集の視覚フィードバック、環境別カラーリング、ショートカット一覧 |
| [ARCHITECTURE.md](./ARCHITECTURE.md) | **アーキテクチャ設計書** | Cargo Workspace マルチクレート構成、依存関係図、高速起動・省メモリ戦略、非同期ワーカー、Pure Rust Oracle (`oracle-rs`) & SQLite 設計 |
| [SETTINGS_DESIGN.md](./SETTINGS_DESIGN.md) | **設定管理・プロファイル設計書** | Windows 標準ディレクトリ構成、`config.toml`、`connections.toml`（環境識別色・パスワード都度入力）、ウィンドウ状態記憶 |
| [MULTI_DBMS_ROADMAP.md](./MULTI_DBMS_ROADMAP.md) | **マルチ DBMS 対応設計・ロードマップ** | PostgreSQL / MySQL / SQL Server の Pure Rust ドライバ選定、共通基盤拡張、方言差分マトリクス、段階的実装計画 |

### 開発・品質・運用ドキュメント
| ファイル | 内容 | 主な記載事項 |
| :--- | :--- | :--- |
| [DEVELOPMENT.md](./DEVELOPMENT.md) | **開発者ガイド** | 環境構築、ビルド・実行コマンド、ハイブリッド最適化プロファイル、クレート境界・コーディング規約 |
| [TESTING.md](./TESTING.md) | **テスト方針・計画** | クレート別単体・結合テスト、Oracle 実機統合テスト、起動時間・メモリ・10 万行スクロール検証基準 |
| [SECURITY.md](./SECURITY.md) | **セキュリティ＆誤操作防止ポリシー** | メモリ安全性、パスワード非保存方針、SQL インジェクション対策、本番環境ガード・手動コミット制御 |
| [TODO.md](./TODO.md) | **タスク管理・完了アーカイブ** | `v0.1.1-beta` 到達点、ブラッシュアップ候補、将来バックログ、Phase 1〜4 & Phase 5-0 完了アーカイブ |
| [CHANGELOG.md](./CHANGELOG.md) | **変更履歴** | Keep a Changelog / SemVer 準拠のバージョン・変更履歴 |

> [!NOTE]
> 現在 **`v0.1.1-beta`** として **Phase 1〜4 および Phase 5-0（マルチ DBMS 共通基盤整備）が完了済み**です。次期展開（PostgreSQL / MySQL / SQL Server 各ドライバ実装）の詳細は [MULTI_DBMS_ROADMAP.md](./MULTI_DBMS_ROADMAP.md) を参照してください。なお、`USER_GUIDE.md`・`MANUAL_TEST_GUIDE.md`・`RELEASE.md` 等の利用・リリース向けドキュメントは正式版に向けて順次整備予定です。

---

## 設計の基本方針（4つの柱）

1. **圧倒的な起動速度と省メモリ**
   - ネイティブバイナリ（Rust）＋イベント駆動描画（`egui`）により、アイドル時 CPU 0%・メモリ 30〜50 MB 級、コールドスタート 500 ms 以内を目指す。
2. **OSqlEdit × OSqlGrid の完全統合**
   - 従来の別アプリ連携によるログイン再入力やウィンドウ切替の手間を排除し、1 つのセッション・1 つのトランザクション上で SQL 実行からグリッド直接編集までをシームレスに完結させる。
3. **高情報密度・クラシック業務 UI**
   - 余白だらけのモダン Web 風 UI ではなく、OSqlEdit のような「一画面で SQL・結果・テーブル一覧・カラム定義をすべて見渡せる」実務特化レイアウトを採用する。
4. **疎結合なマルチクレート構成**
   - UI・SQL 解析・DB ドライバ・コアデータ構造を Cargo Workspace で分離し、ビルド高速化・テスト容易性・拡張性を確保する。
