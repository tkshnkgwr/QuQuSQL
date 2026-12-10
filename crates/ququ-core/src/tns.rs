//! Oracle の `tnsnames.ora` を軽量パース・探索するモジュール。
//!
//! 外部の Oracle Instant Client 等に依存せず、`tnsnames.ora` のテキスト定義から
//! エイリアス名・ホスト・ポート・サービス名・SID を抽出します。

use regex::Regex;
use std::path::PathBuf;

/// `tnsnames.ora` から抽出した 1 エントリ分の接続先情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TnsEntry {
    /// TNS 接続エイリアス名（カンマ区切りで複数指定されている場合は先頭エイリアス）。
    pub alias: String,
    /// ホスト名または IP アドレス。
    pub host: String,
    /// ポート番号（省略時または数値変換不可時は既定値 `1521`）。
    pub port: u16,
    /// サービス名（`SERVICE_NAME` が定義されている場合）。
    pub service_name: Option<String>,
    /// レガシー SID（`SID` が定義されている場合）。
    pub sid: Option<String>,
}

/// `tnsnames.ora` のテキスト内容を軽量パースし、各エントリから接続情報を抽出する。
///
/// # 引数
/// - `content`: `tnsnames.ora` ファイルの全文文字列
///
/// # 戻り値
/// 有効な接続情報（少なくとも `HOST` を含む定義）を抽出できた [`TnsEntry`] の一覧。
///
/// # 仕様・制約
/// - 行頭の `#` コメント行は無視されます。
/// - `ALIAS1, ALIAS2 = (DESCRIPTION = ...)` のような複数エイリアス指定では先頭名を `alias` に採用します。
/// - `PORT` 記述が省略されている場合は Oracle 標準の `1521` にフォールバックします。
/// - `HOST` が見つからない不完全・不正なブロックはスキップされます。
///
/// # 使用例
///
/// ```
/// use ququ_core::parse_tnsnames;
///
/// let tns = r#"
/// PRODDB =
///   (DESCRIPTION =
///     (ADDRESS = (PROTOCOL = TCP)(HOST = 10.0.0.5)(PORT = 1521))
///     (CONNECT_DATA = (SERVICE_NAME = PROD_SVC))
///   )
/// "#;
///
/// let entries = parse_tnsnames(tns);
/// assert_eq!(entries.len(), 1);
/// assert_eq!(entries[0].alias, "PRODDB");
/// assert_eq!(entries[0].host, "10.0.0.5");
/// assert_eq!(entries[0].port, 1521);
/// assert_eq!(entries[0].service_name.as_deref(), Some("PROD_SVC"));
/// ```
pub fn parse_tnsnames(content: &str) -> Vec<TnsEntry> {
    // 1. 行頭（インデント後の先頭を含む）が `#` のコメント行を空行へ置換し、誤パースを防ぐ
    let cleaned: String = content
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') { "" } else { line }
        })
        .collect::<Vec<_>>()
        .join("\n");

    let mut entries = Vec::new();
    let chars: Vec<char> = cleaned.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        // 先頭の空白・改行をスキップしてエントリの先頭位置を探す
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }

        // エイリアス名（`=` または `(` または空白が出現するまで）を読み取る
        let name_start = i;
        while i < chars.len() && chars[i] != '=' && chars[i] != '(' && !chars[i].is_whitespace() {
            i += 1;
        }
        let alias: String = chars[name_start..i].iter().collect();

        // '=' まで空白を読み飛ばす
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '=' {
            // `ALIAS = (...)` 形式でない行（IFILE 等のディレクティブや破損行）は行末までスキップする
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        i += 1;

        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '(' {
            // `=` の後に `(` が続かない場合も破損・未対応形式として次へ進む
            continue;
        }

        // 2. 括弧のネスト深度を追跡し、トップレベルの `(...)` 1 ブロックを切り出す
        let block_start = i;
        let mut depth = 0usize;
        while i < chars.len() {
            match chars[i] {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        let block: String = chars[block_start..i].iter().collect();

        if let Some(entry) = extract_tns_entry(&alias, &block) {
            entries.push(entry);
        }
    }

    entries
}

/// 括弧ブロック文字列から `HOST`・`PORT`・`SERVICE_NAME`・`SID` を正規表現で取り出す。
///
/// 必須項目である `HOST` または有効なエイリアス名が欠落している場合は `None` を返す。
fn extract_tns_entry(alias: &str, block: &str) -> Option<TnsEntry> {
    let re_host = Regex::new(r"(?i)HOST\s*=\s*([^)\s]+)").ok()?;
    let re_port = Regex::new(r"(?i)PORT\s*=\s*(\d+)").ok()?;
    let re_svc = Regex::new(r"(?i)SERVICE_NAME\s*=\s*([^)\s]+)").ok()?;
    let re_sid = Regex::new(r"(?i)SID\s*=\s*([^)\s]+)").ok()?;

    let host = re_host.captures(block)?.get(1)?.as_str().to_string();
    // PORT が明示されない場合や u16 の範囲外の場合は Oracle 標準ポート 1521 を用いる
    let port = re_port
        .captures(block)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<u16>().ok())
        .unwrap_or(1521);
    let service_name = re_svc
        .captures(block)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());
    let sid = re_sid
        .captures(block)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());

    // カンマ区切りの複数エイリアス指定 (`A,B`) では先頭要素を採用する
    let primary_alias = alias.split(',').next()?.trim().to_string();
    if primary_alias.is_empty() {
        return None;
    }

    Some(TnsEntry {
        alias: primary_alias,
        host,
        port,
        service_name,
        sid,
    })
}

