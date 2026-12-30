use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Redirect, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{delete, get, post, put},
};
use chrono::Utc;
use futures_util::stream::Stream;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::convert::Infallible;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

use crate::fnos_api::FnosOpenApiClient;
use crate::models::{
    APP_DISPLAY_NAME, APP_NAME, APP_VERSION, BUILTIN_EXCLUDE_PRESETS, GlobalSettings,
    OAUTH_REDIRECT_URI, ProxyConfig, RemoteAccount, RemoteAccountView, SyncTask,
    normalize_conflict_resolve,
};
use crate::quick_oauth::QuickOAuthManager;
use crate::rclone::{
    RcloneClient, build_oauth_url, build_oauth_url_with_redirect, exchange_oauth_code,
    exchange_oauth_code_with_redirect, test_proxy, validate_rclone_token_json,
    validate_service_account_json,
};
use crate::scheduler::{Scheduler, parse_cron_expr, preview_cron_next};
use crate::store::{Store, atomic_write_file, new_short_id};
use crate::syncer::{RunOptions, SyncManager};
use crate::updater::Updater;
use crate::watcher::FileWatcher;

#[derive(RustEmbed)]
#[folder = "web/"]
struct WebAssets;

#[derive(Clone, Debug)]
pub struct PendingOAuthSession {
    pub display_name: String,
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
    pub root_folder_id: String,
    pub team_drive: String,
    pub created_at: Instant,
}

pub struct AppState {
    pub store: Arc<Store>,
    pub fnos_api: FnosOpenApiClient,
    pub rclone: RcloneClient,
    pub syncer: Arc<SyncManager>,
    pub scheduler: Arc<Scheduler>,
    pub watcher: Arc<FileWatcher>,
    pub updater: Arc<Updater>,
    pub quick_oauth: Arc<QuickOAuthManager>,
    pub oauth_sessions: Mutex<HashMap<String, PendingOAuthSession>>,
    pub gateway_prefix: String,
    pub rclone_version: String,
    pub dev_mode: bool,
}

pub fn build_router(state: Arc<AppState>, require_gateway_admin: bool) -> Router {
    let prefix = state.gateway_prefix.trim_end_matches('/').to_string();
    let prefix_slash = format!("{prefix}/");

    let api_and_ui = Router::new()
        .route("/api/system/info", get(api_system_info))
        .route("/api/fs/roots", get(api_fs_roots))
        .route("/api/fs/list", get(api_fs_list))
        .route("/api/fs/mkdir", post(api_fs_mkdir))
        .route("/api/fnos/folders/refresh", post(api_fnos_refresh_folders))
        .route("/api/fnos/folders", delete(api_fnos_delete_folder))
        .route("/api/settings", get(api_get_settings).put(api_save_settings))
        .route("/api/proxy/test", post(api_proxy_test))
        .route("/api/update/status", get(api_update_status))
        .route("/api/update/check", post(api_update_check))
        .route("/api/update/apply", post(api_update_apply))
        .route("/api/update/download-fpk", get(api_update_download_fpk))
        .route("/api/accounts", get(api_list_accounts))
        .route("/api/oauth/quick/start", post(api_oauth_quick_start))
        .route("/api/oauth/quick/complete", post(api_oauth_quick_complete))
        .route("/api/oauth/quick/status/{id}", get(api_oauth_quick_status))
        .route("/api/oauth/start", post(api_oauth_start))
        .route("/api/oauth/callback", get(api_oauth_callback))
        .route("/api/accounts/oauth/url", post(api_oauth_url))
        .route("/api/accounts/oauth/exchange", post(api_oauth_exchange))
        .route("/api/accounts/token", post(api_account_token))
        .route("/api/accounts/service-account", post(api_account_sa))
        .route("/api/accounts/{id}", delete(api_delete_account))
        .route("/api/accounts/{id}/test", post(api_test_account))
        .route("/api/accounts/{id}/dirs", get(api_account_dirs))
        .route("/api/accounts/{id}/mkdir", post(api_account_mkdir))
        .route("/api/tasks", get(api_list_tasks).post(api_create_task))
        .route(
            "/api/tasks/{id}",
            put(api_update_task).delete(api_delete_task),
        )
        .route("/api/tasks/{id}/run", post(api_run_task))
        .route("/api/tasks/{id}/stop", post(api_stop_task))
        .route("/api/cron/preview", post(api_cron_preview))
        .route("/api/progress", get(api_get_progress))
        .route("/api/runs", get(api_list_runs).delete(api_clear_runs))
        .route("/api/runs/{id}/log", get(api_get_run_log))
        .route("/api/events", get(api_sse_events))
        .fallback(serve_static_asset)
        .with_state(Arc::clone(&state));

    let redirect_target = prefix_slash.clone();
    let mut root = Router::new()
        .route(
            &prefix,
            get(move || async move { Redirect::permanent(&redirect_target) }),
        )
        .nest(&prefix, api_and_ui.clone())
        .merge(api_and_ui);

    if require_gateway_admin {
        root = root.layer(middleware::from_fn(gateway_admin_guard));
    }

    root
}

