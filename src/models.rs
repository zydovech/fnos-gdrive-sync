use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const APP_NAME: &str = "fngdrivesync";
pub const APP_DISPLAY_NAME: &str = "Google Drive 同步";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GATEWAY_PREFIX: &str = "/app/fngdrivesync";
pub const OAUTH_REDIRECT_URI: &str = "http://127.0.0.1:53682/";
pub const OAUTH_SCOPE: &str = "https://www.googleapis.com/auth/drive";

#[derive(Debug, Clone)]
pub struct RuntimeOptions {
    pub data_dir: String,
    pub rclone_bin: String,
    pub socket_path: Option<String>,
    pub http_addr: Option<String>,
    pub gateway_prefix: String,
    pub accessible_paths: Vec<String>,
    pub share_paths: Vec<String>,
    pub dev_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfig {
    #[serde(default = "default_proxy_enabled")]
    pub enabled: bool,
    #[serde(default = "default_proxy_scheme")]
    pub scheme: String, // http | https | socks5 | socks5h
    #[serde(default = "default_proxy_host")]
    pub host: String,
    #[serde(default = "default_proxy_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default = "default_no_proxy")]
    pub no_proxy: String,
}

fn default_proxy_enabled() -> bool {
    true
}
fn default_proxy_scheme() -> String {
    "http".to_string()
}
fn default_proxy_host() -> String {
    "172.30.31.2".to_string()
}
fn default_proxy_port() -> u16 {
    7890
}
fn default_no_proxy() -> String {
    "localhost,127.0.0.1,::1".to_string()
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            enabled: default_proxy_enabled(),
            scheme: default_proxy_scheme(),
            host: default_proxy_host(),
            port: default_proxy_port(),
            username: String::new(),
            password: String::new(),
            no_proxy: default_no_proxy(),
        }
    }
}

impl ProxyConfig {
    pub fn proxy_url(&self) -> Option<String> {
        let host = self.host.trim();
        if !self.enabled || host.is_empty() || self.port == 0 {
            return None;
        }
        let scheme = match self.scheme.trim().to_ascii_lowercase().as_str() {
            "https" => "https",
            "socks5" => "socks5",
            "socks5h" => "socks5h",
            _ => "http",
        };
        let host_fmt = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        let mut parsed = url::Url::parse(&format!("{scheme}://{host_fmt}:{}", self.port)).ok()?;
        if !self.username.is_empty() {
            let _ = parsed.set_username(&self.username);
            if !self.password.is_empty() {
                let _ = parsed.set_password(Some(&self.password));
            }
        }
        Some(parsed.to_string().trim_end_matches('/').to_string())
    }

    pub fn masked_url(&self) -> String {
        let host = self.host.trim();
        if !self.enabled || host.is_empty() || self.port == 0 {
            return "直连（未启用代理）".to_string();
        }
        let scheme = self.scheme.trim().to_ascii_lowercase();
        let scheme = if scheme.is_empty() { "http" } else { scheme.as_str() };
        if !self.username.is_empty() {
            format!("{scheme}://{}:***@{}:{}", self.username, host, self.port)
        } else {
            format!("{scheme}://{}:{}", host, self.port)
        }
    }

    pub fn env_vars(&self) -> Vec<(String, String)> {
        let Some(url_str) = self.proxy_url() else {
            return Vec::new();
        };
        let no_proxy = if self.no_proxy.trim().is_empty() {
            default_no_proxy()
        } else {
            self.no_proxy.trim().to_string()
        };
        vec![
            ("HTTP_PROXY".into(), url_str.clone()),
            ("HTTPS_PROXY".into(), url_str.clone()),
            ("ALL_PROXY".into(), url_str.clone()),
            ("http_proxy".into(), url_str.clone()),
            ("https_proxy".into(), url_str.clone()),
            ("all_proxy".into(), url_str),
            ("NO_PROXY".into(), no_proxy.clone()),
            ("no_proxy".into(), no_proxy),
        ]
    }

    pub fn sanitized(&self) -> ProxyConfig {
        let mut c = self.clone();
        if !c.password.is_empty() {
            c.password = "__KEEP__".to_string();
        }
        c
    }
}

