//! 文字コード（UTF-8 / UTF-8 BOM / Shift_JIS / EUC-JP）自動判別・変換保存および改行コード変換モジュール。

/// サポートするテキスト文字コード。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextEncoding {
    /// UTF-8（BOM なし）
    #[default]
    Utf8,
    /// UTF-8（BOM 付き）
    Utf8Bom,
    /// Shift_JIS (CP932 / Windows-31J)
    ShiftJis,
    /// EUC-JP
    EucJp,
}

impl TextEncoding {
    /// すべての対応文字コード一覧を返す。
    pub fn all() -> &'static [Self] {
        &[Self::Utf8, Self::Utf8Bom, Self::ShiftJis, Self::EucJp]
    }

    /// 設定ファイルやタブ状態で扱う正規化 ID 文字列を返す。
    pub fn as_id(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf8Bom => "utf-8-bom",
            Self::ShiftJis => "shift_jis",
            Self::EucJp => "euc-jp",
        }
    }

    /// UI 表示用ラベルを返す。
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 (BOM)",
            Self::ShiftJis => "Shift_JIS",
            Self::EucJp => "EUC-JP",
        }
    }

    /// 文字列識別子から `TextEncoding` を復元する。
    pub fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "utf-8-bom" | "utf8-bom" | "utf-8 bom" => Self::Utf8Bom,
            "shift_jis" | "shift-jis" | "sjis" | "cp932" | "windows-31j" => Self::ShiftJis,
            "euc-jp" | "euc_jp" | "eucjp" => Self::EucJp,
            _ => Self::Utf8,
        }
    }
}

/// サポートする改行コード。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    /// Windows 標準 (`\r\n`)
    #[default]
    CrLf,
    /// Unix / Linux / macOS 標準 (`\n`)
    Lf,
    /// 旧 Mac 形式 (`\r`)
    Cr,
}

impl LineEnding {
    /// すべての改行コード一覧を返す。
    pub fn all() -> &'static [Self] {
        &[Self::CrLf, Self::Lf, Self::Cr]
    }

    /// 正規化 ID 文字列を返す。
    pub fn as_id(self) -> &'static str {
        match self {
            Self::CrLf => "crlf",
            Self::Lf => "lf",
            Self::Cr => "cr",
        }
    }

    /// UI 表示用ラベルを返す。
    pub fn label(self) -> &'static str {
        match self {
            Self::CrLf => "CRLF",
            Self::Lf => "LF",
            Self::Cr => "CR",
        }
    }

    /// 文字列識別子から `LineEnding` を復元する。
    pub fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "lf" => Self::Lf,
            "cr" => Self::Cr,
            _ => Self::CrLf,
        }
    }
}

