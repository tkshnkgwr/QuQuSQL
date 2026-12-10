//! DB 接続抽象化トレイトおよびバックグラウンド DB ワーカーを提供するクレート。
//!
//! 各 RDBMS ドライバは [`DbSession`] と [`DbSessionFactory`] を実装し、
//! UI スレッドからは [`DbWorker`] 経由で非同期コマンドを送信することで、
//! 長時間クエリ実行中も UI 描画をブロックしない構成をとります。

#![warn(missing_docs)]

pub mod session;
pub mod worker;

pub use session::{DbSession, DbSessionFactory};
pub use worker::{DbCommand, DbEvent, DbWorker};
