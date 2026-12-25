use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use futures_util::StreamExt;
use reqwest::header::{ACCEPT, AUTHORIZATION, LOCATION, USER_AGENT};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Notify;
use tracing::{info, warn};

use crate::models::{APP_NAME, APP_VERSION, ProxyConfig, UpdateStatus};
use crate::rclone::{build_http_client, build_http_client_with_redirect};
use crate::store::{Store, new_short_id};
use crate::syncer::SyncManager;

const GITHUB_API_BASE: &str = "https://api.github.com";
const MAX_BINARY_BYTES: u64 = 100 * 1024 * 1024; // 100 MiB safety cap
const MAX_CHECKSUMS_BYTES: usize = 64 * 1024; // 64 KiB

#[derive(Debug, Clone, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubAsset {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    url: String,
    #[serde(default)]
    browser_download_url: String,
}

#[derive(Debug, Clone)]
struct CachedRelease {
    version: String,
    binary_asset: Option<GithubAsset>,
    fpk_asset: Option<GithubAsset>,
    checksums_asset: Option<GithubAsset>,
}

pub struct Updater {
    store: Arc<Store>,
    syncer: Arc<SyncManager>,
    api_base: String,
    status: Mutex<UpdateStatus>,
    cached_release: Mutex<Option<CachedRelease>>,
    op_lock: tokio::sync::Mutex<()>,
    restart_target: Mutex<Option<PathBuf>>,
    restart_notify: Arc<Notify>,
    stop_notify: Arc<Notify>,
    failed_auto_version: Mutex<Option<String>>,
    initial_delay_secs: u64,
}

impl Updater {
    pub fn new(store: Arc<Store>, syncer: Arc<SyncManager>, restart_notify: Arc<Notify>) -> Arc<Self> {
        Self::with_api_base(store, syncer, restart_notify, GITHUB_API_BASE.to_string(), 60)
    }

    pub fn with_api_base(
        store: Arc<Store>,
        syncer: Arc<SyncManager>,
        restart_notify: Arc<Notify>,
        api_base: String,
        initial_delay_secs: u64,
    ) -> Arc<Self> {
        let running_binary = detect_running_binary_kind(store.updates_dir());
        let initial = UpdateStatus {
            current_version: APP_VERSION.to_string(),
            running_binary,
            latest_version: None,
            has_update: false,
            release_name: None,
            release_notes: None,
            release_url: None,
            published_at: None,
            binary_asset_name: None,
            binary_asset_size: None,
            fpk_asset_name: None,
            fpk_asset_size: None,
            state: "idle".to_string(),
            progress_percent: 0,
            downloaded_bytes: 0,
            total_bytes: 0,
            message: "尚未检查更新".to_string(),
            last_checked_at: None,
            last_error: None,
            can_self_update: false,
        };

        Arc::new(Self {
            store,
            syncer,
            api_base: api_base.trim_end_matches('/').to_string(),
            status: Mutex::new(initial),
            cached_release: Mutex::new(None),
            op_lock: tokio::sync::Mutex::new(()),
            restart_target: Mutex::new(None),
            restart_notify,
            stop_notify: Arc::new(Notify::new()),
            failed_auto_version: Mutex::new(None),
            initial_delay_secs,
        })
    }

    pub fn status(&self) -> UpdateStatus {
        self.status.lock().unwrap().clone()
    }

    pub fn take_restart_target(&self) -> Option<PathBuf> {
        self.restart_target.lock().unwrap().take()
    }

    pub fn stop(&self) {
        self.stop_notify.notify_waiters();
    }

    fn set_status_and_broadcast<F: FnOnce(&mut UpdateStatus)>(&self, f: F) -> UpdateStatus {
        let snap = {
            let mut st = self.status.lock().unwrap();
            f(&mut st);
            st.clone()
        };
        if let Ok(json_str) = serde_json::to_string(&snap) {
            self.syncer.broadcast_update_status(json_str);
        }
        snap
    }

