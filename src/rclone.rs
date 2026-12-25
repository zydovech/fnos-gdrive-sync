use anyhow::{Context, Result, anyhow, bail};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration as StdDuration, Instant};
use tokio::process::Command;

use crate::models::{DriveQuota, OAUTH_REDIRECT_URI, OAUTH_SCOPE, ProxyConfig};

#[derive(Clone)]
pub struct RcloneClient {
    bin_path: String,
}

impl RcloneClient {
    pub fn new(bin_path: String) -> Self {
        Self { bin_path }
    }

    pub fn bin_path(&self) -> &str {
        &self.bin_path
    }

    pub async fn version(&self) -> Result<String> {
        let out = Command::new(&self.bin_path)
            .arg("version")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .with_context(|| format!("执行 rclone 失败: {}", self.bin_path))?;
        if !out.status.success() {
            bail!("rclone version 返回非零退出码");
        }
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(text.lines().next().unwrap_or("rclone").trim().to_string())
    }

    pub async fn about(
        &self,
        conf_path: &Path,
        proxy: &ProxyConfig,
        remote_name: &str,
    ) -> Result<DriveQuota> {
        let target = format!("{remote_name}:");
        let (stdout, stderr, ok) = self
            .run(conf_path, proxy, &["about", &target, "--json"])
            .await?;
        if !ok {
            bail!("连接 Google Drive 失败：{}", summarize_err(&stderr));
        }

        #[derive(Deserialize)]
        struct RawAbout {
            #[serde(default)]
            total: i64,
            #[serde(default)]
            used: i64,
            #[serde(default)]
            free: i64,
            #[serde(default)]
            trashed: i64,
            #[serde(default)]
            other: i64,
        }
        let raw: RawAbout = serde_json::from_slice(&stdout).context("解析 Google Drive 配额响应失败")?;
        Ok(DriveQuota {
            total: raw.total,
            used: raw.used,
            free: raw.free,
            trashed: raw.trashed,
            other: raw.other,
            updated_at: Utc::now(),
        })
    }

    pub async fn list_dirs(
        &self,
        conf_path: &Path,
        proxy: &ProxyConfig,
        remote_name: &str,
        sub_path: &str,
    ) -> Result<Vec<RemoteEntry>> {
        let cleaned = sub_path.trim().trim_matches('/');
        let target = if cleaned.is_empty() {
            format!("{remote_name}:")
        } else {
            format!("{remote_name}:{cleaned}")
        };
        let (stdout, stderr, ok) = self
            .run(conf_path, proxy, &["lsjson", "--dirs-only", &target])
            .await?;
        if !ok {
            bail!("读取 Google Drive 目录失败：{}", summarize_err(&stderr));
        }

        #[derive(Deserialize)]
        struct RawEntry {
            #[serde(rename = "Name")]
            name: String,
            #[serde(rename = "IsDir")]
            is_dir: bool,
            #[serde(rename = "ModTime", default)]
            mod_time: String,
        }
        let items: Vec<RawEntry> =
            serde_json::from_slice(&stdout).context("解析 Google Drive 目录列表失败")?;

        let mut entries: Vec<RemoteEntry> = items
            .into_iter()
            .map(|it| {
                let full = if cleaned.is_empty() {
                    it.name.clone()
                } else {
                    format!("{cleaned}/{}", it.name)
                };
                RemoteEntry {
                    name: it.name,
                    path: full,
                    is_dir: it.is_dir,
                    mod_time: it.mod_time,
                }
            })
            .collect();
        entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(entries)
    }

    pub async fn mkdir(
        &self,
        conf_path: &Path,
        proxy: &ProxyConfig,
        remote_name: &str,
        sub_path: &str,
    ) -> Result<()> {
        let cleaned = sub_path.trim().trim_matches('/');
        if cleaned.is_empty() {
            bail!("云端目录名称不能为空");
        }
        let target = format!("{remote_name}:{cleaned}");
        let (_, stderr, ok) = self.run(conf_path, proxy, &["mkdir", &target]).await?;
        if !ok {
            bail!("创建云端目录失败：{}", summarize_err(&stderr));
        }
        Ok(())
    }