async fn gateway_admin_guard(req: Request, next: Next) -> Response {
    let is_admin = req
        .headers()
        .get("x-trim-isadmin")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    if !is_admin {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "权限不足：仅限飞牛 NAS 管理员访问 Google Drive 同步管理面板"
            })),
        )
            .into_response();
    }

    next.run(req).await
}

async fn serve_static_asset(uri: Uri) -> Response {
    let mut path = uri.path().trim_start_matches('/');
    if path.is_empty() {
        path = "index.html";
    }
    if let Some(file) = WebAssets::get(path) {
        let mime = if path.ends_with(".mjs") || path.ends_with(".js") {
            "application/javascript; charset=utf-8".to_string()
        } else {
            mime_guess::from_path(path)
                .first_or_octet_stream()
                .to_string()
        };
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime)
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::from(file.data.into_owned()))
            .unwrap();
    }
    // SPA fallback to index.html for non-API routes
    if !path.starts_with("api/") {
        if let Some(index) = WebAssets::get("index.html") {
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                .header(header::CACHE_CONTROL, "no-cache")
                .body(Body::from(index.data.into_owned()))
                .unwrap();
        }
    }
    (StatusCode::NOT_FOUND, Json(json!({ "error": "资源不存在" }))).into_response()
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<serde_json::Value>) {
    (status, Json(json!({ "error": msg.into() })))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FsEntry {
    name: String,
    path: String,
    semantic_path: String,
    source: String,
    removable: bool,
    is_dir: bool,
}

async fn sync_fnos_roots(state: &AppState) {
    if state.fnos_api.is_available() {
        if let Ok(paths) = state.fnos_api.get_shared_accessible_folders().await {
            state.store.set_dynamic_roots(paths);
        }
    }
}

async fn build_enriched_roots(state: &AppState) -> Vec<FsEntry> {
    let raw_entries = state.store.root_entries();
    let paths: Vec<String> = raw_entries.iter().map(|(p, _, _)| p.clone()).collect();
    let semantic_map = state.fnos_api.convert_paths(&paths, "zh-CN").await;

    raw_entries
        .into_iter()
        .map(|(p, src, removable)| {
            let semantic = semantic_map.get(&p).cloned().unwrap_or_else(|| p.clone());
            let name = std::path::Path::new(&semantic)
                .file_name()
                .or_else(|| std::path::Path::new(&p).file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| semantic.clone());
            FsEntry {
                name,
                path: p,
                semantic_path: semantic,
                source: src.to_string(),
                removable,
                is_dir: true,
            }
        })
        .collect()
}

// --- System & Filesystem Endpoints ---

async fn api_system_info(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    sync_fnos_roots(&state).await;
    let trim_user = headers
        .get("x-trim-username")
        .and_then(|v| v.to_str().ok())
        .unwrap_or(if state.dev_mode { "本地调试管理员" } else { "管理员" });
    let via_gateway = headers.contains_key("x-trim-userid");
    let settings = state.store.get_settings();
    let root_details = build_enriched_roots(&state).await;

    Json(json!({
        "appName": APP_NAME,
        "displayName": APP_DISPLAY_NAME,
        "version": APP_VERSION,
        "rcloneVersion": state.rclone_version,
        "username": trim_user,
        "viaGateway": via_gateway,
        "fnosOpenApiAvailable": state.fnos_api.is_available(),
        "allowedRoots": state.store.allowed_roots(),
        "rootDetails": root_details,
        "watcher": state.watcher.status(),
        "activeCount": state.syncer.active_progress().len(),
        "accountCount": state.store.list_accounts().len(),
        "taskCount": state.store.list_tasks().len(),
        "proxyEnabled": settings.proxy.enabled,
        "proxyMasked": settings.proxy.masked_url(),
        "updateStatus": state.updater.status(),
        "excludePresets": BUILTIN_EXCLUDE_PRESETS,
    }))
}

async fn api_fs_roots(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    sync_fnos_roots(&state).await;
    let roots = build_enriched_roots(&state).await;
    Json(json!({
        "roots": roots,
        "fnosOpenApiAvailable": state.fnos_api.is_available()
    }))
}

async fn api_fnos_refresh_folders(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    sync_fnos_roots(&state).await;
    state.watcher.reload();
    let roots = build_enriched_roots(&state).await;
    state.syncer.broadcast_state_changed("folders");
    Json(json!({
        "ok": true,
        "roots": roots,
        "fnosOpenApiAvailable": state.fnos_api.is_available()
    }))
}

#[derive(Deserialize)]
struct DeleteFnosFolderReq {
    path: String,
}

async fn api_fnos_delete_folder(
    State(state): State<Arc<AppState>>,
    Json(req): Json<DeleteFnosFolderReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let target = req.path.trim();
    if target.is_empty() {
        return Err(err_resp(StatusCode::BAD_REQUEST, "目录路径不能为空"));
    }
    if !state.fnos_api.is_available() {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            "当前未连接飞牛开放 API，请在「应用中心 → 应用设置 → 文件夹权限」中管理授权目录",
        ));
    }
    state
        .fnos_api
        .del_shared_accessible_folder(target)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;

    sync_fnos_roots(&state).await;
    state.watcher.reload();
    let roots = build_enriched_roots(&state).await;
    state.syncer.broadcast_state_changed("folders");
    Ok(Json(json!({ "ok": true, "roots": roots })))
}

