//! オブジェクトブラウザ用の DB メタデータ定義モジュール。

use serde::{Deserialize, Serialize};

/// データベースオブジェクトの種別。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ObjectType {
    /// テーブル
    Table,
    /// ビュー
    View,
    /// シノニム
    Synonym,
    /// インデックス
    Index,
    /// シーケンス
    Sequence,
    /// トリガ
    Trigger,
    /// その他のオブジェクト種別
    Other(String),
}

impl ObjectType {
    /// DB 問い合わせおよび UI 表示向けの種別文字列を返す。
    pub fn as_str(&self) -> &str {
        match self {
            Self::Table => "TABLE",
            Self::View => "VIEW",
            Self::Synonym => "SYNONYM",
            Self::Index => "INDEX",
            Self::Sequence => "SEQUENCE",
            Self::Trigger => "TRIGGER",
            Self::Other(s) => s.as_str(),
        }
    }

    /// データベースから取得した文字列を `ObjectType` へ変換する（大文字小文字不問・前後空白トリム）。
    ///
    /// # 使用例
    ///
    /// ```
    /// use ququ_core::ObjectType;
    ///
    /// assert_eq!(ObjectType::from_db_str("table"), ObjectType::Table);
    /// assert_eq!(ObjectType::from_db_str("PACKAGE"), ObjectType::Other("PACKAGE".into()));
    /// ```
    pub fn from_db_str(s: &str) -> Self {
        match s.trim().to_ascii_uppercase().as_str() {
            "TABLE" => Self::Table,
            "VIEW" => Self::View,
            "SYNONYM" => Self::Synonym,
            "INDEX" => Self::Index,
            "SEQUENCE" => Self::Sequence,
            "TRIGGER" => Self::Trigger,
            other => Self::Other(other.to_string()),
        }
    }

    /// コンボボックス選択肢として表示する標準オブジェクト種別一覧を返す。
    pub fn standard_types() -> &'static [ObjectType] {
        &[
            ObjectType::Table,
            ObjectType::View,
            ObjectType::Synonym,
            ObjectType::Index,
            ObjectType::Sequence,
            ObjectType::Trigger,
        ]
    }
}

/// オブジェクト一覧ペインに表示する 1 エントリ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaObject {
    /// 所有スキーマ名
    pub owner: String,
    /// オブジェクト物理名
    pub name: String,
    /// オブジェクト種別
    pub object_type: ObjectType,
    /// 論理名・コメント
    pub comments: String,
}

/// カラム詳細ペインに表示する 1 列分の定義情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDetail {
    /// カラム物理名
    pub name: String,
    /// データ型
    pub data_type: String,
    /// 桁数・精度表記
    pub length: String,
    /// NULL 許可（`true` なら Y）
    pub nullable: bool,
    /// 主キー列かどうか
    pub is_pk: bool,
    /// カラムコメント（論理名等）
    pub comments: String,
}

/// オブジェクト詳細ペインに表示するインデックス定義情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexDetail {
    /// インデックス名
    pub name: String,
    /// 一意性（`UNIQUE` / `NONUNIQUE`）
    pub uniqueness: String,
    /// インデックス種別（`NORMAL` / `BITMAP` / `UNIQUE` 等）
    pub index_type: String,
    /// 対象カラム一覧（カンマ区切り）
    pub columns: String,
    /// ステータス（`VALID` / `UNUSABLE` 等）
    pub status: String,
}

/// オブジェクト詳細ペインに表示する制約定義情報（`Constraint` / `R_Constraint` 共通）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintDetail {
    /// 制約名
    pub name: String,
    /// 制約種別（`PRIMARY KEY` / `UNIQUE` / `FOREIGN KEY` / `CHECK` 等）
    pub constraint_type: String,
    /// 対象カラム一覧（カンマ区切り）
    pub columns: String,
    /// CHECK 条件式や参照先情報（`OWNER.TABLE (CONSTRAINT)` 等）
    pub detail: String,
    /// ステータス（`ENABLED` / `DISABLED` 等）
    pub status: String,
}

/// オブジェクト詳細ペインに表示するトリガ定義情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerDetail {
    /// トリガ名
    pub name: String,
    /// トリガ種別（`BEFORE EACH ROW` / `AFTER STATEMENT` 等）
    pub trigger_type: String,
    /// 発火イベント（`INSERT OR UPDATE` 等）
    pub triggering_event: String,
    /// ステータス（`ENABLED` / `DISABLED`）
    pub status: String,
}

