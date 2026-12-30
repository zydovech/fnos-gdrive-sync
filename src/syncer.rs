use anyhow::{Result, anyhow, bail};
use chrono::Utc;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::broadcast;
use tracing::{error, info, warn};

use crate::models::{
    LiveProgress, RunRecord, SseEventPayload, SyncTask, TransferItem, build_exclude_patterns,
    format_rclone_filter_rules,
};
use crate::rclone::{RcloneClient, apply_proxy_env};
use crate::store::{Store, new_short_id};

struct ActiveJob {
    pid: Option<u32>,
    canceled: bool,
    progress: LiveProgress,
}

pub struct SyncManager {
    store: Arc<Store>,
    rclone: RcloneClient,
    active: Mutex<HashMap<String, ActiveJob>>,
    pending_rerun: Mutex<HashSet<String>>,
    events_tx: broadcast::Sender<SseEventPayload>,
}

impl SyncManager {
    pub fn new(store: Arc<Store>, rclone: RcloneClient) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(256);
        Arc::new(Self {
            store,
            rclone,
            active: Mutex::new(HashMap::new()),
            pending_rerun: Mutex::new(HashSet::new()),
            events_tx,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SseEventPayload> {
        self.events_tx.subscribe()
    }

    pub fn broadcast_state_changed(&self, msg: &str) {
        let _ = self.events_tx.send(SseEventPayload {
            kind: "state_changed".to_string(),
            progress: None,
            run: None,
            message: Some(msg.to_string()),
        });
    }

    pub fn broadcast_watcher_event(&self, msg: String) {
        let _ = self.events_tx.send(SseEventPayload {
            kind: "watcher".to_string(),
            progress: None,
            run: None,
            message: Some(msg),
        });
    }

    pub fn broadcast_update_status(&self, json_payload: String) {
        let _ = self.events_tx.send(SseEventPayload {
            kind: "update_status".to_string(),
            progress: None,
            run: None,
            message: Some(json_payload),
        });
    }

    pub fn active_progress(&self) -> Vec<LiveProgress> {
        self.active
            .lock()
            .unwrap()
            .values()
            .map(|j| j.progress.clone())
            .collect()
    }

    pub fn is_task_running(&self, task_id: &str) -> bool {
        self.active.lock().unwrap().contains_key(task_id)
    }

    pub fn stop_all_syncs(&self) {
        let pids: Vec<u32> = {
            let mut map = self.active.lock().unwrap();
            map.values_mut()
                .filter_map(|j| {
                    j.canceled = true;
                    j.pid
                })
                .collect()
        };
        for pid in pids {
            let _ = kill(Pid::from_raw(pid as i32), Signal::SIGTERM);
        }
    }

    pub fn cancel_task(&self, task_id: &str) -> Result<()> {
        let pid = {
            let mut map = self.active.lock().unwrap();
            let Some(job) = map.get_mut(task_id) else {
                bail!("该任务当前未在运行");
            };
            job.canceled = true;
            job.progress.status = "canceling".to_string();
            job.pid
        };
        if let Some(p) = pid {
            let _ = kill(Pid::from_raw(p as i32), Signal::SIGINT);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                let _ = kill(Pid::from_raw(p as i32), Signal::SIGKILL);
            });
        }
        Ok(())
    }