#[derive(Deserialize)]
struct FsListQuery {
    path: String,
}

async fn api_fs_list(
    State(state): State<Arc<AppState>>,
    Query(q): Query<FsListQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let resolved = match state.store.validate_local_path(&q.path, true) {
        Ok(r) => r,
        Err(_) => {
            sync_fnos_roots(&state).await;
            state
                .store
                .validate_local_path(&q.path, true)
                .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?
        }
    };

    let read_dir = fs::read_dir(&resolved)
        .map_err(|e| err_resp(StatusCode::FORBIDDEN, format!("无法读取目录内容: {e}")))?;

    let mut entries = Vec::new();
    for item in read_dir.flatten() {
        let Ok(ft) = item.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let name = item.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path_str = item.path().to_string_lossy().to_string();
        entries.push(FsEntry {
            name,
            semantic_path: path_str.clone(),
            path: path_str,
            source: "subdir".to_string(),
            removable: false,
            is_dir: true,
        });
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    let parent = resolved.parent().and_then(|p| {
        let ps = p.to_string_lossy().to_string();
        if state.store.validate_local_path(&ps, true).is_ok() {
            Some(ps)
        } else {
            None
        }
    });

    let cur_str = resolved.to_string_lossy().to_string();
    let sem_map = state
        .fnos_api
        .convert_paths(&[cur_str.clone()], "zh-CN")
        .await;
    let semantic_cur = sem_map
        .get(&cur_str)
        .cloned()
        .unwrap_or_else(|| cur_str.clone());

    Ok(Json(json!({
        "path": cur_str,
        "semanticPath": semantic_cur,
        "parent": parent,
        "entries": entries
    })))
}

#[derive(Deserialize)]
struct FsMkdirReq {
    parent: String,
    name: String,
}

async fn api_fs_mkdir(
    State(state): State<Arc<AppState>>,
    Json(req): Json<FsMkdirReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let name = req.name.trim();
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err(err_resp(StatusCode::BAD_REQUEST, "文件夹名称不合法"));
    }
    let parent = match state.store.validate_local_path(&req.parent, true) {
        Ok(r) => r,
        Err(_) => {
            sync_fnos_roots(&state).await;
            state
                .store
                .validate_local_path(&req.parent, true)
                .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?
        }
    };
    let target = parent.join(name);
    let valid_target = state
        .store
        .validate_local_path(&target.to_string_lossy(), false)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;

    fs::create_dir_all(&valid_target)
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("创建文件夹失败: {e}")))?;

    Ok(Json(json!({
        "ok": true,
        "path": valid_target.to_string_lossy()
    })))
}

// --- Settings & Proxy ---

async fn api_get_settings(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.store.get_settings().sanitized())
}

async fn api_save_settings(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<GlobalSettings>,
) -> Result<Json<GlobalSettings>, (StatusCode, Json<serde_json::Value>)> {
    let saved = state
        .store
        .save_settings(payload)
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    state.syncer.broadcast_state_changed("settings");
    Ok(Json(saved.sanitized()))
}

async fn api_proxy_test(
    State(state): State<Arc<AppState>>,
    Json(mut proxy_cfg): Json<ProxyConfig>,
) -> impl IntoResponse {
    if proxy_cfg.password == "__KEEP__" {
        proxy_cfg.password = state.store.get_settings().proxy.password;
    }
    let result = test_proxy(&proxy_cfg).await;
    Json(result)
}

// --- Software Auto-Update ---

async fn api_update_status(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.updater.status())
}

async fn api_update_check(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    match state.updater.check_for_update().await {
        Ok(status) => Ok(Json(json!(status))),
        Err(err) => Err(err_resp(StatusCode::BAD_GATEWAY, err.to_string())),
    }
}

async fn api_update_apply(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    match state.updater.apply_update(true).await {
        Ok(status) => Ok(Json(json!({
            "ok": true,
            "restarting": true,
            "status": status
        }))),
        Err(err) => Err(err_resp(StatusCode::BAD_REQUEST, err.to_string())),
    }
}

