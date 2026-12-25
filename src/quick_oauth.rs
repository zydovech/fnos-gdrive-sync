use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, watch};
use tracing::{info, warn};

use crate::models::{RemoteAccount, RemoteAccountView};
use crate::rclone::{
    RcloneClient, apply_proxy_env, fetch_user_email_from_token, validate_rclone_token_json,
};
use crate::store::{Store, new_short_id};
use crate::syncer::SyncManager;

const SESSION_TTL: Duration = Duration::from_secs(600);

#[derive(Debug, Clone)]
pub enum QuickAuthOutcome {
    Pending,
    Completed(RemoteAccountView),
    Failed(String),
}

struct QuickOAuthSession {
    id: String,
    state: String,
    local_base: String,
    pid: Option<u32>,
    created_at: Instant,
    result_rx: watch::Receiver<QuickAuthOutcome>,
}

pub struct QuickOAuthStart {
    pub session_id: String,
    pub auth_url: String,
}

pub struct QuickOAuthManager {
    rclone_bin: String,
    store: Arc<Store>,
    rclone: RcloneClient,
    syncer: Arc<SyncManager>,
    active: Mutex<Option<QuickOAuthSession>>,
}

impl QuickOAuthManager {
    pub fn new(
        rclone_bin: String,
        store: Arc<Store>,
        rclone: RcloneClient,
        syncer: Arc<SyncManager>,
    ) -> Arc<Self> {
        Arc::new(Self {
            rclone_bin,
            store,
            rclone,
            syncer,
            active: Mutex::new(None),
        })
    }

    pub async fn cancel_active(&self) {
        let mut guard = self.active.lock().await;
        if let Some(prev) = guard.take() {
            terminate_pid(prev.pid).await;
        }
    }

    /// Starts a zero-config Google Drive OAuth session using rclone's built-in Google-verified client.
    pub async fn start_session(&self, display_name: String) -> Result<QuickOAuthStart> {
        let mut guard = self.active.lock().await;
        if let Some(prev) = guard.take() {
            terminate_pid(prev.pid).await;
        }

        let settings = self.store.get_settings();
        let mut cmd = Command::new(&self.rclone_bin);
        cmd.args([
            "authorize",
            "drive",
            "--auth-no-open-browser",
            "--config",
            "/dev/null",
        ]);
        apply_proxy_env(&mut cmd, &settings.proxy);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("启动内置 rclone 快捷授权失败（{}）", self.rclone_bin))?;
        let pid = child.id();

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("无法读取 rclone authorize 标准输出"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow!("无法读取 rclone authorize 日志输出"))?;

        let mut stderr_reader = BufReader::new(stderr);
        let mut stderr_prefix = String::new();
        let mut found: Option<(String, String, String)> = None;

        let wait_link = async {
            let mut line = String::new();
            loop {
                line.clear();
                let n = stderr_reader.read_line(&mut line).await?;
                if n == 0 {
                    break;
                }
                stderr_prefix.push_str(&line);
                if let Some(parsed) = parse_rclone_auth_line(&line) {
                    found = Some(parsed);
                    break;
                }
            }
            Ok::<(), anyhow::Error>(())
        };

        if tokio::time::timeout(Duration::from_secs(8), wait_link)
            .await
            .is_err()
        {
            let _ = child.kill().await;
            bail!("启动快捷授权超时，请检查本地 53682 端口是否被其他程序占用");
        }

        let Some((local_auth_url, local_base, state)) = found else {
            let _ = child.kill().await;
            let detail = stderr_prefix.trim();
            if detail.contains("address already in use") {
                bail!("NAS 本机 53682 端口已被占用，请稍后重试或关闭占用该端口的进程");
            }
            bail!(
                "未能获取快捷授权链接：{}",
                if detail.is_empty() {
                    "rclone authorize 提前退出"
                } else {
                    detail
                }
            );
        };

