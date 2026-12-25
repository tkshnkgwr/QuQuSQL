//! Oracle 接続設定（oracle_rs::Config）構築ヘルパ。

use anyhow::{Context, Result, anyhow};
use oracle_rs::Config;
use ququ_core::{
    ConnectCredentials, ConnectionProfile, OracleConnectMode, find_tnsnames_path, parse_tnsnames,
    read_tnsnames_file,
};

/// 接続プロファイルと認証情報（および必要に応じて `tnsnames.ora`）から `oracle_rs::Config` を生成する。
pub fn build_oracle_config(
    profile: &ConnectionProfile,
    credentials: &ConnectCredentials,
    tns_admin_override: Option<&str>,
) -> Result<Config> {
    let username = profile.username.trim();
    if username.is_empty() {
        return Err(anyhow!("Oracle ユーザー名が入力されていません。"));
    }
    let password = credentials.password.as_deref().unwrap_or("");

    match profile.connect_mode {
        OracleConnectMode::Direct => {
            if profile.host.trim().is_empty() {
                return Err(anyhow!("ホスト名が入力されていません。"));
            }
            if profile.service_name.trim().is_empty() {
                return Err(anyhow!("サービス名が入力されていません。"));
            }
            Ok(Config::new(
                profile.host.trim(),
                profile.port,
                profile.service_name.trim(),
                username,
                password,
            ))
        }
        OracleConnectMode::Tns => {
            let alias = profile.tns_name.trim();
            if alias.is_empty() {
                return Err(anyhow!("TNS 名が入力されていません。"));
            }
            let tns_path = find_tnsnames_path(tns_admin_override).ok_or_else(|| {
                anyhow!("tnsnames.ora が見つかりません。設定画面または環境変数 TNS_ADMIN を確認してください。")
            })?;
            let content = read_tnsnames_file(&tns_path).with_context(|| {
                format!(
                    "tnsnames.ora の読み込みに失敗しました: {}",
                    tns_path.display()
                )
            })?;
            let entries = parse_tnsnames(&content);
            let entry = entries
                .into_iter()
                .find(|e| e.alias.eq_ignore_ascii_case(alias))
                .ok_or_else(|| anyhow!("tnsnames.ora 内に接続先 '{alias}' が見つかりません。"))?;

            if let Some(service_name) = entry.service_name {
                Ok(Config::new(
                    entry.host,
                    entry.port,
                    service_name,
                    username,
                    password,
                ))
            } else if let Some(sid) = entry.sid {
                Ok(Config::with_sid(
                    entry.host, entry.port, sid, username, password,
                ))
            } else {
                Err(anyhow!(
                    "TNS エントリ '{alias}' に SERVICE_NAME または SID が定義されていません。"
                ))
            }
        }
    }
}
