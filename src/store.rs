use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;
use uuid::Uuid;

use crate::models::{APP_NAME, DriveQuota, GlobalSettings, RemoteAccount, RunRecord, RuntimeOptions, SyncTask};

const MAX_HISTORY_RECORDS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PersistedState {
    #[serde(default)]
    settings: GlobalSettings,
    #[serde(default)]
    accounts: Vec<RemoteAccount>,
    #[serde(default)]
    tasks: Vec<SyncTask>,
}

pub struct Store {
    data_dir: PathBuf,
    state_path: PathBuf,
    history_path: PathBuf,
    rclone_conf: PathBuf,
    sa_dir: PathBuf,
    logs_dir: PathBuf,
    static_roots: RwLock<Vec<PathBuf>>,
    dynamic_roots: RwLock<Vec<PathBuf>>,
    state: RwLock<PersistedState>,
    history: RwLock<Vec<RunRecord>>,
}

impl Store {
    pub fn new(opts: &RuntimeOptions) -> Result<Self> {
        let data_dir = PathBuf::from(&opts.data_dir);
        let sa_dir = data_dir.join("sa");
        let logs_dir = data_dir.join("logs");

        for dir in [&data_dir, &sa_dir, &logs_dir] {
            fs::create_dir_all(dir)
                .with_context(|| format!("创建数据目录失败: {}", dir.display()))?;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }

        let store = Self {
            state_path: data_dir.join("state.json"),
            history_path: data_dir.join("history.json"),
            rclone_conf: data_dir.join("rclone.conf"),
            sa_dir,
            logs_dir,
            data_dir,
            static_roots: RwLock::new(Vec::new()),
            dynamic_roots: RwLock::new(Vec::new()),
            state: RwLock::new(PersistedState::default()),
            history: RwLock::new(Vec::new()),
        };

        store.init_allowed_roots(opts);
        store.load()?;
        store.sync_rclone_config()?;
        Ok(store)
    }

