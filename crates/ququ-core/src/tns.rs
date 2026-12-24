//! Oracle の `tnsnames.ora` を軽量パース・探索するモジュール。
//!
//! 外部の Oracle Instant Client 等に依存せず、`tnsnames.ora` のテキスト定義から
//! エイリアス名・ホスト・ポート・サービス名・SID を抽出します。

use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static RE_HOST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)HOST\s*=\s*([^)\s]+)").expect("valid HOST regex"));
static RE_PORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)PORT\s*=\s*(\d+)").expect("valid PORT regex"));
static RE_SVC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)SERVICE_NAME\s*=\s*([^)\s]+)").expect("valid SERVICE_NAME regex")
});
static RE_SID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)SID\s*=\s*([^)\s]+)").expect("valid SID regex"));

/// `tnsnames.ora` から抽出した 1 エントリ分の接続先情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TnsEntry {
    /// TNS 接続エイリアス名（カンマ区切りで複数指定されている場合はそれぞれ個別エントリとして展開）。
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
/// - `ALIAS1, ALIAS2 = (DESCRIPTION = ...)` のような複数エイリアス指定はすべてのエイリアスを個別エントリとして抽出します。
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
    // 1. 先頭 BOM を除去し、行頭（インデント後の先頭を含む）が `#` のコメント行を空行へ置換
    let cleaned: String = content
        .trim_start_matches('\u{FEFF}')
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

        // エイリアス部（`=` または `(` または改行が出現するまで）を読み取る
        // ※ `ALIAS1, ALIAS2 = (...)` のようにカンマ後にスペースが入る形式も許容する
        let name_start = i;
        while i < chars.len()
            && chars[i] != '='
            && chars[i] != '('
            && chars[i] != '\n'
            && chars[i] != '\r'
        {
            i += 1;
        }
        let alias_raw: String = chars[name_start..i].iter().collect();

        // '=' まで空白・改行を読み飛ばす
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '=' {
            // `ALIAS = (...)` 形式でない行（破損行等）は行末までスキップする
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
            // `=` の後に `(` が続かない場合（IFILE 等）は行末までスキップして次へ進む
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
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

        // カンマ区切りの複数エイリアス（例: `ALIAS1, ALIAS2`）はすべて個別エントリとして登録する
        for single_alias in alias_raw.split(',') {
            let trimmed_alias = single_alias.trim();
            if trimmed_alias.is_empty() {
                continue;
            }
            if let Some(entry) = extract_tns_entry(trimmed_alias, &block) {
                entries.push(entry);
            }
        }
    }

    entries
}

/// 括弧ブロック文字列から `HOST`・`PORT`・`SERVICE_NAME`・`SID` を正規表現で取り出す。
///
/// 必須項目である `HOST` または有効なエイリアス名が欠落している場合は `None` を返す。
fn extract_tns_entry(alias: &str, block: &str) -> Option<TnsEntry> {
    let host = RE_HOST.captures(block)?.get(1)?.as_str().to_string();
    // PORT が明示されない場合や u16 の範囲外の場合は Oracle 標準ポート 1521 を用いる
    let port = RE_PORT
        .captures(block)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<u16>().ok())
        .unwrap_or(1521);
    let service_name = RE_SVC
        .captures(block)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());
    let sid = RE_SID
        .captures(block)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());

    let primary_alias = alias.trim().to_string();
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

