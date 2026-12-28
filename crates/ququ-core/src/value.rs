//! クエリ結果の 1 セル分の値を省メモリに表現するモジュール。

use compact_str::CompactString;
use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::Arc;

/// 省メモリセル表現。
///
/// Oracle `NUMBER` は 16 桁以上の数値 ID や金額で浮動小数点丸め誤差が発生するため、
/// `Decimal(CompactString)` で厳密保持する。
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    /// SQL の NULL 値
    Null,
    /// 真偽値
    Bool(bool),
    /// 64 bit 符号付き整数
    Int(i64),
    /// 64 bit 浮動小数点数
    Float(f64),
    /// 精度劣化を防ぐための文字列ベース数値表現（主に Oracle NUMBER 用）
    Decimal(CompactString),
    /// 24 バイト以下をインライン保持する文字列
    Text(CompactString),
    /// ISO 形式等でフォーマット済みの日時文字列
    DateTime(CompactString),
    /// バイナリデータ（BLOB / RAW 等）
    Bytes(Arc<[u8]>),
}

impl CellValue {
    /// NULL 値であれば `true` を返す。
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// 数値型（整数・浮動小数・Decimal）であれば `true` を返す。
    pub fn is_numeric(&self) -> bool {
        matches!(self, Self::Int(_) | Self::Float(_) | Self::Decimal(_))
    }

    /// 描画や比較向けの表示文字列（借用または新規生成）を返す。
    ///
    /// - `Null` は `"<NULL>"`
    /// - `Bytes` は先頭 32 バイトのみ 16 進プレビュー（超過時は `...` 付き）を生成します。
    ///
    /// # 使用例
    ///
    /// ```
    /// use ququ_core::CellValue;
    ///
    /// assert_eq!(CellValue::Null.display_str().as_ref(), "<NULL>");
    /// assert_eq!(CellValue::Float(3.0).display_str().as_ref(), "3.0");
    /// ```
    pub fn display_str(&self) -> Cow<'_, str> {
        match self {
            Self::Null => Cow::Borrowed("<NULL>"),
            Self::Bool(b) => Cow::Borrowed(if *b { "true" } else { "false" }),
            Self::Int(i) => Cow::Owned(i.to_string()),
            Self::Float(f) => Cow::Owned(format_float(*f)),
            Self::Decimal(s) | Self::Text(s) | Self::DateTime(s) => Cow::Borrowed(s.as_str()),
            Self::Bytes(bytes) => {
                // バイナリは先頭 32 バイトのみ 16 進プレビューを表示する
                let preview_len = bytes.len().min(32);
                let mut hex = String::with_capacity(preview_len * 2 + 16);
                hex.push_str("<BLOB ");
                let _ = write!(hex, "{}B: ", bytes.len());
                for b in &bytes[..preview_len] {
                    let _ = write!(hex, "{b:02X}");
                }
                if bytes.len() > preview_len {
                    hex.push_str("...");
                }
                hex.push('>');
                Cow::Owned(hex)
            }
        }
    }

    /// クリップボードコピー等の実値表現を返す（NULL は空文字列）。
    pub fn copy_str(&self) -> Cow<'_, str> {
        match self {
            Self::Null => Cow::Borrowed(""),
            _ => self.display_str(),
        }
    }

    /// 再利用可能なバッファへ書き込むことで、仮想グリッド描画時のヒープ割り当てを抑える。
    pub fn write_display_into(&self, buf: &mut String) {
        self.write_display_into_with_date_format(buf, "");
    }

    /// 日時表示書式（例: `YYYY-MM-DD HH:MM:SS`, `YYYY/MM/DD HH:MM:SS`）を適用しつつバッファへ書き込む。
    pub fn write_display_into_with_date_format(&self, buf: &mut String, date_format: &str) {
        buf.clear();
        match self {
            Self::Null => buf.push_str("<NULL>"),
            Self::Bool(b) => buf.push_str(if *b { "true" } else { "false" }),
            Self::Int(i) => {
                let _ = write!(buf, "{i}");
            }
            Self::Float(f) => {
                let _ = write!(buf, "{}", format_float(*f));
            }
            Self::Decimal(s) | Self::Text(s) => buf.push_str(s.as_str()),
            Self::DateTime(s) => {
                format_iso_datetime_into(s.as_str(), date_format, buf);
            }
            Self::Bytes(bytes) => {
                let _ = write!(buf, "<BLOB {}B>", bytes.len());
            }
        }
    }
}