    pub fn start_task(
        self: &Arc<Self>,
        task_id: &str,
        trigger: &str,
        dry_run: bool,
    ) -> Result<RunRecord> {
        let task = self
            .store
            .get_task(task_id)
            .ok_or_else(|| anyhow!("同步任务不存在"))?;

        let account = self
            .store
            .get_account(&task.remote_id)
            .ok_or_else(|| anyhow!("任务关联的 Google Drive 账号不存在，请重新配置账号"))?;

        let must_exist = task.direction == "upload";
        let resolved_local = self.store.validate_local_path(&task.local_path, must_exist)?;
        if !must_exist {
            fs::create_dir_all(&resolved_local)?;
        }

        // Prevent concurrent runs of the same task.
        {
            let map = self.active.lock().unwrap();
            if map.contains_key(&task.id) {
                if trigger == "watch" {
                    self.pending_rerun.lock().unwrap().insert(task.id.clone());
                    bail!("任务正在运行，已记录待补充同步");
                }
                bail!("该同步任务正在运行中，请等待完成或先停止当前任务");
            }
        }

        let run_id = new_short_id();
        let started_at = Utc::now();
        let log_path = self.store.logs_dir().join(format!("{run_id}.log"));
        let effective_trigger = if dry_run { "dry_run" } else { trigger }.to_string();

        let rec = RunRecord {
            id: run_id.clone(),
            task_id: task.id.clone(),
            task_name: task.name.clone(),
            direction: task.direction.clone(),
            mode: task.mode.clone(),
            trigger: effective_trigger.clone(),
            dry_run,
            status: "running".to_string(),
            started_at,
            finished_at: None,
            duration_sec: 0.0,
            bytes_transferred: 0,
            total_bytes: 0,
            files_transferred: 0,
            files_checked: 0,
            errors: 0,
            message: if dry_run {
                "正在执行试运行预览...".to_string()
            } else {
                "同步任务启动中...".to_string()
            },
            log_file: log_path.to_string_lossy().to_string(),
        };

        self.store.add_run_record(rec.clone())?;

        let initial_progress = LiveProgress {
            run_id: run_id.clone(),
            task_id: task.id.clone(),
            task_name: task.name.clone(),
            status: "running".to_string(),
            trigger: effective_trigger,
            dry_run,
            percent: 0.0,
            bytes: 0,
            total_bytes: 0,
            speed: 0.0,
            eta: None,
            transfers: 0,
            total_transfers: 0,
            checks: 0,
            total_checks: 0,
            errors: 0,
            elapsed_time: 0.0,
            transferring: Vec::new(),
            recent_logs: vec![format!(
                "[{}] 开始{}：{} ({})",
                started_at.format("%H:%M:%S"),
                if dry_run { "试运行预览" } else { "同步任务" },
                task.name,
                direction_label(&task.direction, &task.mode)
            )],
            updated_at: started_at,
        };

        {
            let mut map = self.active.lock().unwrap();
            map.insert(
                task.id.clone(),
                ActiveJob {
                    pid: None,
                    canceled: false,
                    progress: initial_progress.clone(),
                },
            );
        }

        let _ = self.events_tx.send(SseEventPayload {
            kind: "progress".to_string(),
            progress: Some(initial_progress),
            run: None,
            message: None,
        });

        let mgr = Arc::clone(self);
        let rec_clone = rec.clone();
        tokio::spawn(async move {
            mgr.execute_job(task, account.remote_name, resolved_local, rec_clone, log_path)
                .await;
        });

        Ok(rec)
    }