        // Query rclone's loopback /auth?state=... directly (no proxy, no redirect) to obtain
        // the real https://accounts.google.com/o/oauth2/auth?... URL for the user's browser.
        let loopback_client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(6))
            .build()
            .context("初始化本地回环客户端失败")?;

        let redir_resp = loopback_client
            .get(&local_auth_url)
            .send()
            .await
            .context("连接内置授权监听端口失败")?;

        let auth_url = redir_resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|u| u.starts_with("https://accounts.google.com/"))
            .map(ToString::to_string)
            .ok_or_else(|| {
                anyhow!(
                    "未能获取 Google 授权跳转地址（HTTP {}）",
                    redir_resp.status().as_u16()
                )
            })?;

        let session_id = new_short_id();
        let (result_tx, result_rx) = watch::channel(QuickAuthOutcome::Pending);

        let store = Arc::clone(&self.store);
        let rclone = self.rclone.clone();
        let syncer = Arc::clone(&self.syncer);
        let disp_name = display_name.trim().to_string();
        let sess_id_log = session_id.clone();

        tokio::spawn(async move {
            let outcome = tokio::time::timeout(SESSION_TTL, async move {
                let mut stdout_buf = String::new();
                let mut stderr_tail = String::new();
                let mut stdout_reader = stdout;
                let (out_res, err_res, status_res) = tokio::join!(
                    stdout_reader.read_to_string(&mut stdout_buf),
                    stderr_reader.read_to_string(&mut stderr_tail),
                    child.wait()
                );
                let _ = out_res;
                let _ = err_res;
                let full_stderr = format!("{stderr_prefix}{stderr_tail}");

                match status_res {
                    Ok(exit_st) if exit_st.success() => {
                        let Some(raw_token) =
                            extract_rclone_authorize_token(&stdout_buf, &full_stderr)
                        else {
                            return QuickAuthOutcome::Failed(
                                "Google 授权完成但未能解析到令牌，请重试".to_string(),
                            );
                        };
                        let token_json = match validate_rclone_token_json(&raw_token) {
                            Ok(t) => t,
                            Err(e) => return QuickAuthOutcome::Failed(e.to_string()),
                        };

                        let settings_now = store.get_settings();
                        let email =
                            fetch_user_email_from_token(&settings_now.proxy, &token_json).await;
                        let final_name = if !disp_name.is_empty() {
                            disp_name
                        } else if !email.is_empty() {
                            email.clone()
                        } else {
                            "Google Drive".to_string()
                        };

                        let now = Utc::now();
                        let saved = match store.save_account(RemoteAccount {
                            id: String::new(),
                            remote_name: String::new(),
                            display_name: final_name,
                            auth_type: "rclone_oauth".to_string(),
                            client_id: String::new(),
                            client_secret: String::new(),
                            token_json,
                            service_account_file: String::new(),
                            root_folder_id: String::new(),
                            team_drive: String::new(),
                            email: email.clone(),
                            quota: None,
                            created_at: now,
                            updated_at: now,
                        }) {
                            Ok(a) => a,
                            Err(e) => {
                                return QuickAuthOutcome::Failed(format!("保存账号失败：{e}"));
                            }
                        };

                        if let Ok(q) = rclone
                            .about(store.rclone_conf(), &settings_now.proxy, &saved.remote_name)
                            .await
                        {
                            let _ = store.update_account_quota(&saved.id, Some(q), None);
                        }
                        syncer.broadcast_state_changed("accounts");
                        let view = store
                            .get_account(&saved.id)
                            .unwrap_or(saved)
                            .to_view();
                        info!(
                            session = %sess_id_log,
                            account = %view.display_name,
                            "Quick Google OAuth login completed"
                        );
                        QuickAuthOutcome::Completed(view)
                    }
                    Ok(_) => {
                        let msg = friendly_rclone_auth_error(&full_stderr);
                        warn!(session = %sess_id_log, err = %msg, "Quick Google OAuth failed");
                        QuickAuthOutcome::Failed(msg)
                    }
                    Err(e) => QuickAuthOutcome::Failed(format!("等待授权进程失败：{e}")),
                }
            })
            .await;

            match outcome {
                Ok(final_res) => {
                    let _ = result_tx.send(final_res);
                }
                Err(_) => {
                    terminate_pid(pid).await;
                    let _ = result_tx.send(QuickAuthOutcome::Failed(
                        "授权会话已超时（超过 10 分钟），请重新点击授权登录".to_string(),
                    ));
                }
            }
        });

        *guard = Some(QuickOAuthSession {
            id: session_id.clone(),
            state,
            local_base,
            pid,
            created_at: Instant::now(),
            result_rx,
        });

        Ok(QuickOAuthStart {
            session_id,
            auth_url,
        })
    }

    /// Forwards the user-pasted callback URL (or code) into the active local `rclone authorize`
    /// listener and awaits the verified Google Drive account.
    pub async fn complete_session(
        &self,
        session_id: &str,
        raw_input: &str,
    ) -> Result<RemoteAccountView> {
        let (code, pasted_state) = extract_code_and_state(raw_input)?;

        let (local_base, expected_state, mut rx) = {
            let guard = self.active.lock().await;
            let Some(sess) = guard.as_ref() else {
                bail!("当前没有进行中的授权会话，请先点击「使用 Google 账号授权登录」");
            };
            if sess.id != session_id.trim() || sess.created_at.elapsed() >= SESSION_TTL {
                bail!("授权会话已过期，请重新点击「使用 Google 账号授权登录」");
            }
            match sess.result_rx.borrow().clone() {
                QuickAuthOutcome::Completed(view) => return Ok(view),
                QuickAuthOutcome::Failed(msg) => bail!(msg),
                QuickAuthOutcome::Pending => {}
            }
            (
                sess.local_base.clone(),
                sess.state.clone(),
                sess.result_rx.clone(),
            )
        };

        if let Some(st) = pasted_state {
            if st != expected_state {
                bail!("该链接属于之前的授权会话，请复制刚刚新打开的 Google 授权页跳转后的链接");
            }
        }

        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("state", &expected_state)
            .append_pair("code", &code)
            .finish();
        let forward_url = format!("{local_base}/?{query}");

        let loopback_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .context("初始化本地回环客户端失败")?;

        // Forward the code to local rclone authorize listener.
        let _ = loopback_client
            .get(&forward_url)
            .send()
            .await
            .context("向内置授权服务提交授权码失败，请重试")?;

        // Wait up to 25 seconds for rclone to exchange the code with Google and return token JSON.
        let wait_outcome = tokio::time::timeout(Duration::from_secs(25), async {
            loop {
                let current = rx.borrow().clone();
                match current {
                    QuickAuthOutcome::Completed(view) => return Ok(view),
                    QuickAuthOutcome::Failed(msg) => bail!(msg),
                    QuickAuthOutcome::Pending => {
                        if rx.changed().await.is_err() {
                            bail!("授权进程已意外结束，请重试");
                        }
                    }
                }
            }
        })
        .await;

        match wait_outcome {
            Ok(res) => res,
            Err(_) => bail!("等待 Google 返回授权令牌超时，请检查 NAS 网络或代理是否可访问 googleapis.com"),
        }
    }

    /// Checks whether an active session has already completed (e.g. when browsing NAS directly on localhost).
    pub async fn session_status(&self, session_id: &str) -> serde_json::Value {
        let guard = self.active.lock().await;
        let Some(sess) = guard.as_ref() else {
            return serde_json::json!({ "status": "expired" });
        };
        if sess.id != session_id.trim() || sess.created_at.elapsed() >= SESSION_TTL {
            return serde_json::json!({ "status": "expired" });
        }
        match sess.result_rx.borrow().clone() {
            QuickAuthOutcome::Pending => serde_json::json!({ "status": "pending" }),
            QuickAuthOutcome::Completed(view) => serde_json::json!({
                "status": "completed",
                "account": view
            }),
            QuickAuthOutcome::Failed(msg) => serde_json::json!({
                "status": "failed",
                "error": msg
            }),
        }
    }
}