/// バイト列から文字コード（UTF-8 BOM / UTF-8 / Shift_JIS / EUC-JP）と改行コードを自動判別し、
/// エディタ内部表現（LF 統一の UTF-8 文字列）へデコードする。
///
/// # 引数
/// - `bytes`: ファイル等から読み込んだ生バイト列
/// - `fallback_eol`: 改行文字を 1 つも含まない入力時に採用する既定改行コード ID（`"crlf"` / `"lf"` / `"cr"`）
///
/// # 戻り値
/// `(LF 正規化済みテキスト, 判別された文字コード, 判別された改行コード)` のタプル。
///
/// # 判別アルゴリズム
/// 1. 先頭 3 バイトが UTF-8 BOM (`EF BB BF`) なら [`TextEncoding::Utf8Bom`] として BOM を除去してデコードします。
/// 2. 厳密な UTF-8 として妥当なら [`TextEncoding::Utf8`] と判定します。
/// 3. それ以外は Shift_JIS と EUC-JP の双方でデコードを試み、エラーのない方を優先、
///    両者同条件なら日本語文字らしさスコア（ひらがな・カタカナ・常用漢字の出現と制御文字・置換文字の減点）で判定します。
///
/// # 使用例
///
/// ```
/// use ququ_core::{LineEnding, TextEncoding, detect_and_decode_text, encode_text};
///
/// let bytes = encode_text("SELECT 'あいう';\n", TextEncoding::ShiftJis, LineEnding::CrLf);
/// let (text, enc, eol) = detect_and_decode_text(&bytes, "lf");
/// assert_eq!(text, "SELECT 'あいう';\n");
/// assert_eq!(enc, TextEncoding::ShiftJis);
/// assert_eq!(eol, LineEnding::CrLf);
/// ```
pub fn detect_and_decode_text(
    bytes: &[u8],
    fallback_eol: &str,
) -> (String, TextEncoding, LineEnding) {
    let (raw, encoding) = if let Some(stripped) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        (
            String::from_utf8_lossy(stripped).into_owned(),
            TextEncoding::Utf8Bom,
        )
    } else if let Ok(s) = std::str::from_utf8(bytes) {
        (s.to_string(), TextEncoding::Utf8)
    } else {
        let (sjis_cow, _, sjis_err) = encoding_rs::SHIFT_JIS.decode(bytes);
        let (euc_cow, _, euc_err) = encoding_rs::EUC_JP.decode(bytes);

        match (sjis_err, euc_err) {
            (false, true) => (sjis_cow.into_owned(), TextEncoding::ShiftJis),
            (true, false) => (euc_cow.into_owned(), TextEncoding::EucJp),
            _ => {
                // 両方デコード可能（または両方エラーあり）の場合は日本語文字らしさスコアで判定する
                let sjis_score = japanese_plausibility_score(&sjis_cow);
                let euc_score = japanese_plausibility_score(&euc_cow);
                if euc_score > sjis_score {
                    (euc_cow.into_owned(), TextEncoding::EucJp)
                } else {
                    (sjis_cow.into_owned(), TextEncoding::ShiftJis)
                }
            }
        }
    };

    let line_ending = if raw.contains("\r\n") {
        LineEnding::CrLf
    } else if raw.contains('\n') {
        LineEnding::Lf
    } else if raw.contains('\r') {
        LineEnding::Cr
    } else {
        LineEnding::from_id(fallback_eol)
    };

    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    (normalized, encoding, line_ending)
}

/// 指定した文字コード・改行コードでテキストをバイト列へエンコードする。
///
/// 入力文字列中の改行（`\r\n` / `\r` / `\n`）はいったん LF に正規化した上で `line_ending` に統一されます。
///
/// # 引数
/// - `text`: エンコード対象の UTF-8 文字列
/// - `encoding`: 出力文字コード
/// - `line_ending`: 出力改行コード
///
/// # 戻り値
/// エンコードされたバイト列（[`TextEncoding::Utf8Bom`] の場合は先頭に UTF-8 BOM を付与）。
///
/// # 使用例
///
/// ```
/// use ququ_core::{LineEnding, TextEncoding, encode_text};
///
/// let bytes = encode_text("a\nb", TextEncoding::Utf8Bom, LineEnding::CrLf);
/// assert_eq!(bytes, b"\xEF\xBB\xBFa\r\nb");
/// ```
pub fn encode_text(text: &str, encoding: TextEncoding, line_ending: LineEnding) -> Vec<u8> {
    let lf_only = text.replace("\r\n", "\n").replace('\r', "\n");
    let converted = match line_ending {
        LineEnding::Lf => lf_only,
        LineEnding::Cr => lf_only.replace('\n', "\r"),
        LineEnding::CrLf => lf_only.replace('\n', "\r\n"),
    };

    match encoding {
        TextEncoding::Utf8 => converted.into_bytes(),
        TextEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(3 + converted.len());
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(converted.as_bytes());
            out
        }
        TextEncoding::ShiftJis => {
            let (cow, _, _) = encoding_rs::SHIFT_JIS.encode(&converted);
            cow.into_owned()
        }
        TextEncoding::EucJp => {
            let (cow, _, _) = encoding_rs::EUC_JP.encode(&converted);
            cow.into_owned()
        }
    }
}

