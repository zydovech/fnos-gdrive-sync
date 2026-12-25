use anyhow::{Result, bail};
use chrono::{DateTime, Duration, Local, Utc};
use cron::Schedule;
use std::collections::{BTreeSet, HashMap};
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

fn parse_posix_dow_atom(token: &str) -> Result<u32> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        bail!("星期字段不能为空");
    }
    if let Ok(n) = trimmed.parse::<u32>() {
        if n <= 7 {
            return Ok(n);
        }
        bail!("星期数值必须在 0-7 之间（收到 '{}'）", trimmed);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "sun" | "sunday" => Ok(0),
        "mon" | "monday" => Ok(1),
        "tue" | "tues" | "tuesday" => Ok(2),
        "wed" | "wednesday" => Ok(3),
        "thu" | "thurs" | "thursday" => Ok(4),
        "fri" | "friday" => Ok(5),
        "sat" | "saturday" => Ok(6),
        _ => bail!("无法识别的星期值 '{}'（支持 0-7 或 SUN-SAT）", trimmed),
    }
}

fn posix_dow_to_quartz(d: u32) -> u32 {
    // Standard 5-field Linux/POSIX cron: 0 or 7 = Sunday, 1 = Monday, ..., 6 = Saturday.
    // Quartz (`cron` crate): 1 = Sunday, 2 = Monday, ..., 7 = Saturday.
    if d == 0 || d == 7 { 1 } else { d + 1 }
}

/// Converts a standard 5-field Linux/POSIX day-of-week field (`0`/`7` = Sunday, `1` = Monday .. `6` = Saturday)
/// into the 1-based Quartz day-of-week format expected by the `cron` crate (`1` = Sunday .. `7` = Saturday).
fn normalize_posix_dow(raw_dow: &str) -> Result<String> {
    let dow = raw_dow.trim();
    if dow == "*" || dow == "?" {
        return Ok("*".to_string());
    }

    let mut quartz_days = BTreeSet::new();
    for item in dow.split(',') {
        let item = item.trim();
        if item.is_empty() {
            bail!("星期字段包含空项");
        }
        let mut slash_iter = item.split('/');
        let base = slash_iter.next().unwrap().trim();
        let step_opt = slash_iter.next();
        if slash_iter.next().is_some() {
            bail!("星期字段步长语法错误：'{}'", item);
        }
        let step: usize = match step_opt {
            None => 1,
            Some(s) => {
                let parsed: usize = s
                    .trim()
                    .parse()
                    .map_err(|_| anyhow::anyhow!("星期步长不是有效数字：'{}'", s))?;
                if parsed == 0 || parsed > 7 {
                    bail!("星期步长必须在 1-7 之间（收到 '{}'）", parsed);
                }
                parsed
            }
        };

        if base == "*" || base == "?" {
            for d in (0u32..=6).step_by(step) {
                quartz_days.insert(posix_dow_to_quartz(d));
            }
        } else if let Some((start_raw, end_raw)) = base.split_once('-') {
            if end_raw.contains('-') {
                bail!("星期范围语法错误：'{}'", base);
            }
            let raw_start = parse_posix_dow_atom(start_raw)?;
            let raw_end = parse_posix_dow_atom(end_raw)?;
            let seq: Vec<u32> = if raw_start == raw_end {
                vec![raw_start]
            } else {
                let start = if raw_start == 7 { 0 } else { raw_start };
                if start <= raw_end {
                    (start..=raw_end).collect()
                } else {
                    (start..=6).chain(0..=raw_end).collect()
                }
            };
            for d in seq.into_iter().step_by(step) {
                quartz_days.insert(posix_dow_to_quartz(d));
            }
        } else {
            let d = parse_posix_dow_atom(base)?;
            if step_opt.is_some() {
                let start = if d == 7 { 0 } else { d };
                for day in (start..=6).step_by(step) {
                    quartz_days.insert(posix_dow_to_quartz(day));
                }
            } else {
                quartz_days.insert(posix_dow_to_quartz(d));
            }
        }
    }

    if quartz_days.is_empty() {
        bail!("星期字段不能为空");
    }
    Ok(quartz_days
        .into_iter()
        .map(|d| d.to_string())
        .collect::<Vec<_>>()
        .join(","))
}