    fn init_allowed_roots(&self, opts: &RuntimeOptions) {
        let mut seen = HashSet::new();
        let mut roots = Vec::new();

        let mut add_root = |raw: &str| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return;
            }
            let p = PathBuf::from(trimmed);
            let canonical = fs::canonicalize(&p).unwrap_or(p);
            if canonical.is_dir() && seen.insert(canonical.clone()) {
                roots.push(canonical);
            }
        };

        for p in &opts.accessible_paths {
            add_root(p);
        }
        for p in &opts.share_paths {
            add_root(p);
        }

        // Discover fnOS share symlinks under /var/apps/<appname>/share
        let share_link_dir = PathBuf::from(format!("/var/apps/{APP_NAME}/share"));
        if let Ok(entries) = fs::read_dir(&share_link_dir) {
            for entry in entries.flatten() {
                if let Some(s) = entry.path().to_str() {
                    add_root(s);
                }
            }
        }
        drop(add_root);

        // In dev/standalone mode without fnOS TRIM_* mounts, provision a sample workspace directory.
        if roots.is_empty() && opts.dev_mode {
            let demo_dir = self.data_dir.join("local-sync");
            let _ = fs::create_dir_all(&demo_dir);
            let canonical = fs::canonicalize(&demo_dir).unwrap_or(demo_dir);
            if canonical.is_dir() && seen.insert(canonical.clone()) {
                roots.push(canonical);
            }
        }

        *self.static_roots.write().unwrap() = roots;
    }

    /// Replaces the live fnOS shared-access authorized folder list obtained via Open API.
    pub fn set_dynamic_roots(&self, paths: Vec<String>) {
        let mut seen = HashSet::new();
        let mut next = Vec::new();
        for raw in paths {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = PathBuf::from(trimmed);
            let canonical = fs::canonicalize(&p).unwrap_or(p);
            if canonical.is_dir() && seen.insert(canonical.clone()) {
                next.push(canonical);
            }
        }
        *self.dynamic_roots.write().unwrap() = next;
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }
    pub fn rclone_conf(&self) -> &Path {
        &self.rclone_conf
    }
    pub fn sa_dir(&self) -> &Path {
        &self.sa_dir
    }
    pub fn logs_dir(&self) -> &Path {
        &self.logs_dir
    }

    fn merged_root_paths(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for p in self.dynamic_roots.read().unwrap().iter() {
            if seen.insert(p.clone()) {
                out.push(p.clone());
            }
        }
        for p in self.static_roots.read().unwrap().iter() {
            if seen.insert(p.clone()) {
                out.push(p.clone());
            }
        }
        out
    }

    pub fn allowed_roots(&self) -> Vec<String> {
        self.merged_root_paths()
            .into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect()
    }

    /// Returns `(path, source, removable)` where `source` is `"shared_access"` for
    /// dynamically authorized fnOS folders or `"app_share"` for built-in / env folders.
    pub fn root_entries(&self) -> Vec<(String, &'static str, bool)> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for p in self.dynamic_roots.read().unwrap().iter() {
            if seen.insert(p.clone()) {
                out.push((p.to_string_lossy().to_string(), "shared_access", true));
            }
        }
        for p in self.static_roots.read().unwrap().iter() {
            if seen.insert(p.clone()) {
                out.push((p.to_string_lossy().to_string(), "app_share", false));
            }
        }
        out
    }

    /// Strictly validates a user-supplied local path against authorized fnOS roots,
    /// rejecting relative paths, `..` traversal, prefix spoofing, and symlink escapes.
    pub fn validate_local_path(&self, raw: &str, must_exist: bool) -> Result<PathBuf> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            bail!("本地路径不能为空");
        }
        if trimmed.contains('\0') {
            bail!("本地路径包含非法空字符");
        }
        let path = Path::new(trimmed);
        if !path.is_absolute() {
            bail!("本地路径必须为绝对路径");
        }
        for comp in path.components() {
            if matches!(comp, Component::ParentDir) {
                bail!("本地路径不允许包含 .. 目录穿越");
            }
        }

        let roots = self.merged_root_paths();
        if roots.is_empty() {
            bail!("当前尚未获得飞牛目录访问授权，请点击「从飞牛选择文件夹」或前往「应用中心 → Google Drive 同步 → 应用设置 → 文件夹权限」添加授权目录");
        }

        let resolved = resolve_with_ancestor(path, must_exist)?;
        for root in &roots {
            if resolved == *root || resolved.starts_with(root) {
                return Ok(resolved);
            }
        }

        bail!(
            "路径 {} 不在已授权的可访问目录范围内，请在飞牛应用设置中先授权该目录",
            trimmed
        )
    }

    fn load(&self) -> Result<()> {
        if self.state_path.exists() {
            let bytes = fs::read(&self.state_path).context("读取 state.json 失败")?;
            let mut st: PersistedState =
                serde_json::from_slice(&bytes).context("解析 state.json 失败")?;
            if st.settings.transfers == 0 {
                st.settings = GlobalSettings::default();
            }
            *self.state.write().unwrap() = st;
        }

        if self.history_path.exists() {
            if let Ok(bytes) = fs::read(&self.history_path) {
                if let Ok(mut hist) = serde_json::from_slice::<Vec<RunRecord>>(&bytes) {
                    let now = Utc::now();
                    for r in &mut hist {
                        if r.status == "running" {
                            r.status = "failed".to_string();
                            r.finished_at = Some(now);
                            r.message = "应用重启导致同步任务中断".to_string();
                        }
                    }
                    *self.history.write().unwrap() = hist;
                }
            }
        }
        Ok(())
    }

    fn save_state_snapshot(&self, snapshot: &PersistedState) -> Result<()> {
        let data = serde_json::to_vec_pretty(snapshot)?;
        atomic_write_file(&self.state_path, &data, 0o600)?;
        self.write_rclone_conf(&snapshot.accounts)
    }

    fn save_history_snapshot(&self, hist: &[RunRecord]) -> Result<()> {
        let data = serde_json::to_vec_pretty(hist)?;
        atomic_write_file(&self.history_path, &data, 0o600)
    }

    pub fn sync_rclone_config(&self) -> Result<()> {
        let accounts = self.state.read().unwrap().accounts.clone();
        self.write_rclone_conf(&accounts)
    }

    fn write_rclone_conf(&self, accounts: &[RemoteAccount]) -> Result<()> {
        let mut buf = String::from("# Managed by fngdrivesync. Do not edit manually.\n\n");
        for acc in accounts {
            buf.push_str(&format!("[{}]\n", sanitize_ini(&acc.remote_name)));
            buf.push_str("type = drive\n");
            buf.push_str("scope = drive\n");
            if !acc.client_id.trim().is_empty() {
                buf.push_str(&format!("client_id = {}\n", sanitize_ini(&acc.client_id)));
            }
            if !acc.client_secret.trim().is_empty() {
                buf.push_str(&format!(
                    "client_secret = {}\n",
                    sanitize_ini(&acc.client_secret)
                ));
            }
            if acc.auth_type == "service_account" && !acc.service_account_file.trim().is_empty() {
                buf.push_str(&format!(
                    "service_account_file = {}\n",
                    sanitize_ini(&acc.service_account_file)
                ));
            } else if !acc.token_json.trim().is_empty() {
                buf.push_str(&format!("token = {}\n", sanitize_ini(&acc.token_json)));
            }
            if !acc.root_folder_id.trim().is_empty() {
                buf.push_str(&format!(
                    "root_folder_id = {}\n",
                    sanitize_ini(&acc.root_folder_id)
                ));
            }
            if !acc.team_drive.trim().is_empty() {
                buf.push_str(&format!("team_drive = {}\n", sanitize_ini(&acc.team_drive)));
            }
            buf.push('\n');
        }
        atomic_write_file(&self.rclone_conf, buf.as_bytes(), 0o600)
    }

    // --- Settings ---

    pub fn get_settings(&self) -> GlobalSettings {
        self.state.read().unwrap().settings.clone()
    }

    pub fn save_settings(&self, mut next: GlobalSettings) -> Result<GlobalSettings> {
        let snapshot = {
            let mut st = self.state.write().unwrap();
            next.transfers = next.transfers.clamp(1, 32);
            next.checkers = next.checkers.clamp(1, 64);
            next.retries = next.retries.clamp(1, 10);
            next.log_retention_days = next.log_retention_days.clamp(1, 365);
            if next.drive_chunk_size.trim().is_empty() {
                next.drive_chunk_size = "32M".to_string();
            }
            if next.proxy.password == "__KEEP__" {
                next.proxy.password = st.settings.proxy.password.clone();
            }
            st.settings = next.clone();
            st.clone()
        };
        self.save_state_snapshot(&snapshot)?;
        Ok(next)
    }

    // --- Accounts ---

    pub fn list_accounts(&self) -> Vec<RemoteAccount> {
        self.state.read().unwrap().accounts.clone()
    }

    pub fn get_account(&self, id: &str) -> Option<RemoteAccount> {
        self.state
            .read()
            .unwrap()
            .accounts
            .iter()
            .find(|a| a.id == id)
            .cloned()
    }

    pub fn save_account(&self, mut acc: RemoteAccount) -> Result<RemoteAccount> {
        let now = Utc::now();
        if acc.id.is_empty() {
            acc.id = new_short_id();
            acc.created_at = now;
        }
        if acc.remote_name.is_empty() {
            acc.remote_name = format!("gdrive_{}", &acc.id[..8.min(acc.id.len())]);
        }
        acc.updated_at = now;

        let snapshot = {
            let mut st = self.state.write().unwrap();
            if let Some(existing) = st.accounts.iter_mut().find(|a| a.id == acc.id) {
                acc.created_at = existing.created_at;
                *existing = acc.clone();
            } else {
                st.accounts.push(acc.clone());
            }
            st.clone()
        };
        self.save_state_snapshot(&snapshot)?;
        Ok(acc)
    }

    pub fn update_account_quota(
        &self,
        id: &str,
        quota: Option<DriveQuota>,
        email: Option<String>,
    ) -> Result<()> {
        let snapshot = {
            let mut st = self.state.write().unwrap();
            let acc = st
                .accounts
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| anyhow!("账号不存在"))?;
            if let Some(q) = quota {
                acc.quota = Some(q);
            }
            if let Some(e) = email {
                if !e.is_empty() {
                    acc.email = e;
                }
            }
            acc.updated_at = Utc::now();
            st.clone()
        };
        self.save_state_snapshot(&snapshot)
    }

    pub fn delete_account(&self, id: &str) -> Result<()> {
        let (snapshot, sa_to_remove) = {
            let mut st = self.state.write().unwrap();
            if let Some(task) = st.tasks.iter().find(|t| t.remote_id == id) {
                bail!("仍有同步任务「{}」正在使用该账号，请先删除或修改对应任务", task.name);
            }
            let pos = st
                .accounts
                .iter()
                .position(|a| a.id == id)
                .ok_or_else(|| anyhow!("账号不存在"))?;
            let removed = st.accounts.remove(pos);
            (st.clone(), removed.service_account_file)
        };
        if !sa_to_remove.is_empty() {
            let _ = fs::remove_file(&sa_to_remove);
        }
        self.save_state_snapshot(&snapshot)
    }

    // --- Tasks ---

    pub fn list_tasks(&self) -> Vec<SyncTask> {
        self.state.read().unwrap().tasks.clone()
    }

    pub fn get_task(&self, id: &str) -> Option<SyncTask> {
        self.state
            .read()
            .unwrap()
            .tasks
            .iter()
            .find(|t| t.id == id)
            .cloned()
    }

    pub fn save_task(&self, mut task: SyncTask) -> Result<SyncTask> {
        let now = Utc::now();
        if task.id.is_empty() {
            task.id = new_short_id();
            task.created_at = now;
        }
        if task.watch_debounce_sec < 5 {
            task.watch_debounce_sec = 15;
        }
        if task.interval_minutes < 5 {
            task.interval_minutes = 60;
        }
        task.updated_at = now;

        let snapshot = {
            let mut st = self.state.write().unwrap();
            if let Some(existing) = st.tasks.iter_mut().find(|t| t.id == task.id) {
                task.created_at = existing.created_at;
                task.last_run_at = existing.last_run_at;
                task.last_status = existing.last_status.clone();
                task.last_summary = existing.last_summary.clone();
                task.last_error = existing.last_error.clone();
                *existing = task.clone();
            } else {
                st.tasks.push(task.clone());
            }
            st.clone()
        };
        self.save_state_snapshot(&snapshot)?;
        Ok(task)
    }

    pub fn update_task_last_run(
        &self,
        task_id: &str,
        finished_at: DateTime<Utc>,
        status: &str,
        summary: &str,
        err_msg: &str,
    ) -> Result<()> {
        let snapshot = {
            let mut st = self.state.write().unwrap();
            if let Some(t) = st.tasks.iter_mut().find(|x| x.id == task_id) {
                t.last_run_at = Some(finished_at);
                t.last_status = status.to_string();
                t.last_summary = summary.to_string();
                t.last_error = err_msg.to_string();
            }
            st.clone()
        };
        self.save_state_snapshot(&snapshot)
    }

    pub fn delete_task(&self, id: &str) -> Result<()> {
        let snapshot = {
            let mut st = self.state.write().unwrap();
            let pos = st
                .tasks
                .iter()
                .position(|t| t.id == id)
                .ok_or_else(|| anyhow!("同步任务不存在"))?;
            st.tasks.remove(pos);
            st.clone()
        };
        self.save_state_snapshot(&snapshot)
    }

    // --- Run History ---

    pub fn add_run_record(&self, rec: RunRecord) -> Result<()> {
        let (snapshot, to_remove) = {
            let mut hist = self.history.write().unwrap();
            hist.insert(0, rec);
            let mut removed_logs = Vec::new();
            if hist.len() > MAX_HISTORY_RECORDS {
                for old in hist.drain(MAX_HISTORY_RECORDS..) {
                    if !old.log_file.is_empty() {
                        removed_logs.push(old.log_file);
                    }
                }
            }
            (hist.clone(), removed_logs)
        };
        for f in to_remove {
            let _ = fs::remove_file(f);
        }
        self.save_history_snapshot(&snapshot)
    }

    pub fn update_run_record(&self, rec: RunRecord) -> Result<()> {
        let snapshot = {
            let mut hist = self.history.write().unwrap();
            if let Some(existing) = hist.iter_mut().find(|r| r.id == rec.id) {
                *existing = rec;
            }
            hist.clone()
        };
        self.save_history_snapshot(&snapshot)
    }

    pub fn list_run_records(&self, task_id: Option<&str>, limit: usize) -> Vec<RunRecord> {
        let hist = self.history.read().unwrap();
        let iter = hist
            .iter()
            .filter(|r| task_id.map_or(true, |tid| tid.is_empty() || r.task_id == tid));
        if limit > 0 {
            iter.take(limit).cloned().collect()
        } else {
            iter.cloned().collect()
        }
    }

    pub fn get_run_record(&self, run_id: &str) -> Option<RunRecord> {
        self.history
            .read()
            .unwrap()
            .iter()
            .find(|r| r.id == run_id)
            .cloned()
    }

    pub fn clear_run_history(&self) -> Result<()> {
        let (snapshot, to_remove) = {
            let mut hist = self.history.write().unwrap();
            let mut kept = Vec::new();
            let mut removed = Vec::new();
            for r in hist.drain(..) {
                if r.status == "running" {
                    kept.push(r);
                } else if !r.log_file.is_empty() {
                    removed.push(r.log_file);
                }
            }
            *hist = kept;
            (hist.clone(), removed)
        };
        for f in to_remove {
            let _ = fs::remove_file(f);
        }
        self.save_history_snapshot(&snapshot)
    }

    pub fn cleanup_old_logs(&self) {
        let days = self.get_settings().log_retention_days.max(1) as i64;
        let cutoff = Utc::now() - Duration::days(days);
        let mut to_remove = Vec::new();
        let snapshot = {
            let mut hist = self.history.write().unwrap();
            let orig_len = hist.len();
            let mut kept = Vec::with_capacity(orig_len);
            for r in hist.drain(..) {
                if r.status != "running" && r.started_at < cutoff {
                    if !r.log_file.is_empty() {
                        to_remove.push(r.log_file);
                    }
                } else {
                    kept.push(r);
                }
            }
            let changed = kept.len() != orig_len;
            *hist = kept;
            if changed { Some(hist.clone()) } else { None }
        };
        for f in to_remove {
            let _ = fs::remove_file(f);
        }
        if let Some(snap) = snapshot {
            let _ = self.save_history_snapshot(&snap);
        }
    }
}