/// `tnsnames.ora` ファイルを読み込む（UTF-8 を優先し、非 UTF-8 の場合は Shift-JIS へ自動フォールバック）。
///
/// 日本語コメントを含む Windows 環境の Shift-JIS（CP932）や UTF-8 BOM 付きファイルも安全に読み込めます。
pub fn read_tnsnames_file(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    if let Ok(utf8) = std::str::from_utf8(&bytes) {
        return Ok(utf8.trim_start_matches('\u{FEFF}').to_string());
    }
    let (decoded, _, _) = encoding_rs::SHIFT_JIS.decode(&bytes);
    Ok(decoded.into_owned())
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
/// 4. 環境変数 `PATH` に含まれる各ディレクトリ（`<dir>/tnsnames.ora`、`<dir>/network/admin/tnsnames.ora`、`<dir>/../network/admin/tnsnames.ora`）
/// 5. Windows の定番 Oracle インストール先（`C:\oracle`、`C:\app` 配下）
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
        let trimmed = p.trim().trim_matches('"');
        let path = PathBuf::from(trimmed);
        if path.is_file() {
            candidates.push(path);
        } else {
            candidates.push(path.join("tnsnames.ora"));
        }
    }

    if let Ok(tns_admin) = std::env::var("TNS_ADMIN") {
        let trimmed = tns_admin.trim().trim_matches('"');
        if !trimmed.is_empty() {
            let path = PathBuf::from(trimmed);
            if path.is_file() {
                candidates.push(path);
            } else {
                candidates.push(path.join("tnsnames.ora"));
            }
        }
    }

    if let Ok(oracle_home) = std::env::var("ORACLE_HOME") {
        let trimmed = oracle_home.trim().trim_matches('"');
        if !trimmed.is_empty() {
            candidates.push(
                PathBuf::from(trimmed)
                    .join("network")
                    .join("admin")
                    .join("tnsnames.ora"),
            );
        }
    }

    // 環境変数 PATH に登録されている Oracle Client / Instant Client のフォルダからも自動探索
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            candidates.push(dir.join("tnsnames.ora"));
            candidates.push(dir.join("network").join("admin").join("tnsnames.ora"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("network").join("admin").join("tnsnames.ora"));
            }
        }
    }

    // まずここまでの高優先度候補で実在確認
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }

    // Windows の定番 Oracle インストール先を軽量に探索（最大2階層程度）
    #[cfg(target_os = "windows")]
    {
        for root in [r"C:\oracle", r"C:\app"] {
            let root_path = Path::new(root);
            if !root_path.is_dir() {
                continue;
            }
            if let Some(found) = find_tnsnames_shallow(root_path, 3) {
                return Some(found);
            }
        }
    }

    None
}

/// 指定ディレクトリ配下を浅く（`max_depth` 階層まで）探索して `tnsnames.ora` を探す。
#[cfg(target_os = "windows")]
fn find_tnsnames_shallow(dir: &Path, max_depth: usize) -> Option<PathBuf> {
    let direct = dir.join("tnsnames.ora");
    if direct.is_file() {
        return Some(direct);
    }
    let net_admin = dir.join("network").join("admin").join("tnsnames.ora");
    if net_admin.is_file() {
        return Some(net_admin);
    }
    if max_depth == 0 {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && let Some(found) = find_tnsnames_shallow(&path, max_depth - 1)
        {
            return Some(found);
        }
    }
    None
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
        // 正常に HOST を含む 3 件（COMMA_ALIAS1, COMMA_ALIAS2, UNCLOSED_DB）が抽出され、ポート不正/省略時は 1521 になる
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].alias, "COMMA_ALIAS1");
        assert_eq!(entries[0].host, "10.0.0.9");
        assert_eq!(entries[0].port, 1521);
        assert_eq!(entries[0].service_name.as_deref(), Some("svc_lower"));

        assert_eq!(entries[1].alias, "COMMA_ALIAS2");
        assert_eq!(entries[1].host, "10.0.0.9");

        assert_eq!(entries[2].alias, "UNCLOSED_DB");
        assert_eq!(entries[2].host, "10.0.0.10");
        assert_eq!(entries[2].port, 1521);
        assert_eq!(entries[2].sid.as_deref(), Some("PARTIAL"));
    }

    #[test]
    fn reads_shift_jis_and_bom_and_spaced_comma_aliases() {
        let base = std::env::temp_dir().join(format!("ququ_tns_sjis_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let tns_file = base.join("tnsnames.ora");

        // Shift-JIS の日本語コメント＋スペース入りカンマ区切りエイリアス
        let src = "# 本番データベース定義\r\nPROD1, PROD2.WORLD =\r\n  (DESCRIPTION =\r\n    (ADDRESS = (PROTOCOL = TCP)(HOST = 192.168.1.50)(PORT = 1521))\r\n    (CONNECT_DATA = (SERVICE_NAME = ORCL))\r\n  )\r\n";
        let (encoded, _, _) = encoding_rs::SHIFT_JIS.encode(src);
        std::fs::write(&tns_file, encoded.as_ref()).unwrap();

        let content = read_tnsnames_file(&tns_file).unwrap();
        let entries = parse_tnsnames(&content);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].alias, "PROD1");
        assert_eq!(entries[1].alias, "PROD2.WORLD");
        assert_eq!(entries[0].host, "192.168.1.50");
        assert_eq!(entries[0].service_name.as_deref(), Some("ORCL"));

        // UTF-8 BOM 付きでも先頭エイリアスが壊れないこと
        let bom_entries = parse_tnsnames(
            "\u{FEFF}BOMDB = (DESCRIPTION=(ADDRESS=(HOST=127.0.0.1))(CONNECT_DATA=(SID=XE)))",
        );
        assert_eq!(bom_entries.len(), 1);
        assert_eq!(bom_entries[0].alias, "BOMDB");

        let _ = std::fs::remove_dir_all(&base);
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
