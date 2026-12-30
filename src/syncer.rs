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
    format_rclone_filter_rules, normalize_conflict_resolve,
};
use crate::rclone::{RcloneClient, apply_proxy_env};
use crate::store::{Store, new_short_id};

#[derive(Debug, Clone, Copy, Default)]
pub struct RunOptions {
    pub dry_run: bool,
    pub resync: bool,
    pub force: bool,
}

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
        self.start_task_with_options(
            task_id,
            trigger,
            RunOptions {
                dry_run,
                resync: false,
                force: false,
            },
        )
    }

    pub fn start_task_with_options(
        self: &Arc<Self>,
        task_id: &str,
        trigger: &str,
        opts: RunOptions,
    ) -> Result<RunRecord> {
        let task = self
            .store
            .get_task(task_id)
            .ok_or_else(|| anyhow!("同步任务不存在"))?;

        let account = self
            .store
            .get_account(&task.remote_id)
            .ok_or_else(|| anyhow!("任务关联的 Google Drive 账号不存在，请重新配置账号"))?;

        let must_exist = task.direction == "upload" && task.mode != "bisync";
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
        let effective_trigger = if opts.dry_run {
            "dry_run"
        } else if opts.resync && task.mode == "bisync" {
            "resync"
        } else {
            trigger
        }
        .to_string();

        let rec = RunRecord {
            id: run_id.clone(),
            task_id: task.id.clone(),
            task_name: task.name.clone(),
            direction: task.direction.clone(),
            mode: task.mode.clone(),
            trigger: effective_trigger.clone(),
            dry_run: opts.dry_run,
            status: "running".to_string(),
            started_at,
            finished_at: None,
            duration_sec: 0.0,
            bytes_transferred: 0,
            total_bytes: 0,
            files_transferred: 0,
            files_deleted: 0,
            files_renamed: 0,
            files_checked: 0,
            errors: 0,
            message: if opts.dry_run {
                "正在执行试运行预览...".to_string()
            } else if opts.resync && task.mode == "bisync" {
                "正在重建双向同步基线...".to_string()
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
            dry_run: opts.dry_run,
            percent: 0.0,
            bytes: 0,
            total_bytes: 0,
            speed: 0.0,
            eta: None,
            transfers: 0,
            total_transfers: 0,
            deletes: 0,
            renames: 0,
            checks: 0,
            total_checks: 0,
            errors: 0,
            elapsed_time: 0.0,
            transferring: Vec::new(),
            recent_logs: vec![format!(
                "[{}] 开始{}：{} ({})",
                started_at.format("%H:%M:%S"),
                if opts.dry_run {
                    "试运行预览"
                } else if opts.resync && task.mode == "bisync" {
                    "重建双向基线"
                } else {
                    "同步任务"
                },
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
            mgr.execute_job(
                task,
                account.remote_name,
                resolved_local,
                rec_clone,
                log_path,
                opts,
            )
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
        opts: RunOptions,
    ) {
        let settings = self.store.get_settings();
        let is_bisync = task.mode == "bisync";
        let subcmd = if is_bisync {
            "bisync"
        } else if task.mode == "sync" {
            "sync"
        } else {
            "copy"
        };
        let clean_remote = task.remote_path.trim().trim_matches('/');
        let remote_spec = if clean_remote.is_empty() {
            format!("{remote_name}:")
        } else {
            format!("{remote_name}:{clean_remote}")
        };
        let local_spec = resolved_local.to_string_lossy().to_string();

        let (src, dst) = if is_bisync {
            (local_spec.clone(), remote_spec.clone())
        } else if task.direction == "download" {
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
            format!(
                "--drive-use-trash={}",
                if task.use_trash { "true" } else { "false" }
            ),
        ];

        if !bw_limit.is_empty() {
            args.push("--bwlimit".to_string());
            args.push(bw_limit);
        }

        let exclude_patterns = build_exclude_patterns(&task.exclude_presets, &task.exclude_custom);
        let filter_rules = format_rclone_filter_rules(&exclude_patterns);
        let mut temp_cleanup_file: Option<PathBuf> = None;
        let mut is_bisync_resync = false;

        if is_bisync {
            let workdir = self.store.task_bisync_workdir(&task.id);
            if let Err(err) = fs::create_dir_all(&workdir) {
                let msg = format!("创建双向同步工作目录失败: {err}");
                write_log(&mut log_file, &msg);
                self.finish_job(&task.id, rec, "failed", msg).await;
                return;
            }
            // Clear any stale `.lck` file left behind by an abrupt power loss / container kill.
            // Safe because `self.active` mutex guarantees no concurrent run for `task.id`.
            if let Ok(entries) = fs::read_dir(&workdir) {
                for entry in entries.flatten() {
                    if entry.file_name().to_string_lossy().ends_with(".lck") {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }

            let desired_filters = if filter_rules.is_empty() {
                "# fngdrivesync filters\n".to_string()
            } else {
                filter_rules.clone()
            };
            let live_filters_path = workdir.join("filters.txt");
            let existing_filters = fs::read_to_string(&live_filters_path).ok();
            let filters_differ = existing_filters.as_deref() != Some(desired_filters.as_str());

            let active_filters_path = if rec.dry_run {
                if filters_differ {
                    let dry_flt = workdir.join(format!("filters_dry_{}.txt", rec.id));
                    let _ = fs::write(&dry_flt, &desired_filters);
                    temp_cleanup_file = Some(dry_flt.clone());
                    dry_flt
                } else {
                    live_filters_path
                }
            } else {
                if filters_differ {
                    if let Err(err) = fs::write(&live_filters_path, &desired_filters) {
                        let msg = format!("写入双向同步过滤规则失败: {err}");
                        write_log(&mut log_file, &msg);
                        self.finish_job(&task.id, rec, "failed", msg).await;
                        return;
                    }
                }
                live_filters_path
            };

            is_bisync_resync = opts.resync
                || (filters_differ && existing_filters.is_some())
                || !self.store.has_bisync_baseline(&task.id);

            // rclone bisync requires Path2 root directory to exist prior to listing.
            if !rec.dry_run && is_bisync_resync && !clean_remote.is_empty() {
                if let Err(err) = self
                    .rclone
                    .mkdir(
                        self.store.rclone_conf(),
                        &settings.proxy,
                        &remote_name,
                        clean_remote,
                    )
                    .await
                {
                    warn!(task = %task.name, %err, "Pre-creating remote directory for bisync failed (will let rclone report detail)");
                }
            }

            args.push("--workdir".to_string());
            args.push(workdir.to_string_lossy().to_string());
            args.push("--filters-file".to_string());
            args.push(active_filters_path.to_string_lossy().to_string());
            args.push("--create-empty-src-dirs".to_string());
            args.push("--recover".to_string());
            args.push("--resilient".to_string());

            let cr = normalize_conflict_resolve(&task.conflict_resolve);
            if is_bisync_resync {
                let resync_mode = if cr == "none" { "newer" } else { cr };
                args.push("--resync-mode".to_string());
                args.push(resync_mode.to_string());
            } else {
                args.push("--conflict-resolve".to_string());
                args.push(cr.to_string());
                args.push("--conflict-loser".to_string());
                args.push("num".to_string());
                args.push("--track-renames".to_string());
                args.push("--track-renames-strategy".to_string());
                args.push("hash,modtime".to_string());
                args.push("--max-delete-renames-aware".to_string());
                let max_del = if task.bisync_max_delete == 0 {
                    50
                } else {
                    task.bisync_max_delete.clamp(10, 100)
                };
                args.push("--max-delete".to_string());
                args.push(max_del.to_string());
                if opts.force {
                    args.push("--force".to_string());
                }
            }

            // Optional non-overlapping local archive dir (--backup-dir1)
            if !task.local_backup_dir.trim().is_empty() {
                if let Ok(valid_local_bdir) = self
                    .store
                    .validate_local_path(task.local_backup_dir.trim(), false)
                {
                    if !local_paths_overlap(&resolved_local, &valid_local_bdir) {
                        if !rec.dry_run {
                            let _ = fs::create_dir_all(&valid_local_bdir);
                        }
                        args.push("--backup-dir1".to_string());
                        args.push(valid_local_bdir.to_string_lossy().to_string());
                    } else {
                        write_log(
                            &mut log_file,
                            "[提示] 飞牛本地删除归档目录与同步目录重叠，已忽略 --backup-dir1",
                        );
                    }
                }
            }

            // Optional non-overlapping Google Drive archive dir (--backup-dir2)
            let bdir = task.backup_dir.trim().trim_matches('/');
            if !bdir.is_empty() {
                if !remote_paths_overlap(clean_remote, bdir) {
                    args.push("--backup-dir2".to_string());
                    args.push(format!("{remote_name}:{bdir}"));
                } else {
                    write_log(
                        &mut log_file,
                        "[提示] 云端删除归档目录与云端同步目录重叠（或云端为根目录），已忽略 --backup-dir2",
                    );
                }
            }
        } else {
            if task.mode == "sync" && !task.backup_dir.trim().is_empty() {
                let bdir = task.backup_dir.trim().trim_matches('/');
                if task.direction == "upload" {
                    args.push("--backup-dir".to_string());
                    args.push(format!("{remote_name}:{bdir}"));
                } else if let Ok(valid_backup) =
                    self.store.validate_local_path(task.backup_dir.trim(), false)
                {
                    args.push("--backup-dir".to_string());
                    args.push(valid_backup.to_string_lossy().to_string());
                }
            }

            // Write temp filter-from file if any exclude rules exist.
            // Using `--filter-from` with `- <pattern>` prevents rclone from treating patterns
            // starting with `#` or `;` (e.g. `#recycle/**`, `#snapshot/**`) as comments.
            if !filter_rules.is_empty() {
                let p = self
                    .store
                    .data_dir()
                    .join(format!("filter_{}.txt", rec.id));
                if fs::write(&p, filter_rules).is_ok() {
                    args.push("--filter-from".to_string());
                    args.push(p.to_string_lossy().to_string());
                    temp_cleanup_file = Some(p);
                }
            }
        }

        if rec.dry_run {
            args.push("--dry-run".to_string());
        }

        let route_arrow = if is_bisync { "<->" } else { "->" };
        let phase_note = if is_bisync && is_bisync_resync {
            " | 阶段: 建立双向基线(--resync)"
        } else if is_bisync && opts.force {
            " | 阶段: 强制放行变更(--force)"
        } else {
            ""
        };
        write_log(
            &mut log_file,
            &format!(
                "=== 任务: {} | 模式: {}{} | 路径: {} {} {} | 代理: {} | 试运行: {} ===",
                task.name,
                direction_label(&task.direction, &task.mode),
                phase_note,
                src,
                route_arrow,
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

        info!(
            task = %task.name,
            run_id = %rec.id,
            subcmd,
            is_bisync_resync,
            force = opts.force,
            "Starting rclone sync"
        );

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                let msg = format!("启动 rclone 进程失败: {err}");
                write_log(&mut log_file, &msg);
                if let Some(p) = temp_cleanup_file {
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
        let mut error_msgs: Vec<String> = Vec::new();

        if let Some(stderr) = child.stderr.take() {
            let mut reader = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if let Ok(entry) = serde_json::from_str::<RcloneJsonLog>(&line) {
                    if let Some(stats) = entry.stats {
                        let percent = if stats.total_bytes > 0 {
                            ((stats.bytes as f64 / stats.total_bytes as f64) * 100.0)
                                .clamp(0.0, 100.0)
                        } else if stats.total_transfers > 0 {
                            ((stats.transfers as f64 / stats.total_transfers as f64) * 100.0)
                                .clamp(0.0, 100.0)
                        } else {
                            0.0
                        };

                        let effective_renames = stats.renames.max(stats.server_side_moves);
                        rec.bytes_transferred = stats.bytes;
                        rec.total_bytes = stats.total_bytes;
                        rec.files_transferred = stats.transfers;
                        rec.files_deleted = stats.deletes;
                        rec.files_renamed = effective_renames;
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
                                job.progress.deletes = stats.deletes;
                                job.progress.renames = effective_renames;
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
                    let clean_msg = strip_ansi(entry.msg.trim());
                    let clean_obj = strip_ansi(entry.object.trim());
                    let formatted = if !clean_obj.is_empty() {
                        format!("[{ts}] [{level}] {clean_obj}: {clean_msg}")
                    } else {
                        format!("[{ts}] [{level}] {clean_msg}")
                    };
                    if level == "ERROR" && !clean_msg.is_empty() {
                        error_msgs.push(if !clean_obj.is_empty() {
                            format!("{clean_obj}: {clean_msg}")
                        } else {
                            clean_msg
                        });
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
                    let clean_line = strip_ansi(line.trim());
                    let formatted = format!("[{}] {}", Utc::now().format("%H:%M:%S"), clean_line);
                    write_log(&mut log_file, &formatted);
                    if recent_ring.len() >= 50 {
                        recent_ring.pop_front();
                    }
                    recent_ring.push_back(formatted);
                }
            }
        }

        let status_res = child.wait().await;
        if let Some(p) = temp_cleanup_file {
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
                    let prefix = if rec.dry_run {
                        "试运行完成"
                    } else if is_bisync && is_bisync_resync {
                        "双向基线建立完成"
                    } else if is_bisync {
                        "双向同步完成"
                    } else {
                        "同步完成"
                    };
                    let mut parts = vec![format!(
                        "传输 {} 个文件（{}）",
                        rec.files_transferred,
                        format_bytes(rec.bytes_transferred)
                    )];
                    if rec.files_renamed > 0 {
                        parts.push(format!("移动/重命名 {} 个", rec.files_renamed));
                    }
                    if rec.files_deleted > 0 {
                        parts.push(format!("删除 {} 个", rec.files_deleted));
                    }
                    parts.push(format!("核对 {} 个文件", rec.files_checked));
                    ("success", format!("{prefix}：{}", parts.join("，")))
                }
                Ok(exit) => {
                    let code = exit.code().unwrap_or(-1);
                    let detail = humanize_rclone_error(&error_msgs, code, is_bisync, rec.dry_run);
                    ("failed", detail)
                }
                Err(err) => ("failed", format!("等待 rclone 进程失败: {err}")),
            }
        };

        write_log(
            &mut log_file,
            &format!("=== 结束状态: {final_status} | {final_msg} ==="),
        );

        self.finish_job(&task.id, rec, final_status, final_msg)
            .await;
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
    deletes: i64,
    #[serde(default)]
    renames: i64,
    #[serde(default)]
    server_side_moves: i64,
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
    if mode == "bisync" {
        return "飞牛 ⇄ Google Drive（双向同步）";
    }
    match (direction, mode) {
        ("upload", "sync") => "飞牛 → Google Drive（完全镜像）",
        ("upload", _) => "飞牛 → Google Drive（增量备份）",
        ("download", "sync") => "Google Drive → 飞牛（完全镜像）",
        ("download", _) => "Google Drive → 飞牛（增量拉取）",
        _ => "单向同步",
    }
}

fn local_paths_overlap(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b || a.starts_with(b) || b.starts_with(a)
}

fn remote_paths_overlap(a: &str, b: &str) -> bool {
    let a = a.trim().trim_matches('/');
    let b = b.trim().trim_matches('/');
    if a.is_empty() || b.is_empty() {
        return true;
    }
    if a == b {
        return true;
    }
    let a_prefix = format!("{a}/");
    let b_prefix = format!("{b}/");
    b.starts_with(&a_prefix) || a.starts_with(&b_prefix)
}

/// Strips ANSI CSI color sequences (e.g. `\x1b[31m...\x1b[0m`) emitted by rclone bisync messages.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
                continue;
            }
        }
        out.push(ch);
    }
    out
}

fn humanize_rclone_error(
    error_msgs: &[String],
    exit_code: i32,
    is_bisync: bool,
    dry_run: bool,
) -> String {
    if error_msgs.is_empty() {
        return format!("rclone 异常退出（退出码 {exit_code}）");
    }
    let joined = error_msgs.join(" | ");
    if is_bisync {
        if joined.contains("too many deletes") {
            return "触发双向防误删保护：单次删除文件比例超过设定上限（可在任务详情点击「强制放行本次变更」，或在编辑任务「更多选项」调高最大删除比例）".to_string();
        }
        if joined.contains("all files were changed") {
            return "触发双向安全保护：检测到一端全部既有文件路径同时变更（如整目录迁移/重命名，确认无误可在任务详情点击「强制放行本次变更」）".to_string();
        }
        if joined.contains("empty current Path1") || joined.contains("empty current Path2") || joined.contains("Cannot sync to an empty directory") {
            return "触发空目录保护：检测到飞牛或云端同步目录当前完全为空，已中止双向删除以防误清空另一端（目录内至少需保留 1 个文件）".to_string();
        }
        if dry_run && joined.contains("directory not found") {
            return "云端目标目录尚不存在：首次点击「立即同步」正式运行时将自动创建该云端目录并建立双向基线".to_string();
        }
        if joined.contains("filters file has changed")
            || joined.contains("cannot find prior Path1 or Path2 listings")
            || joined.contains("Must run --resync")
        {
            return "双向同步基线索引失效或需初始化，请在任务详情点击「重建双向基线」恢复".to_string();
        }
    }
    // Prefer the first specific root-cause error rather than a trailing generic "Bisync aborted" wrapper.
    error_msgs
        .iter()
        .find(|m| !m.contains("Bisync aborted") && !m.contains(" Bisync critical error"))
        .or_else(|| error_msgs.last())
        .cloned()
        .unwrap_or_else(|| format!("rclone 异常退出（退出码 {exit_code}）"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{RemoteAccount, RuntimeOptions};
    use std::path::Path;

    #[test]
    fn ansi_stripping_overlap_checks_and_error_humanizing_work() {
        let raw = "\x1b[31mBisync critical error: too many deletes\x1b[0m";
        assert_eq!(strip_ansi(raw), "Bisync critical error: too many deletes");

        assert!(remote_paths_overlap("", "Archive"));
        assert!(remote_paths_overlap("Photos", "Photos"));
        assert!(remote_paths_overlap("Photos", "Photos/Deleted"));
        assert!(remote_paths_overlap("Photos/2026", "Photos"));
        assert!(!remote_paths_overlap("Photos", "Photos_Archive"));
        assert!(!remote_paths_overlap("Photos/Active", "Photos/Deleted"));

        assert!(local_paths_overlap(
            Path::new("/vol1/photos"),
            Path::new("/vol1/photos/archive")
        ));
        assert!(!local_paths_overlap(
            Path::new("/vol1/photos"),
            Path::new("/vol1/photos_archive")
        ));

        let errs = vec![
            "Safety abort: too many deletes (>50%, 4 of 5) on Path2".to_string(),
            "Bisync aborted. Please try again.".to_string(),
        ];
        let msg = humanize_rclone_error(&errs, 1, true, false);
        assert!(msg.contains("强制放行本次变更"));
    }

    fn locate_rclone_for_test() -> Option<String> {
        let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/rclone");
        if bundled.is_file() {
            return Some(bundled.to_string_lossy().to_string());
        }
        std::process::Command::new("rclone")
            .arg("version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()
            .filter(|s| s.success())
            .map(|_| "rclone".to_string())
    }

    #[tokio::test]
    async fn end_to_end_bisync_propagates_cloud_deletes_and_directory_moves_to_fnos() {
        let Some(rclone_bin) = locate_rclone_for_test() else {
            // In CI steps executed prior to downloading tools/rclone, skip live binary check gracefully.
            return;
        };

        let base = std::env::temp_dir().join(format!("fngdrivesync_e2e_bi_{}", new_short_id()));
        let data_dir = base.join("data");
        let fnos_photos = base.join("fnos_photos");
        let fake_cloud_root = base.join("fake_gdrive");
        fs::create_dir_all(fnos_photos.join("2026")).unwrap();
        fs::create_dir_all(fnos_photos.join(".@#local/trash")).unwrap();
        fs::create_dir_all(&fake_cloud_root).unwrap();

        // Populate 5 photos on fnOS + 1 hidden fnOS trash file that must remain excluded.
        for i in 0..5 {
            fs::write(
                fnos_photos.join("2026").join(format!("IMG_{i}.jpg")),
                format!("fnos-photo-unique-payload-{i}-").repeat(64),
            )
            .unwrap();
        }
        fs::write(
            fnos_photos.join(".@#local/trash/hidden.jpg"),
            b"fnos-internal-trash",
        )
        .unwrap();

        let opts = RuntimeOptions {
            data_dir: data_dir.to_string_lossy().to_string(),
            rclone_bin: rclone_bin.clone(),
            socket_path: None,
            http_addr: None,
            gateway_prefix: "/app/fngdrivesync".into(),
            accessible_paths: vec![fnos_photos.to_string_lossy().to_string()],
            share_paths: vec![],
            dev_mode: false,
        };
        let store = Arc::new(Store::new(&opts).unwrap());
        let mut settings = store.get_settings();
        settings.proxy.enabled = false;
        settings.bw_limit = String::new();
        store.save_settings(settings).unwrap();

        let now = Utc::now();
        let acc = store
            .save_account(RemoteAccount {
                id: String::new(),
                remote_name: "gdrive_e2e".into(),
                display_name: "Test Drive".into(),
                auth_type: "rclone_token".into(),
                client_id: String::new(),
                client_secret: String::new(),
                token_json: r#"{"access_token":"x","refresh_token":"y"}"#.into(),
                service_account_file: String::new(),
                root_folder_id: String::new(),
                team_drive: String::new(),
                email: String::new(),
                quota: None,
                created_at: now,
                updated_at: now,
            })
            .unwrap();

        // Point `[gdrive_e2e]` to a local alias remote so rclone bisync runs offline end-to-end.
        fs::write(
            store.rclone_conf(),
            format!(
                "[gdrive_e2e]\ntype = alias\nremote = {}\n",
                fake_cloud_root.display()
            ),
        )
        .unwrap();

        let task = store
            .save_task(SyncTask {
                id: String::new(),
                name: "照片双向整理".into(),
                enabled: true,
                direction: "bidirectional".into(),
                mode: "bisync".into(),
                local_path: fnos_photos.to_string_lossy().to_string(),
                remote_id: acc.id.clone(),
                remote_path: "AlbumSync".into(), // Does not exist yet; execute_job auto-creates it!
                use_trash: true,
                backup_dir: String::new(),
                local_backup_dir: String::new(),
                conflict_resolve: "newer".into(),
                bisync_max_delete: 50,
                exclude_presets: vec!["nas_system".into()],
                exclude_custom: String::new(),
                schedule_type: "manual".into(),
                interval_minutes: 60,
                cron_expr: String::new(),
                watch_enabled: false,
                watch_debounce_sec: 15,
                bw_limit: String::new(),
                transfers: 4,
                created_at: now,
                updated_at: now,
                last_run_at: None,
                last_status: String::new(),
                last_summary: String::new(),
                last_error: String::new(),
                next_run_at: None,
            })
            .unwrap();

        let rclone_client = RcloneClient::new(rclone_bin);
        let syncer = SyncManager::new(Arc::clone(&store), rclone_client);

        let wait_run = |run_id: String| {
            let store = Arc::clone(&store);
            async move {
                for _ in 0..100 {
                    if let Some(r) = store.get_run_record(&run_id) {
                        if r.status != "running" {
                            return r;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                panic!("timed out waiting for run {run_id}");
            }
        };

        // 1. First run automatically establishes bisync baseline and creates remote AlbumSync dir.
        let r1 = syncer.start_task(&task.id, "manual", false).unwrap();
        let r1_done = wait_run(r1.id).await;
        assert_eq!(r1_done.status, "success", "r1 msg: {}", r1_done.message);
        assert!(store.has_bisync_baseline(&task.id));

        let cloud_album = fake_cloud_root.join("AlbumSync");
        for i in 0..5 {
            assert!(cloud_album.join("2026").join(format!("IMG_{i}.jpg")).is_file());
        }
        assert!(!cloud_album.join(".@#local").exists());

        // 2. Simulate user organizing photos in Google Drive:
        //    - Delete unwanted photos IMG_1.jpg & IMG_2.jpg (2 of 5 = 40% <= 50% max-delete)
        //    - Create new folder `旅行精选/` and move+rename `2026/IMG_0.jpg` -> `旅行精选/封面.jpg`
        //    - Create empty folder `待整理/`
        fs::remove_file(cloud_album.join("2026/IMG_1.jpg")).unwrap();
        fs::remove_file(cloud_album.join("2026/IMG_2.jpg")).unwrap();
        fs::create_dir_all(cloud_album.join("旅行精选")).unwrap();
        fs::create_dir_all(cloud_album.join("待整理")).unwrap();
        fs::rename(
            cloud_album.join("2026/IMG_0.jpg"),
            cloud_album.join("旅行精选/封面.jpg"),
        )
        .unwrap();

        let r2 = syncer.start_task(&task.id, "schedule", false).unwrap();
        let r2_done = wait_run(r2.id).await;
        assert_eq!(r2_done.status, "success", "r2 msg: {}", r2_done.message);

        // Verify fnOS local folder mirrors every deletion, move/rename, and new folder — with 0 bytes transferred!
        assert!(!fnos_photos.join("2026/IMG_0.jpg").exists());
        assert!(!fnos_photos.join("2026/IMG_1.jpg").exists());
        assert!(!fnos_photos.join("2026/IMG_2.jpg").exists());
        assert!(fnos_photos.join("2026/IMG_3.jpg").is_file());
        assert!(fnos_photos.join("2026/IMG_4.jpg").is_file());
        assert!(fnos_photos.join("旅行精选/封面.jpg").is_file());
        assert!(fnos_photos.join("待整理").is_dir());
        // Excluded fnOS internal trash file must remain untouched on fnOS!
        assert!(fnos_photos.join(".@#local/trash/hidden.jpg").is_file());
        assert_eq!(r2_done.bytes_transferred, 0);
        assert_eq!(r2_done.files_deleted, 2);
        assert_eq!(r2_done.files_renamed, 1);

        // 3. Delete 4 of the 6 listed entries on cloud (2 files + 2 dirs = 66.7% > 50% max-delete):
        //    First verify safety abort triggers, then verify `force: true` succeeds!
        fs::remove_file(cloud_album.join("2026/IMG_3.jpg")).unwrap();
        fs::remove_file(cloud_album.join("2026/IMG_4.jpg")).unwrap();
        fs::remove_dir(cloud_album.join("2026")).unwrap();
        fs::remove_dir(cloud_album.join("待整理")).unwrap();

        let r3 = syncer.start_task(&task.id, "manual", false).unwrap();
        let r3_done = wait_run(r3.id).await;
        assert_eq!(r3_done.status, "failed");
        assert!(
            r3_done.message.contains("强制放行本次变更"),
            "unexpected safety msg: {}",
            r3_done.message
        );
        // fnOS still protected prior to force confirmation:
        assert!(fnos_photos.join("2026/IMG_3.jpg").is_file());

        let r4 = syncer
            .start_task_with_options(
                &task.id,
                "manual",
                RunOptions {
                    dry_run: false,
                    resync: false,
                    force: true,
                },
            )
            .unwrap();
        let r4_done = wait_run(r4.id).await;
        assert_eq!(r4_done.status, "success", "r4 msg: {}", r4_done.message);
        assert!(!fnos_photos.join("2026").exists());
        assert!(!fnos_photos.join("待整理").exists());
        assert!(fnos_photos.join("旅行精选/封面.jpg").is_file());

        let _ = fs::remove_dir_all(&base);
    }
}