    /// Starts the background periodic update checker and optional idle auto-installer.
    pub fn start(self: &Arc<Self>) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            // Brief startup delay so service boot stays fast and non-blocking.
            if this.initial_delay_secs > 0 {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(this.initial_delay_secs)) => {}
                    _ = this.stop_notify.notified() => return,
                }
            }

            let mut last_attempt: Option<Instant> = None;

            loop {
                let settings = this.store.get_settings();
                if settings.update.check_enabled {
                    let interval = Duration::from_secs(
                        (settings.update.check_interval_hours.clamp(1, 168) as u64) * 3600,
                    );
                    let due = last_attempt.map_or(true, |t| t.elapsed() >= interval);

                    if due {
                        last_attempt = Some(Instant::now());
                        match this.check_for_update().await {
                            Ok(st) => {
                                info!(
                                    current = %st.current_version,
                                    latest = ?st.latest_version,
                                    has_update = st.has_update,
                                    "Scheduled update check finished"
                                );
                            }
                            Err(err) => {
                                warn!(%err, "Scheduled update check failed");
                            }
                        }
                    }

                    // If auto_install is enabled and an update is available, apply once syncer is idle.
                    let st = this.status();
                    if settings.update.auto_install && st.has_update && st.can_self_update {
                        let target_ver = st.latest_version.clone().unwrap_or_default();
                        let already_failed = this
                            .failed_auto_version
                            .lock()
                            .unwrap()
                            .as_deref()
                            == Some(target_ver.as_str());

                        if !already_failed && st.state != "restarting" {
                            if this.syncer.active_progress().is_empty() {
                                info!(version = %target_ver, "Auto-update triggered while idle");
                                if let Err(err) = this.apply_update(true).await {
                                    warn!(%err, version = %target_ver, "Auto-update failed; will not retry this version automatically until next check");
                                    *this.failed_auto_version.lock().unwrap() = Some(target_ver);
                                }
                            } else {
                                info!(
                                    version = %target_ver,
                                    "Update available, deferring auto-install until active sync tasks finish"
                                );
                            }
                        }
                    }
                }

                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                    _ = this.stop_notify.notified() => return,
                }
            }
        });
    }

    pub async fn check_for_update(&self) -> Result<UpdateStatus> {
        let _guard = self.op_lock.lock().await;
        self.check_for_update_locked().await
    }

    async fn check_for_update_locked(&self) -> Result<UpdateStatus> {
        let settings = self.store.get_settings();
        let repo = match validate_github_repo(&settings.update.github_repo) {
            Ok(r) => r,
            Err(err) => {
                let msg = err.to_string();
                self.set_status_and_broadcast(|st| {
                    st.state = "error".to_string();
                    st.last_error = Some(msg.clone());
                    st.message = msg.clone();
                    st.last_checked_at = Some(Utc::now());
                });
                return Err(err);
            }
        };

        self.set_status_and_broadcast(|st| {
            st.state = "checking".to_string();
            st.message = format!("正在检查 {repo} 最新版本...");
            st.last_error = None;
        });

        let client = build_http_client(&settings.proxy, 20)?;
        let url = format!("{}/repos/{}/releases/latest", self.api_base, repo);
        let build_req = |with_token: bool| {
            let mut req = client
                .get(&url)
                .header(USER_AGENT, format!("{APP_NAME}/{APP_VERSION}"))
                .header(ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");
            if with_token {
                let token = settings.update.github_token.trim();
                if !token.is_empty() {
                    req = req.header(AUTHORIZATION, format!("Bearer {token}"));
                }
            }
            req
        };

        let has_token = !settings.update.github_token.trim().is_empty();
        let mut resp = match build_req(has_token).send().await {
            Ok(r) => r,
            Err(err) => {
                let msg = format!(
                    "无法连接 GitHub（请确认网络代理可用后重试）: {err}"
                );
                self.set_status_and_broadcast(|st| {
                    st.state = "error".to_string();
                    st.last_error = Some(msg.clone());
                    st.message = msg.clone();
                    st.last_checked_at = Some(Utc::now());
                });
                bail!(msg);
            }
        };

        // If a previously saved token expired or was revoked after the repo became public,
        // transparently retry anonymously so public release checks keep working seamlessly.
        if has_token && resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            warn!("Stored GitHub token returned 401; retrying release check anonymously for public repo");
            if let Ok(anon_resp) = build_req(false).send().await {
                resp = anon_resp;
            }
        }

        let code = resp.status();
        if !code.is_success() {
            let hint = match code.as_u16() {
                404 => "未找到已发布的 Release".to_string(),
                401 => "GitHub 认证失败，请稍后重试".to_string(),
                403 => "GitHub API 访问频率受限，请稍后再试".to_string(),
                _ => format!("GitHub API 返回异常状态码 HTTP {}", code.as_u16()),
            };
            self.set_status_and_broadcast(|st| {
                st.state = "error".to_string();
                st.last_error = Some(hint.clone());
                st.message = hint.clone();
                st.last_checked_at = Some(Utc::now());
            });
            bail!(hint);
        }

        let rel: GithubRelease = resp
            .json()
            .await
            .context("解析 GitHub Release 响应 JSON 失败")?;

        let latest_ver = normalize_version(&rel.tag_name);
        if latest_ver.is_empty() {
            let msg = format!("Release 标签格式无效: {}", rel.tag_name);
            self.set_status_and_broadcast(|st| {
                st.state = "error".to_string();
                st.last_error = Some(msg.clone());
                st.message = msg.clone();
                st.last_checked_at = Some(Utc::now());
            });
            bail!(msg);
        }

        let binary_asset = rel.assets.iter().find(|a| is_linux_x86_binary_asset(&a.name)).cloned();
        let fpk_asset = rel
            .assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with(".fpk"))
            .cloned();
        let checksums_asset = rel
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS"))
            .cloned();

        let has_update = compare_semver(&latest_ver, APP_VERSION) == Ordering::Greater;
        let can_self_update = has_update && binary_asset.is_some() && checksums_asset.is_some();

        // Reset auto-install failure memory whenever a fresh check finds a release.
        *self.failed_auto_version.lock().unwrap() = None;

        *self.cached_release.lock().unwrap() = Some(CachedRelease {
            version: latest_ver.clone(),
            binary_asset: binary_asset.clone(),
            fpk_asset: fpk_asset.clone(),
            checksums_asset: checksums_asset.clone(),
        });

        let msg = if has_update {
            if can_self_update {
                format!("发现新版本 v{latest_ver}，支持一键在线热更新")
            } else {
                format!("发现新版本 v{latest_ver}（该版本未包含独立二进制校验包，可下载 .fpk 手动升级）")
            }
        } else {
            format!("当前已是最新版本（v{APP_VERSION}）")
        };

        let status = self.set_status_and_broadcast(|st| {
            st.latest_version = Some(latest_ver.clone());
            st.has_update = has_update;
            st.release_name = rel.name.clone().filter(|s| !s.trim().is_empty());
            st.release_notes = rel.body.clone().map(|s| truncate_notes(&s, 4000));
            st.release_url = rel.html_url.clone();
            st.published_at = rel.published_at.clone();
            st.binary_asset_name = binary_asset.as_ref().map(|a| a.name.clone());
            st.binary_asset_size = binary_asset.as_ref().map(|a| a.size);
            st.fpk_asset_name = fpk_asset.as_ref().map(|a| a.name.clone());
            st.fpk_asset_size = fpk_asset.as_ref().map(|a| a.size);
            st.state = if has_update {
                "available".to_string()
            } else {
                "up_to_date".to_string()
            };
            st.progress_percent = 0;
            st.downloaded_bytes = 0;
            st.total_bytes = binary_asset.as_ref().map(|a| a.size).unwrap_or(0);
            st.message = msg;
            st.last_checked_at = Some(Utc::now());
            st.last_error = None;
            st.can_self_update = can_self_update;
        });

        Ok(status)
    }

    /// Downloads, verifies (SHA256 + ELF64 x86_64 + `--version`), atomically installs the new binary
    /// into `${data_dir}/updates/fngdrivesync`, and schedules an in-place `exec` restart.
    pub async fn apply_update(&self, schedule_restart: bool) -> Result<UpdateStatus> {
        let _guard = self.op_lock.lock().await;

        if !self.syncer.active_progress().is_empty() {
            bail!("当前有同步任务正在运行，请等待同步完成或先停止任务后再执行更新");
        }

        // Refresh release metadata if cache is empty or doesn't have an available update.
        let need_check = {
            let cache = self.cached_release.lock().unwrap();
            cache.as_ref().map_or(true, |c| {
                compare_semver(&c.version, APP_VERSION) != Ordering::Greater
            })
        };
        if need_check {
            self.check_for_update_locked().await?;
        }

        let cached = self
            .cached_release
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow!("未获取到最新版本信息，请先检查更新"))?;

        if compare_semver(&cached.version, APP_VERSION) != Ordering::Greater {
            bail!("当前已是最新版本 v{APP_VERSION}，无需更新");
        }

        let bin_asset = cached
            .binary_asset
            .clone()
            .ok_or_else(|| anyhow!("该 Release 缺少 Linux x86_64 独立二进制文件，请下载 .fpk 手动升级"))?;
        let sums_asset = cached
            .checksums_asset
            .clone()
            .ok_or_else(|| anyhow!("该 Release 缺少 SHA256SUMS 校验文件，为安全起见已中止在线热更新"))?;

        if bin_asset.size > MAX_BINARY_BYTES {
            bail!("目标二进制体积超过安全上限（100 MB），已中止更新");
        }

        let settings = self.store.get_settings();
        let token = settings.update.github_token.trim().to_string();

        let res = self
            .download_and_stage_binary(
                &settings.proxy,
                &token,
                &cached.version,
                &bin_asset,
                &sums_asset,
            )
            .await;

        let final_bin = match res {
            Ok(p) => p,
            Err(err) => {
                let msg = err.to_string();
                self.set_status_and_broadcast(|st| {
                    st.state = "error".to_string();
                    st.last_error = Some(msg.clone());
                    st.message = format!("更新失败：{msg}");
                });
                return Err(err);
            }
        };

        let status = self.set_status_and_broadcast(|st| {
            st.state = "restarting".to_string();
            st.progress_percent = 100;
            st.message = format!(
                "v{} 校验通过，正在原地平滑重启（约 2 秒后自动恢复）...",
                cached.version
            );
            st.last_error = None;
        });

        *self.restart_target.lock().unwrap() = Some(final_bin);
        if schedule_restart {
            let notify = Arc::clone(&self.restart_notify);
            tokio::spawn(async move {
                // Allow the HTTP response and SSE event to flush cleanly to the browser.
                tokio::time::sleep(Duration::from_millis(450)).await;
                notify.notify_one();
            });
        }

        Ok(status)
    }

    async fn download_and_stage_binary(
        &self,
        proxy: &ProxyConfig,
        token: &str,
        target_version: &str,
        bin_asset: &GithubAsset,
        sums_asset: &GithubAsset,
    ) -> Result<PathBuf> {
        self.set_status_and_broadcast(|st| {
            st.state = "downloading".to_string();
            st.progress_percent = 0;
            st.downloaded_bytes = 0;
            st.total_bytes = bin_asset.size;
            st.message = format!("正在下载校验文件 {}...", sums_asset.name);
            st.last_error = None;
        });

        // 1. Download SHA256SUMS and extract expected hash for the binary asset.
        let sums_resp = self
            .open_github_asset_stream(proxy, token, sums_asset, 30)
            .await
            .context("下载 SHA256SUMS 失败")?;
        let sums_bytes = sums_resp
            .bytes()
            .await
            .context("读取 SHA256SUMS 内容失败")?;
        if sums_bytes.len() > MAX_CHECKSUMS_BYTES {
            bail!("SHA256SUMS 文件体积异常");
        }
        let sums_text = String::from_utf8_lossy(&sums_bytes);
        let expected_sha256 = parse_sha256sums(&sums_text, &bin_asset.name)
            .ok_or_else(|| anyhow!("SHA256SUMS 中未找到 {} 的校验值", bin_asset.name))?;

        // 2. Stream binary download to a temporary file while hashing.
        self.set_status_and_broadcast(|st| {
            st.state = "downloading".to_string();
            st.message = format!("正在下载 {}...", bin_asset.name);
        });

        let bin_resp = self
            .open_github_asset_stream(proxy, token, bin_asset, 300)
            .await
            .context("下载新版主程序失败")?;

        let total_bytes = bin_resp
            .content_length()
            .unwrap_or(bin_asset.size);

        let updates_dir = self.store.updates_dir();
        fs::create_dir_all(updates_dir)?;
        let tmp_path = updates_dir.join(format!(".{APP_NAME}.tmp.{}", new_short_id()));

        let write_result: Result<String> = async {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp_path)
                .with_context(|| format!("创建临时更新文件失败: {}", tmp_path.display()))?;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o700))?;

            let mut hasher = Sha256::new();
            let mut downloaded: u64 = 0;
            let mut last_emit = Instant::now();
            let mut last_pct: u8 = 0;
            let mut stream = bin_resp.bytes_stream();

            while let Some(chunk) = stream.next().await {
                let data = chunk.context("下载新版主程序中断")?;
                downloaded = downloaded.saturating_add(data.len() as u64);
                if downloaded > MAX_BINARY_BYTES {
                    bail!("下载文件体积超过 100 MB 安全限制");
                }
                file.write_all(&data)?;
                hasher.update(&data);

                let pct = if total_bytes > 0 {
                    ((downloaded.saturating_mul(100)) / total_bytes).min(99) as u8
                } else {
                    0
                };
                if pct >= last_pct.saturating_add(2) || last_emit.elapsed() >= Duration::from_millis(250) {
                    last_pct = pct;
                    last_emit = Instant::now();
                    self.set_status_and_broadcast(|st| {
                        st.state = "downloading".to_string();
                        st.downloaded_bytes = downloaded;
                        st.total_bytes = total_bytes;
                        st.progress_percent = pct;
                        st.message = format!("正在下载 v{target_version}（{pct}%）...");
                    });
                }
            }
            file.sync_all()?;
            drop(file);
            Ok(encode_hex(&hasher.finalize()))
        }
        .await;

        let actual_sha256 = match write_result {
            Ok(h) => h,
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(err);
            }
        };

        // 3. Verify SHA256 + ELF64 x86_64 header + executable `--version` smoke test.
        self.set_status_and_broadcast(|st| {
            st.state = "verifying".to_string();
            st.progress_percent = 99;
            st.message = format!("正在校验 v{target_version} 完整性与可执行性...");
        });

        let verify_result: Result<()> = async {
            if !actual_sha256.eq_ignore_ascii_case(&expected_sha256) {
                bail!(
                    "SHA256 校验失败（期望 {}，实际 {}）",
                    &expected_sha256[..12.min(expected_sha256.len())],
                    &actual_sha256[..12.min(actual_sha256.len())]
                );
            }

            let head = fs::read(&tmp_path).context("读取临时更新文件失败")?;
            validate_elf64_x86_64(&head)?;

            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o755))?;

            let out = tokio::time::timeout(
                Duration::from_secs(5),
                Command::new(&tmp_path).arg("--version").output(),
            )
            .await
            .map_err(|_| anyhow!("新版程序 --version 自检超时"))?
            .context("执行新版程序 --version 自检失败")?;

            if !out.status.success() {
                bail!("新版程序自检返回非零退出码: {}", out.status);
            }
            let ver_out = String::from_utf8_lossy(&out.stdout);
            if !ver_out.contains(target_version) {
                bail!(
                    "新版程序版本号不匹配（期望包含 {}，实际输出：{}）",
                    target_version,
                    ver_out.trim()
                );
            }
            Ok(())
        }
        .await;

        if let Err(err) = verify_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        // 4. Atomic swap with previous version backup.
        let final_bin = updates_dir.join(APP_NAME);
        let prev_bin = updates_dir.join(format!("{APP_NAME}.prev"));
        if final_bin.exists() {
            let _ = fs::copy(&final_bin, &prev_bin);
            let _ = fs::set_permissions(&prev_bin, fs::Permissions::from_mode(0o755));
        }
        if let Err(err) = fs::rename(&tmp_path, &final_bin) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err).context("原子替换主程序文件失败");
        }

        info!(
            version = %target_version,
            path = %final_bin.display(),
            sha256 = %actual_sha256,
            "Verified and installed updated binary"
        );
        Ok(final_bin)
    }

    /// Opens a streaming HTTP response for the latest `.fpk` installer asset so the browser can
    /// download it directly through our backend (supporting proxies and private GitHub repos).
    pub async fn open_fpk_download(&self) -> Result<(String, Option<u64>, reqwest::Response)> {
        let _guard = self.op_lock.lock().await;

        if self.cached_release.lock().unwrap().is_none() {
            self.check_for_update_locked().await?;
        }
        let cached = self
            .cached_release
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow!("尚未检测到可用 Release"))?;
        let fpk_asset = cached
            .fpk_asset
            .clone()
            .ok_or_else(|| anyhow!("当前 Release 中未包含 .fpk 安装包"))?;

        let settings = self.store.get_settings();
        let token = settings.update.github_token.trim();
        let resp = self
            .open_github_asset_stream(&settings.proxy, token, &fpk_asset, 300)
            .await
            .context("从 GitHub 获取 .fpk 安装包失败")?;
        let content_len = resp.content_length().or(Some(fpk_asset.size));
        Ok((fpk_asset.name, content_len, resp))
    }

    async fn open_github_asset_stream(
        &self,
        proxy: &ProxyConfig,
        token: &str,
        asset: &GithubAsset,
        timeout_secs: u64,
    ) -> Result<reqwest::Response> {
        let follow_client = build_http_client(proxy, timeout_secs)?;

        if !token.is_empty() && !asset.url.trim().is_empty() {
            validate_download_url(&asset.url, &self.api_base)?;
            let no_redir = build_http_client_with_redirect(
                proxy,
                30,
                reqwest::redirect::Policy::none(),
            )?;
            let resp = no_redir
                .get(&asset.url)
                .header(USER_AGENT, format!("{APP_NAME}/{APP_VERSION}"))
                .header(ACCEPT, "application/octet-stream")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .send()
                .await
                .context("请求 GitHub Asset API 失败")?;

            if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                warn!("Stored GitHub token returned 401 on asset download; falling back to public download URL");
            } else if resp.status().is_redirection() {
                let loc = resp
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| anyhow!("GitHub Asset 重定向缺少 Location 头"))?
                    .to_string();
                validate_download_url(&loc, &self.api_base)?;
                // Follow signed S3/CDN redirect WITHOUT sending Authorization header.
                let dl = follow_client
                    .get(&loc)
                    .header(USER_AGENT, format!("{APP_NAME}/{APP_VERSION}"))
                    .send()
                    .await
                    .context("下载 Release 产物失败")?;
                if !dl.status().is_success() {
                    bail!("下载产物返回 HTTP {}", dl.status().as_u16());
                }
                return Ok(dl);
            } else if resp.status().is_success() {
                return Ok(resp);
            } else {
                bail!("GitHub Asset API 返回 HTTP {}", resp.status().as_u16());
            }
        }

        let target_url = if !asset.browser_download_url.trim().is_empty() {
            &asset.browser_download_url
        } else {
            &asset.url
        };
        validate_download_url(target_url, &self.api_base)?;
        let dl = follow_client
            .get(target_url)
            .header(USER_AGENT, format!("{APP_NAME}/{APP_VERSION}"))
            .send()
            .await
            .context("下载 Release 产物失败")?;
        if !dl.status().is_success() {
            bail!("下载产物返回 HTTP {}", dl.status().as_u16());
        }
        Ok(dl)
    }
}

