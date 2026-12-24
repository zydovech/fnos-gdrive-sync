use anyhow::{Result, bail};
use chrono::{DateTime, Duration, Local, Utc};
use cron::Schedule;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;
use tracing::{info, warn};

use crate::models::SyncTask;
use crate::store::Store;
use crate::syncer::SyncManager;

pub struct Scheduler {
    store: Arc<Store>,
    syncer: Arc<SyncManager>,
    next_runs: Mutex<HashMap<String, DateTime<Utc>>>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl Scheduler {
    pub fn new(store: Arc<Store>, syncer: Arc<SyncManager>) -> Arc<Self> {
        Arc::new(Self {
            store,
            syncer,
            next_runs: Mutex::new(HashMap::new()),
            handle: Mutex::new(None),
        })
    }

    pub fn start(self: &Arc<Self>) {
        self.reload();
        let sched = Arc::clone(self);
        let h = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(15));
            loop {
                ticker.tick().await;
                sched.tick();
            }
        });
        *self.handle.lock().unwrap() = Some(h);
    }

    pub fn stop(&self) {
        if let Some(h) = self.handle.lock().unwrap().take() {
            h.abort();
        }
    }

    pub fn reload(&self) {
        let tasks = self.store.list_tasks();
        let now = Utc::now();
        let mut map = HashMap::new();
        for task in tasks {
            if !task.enabled {
                continue;
            }
            if let Some(next) = compute_next_run(&task, now) {
                map.insert(task.id.clone(), next);
            }
        }
        *self.next_runs.lock().unwrap() = map;
    }

    pub fn next_run_for(&self, task_id: &str) -> Option<DateTime<Utc>> {
        self.next_runs.lock().unwrap().get(task_id).copied()
    }

    fn tick(&self) {
        let now = Utc::now();
        let due_ids: Vec<String> = {
            let map = self.next_runs.lock().unwrap();
            map.iter()
                .filter_map(|(id, ts)| if *ts <= now { Some(id.clone()) } else { None })
                .collect()
        };

        for id in due_ids {
            let Some(task) = self.store.get_task(&id) else {
                self.next_runs.lock().unwrap().remove(&id);
                continue;
            };
            if !task.enabled {
                self.next_runs.lock().unwrap().remove(&id);
                continue;
            }

            if let Some(next) = compute_next_run(&task, now + Duration::seconds(2)) {
                self.next_runs.lock().unwrap().insert(id.clone(), next);
            } else {
                self.next_runs.lock().unwrap().remove(&id);
            }

            info!(task = %task.name, "Triggering scheduled sync");
            if let Err(err) = self.syncer.start_task(&id, "schedule", false) {
                warn!(task = %task.name, %err, "Scheduled sync skipped or failed to start");
            }
        }
    }
}

/// Parses either a standard 5-field Linux cron expression (`min hour dom mon dow`)
/// or a 6-field expression (`sec min hour dom mon dow`) into a `cron::Schedule`.
pub fn parse_cron_expr(raw: &str) -> Result<Schedule> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Cron 表达式不能为空");
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let normalized = match parts.len() {
        5 => format!("0 {trimmed}"),
        6 | 7 => trimmed.to_string(),
        _ => bail!("Cron 表达式需要 5 段（分 时 日 月 周，例如 0 3 * * *）"),
    };
    Schedule::from_str(&normalized)
        .map_err(|e| anyhow::anyhow!("Cron 表达式格式错误（例如 0 3 * * * 表示每天 03:00）：{e}"))
}

pub fn preview_cron_next(raw: &str, count: usize) -> Result<Vec<DateTime<Utc>>> {
    let sched = parse_cron_expr(raw)?;
    let out: Vec<DateTime<Utc>> = sched
        .upcoming(Local)
        .take(count)
        .map(|dt| dt.with_timezone(&Utc))
        .collect();
    Ok(out)
}

pub fn compute_next_run(task: &SyncTask, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
    match task.schedule_type.as_str() {
        "interval" => {
            let mins = task.interval_minutes.max(5) as i64;
            if let Some(last) = task.last_run_at {
                let candidate = last + Duration::minutes(mins);
                if candidate > after {
                    return Some(candidate);
                }
            }
            Some(after + Duration::minutes(mins))
        }
        "cron" => {
            let sched = parse_cron_expr(&task.cron_expr).ok()?;
            let local_after = after.with_timezone(&Local);
            sched
                .after(&local_after)
                .next()
                .map(|dt| dt.with_timezone(&Utc))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_five_field_cron_and_previews_runs() {
        let runs = preview_cron_next("0 3 * * *", 5).unwrap();
        assert_eq!(runs.len(), 5);
        assert!(runs[1] > runs[0]);
        assert!(parse_cron_expr("invalid cron").is_err());
    }
}

