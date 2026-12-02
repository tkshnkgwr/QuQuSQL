//! SQL の字句解析（シンタックスハイライト用）、文分割、および安全性解析を行うクレート。
//!
//! # 使用例
//!
//! ```
//! use ququ_sql::{StatementKind, analyze_statement, is_dml_without_where, split_statements};
//!
//! let script = "SELECT 'a;b' FROM DUAL; DELETE FROM USERS;";
//! let stmts = split_statements(script);
//! assert_eq!(stmts.len(), 2);
//! assert_eq!(analyze_statement(stmts[0].sql), StatementKind::Query);
//! assert!(is_dml_without_where(stmts[1].sql));
//! ```

#![warn(missing_docs)]

pub mod analyzer;
pub mod bind;
pub mod completion;
pub mod dml_gen;
pub mod formatter;
pub mod lexer;
pub mod splitter;

pub use analyzer::{
    SingleTableQuery, StatementKind, analyze_statement, extract_single_table_select,
    is_dml_without_where,
};
pub use bind::{
    BindValue, BindValueType, apply_bind_variables, extract_bind_directives_from_script,
    extract_bind_variables, parse_bind_directive,
};
pub use completion::{
    CompletionContext, FunctionHint, analyze_completion_context, extract_table_aliases,
    parameter_hint_at_cursor, sql_builtin_functions, sql_keywords,
};
pub use dml_gen::{format_dml_preview_script, generate_grid_dml};
pub use formatter::format_sql;
pub use lexer::{Token, TokenKind, tokenize};
pub use splitter::{SqlStatement, split_statements, statement_at_offset};