/// オブジェクト詳細ペインに表示する権限情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivilegeDetail {
    /// 権限付与先ユーザー・ロール
    pub grantee: String,
    /// 権限付与元ユーザー
    pub grantor: String,
    /// 権限種別（`SELECT` / `INSERT` / `UPDATE` / `DELETE` 等）
    pub privilege: String,
    /// GRANT OPTION の有無（`YES` / `NO`）
    pub grantable: String,
}

/// オブジェクト詳細ペインの選択中タブ種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ObjectDetailTab {
    /// カラム一覧
    #[default]
    Column,
    /// インデックス一覧
    Index,
    /// 制約一覧（PK / UK / FK / CHECK）
    Constraint,
    /// 被参照制約一覧（このテーブルを参照している外部キー）
    RConstraint,
    /// トリガ一覧
    Trigger,
    /// 権限一覧
    Privilege,
    /// DDL（ソース定義）
    Ddl,
}

impl ObjectDetailTab {
    /// 全タブの定義順配列を返す。
    pub fn all() -> &'static [Self] {
        &[
            Self::Column,
            Self::Index,
            Self::Constraint,
            Self::RConstraint,
            Self::Trigger,
            Self::Privilege,
            Self::Ddl,
        ]
    }

    /// UI タブ見出しラベルを返す。
    pub fn label(self) -> &'static str {
        match self {
            Self::Column => "Column",
            Self::Index => "Index",
            Self::Constraint => "Constraint",
            Self::RConstraint => "R_Constraint",
            Self::Trigger => "Trigger",
            Self::Privilege => "Privilege",
            Self::Ddl => "DDL",
        }
    }
}

/// DB 内 Grep（ソース・テーブル/カラム名・コメント横断検索）の 1 件分のヒット結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbGrepHit {
    /// 所有スキーマ名
    pub owner: String,
    /// 対象オブジェクト名（テーブル・ビュー・プロシージャ等）
    pub object_name: String,
    /// オブジェクト種別（`TABLE` / `VIEW` / `TRIGGER` / `PACKAGE BODY` 等）
    pub object_type: String,
    /// ヒット分類（`OBJECT` / `COLUMN` / `COMMENT` / `SOURCE` 等）
    pub category: String,
    /// ソース内ヒット時の行番号（該当なしは `None`）
    pub line_no: Option<usize>,
    /// マッチしたテキスト抜粋
    pub matched_text: String,
}

/// データベース情報画面の 1 セクション（クエリ実行結果 1 表分）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbInfoSection {
    /// 所属カテゴリ番号（0: 概要, 1: 文字コード, 2: メモリ, 3: 表領域, 4: セッション・パラメータ）。
    pub category_idx: usize,
    /// セクション見出し。
    pub title: String,
    /// カラム名一覧。
    pub columns: Vec<String>,
    /// 行データ（文字列化済みセル）。
    pub rows: Vec<Vec<String>>,
    /// 権限不足などで取得できなかった場合のエラーメッセージ。
    pub error: Option<String>,
}

/// 接続中データベースから収集した詳細情報スナップショット。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DbInfoSnapshot {
    /// 収集済みセクション一覧。
    pub sections: Vec<DbInfoSection>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_object_types_case_insensitively() {
        assert_eq!(ObjectType::from_db_str("table"), ObjectType::Table);
        assert_eq!(ObjectType::from_db_str(" VIEW "), ObjectType::View);
        assert_eq!(ObjectType::from_db_str("synonym"), ObjectType::Synonym);
        assert_eq!(
            ObjectType::from_db_str("MATERIALIZED VIEW"),
            ObjectType::Other("MATERIALIZED VIEW".to_string())
        );
        assert_eq!(ObjectType::Table.as_str(), "TABLE");
    }

    #[test]
    fn covers_all_standard_object_types_and_detail_tabs() {
        assert_eq!(ObjectType::from_db_str("index"), ObjectType::Index);
        assert_eq!(ObjectType::from_db_str("SEQUENCE"), ObjectType::Sequence);
        assert_eq!(ObjectType::from_db_str("Trigger"), ObjectType::Trigger);
        assert_eq!(
            ObjectType::from_db_str(""),
            ObjectType::Other(String::new())
        );
        assert_eq!(ObjectType::standard_types().len(), 6);
        for ty in ObjectType::standard_types() {
            assert_eq!(&ObjectType::from_db_str(ty.as_str()), ty);
        }

        let tabs = ObjectDetailTab::all();
        assert_eq!(tabs.len(), 7);
        assert_eq!(ObjectDetailTab::default(), ObjectDetailTab::Column);
        assert_eq!(ObjectDetailTab::RConstraint.label(), "R_Constraint");
        assert_eq!(ObjectDetailTab::Ddl.label(), "DDL");
    }
}