    async fn execute_job(
        self: Arc<Self>,
        task: SyncTask,
        remote_name: String,
        resolved_local: PathBuf,
        mut rec: RunRecord,
        log_path: PathBuf,
    ) {
        let settings = self.store.get_settings();
        let subcmd = if task.mode == "sync" { "sync" } else { "copy" };
        let clean_remote = task.remote_path.trim().trim_matches('/');
        let remote_spec = if clean_remote.is_empty() {
            format!("{remote_name}:")
        } else {
            format!("{remote_name}:{clean_remote}")
        };
        let local_spec = resolved_local.to_string_lossy().to_string();

        let (src, dst) = if task.direction == "download" {
            (remote_spec.clone(), local_spec.clone())
        } else {
            (local_spec.clone(), remote_spec.clone())
        };

        let transfers = if task.transfers > 0 {
            task.transfers.clamp(1, 32)
        } else {
            settings.transfers.clamp(1, 32)
        };
        let checkers = settings.checkers.clamp(1, 64);
        let retries = settings.retries.clamp(1, 10);
        let bw_limit = if !task.bw_limit.trim().is_empty() {
            task.bw_limit.trim().to_string()
        } else {
            settings.bw_limit.trim().to_string()
        };
        let chunk_size = if settings.drive_chunk_size.trim().is_empty() {
            "32M".to_string()
        } else {
            settings.drive_chunk_size.trim().to_string()
        };

        let mut args: Vec<String> = vec![
            subcmd.to_string(),
            src.clone(),
            dst.clone(),
            "--config".to_string(),
            self.store.rclone_conf().to_string_lossy().to_string(),
            "--use-json-log".to_string(),
            "--stats".to_string(),
            "1s".to_string(),
            "--stats-log-level".to_string(),
            "NOTICE".to_string(),
            "-v".to_string(),
            "--transfers".to_string(),
            transfers.to_string(),
            "--checkers".to_string(),
            checkers.to_string(),
            "--retries".to_string(),
            retries.to_string(),
            "--drive-chunk-size".to_string(),
            chunk_size,
            format!("--drive-use-trash={}", if task.use_trash { "true" } else { "false" }),
        ];

        if !bw_limit.is_empty() {
            args.push("--bwlimit".to_string());
            args.push(bw_limit);
        }

        if task.mode == "sync" && !task.backup_dir.trim().is_empty() {
            let bdir = task.backup_dir.trim().trim_matches('/');
            if task.direction == "upload" {
                args.push("--backup-dir".to_string());
                args.push(format!("{remote_name}:{bdir}"));
            } else if let Ok(valid_backup) = self.store.validate_local_path(task.backup_dir.trim(), false) {
                args.push("--backup-dir".to_string());
                args.push(valid_backup.to_string_lossy().to_string());
            }
        }

        if rec.dry_run {
            args.push("--dry-run".to_string());
        }

        // Write temp filter-from file if any exclude rules exist.
        // Using `--filter-from` with `- <pattern>` prevents rclone from treating patterns
        // starting with `#` or `;` (e.g. `#recycle/**`, `#snapshot/**`) as comments.
        let exclude_patterns = build_exclude_patterns(&task.exclude_presets, &task.exclude_custom);
        let filter_rules = format_rclone_filter_rules(&exclude_patterns);
        let exclude_file = if !filter_rules.is_empty() {
            let p = self
                .store
                .data_dir()
                .join(format!("filter_{}.txt", rec.id));
            if fs::write(&p, filter_rules).is_ok() {
                args.push("--filter-from".to_string());
                args.push(p.to_string_lossy().to_string());
                Some(p)
            } else {
                None
            }
        } else {
            None
        };

        let mut log_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)
            .ok();

        let write_log = |lf: &mut Option<fs::File>, line: &str| {
            if let Some(f) = lf.as_mut() {
                let _ = writeln!(f, "{line}");
            }
        };

        write_log(
            &mut log_file,
            &format!(
                "=== 任务: {} | 模式: {} | 源: {} -> 目标: {} | 代理: {} | 试运行: {} ===",
                task.name,
                direction_label(&task.direction, &task.mode),
                src,
                dst,
                settings.proxy.masked_url(),
                if rec.dry_run { "是" } else { "否" }
            ),
        );

        let mut cmd = Command::new(self.rclone.bin_path());
        cmd.args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        apply_proxy_env(&mut cmd, &settings.proxy);