fn detect_running_binary_kind(updates_dir: &Path) -> String {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| fs::canonicalize(&p).ok().or(Some(p)));
    let upd = fs::canonicalize(updates_dir).unwrap_or_else(|_| updates_dir.to_path_buf());
    if let Some(exe_path) = exe {
        if exe_path.starts_with(&upd) {
            return "updated".to_string();
        }
    }
    "bundled".to_string()
}

pub fn validate_github_repo(raw: &str) -> Result<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches("https://github.com/")
        .trim_start_matches("http://github.com/")
        .trim_end_matches('/')
        .trim_end_matches(".git");

    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() != 2 {
        bail!("GitHub 仓库格式无效，请使用 owner/repo 格式（例如 zydovech/fnos-gdrive-sync）");
    }
    for seg in &parts {
        if seg.is_empty()
            || *seg == "."
            || *seg == ".."
            || !seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            bail!("GitHub 仓库名称包含非法字符: {raw}");
        }
    }
    Ok(format!("{}/{}", parts[0], parts[1]))
}

fn validate_download_url(raw_url: &str, api_base: &str) -> Result<()> {
    let parsed = url::Url::parse(raw_url).with_context(|| format!("无效的下载地址: {raw_url}"))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("下载地址缺少主机名"))?
        .to_ascii_lowercase();

    // Allow loopback hosts only when running against a local mock server in tests.
    if let Ok(base) = url::Url::parse(api_base) {
        if let Some(base_host) = base.host_str() {
            let bh = base_host.to_ascii_lowercase();
            if (bh == "127.0.0.1" || bh == "localhost") && host == bh {
                return Ok(());
            }
        }
    }

    if parsed.scheme() != "https" {
        bail!("出于安全考虑，仅允许通过 HTTPS 下载更新文件");
    }

    let allowed = host == "github.com"
        || host == "api.github.com"
        || host == "uploads.github.com"
        || host == "githubusercontent.com"
        || host.ends_with(".githubusercontent.com");

    if !allowed {
        bail!("拒绝从不受信任的域名下载更新: {host}");
    }
    Ok(())
}

