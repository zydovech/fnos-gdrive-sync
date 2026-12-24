mod fnos_api;
mod models;
mod rclone;
mod scheduler;
mod server;
mod store;
mod syncer;
mod watcher;

use anyhow::{Context, Result, bail};
use clap::Parser;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use tokio::net::{TcpListener, UnixListener};
use tracing::{error, info, warn};

use crate::fnos_api::FnosOpenApiClient;
use crate::models::{APP_NAME, APP_VERSION, GATEWAY_PREFIX, RuntimeOptions};
use crate::rclone::RcloneClient;
use crate::scheduler::Scheduler;
use crate::server::{AppState, build_router};
use crate::store::Store;
use crate::syncer::SyncManager;
use crate::watcher::FileWatcher;

#[derive(Parser, Debug)]
#[command(name = APP_NAME, version = APP_VERSION, about = "飞牛 fnOS Google Drive 同步服务")]
struct Cli {
    /// 持久数据目录（默认读取 TRIM_PKGVAR 或 ./data）
    #[arg(long, env = "TRIM_PKGVAR", default_value = "./data")]
    data_dir: String,

    /// rclone 可执行文件路径
    #[arg(long, env = "RCLONE_BIN", default_value = "rclone")]
    rclone_bin: String,

    /// 飞牛统一网关 Unix Socket 路径（例如 /var/apps/fngdrivesync/target/app.sock）
    #[arg(long, env = "SOCKET_PATH")]
    socket: Option<String>,

    /// 飞牛开放 API Unix Socket 路径（默认 /var/run/trim_open_gateway_apiscope.socket）
    #[arg(long, env = "TRIM_OPENAPI_SOCKET")]
    openapi_socket: Option<String>,

    /// 可选直连 HTTP 监听地址（例如 0.0.0.0:18456 或 127.0.0.1:18456）
    #[arg(long, env = "HTTP_ADDR")]
    http: Option<String>,

    /// 统一网关 URL 前缀
    #[arg(long, env = "GATEWAY_PREFIX", default_value = GATEWAY_PREFIX)]
    gateway_prefix: String,

    /// 飞牛授权的可访问目录列表（冒号分隔）
    #[arg(long, env = "TRIM_DATA_ACCESSIBLE_PATHS", default_value = "")]
    accessible_paths: String,

    /// 飞牛应用共享数据目录列表（冒号分隔）
    #[arg(long, env = "TRIM_DATA_SHARE_PATHS", default_value = "")]
    share_paths: String,

    /// 本地开发/调试模式（当未传入 TRIM_* 目录时自动创建 data/local-sync）
    #[arg(long, env = "DEV_MODE", default_value_t = false)]
    dev: bool,
}

fn split_colon_paths(raw: &str) -> Vec<String> {
    raw.split(':')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();
    if cli.socket.is_none() && cli.http.is_none() {
        bail!("必须至少指定 --socket 或 --http 监听地址之一");
    }

    let opts = RuntimeOptions {
        data_dir: cli.data_dir,
        rclone_bin: cli.rclone_bin,
        socket_path: cli.socket.filter(|s| !s.trim().is_empty()),
        http_addr: cli.http.filter(|s| !s.trim().is_empty()),
        gateway_prefix: cli.gateway_prefix,
        accessible_paths: split_colon_paths(&cli.accessible_paths),
        share_paths: split_colon_paths(&cli.share_paths),
        dev_mode: cli.dev,
    };

    let store = Arc::new(Store::new(&opts)?);
    let fnos_api = FnosOpenApiClient::new(cli.openapi_socket);
    if fnos_api.is_available() {
        match fnos_api.get_shared_accessible_folders().await {
            Ok(paths) => {
                info!(count = paths.len(), "Loaded live fnOS shared accessible folders");
                store.set_dynamic_roots(paths);
            }
            Err(err) => {
                warn!(%err, "Failed to query initial fnOS shared accessible folders");
            }
        }
    }

    let rclone = RcloneClient::new(opts.rclone_bin.clone());
    let rclone_version = match rclone.version().await {
        Ok(v) => v,
        Err(err) => {
            warn!(%err, "Unable to query rclone version at startup");
            "未检测到 rclone".to_string()
        }
    };

    info!(
        version = APP_VERSION,
        rclone = %rclone_version,
        data_dir = %store.data_dir().display(),
        fnos_open_api = fnos_api.is_available(),
        roots = ?store.allowed_roots(),
        "Starting fngdrivesync service"
    );

    let syncer = SyncManager::new(Arc::clone(&store), rclone.clone());
    let scheduler = Scheduler::new(Arc::clone(&store), Arc::clone(&syncer));
    let watcher = FileWatcher::new(Arc::clone(&store), Arc::clone(&syncer));

    scheduler.start();
    watcher.reload();

    let state = Arc::new(AppState {
        store: Arc::clone(&store),
        fnos_api,
        rclone,
        syncer: Arc::clone(&syncer),
        scheduler: Arc::clone(&scheduler),
        watcher: Arc::clone(&watcher),
        oauth_sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
        gateway_prefix: opts.gateway_prefix.clone(),
        rclone_version,
        dev_mode: opts.dev_mode,
    });

    let mut handles = Vec::new();
    let socket_cleanup_path = opts.socket_path.clone();

    if let Some(sock_path) = opts.socket_path {
        let p = Path::new(&sock_path);
        if p.exists() {
            let _ = fs::remove_file(p);
        }
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        let listener = UnixListener::bind(p)
            .with_context(|| format!("监听统一网关 Unix Socket 失败: {sock_path}"))?;
        // Allow fnOS unified gateway proxy process to connect to our Unix socket.
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o666));
        info!(socket = %sock_path, prefix = %opts.gateway_prefix, "Listening on fnOS Unified Gateway socket");

        let router = build_router(Arc::clone(&state), !opts.dev_mode);
        handles.push(tokio::spawn(async move {
            if let Err(err) = axum::serve(listener, router).await {
                error!(%err, "Unix socket server error");
            }
        }));
    }

    if let Some(http_addr) = opts.http_addr {
        let listener = TcpListener::bind(&http_addr)
            .await
            .with_context(|| format!("监听 HTTP 端口失败: {http_addr}"))?;
        info!(addr = %http_addr, "Listening on HTTP address");

        let router = build_router(Arc::clone(&state), false);
        handles.push(tokio::spawn(async move {
            if let Err(err) = axum::serve(listener, router).await {
                error!(%err, "HTTP server error");
            }
        }));
    }

    wait_for_shutdown_signal().await;
    info!("Shutdown signal received, stopping background workers...");

    scheduler.stop();
    watcher.stop();
    syncer.stop_all_syncs();

    for h in handles {
        h.abort();
    }
    if let Some(sock) = socket_cleanup_path {
        let _ = fs::remove_file(sock);
    }
    info!("fngdrivesync exited cleanly");
    Ok(())
}

async fn wait_for_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