    async fn run(
        &self,
        conf_path: &Path,
        proxy: &ProxyConfig,
        args: &[&str],
    ) -> Result<(Vec<u8>, String, bool)> {
        let mut cmd = Command::new(&self.bin_path);
        cmd.arg("--config")
            .arg(conf_path)
            .args(["--contimeout", "15s", "--timeout", "30s", "--retries", "1"])
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        apply_proxy_env(&mut cmd, proxy);

        let output = tokio::time::timeout(StdDuration::from_secs(45), cmd.output())
            .await
            .map_err(|_| anyhow!("rclone 命令执行超时，请检查网络连接或代理设置"))??;

        Ok((
            output.stdout,
            String::from_utf8_lossy(&output.stderr).to_string(),
            output.status.success(),
        ))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub mod_time: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub target: String,
    pub proxy_used: String,
    pub message: String,
}

pub fn apply_proxy_env(cmd: &mut Command, proxy: &ProxyConfig) {
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ] {
        cmd.env_remove(key);
    }
    for (k, v) in proxy.env_vars() {
        cmd.env(k, v);
    }
}

pub fn build_http_client(proxy_cfg: &ProxyConfig, timeout_secs: u64) -> Result<reqwest::Client> {
    build_http_client_with_redirect(proxy_cfg, timeout_secs, reqwest::redirect::Policy::limited(10))
}

pub fn build_http_client_with_redirect(
    proxy_cfg: &ProxyConfig,
    timeout_secs: u64,
    redirect_policy: reqwest::redirect::Policy,
) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .timeout(StdDuration::from_secs(timeout_secs))
        .connect_timeout(StdDuration::from_secs(12))
        .redirect(redirect_policy)
        .no_proxy();

    if let Some(proxy_url) = proxy_cfg.proxy_url() {
        let no_proxy_str = if proxy_cfg.no_proxy.trim().is_empty() {
            "localhost,127.0.0.1,::1"
        } else {
            proxy_cfg.no_proxy.trim()
        };
        let p = reqwest::Proxy::all(&proxy_url)
            .with_context(|| format!("代理地址配置无效: {}", proxy_cfg.masked_url()))?
            .no_proxy(reqwest::NoProxy::from_string(no_proxy_str));
        builder = builder.proxy(p);
    }

    builder.build().context("初始化 HTTP 客户端失败")
}

pub async fn test_proxy(proxy_cfg: &ProxyConfig) -> ProxyTestResult {
    let target = "https://www.googleapis.com/generate_204".to_string();
    let proxy_used = proxy_cfg.masked_url();

    let client = match build_http_client(proxy_cfg, 12) {
        Ok(c) => c,
        Err(err) => {
            return ProxyTestResult {
                ok: false,
                latency_ms: 0,
                target,
                proxy_used,
                message: err.to_string(),
            };
        }
    };

    let start = Instant::now();
    match client
        .get(&target)
        .header("User-Agent", "fngdrivesync/1.0")
        .send()
        .await
    {
        Ok(resp) => {
            let latency_ms = start.elapsed().as_millis() as u64;
            let status = resp.status();
            if status.is_success() || status.is_redirection() {
                ProxyTestResult {
                    ok: true,
                    latency_ms,
                    target,
                    proxy_used,
                    message: format!("连接成功（HTTP {}，延迟 {} ms）", status.as_u16(), latency_ms),
                }
            } else {
                ProxyTestResult {
                    ok: false,
                    latency_ms,
                    target,
                    proxy_used,
                    message: format!("收到异常状态码 HTTP {}", status.as_u16()),
                }
            }
        }
        Err(err) => ProxyTestResult {
            ok: false,
            latency_ms: start.elapsed().as_millis() as u64,
            target,
            proxy_used,
            message: format!("连接 Google API 失败：{}", format_error_chain(&err)),
        },
    }
}

fn format_error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![err.to_string()];
    let mut cur = err.source();
    while let Some(src) = cur {
        let s = src.to_string();
        if !parts.last().map(|p| p == &s).unwrap_or(false) {
            parts.push(s);
        }
        cur = src.source();
    }
    parts.join(" -> ")
}

pub fn build_oauth_url(client_id: &str, state: &str) -> Result<String> {
    build_oauth_url_with_redirect(client_id, state, OAUTH_REDIRECT_URI)
}

