use chrono::{DateTime, Utc};
use globset::{Glob, GlobSet, GlobSetBuilder};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tracing::{info, warn};

use crate::models::{SyncTask, build_exclude_patterns};
use crate::store::Store;
use crate::syncer::SyncManager;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatcherStatus {
    pub active_tasks: usize,
    pub watched_paths: Vec<String>,
    pub last_event_at: Option<DateTime<Utc>>,
    pub last_event_path: String,
    pub errors: Vec<String>,
}

struct WatchedTaskEntry {
    task_id: String,
    task_name: String,
    root: PathBuf,
    debounce_sec: u64,
    excludes: GlobSet,
}

pub struct FileWatcher {
    store: Arc<Store>,
    syncer: Arc<SyncManager>,
    inner: Mutex<WatcherInner>,
}

struct WatcherInner {
    _watcher: Option<RecommendedWatcher>,
    tasks: Vec<WatchedTaskEntry>,
    debounce_handles: HashMap<String, JoinHandle<()>>,
    event_loop: Option<JoinHandle<()>>,
    last_event_at: Option<DateTime<Utc>>,
    last_event_path: String,
    errors: Vec<String>,
}

impl FileWatcher {
    pub fn new(store: Arc<Store>, syncer: Arc<SyncManager>) -> Arc<Self> {
        Arc::new(Self {
            store,
            syncer,
            inner: Mutex::new(WatcherInner {
                _watcher: None,
                tasks: Vec::new(),
                debounce_handles: HashMap::new(),
                event_loop: None,
                last_event_at: None,
                last_event_path: String::new(),
                errors: Vec::new(),
            }),
        })
    }