pub const DEFAULT_GITHUB_REPO: &str = "zydovech/fnos-gdrive-sync";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateConfig {
    #[serde(default = "default_update_check_enabled")]
    pub check_enabled: bool,
    #[serde(default = "default_update_auto_install")]
    pub auto_install: bool,
    #[serde(default = "default_update_interval_hours")]
    pub check_interval_hours: u32,
    #[serde(default = "default_update_repo")]
    pub github_repo: String,
    #[serde(default)]
    pub github_token: String,
}

fn default_update_check_enabled() -> bool {
    true
}
fn default_update_auto_install() -> bool {
    true
}
fn default_update_interval_hours() -> u32 {
    24
}
fn default_update_repo() -> String {
    DEFAULT_GITHUB_REPO.to_string()
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            check_enabled: default_update_check_enabled(),
            auto_install: default_update_auto_install(),
            check_interval_hours: default_update_interval_hours(),
            github_repo: default_update_repo(),
            github_token: String::new(),
        }
    }
}

impl UpdateConfig {
    pub fn sanitized(&self) -> UpdateConfig {
        let mut c = self.clone();
        if !c.github_token.is_empty() {
            c.github_token = "__KEEP__".to_string();
        }
        c
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub current_version: String,
    pub running_binary: String, // "updated" | "bundled"
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub release_url: Option<String>,
    pub published_at: Option<String>,
    pub binary_asset_name: Option<String>,
    pub binary_asset_size: Option<u64>,
    pub fpk_asset_name: Option<String>,
    pub fpk_asset_size: Option<u64>,
    pub state: String, // idle | checking | available | downloading | verifying | restarting | up_to_date | error
    pub progress_percent: u8,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub message: String,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub can_self_update: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSettings {
    #[serde(default = "default_transfers")]
    pub transfers: u32,
    #[serde(default = "default_checkers")]
    pub checkers: u32,
    #[serde(default = "default_bw_limit")]
    pub bw_limit: String,
    #[serde(default = "default_chunk_size")]
    pub drive_chunk_size: String,
    #[serde(default = "default_retries")]
    pub retries: u32,
    #[serde(default = "default_log_retention_days")]
    pub log_retention_days: u32,
    #[serde(default)]
    pub proxy: ProxyConfig,
    #[serde(default)]
    pub update: UpdateConfig,
}

fn default_transfers() -> u32 {
    4
}
fn default_checkers() -> u32 {
    8
}
fn default_bw_limit() -> String {
    "10M".to_string()
}
fn default_chunk_size() -> String {
    "32M".to_string()
}
fn default_retries() -> u32 {
    3
}
fn default_log_retention_days() -> u32 {
    14
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            transfers: default_transfers(),
            checkers: default_checkers(),
            bw_limit: default_bw_limit(),
            drive_chunk_size: default_chunk_size(),
            retries: default_retries(),
            log_retention_days: default_log_retention_days(),
            proxy: ProxyConfig::default(),
            update: UpdateConfig::default(),
        }
    }
}