pub fn build_oauth_url_with_redirect(
    client_id: &str,
    state: &str,
    redirect_uri: &str,
) -> Result<String> {
    let cid = client_id.trim();
    if cid.is_empty() {
        bail!("请先填写 Google OAuth Client ID");
    }
    let redir = if redirect_uri.trim().is_empty() {
        OAUTH_REDIRECT_URI
    } else {
        redirect_uri.trim()
    };
    let mut u = url::Url::parse("https://accounts.google.com/o/oauth2/v2/auth")?;
    {
        let mut pairs = u.query_pairs_mut();
        pairs.append_pair("client_id", cid);
        pairs.append_pair("redirect_uri", redir);
        pairs.append_pair("response_type", "code");
        pairs.append_pair("scope", OAUTH_SCOPE);
        pairs.append_pair("access_type", "offline");
        pairs.append_pair("prompt", "consent");
        if !state.is_empty() {
            pairs.append_pair("state", state);
        }
    }
    Ok(u.to_string())
}

pub fn extract_auth_code(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("请粘贴授权回调链接或授权码 (code)");
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let u = url::Url::parse(trimmed).context("无法解析回调链接，请确认粘贴了完整 URL")?;
        for (k, v) in u.query_pairs() {
            if k == "error" && !v.is_empty() {
                bail!("Google 授权返回错误：{v}");
            }
        }
        for (k, v) in u.query_pairs() {
            if k == "code" && !v.trim().is_empty() {
                return Ok(v.trim().to_string());
            }
        }
        bail!("回调链接中未找到 code 参数，请确认复制了完整地址栏内容");
    }
    if trimmed.contains("code=") {
        let query = trimmed.trim_start_matches('?');
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            if k == "code" && !v.trim().is_empty() {
                return Ok(v.trim().to_string());
            }
        }
    }
    Ok(trimmed.to_string())
}

pub async fn exchange_oauth_code(
    proxy_cfg: &ProxyConfig,
    client_id: &str,
    client_secret: &str,
    raw_input: &str,
) -> Result<(String, String)> {
    exchange_oauth_code_with_redirect(
        proxy_cfg,
        client_id,
        client_secret,
        raw_input,
        OAUTH_REDIRECT_URI,
    )
    .await
}

pub async fn exchange_oauth_code_with_redirect(
    proxy_cfg: &ProxyConfig,
    client_id: &str,
    client_secret: &str,
    raw_input: &str,
    redirect_uri: &str,
) -> Result<(String, String)> {
    let code = extract_auth_code(raw_input)?;
    let cid = client_id.trim();
    let csec = client_secret.trim();
    if cid.is_empty() || csec.is_empty() {
        bail!("Client ID 与 Client Secret 不能为空");
    }
    let redir = if redirect_uri.trim().is_empty() {
        OAUTH_REDIRECT_URI
    } else {
        redirect_uri.trim()
    };

    let client = build_http_client(proxy_cfg, 20)?;
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("code", &code)
        .append_pair("client_id", cid)
        .append_pair("client_secret", csec)
        .append_pair("redirect_uri", redir)
        .append_pair("grant_type", "authorization_code")
        .finish();

    let resp = client
        .post("https://oauth2.googleapis.com/token")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .context("请求 Google 令牌接口失败（请检查网络/代理配置）")?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();

    #[derive(Deserialize)]
    struct TokenResp {
        #[serde(default)]
        access_token: String,
        #[serde(default)]
        token_type: String,
        #[serde(default)]
        refresh_token: String,
        #[serde(default)]
        expires_in: i64,
        #[serde(default)]
        error: String,
        #[serde(default)]
        error_description: String,
    }

    let tok: TokenResp = serde_json::from_str(&text)
        .with_context(|| format!("解析 Google 令牌响应失败（HTTP {}）", status.as_u16()))?;

    if !status.is_success() || !tok.error.is_empty() {
        let msg = if !tok.error_description.is_empty() {
            tok.error_description
        } else if !tok.error.is_empty() {
            tok.error
        } else {
            format!("HTTP {}", status.as_u16())
        };
        bail!("Google 拒绝换取令牌：{msg}");
    }
    if tok.refresh_token.is_empty() {
        bail!("Google 未返回 refresh_token，请在授权页勾选完整权限或在 Google 账号安全页移除旧授权后重试");
    }

    let expiry = (Utc::now() + Duration::seconds(tok.expires_in.max(60))).to_rfc3339();
    let token_type = if tok.token_type.is_empty() {
        "Bearer".to_string()
    } else {
        tok.token_type
    };

    #[derive(Serialize)]
    struct RcloneToken {
        access_token: String,
        token_type: String,
        refresh_token: String,
        expiry: String,
    }
    let token_json = serde_json::to_string(&RcloneToken {
        access_token: tok.access_token.clone(),
        token_type,
        refresh_token: tok.refresh_token,
        expiry,
    })?;

    let email = fetch_user_email(&client, &tok.access_token).await;
    Ok((token_json, email))
}