pub fn new_short_id() -> String {
    let raw = Uuid::new_v4().simple().to_string();
    raw[..16].to_string()
}

pub fn atomic_write_file(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    let tmp = path.with_extension(format!("tmp.{}", new_short_id()));
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp)
        .with_context(|| format!("创建临时文件失败: {}", tmp.display()))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path).with_context(|| format!("原子写入失败: {}", path.display()))?;
    Ok(())
}

fn sanitize_ini(val: &str) -> String {
    val.replace(['\r', '\n'], "").trim().to_string()
}

fn resolve_with_ancestor(path: &Path, must_exist: bool) -> Result<PathBuf> {
    if let Ok(resolved) = fs::canonicalize(path) {
        return Ok(resolved);
    }
    if must_exist {
        bail!("目录不存在或无访问权限：{}", path.display());
    }
    let mut tail = Vec::new();
    let mut cur = path.to_path_buf();
    loop {
        if let Ok(resolved) = fs::canonicalize(&cur) {
            let mut full = resolved;
            for seg in tail.into_iter().rev() {
                full.push(seg);
            }
            return Ok(full);
        }
        let Some(name) = cur.file_name().map(|s| s.to_os_string()) else {
            bail!("无法解析父目录：{}", path.display());
        };
        tail.push(name);
        if !cur.pop() {
            bail!("无法解析父目录：{}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn path_validation_blocks_traversal_prefix_and_symlink_escape() {
        let base = std::env::temp_dir().join(format!("fngdrivesync_test_{}", new_short_id()));
        let data_dir = base.join("data");
        let allowed = base.join("vol1/share");
        let sibling = base.join("vol1/share-other");
        let outside = base.join("etc_secret");
        fs::create_dir_all(&allowed).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let escape_link = allowed.join("link_out");
        symlink(&outside, &escape_link).unwrap();

        let opts = RuntimeOptions {
            data_dir: data_dir.to_string_lossy().to_string(),
            rclone_bin: "rclone".into(),
            socket_path: None,
            http_addr: None,
            gateway_prefix: "/app/fngdrivesync".into(),
            accessible_paths: vec![allowed.to_string_lossy().to_string()],
            share_paths: vec![],
            dev_mode: false,
        };
        let store = Store::new(&opts).unwrap();

        // Legitimate existing dir and non-existing subdir
        assert!(store.validate_local_path(&allowed.to_string_lossy(), true).is_ok());
        assert!(store.validate_local_path(&allowed.join("photos/2026").to_string_lossy(), false).is_ok());

        // Relative & traversal paths must fail
        assert!(store.validate_local_path("relative/path", false).is_err());
        assert!(store.validate_local_path(&format!("{}/../share-other", allowed.display()), false).is_err());

        // Prefix spoofing (/vol1/share-other vs /vol1/share) must fail
        assert!(store.validate_local_path(&sibling.to_string_lossy(), true).is_err());

        // Symlink escape to outside directory must fail
        assert!(store.validate_local_path(&escape_link.to_string_lossy(), true).is_err());

        let _ = fs::remove_dir_all(&base);
    }
}

