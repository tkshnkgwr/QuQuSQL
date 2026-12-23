//! QuQuSQL のコアデータ構造・設定管理・TNS パーサを提供するクレート。
//!
//! UI や DB ドライバから独立した純粋なドメインモデルを定義し、
//! 省メモリなセル表現および接続プロファイルの安全管理を担います。
//!
//! # 使用例
//!
//! ```
//! use compact_str::CompactString;
//! use ququ_core::{CellValue, ColumnMeta, ResultSet};
//!
//! let mut rs = ResultSet::with_columns(vec![
//!     ColumnMeta {
//!         name: CompactString::from("USER_ID"),
//!         data_type: CompactString::from("NUMBER"),
//!         nullable: false,
//!     },
//! ]);
//! rs.push_row(vec![CellValue::Decimal(CompactString::from("9007199254740993"))]);
//!
//! assert_eq!(rs.row_count, 1);
//! assert_eq!(
//!     rs.get(0, 0).unwrap().display_str().as_ref(),
//!     "9007199254740993"
//! );
//! ```

#![warn(missing_docs)]

pub mod encoding;
pub mod export;
pub mod grid_edit;
pub mod metadata;
pub mod profile;
pub mod result_set;
pub mod spec_export;
pub mod tns;
pub mod value;

pub use encoding::{LineEnding, TextEncoding, detect_and_decode_text, encode_text};
pub use export::{
    ExportEncoding, ExportOptions, encode_export_bytes, export_csv, export_csv_with_header,
    export_delimited_with_options, export_in_clause, export_insert_sql, export_json,
    export_markdown, export_tsv, format_sql_literal, parse_tsv, quote_identifier,
};
pub use grid_edit::{
    DisplayRowKind, EditableTableData, GridEditOp, GridPatch, InsertedRowSlot, ParameterizedDml,
    RowKey, SelectionStats, SqlDialect, compute_selection_stats, parse_cell_input,
};
pub use metadata::{
    ColumnDetail, ConstraintDetail, DbGrepHit, DbInfoSection, DbInfoSnapshot, IndexDetail,
    ObjectDetailTab, ObjectType, PrivilegeDetail, SchemaObject, TriggerDetail,
};
pub use profile::{
    AppConfig, ConnectCredentials, ConnectionProfile, CustomThemeFile, DbType, EnvironmentTier,
    FilterHistory, KeymapConfig, OracleConnectMode, QueryHistoryEntry, SqlLibNode, SslMode,
    StoragePaths, WindowState, scan_sql_lib_dir,
};
pub use result_set::{ColumnMeta, QueryLogEntry, QueryOutcome, ResultSet};
pub use spec_export::{
    SpecExportFormat, TableSpec, export_table_specs_csv, export_table_specs_html,
    export_table_specs_markdown, export_table_specs_xlsx,
};
pub use tns::{TnsEntry, find_tnsnames_path, parse_tnsnames, read_tnsnames_file};
pub use value::CellValue;