async fn fetch_user_email(client: &reqwest::Client, access_token: &str) -> String {
    let Ok(resp) = client
        .get("https://www.googleapis.com/drive/v3/about?fields=user(emailAddress)")
        .bearer_auth(access_token)
        .send()
        .await
    else {
        return String::new();
    };
    if !resp.status().is_success() {
        return String::new();
    }
    #[derive(Deserialize)]
    struct AboutUser {
        user: Option<UserEmail>,
    }
    #[derive(Deserialize)]
    struct UserEmail {
        #[serde(rename = "emailAddress", default)]
        email_address: String,
    }
    resp.json::<AboutUser>()
        .await
        .ok()
        .and_then(|a| a.user)
        .map(|u| u.email_address)
        .unwrap_or_default()
}

pub async fn fetch_user_email_from_token(proxy_cfg: &ProxyConfig, token_json: &str) -> String {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(token_json) else {
        return String::new();
    };
    let Some(access_token) = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        return String::new();
    };
    let Ok(client) = build_http_client(proxy_cfg, 12) else {
        return String::new();
    };
    fetch_user_email(&client, access_token).await
}

pub fn validate_rclone_token_json(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("请粘贴 rclone Token JSON");
    }
    let val: serde_json::Value =
        serde_json::from_str(trimmed).context("Token 不是合法的 JSON 格式")?;
    let Some(obj) = val.as_object() else {
        bail!("Token 必须为 JSON 对象");
    };
    if !obj.contains_key("access_token") {
        bail!("Token JSON 缺少 access_token 字段");
    }
    if !obj.contains_key("refresh_token") {
        bail!("Token JSON 缺少 refresh_token 字段（后台持续同步必须包含 refresh_token）");
    }
    Ok(serde_json::to_string(&val)?)
}

pub fn validate_service_account_json(raw: &str) -> Result<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("请粘贴 Service Account JSON 内容");
    }
    let val: serde_json::Value =
        serde_json::from_str(trimmed).context("Service Account 内容不是合法的 JSON 格式")?;
    let Some(obj) = val.as_object() else {
        bail!("Service Account 必须为 JSON 对象");
    };
    let client_email = obj
        .get("client_email")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if client_email.is_empty() || !obj.contains_key("private_key") {
        bail!("JSON 中缺少 client_email 或 private_key 字段，请确认导入的是 Google Service Account 密钥文件");
    }
    Ok((serde_json::to_string_pretty(&val)?, client_email))
}

fn summarize_err(stderr: &str) -> String {
    stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("未知错误，请检查网络代理或授权状态")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_code_extraction_handles_url_query_and_raw_code() {
        let full = "http://127.0.0.1:53682/?state=abc&code=4%2F0AfJohTestCode123&scope=https://www.googleapis.com/auth/drive";
        assert_eq!(extract_auth_code(full).unwrap(), "4/0AfJohTestCode123");
        assert_eq!(extract_auth_code("4/0BareCode").unwrap(), "4/0BareCode");
        assert!(extract_auth_code("http://127.0.0.1:53682/?error=access_denied").is_err());
    }

    #[test]
    fn rclone_token_validation_requires_refresh_token() {
        assert!(validate_rclone_token_json(r#"{"access_token":"a"}"#).is_err());
        assert!(validate_rclone_token_json(r#"{"access_token":"a","refresh_token":"r"}"#).is_ok());
    }

    #[test]
    fn proxy_masking_never_leaks_password() {
        let p = ProxyConfig {
            enabled: true,
            scheme: "socks5h".into(),
            host: "192.168.1.2".into(),
            port: 1080,
            username: "alice".into(),
            password: "super-secret-password".into(),
            no_proxy: "localhost".into(),
        };
        let masked = p.masked_url();
        assert!(!masked.contains("super-secret-password"));
        assert!(masked.contains("alice:***@192.168.1.2:1080"));
    }
}

