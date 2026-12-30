use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;
use uuid::Uuid;

use crate::models::{
    APP_NAME, DEFAULT_GITHUB_REPO, DriveQuota, GlobalSettings, RemoteAccount, RunRecord,
    RuntimeOptions, SyncTask, build_exclude_patterns, normalize_conflict_resolve,
};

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
    updates_dir: PathBuf,
    bisync_dir: PathBuf,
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
        let updates_dir = data_dir.join("updates");
        let bisync_dir = data_dir.join("bisync");

        for dir in [&data_dir, &sa_dir, &logs_dir, &updates_dir, &bisync_dir] {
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
            updates_dir,
            bisync_dir,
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
    pub fn updates_dir(&self) -> &Path {
        &self.updates_dir
    }
    pub fn task_bisync_workdir(&self, task_id: &str) -> PathBuf {
        let safe_id: String = task_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        let folder = if safe_id.is_empty() {
            "default".to_string()
        } else {
            safe_id
        };
        self.bisync_dir.join(folder)
    }

    /// Returns true if a completed rclone bisync baseline (`*.path1.lst` and `*.path2.lst`)
    /// exists in the task's dedicated bisync working directory.
    pub fn has_bisync_baseline(&self, task_id: &str) -> bool {
        let dir = self.task_bisync_workdir(task_id);
        let Ok(entries) = fs::read_dir(&dir) else {
            return false;
        };
        let mut has_p1 = false;
        let mut has_p2 = false;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if s.ends_with(".path1.lst") {
                has_p1 = true;
            } else if s.ends_with(".path2.lst") {
                has_p2 = true;
            }
            if has_p1 && has_p2 {
                return true;
            }
        }
        false
    }

    /// Clears cached bisync listings for a task so its next run performs a clean `--resync`.
    pub fn reset_bisync_state(&self, task_id: &str) {
        let dir = self.task_bisync_workdir(task_id);
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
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
        atomic_write_file(&self.state_path, &data, 0o600)
    }

    fn save_history_snapshot(&self, hist: &[RunRecord]) -> Result<()> {
        let data = serde_json::to_vec_pretty(hist)?;
        atomic_write_file(&self.history_path, &data, 0o600)
    }

    /// Synchronizes `rclone.conf` from account state while preserving any fresher OAuth
    /// `access_token` / `expiry` that `rclone` itself refreshed and wrote back to `rclone.conf`.
    pub fn sync_rclone_config(&self) -> Result<()> {
        let disk_tokens = read_rclone_conf_tokens(&self.rclone_conf);
        let (accounts, state_to_save) = {
            let mut st = self.state.write().unwrap();
            let mut updated_state = false;
            for acc in &mut st.accounts {
                if acc.auth_type == "service_account" {
                    continue;
                }
                if let Some(disk_tok) = disk_tokens.get(&acc.remote_name) {
                    if is_token_newer(disk_tok, &acc.token_json) {
                        acc.token_json = disk_tok.clone();
                        updated_state = true;
                    }
                }
            }
            let snap = if updated_state { Some(st.clone()) } else { None };
            (st.accounts.clone(), snap)
        };
        if let Some(snap) = state_to_save {
            let _ = self.save_state_snapshot(&snap);
        }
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
            next.bw_limit = next.bw_limit.trim().to_string();
            next.retries = next.retries.clamp(1, 10);
            next.log_retention_days = next.log_retention_days.clamp(1, 365);
            if next.drive_chunk_size.trim().is_empty() {
                next.drive_chunk_size = "32M".to_string();
            }
            if next.proxy.password == "__KEEP__" {
                next.proxy.password = st.settings.proxy.password.clone();
            }
            next.update.check_interval_hours = next.update.check_interval_hours.clamp(1, 168);
            next.update.github_repo = next.update.github_repo.trim().to_string();
            if next.update.github_repo.is_empty() {
                next.update.github_repo = DEFAULT_GITHUB_REPO.to_string();
            }
            if next.update.github_token == "__KEEP__" {
                next.update.github_token = st.settings.update.github_token.clone();
            } else {
                next.update.github_token = next.update.github_token.trim().to_string();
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
        self.sync_rclone_config()?;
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
        self.save_state_snapshot(&snapshot)?;
        self.sync_rclone_config()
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
        if task.mode == "bisync" {
            task.direction = "bidirectional".to_string();
        } else if task.direction == "bidirectional" {
            task.direction = "upload".to_string();
        }
        task.conflict_resolve = normalize_conflict_resolve(&task.conflict_resolve).to_string();
        task.bisync_max_delete = if task.bisync_max_delete == 0 {
            50
        } else {
            task.bisync_max_delete.clamp(10, 100)
        };
        task.updated_at = now;

        let mut should_reset_bisync = false;
        let snapshot = {
            let mut st = self.state.write().unwrap();
            if let Some(existing) = st.tasks.iter_mut().find(|t| t.id == task.id) {
                let prev_excludes =
                    build_exclude_patterns(&existing.exclude_presets, &existing.exclude_custom);
                let next_excludes =
                    build_exclude_patterns(&task.exclude_presets, &task.exclude_custom);
                if existing.mode != task.mode
                    || existing.local_path != task.local_path
                    || existing.remote_id != task.remote_id
                    || existing.remote_path != task.remote_path
                    || prev_excludes != next_excludes
                {
                    should_reset_bisync = true;
                }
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
        if should_reset_bisync {
            self.reset_bisync_state(&task.id);
        }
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
        self.reset_bisync_state(id);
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

/// Parses `token = {...}` lines per `[remote_name]` section from an existing `rclone.conf`.
fn read_rclone_conf_tokens(conf_path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(content) = fs::read_to_string(conf_path) else {
        return map;
    };
    let mut current_section = String::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current_section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        if current_section.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("token") {
                let tok = v.trim();
                if tok.starts_with('{') && tok.ends_with('}') {
                    map.insert(current_section.clone(), tok.to_string());
                }
            }
        }
    }
    map
}

fn parse_token_expiry(token_json: &str) -> Option<DateTime<Utc>> {
    let val: serde_json::Value = serde_json::from_str(token_json).ok()?;
    let exp = val.get("expiry")?.as_str()?;
    DateTime::parse_from_rfc3339(exp)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

/// Returns true if `candidate` is a valid OAuth token JSON for the same `refresh_token`
/// whose `expiry` is strictly newer than `current`'s `expiry`.
fn is_token_newer(candidate: &str, current: &str) -> bool {
    let Ok(cand_val) = serde_json::from_str::<serde_json::Value>(candidate) else {
        return false;
    };
    let Some(cand_refresh) = cand_val
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    if let Ok(cur_val) = serde_json::from_str::<serde_json::Value>(current) {
        if let Some(cur_refresh) = cur_val
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            if cur_refresh != cand_refresh {
                return false;
            }
        }
    }
    let Some(cand_exp) = parse_token_expiry(candidate) else {
        return false;
    };
    match parse_token_expiry(current) {
        Some(cur_exp) => cand_exp > cur_exp,
        None => true,
    }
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

    #[test]
    fn preserves_rclone_refreshed_token_across_task_and_account_updates() {
        let base = std::env::temp_dir().join(format!("fngdrivesync_tok_{}", new_short_id()));
        let data_dir = base.join("data");
        let sync_dir = base.join("sync");
        fs::create_dir_all(&sync_dir).unwrap();

        let opts = RuntimeOptions {
            data_dir: data_dir.to_string_lossy().to_string(),
            rclone_bin: "rclone".into(),
            socket_path: None,
            http_addr: None,
            gateway_prefix: "/app/fngdrivesync".into(),
            accessible_paths: vec![sync_dir.to_string_lossy().to_string()],
            share_paths: vec![],
            dev_mode: false,
        };
        let store = Store::new(&opts).unwrap();

        let old_tok = r#"{"access_token":"old_access","token_type":"Bearer","refresh_token":"rt_keep","expiry":"2026-01-01T00:00:00Z"}"#;
        let now = Utc::now();
        let acc1 = store
            .save_account(RemoteAccount {
                id: String::new(),
                remote_name: "gdrive_acc1".into(),
                display_name: "Acc1".into(),
                auth_type: "oauth".into(),
                client_id: "cid".into(),
                client_secret: "csec".into(),
                token_json: old_tok.into(),
                service_account_file: String::new(),
                root_folder_id: String::new(),
                team_drive: String::new(),
                email: "a@example.com".into(),
                quota: None,
                created_at: now,
                updated_at: now,
            })
            .unwrap();

        // Simulate rclone refreshing the access token directly in rclone.conf.
        let refreshed_tok = r#"{"access_token":"fresh_access_from_rclone","token_type":"Bearer","refresh_token":"rt_keep","expiry":"2026-12-31T23:59:59Z"}"#;
        let conf_text = fs::read_to_string(store.rclone_conf()).unwrap();
        let updated_conf = conf_text.replace(old_tok, refreshed_tok);
        fs::write(store.rclone_conf(), &updated_conf).unwrap();

        // 1. Saving settings or updating task status must NOT overwrite rclone.conf.
        let mut settings = store.get_settings();
        settings.transfers = 6;
        store.save_settings(settings).unwrap();
        let after_settings = fs::read_to_string(store.rclone_conf()).unwrap();
        assert!(after_settings.contains("fresh_access_from_rclone"));

        // 2. Adding a second account rewrites rclone.conf, and MUST preserve acc1's refreshed token
        //    and sync it back into state.json.
        store
            .save_account(RemoteAccount {
                id: String::new(),
                remote_name: "gdrive_acc2".into(),
                display_name: "Acc2".into(),
                auth_type: "rclone_token".into(),
                client_id: String::new(),
                client_secret: String::new(),
                token_json: old_tok.into(),
                service_account_file: String::new(),
                root_folder_id: String::new(),
                team_drive: String::new(),
                email: String::new(),
                quota: None,
                created_at: now,
                updated_at: now,
            })
            .unwrap();

        let after_acc2 = fs::read_to_string(store.rclone_conf()).unwrap();
        assert!(after_acc2.contains("fresh_access_from_rclone"));
        assert!(after_acc2.contains("[gdrive_acc2]"));

        let reloaded_acc1 = store.get_account(&acc1.id).unwrap();
        assert!(reloaded_acc1.token_json.contains("fresh_access_from_rclone"));

        // 3. Re-authorizing acc1 with a new refresh_token must NOT be rolled back to the old disk token.
        let reauth_tok = r#"{"access_token":"new_grant_access","token_type":"Bearer","refresh_token":"rt_new_grant","expiry":"2026-06-01T00:00:00Z"}"#;
        let mut updated_acc1 = reloaded_acc1.clone();
        updated_acc1.token_json = reauth_tok.into();
        store.save_account(updated_acc1).unwrap();
        let after_reauth_conf = fs::read_to_string(store.rclone_conf()).unwrap();
        assert!(after_reauth_conf.contains("rt_new_grant"));
        assert!(!after_reauth_conf.contains("fresh_access_from_rclone"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn default_bw_limit_applies_to_fresh_install_and_preserves_empty_config() {
        let base = std::env::temp_dir().join(format!("fngdrivesync_bw_{}", new_short_id()));
        let opts = RuntimeOptions {
            data_dir: base.to_string_lossy().to_string(),
            rclone_bin: "rclone".into(),
            socket_path: None,
            http_addr: None,
            gateway_prefix: "/app/fngdrivesync".into(),
            accessible_paths: vec![],
            share_paths: vec![],
            dev_mode: false,
        };

        // 1. Fresh install defaults to 10M.
        let store = Store::new(&opts).unwrap();
        assert_eq!(store.get_settings().bw_limit, "10M");

        // 2. Clearing bw_limit persists empty string and is preserved across reloads.
        let mut settings = store.get_settings();
        settings.bw_limit = "   ".into();
        let saved = store.save_settings(settings).unwrap();
        assert_eq!(saved.bw_limit, "");

        let reloaded = Store::new(&opts).unwrap();
        assert_eq!(reloaded.get_settings().bw_limit, "");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn bisync_baseline_resets_automatically_on_route_or_filter_edit_and_delete() {
        let base = std::env::temp_dir().join(format!("fngdrivesync_bistate_{}", new_short_id()));
        let data_dir = base.join("data");
        let sync_dir = base.join("photos");
        fs::create_dir_all(&sync_dir).unwrap();

        let opts = RuntimeOptions {
            data_dir: data_dir.to_string_lossy().to_string(),
            rclone_bin: "rclone".into(),
            socket_path: None,
            http_addr: None,
            gateway_prefix: "/app/fngdrivesync".into(),
            accessible_paths: vec![sync_dir.to_string_lossy().to_string()],
            share_paths: vec![],
            dev_mode: false,
        };
        let store = Store::new(&opts).unwrap();
        let now = Utc::now();

        let saved = store
            .save_task(SyncTask {
                id: String::new(),
                name: "相册双向同步".into(),
                enabled: true,
                direction: "upload".into(),
                mode: "bisync".into(),
                local_path: sync_dir.to_string_lossy().to_string(),
                remote_id: "acc1".into(),
                remote_path: "Photos".into(),
                use_trash: true,
                backup_dir: String::new(),
                local_backup_dir: String::new(),
                conflict_resolve: "newer".into(),
                bisync_max_delete: 50,
                exclude_presets: vec!["nas_system".into()],
                exclude_custom: String::new(),
                schedule_type: "interval".into(),
                interval_minutes: 30,
                cron_expr: String::new(),
                watch_enabled: true,
                watch_debounce_sec: 15,
                bw_limit: String::new(),
                transfers: 0,
                created_at: now,
                updated_at: now,
                last_run_at: None,
                last_status: String::new(),
                last_summary: String::new(),
                last_error: String::new(),
                next_run_at: None,
            })
            .unwrap();

        assert_eq!(saved.direction, "bidirectional");
        assert!(!store.has_bisync_baseline(&saved.id));

        // Simulate completed bisync baseline listings (.path1.lst & .path2.lst).
        let wd = store.task_bisync_workdir(&saved.id);
        fs::create_dir_all(&wd).unwrap();
        fs::write(wd.join("pair.path1.lst"), "listing1").unwrap();
        // Dry-run listing alone must NOT count as an initialized baseline.
        fs::write(wd.join("pair.path2.lst-dry"), "dry2").unwrap();
        assert!(!store.has_bisync_baseline(&saved.id));

        fs::write(wd.join("pair.path2.lst"), "listing2").unwrap();
        assert!(store.has_bisync_baseline(&saved.id));

        // 1. Editing non-route metadata (name / schedule) preserves baseline.
        let mut renamed_task = saved.clone();
        renamed_task.name = "家庭相册双向".into();
        renamed_task.interval_minutes = 15;
        store.save_task(renamed_task.clone()).unwrap();
        assert!(store.has_bisync_baseline(&saved.id));

        // 2. Editing exclude filters resets baseline so next run cleanly executes --resync.
        let mut filter_edited = renamed_task;
        filter_edited.exclude_custom = "raw/**\n".into();
        store.save_task(filter_edited).unwrap();
        assert!(!store.has_bisync_baseline(&saved.id));

        // Recreate baseline, then verify delete_task cleans up the workdir.
        fs::create_dir_all(&wd).unwrap();
        fs::write(wd.join("pair.path1.lst"), "listing1").unwrap();
        fs::write(wd.join("pair.path2.lst"), "listing2").unwrap();
        assert!(store.has_bisync_baseline(&saved.id));
        store.delete_task(&saved.id).unwrap();
        assert!(!wd.exists());

        let _ = fs::remove_dir_all(&base);
    }
}