        info!(task = %task.name, run_id = %rec.id, subcmd, "Starting rclone sync");

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                let msg = format!("启动 rclone 进程失败: {err}");
                write_log(&mut log_file, &msg);
                if let Some(p) = exclude_file {
                    let _ = fs::remove_file(p);
                }
                self.finish_job(&task.id, rec, "failed", msg).await;
                return;
            }
        };

        if let Some(pid) = child.id() {
            let mut map = self.active.lock().unwrap();
            if let Some(job) = map.get_mut(&task.id) {
                job.pid = Some(pid);
            }
        }

        let mut recent_ring: VecDeque<String> = VecDeque::with_capacity(60);
        let mut last_error_msg = String::new();

        if let Some(stderr) = child.stderr.take() {
            let mut reader = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if let Ok(entry) = serde_json::from_str::<RcloneJsonLog>(&line) {
                    if let Some(stats) = entry.stats {
                        let percent = if stats.total_bytes > 0 {
                            ((stats.bytes as f64 / stats.total_bytes as f64) * 100.0).clamp(0.0, 100.0)
                        } else if stats.total_transfers > 0 {
                            ((stats.transfers as f64 / stats.total_transfers as f64) * 100.0)
                                .clamp(0.0, 100.0)
                        } else {
                            0.0
                        };

                        rec.bytes_transferred = stats.bytes;
                        rec.total_bytes = stats.total_bytes;
                        rec.files_transferred = stats.transfers;
                        rec.files_checked = stats.checks;
                        rec.errors = stats.errors;

                        let transferring: Vec<TransferItem> = stats
                            .transferring
                            .unwrap_or_default()
                            .into_iter()
                            .take(12)
                            .map(|t| TransferItem {
                                name: t.name,
                                size: t.size,
                                bytes: t.bytes,
                                percentage: t.percentage,
                                speed: t.speed,
                                eta: t.eta,
                            })
                            .collect();

                        let progress_snap = {
                            let mut map = self.active.lock().unwrap();
                            if let Some(job) = map.get_mut(&task.id) {
                                job.progress.percent = percent;
                                job.progress.bytes = stats.bytes;
                                job.progress.total_bytes = stats.total_bytes;
                                job.progress.speed = stats.speed;
                                job.progress.eta = stats.eta;
                                job.progress.transfers = stats.transfers;
                                job.progress.total_transfers = stats.total_transfers;
                                job.progress.checks = stats.checks;
                                job.progress.total_checks = stats.total_checks;
                                job.progress.errors = stats.errors;
                                job.progress.elapsed_time = stats.elapsed_time;
                                job.progress.transferring = transferring;
                                job.progress.recent_logs = recent_ring.iter().cloned().collect();
                                job.progress.updated_at = Utc::now();
                                Some(job.progress.clone())
                            } else {
                                None
                            }
                        };

                        if let Some(snap) = progress_snap {
                            let _ = self.events_tx.send(SseEventPayload {
                                kind: "progress".to_string(),
                                progress: Some(snap),
                                run: None,
                                message: None,
                            });
                        }
                        continue;
                    }

                    let ts = Utc::now().format("%H:%M:%S");
                    let level = entry.level.to_uppercase();
                    let formatted = if !entry.object.is_empty() {
                        format!("[{ts}] [{level}] {}: {}", entry.object, entry.msg.trim())
                    } else {
                        format!("[{ts}] [{level}] {}", entry.msg.trim())
                    };
                    if level == "ERROR" && !entry.msg.trim().is_empty() {
                        last_error_msg = entry.msg.trim().to_string();
                    }
                    write_log(&mut log_file, &formatted);
                    if recent_ring.len() >= 50 {
                        recent_ring.pop_front();
                    }
                    recent_ring.push_back(formatted);

                    let snap = {
                        let mut map = self.active.lock().unwrap();
                        if let Some(job) = map.get_mut(&task.id) {
                            job.progress.recent_logs = recent_ring.iter().cloned().collect();
                            job.progress.updated_at = Utc::now();
                            Some(job.progress.clone())
                        } else {
                            None
                        }
                    };
                    if let Some(s) = snap {
                        let _ = self.events_tx.send(SseEventPayload {
                            kind: "progress".to_string(),
                            progress: Some(s),
                            run: None,
                            message: None,
                        });
                    }
                } else if !line.trim().is_empty() {
                    let formatted = format!("[{}] {}", Utc::now().format("%H:%M:%S"), line.trim());
                    write_log(&mut log_file, &formatted);
                    if recent_ring.len() >= 50 {
                        recent_ring.pop_front();
                    }
                    recent_ring.push_back(formatted);
                }
            }
        }

        let status_res = child.wait().await;
        if let Some(p) = exclude_file {
            let _ = fs::remove_file(p);
        }

        let was_canceled = {
            let map = self.active.lock().unwrap();
            map.get(&task.id).map(|j| j.canceled).unwrap_or(false)
        };

        let (final_status, final_msg) = if was_canceled {
            ("canceled", "任务已由用户手动停止".to_string())
        } else {
            match status_res {
                Ok(exit) if exit.success() => {
                    let prefix = if rec.dry_run { "试运行完成" } else { "同步完成" };
                    (
                        "success",
                        format!(
                            "{prefix}：传输 {} 个文件（{}），核对 {} 个文件",
                            rec.files_transferred,
                            format_bytes(rec.bytes_transferred),
                            rec.files_checked
                        ),
                    )
                }
                Ok(exit) => {
                    let code = exit.code().unwrap_or(-1);
                    let detail = if !last_error_msg.is_empty() {
                        last_error_msg
                    } else {
                        format!("rclone 异常退出（退出码 {code}）")
                    };
                    ("failed", detail)
                }
                Err(err) => ("failed", format!("等待 rclone 进程失败: {err}")),
            }
        };

        write_log(
            &mut log_file,
            &format!("=== 结束状态: {final_status} | {final_msg} ==="),
        );

        self.finish_job(&task.id, rec, final_status, final_msg).await;
    }

    async fn finish_job(
        self: &Arc<Self>,
        task_id: &str,
        mut rec: RunRecord,
        status: &str,
        message: String,
    ) {
        let finished_at = Utc::now();
        rec.status = status.to_string();
        rec.finished_at = Some(finished_at);
        rec.duration_sec = (finished_at - rec.started_at).num_milliseconds() as f64 / 1000.0;
        rec.message = message.clone();

        {
            let mut map = self.active.lock().unwrap();
            map.remove(task_id);
        }

        if let Err(err) = self.store.update_run_record(rec.clone()) {
            error!(?err, "Failed to update run record");
        }

        let err_str = if status == "failed" {
            message.as_str()
        } else {
            ""
        };
        if let Err(err) =
            self.store
                .update_task_last_run(task_id, finished_at, status, &message, err_str)
        {
            error!(?err, "Failed to update task last run");
        }

        let _ = self.events_tx.send(SseEventPayload {
            kind: "run_finished".to_string(),
            progress: None,
            run: Some(rec),
            message: Some(message),
        });

        self.store.cleanup_old_logs();

        // Check if file watcher queued a follow-up sync while this job was running.
        let should_rerun = self.pending_rerun.lock().unwrap().remove(task_id);
        if should_rerun && status != "canceled" {
            warn!(task_id, "Executing pending follow-up watch sync");
            let mgr = Arc::clone(self);
            let tid = task_id.to_string();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                let _ = mgr.start_task(&tid, "watch", false);
            });
        }
    }
}

