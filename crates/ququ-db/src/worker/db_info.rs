//! 接続先データベースの診断情報（バージョン・メモリ・表領域・セッション等）収集ヘルパ。

use crate::session::DbSession;
use ququ_core::{DbInfoSection, DbInfoSnapshot, DbType};

/// 1 件の読み取り専用クエリを実行し、[`DbInfoSection`] へ変換する。
fn query_info_section(
    sess: &mut dyn DbSession,
    category_idx: usize,
    title: &str,
    sql: &str,
) -> DbInfoSection {
    match sess.execute_query(sql, 200) {
        Ok(rs) => {
            let columns: Vec<String> = rs.columns.iter().map(|c| c.name.to_string()).collect();
            let col_count = columns.len();
            let rows: Vec<Vec<String>> = if col_count > 0 {
                rs.cells
                    .chunks(col_count)
                    .take(rs.row_count)
                    .map(|chunk| chunk.iter().map(|v| v.display_str().into_owned()).collect())
                    .collect()
            } else {
                Vec::new()
            };
            DbInfoSection {
                category_idx,
                title: title.to_string(),
                columns,
                rows,
                error: None,
            }
        }
        Err(e) => DbInfoSection {
            category_idx,
            title: title.to_string(),
            columns: Vec::new(),
            rows: Vec::new(),
            error: Some(format!("{e:#}")),
        },
    }
}

