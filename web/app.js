(() => {
  const state = {
    tab: "overview",
    systemInfo: null,
    settings: null,
    accounts: [],
    tasks: [],
    runs: [],
    activeProgress: new Map(),
    picker: {
      mode: "local", // local | remote
      remoteId: "",
      currentPath: "",
      parentPath: null,
      targetInputId: "",
    },
    currentLogText: "",
    currentLogFilename: "sync.log",
  };

  const TAB_META = {
    overview: ["总览与实时监控", "查看飞牛 NAS 与 Google Drive 同步状态、实时进度与监控事件"],
    tasks: ["同步任务管理", "配置单向备份、完全镜像、定时调度、实时监控与排除过滤规则"],
    accounts: ["Google Drive 账号", "通过自有 OAuth 应用、rclone Token 或 Service Account 连接云端硬盘"],
    logs: ["历史与同步日志", "查看每次同步的执行统计与完整 rclone 传输日志"],
    settings: ["代理与全局设置", "配置 HTTP / SOCKS5 代理、传输并发、带宽限速与日志保留策略"],
  };

  const $ = (id) => document.getElementById(id);

  // --- API Helpers ---
  async function api(path, options = {}) {
    const res = await fetch(`./api/${path}`, {
      headers: {
        "Content-Type": "application/json",
        ...(options.headers || {}),
      },
      ...options,
    });
    const ct = res.headers.get("content-type") || "";
    const body = ct.includes("application/json") ? await res.json() : await res.text();
    if (!res.ok) {
      const msg = (body && body.error) || (typeof body === "string" && body) || `请求失败 (${res.status})`;
      throw new Error(msg);
    }
    return body;
  }

  function toast(msg, kind = "") {
    const el = document.createElement("div");
    el.className = `toast ${kind}`;
    el.textContent = msg;
    $("toastContainer").appendChild(el);
    setTimeout(() => el.remove(), 3600);
  }

  function esc(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function formatBytes(bytes) {
    const b = Number(bytes || 0);
    if (!Number.isFinite(b) || b <= 0) return "0 B";
    const units = ["B", "KB", "MB", "GB", "TB"];
    let val = b;
    let i = 0;
    while (val >= 1024 && i < units.length - 1) {
      val /= 1024;
      i++;
    }
    return i === 0 ? `${Math.round(val)} B` : `${val.toFixed(2)} ${units[i]}`;
  }

  function formatSpeed(bps) {
    if (!bps || bps <= 0) return "0 B/s";
    return `${formatBytes(bps)}/s`;
  }

  function formatDuration(sec) {
    const s = Math.max(0, Math.round(Number(sec || 0)));
    if (s < 60) return `${s} 秒`;
    const m = Math.floor(s / 60);
    const rem = s % 60;
    if (m < 60) return `${m} 分 ${rem} 秒`;
    const h = Math.floor(m / 60);
    return `${h} 时 ${m % 60} 分`;
  }

  function formatTime(iso) {
    if (!iso) return "-";
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleString("zh-CN", { hour12: false });
  }

  function directionText(dir, mode) {
    if (dir === "upload" && mode === "sync") return "飞牛 → Drive · 完全镜像";
    if (dir === "upload") return "飞牛 → Drive · 增量备份";
    if (dir === "download" && mode === "sync") return "Drive → 飞牛 · 完全镜像";
    return "Drive → 飞牛 · 增量拉取";
  }

  function triggerText(t) {
    return { manual: "手动", schedule: "定时", watch: "实时监控", dry_run: "试运行" }[t] || t;
  }

  function statusBadge(status) {
    const map = {
      running: ["同步中", "badge-blue"],
      canceling: ["正在停止", "badge-amber"],
      success: ["成功", "badge-green"],
      failed: ["失败", "badge-red"],
      canceled: ["已取消", "badge-gray"],
    };
    const [label, cls] = map[status] || [status || "未运行", "badge-gray"];
    return `<span class="badge ${cls}">${esc(label)}</span>`;
  }

  // --- Navigation ---
  function switchTab(tab) {
    if (!TAB_META[tab]) return;
    state.tab = tab;
    document.querySelectorAll(".nav-item").forEach((el) => {
      el.classList.toggle("active", el.dataset.tab === tab);
    });
    document.querySelectorAll(".tab-panel").forEach((el) => {
      el.classList.toggle("active", el.id === `tab-${tab}`);
    });
    const [title, desc] = TAB_META[tab];
    $("pageTitle").textContent = title;
    $("pageDesc").textContent = desc;
    if (tab === "logs") loadRuns();
  }

  // --- Data Loaders ---
  async function loadAll() {
    try {
      const [info, settings, accRes, taskRes, progRes, runRes] = await Promise.all([
        api("system/info"),
        api("settings"),
        api("accounts"),
        api("tasks"),
        api("progress"),
        api("runs?limit=30"),
      ]);
      state.systemInfo = info;
      state.settings = settings;
      state.accounts = accRes.accounts || [];
      state.tasks = taskRes.tasks || [];
      state.runs = runRes.runs || [];
      state.activeProgress.clear();
      (progRes.active || []).forEach((p) => state.activeProgress.set(p.taskId, p));

      renderSystemInfo();
      renderSettingsForm();
      renderAccounts();
      renderTasks();
      renderLiveProgress();
      renderRuns();
      renderExcludePresetCheckboxes();
    } catch (err) {
      showBanner(err.message, true);
    }
  }

  async function refreshDynamic() {
    try {
      const [info, taskRes, runRes] = await Promise.all([
        api("system/info"),
        api("tasks"),
        api("runs?limit=50"),
      ]);
      state.systemInfo = info;
      state.tasks = taskRes.tasks || [];
      state.runs = runRes.runs || [];
      renderSystemInfo();
      renderTasks();
      renderRuns();
    } catch (_) {}
  }

  async function loadRuns() {
    try {
      const taskId = $("logTaskFilter").value;
      const q = taskId ? `runs?taskId=${encodeURIComponent(taskId)}&limit=100` : "runs?limit=100";
      const res = await api(q);
      state.runs = res.runs || [];
      renderRuns();
    } catch (err) {
      toast(err.message, "err");
    }
  }

  function showBanner(msg, isError = false) {
    const el = $("globalBanner");
    if (!msg) {
      el.classList.add("hidden");
      return;
    }
    el.textContent = msg;
    el.className = isError ? "alert-banner error" : "alert-banner";
  }

  // --- Renderers ---
  function renderSystemInfo() {
    const info = state.systemInfo;
    if (!info) return;

    $("sidebarVersion").textContent = `v${info.version} · Rust 原生`;
    $("engineMeta").textContent = info.rcloneVersion || "rclone 就绪";
    $("userChip").textContent = info.viaGateway ? `飞牛管理员 · ${info.username}` : info.username;

    $("kpiAccounts").textContent = String(info.accountCount);
    $("kpiAccountsFoot").textContent = info.accountCount > 0 ? "支持多账号隔离配置" : "点击「Google Drive 账号」绑定";

    const enabledCount = state.tasks.filter((t) => t.enabled).length;
    $("kpiTasks").textContent = `${enabledCount} / ${state.tasks.length}`;
    $("kpiTasksFoot").textContent = `当前正在运行 ${state.activeProgress.size} 个任务`;

    const wCount = info.watcher?.activeTasks || 0;
    $("kpiWatcher").textContent = String(wCount);
    $("kpiWatcherFoot").textContent = wCount > 0
      ? `正在实时监听 ${wCount} 个本地目录`
      : "可在上传任务中开启实时自动同步";

    $("kpiProxy").textContent = info.proxyEnabled ? "已启用代理" : "直连网络";
    $("kpiProxyFoot").textContent = info.proxyMasked || "直连（未启用代理）";

    const activeBadge = $("navActiveBadge");
    if (state.activeProgress.size > 0) {
      activeBadge.textContent = String(state.activeProgress.size);
      activeBadge.classList.remove("hidden");
    } else {
      activeBadge.classList.add("hidden");
    }

    // Quick start card
    const showGuide = state.accounts.length === 0 || state.tasks.length === 0;
    $("quickStartCard").classList.toggle("hidden", !showGuide);

    // Authorized roots (with semantic path + quick actions)
    const rootDetails = info.rootDetails || (info.allowedRoots || []).map((p) => ({
      name: p.split("/").pop() || p,
      path: p,
      semanticPath: p,
      source: "app_share",
      removable: false,
    }));
    const rootsBox = $("authorizedRootsList");
    if (rootDetails.length === 0) {
      rootsBox.innerHTML = `<div class="empty-state">尚未检测到飞牛授权目录，点击右上角「+ 从飞牛选择文件夹」即可直接挑选 NAS 中的任意文件夹。</div>`;
      showBanner("尚未授权飞牛同步文件夹：点击「同步任务」中的「从飞牛选择」，或在「代理与全局设置」中点击「+ 从飞牛选择文件夹」即可直接选择 NAS 目录。");
    } else {
      showBanner("");
      rootsBox.innerHTML = rootDetails
        .map((r) => {
          const sourceBadge =
            r.source === "shared_access"
              ? '<span class="badge badge-blue">飞牛系统授权</span>'
              : '<span class="badge badge-gray">应用目录</span>';
          return `
          <div class="root-item">
            <div class="root-item-main">
              <div class="root-item-title">
                <span>📁 ${esc(r.semanticPath || r.name)}</span>
                ${sourceBadge}
              </div>
              <div class="root-item-path">${esc(r.path)}</div>
            </div>
            <div class="inline-actions">
              <button class="btn btn-sm btn-secondary" type="button" data-sync-root="${esc(r.path)}" data-sync-semantic="${esc(r.semanticPath || r.path)}">新建同步任务</button>
              ${
                r.removable
                  ? `<button class="btn btn-sm btn-danger-ghost" type="button" data-del-root="${esc(r.path)}">移除授权</button>`
                  : ""
              }
            </div>
          </div>`;
        })
        .join("");
    }
  }

  function renderLiveProgress() {
    const container = $("liveProgressList");
    const items = Array.from(state.activeProgress.values());
    renderSystemInfo();

    if (items.length === 0) {
      container.innerHTML = `<div class="empty-state">当前没有正在运行的同步任务。你可以在「同步任务」页面手动触发或配置定时 / 实时自动同步。</div>`;
      return;
    }

    container.innerHTML = items
      .map((p) => {
        const pct = Math.min(100, Math.max(0, Number(p.percent || 0))).toFixed(1);
        const etaStr = p.eta != null && p.eta >= 0 ? formatDuration(p.eta) : "计算中";
        const filesHtml = (p.transferring || [])
          .map(
            (f) => `
          <div class="transfer-item">
            <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(f.name)}</span>
            <span class="muted" style="flex-shrink:0;">${f.percentage}% · ${formatSpeed(f.speed)}</span>
          </div>`
          )
          .join("");
        const logsHtml = (p.recentLogs || []).slice(-10).map(esc).join("\n");

        return `
        <div class="live-card">
          <div class="live-head">
            <div class="task-title-row">
              <strong>${esc(p.taskName)}</strong>
              ${statusBadge(p.status)}
              <span class="badge badge-gray">${esc(triggerText(p.trigger))}</span>
              ${p.dryRun ? '<span class="badge badge-amber">试运行模式</span>' : ""}
            </div>
            <button class="btn btn-sm btn-danger" data-stop-task="${esc(p.taskId)}">停止任务</button>
          </div>
          <div class="progress-track">
            <div class="progress-fill" style="width:${pct}%"></div>
          </div>
          <div class="live-stats">
            <span><strong>进度：</strong>${pct}%</span>
            <span><strong>传输：</strong>${formatBytes(p.bytes)} / ${formatBytes(p.totalBytes)}</span>
            <span><strong>速度：</strong>${formatSpeed(p.speed)}</span>
            <span><strong>剩余：</strong>${etaStr}</span>
            <span><strong>文件：</strong>${p.transfers}/${p.totalTransfers}（核对 ${p.checks}）</span>
            ${p.errors > 0 ? `<span style="color:var(--danger);"><strong>错误：</strong>${p.errors}</span>` : ""}
          </div>
          ${filesHtml ? `<div class="transfer-items">${filesHtml}</div>` : ""}
          ${logsHtml ? `<div class="live-log-mini">${logsHtml}</div>` : ""}
        </div>`;
      })
      .join("");
  }

  function renderAccounts() {
    const list = $("accountsList");
    if (state.accounts.length === 0) {
      list.innerHTML = `<div class="empty-state">尚未连接任何 Google Drive 账号，请在右侧完成授权添加。</div>`;
    } else {
      const authLabel = {
        oauth: "自有 OAuth 应用",
        rclone_token: "rclone Token",
        service_account: "Service Account",
      };
      list.innerHTML = state.accounts
        .map((a) => {
          let quotaHtml = `<div class="hint">点击「测试连接」获取云盘实时容量</div>`;
          if (a.quota && a.quota.total > 0) {
            const usedPct = Math.min(100, (a.quota.used / a.quota.total) * 100).toFixed(1);
            quotaHtml = `
              <div class="quota-bar-wrap">
                <div class="progress-track"><div class="progress-fill" style="width:${usedPct}%"></div></div>
                <div class="quota-meta">
                  <span>已用 ${formatBytes(a.quota.used)} / 共 ${formatBytes(a.quota.total)} (${usedPct}%)</span>
                  <span>剩余 ${formatBytes(a.quota.free)}</span>
                </div>
              </div>`;
          }
          return `
          <div class="account-card">
            <div class="account-head">
              <div>
                <div class="account-name">${esc(a.displayName)}</div>
                <div class="muted" style="margin-top:2px;">
                  ${a.email ? `${esc(a.email)} · ` : ""}${esc(authLabel[a.authType] || a.authType)}
                  ${a.teamDrive ? ` · 共享云端硬盘` : ""}
                </div>
              </div>
              <div class="inline-actions">
                <button class="btn btn-sm btn-secondary" data-test-acc="${esc(a.id)}">测试连接</button>
                <button class="btn btn-sm btn-danger-ghost" data-del-acc="${esc(a.id)}">删除</button>
              </div>
            </div>
            ${quotaHtml}
          </div>`;
        })
        .join("");
    }

    // Update account selector inside task modal
    const sel = $("taskRemoteId");
    const prev = sel.value;
    if (state.accounts.length === 0) {
      sel.innerHTML = `<option value="">请先添加 Google Drive 账号</option>`;
    } else {
      sel.innerHTML = state.accounts
        .map((a) => `<option value="${esc(a.id)}">${esc(a.displayName)}${a.email ? ` (${esc(a.email)})` : ""}</option>`)
        .join("");
      if (prev && state.accounts.some((a) => a.id === prev)) {
        sel.value = prev;
      }
    }
  }

  function renderTasks() {
    const grid = $("tasksGrid");
    // Update log filter options
    const filter = $("logTaskFilter");
    const curFilter = filter.value;
    filter.innerHTML =
      `<option value="">全部同步任务</option>` +
      state.tasks.map((t) => `<option value="${esc(t.id)}">${esc(t.name)}</option>`).join("");
    if (curFilter) filter.value = curFilter;

    if (state.tasks.length === 0) {
      grid.innerHTML = `<div class="empty-state">暂无同步任务，点击右上角「新建同步任务」开始配置。</div>`;
      return;
    }

    grid.innerHTML = state.tasks
      .map((t) => {
        const running = t.running || state.activeProgress.has(t.id);
        const schedLabel =
          t.scheduleType === "cron"
            ? `Cron: ${t.cronExpr}`
            : t.scheduleType === "interval"
            ? `每 ${t.intervalMinutes} 分钟`
            : "仅手动";
        const arrow = t.direction === "download" ? "←" : "→";
        const remoteDisplay = `${t.accountName}:/${t.remotePath || ""}`;

        return `
        <div class="task-card">
          <div class="task-card-top">
            <div class="task-title-row">
              <span class="task-title">${esc(t.name)}</span>
              ${t.enabled ? '<span class="badge badge-green">已启用</span>' : '<span class="badge badge-gray">已暂停</span>'}
              <span class="badge ${t.mode === "sync" ? "badge-amber" : "badge-blue"}">${esc(directionText(t.direction, t.mode))}</span>
              ${t.watchEnabled && t.enabled ? `<span class="badge badge-green">● 实时监控 (${t.watchDebounceSec}s)</span>` : ""}
              ${running ? '<span class="badge badge-blue">同步运行中...</span>' : ""}
            </div>
            <div class="inline-actions">
              ${
                running
                  ? `<button class="btn btn-sm btn-danger" data-stop-task="${esc(t.id)}">停止</button>`
                  : `<button class="btn btn-sm btn-primary" data-run-task="${esc(t.id)}">立即同步</button>
                     <button class="btn btn-sm btn-secondary" data-dry-task="${esc(t.id)}" title="模拟同步但不实际修改文件">试运行</button>`
              }
              <button class="btn btn-sm btn-ghost" data-edit-task="${esc(t.id)}">编辑</button>
              <button class="btn btn-sm btn-danger-ghost" data-del-task="${esc(t.id)}">删除</button>
            </div>
          </div>

          <div class="task-paths">
            <span title="${esc(t.localPath)}"><strong>飞牛：</strong>${esc(t.localSemanticPath || t.localPath)}</span>
            <span style="color:var(--primary);font-weight:700;">${arrow}</span>
            <span><strong>云端：</strong>${esc(remoteDisplay)}</span>
          </div>

          <div class="task-meta">
            <span>定时计划：${esc(schedLabel)}</span>
            ${t.nextRunAt ? `<span>下次计划：${esc(formatTime(t.nextRunAt))}</span>` : ""}
            <span>排除预设：${(t.excludePresets || []).length} 项</span>
            ${t.bwLimit ? `<span>限速：${esc(t.bwLimit)}</span>` : ""}
          </div>

          ${
            t.lastRunAt
              ? `<div class="task-last">上次执行（${esc(formatTime(t.lastRunAt))}）：${statusBadge(t.lastStatus)} ${esc(t.lastSummary || t.lastError || "")}</div>`
              : `<div class="task-last muted">尚未执行过同步</div>`
          }
        </div>`;
      })
      .join("");
  }

  function renderRuns() {
    const buildTable = (rows) => {
      if (!rows || rows.length === 0) {
        return `<div class="empty-state">暂无同步历史记录</div>`;
      }
      return `
        <table class="data-table">
          <thead>
            <tr>
              <th>开始时间</th>
              <th>任务名称</th>
              <th>触发</th>
              <th>状态</th>
              <th>传输量 / 文件</th>
              <th>耗时</th>
              <th>摘要</th>
              <th>操作</th>
            </tr>
          </thead>
          <tbody>
            ${rows
              .map(
                (r) => `
              <tr>
                <td style="white-space:nowrap;">${esc(formatTime(r.startedAt))}</td>
                <td><strong>${esc(r.taskName)}</strong></td>
                <td><span class="badge badge-gray">${esc(triggerText(r.trigger))}</span></td>
                <td>${statusBadge(r.status)}</td>
                <td style="white-space:nowrap;">${formatBytes(r.bytesTransferred)} / ${r.filesTransferred} 个</td>
                <td style="white-space:nowrap;">${formatDuration(r.durationSec)}</td>
                <td style="max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;" title="${esc(r.message)}">${esc(r.message || "-")}</td>
                <td><button class="btn btn-sm btn-ghost" data-view-log="${esc(r.id)}" data-log-name="${esc(r.taskName)}">查看日志</button></td>
              </tr>`
              )
              .join("")}
          </tbody>
        </table>`;
    };

    $("runsTableContainer").innerHTML = buildTable(state.runs);
    $("recentRunsContainer").innerHTML = buildTable(state.runs.slice(0, 6));
  }

  function renderSettingsForm() {
    const s = state.settings;
    if (!s) return;
    $("proxyEnabled").checked = !!s.proxy?.enabled;
    $("proxyScheme").value = s.proxy?.scheme || "http";
    $("proxyHost").value = s.proxy?.host || "127.0.0.1";
    $("proxyPort").value = s.proxy?.port || 7890;
    $("proxyUser").value = s.proxy?.username || "";
    $("proxyPass").value = s.proxy?.password || "";
    $("proxyNoProxy").value = s.proxy?.noProxy || "localhost,127.0.0.1,::1";

    $("setTransfers").value = s.transfers || 4;
    $("setCheckers").value = s.checkers || 8;
    $("setBwLimit").value = s.bwLimit || "";
    $("setChunkSize").value = s.driveChunkSize || "32M";
    $("setRetries").value = s.retries || 3;
    $("setLogDays").value = s.logRetentionDays || 14;
  }

  function renderExcludePresetCheckboxes(selected = ["nas_system", "macos_windows", "temp_files"]) {
    const presets = state.systemInfo?.excludePresets || [];
    const selSet = new Set(selected);
    $("excludePresetsContainer").innerHTML = presets
      .map(
        (p) => `
      <div class="preset-item">
        <label class="checkbox-label">
          <input type="checkbox" class="exclude-preset-cb" value="${esc(p.id)}" ${selSet.has(p.id) ? "checked" : ""} />
          <span>${esc(p.label)}</span>
        </label>
        <small>${esc(p.description)}</small>
      </div>`
      )
      .join("");
  }

  // --- Settings Actions ---
  function readProxyFromForm() {
    return {
      enabled: $("proxyEnabled").checked,
      scheme: $("proxyScheme").value,
      host: $("proxyHost").value.trim(),
      port: Number($("proxyPort").value) || 0,
      username: $("proxyUser").value.trim(),
      password: $("proxyPass").value,
      noProxy: $("proxyNoProxy").value.trim(),
    };
  }

  async function saveGlobalSettings() {
    try {
      const payload = {
        transfers: Number($("setTransfers").value) || 4,
        checkers: Number($("setCheckers").value) || 8,
        bwLimit: $("setBwLimit").value.trim(),
        driveChunkSize: $("setChunkSize").value,
        retries: Number($("setRetries").value) || 3,
        logRetentionDays: Number($("setLogDays").value) || 14,
        proxy: readProxyFromForm(),
      };
      state.settings = await api("settings", {
        method: "PUT",
        body: JSON.stringify(payload),
      });
      renderSettingsForm();
      await refreshDynamic();
      toast("设置已保存并立即生效", "ok");
    } catch (err) {
      toast(err.message, "err");
    }
  }

  async function runProxyTest() {
    const box = $("proxyTestResult");
    const btn = $("btnTestProxy");
    btn.disabled = true;
    btn.textContent = "测试连接中...";
    box.classList.add("hidden");
    try {
      const res = await api("proxy/test", {
        method: "POST",
        body: JSON.stringify(readProxyFromForm()),
      });
      box.className = `test-result ${res.ok ? "ok" : "fail"}`;
      box.innerHTML = `<strong>${res.ok ? "连通正常" : "连接失败"}</strong> · ${esc(res.message)}<br/><span class="muted">通道：${esc(res.proxyUsed)}</span>`;
      box.classList.remove("hidden");
    } catch (err) {
      box.className = "test-result fail";
      box.textContent = err.message;
      box.classList.remove("hidden");
    } finally {
      btn.disabled = false;
      btn.textContent = "测试连接 Google API";
    }
  }

  // --- Account Actions ---
  async function generateOAuthUrl() {
    try {
      const clientId = $("oauthClientId").value.trim();
      const res = await api("accounts/oauth/url", {
        method: "POST",
        body: JSON.stringify({ clientId }),
      });
      $("oauthGeneratedUrl").value = res.url;
      $("oauthGeneratedUrl").classList.remove("hidden");
      $("oauthOpenLink").href = res.url;
      $("oauthOpenLink").classList.remove("hidden");
      $("btnCopyOAuthUrl").classList.remove("hidden");
      toast("授权链接已生成，请点击打开并同意授权", "ok");
    } catch (err) {
      toast(err.message, "err");
    }
  }

  async function exchangeOAuth() {
    const btn = $("btnExchangeOAuth");
    btn.disabled = true;
    btn.textContent = "正在通过网络/代理换取令牌...";
    try {
      await api("accounts/oauth/exchange", {
        method: "POST",
        body: JSON.stringify({
          displayName: $("oauthDisplayName").value.trim(),
          clientId: $("oauthClientId").value.trim(),
          clientSecret: $("oauthClientSecret").value.trim(),
          codeOrUrl: $("oauthCallbackInput").value.trim(),
          rootFolderId: $("oauthRootFolderId").value.trim(),
          teamDrive: $("oauthTeamDrive").value.trim(),
        }),
      });
      $("oauthDisplayName").value = "";
      $("oauthCallbackInput").value = "";
      $("oauthClientSecret").value = "";
      await loadAll();
      toast("Google Drive 账号绑定成功！", "ok");
    } catch (err) {
      toast(err.message, "err");
    } finally {
      btn.disabled = false;
      btn.textContent = "完成授权并绑定账号";
    }
  }

  async function saveTokenAccount() {
    const btn = $("btnSaveTokenAccount");
    btn.disabled = true;
    try {
      await api("accounts/token", {
        method: "POST",
        body: JSON.stringify({
          displayName: $("tokDisplayName").value.trim(),
          tokenJson: $("tokJsonInput").value.trim(),
          rootFolderId: $("tokRootFolderId").value.trim(),
          teamDrive: $("tokTeamDrive").value.trim(),
        }),
      });
      $("tokDisplayName").value = "";
      $("tokJsonInput").value = "";
      await loadAll();
      toast("rclone Token 账号导入成功！", "ok");
    } catch (err) {
      toast(err.message, "err");
    } finally {
      btn.disabled = false;
    }
  }

  async function saveSaAccount() {
    const btn = $("btnSaveSaAccount");
    btn.disabled = true;
    try {
      await api("accounts/service-account", {
        method: "POST",
        body: JSON.stringify({
          displayName: $("saDisplayName").value.trim(),
          serviceAccountJson: $("saJsonInput").value.trim(),
          rootFolderId: $("saRootFolderId").value.trim(),
          teamDrive: $("saTeamDrive").value.trim(),
        }),
      });
      $("saDisplayName").value = "";
      $("saJsonInput").value = "";
      await loadAll();
      toast("Service Account 账号导入成功！", "ok");
    } catch (err) {
      toast(err.message, "err");
    } finally {
      btn.disabled = false;
    }
  }

  // --- Task Modal ---
  function updateTaskModalVisibility() {
    const mode = $("taskMode").value;
    const dir = $("taskDirection").value;
    const sched = $("taskScheduleType").value;
    const watchOn = $("taskWatchEnabled").checked;

    $("syncSafetyBox").classList.toggle("hidden", mode !== "sync");
    $("intervalGroup").classList.toggle("hidden", sched !== "interval");
    $("cronGroup").classList.toggle("hidden", sched !== "cron");
    $("watchOptionRow").classList.toggle("hidden", dir !== "upload");
    $("watchDebounceBox").classList.toggle("hidden", !watchOn || dir !== "upload");
  }

  function updateTaskLocalHint(rawPath, semanticPath = "") {
    const hint = $("taskLocalSemanticHint");
    if (!hint) return;
    if (semanticPath && semanticPath !== rawPath) {
      hint.textContent = `飞牛路径：${semanticPath}（内部路径：${rawPath}）`;
    } else if (rawPath) {
      const matched = (state.systemInfo?.rootDetails || []).find((r) => rawPath === r.path || rawPath.startsWith(r.path + "/"));
      if (matched && matched.semanticPath && matched.semanticPath !== matched.path) {
        const suffix = rawPath.slice(matched.path.length);
        hint.textContent = `飞牛路径：${matched.semanticPath}${suffix}`;
      } else {
        hint.textContent = "支持点击「从飞牛选择」直接弹出飞牛原生目录选择器，或点击「浏览子目录」选择已授权目录下级文件夹。";
      }
    } else {
      hint.textContent = "支持点击「从飞牛选择」直接弹出飞牛原生目录选择器，或点击「浏览子目录」选择已授权目录下级文件夹。";
    }
  }

  function openTaskModal(task = null, prefill = null) {
    if (state.accounts.length === 0) {
      toast("请先在「Google Drive 账号」页面添加至少一个账号", "err");
      switchTab("accounts");
      return;
    }

    const initLocal = task?.localPath || prefill?.localPath || state.systemInfo?.allowedRoots?.[0] || "";
    const initSemantic = task?.localSemanticPath || prefill?.semanticPath || "";

    $("taskModalTitle").textContent = task ? "编辑同步任务" : "新建同步任务";
    $("taskId").value = task?.id || "";
    $("taskName").value = task?.name || (prefill?.name ? `${prefill.name} 备份` : "");
    $("taskEnabled").checked = task ? !!task.enabled : true;
    $("taskDirection").value = task?.direction || "upload";
    $("taskMode").value = task?.mode || "copy";
    $("taskLocalPath").value = initLocal;
    updateTaskLocalHint(initLocal, initSemantic);
    $("taskRemoteId").value = task?.remoteId || state.accounts[0]?.id || "";
    $("taskRemotePath").value = task?.remotePath || "";
    $("taskUseTrash").checked = task ? !!task.useTrash : true;
    $("taskBackupDir").value = task?.backupDir || "";
    $("taskScheduleType").value = task?.scheduleType || "manual";
    $("taskIntervalMinutes").value = String(task?.intervalMinutes || 60);
    $("taskCronExpr").value = task?.cronExpr || "0 3 * * *";
    $("taskWatchEnabled").checked = !!task?.watchEnabled;
    $("taskWatchDebounce").value = String(task?.watchDebounceSec || 15);
    $("taskExcludeCustom").value = task?.excludeCustom || "";
    $("taskBwLimit").value = task?.bwLimit || "";
    $("taskTransfers").value = String(task?.transfers || 0);
    $("cronPreviewBox").classList.add("hidden");

    renderExcludePresetCheckboxes(
      task ? task.excludePresets || [] : ["nas_system", "macos_windows", "temp_files"]
    );
    updateTaskModalVisibility();
    $("taskModal").classList.remove("hidden");
  }

  async function saveTaskFromModal() {
    const id = $("taskId").value;
    const excludePresets = Array.from(document.querySelectorAll(".exclude-preset-cb:checked")).map(
      (cb) => cb.value
    );
    const payload = {
      name: $("taskName").value.trim(),
      enabled: $("taskEnabled").checked,
      direction: $("taskDirection").value,
      mode: $("taskMode").value,
      localPath: $("taskLocalPath").value.trim(),
      remoteId: $("taskRemoteId").value,
      remotePath: $("taskRemotePath").value.trim(),
      useTrash: $("taskUseTrash").checked,
      backupDir: $("taskBackupDir").value.trim(),
      excludePresets,
      excludeCustom: $("taskExcludeCustom").value,
      scheduleType: $("taskScheduleType").value,
      intervalMinutes: Number($("taskIntervalMinutes").value) || 60,
      cronExpr: $("taskCronExpr").value.trim(),
      watchEnabled: $("taskWatchEnabled").checked,
      watchDebounceSec: Number($("taskWatchDebounce").value) || 15,
      bwLimit: $("taskBwLimit").value.trim(),
      transfers: Number($("taskTransfers").value) || 0,
    };

    try {
      if (id) {
        await api(`tasks/${encodeURIComponent(id)}`, {
          method: "PUT",
          body: JSON.stringify(payload),
        });
        toast("同步任务已更新", "ok");
      } else {
        await api("tasks", {
          method: "POST",
          body: JSON.stringify(payload),
        });
        toast("同步任务创建成功", "ok");
      }
      $("taskModal").classList.add("hidden");
      await refreshDynamic();
    } catch (err) {
      toast(err.message, "err");
    }
  }

  async function previewCron() {
    const expr = $("taskCronExpr").value.trim();
    const box = $("cronPreviewBox");
    try {
      const res = await api("cron/preview", {
        method: "POST",
        body: JSON.stringify({ expr }),
      });
      const list = (res.nextRuns || []).map((ts) => formatTime(ts)).join(" · ");
      box.textContent = `未来执行时间：${list}`;
      box.style.color = "var(--success)";
      box.classList.remove("hidden");
    } catch (err) {
      box.textContent = err.message;
      box.style.color = "var(--danger)";
      box.classList.remove("hidden");
    }
  }

  // --- fnOS Native Folder Picker & Directory Browser ---
  async function refreshFnosFolders(showToast = false) {
    try {
      const res = await api("fnos/folders/refresh", { method: "POST" });
      await refreshDynamic();
      if (showToast) {
        toast(`已刷新飞牛授权目录（共 ${(res.roots || []).length} 个）`, "ok");
      }
      return res.roots || [];
    } catch (err) {
      if (showToast) toast(err.message, "err");
      return [];
    }
  }

  async function pickFnosNativeFolder({ onSelected = null, fallbackToLocalPicker = true } = {}) {
    if (!window.FnosBridge) {
      if (fallbackToLocalPicker) {
        toast("未检测到飞牛宿主环境，已打开已授权目录浏览器");
        await openLocalPicker();
      } else {
        toast("当前未运行在飞牛宿主环境中，请使用已授权目录浏览器或应用中心文件夹权限", "err");
      }
      return;
    }

    const viaGateway = !!state.systemInfo?.viaGateway;
    try {
      const res = await window.FnosBridge.pickSharedFolder({
        viaGateway,
        onStandaloneResult: async (authResult) => {
          if (authResult.status === "success") {
            const roots = await refreshFnosFolders(false);
            const chosen = Array.isArray(authResult.path) && authResult.path[0] ? authResult.path[0] : "";
            toast("飞牛文件夹授权成功！", "ok");
            if (chosen && typeof onSelected === "function") {
              const found = roots.find((r) => r.path === chosen);
              onSelected(chosen, found?.semanticPath || chosen);
            }
          } else if (authResult.status === "error") {
            toast(`飞牛目录授权失败：${authResult.error || "仅管理员可执行此操作"}`, "err");
          }
        },
      });

      if (res.unsupported) {
        if (fallbackToLocalPicker) {
          toast("当前为独立/调试模式，已为你打开已授权目录浏览器");
          await openLocalPicker();
        } else {
          toast("请在飞牛桌面打开本应用以唤起原生目录选择器，或在「应用中心 → 应用设置 → 文件夹权限」中添加目录");
        }
        return;
      }

      if (res.openedExternal) {
        toast("已在新窗口打开飞牛文件夹选择器，选择完成后将自动回填");
        return;
      }

      if (res.canceled) {
        return;
      }

      if (res.ok && res.paths && res.paths.length > 0) {
        const roots = await refreshFnosFolders(false);
        const chosen = res.paths[0];
        const found = roots.find((r) => r.path === chosen);
        toast(`已选择并授权飞牛文件夹：${found?.semanticPath || chosen}`, "ok");
        if (typeof onSelected === "function") {
          onSelected(chosen, found?.semanticPath || chosen);
        }
      }
    } catch (err) {
      toast(err.message || "调起飞牛文件夹选择器失败", "err");
      if (fallbackToLocalPicker) {
        await openLocalPicker();
      }
    }
  }

  async function openLocalPicker() {
    state.picker = {
      mode: "local",
      remoteId: "",
      currentPath: "",
      parentPath: null,
      targetInputId: "taskLocalPath",
    };
    $("pickerTitle").textContent = "浏览飞牛 NAS 已授权文件夹";
    $("btnPickerAddFnos").classList.remove("hidden");
    $("pickerModal").classList.remove("hidden");
    const cur = $("taskLocalPath").value.trim();
    if (cur) {
      await loadPickerPath(cur);
    } else {
      await loadLocalRoots();
    }
  }

  async function loadLocalRoots() {
    state.picker.currentPath = "";
    state.picker.parentPath = null;
    $("pickerCurrentPath").value = "（已授权飞牛文件夹列表）";
    const list = $("pickerList");
    list.innerHTML = `<div class="empty-state">加载中...</div>`;
    try {
      const res = await api("fs/roots");
      const roots = res.roots || [];
      if (roots.length === 0) {
        list.innerHTML = `<div class="empty-state">暂无授权目录，点击上方「+ 从飞牛添加」直接选择 NAS 文件夹，或前往飞牛应用设置添加授权目录。</div>`;
        return;
      }
      list.innerHTML = roots
        .map(
          (r) => `
        <div class="picker-item" data-pick-path="${esc(r.path)}">
          <span>📁</span>
          <div>
            <div><strong>${esc(r.semanticPath || r.name)}</strong></div>
            <div class="muted">${esc(r.path)}</div>
          </div>
        </div>`
        )
        .join("");
    } catch (err) {
      list.innerHTML = `<div class="empty-state">${esc(err.message)}</div>`;
    }
  }

  async function openRemotePicker() {
    const remoteId = $("taskRemoteId").value;
    if (!remoteId) {
      toast("请先选择 Google Drive 账号", "err");
      return;
    }
    state.picker = {
      mode: "remote",
      remoteId,
      currentPath: $("taskRemotePath").value.trim().replace(/^\/+|\/+$/g, ""),
      parentPath: null,
      targetInputId: "taskRemotePath",
    };
    $("pickerTitle").textContent = "浏览 Google Drive 云端目录";
    $("btnPickerAddFnos").classList.add("hidden");
    $("pickerModal").classList.remove("hidden");
    await loadPickerPath(state.picker.currentPath);
  }

  async function loadPickerPath(targetPath) {
    const list = $("pickerList");
    list.innerHTML = `<div class="empty-state">正在读取目录...</div>`;
    try {
      if (state.picker.mode === "local") {
        const res = await api(`fs/list?path=${encodeURIComponent(targetPath)}`);
        state.picker.currentPath = res.path;
        state.picker.parentPath = res.parent || "__ROOTS__";
        $("pickerCurrentPath").value = res.path;
        const entries = res.entries || [];
        list.innerHTML =
          entries.length === 0
            ? `<div class="empty-state">该目录下暂无子文件夹，可直接点击「选择当前目录」或新建文件夹</div>`
            : entries
                .map(
                  (e) => `
              <div class="picker-item" data-pick-path="${esc(e.path)}">
                <span>📁</span><span>${esc(e.name)}</span>
              </div>`
                )
                .join("");
      } else {
        const clean = (targetPath || "").replace(/^\/+|\/+$/g, "");
        const res = await api(
          `accounts/${encodeURIComponent(state.picker.remoteId)}/dirs?path=${encodeURIComponent(clean)}`
        );
        state.picker.currentPath = res.path || "";
        const segs = state.picker.currentPath ? state.picker.currentPath.split("/") : [];
        state.picker.parentPath = segs.length > 0 ? segs.slice(0, -1).join("/") : null;
        $("pickerCurrentPath").value = "/" + state.picker.currentPath;
        const entries = res.entries || [];
        list.innerHTML =
          entries.length === 0
            ? `<div class="empty-state">云端该目录下暂无子文件夹，可直接选择当前目录或新建文件夹</div>`
            : entries
                .map(
                  (e) => `
              <div class="picker-item" data-pick-path="${esc(e.path)}">
                <span>☁️</span><span>${esc(e.name)}</span>
              </div>`
                )
                .join("");
      }
    } catch (err) {
      if (state.picker.mode === "local") {
        await loadLocalRoots();
      } else {
        list.innerHTML = `<div class="empty-state">${esc(err.message)}</div>`;
      }
    }
  }

  async function createDirInPicker() {
    const name = window.prompt("请输入要新建的文件夹名称：");
    if (!name || !name.trim()) return;
    const cleanName = name.trim();
    try {
      if (state.picker.mode === "local") {
        if (!state.picker.currentPath) {
          toast("请先进入一个已授权目录后再新建子文件夹", "err");
          return;
        }
        await api("fs/mkdir", {
          method: "POST",
          body: JSON.stringify({ parent: state.picker.currentPath, name: cleanName }),
        });
        await loadPickerPath(state.picker.currentPath);
      } else {
        const full = state.picker.currentPath ? `${state.picker.currentPath}/${cleanName}` : cleanName;
        await api(`accounts/${encodeURIComponent(state.picker.remoteId)}/mkdir`, {
          method: "POST",
          body: JSON.stringify({ path: full }),
        });
        await loadPickerPath(state.picker.currentPath);
      }
      toast("文件夹创建成功", "ok");
    } catch (err) {
      toast(err.message, "err");
    }
  }

  // --- Log Modal ---
  async function openLogModal(runId, taskName) {
    $("logModalTitle").textContent = `同步日志 · ${taskName}`;
    $("logSearchInput").value = "";
    $("logModalPre").textContent = "日志加载中...";
    $("logModal").classList.remove("hidden");
    try {
      const text = await api(`runs/${encodeURIComponent(runId)}/log`);
      state.currentLogText = typeof text === "string" ? text : JSON.stringify(text, null, 2);
      state.currentLogFilename = `fngdrivesync-${runId}.log`;
      $("logModalPre").textContent = state.currentLogText || "（日志为空）";
    } catch (err) {
      $("logModalPre").textContent = `读取日志失败：${err.message}`;
    }
  }

  // --- SSE Real-time Stream ---
  function connectSSE() {
    const pill = $("sseStatusPill");
    const es = new EventSource("./api/events");

    es.onopen = () => {
      pill.innerHTML = `<span class="dot dot-ok"></span><span>实时通道已连接</span>`;
    };

    es.onerror = () => {
      pill.innerHTML = `<span class="dot dot-warn"></span><span>正在重连实时通道...</span>`;
    };

    es.addEventListener("progress", (ev) => {
      try {
        const payload = JSON.parse(ev.data);
        if (payload.progress) {
          state.activeProgress.set(payload.progress.taskId, payload.progress);
          renderLiveProgress();
        }
      } catch (_) {}
    });

    es.addEventListener("run_finished", (ev) => {
      try {
        const payload = JSON.parse(ev.data);
        if (payload.run) {
          state.activeProgress.delete(payload.run.taskId);
          renderLiveProgress();
          const ok = payload.run.status === "success";
          toast(
            `${payload.run.taskName}：${payload.message || payload.run.status}`,
            ok ? "ok" : payload.run.status === "canceled" ? "" : "err"
          );
          refreshDynamic();
        }
      } catch (_) {}
    });

    es.addEventListener("watcher", (ev) => {
      try {
        const payload = JSON.parse(ev.data);
        if (payload.message) {
          $("watcherTicker").textContent = payload.message;
        }
      } catch (_) {}
    });

    es.addEventListener("state_changed", () => {
      refreshDynamic();
    });
  }

  // --- Event Wiring ---
  function bindEvents() {
    document.querySelectorAll(".nav-item").forEach((btn) => {
      btn.addEventListener("click", () => switchTab(btn.dataset.tab));
    });

    document.querySelectorAll("[data-goto]").forEach((btn) => {
      btn.addEventListener("click", () => switchTab(btn.dataset.goto));
    });

    document.querySelectorAll("#authMethodTabs .subtab").forEach((btn) => {
      btn.addEventListener("click", () => {
        document.querySelectorAll("#authMethodTabs .subtab").forEach((b) => b.classList.remove("active"));
        document.querySelectorAll(".auth-pane").forEach((p) => p.classList.remove("active"));
        btn.classList.add("active");
        $(`auth-pane-${btn.dataset.authTab}`).classList.add("active");
      });
    });

    document.querySelectorAll("[data-close-modal]").forEach((btn) => {
      btn.addEventListener("click", () => $(btn.dataset.closeModal).classList.add("hidden"));
    });

    $("topCreateTaskBtn").addEventListener("click", () => openTaskModal(null));
    $("guideCreateTaskBtn").addEventListener("click", () => openTaskModal(null));
    $("btnNewTask").addEventListener("click", () => openTaskModal(null));
    $("btnSaveTask").addEventListener("click", saveTaskFromModal);
    $("btnPreviewCron").addEventListener("click", previewCron);

    $("taskMode").addEventListener("change", updateTaskModalVisibility);
    $("taskDirection").addEventListener("change", updateTaskModalVisibility);
    $("taskScheduleType").addEventListener("change", updateTaskModalVisibility);
    $("taskWatchEnabled").addEventListener("change", updateTaskModalVisibility);

    document.querySelectorAll("[data-cron]").forEach((btn) => {
      btn.addEventListener("click", () => {
        $("taskCronExpr").value = btn.dataset.cron;
        previewCron();
      });
    });

    $("btnPickFnosNative").addEventListener("click", () =>
      pickFnosNativeFolder({
        fallbackToLocalPicker: true,
        onSelected: (path, semantic) => {
          $("taskLocalPath").value = path;
          updateTaskLocalHint(path, semantic);
          if (!$("taskName").value.trim()) {
            const folderName = (semantic || path).split("/").filter(Boolean).pop();
            if (folderName) $("taskName").value = `${folderName} 备份`;
          }
        },
      })
    );
    $("btnPickLocalDir").addEventListener("click", openLocalPicker);
    $("btnPickRemoteDir").addEventListener("click", openRemotePicker);
    $("btnPickerAddFnos").addEventListener("click", () =>
      pickFnosNativeFolder({
        fallbackToLocalPicker: false,
        onSelected: async (path) => {
          await loadPickerPath(path);
        },
      })
    );
    $("btnPickerUp").addEventListener("click", () => {
      if (state.picker.mode === "local") {
        if (state.picker.parentPath === "__ROOTS__" || !state.picker.parentPath) {
          loadLocalRoots();
        } else {
          loadPickerPath(state.picker.parentPath);
        }
      } else if (state.picker.parentPath !== null) {
        loadPickerPath(state.picker.parentPath);
      }
    });
    $("btnPickerNewDir").addEventListener("click", createDirInPicker);
    $("btnPickerConfirm").addEventListener("click", () => {
      if (state.picker.mode === "local" && !state.picker.currentPath) {
        toast("请先点击进入一个具体的已授权目录", "err");
        return;
      }
      $(state.picker.targetInputId).value = state.picker.currentPath;
      if (state.picker.targetInputId === "taskLocalPath") {
        updateTaskLocalHint(state.picker.currentPath);
      }
      $("pickerModal").classList.add("hidden");
    });

    $("pickerList").addEventListener("click", (ev) => {
      const item = ev.target.closest("[data-pick-path]");
      if (item) {
        loadPickerPath(item.dataset.pickPath);
      }
    });

    // Accounts buttons
    $("btnRefreshAccounts").addEventListener("click", loadAll);
    $("btnGenOAuthUrl").addEventListener("click", generateOAuthUrl);
    $("btnCopyOAuthUrl").addEventListener("click", async () => {
      await navigator.clipboard.writeText($("oauthGeneratedUrl").value);
      toast("授权链接已复制", "ok");
    });
    $("btnExchangeOAuth").addEventListener("click", exchangeOAuth);
    $("btnCopyRcloneCmd").addEventListener("click", async () => {
      await navigator.clipboard.writeText('rclone authorize "drive"');
      toast("命令已复制", "ok");
    });
    $("btnSaveTokenAccount").addEventListener("click", saveTokenAccount);
    $("btnSaveSaAccount").addEventListener("click", saveSaAccount);

    // Settings & fnOS folder authorization
    $("btnTestProxy").addEventListener("click", runProxyTest);
    $("btnSaveSettings1").addEventListener("click", saveGlobalSettings);
    $("btnSaveSettings2").addEventListener("click", saveGlobalSettings);
    $("btnAddFnosFolder").addEventListener("click", () =>
      pickFnosNativeFolder({ fallbackToLocalPicker: false })
    );
    $("btnRefreshFnosFolders").addEventListener("click", () => refreshFnosFolders(true));
    $("btnOpenFnosSettings").addEventListener("click", async () => {
      if (window.FnosBridge) {
        await window.FnosBridge.openAppSetting();
      }
    });

    // Logs
    $("logTaskFilter").addEventListener("change", loadRuns);
    $("btnRefreshLogs").addEventListener("click", loadRuns);
    $("btnClearLogs").addEventListener("click", async () => {
      if (!window.confirm("确定清空所有已完成的历史记录和旧日志文件吗？")) return;
      try {
        await api("runs", { method: "DELETE" });
        await loadRuns();
        toast("历史记录已清空", "ok");
      } catch (err) {
        toast(err.message, "err");
      }
    });

    $("logSearchInput").addEventListener("input", (ev) => {
      const q = ev.target.value.trim().toLowerCase();
      if (!q) {
        $("logModalPre").textContent = state.currentLogText;
        return;
      }
      const filtered = state.currentLogText
        .split("\n")
        .filter((line) => line.toLowerCase().includes(q))
        .join("\n");
      $("logModalPre").textContent = filtered || "未找到匹配日志行";
    });

    $("btnCopyLogText").addEventListener("click", async () => {
      await navigator.clipboard.writeText($("logModalPre").textContent);
      toast("日志内容已复制", "ok");
    });

    $("btnDownloadLog").addEventListener("click", () => {
      const blob = new Blob([state.currentLogText], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = state.currentLogFilename;
      a.click();
      URL.revokeObjectURL(url);
    });

    // Delegated actions for cards & tables
    document.body.addEventListener("click", async (ev) => {
      const syncRootBtn = ev.target.closest("[data-sync-root]");
      if (syncRootBtn) {
        const localPath = syncRootBtn.dataset.syncRoot;
        const semanticPath = syncRootBtn.dataset.syncSemantic || localPath;
        const name = semanticPath.split("/").filter(Boolean).pop() || "";
        openTaskModal(null, { localPath, semanticPath, name });
        return;
      }

      const delRootBtn = ev.target.closest("[data-del-root]");
      if (delRootBtn) {
        const path = delRootBtn.dataset.delRoot;
        if (!window.confirm(`确定移除飞牛目录「${path}」的访问授权吗？（不会删除文件本身）`)) return;
        try {
          await api("fnos/folders", {
            method: "DELETE",
            body: JSON.stringify({ path }),
          });
          toast("已移除该目录授权", "ok");
          await refreshDynamic();
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }

      const runBtn = ev.target.closest("[data-run-task]");
      if (runBtn) {
        const id = runBtn.dataset.runTask;
        try {
          await api(`tasks/${encodeURIComponent(id)}/run`, {
            method: "POST",
            body: JSON.stringify({ dryRun: false }),
          });
          toast("已启动同步任务", "ok");
          switchTab("overview");
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }

      const dryBtn = ev.target.closest("[data-dry-task]");
      if (dryBtn) {
        const id = dryBtn.dataset.dryTask;
        try {
          await api(`tasks/${encodeURIComponent(id)}/run`, {
            method: "POST",
            body: JSON.stringify({ dryRun: true }),
          });
          toast("已启动试运行预览（不会实际修改任何文件）", "ok");
          switchTab("overview");
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }

      const stopBtn = ev.target.closest("[data-stop-task]");
      if (stopBtn) {
        const id = stopBtn.dataset.stopTask;
        try {
          await api(`tasks/${encodeURIComponent(id)}/stop`, { method: "POST" });
          toast("已发送停止信号，正在优雅结束同步...");
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }

      const editBtn = ev.target.closest("[data-edit-task]");
      if (editBtn) {
        const task = state.tasks.find((t) => t.id === editBtn.dataset.editTask);
        if (task) openTaskModal(task);
        return;
      }

      const delTaskBtn = ev.target.closest("[data-del-task]");
      if (delTaskBtn) {
        if (!window.confirm("确定要删除这个同步任务吗？（不会删除本地或云端已有文件）")) return;
        try {
          await api(`tasks/${encodeURIComponent(delTaskBtn.dataset.delTask)}`, { method: "DELETE" });
          toast("任务已删除", "ok");
          await refreshDynamic();
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }

      const testAccBtn = ev.target.closest("[data-test-acc]");
      if (testAccBtn) {
        const orig = testAccBtn.textContent;
        testAccBtn.disabled = true;
        testAccBtn.textContent = "测试中...";
        try {
          const res = await api(`accounts/${encodeURIComponent(testAccBtn.dataset.testAcc)}/test`, {
            method: "POST",
          });
          toast(`连接成功！云盘剩余空间 ${formatBytes(res.quota?.free)}`, "ok");
          await loadAll();
        } catch (err) {
          toast(err.message, "err");
        } finally {
          testAccBtn.disabled = false;
          testAccBtn.textContent = orig;
        }
        return;
      }

      const delAccBtn = ev.target.closest("[data-del-acc]");
      if (delAccBtn) {
        if (!window.confirm("确定删除该 Google Drive 账号配置吗？")) return;
        try {
          await api(`accounts/${encodeURIComponent(delAccBtn.dataset.delAcc)}`, { method: "DELETE" });
          toast("账号已删除", "ok");
          await loadAll();
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }

      const logBtn = ev.target.closest("[data-view-log]");
      if (logBtn) {
        openLogModal(logBtn.dataset.viewLog, logBtn.dataset.logName || "同步任务");
      }
    });
  }

  async function initFnosBridge() {
    if (!window.FnosBridge) return;
    try {
      const info = await window.FnosBridge.init();
      if (info.hostEmbedded) {
        $("btnOpenFnosSettings").classList.remove("hidden");
      }
    } catch (_) {}
  }

  // Boot
  bindEvents();
  loadAll();
  connectSSE();
  if (window.FnosBridge) {
    initFnosBridge();
  } else {
    window.addEventListener("fnos-bridge-ready", initFnosBridge, { once: true });
  }
})();