#[derive(Debug, Deserialize)]
struct RcloneJsonLog {
    #[serde(default)]
    level: String,
    #[serde(default)]
    msg: String,
    #[serde(default)]
    object: String,
    #[serde(default)]
    stats: Option<RcloneStats>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RcloneStats {
    #[serde(default)]
    bytes: i64,
    #[serde(default)]
    total_bytes: i64,
    #[serde(default)]
    speed: f64,
    #[serde(default)]
    eta: Option<f64>,
    #[serde(default)]
    transfers: i64,
    #[serde(default)]
    total_transfers: i64,
    #[serde(default)]
    checks: i64,
    #[serde(default)]
    total_checks: i64,
    #[serde(default)]
    errors: i64,
    #[serde(default)]
    elapsed_time: f64,
    #[serde(default)]
    transferring: Option<Vec<RcloneTransferItem>>,
}

#[derive(Debug, Deserialize)]
struct RcloneTransferItem {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    bytes: i64,
    #[serde(default)]
    percentage: i32,
    #[serde(default)]
    speed: f64,
    #[serde(default)]
    eta: Option<f64>,
}

fn direction_label(direction: &str, mode: &str) -> &'static str {
    match (direction, mode) {
        ("upload", "sync") => "飞牛 → Google Drive（完全镜像）",
        ("upload", _) => "飞牛 → Google Drive（增量备份）",
        ("download", "sync") => "Google Drive → 飞牛（完全镜像）",
        ("download", _) => "Google Drive → 飞牛（增量拉取）",
        _ => "单向同步",
    }
}

pub fn format_bytes(b: i64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut val = b.max(0) as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx + 1 < UNITS.len() {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{b} B")
    } else {
        format!("{val:.2} {}", UNITS[idx])
    }
}