/// Parses either a standard 5-field Linux/POSIX cron expression (`min hour dom mon dow`,
/// where `dow` uses `0`/`7` = Sunday, `1` = Monday .. `6` = Saturday)
/// or a 6/7-field Quartz expression (`sec min hour dom mon dow [year]`) into a `cron::Schedule`.
pub fn parse_cron_expr(raw: &str) -> Result<Schedule> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Cron 表达式不能为空");
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let normalized = match parts.len() {
        5 => {
            let dow = normalize_posix_dow(parts[4])
                .map_err(|e| anyhow::anyhow!("Cron 表达式格式错误（例如 30 2 * * 0 表示每周日 02:30）：{e}"))?;
            format!("0 {} {} {} {} {}", parts[0], parts[1], parts[2], parts[3], dow)
        }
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
    use chrono::{Datelike, Timelike, Weekday};

    #[test]
    fn parses_standard_five_field_cron_and_previews_runs() {
        let runs = preview_cron_next("0 3 * * *", 5).unwrap();
        assert_eq!(runs.len(), 5);
        assert!(runs[1] > runs[0]);
        assert!(parse_cron_expr("invalid cron").is_err());
    }

    #[test]
    fn posix_five_field_sunday_zero_and_seven_schedule_on_sunday() {
        for expr in ["30 2 * * 0", "30 2 * * 7", "30 2 * * SUN"] {
            let runs = preview_cron_next(expr, 3).unwrap();
            assert_eq!(runs.len(), 3, "expr={expr}");
            for ts in runs {
                let local = ts.with_timezone(&Local);
                assert_eq!(local.weekday(), Weekday::Sun, "expr={expr}");
                assert_eq!(local.hour(), 2, "expr={expr}");
                assert_eq!(local.minute(), 30, "expr={expr}");
            }
        }
    }

    #[test]
    fn posix_five_field_weekdays_ranges_and_steps_map_accurately() {
        // 1-5 => Monday through Friday (never Sunday or Saturday)
        let weekday_runs = preview_cron_next("0 9 * * 1-5", 10).unwrap();
        for ts in weekday_runs {
            let wd = ts.with_timezone(&Local).weekday();
            assert!(
                matches!(
                    wd,
                    Weekday::Mon | Weekday::Tue | Weekday::Wed | Weekday::Thu | Weekday::Fri
                ),
                "unexpected weekday {wd:?}"
            );
        }

        // 6 => Saturday
        let sat_runs = preview_cron_next("0 4 * * 6", 2).unwrap();
        for ts in sat_runs {
            assert_eq!(ts.with_timezone(&Local).weekday(), Weekday::Sat);
        }

        // 5-7, 5-0, FRI-SUN => Friday, Saturday, Sunday
        for expr in ["0 8 * * 5-7", "0 8 * * 5-0", "0 8 * * FRI-SUN"] {
            let runs = preview_cron_next(expr, 6).unwrap();
            for ts in runs {
                let wd = ts.with_timezone(&Local).weekday();
                assert!(
                    matches!(wd, Weekday::Fri | Weekday::Sat | Weekday::Sun),
                    "expr={expr} got {wd:?}"
                );
            }
        }

        // Edge cases & invalid values
        assert_eq!(normalize_posix_dow("7-7").unwrap(), "1");
        assert_eq!(normalize_posix_dow("0,6").unwrap(), "1,7");
        assert_eq!(normalize_posix_dow("1-5/2").unwrap(), "2,4,6");
        assert_eq!(normalize_posix_dow("*/2").unwrap(), "1,3,5,7");
        assert!(parse_cron_expr("30 2 * * 8").is_err());
        assert!(parse_cron_expr("30 2 * * 0/0").is_err());
        assert!(parse_cron_expr("30 2 * * foo").is_err());
    }
}

