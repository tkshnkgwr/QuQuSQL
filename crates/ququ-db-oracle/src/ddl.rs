//! Oracle ディクショナリメタデータからのフォールバック DDL 再構築ヘルパ。

use ququ_core::{ColumnDetail, ConstraintDetail, IndexDetail, SqlDialect, quote_identifier};
use std::fmt::Write as _;

/// データディクショナリから取得したカラム・制約・インデックス情報より `CREATE TABLE` DDL を再構築する。
pub fn build_table_ddl_from_metadata(
    owner: &str,
    table_name: &str,
    columns: &[ColumnDetail],
    constraints: &[ConstraintDetail],
    indexes: &[IndexDetail],
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "-- Reconstructed from ALL_TAB_COLUMNS / ALL_CONSTRAINTS / ALL_INDEXES (DBMS_METADATA fallback)"
    );
    let tbl = if owner.trim().is_empty() {
        quote_identifier(table_name, SqlDialect::Oracle)
    } else {
        format!(
            "{}.{}",
            quote_identifier(owner, SqlDialect::Oracle),
            quote_identifier(table_name, SqlDialect::Oracle)
        )
    };
    let _ = writeln!(out, "CREATE TABLE {tbl} (");

    let mut items: Vec<String> = Vec::new();
    for col in columns {
        let type_spec = if col.length.is_empty()
            || matches!(
                col.data_type.to_ascii_uppercase().as_str(),
                "DATE" | "CLOB" | "BLOB" | "NCLOB" | "LONG" | "ROWID"
            )
            || col.data_type.to_ascii_uppercase().starts_with("TIMESTAMP")
        {
            col.data_type.clone()
        } else {
            format!("{}({})", col.data_type, col.length)
        };
        let nn = if col.nullable { "" } else { " NOT NULL" };
        items.push(format!(
            "    {} {type_spec}{nn}",
            quote_identifier(&col.name, SqlDialect::Oracle)
        ));
    }

    for con in constraints {
        if con.columns.is_empty() {
            continue;
        }
        match con.constraint_type.as_str() {
            "PRIMARY KEY" => {
                items.push(format!(
                    "    CONSTRAINT {} PRIMARY KEY ({})",
                    quote_identifier(&con.name, SqlDialect::Oracle),
                    con.columns
                ));
            }
            "UNIQUE" => {
                items.push(format!(
                    "    CONSTRAINT {} UNIQUE ({})",
                    quote_identifier(&con.name, SqlDialect::Oracle),
                    con.columns
                ));
            }
            "FOREIGN KEY" if !con.detail.is_empty() => {
                items.push(format!(
                    "    CONSTRAINT {} FOREIGN KEY ({}) {}",
                    quote_identifier(&con.name, SqlDialect::Oracle),
                    con.columns,
                    con.detail
                ));
            }
            _ => {}
        }
    }

    let _ = writeln!(out, "{}", items.join(",\n"));
    let _ = writeln!(out, ");");

    // 制約由来以外のインデックスを追加出力
    let cons_names: std::collections::HashSet<String> = constraints
        .iter()
        .map(|c| c.name.to_ascii_uppercase())
        .collect();
    for idx in indexes {
        if idx.columns.is_empty() || cons_names.contains(&idx.name.to_ascii_uppercase()) {
            continue;
        }
        let unique_kw = if idx.uniqueness.eq_ignore_ascii_case("UNIQUE") {
            "UNIQUE "
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "\nCREATE {unique_kw}INDEX {} ON {tbl} ({});",
            quote_identifier(&idx.name, SqlDialect::Oracle),
            idx.columns
        );
    }

    out
}