impl GlobalSettings {
    pub fn sanitized(&self) -> GlobalSettings {
        let mut s = self.clone();
        s.proxy = s.proxy.sanitized();
        s.update = s.update.sanitized();
        s
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveQuota {
    pub total: i64,
    pub used: i64,
    pub free: i64,
    pub trashed: i64,
    pub other: i64,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccount {
    pub id: String,
    pub remote_name: String,
    pub display_name: String,
    pub auth_type: String, // oauth | rclone_token | service_account
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub client_secret: String,
    #[serde(default)]
    pub token_json: String,
    #[serde(default)]
    pub service_account_file: String,
    #[serde(default)]
    pub root_folder_id: String,
    #[serde(default)]
    pub team_drive: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub quota: Option<DriveQuota>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccountView {
    pub id: String,
    pub remote_name: String,
    pub display_name: String,
    pub auth_type: String,
    pub client_id: String,
    pub has_client_secret: bool,
    pub root_folder_id: String,
    pub team_drive: String,
    pub email: String,
    pub quota: Option<DriveQuota>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl RemoteAccount {
    pub fn to_view(&self) -> RemoteAccountView {
        RemoteAccountView {
            id: self.id.clone(),
            remote_name: self.remote_name.clone(),
            display_name: self.display_name.clone(),
            auth_type: self.auth_type.clone(),
            client_id: self.client_id.clone(),
            has_client_secret: !self.client_secret.is_empty(),
            root_folder_id: self.root_folder_id.clone(),
            team_drive: self.team_drive.clone(),
            email: self.email.clone(),
            quota: self.quota.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTask {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub direction: String, // upload | download | bidirectional
    pub mode: String,      // copy | sync | bisync
    pub local_path: String,
    pub remote_id: String,
    #[serde(default)]
    pub remote_path: String,
    #[serde(default = "default_true")]
    pub use_trash: bool,
    #[serde(default)]
    pub backup_dir: String,
    #[serde(default)]
    pub local_backup_dir: String,
    #[serde(default = "default_conflict_resolve")]
    pub conflict_resolve: String, // newer | larger | path1 | path2 | none
    #[serde(default = "default_bisync_max_delete")]
    pub bisync_max_delete: u32,
    #[serde(default)]
    pub exclude_presets: Vec<String>,
    #[serde(default)]
    pub exclude_custom: String,
    #[serde(default = "default_schedule_type")]
    pub schedule_type: String, // manual | interval | cron
    #[serde(default = "default_interval_minutes")]
    pub interval_minutes: u32,
    #[serde(default)]
    pub cron_expr: String,
    #[serde(default)]
    pub watch_enabled: bool,
    #[serde(default = "default_debounce_sec")]
    pub watch_debounce_sec: u32,
    #[serde(default)]
    pub bw_limit: String,
    #[serde(default)]
    pub transfers: u32,
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
    #[serde(default = "Utc::now")]
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub last_run_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_status: String,
    #[serde(default)]
    pub last_summary: String,
    #[serde(default)]
    pub last_error: String,
    #[serde(default)]
    pub next_run_at: Option<DateTime<Utc>>,
}

fn default_true() -> bool {
    true
}
fn default_conflict_resolve() -> String {
    "newer".to_string()
}
fn default_bisync_max_delete() -> u32 {
    50
}
fn default_schedule_type() -> String {
    "manual".to_string()
}
fn default_interval_minutes() -> u32 {
    60
}
fn default_debounce_sec() -> u32 {
    15
}

pub fn normalize_conflict_resolve(raw: &str) -> &'static str {
    match raw.trim() {
        "larger" => "larger",
        "older" => "older",
        "smaller" => "smaller",
        "path1" => "path1",
        "path2" => "path2",
        "none" => "none",
        _ => "newer",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    pub id: String,
    pub task_id: String,
    pub task_name: String,
    pub direction: String,
    pub mode: String,
    pub trigger: String, // manual | schedule | watch | dry_run | resync
    pub dry_run: bool,
    pub status: String, // running | success | failed | canceled
    pub started_at: DateTime<Utc>,
    #[serde(default)]
    pub finished_at: Option<DateTime<Utc>>,
    pub duration_sec: f64,
    pub bytes_transferred: i64,
    pub total_bytes: i64,
    pub files_transferred: i64,
    #[serde(default)]
    pub files_deleted: i64,
    #[serde(default)]
    pub files_renamed: i64,
    pub files_checked: i64,
    pub errors: i64,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub log_file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferItem {
    pub name: String,
    pub size: i64,
    pub bytes: i64,
    pub percentage: i32,
    pub speed: f64,
    pub eta: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveProgress {
    pub run_id: String,
    pub task_id: String,
    pub task_name: String,
    pub status: String,
    pub trigger: String,
    pub dry_run: bool,
    pub percent: f64,
    pub bytes: i64,
    pub total_bytes: i64,
    pub speed: f64,
    pub eta: Option<f64>,
    pub transfers: i64,
    pub total_transfers: i64,
    #[serde(default)]
    pub deletes: i64,
    #[serde(default)]
    pub renames: i64,
    pub checks: i64,
    pub total_checks: i64,
    pub errors: i64,
    pub elapsed_time: f64,
    pub transferring: Vec<TransferItem>,
    pub recent_logs: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcludePreset {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub patterns: &'static [&'static str],
}

pub const BUILTIN_EXCLUDE_PRESETS: &[ExcludePreset] = &[
    ExcludePreset {
        id: "nas_system",
        label: "NAS 与回收站元数据",
        description: "忽略 .@#local、.Recycle_bin、.wfm_upload*、@eaDir、#recycle、#snapshot、.Trash-*、.@__thumb 等飞牛与常见 NAS 系统/回收站目录",
        patterns: &[
            ".@#local/**",
            ".Recycle_bin/**",
            ".wfm_upload/**",
            ".wfm_upload_cache/**",
            "@eaDir/**",
            "#recycle/**",
            "#snapshot/**",
            "@Recycle/**",
            "@snapshot/**",
            "@Recently-Snapshot/**",
            "@tmp/**",
            ".Trash-*/**",
            ".@__thumb/**",
            "lost+found/**",
        ],
    },
    ExcludePreset {
        id: "macos_windows",
        label: "macOS / Windows 隐藏文件",
        description: "忽略 .DS_Store、._*、Thumbs.db、desktop.ini",
        patterns: &[
            ".DS_Store",
            "._*",
            "Thumbs.db",
            "desktop.ini",
            "$RECYCLE.BIN/**",
            "System Volume Information/**",
        ],
    },
    ExcludePreset {
        id: "temp_files",
        label: "临时文件与未完成下载",
        description: "忽略 *.tmp、*.part、*.crdownload、*.swp、~$*",
        patterns: &[
            "*.tmp",
            "*.temp",
            "*.part",
            "*.crdownload",
            "*.downloading",
            "*.swp",
            "*.swo",
            "~$*",
        ],
    },
    ExcludePreset {
        id: "dev_cache",
        label: "开发依赖与缓存目录",
        description: "忽略 node_modules、.git、__pycache__、.cache、target",
        patterns: &[
            "node_modules/**",
            ".git/**",
            "__pycache__/**",
            ".cache/**",
            "dist/**",
            "target/**",
        ],
    },
];

pub fn build_exclude_patterns(presets: &[String], custom: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in presets {
        if let Some(p) = BUILTIN_EXCLUDE_PRESETS.iter().find(|x| x.id == id) {
            for pat in p.patterns {
                if seen.insert((*pat).to_string()) {
                    out.push((*pat).to_string());
                }
            }
        }
    }
    for line in custom.lines() {
        let pat = line.trim();
        if pat.is_empty() || pat.starts_with('#') {
            continue;
        }
        if seen.insert(pat.to_string()) {
            out.push(pat.to_string());
        }
    }
    out
}

/// Formats exclude patterns as rclone `--filter-from` rules (`- <pattern>`).
///
/// Using `--filter-from` with an explicit `- ` prefix avoids rclone's comment parser
/// silently discarding patterns that start with `#` or `;` (e.g. `#recycle/**`, `#snapshot/**`).
pub fn format_rclone_filter_rules(patterns: &[String]) -> String {
    let mut out = String::new();
    for pat in patterns {
        let trimmed = pat.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push_str("- ");
        out.push_str(trimmed);
        out.push('\n');
    }
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SseEventPayload {
    pub kind: String, // progress | run_finished | watcher | state_changed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<LiveProgress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<RunRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nas_system_preset_includes_fnos_hidden_dirs_and_formats_filter_rules() {
        let patterns = build_exclude_patterns(
            &["nas_system".to_string()],
            "# user comment\n\n*.iso\n.@#local/**\n",
        );
        assert!(patterns.contains(&".@#local/**".to_string()));
        assert!(patterns.contains(&".Recycle_bin/**".to_string()));
        assert!(patterns.contains(&".wfm_upload/**".to_string()));
        assert!(patterns.contains(&".wfm_upload_cache/**".to_string()));
        assert!(patterns.contains(&"#recycle/**".to_string()));
        assert!(patterns.contains(&"#snapshot/**".to_string()));
        assert!(patterns.contains(&"*.iso".to_string()));
        assert!(!patterns.iter().any(|p| p.starts_with("# user")));
        // Deduplication preserves first occurrence only.
        assert_eq!(
            patterns.iter().filter(|p| p.as_str() == ".@#local/**").count(),
            1
        );

        let rules = format_rclone_filter_rules(&patterns);
        assert!(rules.contains("- .@#local/**\n"));
        assert!(rules.contains("- #recycle/**\n"));
        assert!(rules.contains("- #snapshot/**\n"));
        assert!(rules.contains("- *.iso\n"));
        assert!(rules.lines().all(|line| line.starts_with("- ")));
    }
}