async fn terminate_pid(pid: Option<u32>) {
    if let Some(p) = pid {
        let _ = kill(Pid::from_raw(p as i32), Signal::SIGTERM);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let _ = kill(Pid::from_raw(p as i32), Signal::SIGKILL);
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

/// Parses `Please go to the following link: http://127.0.0.1:53682/auth?state=...`
/// returning `(full_local_url, "http://127.0.0.1:53682", state)`.
pub fn parse_rclone_auth_line(line: &str) -> Option<(String, String, String)> {
    let idx = line.find("http://127.0.0.1:")?;
    let raw = line[idx..].split_whitespace().next()?.trim();
    let parsed = url::Url::parse(raw).ok()?;
    let port = parsed.port()?;
    let state = parsed
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .filter(|s| !s.is_empty())?;
    let local_base = format!("http://127.0.0.1:{port}");
    Some((raw.to_string(), local_base, state))
}

/// Extracts `(code, optional_state)` from a pasted callback URL, query string, or raw code.
pub fn extract_code_and_state(raw_input: &str) -> Result<(String, Option<String>)> {
    let trimmed = raw_input.trim();
    if trimmed.is_empty() {
        bail!("请粘贴浏览器跳转后的地址栏链接");
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let u = url::Url::parse(trimmed).context("链接格式无法识别，请完整复制浏览器地址栏 URL")?;
        let mut code = None;
        let mut state = None;
        for (k, v) in u.query_pairs() {
            if k == "error" && !v.is_empty() {
                if v == "access_denied" {
                    bail!("你已取消 Google 授权");
                }
                bail!("Google 授权返回错误：{v}");
            }
            if k == "code" && !v.trim().is_empty() {
                code = Some(v.trim().to_string());
            }
            if k == "state" && !v.trim().is_empty() {
                state = Some(v.trim().to_string());
            }
        }
        let code = code.ok_or_else(|| {
            anyhow!("链接中未找到 code 参数，请确认复制了跳转后的完整地址栏链接（包含 ?state=...&code=...）")
        })?;
        return Ok((code, state));
    }

    if trimmed.contains("code=") {
        let query = trimmed.trim_start_matches('?');
        let mut code = None;
        let mut state = None;
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            if k == "code" && !v.trim().is_empty() {
                code = Some(v.trim().to_string());
            }
            if k == "state" && !v.trim().is_empty() {
                state = Some(v.trim().to_string());
            }
        }
        if let Some(c) = code {
            return Ok((c, state));
        }
    }

    Ok((trimmed.to_string(), None))
}

/// Extracts the OAuth JSON token printed by `rclone authorize`.
pub fn extract_rclone_authorize_token(stdout: &str, stderr: &str) -> Option<String> {
    for src in [stdout, stderr] {
        for raw_line in src.lines() {
            let line = raw_line.trim();
            if line.starts_with('{') && line.ends_with('}') && line.contains("\"access_token\"") {
                if serde_json::from_str::<serde_json::Value>(line).is_ok() {
                    return Some(line.to_string());
                }
            }
        }
    }
    None
}

pub fn friendly_rclone_auth_error(stderr: &str) -> String {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("invalid_grant") {
        return "授权码已失效或已被使用，请重新点击「使用 Google 账号授权登录」获取新的授权链接"
            .to_string();
    }
    if lower.contains("timeout")
        || lower.contains("deadline exceeded")
        || lower.contains("dial tcp")
        || lower.contains("connection refused")
        || lower.contains("no such host")
    {
        return "NAS 连接 Google 授权服务器失败，请确认旁路由或「设置 → 网络代理」可连通 Google"
            .to_string();
    }
    if lower.contains("address already in use") {
        return "NAS 本机 53682 端口被占用，请稍后重试".to_string();
    }
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Error:") {
            return format!("Google 授权失败：{}", rest.trim());
        }
    }
    "Google 授权未完成，请重试".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::RuntimeOptions;
    use std::path::Path;

    #[test]
    fn parses_rclone_auth_link_and_token_block() {
        let line = "2026/12/25 01:43:05 NOTICE: Please go to the following link: http://127.0.0.1:53682/auth?state=abc_123-XYZ\n";
        let (full, base, st) = parse_rclone_auth_line(line).unwrap();
        assert_eq!(full, "http://127.0.0.1:53682/auth?state=abc_123-XYZ");
        assert_eq!(base, "http://127.0.0.1:53682");
        assert_eq!(st, "abc_123-XYZ");

        let stdout = "Paste the following into your remote machine --->\n\
{\"access_token\":\"ya29.xxx\",\"token_type\":\"Bearer\",\"refresh_token\":\"1//0g_rt\",\"expiry\":\"2026-12-25T03:00:00Z\"}\n\
<---End paste\n";
        let tok = extract_rclone_authorize_token(stdout, "").unwrap();
        assert!(tok.contains("\"refresh_token\":\"1//0g_rt\""));
    }

    #[test]
    fn extracts_code_state_and_handles_errors() {
        let (code, st) = extract_code_and_state(
            "http://127.0.0.1:53682/?state=st_01&code=4%2F0AbCdEf&scope=https://www.googleapis.com/auth/drive",
        )
        .unwrap();
        assert_eq!(code, "4/0AbCdEf");
        assert_eq!(st.as_deref(), Some("st_01"));

        let err = extract_code_and_state("http://127.0.0.1:53682/?error=access_denied").unwrap_err();
        assert!(err.to_string().contains("取消"));

        assert!(friendly_rclone_auth_error("Error: oauth2: \"invalid_grant\"").contains("失效"));
    }

    #[tokio::test]
    async fn real_rclone_quick_oauth_generates_verified_google_url() {
        let rclone_path = Path::new("./tools/rclone");
        if !rclone_path.exists() {
            return;
        }
        let base = std::env::temp_dir().join(format!("fngdrivesync_qoauth_{}", new_short_id()));
        std::fs::create_dir_all(&base).unwrap();
        let opts = RuntimeOptions {
            data_dir: base.to_string_lossy().to_string(),
            rclone_bin: rclone_path.to_string_lossy().to_string(),
            socket_path: None,
            http_addr: None,
            gateway_prefix: "/app/fngdrivesync".into(),
            accessible_paths: vec![],
            share_paths: vec![],
            dev_mode: true,
        };
        let store = Arc::new(Store::new(&opts).unwrap());
        let rclone = RcloneClient::new(opts.rclone_bin.clone());
        let syncer = SyncManager::new(Arc::clone(&store), rclone.clone());
        let mgr = QuickOAuthManager::new(opts.rclone_bin, store, rclone, syncer);

        let started = mgr.start_session(String::new()).await.unwrap();
        assert!(!started.session_id.is_empty());
        assert!(started.auth_url.starts_with("https://accounts.google.com/o/oauth2/auth?"));
        assert!(started.auth_url.contains("client_id="));
        assert!(started.auth_url.contains("scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fdrive"));

        mgr.cancel_active().await;
        let _ = std::fs::remove_dir_all(&base);
    }
}