    pub fn reload(self: &Arc<Self>) {
        // Cancel existing watcher and pending debounce tasks cleanly.
        {
            let mut st = self.inner.lock().unwrap();
            st._watcher = None;
            if let Some(h) = st.event_loop.take() {
                h.abort();
            }
            for (_, h) in st.debounce_handles.drain() {
                h.abort();
            }
            st.tasks.clear();
            st.errors.clear();
        }

        let tasks: Vec<SyncTask> = self
            .store
            .list_tasks()
            .into_iter()
            .filter(|t| t.enabled && t.watch_enabled && t.direction == "upload")
            .collect();

        if tasks.is_empty() {
            return;
        }

        let (tx, mut rx) = mpsc::unbounded_channel::<notify::Result<Event>>();
        let watcher_res = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        });

        let mut watcher = match watcher_res {
            Ok(w) => w,
            Err(err) => {
                warn!(%err, "Failed to initialize fsnotify watcher");
                self.inner
                    .lock()
                    .unwrap()
                    .errors
                    .push(format!("初始化文件监控失败: {err}"));
                return;
            }
        };

        let mut entries = Vec::new();
        let mut errors = Vec::new();

        for t in tasks {
            match self.store.validate_local_path(&t.local_path, true) {
                Ok(resolved) => {
                    if let Err(err) = watcher.watch(&resolved, RecursiveMode::Recursive) {
                        let msg = format!("监控目录 {} 失败: {err}", resolved.display());
                        warn!("{msg}");
                        errors.push(msg);
                    } else {
                        let excludes = build_globset(&build_exclude_patterns(
                            &t.exclude_presets,
                            &t.exclude_custom,
                        ));
                        info!(task = %t.name, path = %resolved.display(), "Real-time watching directory");
                        entries.push(WatchedTaskEntry {
                            task_id: t.id,
                            task_name: t.name,
                            root: resolved,
                            debounce_sec: t.watch_debounce_sec.max(5) as u64,
                            excludes,
                        });
                    }
                }
                Err(err) => {
                    errors.push(format!("任务「{}」监控未启用：{}", t.name, err));
                }
            }
        }

        let this = Arc::clone(self);
        let loop_handle = tokio::spawn(async move {
            while let Some(res) = rx.recv().await {
                if let Ok(event) = res {
                    this.handle_fs_event(event);
                }
            }
        });

        let mut st = self.inner.lock().unwrap();
        st._watcher = Some(watcher);
        st.tasks = entries;
        st.errors = errors;
        st.event_loop = Some(loop_handle);
    }

    pub fn stop(&self) {
        let mut st = self.inner.lock().unwrap();
        st._watcher = None;
        if let Some(h) = st.event_loop.take() {
            h.abort();
        }
        for (_, h) in st.debounce_handles.drain() {
            h.abort();
        }
    }

    pub fn status(&self) -> WatcherStatus {
        let st = self.inner.lock().unwrap();
        WatcherStatus {
            active_tasks: st.tasks.len(),
            watched_paths: st
                .tasks
                .iter()
                .map(|t| t.root.to_string_lossy().to_string())
                .collect(),
            last_event_at: st.last_event_at,
            last_event_path: st.last_event_path.clone(),
            errors: st.errors.clone(),
        }
    }

    fn handle_fs_event(self: &Arc<Self>, event: Event) {
        match event.kind {
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) => {}
            _ => return,
        }

        let mut triggered: Vec<(String, String, u64, String)> = Vec::new();
        {
            let mut st = self.inner.lock().unwrap();
            let mut latest_path: Option<String> = None;
            for changed_path in &event.paths {
                for entry in &st.tasks {
                    if let Ok(rel) = changed_path.strip_prefix(&entry.root) {
                        if is_excluded(rel, &entry.excludes) {
                            continue;
                        }
                        let display = changed_path.to_string_lossy().to_string();
                        latest_path = Some(display.clone());
                        triggered.push((
                            entry.task_id.clone(),
                            entry.task_name.clone(),
                            entry.debounce_sec,
                            display,
                        ));
                    }
                }
            }
            if let Some(p) = latest_path {
                st.last_event_at = Some(Utc::now());
                st.last_event_path = p;
            }
        }

        for (task_id, task_name, debounce_sec, path_str) in triggered {
            self.schedule_debounced_sync(task_id, task_name, debounce_sec, path_str);
        }
    }

    fn schedule_debounced_sync(
        self: &Arc<Self>,
        task_id: String,
        task_name: String,
        debounce_sec: u64,
        path_str: String,
    ) {
        let syncer = Arc::clone(&self.syncer);
        let tid_clone = task_id.clone();
        let name_clone = task_name.clone();

        syncer.broadcast_watcher_event(format!(
            "检测到文件变动（{}），将在 {} 秒防抖后自动同步「{}」",
            Path::new(&path_str)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or(path_str),
            debounce_sec,
            task_name
        ));

        let handle = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(debounce_sec)).await;
            info!(task = %name_clone, "Debounced file watcher triggering sync");
            let _ = syncer.start_task(&tid_clone, "watch", false);
        });

        let mut st = self.inner.lock().unwrap();
        if let Some(prev) = st.debounce_handles.insert(task_id, handle) {
            prev.abort();
        }
    }
}

fn build_globset(patterns: &[String]) -> GlobSet {
    let mut builder = GlobSetBuilder::new();
    for raw in patterns {
        let pat = raw.trim();
        if pat.is_empty() {
            continue;
        }
        if let Ok(g) = Glob::new(pat) {
            builder.add(g);
        }
        // Also match basename-only patterns like ".DS_Store" or "*.tmp" at any depth.
        if !pat.contains('/') {
            if let Ok(g) = Glob::new(&format!("**/{pat}")) {
                builder.add(g);
            }
        }
    }
    builder.build().unwrap_or_else(|_| GlobSet::empty())
}

fn is_excluded(rel: &Path, excludes: &GlobSet) -> bool {
    if excludes.is_match(rel) {
        return true;
    }
    if let Some(name) = rel.file_name() {
        if excludes.is_match(name) {
            return true;
        }
    }
    false
}