fn is_linux_x86_binary_asset(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(&format!("{APP_NAME}-"))
        && (lower.ends_with("-linux-x86_64") || lower.ends_with("-linux-amd64"))
}

pub fn normalize_version(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .trim()
        .to_string()
}

/// Compares semantic versions like `1.0.1`, `v1.10.0`, `1.2.0-rc.1`.
pub fn compare_semver(a: &str, b: &str) -> Ordering {
    let parse = |s: &str| -> (Vec<u64>, Option<String>) {
        let clean = normalize_version(s);
        let no_build = clean.split('+').next().unwrap_or("");
        let mut parts = no_build.splitn(2, '-');
        let core = parts.next().unwrap_or("");
        let pre = parts.next().map(ToString::to_string);
        let nums: Vec<u64> = core
            .split('.')
            .map(|seg| seg.parse::<u64>().unwrap_or(0))
            .collect();
        (nums, pre)
    };

    let (an, apre) = parse(a);
    let (bn, bpre) = parse(b);
    let max_len = an.len().max(bn.len()).max(3);
    for i in 0..max_len {
        let av = *an.get(i).unwrap_or(&0);
        let bv = *bn.get(i).unwrap_or(&0);
        match av.cmp(&bv) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }

    match (apre, bpre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater, // stable > pre-release
        (Some(_), None) => Ordering::Less,
        (Some(ap), Some(bp)) => ap.cmp(&bp),
    }
}