async fn api_update_download_fpk(
    State(state): State<Arc<AppState>>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let (raw_name, content_len, resp) = state
        .updater
        .open_fpk_download()
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;

    let safe_name: String = raw_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    let filename = if safe_name.ends_with(".fpk") {
        safe_name
    } else {
        format!("{APP_NAME}-latest.fpk")
    };

    let stream = resp
        .bytes_stream()
        .map(|chunk| chunk.map_err(std::io::Error::other));

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .header(header::CACHE_CONTROL, "no-store");

    if let Some(len) = content_len {
        builder = builder.header(header::CONTENT_LENGTH, len.to_string());
    }

    Ok(builder.body(Body::from_stream(stream)).unwrap())
}

// --- Google Drive Accounts ---

async fn api_list_accounts(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let views: Vec<RemoteAccountView> = state
        .store
        .list_accounts()
        .into_iter()
        .map(|a| a.to_view())
        .collect();
    Json(json!({ "accounts": views }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuickOAuthStartReq {
    #[serde(default)]
    display_name: String,
}

async fn api_oauth_quick_start(
    State(state): State<Arc<AppState>>,
    Json(req): Json<QuickOAuthStartReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let started = state
        .quick_oauth
        .start_session(req.display_name)
        .await
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({
        "sessionId": started.session_id,
        "authUrl": started.auth_url
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuickOAuthCompleteReq {
    session_id: String,
    callback_input: String,
}

async fn api_oauth_quick_complete(
    State(state): State<Arc<AppState>>,
    Json(req): Json<QuickOAuthCompleteReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let account = state
        .quick_oauth
        .complete_session(&req.session_id, &req.callback_input)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({
        "ok": true,
        "account": account
    })))
}

async fn api_oauth_quick_status(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    Json(state.quick_oauth.session_status(&id).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthStartReq {
    #[serde(default)]
    display_name: String,
    client_id: String,
    client_secret: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    root_folder_id: String,
    #[serde(default)]
    team_drive: String,
}

async fn api_oauth_start(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OAuthStartReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let cid = req.client_id.trim();
    let csec = req.client_secret.trim();
    if cid.is_empty() || csec.is_empty() {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            "请先填写 Google OAuth Client ID 与 Client Secret",
        ));
    }

    let redirect_uri = if req.redirect_uri.trim().is_empty() {
        OAUTH_REDIRECT_URI.to_string()
    } else {
        let trimmed = req.redirect_uri.trim();
        let parsed = url::Url::parse(trimmed)
            .map_err(|_| err_resp(StatusCode::BAD_REQUEST, "回调地址不是合法 URL"))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err(err_resp(StatusCode::BAD_REQUEST, "回调地址仅支持 http 或 https"));
        }
        trimmed.to_string()
    };

    let csrf_state = format!("{}{}", new_short_id(), new_short_id());
    let auth_url = build_oauth_url_with_redirect(cid, &csrf_state, &redirect_uri)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;

    {
        let mut sessions = state.oauth_sessions.lock().unwrap();
        let now = Instant::now();
        sessions.retain(|_, v| now.duration_since(v.created_at) < Duration::from_secs(900));
        sessions.insert(
            csrf_state.clone(),
            PendingOAuthSession {
                display_name: req.display_name.trim().to_string(),
                client_id: cid.to_string(),
                client_secret: csec.to_string(),
                redirect_uri: redirect_uri.clone(),
                root_folder_id: req.root_folder_id.trim().to_string(),
                team_drive: req.team_drive.trim().to_string(),
                created_at: now,
            },
        );
    }

    Ok(Json(json!({
        "url": auth_url,
        "state": csrf_state,
        "redirectUri": redirect_uri
    })))
}

#[derive(Deserialize)]
struct OAuthCallbackQuery {
    #[serde(default)]
    code: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    error: String,
}

async fn api_oauth_callback(
    State(state): State<Arc<AppState>>,
    Query(q): Query<OAuthCallbackQuery>,
) -> Response {
    if !q.error.trim().is_empty() {
        return oauth_popup_html(
            false,
            &format!("Google 授权未完成：{}", q.error.trim()),
            "",
        );
    }
    if q.state.trim().is_empty() || q.code.trim().is_empty() {
        return oauth_popup_html(false, "缺少授权参数（code 或 state），请重试。", "");
    }

    let pending = {
        let mut sessions = state.oauth_sessions.lock().unwrap();
        sessions.remove(q.state.trim())
    };
    let Some(sess) = pending else {
        return oauth_popup_html(
            false,
            "授权会话已过期或无效，请回到主页面重新点击「授权登录 Google Drive」。",
            "",
        );
    };
    if Instant::now().duration_since(sess.created_at) > Duration::from_secs(900) {
        return oauth_popup_html(false, "授权超时（超过 15 分钟），请重新发起登录。", "");
    }

    let settings = state.store.get_settings();
    let (token_json, email) = match exchange_oauth_code_with_redirect(
        &settings.proxy,
        &sess.client_id,
        &sess.client_secret,
        &q.code,
        &sess.redirect_uri,
    )
    .await
    {
        Ok(res) => res,
        Err(err) => {
            return oauth_popup_html(false, &err.to_string(), "");
        }
    };

    let display_name = if !sess.display_name.is_empty() {
        sess.display_name
    } else if !email.is_empty() {
        email.clone()
    } else {
        "Google Drive".to_string()
    };

    let now = Utc::now();
    let acc = match state.store.save_account(RemoteAccount {
        id: String::new(),
        remote_name: String::new(),
        display_name: display_name.clone(),
        auth_type: "oauth".to_string(),
        client_id: sess.client_id,
        client_secret: sess.client_secret,
        token_json,
        service_account_file: String::new(),
        root_folder_id: sess.root_folder_id,
        team_drive: sess.team_drive,
        email: email.clone(),
        quota: None,
        created_at: now,
        updated_at: now,
    }) {
        Ok(a) => a,
        Err(err) => {
            return oauth_popup_html(false, &format!("保存账号配置失败：{err}"), "");
        }
    };

    if let Ok(quota) = state
        .rclone
        .about(state.store.rclone_conf(), &settings.proxy, &acc.remote_name)
        .await
    {
        let _ = state.store.update_account_quota(&acc.id, Some(quota), None);
    }

    state.syncer.broadcast_state_changed("accounts");
    oauth_popup_html(
        true,
        &format!(
            "已成功授权登录 Google Drive{}",
            if email.is_empty() {
                String::new()
            } else {
                format!("（{email}）")
            }
        ),
        &display_name,
    )
}

fn oauth_popup_html(ok: bool, message: &str, display_name: &str) -> Response {
    let payload = json!({
        "type": "fngdrivesync:google-oauth-done",
        "ok": ok,
        "message": message,
        "displayName": display_name,
    });
    let safe_msg = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let title = if ok { "Google Drive 授权成功" } else { "Google Drive 授权失败" };
    let color = if ok { "#059669" } else { "#dc2626" };
    let html = format!(
        r#"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>{title}</title>
  <style>
    body {{ font-family: -apple-system, BlinkMacSystemFont, "PingFang SC", sans-serif; display:flex; align-items:center; justify-content:center; min-height:100vh; margin:0; background:#f8fafc; color:#0f172a; }}
    .card {{ background:#fff; border:1px solid #e2e8f0; border-radius:14px; padding:28px 32px; max-width:420px; text-align:center; box-shadow:0 10px 28px rgba(15,23,42,.08); }}
    h1 {{ font-size:18px; margin:0 0 10px; color:{color}; }}
    p {{ font-size:13.5px; color:#475569; margin:0 0 18px; line-height:1.6; }}
    button {{ background:#2563eb; color:#fff; border:none; border-radius:8px; padding:8px 20px; font-size:13.5px; cursor:pointer; }}
  </style>
</head>
<body>
  <div class="card">
    <h1>{title}</h1>
    <p>{safe_msg}</p>
    <button onclick="window.close()">返回同步面板</button>
  </div>
  <script>
    try {{
      if (window.opener && !window.opener.closed) {{
        window.opener.postMessage({payload}, window.location.origin);
        if ({ok_js}) setTimeout(() => window.close(), 700);
      }}
    }} catch (_) {{}}
  </script>
</body>
</html>"#,
        ok_js = if ok { "true" } else { "false" }
    );

    Response::builder()
        .status(if ok { StatusCode::OK } else { StatusCode::BAD_REQUEST })
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Body::from(html))
        .unwrap()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthUrlReq {
    client_id: String,
}

async fn api_oauth_url(
    Json(req): Json<OAuthUrlReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let url = build_oauth_url(&req.client_id, &new_short_id())
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({ "url": url })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthExchangeReq {
    display_name: String,
    client_id: String,
    client_secret: String,
    code_or_url: String,
    #[serde(default)]
    root_folder_id: String,
    #[serde(default)]
    team_drive: String,
}

async fn api_oauth_exchange(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OAuthExchangeReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let display_name = req.display_name.trim();
    if display_name.is_empty() {
        return Err(err_resp(StatusCode::BAD_REQUEST, "请填写账号备注名称"));
    }
    let settings = state.store.get_settings();
    let (token_json, email) = exchange_oauth_code(
        &settings.proxy,
        &req.client_id,
        &req.client_secret,
        &req.code_or_url,
    )
    .await
    .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;

    let now = Utc::now();
    let acc = state
        .store
        .save_account(RemoteAccount {
            id: String::new(),
            remote_name: String::new(),
            display_name: display_name.to_string(),
            auth_type: "oauth".to_string(),
            client_id: req.client_id.trim().to_string(),
            client_secret: req.client_secret.trim().to_string(),
            token_json,
            service_account_file: String::new(),
            root_folder_id: req.root_folder_id.trim().to_string(),
            team_drive: req.team_drive.trim().to_string(),
            email,
            quota: None,
            created_at: now,
            updated_at: now,
        })
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Best-effort quota check immediately after adding account.
    if let Ok(q) = state
        .rclone
        .about(state.store.rclone_conf(), &settings.proxy, &acc.remote_name)
        .await
    {
        let _ = state.store.update_account_quota(&acc.id, Some(q), None);
    }

    let final_acc = state.store.get_account(&acc.id).unwrap_or(acc);
    state.syncer.broadcast_state_changed("accounts");
    Ok(Json(json!({ "account": final_acc.to_view() })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenImportReq {
    display_name: String,
    token_json: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
    #[serde(default)]
    root_folder_id: String,
    #[serde(default)]
    team_drive: String,
}

async fn api_account_token(
    State(state): State<Arc<AppState>>,
    Json(req): Json<TokenImportReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let display_name = req.display_name.trim();
    if display_name.is_empty() {
        return Err(err_resp(StatusCode::BAD_REQUEST, "请填写账号备注名称"));
    }
    let clean_token = validate_rclone_token_json(&req.token_json)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;

    let now = Utc::now();
    let acc = state
        .store
        .save_account(RemoteAccount {
            id: String::new(),
            remote_name: String::new(),
            display_name: display_name.to_string(),
            auth_type: "rclone_token".to_string(),
            client_id: req.client_id.trim().to_string(),
            client_secret: req.client_secret.trim().to_string(),
            token_json: clean_token,
            service_account_file: String::new(),
            root_folder_id: req.root_folder_id.trim().to_string(),
            team_drive: req.team_drive.trim().to_string(),
            email: String::new(),
            quota: None,
            created_at: now,
            updated_at: now,
        })
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let settings = state.store.get_settings();
    if let Ok(q) = state
        .rclone
        .about(state.store.rclone_conf(), &settings.proxy, &acc.remote_name)
        .await
    {
        let _ = state.store.update_account_quota(&acc.id, Some(q), None);
    }

    let final_acc = state.store.get_account(&acc.id).unwrap_or(acc);
    state.syncer.broadcast_state_changed("accounts");
    Ok(Json(json!({ "account": final_acc.to_view() })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServiceAccountReq {
    display_name: String,
    service_account_json: String,
    #[serde(default)]
    root_folder_id: String,
    #[serde(default)]
    team_drive: String,
}

async fn api_account_sa(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ServiceAccountReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let display_name = req.display_name.trim();
    if display_name.is_empty() {
        return Err(err_resp(StatusCode::BAD_REQUEST, "请填写账号备注名称"));
    }
    let (formatted, email) = validate_service_account_json(&req.service_account_json)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;

    let id = new_short_id();
    let sa_path = state.store.sa_dir().join(format!("sa_{id}.json"));
    atomic_write_file(&sa_path, formatted.as_bytes(), 0o600)
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let now = Utc::now();
    let acc = state
        .store
        .save_account(RemoteAccount {
            id,
            remote_name: String::new(),
            display_name: display_name.to_string(),
            auth_type: "service_account".to_string(),
            client_id: String::new(),
            client_secret: String::new(),
            token_json: String::new(),
            service_account_file: sa_path.to_string_lossy().to_string(),
            root_folder_id: req.root_folder_id.trim().to_string(),
            team_drive: req.team_drive.trim().to_string(),
            email,
            quota: None,
            created_at: now,
            updated_at: now,
        })
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let settings = state.store.get_settings();
    if let Ok(q) = state
        .rclone
        .about(state.store.rclone_conf(), &settings.proxy, &acc.remote_name)
        .await
    {
        let _ = state.store.update_account_quota(&acc.id, Some(q), None);
    }

    let final_acc = state.store.get_account(&acc.id).unwrap_or(acc);
    state.syncer.broadcast_state_changed("accounts");
    Ok(Json(json!({ "account": final_acc.to_view() })))
}

async fn api_delete_account(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    state
        .store
        .delete_account(&id)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    state.syncer.broadcast_state_changed("accounts");
    Ok(Json(json!({ "ok": true })))
}

async fn api_test_account(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let acc = state
        .store
        .get_account(&id)
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, "账号不存在"))?;
    let settings = state.store.get_settings();
    let quota = state
        .rclone
        .about(state.store.rclone_conf(), &settings.proxy, &acc.remote_name)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    let _ = state
        .store
        .update_account_quota(&acc.id, Some(quota.clone()), None);
    Ok(Json(json!({ "ok": true, "quota": quota })))
}

#[derive(Deserialize)]
struct RemoteDirsQuery {
    #[serde(default)]
    path: String,
}

async fn api_account_dirs(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(q): Query<RemoteDirsQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let acc = state
        .store
        .get_account(&id)
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, "账号不存在"))?;
    let settings = state.store.get_settings();
    let entries = state
        .rclone
        .list_dirs(
            state.store.rclone_conf(),
            &settings.proxy,
            &acc.remote_name,
            &q.path,
        )
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(json!({
        "path": q.path.trim().trim_matches('/'),
        "entries": entries
    })))
}

#[derive(Deserialize)]
struct RemoteMkdirReq {
    path: String,
}

async fn api_account_mkdir(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<RemoteMkdirReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let acc = state
        .store
        .get_account(&id)
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, "账号不存在"))?;
    let settings = state.store.get_settings();
    state
        .rclone
        .mkdir(
            state.store.rclone_conf(),
            &settings.proxy,
            &acc.remote_name,
            &req.path,
        )
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(json!({ "ok": true })))
}

// --- Sync Tasks ---

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskListItem {
    #[serde(flatten)]
    task: SyncTask,
    running: bool,
    bisync_initialized: bool,
    account_name: String,
    local_semantic_path: String,
}

async fn api_list_tasks(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let accounts = state.store.list_accounts();
    let raw_tasks = state.store.list_tasks();
    let local_paths: Vec<String> = raw_tasks.iter().map(|t| t.local_path.clone()).collect();
    let semantic_map = state.fnos_api.convert_paths(&local_paths, "zh-CN").await;

    let tasks: Vec<TaskListItem> = raw_tasks
        .into_iter()
        .map(|mut t| {
            t.next_run_at = state.scheduler.next_run_for(&t.id);
            let running = state.syncer.is_task_running(&t.id);
            let bisync_initialized =
                t.mode == "bisync" && state.store.has_bisync_baseline(&t.id);
            let account_name = accounts
                .iter()
                .find(|a| a.id == t.remote_id)
                .map(|a| a.display_name.clone())
                .unwrap_or_else(|| "未知账号".to_string());
            let local_semantic_path = semantic_map
                .get(&t.local_path)
                .cloned()
                .unwrap_or_else(|| t.local_path.clone());
            TaskListItem {
                task: t,
                running,
                bisync_initialized,
                account_name,
                local_semantic_path,
            }
        })
        .collect();
    Json(json!({ "tasks": tasks }))
}

fn validate_task_input(state: &AppState, task: &mut SyncTask) -> Result<(), String> {
    task.name = task.name.trim().to_string();
    if task.name.is_empty() {
        return Err("请填写任务名称".to_string());
    }
    if task.mode != "copy" && task.mode != "sync" && task.mode != "bisync" {
        return Err(
            "同步模式仅支持 copy（增量备份）、sync（完全镜像）或 bisync（双向同步）".to_string(),
        );
    }
    if task.mode == "bisync" {
        task.direction = "bidirectional".to_string();
    } else if task.direction != "upload" && task.direction != "download" {
        return Err(
            "同步方向仅支持 upload（上传到 Google Drive）或 download（从 Google Drive 拉取）"
                .to_string(),
        );
    }
    if state.store.get_account(&task.remote_id).is_none() {
        return Err("请先选择有效的 Google Drive 账号".to_string());
    }
    let must_exist = task.direction == "upload" && task.mode != "bisync";
    let resolved = state
        .store
        .validate_local_path(&task.local_path, must_exist)
        .map_err(|e| e.to_string())?;
    if !must_exist {
        fs::create_dir_all(&resolved)
            .map_err(|e| format!("创建飞牛本地同步目录失败: {e}"))?;
    }
    task.local_path = resolved.to_string_lossy().to_string();
    task.remote_path = task.remote_path.trim().trim_matches('/').to_string();
    task.backup_dir = task.backup_dir.trim().trim_matches('/').to_string();
    task.local_backup_dir = task.local_backup_dir.trim().to_string();
    task.conflict_resolve = normalize_conflict_resolve(&task.conflict_resolve).to_string();
    task.bisync_max_delete = if task.bisync_max_delete == 0 {
        50
    } else {
        task.bisync_max_delete.clamp(10, 100)
    };

    if task.mode == "bisync" {
        if !task.local_backup_dir.is_empty() {
            let valid_local_bdir = state
                .store
                .validate_local_path(&task.local_backup_dir, false)
                .map_err(|e| format!("飞牛本地删除归档目录无效：{e}"))?;
            if valid_local_bdir == resolved
                || valid_local_bdir.starts_with(&resolved)
                || resolved.starts_with(&valid_local_bdir)
            {
                return Err(
                    "飞牛本地删除归档目录不能与同步目录相同或互为子目录（请选择平级的其他授权文件夹）"
                        .to_string(),
                );
            }
            task.local_backup_dir = valid_local_bdir.to_string_lossy().to_string();
        }
        if !task.backup_dir.is_empty() {
            if task.remote_path.is_empty() {
                return Err(
                    "双向同步启用「云端删除归档目录」时，云端同步目录不能为根目录（请指定具体云端子目录）"
                        .to_string(),
                );
            }
            let rp_prefix = format!("{}/", task.remote_path);
            let bd_prefix = format!("{}/", task.backup_dir);
            if task.remote_path == task.backup_dir
                || task.backup_dir.starts_with(&rp_prefix)
                || task.remote_path.starts_with(&bd_prefix)
            {
                return Err(
                    "云端删除归档目录不能与云端同步目录相同或互为子目录".to_string(),
                );
            }
        }
    }

    if task.schedule_type == "cron" {
        parse_cron_expr(&task.cron_expr).map_err(|e| e.to_string())?;
    } else if task.schedule_type == "interval" {
        if task.interval_minutes < 5 {
            return Err("定时同步间隔至少为 5 分钟".to_string());
        }
    } else {
        task.schedule_type = "manual".to_string();
    }

    if task.direction == "download" && task.mode != "bisync" {
        // Real-time fsnotify watch only applies to NAS -> Google Drive or bidirectional tasks.
        task.watch_enabled = false;
    }
    Ok(())
}

async fn api_create_task(
    State(state): State<Arc<AppState>>,
    Json(mut task): Json<SyncTask>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    sync_fnos_roots(&state).await;
    task.id.clear();
    validate_task_input(&state, &mut task)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e))?;

    let mut saved = state
        .store
        .save_task(task)
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    state.scheduler.reload();
    state.watcher.reload();
    saved.next_run_at = state.scheduler.next_run_for(&saved.id);
    state.syncer.broadcast_state_changed("tasks");
    Ok(Json(json!({ "task": saved })))
}

async fn api_update_task(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(mut task): Json<SyncTask>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if state.store.get_task(&id).is_none() {
        return Err(err_resp(StatusCode::NOT_FOUND, "同步任务不存在"));
    }
    sync_fnos_roots(&state).await;
    task.id = id;
    validate_task_input(&state, &mut task)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e))?;

    let mut saved = state
        .store
        .save_task(task)
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    state.scheduler.reload();
    state.watcher.reload();
    saved.next_run_at = state.scheduler.next_run_for(&saved.id);
    state.syncer.broadcast_state_changed("tasks");
    Ok(Json(json!({ "task": saved })))
}

async fn api_delete_task(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if state.syncer.is_task_running(&id) {
        return Err(err_resp(
            StatusCode::CONFLICT,
            "该任务正在执行同步，请先停止后再删除",
        ));
    }
    state
        .store
        .delete_task(&id)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    state.scheduler.reload();
    state.watcher.reload();
    state.syncer.broadcast_state_changed("tasks");
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RunTaskReq {
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    resync: bool,
    #[serde(default)]
    force: bool,
}

async fn api_run_task(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Option<Json<RunTaskReq>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    sync_fnos_roots(&state).await;
    let req = payload.map(|p| p.0).unwrap_or_default();
    let rec = state
        .syncer
        .start_task_with_options(
            &id,
            "manual",
            RunOptions {
                dry_run: req.dry_run,
                resync: req.resync,
                force: req.force,
            },
        )
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({ "run": rec })))
}

async fn api_stop_task(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    state
        .syncer
        .cancel_task(&id)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct CronPreviewReq {
    expr: String,
}

async fn api_cron_preview(
    Json(req): Json<CronPreviewReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let times = preview_cron_next(&req.expr, 5)
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({ "nextRuns": times })))
}

// --- Progress, History, Logs & SSE ---

async fn api_get_progress(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({ "active": state.syncer.active_progress() }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListRunsQuery {
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn api_list_runs(
    State(state): State<Arc<AppState>>,
    Query(q): Query<ListRunsQuery>,
) -> impl IntoResponse {
    let limit = q.limit.unwrap_or(50).min(200);
    let runs = state.store.list_run_records(q.task_id.as_deref(), limit);
    Json(json!({ "runs": runs }))
}

async fn api_clear_runs(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    state
        .store
        .clear_run_history()
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({ "ok": true })))
}

async fn api_get_run_log(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let rec = state
        .store
        .get_run_record(&id)
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, "运行记录不存在"))?;

    if rec.log_file.is_empty() {
        return Ok((StatusCode::OK, "暂无日志内容").into_response());
    }

    let content = fs::read(&rec.log_file)
        .unwrap_or_else(|_| "日志文件已清理或暂未生成".as_bytes().to_vec());
    // Cap returned log size to the last 512 KB for smooth browser rendering.
    const MAX_BYTES: usize = 512 * 1024;
    let slice = if content.len() > MAX_BYTES {
        &content[content.len() - MAX_BYTES..]
    } else {
        &content[..]
    };
    let text = String::from_utf8_lossy(slice).into_owned();

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(text))
        .unwrap())
}

async fn api_sse_events(
    State(state): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.syncer.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|msg| match msg {
        Ok(payload) => serde_json::to_string(&payload)
            .ok()
            .map(|data| Ok(Event::default().event(&payload.kind).data(data))),
        Err(_) => None,
    });

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(20))
            .text("ping"),
    )
}