/// デコード候補テキストの「日本語文書らしさ」スコアを算出する。
fn japanese_plausibility_score(s: &str) -> i64 {
    let mut score = 0i64;
    for ch in s.chars() {
        match ch {
            '\u{3040}'..='\u{309F}' => score += 4, // ひらがな
            '\u{30A0}'..='\u{30FF}' => score += 3, // カタカナ
            '\u{4E00}'..='\u{9FFF}' => score += 2, // 常用漢字
            '\u{FFFD}' => score -= 20,             // 置換文字は大幅減点
            '\u{FF61}'..='\u{FF9F}' => score -= 2, // 半角カナ過多は文字化け傾向
            c if c.is_control() && c != '\n' && c != '\r' && c != '\t' => score -= 10,
            _ => {}
        }
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_utf8_bom_shift_jis_and_euc_jp() {
        let sample = "-- 日本語コメントのテスト\nSELECT 'あいうえお' FROM USERS;";

        let sjis_bytes = encode_text(sample, TextEncoding::ShiftJis, LineEnding::CrLf);
        let (dec_sjis, enc_sjis, eol_sjis) = detect_and_decode_text(&sjis_bytes, "lf");
        assert_eq!(enc_sjis, TextEncoding::ShiftJis);
        assert_eq!(eol_sjis, LineEnding::CrLf);
        assert_eq!(dec_sjis, sample);

        let euc_bytes = encode_text(sample, TextEncoding::EucJp, LineEnding::Lf);
        let (dec_euc, enc_euc, eol_euc) = detect_and_decode_text(&euc_bytes, "crlf");
        assert_eq!(enc_euc, TextEncoding::EucJp);
        assert_eq!(eol_euc, LineEnding::Lf);
        assert_eq!(dec_euc, sample);

        let bom_bytes = encode_text(sample, TextEncoding::Utf8Bom, LineEnding::Cr);
        let (dec_bom, enc_bom, eol_bom) = detect_and_decode_text(&bom_bytes, "crlf");
        assert_eq!(enc_bom, TextEncoding::Utf8Bom);
        assert_eq!(eol_bom, LineEnding::Cr);
        assert_eq!(dec_bom, sample);
    }

    #[test]
    fn handles_empty_bytes_fallback_eol_and_encoding_ids() {
        let (empty_text, enc, eol) = detect_and_decode_text(b"", "lf");
        assert_eq!(empty_text, "");
        assert_eq!(enc, TextEncoding::Utf8);
        assert_eq!(eol, LineEnding::Lf);

        let (no_eol, enc2, eol2) = detect_and_decode_text(b"SELECT 1", "cr");
        assert_eq!(no_eol, "SELECT 1");
        assert_eq!(enc2, TextEncoding::Utf8);
        assert_eq!(eol2, LineEnding::Cr);

        // BOM 付きだが途中に不正 UTF-8 バイト列を含む場合でも損失変換でパニックしない
        let (lossy, enc3, _) = detect_and_decode_text(b"\xEF\xBB\xBFabc\xFF", "crlf");
        assert_eq!(enc3, TextEncoding::Utf8Bom);
        assert!(lossy.starts_with("abc"));

        // ID 変換の表記揺れ
        assert_eq!(TextEncoding::from_id("CP932"), TextEncoding::ShiftJis);
        assert_eq!(TextEncoding::from_id("euc_jp"), TextEncoding::EucJp);
        assert_eq!(TextEncoding::from_id("utf8-bom"), TextEncoding::Utf8Bom);
        assert_eq!(TextEncoding::from_id("unknown"), TextEncoding::Utf8);
        assert_eq!(TextEncoding::all().len(), 4);

        assert_eq!(LineEnding::from_id("LF"), LineEnding::Lf);
        assert_eq!(LineEnding::from_id("cr"), LineEnding::Cr);
        assert_eq!(LineEnding::from_id("other"), LineEnding::CrLf);
        assert_eq!(LineEnding::all().len(), 3);
    }
}