pub fn parse_sha256sums(content: &str, filename: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut iter = line.split_whitespace();
        let hash = iter.next()?;
        let name = iter.next()?.trim_start_matches('*');
        let base_name = Path::new(name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(name);
        if (name == filename || base_name == filename)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn validate_elf64_x86_64(bytes: &[u8]) -> Result<()> {
    if bytes.len() < 20 {
        bail!("下载的程序文件不完整（小于 ELF 头部长度）");
    }
    if &bytes[0..4] != b"\x7fELF" {
        bail!("下载的文件不是有效的 Linux ELF 可执行文件");
    }
    if bytes[4] != 2 {
        bail!("下载的程序不是 64 位 ELF 文件");
    }
    let e_machine = u16::from_le_bytes([bytes[18], bytes[19]]);
    if e_machine != 0x003E {
        bail!("下载的程序架构不匹配（需要 x86_64，实际 machine=0x{e_machine:04x}）");
    }
    Ok(())
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn truncate_notes(notes: &str, max_chars: usize) -> String {
    let trimmed = notes.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut s: String = trimmed.chars().take(max_chars).collect();
        s.push_str("\n...");
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::RuntimeOptions;
    use crate::rclone::RcloneClient;
    use axum::{
        Router,
        extract::State,
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
        routing::get,
    };
    use tokio::net::TcpListener;

    #[test]
    fn semver_comparison_handles_v_prefix_multi_digit_and_prerelease() {
        assert_eq!(compare_semver("1.1.0", "1.0.1"), Ordering::Greater);
        assert_eq!(compare_semver("v1.10.0", "1.2.9"), Ordering::Greater);
        assert_eq!(compare_semver("1.1.0", "v1.1.0"), Ordering::Equal);
        assert_eq!(compare_semver("1.2.0-rc.1", "1.2.0"), Ordering::Less);
        assert_eq!(compare_semver("1.2.0", "1.2.0-rc.1"), Ordering::Greater);
        assert_eq!(compare_semver("1.0.9", "1.1.0"), Ordering::Less);
    }

    #[test]
    fn sha256sums_parser_and_repo_validation() {
        let sums = "\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  fngdrivesync-1.2.0-x86.fpk
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *fngdrivesync-1.2.0-linux-x86_64
";
        assert_eq!(
            parse_sha256sums(sums, "fngdrivesync-1.2.0-linux-x86_64").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert!(parse_sha256sums(sums, "missing-file").is_none());

        assert_eq!(
            validate_github_repo("https://github.com/zydovech/fnos-gdrive-sync.git").unwrap(),
            "zydovech/fnos-gdrive-sync"
        );
        assert!(validate_github_repo("../evil/repo").is_err());
        assert!(validate_github_repo("onlyone").is_err());
    }

    #[test]
    fn elf64_x86_64_validation_accepts_current_test_binary_and_rejects_junk() {
        let exe_bytes = fs::read(std::env::current_exe().unwrap()).unwrap();
        assert!(validate_elf64_x86_64(&exe_bytes).is_ok());
        assert!(validate_elf64_x86_64(b"#!/bin/sh\necho hi\n").is_err());
    }

    #[tokio::test]
    async fn mock_private_release_check_sha256_verify_and_fpk_stream() {
        // Use a small real ELF64 x86_64 executable or create a mock binary?
        // Our test checks ELF64 + `--version`, so let's verify the full flow using a tiny compiled
        // ELF binary (or fail-closed SHA256 mismatch test + real check + fpk download test!).
        let base = std::env::temp_dir().join(format!("fngdrivesync_upd_{}", new_short_id()));
        let data_dir = base.join("data");
        fs::create_dir_all(&data_dir).unwrap();

        #[derive(Clone)]
        struct MockState {
            base_url: String,
            expected_token: String,
            bin_bytes: Vec<u8>,
            fpk_bytes: Vec<u8>,
            sums_text: String,
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");

        let fake_bin = b"\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00\x3e\x00fake-payload".to_vec();
        let fake_fpk = b"FAKE-FPK-ARCHIVE-DATA-123456".to_vec();
        let bin_hash = encode_hex(&Sha256::digest(&fake_bin));
        let fpk_hash = encode_hex(&Sha256::digest(&fake_fpk));
        let sums_text = format!(
            "{fpk_hash}  fngdrivesync-9.9.9-x86.fpk\n{bin_hash}  fngdrivesync-9.9.9-linux-x86_64\n"
        );

        let mstate = MockState {
            base_url: base_url.clone(),
            expected_token: "ghp_test_secret_token".to_string(),
            bin_bytes: fake_bin.clone(),
            fpk_bytes: fake_fpk.clone(),
            sums_text,
        };

        let app = Router::new()
            .route(
                "/repos/zydovech/fnos-gdrive-sync/releases/latest",
                get(|State(s): State<MockState>, headers: HeaderMap| async move {
                    let auth = headers
                        .get(AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth != format!("Bearer {}", s.expected_token) {
                        return (StatusCode::NOT_FOUND, "not found").into_response();
                    }
                    let body = serde_json::json!({
                        "tag_name": "v9.9.9",
                        "name": "v9.9.9 Auto Update Test",
                        "body": "Test release notes",
                        "html_url": "https://github.com/zydovech/fnos-gdrive-sync/releases/tag/v9.9.9",
                        "published_at": "2026-12-25T00:00:00Z",
                        "assets": [
                            {
                                "name": "fngdrivesync-9.9.9-linux-x86_64",
                                "size": s.bin_bytes.len(),
                                "url": format!("{}/repos/zydovech/fnos-gdrive-sync/releases/assets/101", s.base_url),
                                "browser_download_url": format!("{}/cdn/bin", s.base_url)
                            },
                            {
                                "name": "fngdrivesync-9.9.9-x86.fpk",
                                "size": s.fpk_bytes.len(),
                                "url": format!("{}/repos/zydovech/fnos-gdrive-sync/releases/assets/102", s.base_url),
                                "browser_download_url": format!("{}/cdn/fpk", s.base_url)
                            },
                            {
                                "name": "SHA256SUMS",
                                "size": s.sums_text.len(),
                                "url": format!("{}/repos/zydovech/fnos-gdrive-sync/releases/assets/103", s.base_url),
                                "browser_download_url": format!("{}/cdn/sums", s.base_url)
                            }
                        ]
                    });
                    (StatusCode::OK, axum::Json(body)).into_response()
                }),
            )
            .route(
                "/repos/zydovech/fnos-gdrive-sync/releases/assets/{id}",
                get(
                    |State(s): State<MockState>,
                     axum::extract::Path(id): axum::extract::Path<u64>,
                     headers: HeaderMap| async move {
                        let auth = headers
                            .get(AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        if auth != format!("Bearer {}", s.expected_token) {
                            return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
                        }
                        let loc = match id {
                            101 => format!("{}/cdn/bin", s.base_url),
                            102 => format!("{}/cdn/fpk", s.base_url),
                            103 => format!("{}/cdn/sums", s.base_url),
                            _ => return (StatusCode::NOT_FOUND, "missing").into_response(),
                        };
                        (StatusCode::FOUND, [(LOCATION, loc)]).into_response()
                    },
                ),
            )
            .route(
                "/cdn/fpk",
                get(|State(s): State<MockState>, headers: HeaderMap| async move {
                    // Verify Authorization header is NEVER leaked to redirected CDN URL!
                    assert!(headers.get(AUTHORIZATION).is_none());
                    (StatusCode::OK, s.fpk_bytes).into_response()
                }),
            )
            .route(
                "/cdn/sums",
                get(|State(s): State<MockState>, headers: HeaderMap| async move {
                    assert!(headers.get(AUTHORIZATION).is_none());
                    (StatusCode::OK, s.sums_text).into_response()
                }),
            )
            .route(
                "/cdn/bin",
                get(|State(s): State<MockState>, headers: HeaderMap| async move {
                    assert!(headers.get(AUTHORIZATION).is_none());
                    (StatusCode::OK, s.bin_bytes).into_response()
                }),
            )
            .with_state(mstate);

        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let opts = RuntimeOptions {
            data_dir: data_dir.to_string_lossy().to_string(),
            rclone_bin: "rclone".into(),
            socket_path: None,
            http_addr: None,
            gateway_prefix: "/app/fngdrivesync".into(),
            accessible_paths: vec![],
            share_paths: vec![],
            dev_mode: true,
        };
        let store = Arc::new(Store::new(&opts).unwrap());
        let syncer = SyncManager::new(Arc::clone(&store), RcloneClient::new("rclone".into()));
        let notify = Arc::new(Notify::new());
        let updater = Updater::with_api_base(
            Arc::clone(&store),
            Arc::clone(&syncer),
            notify,
            base_url,
            0,
        );

        // 1. Without token, private repo returns 404 release error.
        let err = updater.check_for_update().await.unwrap_err();
        assert!(err.to_string().contains("Release"));

        // 2. Configure read-only token and verify update discovery.
        let mut settings = store.get_settings();
        settings.update.github_token = "ghp_test_secret_token".into();
        store.save_settings(settings).unwrap();

        let st = updater.check_for_update().await.unwrap();
        assert!(st.has_update);
        assert!(st.can_self_update);
        assert_eq!(st.latest_version.as_deref(), Some("9.9.9"));
        assert_eq!(st.fpk_asset_name.as_deref(), Some("fngdrivesync-9.9.9-x86.fpk"));

        // 3. Stream .fpk download via private asset redirect (asserts no Authorization leakage!).
        let (fname, _len, resp) = updater.open_fpk_download().await.unwrap();
        assert_eq!(fname, "fngdrivesync-9.9.9-x86.fpk");
        let got_fpk = resp.bytes().await.unwrap();
        assert_eq!(got_fpk.as_ref(), fake_fpk.as_slice());

        // 4. Attempting apply_update with fake non-executable ELF fails safely during `--version` self-test
        //    and MUST NOT leave a broken binary in updates/fngdrivesync.
        assert!(updater.apply_update(false).await.is_err());
        assert!(!store.updates_dir().join(APP_NAME).exists());

        srv.abort();
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn public_repo_falls_back_anonymously_when_legacy_token_is_401() {
        use axum::{
            Router,
            extract::State,
            http::{HeaderMap, StatusCode},
            response::IntoResponse,
            routing::get,
        };

        let base = std::env::temp_dir().join(format!("fngdrivesync-pub-fb-{}", uuid::Uuid::new_v4()));
        let data_dir = base.join("data");
        fs::create_dir_all(&data_dir).unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");

        let fake_fpk = b"PUBLIC_FPK_BYTES".to_vec();
        let release_json = serde_json::json!({
            "tag_name": "v9.9.8",
            "name": "v9.9.8",
            "body": "Public release",
            "html_url": format!("{base_url}/releases/v9.9.8"),
            "published_at": "2026-12-25T00:00:00Z",
            "assets": [
                {
                    "name": "fngdrivesync-9.9.8-x86.fpk",
                    "size": fake_fpk.len(),
                    "url": format!("{base_url}/assets/fpk"),
                    "browser_download_url": format!("{base_url}/public/fpk")
                }
            ]
        })
        .to_string();

        #[derive(Clone)]
        struct PubState {
            release_json: String,
            fpk_bytes: Vec<u8>,
        }

        let app = Router::new()
            .route(
                "/repos/zydovech/fnos-gdrive-sync/releases/latest",
                get(|State(s): State<PubState>, headers: HeaderMap| async move {
                    if headers.get(AUTHORIZATION).is_some() {
                        return (StatusCode::UNAUTHORIZED, "Bad credentials").into_response();
                    }
                    (StatusCode::OK, [("content-type", "application/json")], s.release_json)
                        .into_response()
                }),
            )
            .route(
                "/assets/fpk",
                get(|headers: HeaderMap| async move {
                    assert!(headers.get(AUTHORIZATION).is_some());
                    (StatusCode::UNAUTHORIZED, "Bad credentials").into_response()
                }),
            )
            .route(
                "/public/fpk",
                get(|State(s): State<PubState>, headers: HeaderMap| async move {
                    assert!(headers.get(AUTHORIZATION).is_none());
                    (StatusCode::OK, s.fpk_bytes).into_response()
                }),
            )
            .with_state(PubState {
                release_json,
                fpk_bytes: fake_fpk.clone(),
            });

        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let opts = RuntimeOptions {
            data_dir: data_dir.to_string_lossy().to_string(),
            rclone_bin: "rclone".into(),
            socket_path: None,
            http_addr: None,
            gateway_prefix: "/app/fngdrivesync".into(),
            accessible_paths: vec![],
            share_paths: vec![],
            dev_mode: true,
        };
        let store = Arc::new(Store::new(&opts).unwrap());
        let mut settings = store.get_settings();
        settings.update.github_token = "ghp_revoked_old_token".into();
        store.save_settings(settings).unwrap();

        let syncer = SyncManager::new(Arc::clone(&store), RcloneClient::new("rclone".into()));
        let updater = Updater::with_api_base(
            Arc::clone(&store),
            Arc::clone(&syncer),
            Arc::new(Notify::new()),
            base_url,
            0,
        );

        let st = updater.check_for_update().await.unwrap();
        assert!(st.has_update);
        assert_eq!(st.latest_version.as_deref(), Some("9.9.8"));

        let (fname, _len, resp) = updater.open_fpk_download().await.unwrap();
        assert_eq!(fname, "fngdrivesync-9.9.8-x86.fpk");
        assert_eq!(resp.bytes().await.unwrap().as_ref(), fake_fpk.as_slice());

        srv.abort();
        let _ = fs::remove_dir_all(&base);
    }
}