/// `tnsnames.ora` ファイルの実在パスを所定の優先順位で探索する。
///
/// # 引数
/// - `override_dir_or_file`: 設定画面等で手動指定されたディレクトリまたはファイルパス（空文字や `None` の場合はスキップ）
///
/// # 戻り値
/// 最初に見つかった実在ファイルのパス。いずれの候補にも存在しない場合は `None`。
///
/// # 探索優先順位
/// 1. `override_dir_or_file`（ファイルならそのまま、ディレクトリなら配下の `tnsnames.ora`）
/// 2. 環境変数 `TNS_ADMIN` 配下の `tnsnames.ora`
/// 3. 環境変数 `ORACLE_HOME/network/admin/tnsnames.ora`
///
/// # 使用例
///
/// ```
/// use ququ_core::find_tnsnames_path;
///
/// // 存在しないパスを指定した場合は環境変数側も存在しなければ None
/// let missing = find_tnsnames_path(Some("/nonexistent_ququ_tns_dir"));
/// let _ = missing;
/// ```
pub fn find_tnsnames_path(override_dir_or_file: Option<&str>) -> Option<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(p) = override_dir_or_file.filter(|s| !s.trim().is_empty()) {
        let path = PathBuf::from(p.trim());
        if path.is_file() {
            candidates.push(path);
        } else {
            candidates.push(path.join("tnsnames.ora"));
        }
    }

    if let Ok(tns_admin) = std::env::var("TNS_ADMIN") {
        let path = PathBuf::from(tns_admin);
        candidates.push(path.join("tnsnames.ora"));
    }

    if let Ok(oracle_home) = std::env::var("ORACLE_HOME") {
        candidates.push(
            PathBuf::from(oracle_home)
                .join("network")
                .join("admin")
                .join("tnsnames.ora"),
        );
    }

    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_tnsnames_entries() {
        let sample = r#"
# Sample comment
DEVDB =
  (DESCRIPTION =
    (ADDRESS = (PROTOCOL = TCP)(HOST = 192.168.1.10)(PORT = 1521))
    (CONNECT_DATA =
      (SERVER = DEDICATED)
      (SERVICE_NAME = DEV_SVC)
    )
  )

LEGACY_DB =
  (DESCRIPTION =
    (ADDRESS_LIST =
      (ADDRESS = (PROTOCOL = TCP)(HOST = db.example.local)(PORT = 1522))
    )
    (CONNECT_DATA =
      (SID = ORCL)
    )
  )
"#;
        let entries = parse_tnsnames(sample);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].alias, "DEVDB");
        assert_eq!(entries[0].host, "192.168.1.10");
        assert_eq!(entries[0].port, 1521);
        assert_eq!(entries[0].service_name.as_deref(), Some("DEV_SVC"));
        assert_eq!(entries[1].alias, "LEGACY_DB");
        assert_eq!(entries[1].port, 1522);
        assert_eq!(entries[1].sid.as_deref(), Some("ORCL"));
    }

    #[test]
    fn handles_empty_comments_and_malformed_tns_blocks() {
        assert!(parse_tnsnames("").is_empty());
        assert!(parse_tnsnames("   \n# comment only\n   # another").is_empty());

        let malformed = r#"
IFILE = /etc/oracle/other.ora
BROKEN_NO_EQUALS (DESCRIPTION = (HOST = bad))
MISSING_HOST =
  (DESCRIPTION =
    (ADDRESS = (PROTOCOL = TCP)(PORT = 1521))
    (CONNECT_DATA = (SERVICE_NAME = NO_HOST))
  )
COMMA_ALIAS1,COMMA_ALIAS2 =
  (description =
    (address = (host = 10.0.0.9))
    (connect_data = (service_name = svc_lower))
  )
UNCLOSED_DB =
  (DESCRIPTION =
    (ADDRESS = (HOST = 10.0.0.10)(PORT = 99999))
    (CONNECT_DATA = (SID = PARTIAL))
"#;
        let entries = parse_tnsnames(malformed);
        // 正常に HOST を含む 2 件（COMMA_ALIAS1 と UNCLOSED_DB）のみ抽出され、ポート不正/省略時は 1521 になる
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].alias, "COMMA_ALIAS1");
        assert_eq!(entries[0].host, "10.0.0.9");
        assert_eq!(entries[0].port, 1521);
        assert_eq!(entries[0].service_name.as_deref(), Some("svc_lower"));

        assert_eq!(entries[1].alias, "UNCLOSED_DB");
        assert_eq!(entries[1].host, "10.0.0.10");
        assert_eq!(entries[1].port, 1521);
        assert_eq!(entries[1].sid.as_deref(), Some("PARTIAL"));
    }

    #[test]
    fn find_tnsnames_path_resolves_file_and_directory_overrides() {
        let base = std::env::temp_dir().join(format!("ququ_tns_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let tns_file = base.join("tnsnames.ora");
        std::fs::write(&tns_file, "TEST = (DESCRIPTION=(ADDRESS=(HOST=localhost)))").unwrap();

        // ディレクトリ指定で配下の tnsnames.ora を見つける
        let found_from_dir = find_tnsnames_path(Some(base.to_str().unwrap()));
        assert_eq!(found_from_dir.as_deref(), Some(tns_file.as_path()));

        // 直接ファイル指定でもそのまま返す
        let found_from_file = find_tnsnames_path(Some(tns_file.to_str().unwrap()));
        assert_eq!(found_from_file.as_deref(), Some(tns_file.as_path()));

        let _ = std::fs::remove_dir_all(&base);
    }
}