/// 接続中セッションからデータベース詳細情報（バージョン・文字コード・メモリ・表領域・セッション等）を収集する。
pub(super) fn collect_db_info(sess: &mut dyn DbSession, db_type: DbType) -> DbInfoSnapshot {
    let mut sections = Vec::new();
    match db_type {
        DbType::Oracle => {
            // 0. 概要・バージョン
            sections.push(query_info_section(
                sess,
                0,
                "バージョン (V$VERSION)",
                "SELECT BANNER FROM V$VERSION",
            ));
            let db_sec = query_info_section(
                sess,
                0,
                "データベース (V$DATABASE)",
                "SELECT NAME, OPEN_MODE, LOG_MODE, CREATED FROM V$DATABASE",
            );
            if db_sec.error.is_none() {
                sections.push(db_sec);
            } else {
                sections.push(query_info_section(
                    sess,
                    0,
                    "セッション環境 (USERENV)",
                    "SELECT SYS_CONTEXT('USERENV','DB_NAME') AS DB_NAME, SYS_CONTEXT('USERENV','INSTANCE_NAME') AS INSTANCE_NAME, SYS_CONTEXT('USERENV','SERVER_HOST') AS SERVER_HOST, SYS_CONTEXT('USERENV','CURRENT_SCHEMA') AS CURRENT_SCHEMA FROM DUAL",
                ));
            }

            // 1. 文字コード・ロケール
            sections.push(query_info_section(
                sess,
                1,
                "文字コード・ロケール (NLS_DATABASE_PARAMETERS)",
                "SELECT PARAMETER, VALUE FROM NLS_DATABASE_PARAMETERS WHERE PARAMETER IN ('NLS_CHARACTERSET','NLS_NCHAR_CHARACTERSET','NLS_LANGUAGE','NLS_TERRITORY','NLS_DATE_FORMAT','NLS_SORT') ORDER BY PARAMETER",
            ));

            // 2. メモリ情報
            sections.push(query_info_section(
                sess,
                2,
                "SGA (V$SGA)",
                "SELECT NAME, ROUND(VALUE / 1024 / 1024, 2) AS MB FROM V$SGA",
            ));
            sections.push(query_info_section(
                sess,
                2,
                "PGA (V$PGASTAT)",
                "SELECT NAME, ROUND(VALUE / 1024 / 1024, 2) AS MB FROM V$PGASTAT WHERE UNIT = 'bytes'",
            ));

            // 3. 表領域（DBA 権限があれば使用率込み、なければ USER_TABLESPACES へフォールバック）
            let dba_ts = query_info_section(
                sess,
                3,
                "表領域使用状況 (DBA_TABLESPACES)",
                "SELECT t.TABLESPACE_NAME, t.STATUS, t.CONTENTS, ROUND(NVL(d.TOTAL_MB,0), 1) AS TOTAL_MB, ROUND(NVL(d.TOTAL_MB,0) - NVL(f.FREE_MB,0), 1) AS USED_MB, ROUND(NVL(f.FREE_MB,0), 1) AS FREE_MB, CASE WHEN NVL(d.TOTAL_MB,0) > 0 THEN ROUND((NVL(d.TOTAL_MB,0) - NVL(f.FREE_MB,0)) / d.TOTAL_MB * 100, 1) ELSE 0 END AS USED_PCT FROM DBA_TABLESPACES t LEFT JOIN (SELECT TABLESPACE_NAME, SUM(BYTES)/1024/1024 AS TOTAL_MB FROM DBA_DATA_FILES GROUP BY TABLESPACE_NAME) d ON t.TABLESPACE_NAME = d.TABLESPACE_NAME LEFT JOIN (SELECT TABLESPACE_NAME, SUM(BYTES)/1024/1024 AS FREE_MB FROM DBA_FREE_SPACE GROUP BY TABLESPACE_NAME) f ON t.TABLESPACE_NAME = f.TABLESPACE_NAME ORDER BY t.TABLESPACE_NAME",
            );
            if dba_ts.error.is_none() {
                sections.push(dba_ts);
            } else {
                sections.push(query_info_section(
                    sess,
                    3,
                    "表領域一覧 (USER_TABLESPACES)",
                    "SELECT TABLESPACE_NAME, STATUS, CONTENTS, EXTENT_MANAGEMENT FROM USER_TABLESPACES ORDER BY TABLESPACE_NAME",
                ));
            }

            // 4. セッション・主要パラメータ
            sections.push(query_info_section(
                sess,
                4,
                "セッション集計 (V$SESSION)",
                "SELECT STATUS, COUNT(*) AS CNT FROM V$SESSION GROUP BY STATUS ORDER BY STATUS",
            ));
            sections.push(query_info_section(
                sess,
                4,
                "主要パラメータ (V$PARAMETER)",
                "SELECT NAME, VALUE FROM V$PARAMETER WHERE NAME IN ('processes','sessions','sga_target','pga_aggregate_target','open_cursors','db_block_size') ORDER BY NAME",
            ));
        }
        DbType::Sqlite => {
            // SQLite 向け
            sections.push(query_info_section(
                sess,
                0,
                "SQLite バージョン",
                "SELECT sqlite_version() AS VERSION",
            ));
            sections.push(query_info_section(
                sess,
                0,
                "ページ・ジャーナル設定",
                "SELECT (SELECT page_size FROM pragma_page_size) AS PAGE_SIZE, (SELECT page_count FROM pragma_page_count) AS PAGE_COUNT, (SELECT journal_mode FROM pragma_journal_mode) AS JOURNAL_MODE",
            ));
            sections.push(query_info_section(
                sess,
                1,
                "文字コード (PRAGMA encoding)",
                "PRAGMA encoding",
            ));
            sections.push(query_info_section(
                sess,
                2,
                "キャッシュ・メモリ設定",
                "SELECT (SELECT cache_size FROM pragma_cache_size) AS CACHE_SIZE, (SELECT mmap_size FROM pragma_mmap_size) AS MMAP_SIZE",
            ));
            sections.push(query_info_section(
                sess,
                3,
                "アタッチ済みデータベース (PRAGMA database_list)",
                "PRAGMA database_list",
            ));
            sections.push(query_info_section(
                sess,
                4,
                "コンパイルオプション (PRAGMA compile_options)",
                "PRAGMA compile_options",
            ));
        }
        other => {
            sections.push(DbInfoSection {
                category_idx: 0,
                title: format!("{} 詳細情報", other.label()),
                columns: Vec::new(),
                rows: Vec::new(),
                error: Some(format!(
                    "{} の詳細情報自動収集は今後のフェーズで対応予定です。",
                    other.label()
                )),
            });
        }
    }
    DbInfoSnapshot { sections }
}
