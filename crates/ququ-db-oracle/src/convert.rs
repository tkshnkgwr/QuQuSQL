//! ququ_core::CellValue と oracle_rs::Value 間の型変換ヘルパ。

use compact_str::CompactString;
use oracle_rs::Value;
use ququ_core::CellValue;
use std::fmt::Write as _;

/// QuQuSQL の [`CellValue`] を `oracle-rs` のバインド用 [`Value`] へ変換する。
pub(crate) fn cell_to_oracle_value(cell: &CellValue) -> Value {
    use oracle_rs::types::{OracleDate, OracleNumber};
    match cell {
        CellValue::Null => Value::Null,
        CellValue::Bool(b) => Value::Boolean(*b),
        CellValue::Int(i) => Value::Integer(*i),
        CellValue::Float(f) => Value::Float(*f),
        CellValue::Decimal(s) => Value::Number(OracleNumber::new(s.trim())),
        CellValue::Text(s) => Value::String(s.to_string()),
        CellValue::DateTime(s) => {
            if let Some((date_part, time_part)) = s.trim().split_once(' ')
                && let Some((y_s, m_s, d_s)) = split3(date_part, '-')
                && let Some((hh_s, mm_s, ss_s)) = split3(time_part, ':')
                && let (Ok(y), Ok(m), Ok(d), Ok(hh), Ok(mm), Ok(ss)) = (
                    y_s.parse::<i32>(),
                    m_s.parse::<u8>(),
                    d_s.parse::<u8>(),
                    hh_s.parse::<u8>(),
                    mm_s.parse::<u8>(),
                    ss_s.parse::<u8>(),
                )
            {
                Value::Date(OracleDate::new(y, m, d, hh, mm, ss))
            } else {
                Value::String(s.to_string())
            }
        }
        CellValue::Bytes(b) => Value::Bytes(b.to_vec()),
    }
}

/// 区切り文字で厳密に 3 分割する補助関数。
pub(crate) fn split3(s: &str, delim: char) -> Option<(&str, &str, &str)> {
    let mut parts = s.split(delim);
    let a = parts.next()?;
    let b = parts.next()?;
    let c = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

/// `oracle-rs` の `Value` を QuQuSQL の省メモリ `CellValue`（ISO 日時・厳密 NUMBER 保持）へ変換する。
pub(crate) fn convert_value(val: Value) -> CellValue {
    match val {
        Value::Null => CellValue::Null,
        Value::String(s) => CellValue::Text(CompactString::from(s)),
        Value::Bytes(b) => CellValue::Bytes(b.into()),
        Value::Integer(i) => CellValue::Int(i),
        Value::Float(f) => CellValue::Float(f),
        // NUMBER は 16 桁以上の桁落ちを防ぐため文字列のまま保持する
        Value::Number(n) => CellValue::Decimal(CompactString::from(n.as_str())),
        Value::Date(d) => {
            let mut s = CompactString::default();
            let _ = write!(
                s,
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                d.year, d.month, d.day, d.hour, d.minute, d.second
            );
            CellValue::DateTime(s)
        }
        Value::Timestamp(ts) => {
            let mut s = CompactString::default();
            let _ = write!(
                s,
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                ts.year, ts.month, ts.day, ts.hour, ts.minute, ts.second
            );
            if ts.microsecond > 0 {
                let _ = write!(s, ".{:06}", ts.microsecond);
            }
            if ts.has_timezone() {
                let _ = write!(s, " {:+03}:{:02}", ts.tz_hour_offset, ts.tz_minute_offset);
            }
            CellValue::DateTime(s)
        }
        Value::Boolean(b) => CellValue::Bool(b),
        Value::RowId(r) => match r.to_string() {
            Some(s) => CellValue::Text(CompactString::from(s)),
            None => CellValue::Null,
        },
        other => CellValue::Text(CompactString::from(other.to_string())),
    }
}
