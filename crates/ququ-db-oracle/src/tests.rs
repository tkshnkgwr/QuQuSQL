//! `ququ-db-oracle` の単体テストおよび実機スモークテスト。

use super::*;
use ququ_core::{CellValue, EnvironmentTier, OracleConnectMode};

#[test]
fn builds_direct_oracle_config() {
    let mut profile =
        ConnectionProfile::new_template(EnvironmentTier::Development, ququ_core::DbType::Oracle);
    profile.host = "db.internal".to_string();
    profile.port = 1521;
    profile.service_name = "FREEPDB1".to_string();
    profile.username = "SCOTT".to_string();

    let creds = ConnectCredentials {
        password: Some("tiger".to_string()),
    };

    let cfg = build_oracle_config(&profile, &creds, None).unwrap();
    assert_eq!(cfg.host, "db.internal");
    assert_eq!(cfg.port, 1521);
    assert_eq!(cfg.service.service_name(), Some("FREEPDB1"));
    assert_eq!(cfg.username, "SCOTT");
}

#[test]
fn validates_missing_direct_fields_and_resolves_tns_file() {
    let mut prof =
        ConnectionProfile::new_template(EnvironmentTier::Development, ququ_core::DbType::Oracle);
    let creds = ConnectCredentials {
        password: Some("pw".to_string()),
    };

    // ユーザー名未入力はエラー
    assert!(build_oracle_config(&prof, &creds, None).is_err());

    // ホスト未入力はエラー
    prof.username = "SCOTT".to_string();
    prof.host = "   ".to_string();
    assert!(build_oracle_config(&prof, &creds, None).is_err());

    // TNS ファイルからの SERVICE_NAME / SID 解決
    let temp_dir = std::env::temp_dir().join("ququ_tns_test");
    let _ = std::fs::create_dir_all(&temp_dir);
    let tns_file = temp_dir.join("tnsnames.ora");
    std::fs::write(
            &tns_file,
            r#"
SVC_ALIAS = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=10.0.0.1)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=MYSVC)))
SID_ALIAS = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=10.0.0.2)(PORT=1522))(CONNECT_DATA=(SID=MYSID)))
"#,
        )
        .unwrap();

    prof.connect_mode = OracleConnectMode::Tns;
    prof.tns_name = "SVC_ALIAS".to_string();
    let cfg1 = build_oracle_config(&prof, &creds, Some(tns_file.to_str().unwrap())).unwrap();
    assert_eq!(cfg1.host, "10.0.0.1");
    assert_eq!(cfg1.service.service_name(), Some("MYSVC"));

    prof.tns_name = "SID_ALIAS".to_string();
    let cfg2 = build_oracle_config(&prof, &creds, Some(tns_file.to_str().unwrap())).unwrap();
    assert_eq!(cfg2.port, 1522);
    assert_eq!(cfg2.service.sid(), Some("MYSID"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn converts_oracle_values_preserving_number_precision_and_iso_dates() {
    use oracle_rs::types::{OracleDate, OracleNumber, OracleTimestamp};

    let big_num = Value::Number(OracleNumber::new("9999999999999999999912345"));
    assert_eq!(
        convert_value(big_num),
        CellValue::Decimal(CompactString::from("9999999999999999999912345"))
    );

    let dt = Value::Date(OracleDate::new(2026, 11, 27, 9, 5, 3));
    assert_eq!(
        convert_value(dt),
        CellValue::DateTime(CompactString::from("2026-11-27 09:05:03"))
    );

    let ts = Value::Timestamp(OracleTimestamp::with_timezone(
        2026, 11, 27, 14, 30, 0, 123000, 9, 0,
    ));
    assert_eq!(
        convert_value(ts),
        CellValue::DateTime(CompactString::from("2026-11-27 14:30:00.123000 +09:00"))
    );

    assert_eq!(convert_value(Value::Null), CellValue::Null);
    assert_eq!(convert_value(Value::Boolean(false)), CellValue::Bool(false));
}

#[test]
fn converts_cell_value_to_oracle_bind_value() {
    use oracle_rs::types::OracleDate;
    assert!(matches!(
        cell_to_oracle_value(&CellValue::Null),
        Value::Null
    ));
    assert!(matches!(
        cell_to_oracle_value(&CellValue::Int(42)),
        Value::Integer(42)
    ));
    assert!(matches!(
        cell_to_oracle_value(&CellValue::Decimal("123.45".into())),
        Value::Number(ref n) if n.as_str() == "123.45"
    ));
    assert!(matches!(
        cell_to_oracle_value(&CellValue::DateTime("2026-11-27 10:20:30".into())),
        Value::Date(d) if d == OracleDate::new(2026, 11, 27, 10, 20, 30)
    ));
}

#[test]
fn builds_fallback_table_ddl_from_dictionary_metadata() {
    let cols = vec![
        ColumnDetail {
            name: "EMPNO".into(),
            data_type: "NUMBER".into(),
            length: "4".into(),
            nullable: false,
            is_pk: true,
            comments: String::new(),
        },
        ColumnDetail {
            name: "ENAME".into(),
            data_type: "VARCHAR2".into(),
            length: "50".into(),
            nullable: true,
            is_pk: false,
            comments: String::new(),
        },
        ColumnDetail {
            name: "HIREDATE".into(),
            data_type: "DATE".into(),
            length: "7".into(),
            nullable: true,
            is_pk: false,
            comments: String::new(),
        },
    ];
    let cons = vec![ConstraintDetail {
        name: "PK_EMP".into(),
        constraint_type: "PRIMARY KEY".into(),
        columns: "EMPNO".into(),
        detail: String::new(),
        status: "ENABLED".into(),
    }];
    let idxs = vec![
        IndexDetail {
            name: "PK_EMP".into(),
            uniqueness: "UNIQUE".into(),
            index_type: "NORMAL".into(),
            columns: "EMPNO".into(),
            status: "VALID".into(),
        },
        IndexDetail {
            name: "IDX_EMP_NAME".into(),
            uniqueness: "NONUNIQUE".into(),
            index_type: "NORMAL".into(),
            columns: "ENAME".into(),
            status: "VALID".into(),
        },
    ];

    let ddl = build_table_ddl_from_metadata("SCOTT", "EMP", &cols, &cons, &idxs);
    assert!(ddl.contains("CREATE TABLE SCOTT.EMP ("));
    assert!(ddl.contains("EMPNO NUMBER(4) NOT NULL"));
    assert!(ddl.contains("ENAME VARCHAR2(50)"));
    assert!(ddl.contains("HIREDATE DATE"));
    assert!(ddl.contains("CONSTRAINT PK_EMP PRIMARY KEY (EMPNO)"));
    assert!(ddl.contains("CREATE INDEX IDX_EMP_NAME ON SCOTT.EMP (ENAME);"));
}

#[test]
fn escapes_oracle_like_wildcards_for_grep() {
    assert_eq!(escape_oracle_like_pattern("emp"), "%EMP%");
    assert_eq!(escape_oracle_like_pattern("emp_id"), "%EMP\\_ID%");
    assert_eq!(escape_oracle_like_pattern("100%off"), "%100\\%OFF%");
    assert_eq!(escape_oracle_like_pattern(r"a\b_c%d"), r"%A\\B\_C\%D%");
}

#[test]
#[ignore = "Oracle 実機接続環境が必要な統合テスト"]
fn live_oracle_smoke_test() {
    let host = std::env::var("QUQU_ORACLE_HOST").unwrap();
    let service = std::env::var("QUQU_ORACLE_SERVICE").unwrap();
    let user = std::env::var("QUQU_ORACLE_USER").unwrap();
    let password = std::env::var("QUQU_ORACLE_PASS").unwrap();

    let mut profile =
        ConnectionProfile::new_template(EnvironmentTier::Development, ququ_core::DbType::Oracle);
    profile.host = host;
    profile.service_name = service;
    profile.username = user;

    let creds = ConnectCredentials {
        password: Some(password),
    };
    let mut sess = OracleSession::connect(&profile, &creds, None).unwrap();
    let rs = sess.execute_query("SELECT 1 FROM DUAL", 10).unwrap();
    assert_eq!(rs.row_count, 1);
}