/// ISO 形式（`YYYY-MM-DD HH:MM:SS` 等）の日時文字列を指定フォーマット文字列で整形して `buf` へ追記する。
///
/// デフォルト書式または未対応の入力の場合は元文字列をそのまま出力する。
fn format_iso_datetime_into(raw: &str, pattern: &str, buf: &mut String) {
    let pat = pattern.trim();
    if pat.is_empty() || pat == "YYYY-MM-DD HH:MM:SS" {
        buf.push_str(raw);
        return;
    }

    let bytes = raw.as_bytes();
    // 最低限 "YYYY-MM-DD" (ASCII 10 バイト) を満たさない場合はそのまま返す
    if bytes.len() < 10 || !bytes[..10].is_ascii() || bytes[4] != b'-' || bytes[7] != b'-' {
        buf.push_str(raw);
        return;
    }

    let yyyy = &raw[0..4];
    let mm = &raw[5..7];
    let dd = &raw[8..10];
    let (hh, mi, ss) = if bytes.len() >= 19
        && bytes[..19].is_ascii()
        && (bytes[10] == b' ' || bytes[10] == b'T')
    {
        (&raw[11..13], &raw[14..16], &raw[17..19])
    } else {
        ("00", "00", "00")
    };

    // パターン中のプレースホルダを先頭から順に置換する
    let mut rest = pat;
    let mut seen_hour = false;
    while !rest.is_empty() {
        if let Some(next) = rest.strip_prefix("YYYY") {
            buf.push_str(yyyy);
            rest = next;
        } else if let Some(next) = rest.strip_prefix("MM") {
            // HH / HH24 出力後の "MM" は分として扱う（"HH:MM:SS" / "HH時MM分" 等に対応）
            if seen_hour {
                buf.push_str(mi);
            } else {
                buf.push_str(mm);
            }
            rest = next;
        } else if let Some(next) = rest.strip_prefix("DD") {
            buf.push_str(dd);
            rest = next;
        } else if let Some(next) = rest.strip_prefix("HH24") {
            buf.push_str(hh);
            seen_hour = true;
            rest = next;
        } else if let Some(next) = rest.strip_prefix("HH") {
            buf.push_str(hh);
            seen_hour = true;
            rest = next;
        } else if let Some(next) = rest.strip_prefix("MI") {
            buf.push_str(mi);
            rest = next;
        } else if let Some(next) = rest.strip_prefix("mm") {
            buf.push_str(mi);
            rest = next;
        } else if let Some(next) = rest.strip_prefix("SS") {
            buf.push_str(ss);
            rest = next;
        } else if let Some(next) = rest.strip_prefix("ss") {
            buf.push_str(ss);
            rest = next;
        } else if let Some(ch) = rest.chars().next() {
            buf.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
}

/// 浮動小数点数が整数値に等しい場合も小数表示（`.0`）を保つための整形関数。
fn format_float(f: f64) -> String {
    if f.fract() == 0.0 && f.is_finite() && f.abs() < 1e15 {
        format!("{f:.1}")
    } else {
        f.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_preserves_high_precision_numbers() {
        let large_id = "1234567890123456789012345";
        let cell = CellValue::Decimal(CompactString::from(large_id));
        assert_eq!(cell.display_str().as_ref(), large_id);
        assert!(cell.is_numeric());
        assert!(!cell.is_null());
    }

    #[test]
    fn null_and_empty_text_are_distinct() {
        let null_cell = CellValue::Null;
        let empty_cell = CellValue::Text(CompactString::new(""));
        assert!(null_cell.is_null());
        assert!(!empty_cell.is_null());
        assert_eq!(null_cell.display_str().as_ref(), "<NULL>");
        assert_eq!(null_cell.copy_str().as_ref(), "");
        assert_eq!(empty_cell.display_str().as_ref(), "");
    }

    #[test]
    fn write_display_into_reuses_buffer_and_formats_bytes() {
        let mut buf = String::with_capacity(64);
        CellValue::Int(42).write_display_into(&mut buf);
        assert_eq!(buf, "42");

        CellValue::Bool(true).write_display_into(&mut buf);
        assert_eq!(buf, "true");

        CellValue::Null.write_display_into(&mut buf);
        assert_eq!(buf, "<NULL>");

        let bytes = CellValue::Bytes(vec![0xDE, 0xAD, 0xBE, 0xEF].into());
        assert_eq!(bytes.display_str().as_ref(), "<BLOB 4B: DEADBEEF>");
        bytes.write_display_into(&mut buf);
        assert_eq!(buf, "<BLOB 4B>");
    }

    #[test]
    fn formats_datetime_with_custom_pattern() {
        let dt = CellValue::DateTime(CompactString::from("2026-11-27 17:05:09"));
        let mut buf = String::new();

        dt.write_display_into_with_date_format(&mut buf, "YYYY-MM-DD HH:MM:SS");
        assert_eq!(buf, "2026-11-27 17:05:09");

        dt.write_display_into_with_date_format(&mut buf, "YYYY/MM/DD HH:MM:SS");
        assert_eq!(buf, "2026/11/27 17:05:09");

        dt.write_display_into_with_date_format(&mut buf, "YYYY/MM/DD HH24:MI:SS");
        assert_eq!(buf, "2026/11/27 17:05:09");

        dt.write_display_into_with_date_format(&mut buf, "YYYY/MM/DD");
        assert_eq!(buf, "2026/11/27");
    }

    #[test]
    fn handles_large_blob_preview_float_edge_cases_and_iso_t_datetime() {
        // 32 バイト超の BLOB は省略記号 "..." が付く
        let large_blob = CellValue::Bytes(vec![0xAB; 40].into());
        let disp = large_blob.display_str();
        assert!(disp.starts_with("<BLOB 40B: "));
        assert!(disp.ends_with("...>"));

        // Float 境界（整数値相当は .0 付与、小数や極大値はそのまま）
        assert_eq!(CellValue::Float(5.0).display_str().as_ref(), "5.0");
        assert_eq!(CellValue::Float(1.25).display_str().as_ref(), "1.25");
        assert!(
            CellValue::Float(1e16)
                .display_str()
                .contains("10000000000000000")
        );

        // ISO T 区切り・日付のみ・不正文字列
        let mut buf = String::new();
        CellValue::DateTime("2026-01-02T03:04:05".into())
            .write_display_into_with_date_format(&mut buf, "YYYY/MM/DD HH:MI:SS");
        assert_eq!(buf, "2026/01/02 03:04:05");

        CellValue::DateTime("2026-01-02".into())
            .write_display_into_with_date_format(&mut buf, "YYYY/MM/DD HH:mm:ss");
        assert_eq!(buf, "2026/01/02 00:00:00");

        CellValue::DateTime("short".into())
            .write_display_into_with_date_format(&mut buf, "YYYY/MM/DD");
        assert_eq!(buf, "short");
    }

    #[test]
    fn datetime_formatting_does_not_panic_on_multibyte_input() {
        let mut buf = String::new();

        // 日付部の先頭 10 バイト以内にマルチバイト文字が混在してもスライス境界パニックしないこと
        let bad_date = "2026-01-あ";
        CellValue::DateTime(bad_date.into())
            .write_display_into_with_date_format(&mut buf, "YYYY/MM/DD");
        assert_eq!(buf, bad_date);

        let bad_prefix = "あa-01-02";
        CellValue::DateTime(bad_prefix.into())
            .write_display_into_with_date_format(&mut buf, "YYYY/MM/DD");
        assert_eq!(buf, bad_prefix);

        // 日付部は有効でも時刻部（19 バイト目まで）にマルチバイト文字が混在した場合、時刻は 00:00:00 へフォールバックすること
        CellValue::DateTime("2026-01-02 あああ".into())
            .write_display_into_with_date_format(&mut buf, "YYYY/MM/DD HH:MI:SS");
        assert_eq!(buf, "2026/01/02 00:00:00");

        CellValue::DateTime("2026-01-02T12:あ:00".into())
            .write_display_into_with_date_format(&mut buf, "YYYY/MM/DD HH:MI:SS");
        assert_eq!(buf, "2026/01/02 00:00:00");
    }

    #[test]
    fn datetime_formatting_distinguishes_month_and_minute_mm() {
        let mut buf = String::new();
        CellValue::DateTime("2026-01-02 03:04:05".into())
            .write_display_into_with_date_format(&mut buf, "YYYY/MM/DD HH:MM:SS");
        assert_eq!(buf, "2026/01/02 03:04:05");

        CellValue::DateTime("2026-01-02 03:04:05".into())
            .write_display_into_with_date_format(&mut buf, "YYYY年MM月DD日 HH時MM分");
        assert_eq!(buf, "2026年01月02日 03時04分");
    }
}
