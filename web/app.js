(() => {
  const state = {
    tab: "overview",
    selectedTaskId: null,
    taskDetailRuns: [],
    taskDetailRunsLoading: false,
    dashActivityFilter: "all",
    dashAccountIdx: 0,
    speedHistory: [],
    peakUp: 0,
    peakDown: 0,
    systemInfo: null,
    settings: null,
    updateStatus: null,
    waitingRestart: false,
    accounts: [],
    tasks: [],
    runs: [],
    activeProgress: new Map(),
    picker: {
      mode: "local",
      remoteId: "",
      currentPath: "",
      parentPath: null,
      targetInputId: "",
    },
    currentLogText: "",
    currentLogFilename: "sync.log",
    quickAuth: {
      sessionId: "",
      pollTimer: null,
      submitting: false,
    },
  };

  const TAB_TITLES = {
    overview: "概览",
    sync: "同步任务",
    logs: "同步日志",
    settings: "设置",
  };

  const $ = (id) => document.getElementById(id);

  const ICO = {
    folder: `<svg class="ico ico-blue" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>`,
    folderPlain: `<svg class="ico ico-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>`,
    cloud: `<svg class="ico" style="color:#16a34a" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/></svg>`,
    cloudPlain: `<svg class="ico ico-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/></svg>`,
    arrowRight: `<svg class="ico ico-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/><path d="m12 5 7 7-7 7"/></svg>`,
    arrowLeft: `<svg class="ico ico-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 12H5"/><path d="m12 19-7-7 7-7"/></svg>`,
    arrowBoth: `<svg class="ico ico-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3 4 7l4 4"/><path d="M4 7h16"/><path d="m16 21 4-4-4-4"/><path d="M20 17H4"/></svg>`,
    chevronRight: `<svg class="ico ico-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>`,
    play: `<svg class="ico ico-xs" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M6 4.75a.75.75 0 0 1 1.14-.64l11.5 7.25a.75.75 0 0 1 0 1.28l-11.5 7.25A.75.75 0 0 1 6 19.25V4.75Z"/></svg>`,
    stop: `<svg class="ico ico-xs" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="6" width="12" height="12" rx="2.2"/></svg>`,
    edit: `<svg class="ico ico-xs" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 1 1 3 3L7 19l-4 1 1-4Z"/></svg>`,
    trash: `<svg class="ico ico-xs" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 6h18"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/></svg>`,
    refresh: `<svg class="ico ico-xs" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/></svg>`,
    file: `<svg class="ico ico-xs" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14.5 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7.5L14.5 2Z"/><polyline points="14 2 14 8 20 8"/></svg>`,
    plus: `<svg class="ico ico-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>`,
    emptyFolder: `<svg class="ico-md" style="width:24px;height:24px" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/><path d="M12 10v6"/><path d="M9 13h6"/></svg>`,
    emptyLog: `<svg class="ico-md" style="width:24px;height:24px" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>`,
  };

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
    setTimeout(() => el.remove(), 3500);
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
    return i === 0 ? `${Math.round(val)} B` : `${val.toFixed(1)} ${units[i]}`;
  }

  function formatSpeed(bps) {
    return !bps || bps <= 0 ? "0 B/s" : `${formatBytes(bps)}/s`;
  }

  function splitSpeed(bps) {
    const b = Number(bps || 0);
    if (!Number.isFinite(b) || b <= 0) return { val: "0", unit: "B/s" };
    const units = ["B/s", "KB/s", "MB/s", "GB/s"];
    let val = b;
    let i = 0;
    while (val >= 1024 && i < units.length - 1) {
      val /= 1024;
      i++;
    }
    return {
      val: i === 0 ? String(Math.round(val)) : val >= 100 ? String(Math.round(val)) : val.toFixed(1),
      unit: units[i],
    };
  }

  function formatDuration(sec) {
    const s = Math.max(0, Math.round(Number(sec || 0)));
    if (s < 60) return `${s}秒`;
    const m = Math.floor(s / 60);
    return m < 60 ? `${m}分${s % 60}秒` : `${Math.floor(m / 60)}时${m % 60}分`;
  }

  function formatTime(iso) {
    if (!iso) return "-";
    const d = new Date(iso);
    return Number.isNaN(d.getTime()) ? iso : d.toLocaleString("zh-CN", { hour12: false });
  }

  function statusBadge(status) {
    const map = {
      running: ["同步中", "badge-blue"],
      canceling: ["停止中", "badge-amber"],
      success: ["成功", "badge-green"],
      failed: ["失败", "badge-red"],
      canceled: ["已取消", "badge-gray"],
    };
    const [label, cls] = map[status] || [status || "未运行", "badge-gray"];
    return `<span class="badge ${cls}">${esc(label)}</span>`;
  }

  function triggerLabel(t) {
    return (
      {
        manual: "手动",
        schedule: "定时",
        watch: "实时",
        dry_run: "试运行",
        resync: "重建基线",
      }[t] || t
    );
  }

  function modeLabel(mode) {
    if (mode === "bisync") return "双向同步";
    if (mode === "sync") return "完全镜像";
    return "增量备份";
  }

  function conflictResolveLabel(val) {
    return (
      {
        newer: "保留较新修改",
        larger: "保留较大文件",
        path2: "Google Drive 云端优先",
        path1: "飞牛本地优先",
        none: "两份均保留 (.conflict)",
      }[val] || "保留较新修改"
    );
  }

  function routeArrowForTask(t) {
    if (t.mode === "bisync") return ICO.arrowBoth;
    return t.direction === "download" ? ICO.arrowLeft : ICO.arrowRight;
  }

  function routeTitleForTask(t) {
    if (t.mode === "bisync") return "飞牛与 Google Drive 双向同步";
    return t.direction === "download" ? "从云端下载到飞牛" : "从飞牛上传到云端";
  }

  function isRawLanIP(hostname) {
    return /^(\d{1,3}\.){3}\d{1,3}$/.test(hostname) && hostname !== "127.0.0.1";
  }

  function computeAutoCallbackURI() {
    const base = window.location.pathname.endsWith("/")
      ? window.location.pathname
      : window.location.pathname + "/";
    return `${window.location.origin}${base}api/oauth/callback`;
  }

  // --- Theme & Sidebar Shell Controls ---
  function initShellPrefs() {
    try {
      const savedTheme = localStorage.getItem("fngdrivesync_theme");
      if (savedTheme === "dark") {
        document.documentElement.dataset.theme = "dark";
      }
      if (localStorage.getItem("fngdrivesync_sidebar_collapsed") === "1") {
        $("appShell")?.classList.add("sidebar-collapsed");
      }
    } catch (_) {}
  }

  function toggleTheme() {
    const isDark = document.documentElement.dataset.theme === "dark";
    const next = isDark ? "light" : "dark";
    if (next === "dark") document.documentElement.dataset.theme = "dark";
    else delete document.documentElement.dataset.theme;
    try {
      localStorage.setItem("fngdrivesync_theme", next);
    } catch (_) {}
  }

  function toggleSidebar() {
    const shell = $("appShell");
    if (!shell) return;
    const collapsed = shell.classList.toggle("sidebar-collapsed");
    try {
      localStorage.setItem("fngdrivesync_sidebar_collapsed", collapsed ? "1" : "0");
    } catch (_) {}
  }

  function updatePageTitle() {
    const el = $("pageTitle");
    if (!el) return;
    if (state.tab === "sync" && state.selectedTaskId) {
      el.textContent = "任务明细";
    } else {
      el.textContent = TAB_TITLES[state.tab] || "概览";
    }
  }

  // --- Navigation ---
  function switchTab(tab, { keepDetail = false } = {}) {
    state.tab = tab;
    if (tab !== "sync" || !keepDetail) {
      state.selectedTaskId = null;
      syncTaskViewVisibility();
    }
    document.querySelectorAll(".nav-pill").forEach((b) => {
      b.classList.toggle("active", b.dataset.tab === tab);
    });
    document.querySelectorAll(".panel").forEach((p) => {
      p.classList.toggle("active", p.id === `tab-${tab}`);
    });
    updatePageTitle();
    const scroller = document.querySelector(".main-scroll");
    if (scroller) scroller.scrollTop = 0;
    if (tab === "logs") loadRuns();
  }

  function syncTaskViewVisibility() {
    const hasDetail = !!state.selectedTaskId;
    $("taskListView").classList.toggle("hidden", hasDetail);
    $("taskDetailView").classList.toggle("hidden", !hasDetail);
    updatePageTitle();
  }

  // --- Speed Sample Buffer for Overview Sparkline ---
  function computeActiveSpeeds() {
    let up = 0;
    let down = 0;
    const taskMap = new Map(state.tasks.map((t) => [t.id, t]));
    state.activeProgress.forEach((p) => {
      const spd = Math.max(0, Number(p.speed || 0));
      const t = taskMap.get(p.taskId);
      if (t && t.direction === "download") down += spd;
      else up += spd;
    });
    return { up, down };
  }

  function recordSpeedSample() {
    const { up, down } = computeActiveSpeeds();
    state.peakUp = Math.max(state.peakUp, up);
    state.peakDown = Math.max(state.peakDown, down);
    state.speedHistory.push({ up, down });
    if (state.speedHistory.length > 24) {
      state.speedHistory.shift();
    }
  }

  // --- Data Loading ---
  async function loadAll() {
    try {
      const [info, settings, accRes, taskRes, progRes, runRes] = await Promise.all([
        api("system/info"),
        api("settings"),
        api("accounts"),
        api("tasks"),
        api("progress"),
        api("runs?limit=50"),
      ]);
      state.systemInfo = info;
      state.settings = settings;
      state.updateStatus = info.updateStatus || state.updateStatus;
      state.accounts = accRes.accounts || [];
      state.tasks = taskRes.tasks || [];
      state.runs = runRes.runs || [];
      state.activeProgress.clear();
      (progRes.active || []).forEach((p) => state.activeProgress.set(p.taskId, p));
      if (state.speedHistory.length === 0) {
        const { up, down } = computeActiveSpeeds();
        if (up > 0 || down > 0) {
          state.peakUp = Math.max(state.peakUp, up);
          state.peakDown = Math.max(state.peakDown, down);
          for (let i = 0; i < 6; i++) {
            state.speedHistory.push({ up, down });
          }
        }
      }

      renderAll();
    } catch (err) {
      showBanner(err.message, true);
    }
  }

  async function refreshDynamic() {
    try {
      const [info, accRes, taskRes, runRes] = await Promise.all([
        api("system/info"),
        api("accounts"),
        api("tasks"),
        api("runs?limit=50"),
      ]);
      state.systemInfo = info;
      state.updateStatus = info.updateStatus || state.updateStatus;
      state.accounts = accRes.accounts || [];
      state.tasks = taskRes.tasks || [];
      state.runs = runRes.runs || [];
      renderAll();
      if (state.selectedTaskId) {
        loadTaskDetailRuns(state.selectedTaskId);
      }
    } catch (_) {}
  }

  function renderAll() {
    renderHeaderAndSystem();
    renderOverview();
    renderAccountStrip();
    renderLiveProgress();
    renderTasks();
    renderTaskDetail();
    renderRuns();
    renderSettingsForm();
    renderUpdateCard();
    renderExcludePresetCheckboxes();
  }

  function showBanner(msg, isError = false) {
    const el = $("globalBanner");
    if (!msg) {
      el.classList.add("hidden");
      return;
    }
    el.textContent = msg;
    el.className = isError ? "banner err" : "banner";
  }

  // --- Renderers ---
  function renderHeaderAndSystem() {
    const info = state.systemInfo;
    if (!info) return;

    const rcloneVerClean = String(info.rcloneVersion || "v1.76.1").replace(/^rclone\s+/i, "");
    $("engineFooterMeta").textContent = `v${info.version} · ${info.rcloneVersion || "rclone"}`;
    const sbEngine = $("sidebarEngineVer");
    if (sbEngine) sbEngine.textContent = rcloneVerClean;

    const activeCount = state.activeProgress.size;
    const activeBadge = $("navActiveBadge");
    if (activeCount > 0) {
      activeBadge.textContent = String(activeCount);
      activeBadge.classList.remove("hidden");
    } else {
      activeBadge.classList.add("hidden");
    }

    const wCount = info.watcher?.activeTasks || 0;
    const wBadge = $("watcherCountBadge");
    if (wCount > 0) {
      wBadge.innerHTML = `<span class="dot dot-ok"></span>实时监控 ${wCount}`;
      wBadge.classList.remove("hidden");
    } else {
      wBadge.classList.add("hidden");
    }

    const hasAccount = state.accounts.length > 0;
    $("headerAuthText").textContent = hasAccount ? "账号管理" : "登录 Google";
    $("headerAuthBtn").classList.toggle("is-linked", hasAccount);
    $("unlinkedAccountNotice").classList.toggle("hidden", hasAccount);

    // Topbar status pill (FnClash style)
    const pill = $("topStatusPill");
    const pillText = $("topStatusText");
    if (pill && pillText) {
      const dot = pill.querySelector(".dot");
      if (activeCount > 0) {
        pill.className = "status-pill is-syncing";
        if (dot) dot.className = "dot dot-blue dot-pulse";
        pillText.textContent = `同步中 · ${activeCount}`;
      } else if (!hasAccount) {
        pill.className = "status-pill is-warn";
        if (dot) dot.className = "dot dot-warn";
        pillText.textContent = "待绑定";
      } else {
        pill.className = "status-pill is-ok";
        if (dot) dot.className = "dot dot-ok";
        pillText.textContent = "运行中";
      }
    }

    // Desktop Bottom Status Bar
    const rootDetails = info.rootDetails || [];
    const sbRoots = $("sbRootsCount");
    if (sbRoots) sbRoots.textContent = `${rootDetails.length} 个`;
    const sbWatch = $("sbWatchState");
    if (sbWatch) {
      sbWatch.textContent = wCount > 0 ? `已启用 (${wCount})` : "未开启";
      sbWatch.className = wCount > 0 ? "status-val-ok" : "status-val-muted";
    }
    const sbBw = $("sbBwLimit");
    if (sbBw) {
      const bw = (state.settings?.bwLimit || "").trim();
      sbBw.textContent = bw || "不限速";
    }
    const sbVer = $("sbAppVersion");
    if (sbVer) sbVer.textContent = `v${info.version}`;

    // Render authorized fnOS folders in Settings
    const rootsBox = $("authorizedRootsList");
    if (rootDetails.length === 0) {
      rootsBox.innerHTML = `<div class="list-empty muted">暂未授权飞牛文件夹，点击「从飞牛选择」添加。</div>`;
    } else {
      rootsBox.innerHTML = rootDetails
        .map(
          (r) => `
        <div class="root-item">
          <div class="root-top">
            <span class="endpoint-icon local" aria-hidden="true">${ICO.folderPlain}</span>
            <div class="root-info">
              <div class="root-name">${esc(r.semanticPath || r.name)}</div>
              ${r.semanticPath && r.semanticPath !== r.path ? `<div class="root-raw">${esc(r.path)}</div>` : ""}
            </div>
          </div>
          <div class="root-foot">
            <span class="badge ${r.source === "shared_access" ? "badge-blue" : "badge-gray"}">
              ${r.source === "shared_access" ? "飞牛授权" : "应用目录"}
            </span>
            <div class="root-actions">
              <button class="btn btn-soft btn-xs" type="button" data-sync-root="${esc(r.path)}" data-sync-semantic="${esc(r.semanticPath || r.path)}">新建同步</button>
              ${r.removable ? `<button class="btn btn-danger-soft btn-xs" type="button" data-del-root="${esc(r.path)}">移除</button>` : ""}
            </div>
          </div>
        </div>`
        )
        .join("");
    }
  }

  // --- Overview Dashboard (Quark Onboarding + FnClash 2x2 Bento) ---
  function buildDualSparklineSvg(samples) {
    const W = 320;
    const H = 76;
    const padTop = 8;
    const padBot = 6;
    const usableH = H - padTop - padBot;

    const pts = samples.length >= 2 ? samples : [
      { up: 0, down: 0 },
      ...(samples.length === 1 ? samples : [{ up: 0, down: 0 }]),
    ];
    let maxVal = 0;
    pts.forEach((s) => {
      if (s.up > maxVal) maxVal = s.up;
      if (s.down > maxVal) maxVal = s.down;
    });
    const scaleMax = maxVal > 0 ? maxVal * 1.18 : 1;

    const toCoords = (key) =>
      pts.map((s, idx) => {
        const x = pts.length === 1 ? W : (idx / (pts.length - 1)) * W;
        const y = H - padBot - (Math.max(0, s[key] || 0) / scaleMax) * usableH;
        return [x.toFixed(1), y.toFixed(1)];
      });

    const makePath = (coords) =>
      coords.map((c, i) => `${i === 0 ? "M" : "L"}${c[0]},${c[1]}`).join(" ");
    const makeArea = (coords) =>
      `${makePath(coords)} L${W},${H - padBot} L0,${H - padBot} Z`;

    const upCoords = toCoords("up");
    const downCoords = toCoords("down");

    return `
      <svg class="sparkline-svg" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" aria-hidden="true">
        <defs>
          <linearGradient id="sparkUpGrad" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="#10b981" stop-opacity="0.22"/>
            <stop offset="100%" stop-color="#10b981" stop-opacity="0.01"/>
          </linearGradient>
          <linearGradient id="sparkDownGrad" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="#3b82f6" stop-opacity="0.18"/>
            <stop offset="100%" stop-color="#3b82f6" stop-opacity="0.01"/>
          </linearGradient>
        </defs>
        <line x1="0" y1="${padTop}" x2="${W}" y2="${padTop}" class="spark-grid"/>
        <line x1="0" y1="${(H / 2).toFixed(1)}" x2="${W}" y2="${(H / 2).toFixed(1)}" class="spark-grid"/>
        <line x1="0" y1="${H - padBot}" x2="${W}" y2="${H - padBot}" class="spark-grid"/>
        <path d="${makeArea(upCoords)}" fill="url(#sparkUpGrad)"/>
        <path d="${makeArea(downCoords)}" fill="url(#sparkDownGrad)"/>
        <path d="${makePath(upCoords)}" fill="none" stroke="#10b981" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
        <path d="${makePath(downCoords)}" fill="none" stroke="#3b82f6" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
      </svg>`;
  }

  function renderOverview() {
    const unlinkedEl = $("overviewUnlinkedView");
    const gridEl = $("overviewBentoGrid");
    if (!unlinkedEl || !gridEl) return;

    if (state.accounts.length === 0) {
      unlinkedEl.classList.remove("hidden");
      gridEl.classList.add("hidden");
      return;
    }

    unlinkedEl.classList.add("hidden");
    gridEl.classList.remove("hidden");

    const activeItems = Array.from(state.activeProgress.values());
    const activeFirst = activeItems[0] || null;
    const primaryTask =
      (activeFirst && state.tasks.find((t) => t.id === activeFirst.taskId)) ||
      state.tasks.find((t) => t.enabled) ||
      state.tasks[0] ||
      null;

    // 1. Top-Left Hero Card (FnClash style atmospheric sky-blue banner + quick-speed strip)
    const curBw = (state.settings?.bwLimit || "").trim();
    const bwPresets = [
      { label: "不限速", val: "" },
      { label: "5M", val: "5M" },
      { label: "10M", val: "10M" },
      { label: "20M", val: "20M" },
    ];
    const hasCustomBw = curBw && !bwPresets.some((p) => p.val.toLowerCase() === curBw.toLowerCase());

    let heroKicker = `云端同步就绪 · ${state.tasks.length} 个任务`;
    let heroTitle = "创建首个同步任务";
    let heroSub = "选择飞牛 NAS 文件夹，即可增量备份、单向镜像或双向同步到 Google Drive";
    let heroBtns = `<button class="btn btn-primary hero-primary-btn" id="dashHeroNewTask" type="button">${ICO.plus}<span>新建同步任务</span></button>`;

    if (activeFirst) {
      const pct = Math.min(100, Math.max(0, Number(activeFirst.percent || 0))).toFixed(1);
      heroKicker = `当前同步 · 共 ${state.tasks.length} 个任务`;
      heroTitle = activeFirst.taskName;
      heroSub = `${pct}% · ${formatBytes(activeFirst.bytes)} / ${formatBytes(activeFirst.totalBytes)}${activeFirst.eta != null && activeFirst.eta >= 0 ? ` · 剩余 ${formatDuration(activeFirst.eta)}` : ""}`;
      heroBtns = `
        <button class="btn btn-danger hero-primary-btn" data-stop-task="${esc(activeFirst.taskId)}" type="button">${ICO.stop}<span>停止同步</span></button>
        <button class="btn hero-ghost-btn" data-open-task="${esc(activeFirst.taskId)}" type="button">查看明细 ${ICO.chevronRight}</button>`;
    } else if (primaryTask) {
      heroKicker = `主要任务 · 共 ${state.tasks.length} 个任务`;
      heroTitle = primaryTask.name;
      const parts = [
        modeLabel(primaryTask.mode),
        formatScheduleSummary(primaryTask),
      ];
      if (primaryTask.watchEnabled && primaryTask.enabled) parts.push("实时监控");
      heroSub = parts.join(" · ");
      heroBtns = `
        <button class="btn btn-primary hero-primary-btn" data-run-task="${esc(primaryTask.id)}" type="button">${ICO.play}<span>立即同步</span></button>
        <button class="btn hero-ghost-btn" data-goto-tab="sync" type="button">管理任务 ${ICO.chevronRight}</button>`;
    }

    $("dashHeroCard").innerHTML = `
      <div class="hero-banner">
        <svg class="hero-artwork" viewBox="0 0 240 160" fill="none" aria-hidden="true">
          <path d="M0 132 C55 104, 110 118, 165 92 C196 77, 220 70, 240 62 L240 160 L0 160 Z" fill="url(#heroHill1)" opacity="0.52"/>
          <path d="M40 160 C95 126, 152 132, 240 94 L240 160 Z" fill="url(#heroHill2)" opacity="0.68"/>
          <path d="M58 124 C95 120, 118 96, 146 78" stroke="#2563eb" stroke-width="1.6" stroke-dasharray="4 4" stroke-linecap="round" opacity="0.45"/>
          <g transform="translate(148, 22)">
            <path d="M62 8 L6 34 L28 42 L62 8 Z" fill="#3b82f6"/>
            <path d="M62 8 L28 42 L34 62 L44 48 L62 8 Z" fill="#1d4ed8"/>
            <path d="M62 8 L44 48 L56 54 L62 8 Z" fill="#60a5fa"/>
          </g>
          <circle cx="122" cy="36" r="3" fill="#fff" opacity="0.85"/>
          <circle cx="104" cy="54" r="2" fill="#fff" opacity="0.65"/>
          <defs>
            <linearGradient id="heroHill1" x1="120" y1="60" x2="120" y2="160" gradientUnits="userSpaceOnUse">
              <stop stop-color="#60a5fa"/>
              <stop offset="1" stop-color="#2563eb"/>
            </linearGradient>
            <linearGradient id="heroHill2" x1="140" y1="90" x2="140" y2="160" gradientUnits="userSpaceOnUse">
              <stop stop-color="#3b82f6"/>
              <stop offset="1" stop-color="#1d4ed8"/>
            </linearGradient>
          </defs>
        </svg>
        <div class="hero-content">
          <div class="hero-kicker">${esc(heroKicker)}</div>
          <div class="hero-title">${esc(heroTitle)}</div>
          <div class="hero-sub tabular">${esc(heroSub)}</div>
          <div class="hero-actions">${heroBtns}</div>
        </div>
      </div>
      <div class="hero-strip">
        <span class="hero-strip-label">全局限速</span>
        <div class="hero-seg" role="group" aria-label="全局限速快捷切换">
          ${bwPresets
            .map((p) => {
              const isActive = curBw.toLowerCase() === p.val.toLowerCase();
              return `<button type="button" class="hero-seg-btn ${isActive ? "active" : ""}" data-quick-bw="${esc(p.val)}">${esc(p.label)}</button>`;
            })
            .join("")}
          ${hasCustomBw ? `<button type="button" class="hero-seg-btn active" data-goto-tab="settings">${esc(curBw)}</button>` : ""}
        </div>
      </div>`;

    // 2. Top-Right Real-time Transfer Card (FnClash style dual-metric + area sparkline)
    const { up, down } = computeActiveSpeeds();
    const upParts = splitSpeed(up);
    const downParts = splitSpeed(down);
    const totalActiveBytes = activeItems.reduce((acc, p) => acc + Number(p.bytes || 0), 0);
    const totalHistoryBytes = state.runs.reduce((acc, r) => acc + Number(r.bytesTransferred || 0), 0);
    const curFile = activeFirst?.transferring?.[0]?.name || "";

    $("dashTrafficCard").innerHTML = `
      <div class="bento-head">
        <h3>实时传输</h3>
        <span class="muted tabular">${activeItems.length > 0 ? "实时采样" : "当前空闲"}</span>
      </div>
      <div class="traffic-stats">
        <div class="traffic-stat">
          <div class="traffic-label"><span class="dir-arrow down">↓</span> 下载</div>
          <div class="traffic-value tabular"><strong>${esc(downParts.val)}</strong><span>${esc(downParts.unit)}</span></div>
          <div class="traffic-sub tabular">累计记录 ${formatBytes(totalHistoryBytes)}</div>
        </div>
        <div class="traffic-stat">
          <div class="traffic-label"><span class="dir-arrow up">↑</span> 上传</div>
          <div class="traffic-value tabular"><strong>${esc(upParts.val)}</strong><span>${esc(upParts.unit)}</span></div>
          <div class="traffic-sub tabular">${activeItems.length > 0 ? `本次已传 ${formatBytes(totalActiveBytes)}` : `共 ${state.runs.length} 条记录`}</div>
        </div>
      </div>
      <div class="sparkline-wrap">
        ${buildDualSparklineSvg(state.speedHistory)}
      </div>
      <div class="traffic-legend tabular">
        <span><i class="legend-bar down"></i>下载峰值 ${formatSpeed(state.peakDown)}</span>
        <span><i class="legend-bar up"></i>上传峰值 ${formatSpeed(state.peakUp)}</span>
      </div>
      ${curFile ? `<div class="dash-cur-file ellipsis mono">${ICO.file}<span>${esc(curFile)}</span></div>` : ""}`;

    // 3. Bottom-Left Cloud Storage Donut Card (FnClash "当前配置" mirror)
    const accIdx = Math.min(state.dashAccountIdx, Math.max(0, state.accounts.length - 1));
    const acc = state.accounts[accIdx];
    const hasQuota = acc && acc.quota && acc.quota.total > 0;
    const pctNum = hasQuota ? Math.min(100, Math.max(0, (acc.quota.used / acc.quota.total) * 100)) : 0;
    const pctLabel = hasQuota ? (pctNum < 1 && pctNum > 0 ? "<1%" : `${Math.round(pctNum)}%`) : "—";
    const radius = 42;
    const circ = 2 * Math.PI * radius;
    const offset = hasQuota ? circ * (1 - Math.max(pctNum, 1.5) / 100) : circ;

    $("dashStorageCard").innerHTML = `
      <div class="bento-head">
        <h3>云端空间</h3>
        <div class="bento-head-actions">
          ${acc ? `<button class="bento-link-btn" data-test-acc="${esc(acc.id)}" type="button" title="刷新容量">${ICO.refresh}</button>` : ""}
          <button class="bento-link-btn" data-goto-tab="settings" type="button">管理 ${ICO.chevronRight}</button>
        </div>
      </div>
      <div class="storage-body">
        <div class="donut-wrap" aria-label="云盘空间使用率 ${esc(pctLabel)}">
          <svg class="donut-svg" viewBox="0 0 104 104">
            <circle class="donut-track" cx="52" cy="52" r="${radius}" fill="none" stroke-width="9"/>
            <circle class="donut-fill" cx="52" cy="52" r="${radius}" fill="none" stroke-width="9"
              stroke-dasharray="${circ.toFixed(1)}" stroke-dashoffset="${offset.toFixed(1)}"
              stroke-linecap="round" transform="rotate(-90 52 52)"/>
          </svg>
          <div class="donut-center">
            <strong class="tabular">${esc(pctLabel)}</strong>
            <span>${hasQuota ? "已用" : "未检测"}</span>
          </div>
        </div>
        <div class="storage-info">
          <div class="storage-name">${esc(acc.displayName)}</div>
          <div class="storage-usage tabular">${
            hasQuota
              ? `<strong>${formatBytes(acc.quota.used)}</strong> / ${formatBytes(acc.quota.total)}`
              : "点击右上角刷新图标检测容量"
          }</div>
          <div class="storage-meta tabular">${
            hasQuota
              ? `剩余可用 ${formatBytes(acc.quota.free ?? Math.max(0, acc.quota.total - acc.quota.used))}`
              : acc.email && acc.email !== acc.displayName
              ? esc(acc.email)
              : "Google Drive 已连接"
          }</div>
          ${
            state.accounts.length > 1
              ? `<div class="acc-switcher">${state.accounts
                  .map(
                    (a, idx) =>
                      `<button type="button" class="acc-dot-pill ${idx === accIdx ? "active" : ""}" data-dash-acc="${idx}">${esc(a.displayName)}</button>`
                  )
                  .join("")}</div>`
              : ""
          }
        </div>
      </div>`;

    // 4. Bottom-Right Recent Activity / Live Files Card (FnClash "实时连接" mirror)
    const activeFiles = activeItems.flatMap((p) =>
      (p.transferring || []).map((f) => ({ ...f, taskId: p.taskId, taskName: p.taskName }))
    );
    const hasLiveFiles = activeFiles.length > 0;
    let filter = state.dashActivityFilter;
    if (filter === "live" && !hasLiveFiles) {
      filter = "all";
      state.dashActivityFilter = "all";
    }

    const okCount = state.runs.filter((r) => r.status === "success").length;
    const failCount = state.runs.filter((r) => r.status === "failed").length;

    let rowsHtml = "";
    let badgeCount = state.runs.length;
    if (filter === "live") {
      badgeCount = activeFiles.length;
      rowsHtml = `
        <div class="mini-table">
          <div class="mini-thead"><span>传输文件</span><span>进度</span><span class="align-r">速度</span></div>
          ${activeFiles
            .slice(0, 4)
            .map(
              (f) => `
            <div class="mini-trow clickable" data-open-task="${esc(f.taskId)}">
              <span class="ellipsis mono" title="${esc(f.name)}">${esc(f.name)}</span>
              <span class="tabular"><span class="badge badge-blue">${Math.round(Number(f.percentage || 0))}%</span></span>
              <span class="align-r tabular muted">${formatSpeed(f.speed)}</span>
            </div>`
            )
            .join("")}
        </div>`;
    } else {
      const filteredRuns = state.runs.filter((r) =>
        filter === "all" ? true : r.status === filter
      );
      badgeCount = filteredRuns.length;
      if (filteredRuns.length === 0) {
        rowsHtml = `<div class="dash-empty muted">暂无符合条件的同步记录</div>`;
      } else {
        rowsHtml = `
          <div class="mini-table">
            <div class="mini-thead"><span>任务</span><span>状态</span><span class="align-r">传输量</span></div>
            ${filteredRuns
              .slice(0, 4)
              .map(
                (r) => `
              <div class="mini-trow clickable" data-view-log="${esc(r.id)}" data-log-name="${esc(r.taskName)}">
                <span class="ellipsis mini-task-col" title="${esc(r.taskName)}">${esc(r.taskName)}</span>
                <span>${statusBadge(r.status)}</span>
                <span class="align-r tabular muted">${formatBytes(r.bytesTransferred)}</span>
              </div>`
              )
              .join("")}
          </div>`;
      }
    }

    $("dashActivityCard").innerHTML = `
      <div class="bento-head">
        <div class="head-left">
          <h3>同步动态</h3>
          <span class="count-chip tabular">${badgeCount}</span>
        </div>
        <div class="bento-head-actions">
          <div class="mini-filter">
            ${hasLiveFiles ? `<button type="button" class="mini-filter-btn ${filter === "live" ? "active" : ""}" data-dash-filter="live">传输中 ${activeFiles.length}</button>` : ""}
            <button type="button" class="mini-filter-btn ${filter === "all" ? "active" : ""}" data-dash-filter="all">全部</button>
            <button type="button" class="mini-filter-btn ${filter === "success" ? "active" : ""}" data-dash-filter="success">成功 ${okCount}</button>
            ${failCount > 0 ? `<button type="button" class="mini-filter-btn ${filter === "failed" ? "active" : ""}" data-dash-filter="failed">失败 ${failCount}</button>` : ""}
          </div>
          <button class="bento-link-btn" data-goto-tab="logs" type="button" aria-label="查看全部日志">${ICO.chevronRight}</button>
        </div>
      </div>
      ${rowsHtml}`;
  }

  function renderAccountStrip() {
    const card = $("accountStripCard");
    if (state.accounts.length === 0) {
      card.innerHTML = `
        <div class="card connect-hero">
          <div class="connect-hero-left">
            <div class="drive-circle">
              <svg viewBox="0 0 24 24" width="22" height="22" fill="none">
                <path d="M8.5 4h7l6 10.5h-7L8.5 4z" fill="#4285F4"/>
                <path d="M2.5 14.5L8.5 4l3.5 6-6 10.5-3.5-6z" fill="#0F9D58"/>
                <path d="M6 20.5h12l3.5-6H9.5l-3.5 6z" fill="#F4B400"/>
              </svg>
            </div>
            <div>
              <div class="connect-title">尚未连接 Google Drive 账号</div>
              <div class="sub-hint">点击一键授权登录后，即可选择飞牛文件夹同步到云端</div>
            </div>
          </div>
          <button class="btn btn-google" id="heroAuthBtn" type="button">
            <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
              <path fill="#4285F4" d="M23.49 12.27c0-.79-.07-1.54-.19-2.27H12v4.51h6.47c-.29 1.48-1.14 2.73-2.4 3.58v3h3.86c2.26-2.09 3.56-5.17 3.56-8.82z"/>
              <path fill="#34A853" d="M12 24c3.24 0 5.95-1.08 7.93-2.91l-3.86-3c-1.08.72-2.45 1.16-4.07 1.16-3.13 0-5.78-2.11-6.73-4.96H1.29v3.09C3.26 21.3 7.31 24 12 24z"/>
              <path fill="#FBBC05" d="M5.27 14.29c-.25-.72-.38-1.49-.38-2.29s.14-1.57.38-2.29V6.62H1.29C.47 8.24 0 10.06 0 12s.47 3.76 1.29 5.38l3.98-3.09z"/>
              <path fill="#EA4335" d="M12 4.75c1.77 0 3.35.61 4.6 1.8l3.42-3.42C17.95 1.19 15.24 0 12 0 7.31 0 3.26 2.7 1.29 6.62l3.98 3.09c.95-2.85 3.6-4.96 6.73-4.96z"/>
            </svg>
            <span>授权登录 Google Drive</span>
          </button>
        </div>`;
    } else {
      card.innerHTML = `
        <div class="section-head">
          <div class="head-left">
            <h2>Google Drive 账号</h2>
            <span class="badge badge-green">已连接 ${state.accounts.length}</span>
          </div>
          <button class="btn btn-secondary btn-sm" id="heroAuthBtn" type="button">
            ${ICO.plus}<span>添加账号</span>
          </button>
        </div>
        <div class="card card-flush grouped-list">
          ${state.accounts
            .map((a) => {
              let quotaHtml = `<div class="sub-hint">点击「测试连接」查看云盘容量</div>`;
              if (a.quota && a.quota.total > 0) {
                const pct = Math.min(100, (a.quota.used / a.quota.total) * 100).toFixed(1);
                quotaHtml = `
                  <div class="quota-inline">
                    <div class="progress-track"><div class="progress-fill" style="width:${pct}%"></div></div>
                    <span>${formatBytes(a.quota.used)} / ${formatBytes(a.quota.total)}</span>
                  </div>`;
              }
              return `
              <div class="account-row">
                <div class="account-row-top">
                  <span class="endpoint-icon cloud" aria-hidden="true">${ICO.cloudPlain}</span>
                  <div class="account-row-main">
                    <div class="account-row-title">
                      <span class="account-name">${esc(a.displayName)}</span>
                      ${a.email && a.email !== a.displayName ? `<span class="muted account-email">${esc(a.email)}</span>` : ""}
                    </div>
                    ${quotaHtml}
                  </div>
                </div>
                <div class="account-actions">
                  <button class="btn btn-secondary btn-xs" data-test-acc="${esc(a.id)}" type="button">测试连接</button>
                  <button class="btn btn-danger-soft btn-xs" data-del-acc="${esc(a.id)}" type="button">移除</button>
                </div>
              </div>`;
            })
            .join("")}
        </div>`;
    }

    // Update account dropdown in task modal
    const sel = $("taskRemoteId");
    const prev = sel.value;
    if (state.accounts.length === 0) {
      sel.innerHTML = `<option value="">请先登录 Google Drive</option>`;
    } else {
      sel.innerHTML = state.accounts
        .map((a) => `<option value="${esc(a.id)}">${esc(a.displayName)}${a.email && a.email !== a.displayName ? ` (${esc(a.email)})` : ""}</option>`)
        .join("");
      if (prev && state.accounts.some((a) => a.id === prev)) sel.value = prev;
    }
  }

  function renderLiveProgress() {
    const section = $("liveSectionCard");
    const list = $("liveProgressList");
    const items = Array.from(state.activeProgress.values());
    renderHeaderAndSystem();

    if (items.length === 0) {
      section.classList.add("hidden");
      list.innerHTML = "";
    } else {
      section.classList.remove("hidden");
      list.innerHTML = items
        .map((p) => {
          const pct = Math.min(100, Math.max(0, Number(p.percent || 0))).toFixed(1);
          const curFile = p.transferring && p.transferring[0] ? p.transferring[0].name : "";
          return `
          <div class="live-item card clickable" data-open-task="${esc(p.taskId)}">
            <div class="live-head">
              <div class="live-title-wrap">
                <div class="live-title-row">
                  <strong class="live-task-name">${esc(p.taskName)}</strong>
                  ${p.dryRun ? '<span class="badge badge-amber">试运行</span>' : ""}
                </div>
                <div class="live-sub-status">
                  ${statusBadge(p.status)}
                  <span class="live-speed tabular">${formatSpeed(p.speed)}</span>
                </div>
              </div>
              <button class="btn btn-danger-soft btn-sm live-stop-btn" data-stop-task="${esc(p.taskId)}" type="button">
                ${ICO.stop}<span>停止</span>
              </button>
            </div>
            <div class="live-progress-row">
              <div class="progress-track progress-track-live"><div class="progress-fill is-active" style="width:${pct}%"></div></div>
              <span class="live-pct tabular">${pct}%</span>
            </div>
            <div class="live-metrics tabular">
              <span>${formatBytes(p.bytes)} / ${formatBytes(p.totalBytes)}</span>
              <span>文件 ${p.transfers}/${p.totalTransfers}</span>
              ${p.renames > 0 ? `<span>移动 ${p.renames}</span>` : ""}
              ${p.deletes > 0 ? `<span>删除 ${p.deletes}</span>` : ""}
              ${p.eta != null && p.eta >= 0 ? `<span>剩余 ${formatDuration(p.eta)}</span>` : ""}
            </div>
            ${curFile ? `<div class="live-file-strip">${ICO.file}<span class="ellipsis mono">${esc(curFile)}</span></div>` : ""}
            <div class="live-foot">
              <button class="detail-cue detail-cue-btn" data-open-task="${esc(p.taskId)}" type="button">查看明细 ${ICO.chevronRight}</button>
            </div>
          </div>`;
        })
        .join("");
    }

    if (state.selectedTaskId) {
      renderTaskDetailLive();
    }
  }

  function formatScheduleSummary(t) {
    if (t.scheduleType === "cron") {
      return `Cron (${t.cronExpr || "-"})`;
    }
    if (t.scheduleType === "interval") {
      const m = Number(t.intervalMinutes || 60);
      return m >= 60 && m % 60 === 0 ? `每 ${m / 60} 小时` : `每 ${m} 分钟`;
    }
    return "仅手动";
  }

  function renderTasks() {
    const list = $("tasksList");
    const filter = $("logTaskFilter");
    const prevFilter = filter.value;
    filter.innerHTML =
      `<option value="">全部任务</option>` +
      state.tasks.map((t) => `<option value="${esc(t.id)}">${esc(t.name)}</option>`).join("");
    if (prevFilter) filter.value = prevFilter;

    if (state.tasks.length === 0) {
      list.innerHTML = `
        <div class="card empty-box">
          <div class="empty-illus">${ICO.emptyFolder}</div>
          <div class="empty-title">暂无同步任务</div>
          <p class="muted">选择飞牛中的文件夹，一键备份或双向同步到 Google Drive</p>
          <button class="btn btn-primary" id="btnEmptyNewTask" type="button">${ICO.plus}<span>新建同步任务</span></button>
        </div>`;
      return;
    }

    list.innerHTML = state.tasks
      .map((t) => {
        const running = t.running || state.activeProgress.has(t.id);
        const arrow = routeArrowForTask(t);
        const modeCls =
          t.mode === "bisync" ? "is-purple" : t.mode === "sync" ? "is-amber" : "is-blue";
        const schedTag =
          t.scheduleType === "cron"
            ? `<span class="meta-tag is-mono">Cron ${esc(t.cronExpr)}</span>`
            : t.scheduleType === "interval"
            ? `<span class="meta-tag">每 ${t.intervalMinutes >= 60 && t.intervalMinutes % 60 === 0 ? `${t.intervalMinutes / 60} 小时` : `${t.intervalMinutes} 分钟`}</span>`
            : "";
        const remoteDisplay = `${t.accountName}${t.remotePath ? ` / ${t.remotePath}` : " / 根目录"}`;
        const stateBadge = running
          ? `<span class="badge badge-blue"><span class="dot dot-blue dot-pulse"></span>同步中</span>`
          : !t.enabled
          ? `<span class="badge badge-gray">已暂停</span>`
          : "";

        return `
        <div class="task-row card clickable" data-open-task="${esc(t.id)}">
          <div class="task-card-head">
            <div class="task-head-main">
              <div class="task-name-row">
                <span class="task-name">${esc(t.name)}</span>
                ${stateBadge}
              </div>
              <div class="task-tags">
                <span class="meta-tag ${modeCls}">${esc(modeLabel(t.mode))}</span>
                ${t.mode === "bisync" && !t.bisyncInitialized ? '<span class="meta-tag">待建基线</span>' : ""}
                ${t.watchEnabled && t.enabled ? '<span class="meta-tag is-green"><span class="dot dot-ok"></span>实时监控</span>' : ""}
                ${schedTag}
              </div>
            </div>
            <button class="task-chevron-btn" data-open-task="${esc(t.id)}" type="button" aria-label="查看任务明细">${ICO.chevronRight}</button>
          </div>

          <div class="task-route-pill">
            <div class="route-node" title="${esc(t.localPath)}">
              <span class="route-dot local" aria-hidden="true">${ICO.folderPlain}</span>
              <span class="route-path">${esc(t.localSemanticPath || t.localPath)}</span>
            </div>
            <span class="route-arrow" title="${esc(routeTitleForTask(t))}">${arrow}</span>
            <div class="route-node">
              <span class="route-dot cloud" aria-hidden="true">${ICO.cloudPlain}</span>
              <span class="route-path">${esc(remoteDisplay)}</span>
            </div>
          </div>

          <div class="task-meta-grid tabular">
            ${
              t.lastRunAt
                ? `<div class="task-meta-line">
                     <span class="task-meta-k">上次</span>
                     <span class="task-meta-v">${statusBadge(t.lastStatus)} <span>${esc(formatTime(t.lastRunAt))}</span></span>
                   </div>
                   ${t.lastSummary || t.lastError ? `<div class="task-meta-summary ${t.lastStatus === "failed" ? "is-err" : ""}">${esc(t.lastSummary || t.lastError)}</div>` : ""}`
                : `<div class="task-meta-line"><span class="task-meta-k">上次</span><span class="task-meta-v muted">尚未运行</span></div>`
            }
            ${
              t.nextRunAt
                ? `<div class="task-meta-line">
                     <span class="task-meta-k">下次</span>
                     <span class="task-meta-v">${esc(formatTime(t.nextRunAt))}</span>
                   </div>`
                : ""
            }
          </div>

          <div class="task-card-foot">
            <div class="task-actions-primary">
              ${
                running
                  ? `<button class="btn btn-danger btn-sm" data-stop-task="${esc(t.id)}" type="button">${ICO.stop}<span>停止</span></button>`
                  : `<button class="btn btn-primary btn-sm" data-run-task="${esc(t.id)}" type="button">${ICO.play}<span>立即同步</span></button>`
              }
            </div>
            <div class="task-actions-secondary">
              ${
                !running
                  ? `<button class="btn btn-secondary btn-sm" data-dry-task="${esc(t.id)}" type="button" title="模拟运行不修改文件">试运行</button>`
                  : ""
              }
              <button class="btn btn-secondary btn-sm" data-edit-task="${esc(t.id)}" type="button">${ICO.edit}<span>编辑</span></button>
              <button class="btn btn-danger-soft btn-sm btn-icon-label" data-del-task="${esc(t.id)}" type="button" aria-label="删除任务">${ICO.trash}<span class="hide-xs">删除</span></button>
            </div>
          </div>
        </div>`;
      })
      .join("");
  }

  // --- Single Task Detail View ---
  function openTaskDetail(taskId) {
    const task = state.tasks.find((x) => x.id === taskId);
    if (!task) return;
    state.selectedTaskId = taskId;
    state.taskDetailRuns = (state.runs || []).filter((r) => r.taskId === taskId);
    if (state.tab !== "sync") {
      switchTab("sync", { keepDetail: true });
    } else {
      syncTaskViewVisibility();
    }
    renderTaskDetail();
    loadTaskDetailRuns(taskId);
    document.querySelector(".main-scroll")?.scrollTo({ top: 0, behavior: "smooth" });
    window.scrollTo({ top: 0, behavior: "smooth" });
  }

  function closeTaskDetail() {
    state.selectedTaskId = null;
    state.taskDetailRuns = [];
    syncTaskViewVisibility();
  }

  async function loadTaskDetailRuns(taskId) {
    if (!taskId || state.selectedTaskId !== taskId) return;
    state.taskDetailRunsLoading = true;
    try {
      const res = await api(`runs?taskId=${encodeURIComponent(taskId)}&limit=50`);
      if (state.selectedTaskId !== taskId) return;
      state.taskDetailRuns = res.runs || [];
    } catch (_) {
    } finally {
      if (state.selectedTaskId === taskId) {
        state.taskDetailRunsLoading = false;
        renderTaskDetailRuns();
      }
    }
  }

  function renderTaskDetail() {
    if (!state.selectedTaskId) {
      syncTaskViewVisibility();
      return;
    }
    const task = state.tasks.find((x) => x.id === state.selectedTaskId);
    if (!task) {
      closeTaskDetail();
      return;
    }
    syncTaskViewVisibility();

    const running = task.running || state.activeProgress.has(task.id);
    const isBisync = task.mode === "bisync";
    const arrow = routeArrowForTask(task);
    const modeTag = isBisync
      ? `<span class="badge badge-purple">双向同步</span>${task.bisyncInitialized ? '<span class="badge badge-green">基线已就绪</span>' : '<span class="badge badge-amber">待首次建立基线</span>'}`
      : task.mode === "sync"
      ? '<span class="badge badge-amber">完全镜像</span>'
      : '<span class="badge badge-blue">增量备份</span>';
    const remoteDisplay = `${task.accountName}${task.remotePath ? ` / ${task.remotePath}` : " / 根目录"}`;
    const localLabel = task.localSemanticPath || task.localPath;

    let errorActionsHtml = "";
    if (!running && isBisync && task.lastStatus === "failed" && task.lastError) {
      const err = task.lastError;
      const canForce =
        err.includes("强制放行本次变更") ||
        err.includes("too many deletes") ||
        err.includes("all files were changed");
      const needResync =
        err.includes("重建双向基线") || err.includes("--resync");
      if (canForce) {
        errorActionsHtml = `
          <div class="detail-error-actions">
            <button class="btn btn-danger btn-xs" data-force-task="${esc(task.id)}" type="button">强制放行本次变更</button>
            <button class="btn btn-secondary btn-xs" data-resync-task="${esc(task.id)}" type="button">重建双向基线（合并两端不删文件）</button>
          </div>`;
      } else if (needResync) {
        errorActionsHtml = `
          <div class="detail-error-actions">
            <button class="btn btn-primary btn-xs" data-resync-task="${esc(task.id)}" type="button">立即重建双向基线</button>
          </div>`;
      }
    }

    $("taskDetailHeader").innerHTML = `
      <div class="detail-head-top">
        <div class="detail-title-group">
          <h2 class="detail-title">${esc(task.name)}</h2>
          <div class="detail-badges">
            ${running ? '<span class="badge badge-blue">同步中</span>' : task.enabled ? '<span class="badge badge-green">已启用</span>' : '<span class="badge badge-gray">已暂停</span>'}
            ${modeTag}
            ${task.watchEnabled && task.enabled ? '<span class="badge badge-green">实时监控</span>' : ""}
          </div>
        </div>
        <div class="row-actions detail-actions">
          ${
            running
              ? `<button class="btn btn-danger btn-sm" data-stop-task="${esc(task.id)}" type="button">${ICO.stop}<span>停止同步</span></button>`
              : `<button class="btn btn-primary btn-sm" data-run-task="${esc(task.id)}" type="button">${ICO.play}<span>立即同步</span></button>
                 <button class="btn btn-secondary btn-sm" data-dry-task="${esc(task.id)}" type="button" title="模拟运行不修改文件">试运行</button>
                 ${isBisync ? `<button class="btn btn-secondary btn-sm" data-resync-task="${esc(task.id)}" type="button" title="合并两端现有文件并重新建立双向基线（不删文件）">重建基线</button>` : ""}`
          }
          <button class="btn btn-secondary btn-sm" data-edit-task="${esc(task.id)}" type="button">${ICO.edit}<span>编辑</span></button>
          <button class="btn btn-danger-soft btn-sm btn-icon-label" data-del-task="${esc(task.id)}" type="button" aria-label="删除任务">${ICO.trash}<span class="hide-xs">删除</span></button>
        </div>
      </div>

      <div class="task-route-pill detail-route-pill">
        <div class="route-node" title="${esc(task.localPath)}">
          <span class="route-dot local" aria-hidden="true">${ICO.folderPlain}</span>
          <span class="route-path">${esc(localLabel)}</span>
        </div>
        <span class="route-arrow" title="${esc(routeTitleForTask(task))}">${arrow}</span>
        <div class="route-node">
          <span class="route-dot cloud" aria-hidden="true">${ICO.cloudPlain}</span>
          <span class="route-path">${esc(remoteDisplay)}</span>
        </div>
      </div>
      ${
        task.localSemanticPath && task.localSemanticPath !== task.localPath
          ? `<div class="sub-hint mono" style="margin-top:6px;">实际路径：${esc(task.localPath)}</div>`
          : ""
      }
      ${
        task.lastStatus === "failed" && task.lastError
          ? `<div class="detail-error-box"><strong>上次同步失败：</strong>${esc(task.lastError)}${errorActionsHtml}</div>`
          : ""
      }
    `;

    renderTaskDetailLive();

    // Config details card
    const globalBw = state.settings?.bwLimit ? state.settings.bwLimit : "不限速";
    const globalTransfers = state.settings?.transfers || 4;
    const presetMap = new Map(
      (state.systemInfo?.excludePresets || []).map((p) => [p.id, p.label])
    );
    const excludeLabels = (task.excludePresets || []).map((id) => presetMap.get(id) || id);
    const customExcludeLines = (task.excludeCustom || "")
      .split("\n")
      .map((s) => s.trim())
      .filter((s) => s && !s.startsWith("#"));
    let excludeText = "未设置";
    if (excludeLabels.length > 0 || customExcludeLines.length > 0) {
      const parts = [...excludeLabels];
      if (customExcludeLines.length > 0) parts.push(`自定义 ${customExcludeLines.length} 条`);
      excludeText = parts.join("、");
    }

    const safetyText =
      task.useTrash !== false
        ? "云端删除移入 Google Drive 回收站"
        : "云端直接永久删除（不进回收站）";

    const dirDisplay = isBisync
      ? "飞牛 NAS ⇄ Google Drive（双向互传）"
      : task.direction === "download"
      ? "Google Drive → 飞牛 NAS"
      : "飞牛 NAS → Google Drive";
    const modeDisplay = isBisync
      ? "双向同步（增删、重命名与目录移动互相同步）"
      : task.mode === "sync"
      ? "完全镜像（单向同步删除）"
      : "增量备份（单向只增不删）";

    const safetyParts = [safetyText];
    if (isBisync) {
      safetyParts.push(`单次最大删除上限 ${task.bisyncMaxDelete || 50}%`);
      if (task.localBackupDir) safetyParts.push(`飞牛归档 ${task.localBackupDir}`);
      if (task.backupDir) safetyParts.push(`云端归档 ${task.backupDir}`);
    } else if (task.mode === "sync" && task.backupDir) {
      safetyParts.push(`归档目录 ${task.backupDir}`);
    }

    $("taskDetailConfigCard").innerHTML = `
      <div class="card-head" style="margin-bottom:14px;">
        <h2>任务配置明细</h2>
        <span class="muted tabular">更新于 ${esc(formatTime(task.updatedAt))}</span>
      </div>
      <div class="detail-grid">
        <div class="detail-kv">
          <span class="detail-k">同步方向</span>
          <span class="detail-v">${esc(dirDisplay)}</span>
        </div>
        <div class="detail-kv">
          <span class="detail-k">同步模式</span>
          <span class="detail-v">${esc(modeDisplay)}</span>
        </div>
        ${
          isBisync
            ? `<div class="detail-kv">
                 <span class="detail-k">双向基线状态</span>
                 <span class="detail-v">${task.bisyncInitialized ? "已建立（自动追踪双端删改与移动）" : "待首次运行自动建立基线"}</span>
               </div>
               <div class="detail-kv">
                 <span class="detail-k">双端冲突策略</span>
                 <span class="detail-v">${esc(conflictResolveLabel(task.conflictResolve))}</span>
               </div>`
            : ""
        }
        <div class="detail-kv">
          <span class="detail-k">定时策略</span>
          <span class="detail-v">${esc(formatScheduleSummary(task))}</span>
        </div>
        <div class="detail-kv">
          <span class="detail-k">下次计划执行</span>
          <span class="detail-v tabular">${task.nextRunAt ? esc(formatTime(task.nextRunAt)) : "未计划"}</span>
        </div>
        <div class="detail-kv">
          <span class="detail-k">实时变动监控</span>
          <span class="detail-v">${task.watchEnabled ? `已开启（防抖 ${task.watchDebounceSec || 15} 秒）` : "未开启"}</span>
        </div>
        <div class="detail-kv">
          <span class="detail-k">上次同步结果</span>
          <span class="detail-v tabular">${
            task.lastRunAt
              ? `${esc(formatTime(task.lastRunAt))} ${statusBadge(task.lastStatus)}`
              : "尚未运行"
          }</span>
        </div>
        <div class="detail-kv">
          <span class="detail-k">限速设置</span>
          <span class="detail-v tabular">${task.bwLimit ? `${esc(task.bwLimit)}（单任务覆盖）` : `跟随全局（${esc(globalBw)}）`}</span>
        </div>
        <div class="detail-kv">
          <span class="detail-k">并发传输数</span>
          <span class="detail-v tabular">${task.transfers > 0 ? `${task.transfers}（单任务覆盖）` : `跟随全局（${globalTransfers}）`}</span>
        </div>
        <div class="detail-kv detail-kv-mobile-wide">
          <span class="detail-k">防误删与归档</span>
          <span class="detail-v">${esc(safetyParts.join(" · "))}</span>
        </div>
        <div class="detail-kv detail-kv-wide">
          <span class="detail-k">排除规则</span>
          <span class="detail-v">${esc(excludeText)}</span>
        </div>
      </div>
    `;

    renderTaskDetailRuns();
  }

  function renderTaskDetailLive() {
    const card = $("taskDetailLiveCard");
    if (!state.selectedTaskId || !state.activeProgress.has(state.selectedTaskId)) {
      card.classList.add("hidden");
      card.innerHTML = "";
      return;
    }

    const p = state.activeProgress.get(state.selectedTaskId);
    const pct = Math.min(100, Math.max(0, Number(p.percent || 0))).toFixed(1);
    const prevLogEl = $("taskDetailLiveLogs");
    const wasAtBottom =
      !prevLogEl || prevLogEl.scrollHeight - prevLogEl.scrollTop - prevLogEl.clientHeight < 28;
    const prevScrollTop = prevLogEl ? prevLogEl.scrollTop : 0;

    const transferring = p.transferring || [];
    const filesHtml =
      transferring.length > 0
        ? `<div class="transfer-file-list">
            ${transferring
              .map((f) => {
                const fpct = Math.min(100, Math.max(0, Number(f.percentage || 0)));
                return `
                <div class="transfer-file-row">
                  <div class="transfer-file-head">
                    <span class="transfer-file-name mono" title="${esc(f.name)}">${esc(f.name)}</span>
                    <span class="transfer-file-meta tabular">${fpct}% · ${formatBytes(f.bytes)} / ${formatBytes(f.size)}${f.speed > 0 ? ` · ${formatSpeed(f.speed)}` : ""}</span>
                  </div>
                  <div class="progress-track progress-track-xs"><div class="progress-fill" style="width:${fpct}%"></div></div>
                </div>`;
              })
              .join("")}
          </div>`
        : `<div class="sub-hint" style="padding:6px 0;">正在扫描并核对本地与云端文件差异...</div>`;

    const recentLogs = (p.recentLogs || []).slice(-40).join("\n");

    card.classList.remove("hidden");
    card.innerHTML = `
      <div class="card-head" style="margin-bottom:12px;">
        <div class="head-left">
          <h2>实时同步进度</h2>
          ${statusBadge(p.status)}
          <span class="badge badge-gray">${esc(triggerLabel(p.trigger))}</span>
          ${p.dryRun ? '<span class="badge badge-amber">试运行</span>' : ""}
        </div>
        <div class="row-actions">
          ${p.runId ? `<button class="btn btn-secondary btn-xs" data-view-log="${esc(p.runId)}" data-log-name="${esc(p.taskName)}" type="button">查看完整日志</button>` : ""}
        </div>
      </div>

      <div class="progress-track"><div class="progress-fill" style="width:${pct}%"></div></div>
      <div class="detail-live-stats tabular">
        <div class="live-stat"><span class="live-stat-k">进度</span><strong>${pct}%</strong></div>
        <div class="live-stat"><span class="live-stat-k">传输量</span><strong>${formatBytes(p.bytes)} / ${formatBytes(p.totalBytes)}</strong></div>
        <div class="live-stat"><span class="live-stat-k">速度</span><strong>${formatSpeed(p.speed)}</strong></div>
        <div class="live-stat"><span class="live-stat-k">文件</span><strong>${p.transfers}/${p.totalTransfers}</strong></div>
        ${p.renames > 0 ? `<div class="live-stat"><span class="live-stat-k">已移动</span><strong>${p.renames}</strong></div>` : ""}
        ${p.deletes > 0 ? `<div class="live-stat"><span class="live-stat-k">已删除</span><strong>${p.deletes}</strong></div>` : ""}
        <div class="live-stat"><span class="live-stat-k">已核对</span><strong>${p.checks}/${p.totalChecks}</strong></div>
        <div class="live-stat"><span class="live-stat-k">${p.eta != null && p.eta >= 0 ? "预计剩余" : "已耗时"}</span><strong>${p.eta != null && p.eta >= 0 ? formatDuration(p.eta) : formatDuration(p.elapsedTime)}</strong></div>
        ${p.errors > 0 ? `<div class="live-stat live-stat-err"><span class="live-stat-k">错误</span><strong>${p.errors}</strong></div>` : ""}
      </div>

      <div class="detail-subsection">
        <div class="detail-subhead">正在传输的文件（${transferring.length}）</div>
        ${filesHtml}
      </div>

      ${
        recentLogs
          ? `<div class="detail-subsection">
              <div class="detail-subhead">实时日志</div>
              <pre class="live-log-tail" id="taskDetailLiveLogs">${esc(recentLogs)}</pre>
            </div>`
          : ""
      }
    `;

    const newLogEl = $("taskDetailLiveLogs");
    if (newLogEl) {
      newLogEl.scrollTop = wasAtBottom ? newLogEl.scrollHeight : prevScrollTop;
    }
  }

  function formatRunFileStats(r) {
    const parts = [`${r.filesTransferred || 0} 文件`];
    if (r.filesRenamed > 0) parts.push(`${r.filesRenamed} 移动`);
    if (r.filesDeleted > 0) parts.push(`${r.filesDeleted} 删除`);
    return parts.join(" · ");
  }

  function renderTaskDetailRuns() {
    const card = $("taskDetailRunsCard");
    if (!state.selectedTaskId) return;
    const task = state.tasks.find((x) => x.id === state.selectedTaskId);
    if (!task) return;

    const runs = state.taskDetailRuns || [];
    const totalCount = runs.length;
    const okCount = runs.filter((r) => r.status === "success").length;
    const totalBytes = runs.reduce((acc, r) => acc + Number(r.bytesTransferred || 0), 0);
    const summaryText =
      totalCount > 0
        ? `最近 ${totalCount} 次 · 成功 ${okCount} 次 · 累计传输 ${formatBytes(totalBytes)}`
        : "暂无执行记录";

    const bodyHtml =
      runs.length === 0
        ? `<div class="empty-box" style="padding:28px 16px;">
            <div class="empty-illus">${ICO.emptyLog}</div>
            <div class="empty-title">暂无执行记录</div>
            <p class="muted">点击上方「立即同步」或等待定时计划触发后，这里会展示该任务的每次执行明细</p>
          </div>`
        : `<div class="run-list">
            ${runs
              .map((r) => {
                const dotCls =
                  r.status === "success"
                    ? "dot-ok"
                    : r.status === "failed"
                    ? "dot-err"
                    : r.status === "running"
                    ? "dot-warn"
                    : "dot-muted";
                return `
                <div class="run-row">
                  <div class="run-row-left">
                    <span class="dot ${dotCls} run-dot"></span>
                    <div class="run-row-body">
                      <div class="run-row-title">
                        ${statusBadge(r.status)}
                        <span class="badge badge-gray">${esc(triggerLabel(r.trigger))}</span>
                        <span class="muted tabular run-time">${esc(formatTime(r.startedAt))}</span>
                      </div>
                      <div class="run-row-meta">${esc(r.message || "无附加说明")}</div>
                    </div>
                  </div>
                  <div class="run-row-right">
                    <div class="run-stats tabular">
                      <span>${formatBytes(r.bytesTransferred)} · ${esc(formatRunFileStats(r))}</span>
                      <span class="muted">${formatDuration(r.durationSec)}</span>
                    </div>
                    <button class="btn btn-secondary btn-xs" data-view-log="${esc(r.id)}" data-log-name="${esc(r.taskName)}" type="button">查看日志</button>
                  </div>
                </div>`;
              })
              .join("")}
          </div>`;

    card.innerHTML = `
      <div class="card-head" style="margin-bottom:8px;">
        <div>
          <h2>执行明细与历史记录</h2>
          <p class="sub-hint tabular">${esc(summaryText)}</p>
        </div>
        <button class="btn btn-secondary btn-sm" data-refresh-task-runs="${esc(task.id)}" type="button">刷新</button>
      </div>
      ${bodyHtml}
    `;
  }

  function renderRuns() {
    const box = $("runsTableContainer");
    if (!state.runs || state.runs.length === 0) {
      box.innerHTML = `
        <div class="empty-box">
          <div class="empty-illus">${ICO.emptyLog}</div>
          <div class="empty-title">暂无同步记录</div>
          <p class="muted">执行同步任务后，这里将展示传输统计与详细日志</p>
        </div>`;
      return;
    }
    box.innerHTML = `
      <div class="run-list">
        ${state.runs
          .map((r) => {
            const dotCls =
              r.status === "success"
                ? "dot-ok"
                : r.status === "failed"
                ? "dot-err"
                : r.status === "running"
                ? "dot-warn"
                : "dot-muted";
            return `
            <div class="run-row">
              <div class="run-row-left">
                <span class="dot ${dotCls} run-dot"></span>
                <div class="run-row-body">
                  <div class="run-row-title">
                    <span class="run-task-name">${esc(r.taskName)}</span>
                    ${statusBadge(r.status)}
                    <span class="badge badge-gray">${esc(triggerLabel(r.trigger))}</span>
                  </div>
                  <div class="run-row-meta">${esc(formatTime(r.startedAt))}${r.message ? ` · ${esc(r.message)}` : ""}</div>
                </div>
              </div>
              <div class="run-row-right">
                <div class="run-stats tabular">
                  <span>${formatBytes(r.bytesTransferred)} · ${esc(formatRunFileStats(r))}</span>
                  <span class="muted">${formatDuration(r.durationSec)}</span>
                </div>
                <button class="btn btn-secondary btn-xs" data-view-log="${esc(r.id)}" data-log-name="${esc(r.taskName)}" type="button">查看日志</button>
              </div>
            </div>`;
          })
          .join("")}
      </div>`;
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

  function renderSettingsForm() {
    const s = state.settings;
    if (!s) return;
    $("setTransfers").value = s.transfers || 4;
    $("setCheckers").value = s.checkers || 8;
    $("setBwLimit").value = s.bwLimit ?? "10M";
    $("setChunkSize").value = s.driveChunkSize || "32M";
    $("setRetries").value = s.retries || 3;
    $("setLogDays").value = s.logRetentionDays || 14;

    const u = s.update || {};
    $("updateAutoInstall").checked = !!u.autoInstall;
  }

  function renderUpdateCard() {
    const u = state.updateStatus || state.systemInfo?.updateStatus;
    const dot = $("navUpdateDot");
    if (!u) {
      if (dot) dot.classList.add("hidden");
      return;
    }

    if (dot) dot.classList.toggle("hidden", !u.hasUpdate);

    const kindLabel = u.runningBinary === "updated" ? "热更新版" : "内置版";
    $("updateCurrentVerBadge").textContent = `v${u.currentVersion} · ${kindLabel}`;
    $("updateCurrentVerBadge").className = `badge ${u.hasUpdate ? "badge-blue" : "badge-gray"}`;

    const box = $("updateStatusBox");
    box.className = "update-status-box";
    if (u.state === "error") box.classList.add("is-error");
    else if (u.hasUpdate) box.classList.add("has-update");

    $("updateStatusMsg").textContent = u.message || "尚未检查更新";
    $("updateLastChecked").textContent = u.lastCheckedAt
      ? `上次检查：${formatTime(u.lastCheckedAt)}`
      : "";

    const busy = ["checking", "downloading", "verifying", "restarting"].includes(u.state);
    const showProg = ["downloading", "verifying", "restarting"].includes(u.state);
    $("updateProgressWrap").classList.toggle("hidden", !showProg);
    if (showProg) {
      const pct = Math.min(100, Math.max(0, Number(u.progressPercent || 0)));
      $("updateProgressBar").style.width = `${pct}%`;
      if (u.state === "downloading" && u.totalBytes > 0) {
        $("updateProgressMeta").textContent = `${formatBytes(u.downloadedBytes)} / ${formatBytes(u.totalBytes)} (${pct}%)`;
      } else {
        $("updateProgressMeta").textContent = u.message || "";
      }
    }

    const notesFold = $("updateNotesFold");
    if (u.hasUpdate && u.releaseNotes) {
      $("updateNotesSummary").textContent = `查看 ${u.releaseName || `v${u.latestVersion || ""}`} 更新日志`;
      $("updateNotesPre").textContent = u.releaseNotes;
      notesFold.classList.remove("hidden");
    } else {
      notesFold.classList.add("hidden");
    }

    const btnCheck = $("btnCheckUpdate");
    const btnApply = $("btnApplyUpdate");

    btnCheck.disabled = busy;
    btnCheck.textContent = u.state === "checking" ? "检查中..." : "检查更新";

    btnApply.classList.toggle("hidden", !(u.hasUpdate && u.canSelfUpdate));
    btnApply.disabled = busy;
    if (u.state === "downloading") btnApply.textContent = `下载中 ${u.progressPercent || 0}%`;
    else if (u.state === "verifying") btnApply.textContent = "校验中...";
    else if (u.state === "restarting") btnApply.textContent = "正在重启...";
    else btnApply.textContent = u.latestVersion ? `立即更新至 v${u.latestVersion}` : "立即更新";
  }

  function renderExcludePresetCheckboxes(selected = ["nas_system", "macos_windows", "temp_files"]) {
    const presets = state.systemInfo?.excludePresets || [];
    const selSet = new Set(selected);
    $("excludePresetsContainer").innerHTML = presets
      .map(
        (p) => `
      <div class="preset-item" title="${esc(p.description || "")}">
        <label class="check-row">
          <input type="checkbox" class="exclude-preset-cb" value="${esc(p.id)}" ${selSet.has(p.id) ? "checked" : ""} />
          <span>${esc(p.label)}</span>
        </label>
      </div>`
      )
      .join("");
  }

  // --- Google Drive OAuth Modal ---
  function stopQuickAuthPolling() {
    if (state.quickAuth.pollTimer) {
      clearInterval(state.quickAuth.pollTimer);
      state.quickAuth.pollTimer = null;
    }
  }

  function resetQuickAuthUI() {
    stopQuickAuthPolling();
    state.quickAuth.sessionId = "";
    state.quickAuth.submitting = false;
    $("quickOAuthStep2").classList.add("hidden");
    $("quickCallbackInput").value = "";
    $("quickAuthStatusText").textContent = "等待授权...";
    $("btnQuickGoogleLogin").disabled = false;
    $("btnQuickGoogleLoginLabel").textContent = "使用 Google 账号授权登录";
    $("btnQuickComplete").disabled = false;
    $("btnQuickComplete").textContent = "完成登录";
    const adv = $("authAdvancedFold");
    if (adv) adv.open = false;
  }

  async function startQuickGoogleLogin() {
    stopQuickAuthPolling();
    const btn = $("btnQuickGoogleLogin");
    const label = $("btnQuickGoogleLoginLabel");
    btn.disabled = true;
    label.textContent = "正在连接 Google 授权...";

    // Open blank popup synchronously on user gesture to avoid popup blockers.
    const popup = window.open(
      "about:blank",
      "fngdrivesync_google_quick_oauth",
      "width=540,height=680,menubar=no,toolbar=no,status=no"
    );

    try {
      const res = await api("oauth/quick/start", {
        method: "POST",
        body: JSON.stringify({ displayName: "" }),
      });

      state.quickAuth.sessionId = res.sessionId;
      $("quickAuthOpenLink").href = res.authUrl;
      $("quickCallbackInput").value = "";
      $("quickAuthStatusText").textContent = "等待 Google 授权完成...";
      $("quickOAuthStep2").classList.remove("hidden");
      label.textContent = "重新打开 Google 授权页";

      if (popup && !popup.closed) {
        popup.location.href = res.authUrl;
      } else {
        window.open(res.authUrl, "_blank", "noopener");
      }

      setTimeout(() => $("quickCallbackInput")?.focus(), 120);

      // Poll status so direct localhost usage completes automatically without even pasting.
      const sid = res.sessionId;
      state.quickAuth.pollTimer = setInterval(async () => {
        if ($("authModal").classList.contains("hidden") || state.quickAuth.sessionId !== sid) {
          stopQuickAuthPolling();
          return;
        }
        try {
          const st = await api(`oauth/quick/status/${encodeURIComponent(sid)}`);
          if (st.status === "completed") {
            stopQuickAuthPolling();
            $("authModal").classList.add("hidden");
            await loadAll();
            toast(`Google Drive 授权成功（${st.account?.displayName || "已连接"}）`, "ok");
          } else if (st.status === "failed") {
            stopQuickAuthPolling();
            $("quickAuthStatusText").textContent = st.error || "授权失败，请重试";
          } else if (st.status === "expired") {
            stopQuickAuthPolling();
            $("quickAuthStatusText").textContent = "会话已过期，请重新点击上方按钮";
          }
        } catch (_) {}
      }, 1500);
    } catch (err) {
      if (popup && !popup.closed) popup.close();
      label.textContent = "使用 Google 账号授权登录";
      toast(err.message, "err");
    } finally {
      btn.disabled = false;
    }
  }

  async function completeQuickGoogleLogin() {
    if (state.quickAuth.submitting) return;
    const raw = $("quickCallbackInput").value.trim();
    if (!raw) {
      toast("请先粘贴浏览器跳转后的地址栏链接", "err");
      return;
    }
    if (!state.quickAuth.sessionId) {
      toast("请先点击上方「使用 Google 账号授权登录」", "err");
      return;
    }

    state.quickAuth.submitting = true;
    const btn = $("btnQuickComplete");
    btn.disabled = true;
    btn.textContent = "验证中...";
    $("quickAuthStatusText").textContent = "正在向 Google 换取登录令牌...";

    try {
      const res = await api("oauth/quick/complete", {
        method: "POST",
        body: JSON.stringify({
          sessionId: state.quickAuth.sessionId,
          callbackInput: raw,
        }),
      });
      stopQuickAuthPolling();
      $("authModal").classList.add("hidden");
      resetQuickAuthUI();
      await loadAll();
      toast(`Google Drive 授权登录成功（${res.account?.displayName || "已连接"}）`, "ok");
    } catch (err) {
      $("quickAuthStatusText").textContent = err.message;
      toast(err.message, "err");
    } finally {
      state.quickAuth.submitting = false;
      btn.disabled = false;
      btn.textContent = "完成登录";
    }
  }

  function updateAuthModeUI() {
    const isAuto = $("oauthModeAuto").checked;
    $("oauthAutoBox").classList.toggle("hidden", !isAuto);
    $("oauthManualPasteBox").classList.toggle("hidden", isAuto);
    $("btnGoogleSignInLabel").textContent = isAuto
      ? "使用自有 OAuth 授权登录"
      : "打开 Google 授权页（获取回调链接）";
  }

  function openAuthModal() {
    resetQuickAuthUI();
    const callbackURI = computeAutoCallbackURI();
    $("oauthAutoRedirectUri").value = callbackURI;
    // Automatically choose LAN manual flow if accessed via private IPv4 (Google forbids IP redirect_uri).
    if (isRawLanIP(window.location.hostname)) {
      $("oauthModeManual").checked = true;
    } else {
      $("oauthModeAuto").checked = true;
    }
    updateAuthModeUI();
    $("authModal").classList.remove("hidden");
  }

  async function startGoogleSignIn() {
    const clientId = $("oauthClientId").value.trim();
    const clientSecret = $("oauthClientSecret").value.trim();
    const displayName = $("oauthDisplayName").value.trim();
    const isAuto = $("oauthModeAuto").checked;

    if (!clientId || !clientSecret) {
      toast("请先填写 Client ID 与 Client Secret", "err");
      return;
    }

    const btn = $("btnGoogleSignIn");
    btn.disabled = true;
    try {
      const redirectUri = isAuto ? $("oauthAutoRedirectUri").value.trim() : "";
      const res = await api("oauth/start", {
        method: "POST",
        body: JSON.stringify({ displayName, clientId, clientSecret, redirectUri }),
      });

      const popup = window.open(
        res.url,
        "fngdrivesync_google_oauth",
        "width=540,height=680,menubar=no,toolbar=no,status=no"
      );
      if (!popup) {
        // Fallback if browser blocked popup
        window.open(res.url, "_blank", "noopener");
      }

      if (isAuto) {
        toast("已弹出 Google 登录窗口，同意授权后将自动完成登录");
      } else {
        $("oauthManualPasteBox").classList.remove("hidden");
        toast("请在打开的页面完成授权，并复制跳转后的地址栏链接粘贴到下方");
      }
    } catch (err) {
      toast(err.message, "err");
    } finally {
      btn.disabled = false;
    }
  }

  async function completeManualOAuth() {
    const btn = $("btnCompleteManualOAuth");
    btn.disabled = true;
    btn.textContent = "正在验证令牌...";
    try {
      const displayName = $("oauthDisplayName").value.trim() || "Google Drive";
      await api("accounts/oauth/exchange", {
        method: "POST",
        body: JSON.stringify({
          displayName,
          clientId: $("oauthClientId").value.trim(),
          clientSecret: $("oauthClientSecret").value.trim(),
          codeOrUrl: $("oauthCallbackInput").value.trim(),
        }),
      });
      $("oauthCallbackInput").value = "";
      $("oauthClientSecret").value = "";
      $("authModal").classList.add("hidden");
      await loadAll();
      toast("Google Drive 授权登录成功！", "ok");
    } catch (err) {
      toast(err.message, "err");
    } finally {
      btn.disabled = false;
      btn.textContent = "验证并完成登录";
    }
  }

  window.addEventListener("message", async (ev) => {
    if (ev.origin !== window.location.origin) return;
    if (ev.data?.type !== "fngdrivesync:google-oauth-done") return;
    if (ev.data.ok) {
      $("authModal").classList.add("hidden");
      $("oauthClientSecret").value = "";
      await loadAll();
      toast(ev.data.message || "Google Drive 授权登录成功！", "ok");
    } else {
      toast(ev.data.message || "Google 授权未完成", "err");
    }
  });

  // --- Task Modal ---
  function setTaskDirection(dir) {
    const clean = dir === "download" ? "download" : "upload";
    $("taskDirection").value = clean;
    $("taskDirection").dataset.lastOneWayDir = clean;
    updateTaskModalVisibility();
  }

  function setTaskMode(mode) {
    const clean = ["copy", "sync", "bisync"].includes(mode) ? mode : "copy";
    $("taskMode").value = clean;
    if (clean !== "bisync" && $("taskDirection").value === "bidirectional") {
      $("taskDirection").value = $("taskDirection").dataset.lastOneWayDir || "upload";
    }
    document.querySelectorAll("#taskModeCards .mode-card").forEach((card) => {
      card.classList.toggle("active", card.dataset.mode === clean);
    });
    updateTaskModalVisibility();
  }

  function setTaskSchedule(sched) {
    const clean = ["manual", "interval", "cron"].includes(sched) ? sched : "manual";
    $("taskScheduleType").value = clean;
    document.querySelectorAll("#taskScheduleTabs .seg-tab").forEach((tab) => {
      tab.classList.toggle("active", tab.dataset.schedule === clean);
    });
    updateTaskModalVisibility();
  }

  function setTaskInterval(mins) {
    const val = String(mins || 60);
    $("taskIntervalMinutes").value = val;
    document.querySelectorAll("#taskIntervalChips .chip").forEach((chip) => {
      chip.classList.toggle("active", chip.dataset.interval === val);
    });
  }

  function updateTaskModalVisibility() {
    const dir = $("taskDirection").value || "upload";
    const mode = $("taskMode").value || "copy";
    const isBisync = mode === "bisync";
    const sched = $("taskScheduleType").value || "manual";
    const watchOn = $("taskWatchEnabled").checked;

    const swapBtn = $("btnToggleDirection");
    const arrow = $("dirArrowIcon");
    if (isBisync) {
      swapBtn?.classList.add("is-bisync");
      $("dirSwapLabel").textContent = "飞牛与 Google Drive 双向同步";
      if (arrow) {
        arrow.innerHTML = `<path d="m7 8 3-3 3 3"/><path d="M10 5v13"/><path d="m17 16-3 3-3-3"/><path d="M14 19V6"/>`;
      }
    } else {
      swapBtn?.classList.remove("is-bisync");
      $("dirSwapLabel").textContent =
        dir === "download" ? "下载到飞牛 NAS" : "上传到 Google Drive";
      if (arrow) {
        arrow.innerHTML =
          dir === "download"
            ? `<path d="M12 19V5"/><path d="m5 12 7-7 7 7"/>`
            : `<path d="M12 5v14"/><path d="m19 12-7 7-7-7"/>`;
      }
    }

    $("bisyncNoticeBox")?.classList.toggle("hidden", !isBisync);
    $("syncSafetyBox").classList.toggle("hidden", mode !== "sync" && !isBisync);
    $("bisyncAdvancedBox")?.classList.toggle("hidden", !isBisync);
    if ($("taskBackupDirLabel")) {
      $("taskBackupDirLabel").textContent = isBisync
        ? "云端删除归档目录（可选，不可与云端同步目录重叠）"
        : "删除归档目录（可选）";
    }
    $("intervalGroup").classList.toggle("hidden", sched !== "interval");
    $("cronGroup").classList.toggle("hidden", sched !== "cron");

    const canWatch = isBisync || dir === "upload";
    $("watchOptionRow").classList.toggle("hidden", !canWatch);
    if ($("watchOptionSub")) {
      $("watchOptionSub").textContent = isBisync
        ? "检测到飞牛本地增删或目录移动后自动触发双向同步"
        : "检测到本地文件增改后自动触发上传";
    }
    $("watchDebounceBox").classList.toggle("hidden", !watchOn || !canWatch);
  }

  function updateTaskLocalHint(rawPath, semanticPath = "") {
    const hint = $("taskLocalSemanticHint");
    if (!hint) return;
    let display = "";
    if (semanticPath && semanticPath !== rawPath) {
      display = semanticPath;
    } else if (rawPath) {
      const matched = (state.systemInfo?.rootDetails || []).find(
        (r) => rawPath === r.path || rawPath.startsWith(r.path + "/")
      );
      if (matched && matched.semanticPath && matched.semanticPath !== matched.path) {
        display = `${matched.semanticPath}${rawPath.slice(matched.path.length)}`;
      }
    }
    if (display) {
      hint.textContent = display;
      hint.classList.remove("hidden");
    } else {
      hint.textContent = "";
      hint.classList.add("hidden");
    }
  }

  function openTaskModal(task = null, prefill = null) {
    if (state.accounts.length === 0) {
      toast("请先授权登录 Google Drive 账号");
      openAuthModal();
      return;
    }
    const initLocal = task?.localPath || prefill?.localPath || state.systemInfo?.allowedRoots?.[0] || "";
    const initSemantic = task?.localSemanticPath || prefill?.semanticPath || "";
    const mode = task?.mode || "copy";
    const dir = task?.direction === "download" ? "download" : "upload";

    $("taskModalTitle").textContent = task ? "编辑同步任务" : "新建同步任务";
    $("taskId").value = task?.id || "";
    $("taskName").value = task?.name || (prefill?.name ? `${prefill.name} 备份` : "");
    $("taskEnabled").checked = task ? !!task.enabled : true;
    $("taskLocalPath").value = initLocal;
    updateTaskLocalHint(initLocal, initSemantic);
    $("taskRemoteId").value = task?.remoteId || state.accounts[0]?.id || "";
    $("taskRemotePath").value = task?.remotePath || "";
    $("taskUseTrash").checked = task ? !!task.useTrash : true;
    $("taskBackupDir").value = task?.backupDir || "";
    $("taskLocalBackupDir").value = task?.localBackupDir || "";
    $("taskConflictResolve").value = task?.conflictResolve || "newer";
    $("taskBisyncMaxDelete").value = String(task?.bisyncMaxDelete || 50);
    $("taskCronExpr").value = task?.cronExpr || "0 3 * * *";
    $("taskWatchEnabled").checked = !!task?.watchEnabled;
    $("taskWatchDebounce").value = String(task?.watchDebounceSec || 15);
    $("taskExcludeCustom").value = task?.excludeCustom || "";
    $("taskBwLimit").value = task?.bwLimit || "";
    $("taskTransfers").value = String(task?.transfers || 0);
    $("cronPreviewBox").classList.add("hidden");

    setTaskDirection(dir);
    setTaskMode(mode);
    setTaskSchedule(task?.scheduleType || "manual");
    setTaskInterval(task?.intervalMinutes || 60);

    renderExcludePresetCheckboxes(
      task ? task.excludePresets || [] : ["nas_system", "macos_windows", "temp_files"]
    );
    updateTaskModalVisibility();
    $("taskModal").classList.remove("hidden");
  }

  async function saveTaskFromModal() {
    const id = $("taskId").value;
    const mode = $("taskMode").value || "copy";
    const direction =
      mode === "bisync" ? "bidirectional" : $("taskDirection").value || "upload";
    const localPath = $("taskLocalPath").value.trim();
    const excludePresets = Array.from(document.querySelectorAll(".exclude-preset-cb:checked")).map(
      (cb) => cb.value
    );

    let name = $("taskName").value.trim();
    if (!name && localPath) {
      const hintText = $("taskLocalSemanticHint")?.textContent?.trim() || "";
      const folder = (hintText || localPath).split("/").filter(Boolean).pop();
      const suffix =
        mode === "bisync" ? " 双向同步" : mode === "sync" ? " 镜像" : " 备份";
      name = folder ? `${folder}${suffix}` : "Google Drive 同步";
    }

    const payload = {
      name,
      enabled: $("taskEnabled").checked,
      direction,
      mode,
      localPath,
      remoteId: $("taskRemoteId").value,
      remotePath: $("taskRemotePath").value.trim(),
      useTrash: $("taskUseTrash").checked,
      backupDir: $("taskBackupDir").value.trim(),
      localBackupDir: $("taskLocalBackupDir").value.trim(),
      conflictResolve: $("taskConflictResolve").value || "newer",
      bisyncMaxDelete: Number($("taskBisyncMaxDelete").value) || 50,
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
        await api(`tasks/${encodeURIComponent(id)}`, { method: "PUT", body: JSON.stringify(payload) });
        toast("任务已更新", "ok");
      } else {
        await api("tasks", { method: "POST", body: JSON.stringify(payload) });
        toast("同步任务已创建", "ok");
      }
      $("taskModal").classList.add("hidden");
      await refreshDynamic();
    } catch (err) {
      toast(err.message, "err");
    }
  }

  async function previewCron() {
    const box = $("cronPreviewBox");
    try {
      const res = await api("cron/preview", {
        method: "POST",
        body: JSON.stringify({ expr: $("taskCronExpr").value.trim() }),
      });
      box.textContent = "后续执行：" + (res.nextRuns || []).slice(0, 3).map(formatTime).join(" / ");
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
      if (showToast) toast(`已刷新（共 ${(res.roots || []).length} 个授权目录）`, "ok");
      return res.roots || [];
    } catch (err) {
      if (showToast) toast(err.message, "err");
      return [];
    }
  }

  async function pickFnosNativeFolder({ onSelected = null, fallbackToLocalPicker = true, multiple = false } = {}) {
    if (!window.FnosBridge) {
      if (fallbackToLocalPicker) await openLocalPicker();
      return;
    }
    try {
      const res = await window.FnosBridge.pickSharedFolder({
        viaGateway: !!state.systemInfo?.viaGateway,
        multiple,
        onStandaloneResult: async (authResult) => {
          if (authResult.status === "success") {
            const roots = await refreshFnosFolders(false);
            const chosen = Array.isArray(authResult.path) && authResult.path[0] ? authResult.path[0] : "";
            toast("飞牛文件夹已授权", "ok");
            if (chosen && typeof onSelected === "function") {
              const found = roots.find((r) => r.path === chosen);
              onSelected(chosen, found?.semanticPath || chosen);
            }
          }
        },
      });
      if (res.unsupported) {
        if (fallbackToLocalPicker) {
          await openLocalPicker();
        } else {
          toast("请在飞牛桌面打开本应用以唤起系统目录选择器");
        }
        return;
      }
      if (res.openedExternal) {
        toast("已在新窗口打开飞牛文件夹选择器");
        return;
      }
      if (res.ok && res.paths && res.paths.length > 0) {
        const roots = await refreshFnosFolders(false);
        const chosen = res.paths[0];
        const found = roots.find((r) => r.path === chosen);
        toast(`已选择：${found?.semanticPath || chosen}`, "ok");
        if (typeof onSelected === "function") {
          onSelected(chosen, found?.semanticPath || chosen);
        }
      }
    } catch (err) {
      toast(err.message || "调起飞牛文件夹选择器失败", "err");
      if (fallbackToLocalPicker) await openLocalPicker();
    }
  }

  async function openLocalPicker(targetInputId = "taskLocalPath") {
    const cleanTarget = typeof targetInputId === "string" ? targetInputId : "taskLocalPath";
    state.picker = {
      mode: "local",
      remoteId: "",
      currentPath: "",
      parentPath: null,
      targetInputId: cleanTarget,
    };
    $("pickerTitle").textContent =
      cleanTarget === "taskLocalBackupDir"
        ? "选择飞牛本地删除归档目录"
        : "浏览飞牛已授权文件夹";
    $("btnPickerAddFnos").classList.remove("hidden");
    $("pickerModal").classList.remove("hidden");
    const cur = $(cleanTarget)?.value.trim() || "";
    if (cur) await loadPickerPath(cur);
    else await loadLocalRoots();
  }

  async function loadLocalRoots() {
    state.picker.currentPath = "";
    state.picker.parentPath = null;
    $("pickerCurrentPath").value = "（已授权文件夹）";
    const list = $("pickerList");
    list.innerHTML = `<div class="empty-box muted">加载中...</div>`;
    try {
      const res = await api("fs/roots");
      const roots = res.roots || [];
      if (roots.length === 0) {
        list.innerHTML = `<div class="empty-box muted">暂无已授权目录，请点击「+ 从飞牛添加」</div>`;
        return;
      }
      list.innerHTML = roots
        .map(
          (r) => `
        <div class="picker-item" data-pick-path="${esc(r.path)}">
          ${ICO.folder}
          <div>
            <div><strong>${esc(r.semanticPath || r.name)}</strong></div>
            <div class="muted">${esc(r.path)}</div>
          </div>
        </div>`
        )
        .join("");
    } catch (err) {
      list.innerHTML = `<div class="empty-box muted">${esc(err.message)}</div>`;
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
    $("pickerTitle").textContent = "选择 Google Drive 目录";
    $("btnPickerAddFnos").classList.add("hidden");
    $("pickerModal").classList.remove("hidden");
    await loadPickerPath(state.picker.currentPath);
  }

  async function loadPickerPath(targetPath) {
    const list = $("pickerList");
    list.innerHTML = `<div class="empty-box muted">读取中...</div>`;
    try {
      if (state.picker.mode === "local") {
        const res = await api(`fs/list?path=${encodeURIComponent(targetPath)}`);
        state.picker.currentPath = res.path;
        state.picker.parentPath = res.parent || "__ROOTS__";
        $("pickerCurrentPath").value = res.semanticPath || res.path;
        const entries = res.entries || [];
        list.innerHTML =
          entries.length === 0
            ? `<div class="empty-box muted">暂无子目录，可直接点击「选择此目录」</div>`
            : entries
                .map((e) => `<div class="picker-item" data-pick-path="${esc(e.path)}">${ICO.folder}<span>${esc(e.name)}</span></div>`)
                .join("");
      } else {
        const clean = (targetPath || "").replace(/^\/+|\/+$/g, "");
        const res = await api(`accounts/${encodeURIComponent(state.picker.remoteId)}/dirs?path=${encodeURIComponent(clean)}`);
        state.picker.currentPath = res.path || "";
        const segs = state.picker.currentPath ? state.picker.currentPath.split("/") : [];
        state.picker.parentPath = segs.length > 0 ? segs.slice(0, -1).join("/") : null;
        $("pickerCurrentPath").value = "/" + state.picker.currentPath;
        const entries = res.entries || [];
        list.innerHTML =
          entries.length === 0
            ? `<div class="empty-box muted">暂无云端子目录，可直接点击「选择此目录」</div>`
            : entries
                .map((e) => `<div class="picker-item" data-pick-path="${esc(e.path)}">${ICO.cloud}<span>${esc(e.name)}</span></div>`)
                .join("");
      }
    } catch (err) {
      if (state.picker.mode === "local") await loadLocalRoots();
      else list.innerHTML = `<div class="empty-box muted">${esc(err.message)}</div>`;
    }
  }

  // --- Settings Actions ---
  function fixedProxyConfig() {
    return {
      enabled: true,
      scheme: "http",
      host: "172.30.31.2",
      port: 7890,
      username: "",
      password: "",
      noProxy: "localhost,127.0.0.1,::1",
    };
  }

  function readUpdateFromForm() {
    const prev = state.settings?.update || {};
    return {
      checkEnabled: true,
      autoInstall: $("updateAutoInstall").checked,
      checkIntervalHours: prev.checkIntervalHours || 24,
      githubRepo: prev.githubRepo || "zydovech/fnos-gdrive-sync",
      githubToken: "",
    };
  }

  async function saveGlobalSettings(okMsg = "设置已保存") {
    try {
      state.settings = await api("settings", {
        method: "PUT",
        body: JSON.stringify({
          transfers: Number($("setTransfers").value) || 4,
          checkers: Number($("setCheckers").value) || 8,
          bwLimit: $("setBwLimit").value.trim(),
          driveChunkSize: $("setChunkSize").value,
          retries: Number($("setRetries").value) || 3,
          logRetentionDays: Number($("setLogDays").value) || 14,
          proxy: fixedProxyConfig(),
          update: readUpdateFromForm(),
        }),
      });
      renderSettingsForm();
      await refreshDynamic();
      toast(typeof okMsg === "string" ? okMsg : "设置已保存", "ok");
    } catch (err) {
      toast(err.message, "err");
    }
  }

  async function checkForUpdates() {
    const btn = $("btnCheckUpdate");
    btn.disabled = true;
    btn.textContent = "检查中...";
    try {
      state.updateStatus = await api("update/check", { method: "POST" });
      renderUpdateCard();
      toast(state.updateStatus.message || "更新检查完成", state.updateStatus.hasUpdate ? "ok" : "");
    } catch (err) {
      try {
        state.updateStatus = await api("update/status");
        renderUpdateCard();
      } catch (_) {}
      toast(err.message, "err");
    } finally {
      renderUpdateCard();
    }
  }

  function waitForRestartAndReload(targetVersion) {
    if (state.waitingRestart) return;
    state.waitingRestart = true;
    const prevVersion = state.systemInfo?.version || "";
    let attempts = 0;
    let sawDisconnect = false;

    const timer = setInterval(async () => {
      attempts++;
      if (attempts > 30) {
        clearInterval(timer);
        state.waitingRestart = false;
        toast("服务重启耗时较长，请手动刷新页面查看", "err");
        return;
      }
      try {
        const info = await api("system/info");
        if (
          info &&
          ((targetVersion && info.version === targetVersion) ||
            (prevVersion && info.version !== prevVersion) ||
            (sawDisconnect && attempts >= 2))
        ) {
          clearInterval(timer);
          toast(`已平滑更新至 v${info.version}，正在刷新界面...`, "ok");
          setTimeout(() => window.location.reload(), 600);
        }
      } catch (_) {
        sawDisconnect = true;
      }
    }, 1200);
  }

  async function applyOnlineUpdate() {
    const u = state.updateStatus || state.systemInfo?.updateStatus;
    const target = u?.latestVersion || "";
    if (
      !window.confirm(
        `确定立即在线热更新至 v${target}？\n\n程序将自动完成 SHA256 与自检校验，并在原地平滑重启（约 2 秒，PID 不变）。`
      )
    ) {
      return;
    }
    try {
      const res = await api("update/apply", { method: "POST" });
      if (res.status) {
        state.updateStatus = res.status;
        renderUpdateCard();
      }
      toast("新版本校验通过，正在原地重启...", "ok");
      waitForRestartAndReload(target);
    } catch (err) {
      try {
        state.updateStatus = await api("update/status");
        renderUpdateCard();
      } catch (_) {}
      toast(err.message, "err");
    }
  }

  // --- SSE ---
  function connectSSE() {
    const es = new EventSource("./api/events");
    es.addEventListener("progress", (ev) => {
      try {
        const p = JSON.parse(ev.data).progress;
        if (p) {
          const isNewActive = !state.activeProgress.has(p.taskId);
          state.activeProgress.set(p.taskId, p);
          recordSpeedSample();
          renderLiveProgress();
          renderOverview();
          if (isNewActive) {
            renderTasks();
            if (state.selectedTaskId === p.taskId) {
              renderTaskDetail();
              loadTaskDetailRuns(p.taskId);
            }
          }
        }
      } catch (_) {}
    });
    es.addEventListener("run_finished", (ev) => {
      try {
        const payload = JSON.parse(ev.data);
        if (payload.run) {
          state.activeProgress.delete(payload.run.taskId);
          recordSpeedSample();
          renderLiveProgress();
          renderOverview();
          toast(
            `${payload.run.taskName}：${payload.message || payload.run.status}`,
            payload.run.status === "success" ? "ok" : payload.run.status === "canceled" ? "" : "err"
          );
          refreshDynamic();
        }
      } catch (_) {}
    });
    es.addEventListener("watcher", (ev) => {
      try {
        const msg = JSON.parse(ev.data).message;
        if (msg) $("watcherTicker").textContent = msg;
      } catch (_) {}
    });
    es.addEventListener("update_status", (ev) => {
      try {
        const raw = JSON.parse(ev.data).message;
        if (raw) {
          state.updateStatus = JSON.parse(raw);
          renderUpdateCard();
          if (state.updateStatus.state === "restarting") {
            waitForRestartAndReload(state.updateStatus.latestVersion || "");
          }
        }
      } catch (_) {}
    });
    es.addEventListener("state_changed", () => refreshDynamic());
  }

  // --- Events ---
  function bindEvents() {
    document.querySelectorAll(".nav-pill").forEach((b) =>
      b.addEventListener("click", () => switchTab(b.dataset.tab))
    );
    $("btnToggleSidebar")?.addEventListener("click", toggleSidebar);
    $("btnThemeToggle")?.addEventListener("click", toggleTheme);
    $("btnGlobalRefresh")?.addEventListener("click", async () => {
      const btn = $("btnGlobalRefresh");
      btn?.classList.add("is-spinning");
      try {
        await loadAll();
        toast("状态已刷新", "ok");
      } finally {
        setTimeout(() => btn?.classList.remove("is-spinning"), 420);
      }
    });
    $("btnOnboardBind")?.addEventListener("click", openAuthModal);

    document.querySelectorAll("[data-close-modal]").forEach((b) =>
      b.addEventListener("click", () => {
        const modalId = b.dataset.closeModal;
        $(modalId).classList.add("hidden");
        if (modalId === "authModal") stopQuickAuthPolling();
      })
    );
    document.querySelectorAll("#authModalTabs .seg-tab").forEach((b) =>
      b.addEventListener("click", () => {
        document.querySelectorAll("#authModalTabs .seg-tab").forEach((x) => x.classList.remove("active"));
        document.querySelectorAll(".auth-pane").forEach((p) => p.classList.remove("active"));
        b.classList.add("active");
        $(`auth-pane-${b.dataset.authMode}`).classList.add("active");
      })
    );

    $("headerAuthBtn").addEventListener("click", () => {
      if (state.accounts.length === 0) {
        openAuthModal();
      } else {
        switchTab("settings");
        $("accountStripCard")?.scrollIntoView({ behavior: "smooth", block: "start" });
      }
    });
    $("btnGoBindAccount").addEventListener("click", () => {
      switchTab("settings");
      $("accountStripCard")?.scrollIntoView({ behavior: "smooth", block: "start" });
    });
    $("btnBackToTasks").addEventListener("click", closeTaskDetail);
    $("btnQuickGoogleLogin").addEventListener("click", startQuickGoogleLogin);
    $("btnQuickComplete").addEventListener("click", completeQuickGoogleLogin);
    $("quickCallbackInput").addEventListener("paste", () => {
      setTimeout(() => {
        const val = $("quickCallbackInput").value.trim();
        if (val.includes("code=") && state.quickAuth.sessionId) {
          completeQuickGoogleLogin();
        }
      }, 60);
    });
    $("quickCallbackInput").addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") {
        ev.preventDefault();
        completeQuickGoogleLogin();
      }
    });
    $("oauthModeAuto").addEventListener("change", updateAuthModeUI);
    $("oauthModeManual").addEventListener("change", updateAuthModeUI);
    $("btnCopyRedirectUri").addEventListener("click", async () => {
      await navigator.clipboard.writeText($("oauthAutoRedirectUri").value);
      toast("回调 URI 已复制", "ok");
    });
    $("btnGoogleSignIn").addEventListener("click", startGoogleSignIn);
    $("btnCompleteManualOAuth").addEventListener("click", completeManualOAuth);
    $("btnCopyRcloneCmd").addEventListener("click", async () => {
      await navigator.clipboard.writeText('rclone authorize "drive"');
      toast("命令已复制", "ok");
    });

    $("btnSaveTokenAccount").addEventListener("click", async () => {
      try {
        await api("accounts/token", {
          method: "POST",
          body: JSON.stringify({
            displayName: $("tokDisplayName").value.trim(),
            tokenJson: $("tokJsonInput").value.trim(),
          }),
        });
        $("tokDisplayName").value = "";
        $("tokJsonInput").value = "";
        $("authModal").classList.add("hidden");
        await loadAll();
        toast("Google Drive 账号已添加", "ok");
      } catch (err) {
        toast(err.message, "err");
      }
    });

    $("btnSaveSaAccount").addEventListener("click", async () => {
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
        $("authModal").classList.add("hidden");
        await loadAll();
        toast("Service Account 账号已连接", "ok");
      } catch (err) {
        toast(err.message, "err");
      }
    });

    // Task controls
    $("btnNewTask").addEventListener("click", () => openTaskModal(null));
    $("btnSaveTask").addEventListener("click", saveTaskFromModal);
    $("btnToggleDirection").addEventListener("click", () => {
      if ($("taskMode").value === "bisync") {
        toast("双向同步模式下飞牛与 Google Drive 双向互传，无需切换单向箭头");
        return;
      }
      setTaskDirection($("taskDirection").value === "download" ? "upload" : "download");
    });
    document.querySelectorAll("#taskModeCards .mode-card").forEach((card) =>
      card.addEventListener("click", () => setTaskMode(card.dataset.mode))
    );
    document.querySelectorAll("#taskScheduleTabs .seg-tab").forEach((tab) =>
      tab.addEventListener("click", () => setTaskSchedule(tab.dataset.schedule))
    );
    document.querySelectorAll("#taskIntervalChips .chip").forEach((chip) =>
      chip.addEventListener("click", () => setTaskInterval(chip.dataset.interval))
    );
    $("taskWatchEnabled").addEventListener("change", updateTaskModalVisibility);
    $("taskLocalPath").addEventListener("input", () =>
      updateTaskLocalHint($("taskLocalPath").value.trim())
    );
    $("btnPreviewCron").addEventListener("click", previewCron);
    document.querySelectorAll("[data-cron]").forEach((c) =>
      c.addEventListener("click", () => {
        $("taskCronExpr").value = c.dataset.cron;
        previewCron();
      })
    );

    $("btnPickFnosNative").addEventListener("click", () =>
      pickFnosNativeFolder({
        fallbackToLocalPicker: true,
        onSelected: (path, semantic) => {
          $("taskLocalPath").value = path;
          updateTaskLocalHint(path, semantic);
          if (!$("taskName").value.trim()) {
            const folder = (semantic || path).split("/").filter(Boolean).pop();
            const mode = $("taskMode").value || "copy";
            const suffix =
              mode === "bisync" ? " 双向同步" : mode === "sync" ? " 镜像" : " 备份";
            if (folder) $("taskName").value = `${folder}${suffix}`;
          }
        },
      })
    );
    $("btnPickLocalDir").addEventListener("click", () => openLocalPicker("taskLocalPath"));
    $("btnPickLocalBackupDir")?.addEventListener("click", () =>
      openLocalPicker("taskLocalBackupDir")
    );
    $("btnPickRemoteDir").addEventListener("click", openRemotePicker);
    $("btnPickerAddFnos").addEventListener("click", () =>
      pickFnosNativeFolder({
        fallbackToLocalPicker: false,
        onSelected: async (path) => loadPickerPath(path),
      })
    );
    $("btnPickerUp").addEventListener("click", () => {
      if (state.picker.mode === "local") {
        if (!state.picker.parentPath || state.picker.parentPath === "__ROOTS__") loadLocalRoots();
        else loadPickerPath(state.picker.parentPath);
      } else if (state.picker.parentPath !== null) {
        loadPickerPath(state.picker.parentPath);
      }
    });
    $("btnPickerNewDir").addEventListener("click", async () => {
      const name = window.prompt("新建文件夹名称：");
      if (!name || !name.trim()) return;
      try {
        if (state.picker.mode === "local") {
          if (!state.picker.currentPath) {
            toast("请先进入一个已授权目录", "err");
            return;
          }
          await api("fs/mkdir", { method: "POST", body: JSON.stringify({ parent: state.picker.currentPath, name: name.trim() }) });
        } else {
          const full = state.picker.currentPath ? `${state.picker.currentPath}/${name.trim()}` : name.trim();
          await api(`accounts/${encodeURIComponent(state.picker.remoteId)}/mkdir`, {
            method: "POST",
            body: JSON.stringify({ path: full }),
          });
        }
        await loadPickerPath(state.picker.currentPath);
        toast("文件夹已创建", "ok");
      } catch (err) {
        toast(err.message, "err");
      }
    });
    $("btnPickerConfirm").addEventListener("click", () => {
      if (state.picker.mode === "local" && !state.picker.currentPath) {
        toast("请先点选一个具体目录", "err");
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
      if (item) loadPickerPath(item.dataset.pickPath);
    });

    // Settings
    $("btnSaveSettings2").addEventListener("click", () => saveGlobalSettings("设置已保存"));
    $("updateAutoInstall").addEventListener("change", () =>
      saveGlobalSettings($("updateAutoInstall").checked ? "已开启空闲自动更新" : "已关闭自动更新")
    );
    $("btnCheckUpdate").addEventListener("click", checkForUpdates);
    $("btnApplyUpdate").addEventListener("click", applyOnlineUpdate);
    $("btnAddFnosFolder").addEventListener("click", () =>
      pickFnosNativeFolder({ fallbackToLocalPicker: false, multiple: true })
    );
    $("btnRefreshFnosFolders").addEventListener("click", () => refreshFnosFolders(true));
    $("btnOpenFnosSettings").addEventListener("click", () => window.FnosBridge?.openAppSetting());

    // Logs
    $("logTaskFilter").addEventListener("change", loadRuns);
    $("btnRefreshLogs").addEventListener("click", loadRuns);
    $("btnClearLogs").addEventListener("click", async () => {
      if (!window.confirm("清空所有已完成的历史日志吗？")) return;
      await api("runs", { method: "DELETE" });
      await loadRuns();
      if (state.selectedTaskId) {
        await loadTaskDetailRuns(state.selectedTaskId);
      }
      toast("已清空", "ok");
    });
    $("logSearchInput").addEventListener("input", (ev) => {
      const q = ev.target.value.trim().toLowerCase();
      $("logModalPre").textContent = !q
        ? state.currentLogText
        : state.currentLogText
            .split("\n")
            .filter((l) => l.toLowerCase().includes(q))
            .join("\n") || "无匹配日志";
    });
    $("btnCopyLogText").addEventListener("click", async () => {
      await navigator.clipboard.writeText($("logModalPre").textContent);
      toast("已复制日志", "ok");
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

    // Keyboard activation for clickable task cards
    document.body.addEventListener("keydown", (ev) => {
      if (ev.key !== "Enter" && ev.key !== " ") return;
      const openCard = ev.target.closest?.("[data-open-task]");
      if (openCard && ev.target === openCard) {
        ev.preventDefault();
        openTaskDetail(openCard.dataset.openTask);
      }
    });

    // Delegated actions
    document.body.addEventListener("click", async (ev) => {
      if (ev.target.closest("#heroAuthBtn")) {
        openAuthModal();
        return;
      }
      if (ev.target.closest("#btnEmptyNewTask, #dashHeroNewTask")) {
        openTaskModal(null);
        return;
      }
      const gotoTab = ev.target.closest("[data-goto-tab]");
      if (gotoTab) {
        switchTab(gotoTab.dataset.gotoTab);
        return;
      }
      const quickBw = ev.target.closest("[data-quick-bw]");
      if (quickBw) {
        const val = quickBw.dataset.quickBw ?? "";
        $("setBwLimit").value = val;
        await saveGlobalSettings(val ? `全局限速已设为 ${val}` : "已切换为不限速");
        return;
      }
      const dashAcc = ev.target.closest("[data-dash-acc]");
      if (dashAcc) {
        state.dashAccountIdx = Number(dashAcc.dataset.dashAcc) || 0;
        renderOverview();
        return;
      }
      const dashFilter = ev.target.closest("[data-dash-filter]");
      if (dashFilter) {
        state.dashActivityFilter = dashFilter.dataset.dashFilter || "all";
        renderOverview();
        return;
      }
      const syncRoot = ev.target.closest("[data-sync-root]");
      if (syncRoot) {
        const localPath = syncRoot.dataset.syncRoot;
        const semanticPath = syncRoot.dataset.syncSemantic || localPath;
        const name = semanticPath.split("/").filter(Boolean).pop() || "";
        openTaskModal(null, { localPath, semanticPath, name });
        return;
      }
      const delRoot = ev.target.closest("[data-del-root]");
      if (delRoot) {
        const path = delRoot.dataset.delRoot;
        if (!window.confirm(`确定移除飞牛目录「${path}」的访问授权？`)) return;
        try {
          await api("fnos/folders", { method: "DELETE", body: JSON.stringify({ path }) });
          toast("已移除目录授权", "ok");
          await refreshDynamic();
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }
      const runBtn = ev.target.closest("[data-run-task]");
      if (runBtn) {
        try {
          await api(`tasks/${encodeURIComponent(runBtn.dataset.runTask)}/run`, {
            method: "POST",
            body: JSON.stringify({ dryRun: false }),
          });
          toast("同步已启动", "ok");
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }
      const dryBtn = ev.target.closest("[data-dry-task]");
      if (dryBtn) {
        try {
          await api(`tasks/${encodeURIComponent(dryBtn.dataset.dryTask)}/run`, {
            method: "POST",
            body: JSON.stringify({ dryRun: true }),
          });
          toast("试运行已启动（不修改文件）", "ok");
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }
      const resyncBtn = ev.target.closest("[data-resync-task]");
      if (resyncBtn) {
        if (
          !window.confirm(
            "确定重新建立双向同步基线？\n\n本次运行将合并飞牛与 Google Drive 两端现有文件（不会删除任何一端的文件），并重新建立双向对比索引。"
          )
        ) {
          return;
        }
        try {
          await api(`tasks/${encodeURIComponent(resyncBtn.dataset.resyncTask)}/run`, {
            method: "POST",
            body: JSON.stringify({ dryRun: false, resync: true, force: false }),
          });
          toast("双向基线重建已启动", "ok");
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }
      const forceBtn = ev.target.closest("[data-force-task]");
      if (forceBtn) {
        if (
          !window.confirm(
            "确定强制放行本次双向变更？\n\n将跳过单次最大删除比例保护（空目录防清空保护仍然生效），把单端大批量删片或整目录迁移同步到另一端。"
          )
        ) {
          return;
        }
        try {
          await api(`tasks/${encodeURIComponent(forceBtn.dataset.forceTask)}/run`, {
            method: "POST",
            body: JSON.stringify({ dryRun: false, resync: false, force: true }),
          });
          toast("已强制放行并启动双向同步", "ok");
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }
      const stopBtn = ev.target.closest("[data-stop-task]");
      if (stopBtn) {
        try {
          await api(`tasks/${encodeURIComponent(stopBtn.dataset.stopTask)}/stop`, { method: "POST" });
          toast("正在停止同步...");
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }
      const editBtn = ev.target.closest("[data-edit-task]");
      if (editBtn) {
        const t = state.tasks.find((x) => x.id === editBtn.dataset.editTask);
        if (t) openTaskModal(t);
        return;
      }
      const delTask = ev.target.closest("[data-del-task]");
      if (delTask) {
        const delId = delTask.dataset.delTask;
        if (!window.confirm("确定删除该同步任务？（不会删除本地或云端文件）")) return;
        try {
          await api(`tasks/${encodeURIComponent(delId)}`, { method: "DELETE" });
          if (state.selectedTaskId === delId) closeTaskDetail();
          toast("任务已删除", "ok");
          await refreshDynamic();
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }
      const testAcc = ev.target.closest("[data-test-acc]");
      if (testAcc) {
        const oldHtml = testAcc.innerHTML;
        const isIconOnly = !testAcc.textContent.trim();
        testAcc.disabled = true;
        if (isIconOnly) testAcc.classList.add("is-spinning");
        else testAcc.textContent = "测试中...";
        try {
          const res = await api(`accounts/${encodeURIComponent(testAcc.dataset.testAcc)}/test`, { method: "POST" });
          toast(`连接成功，剩余空间 ${formatBytes(res.quota?.free)}`, "ok");
          await loadAll();
        } catch (err) {
          toast(err.message, "err");
        } finally {
          testAcc.disabled = false;
          testAcc.classList.remove("is-spinning");
          testAcc.innerHTML = oldHtml;
        }
        return;
      }
      const delAcc = ev.target.closest("[data-del-acc]");
      if (delAcc) {
        if (!window.confirm("确定移除该 Google Drive 账号？")) return;
        try {
          await api(`accounts/${encodeURIComponent(delAcc.dataset.delAcc)}`, { method: "DELETE" });
          toast("账号已移除", "ok");
          await loadAll();
        } catch (err) {
          toast(err.message, "err");
        }
        return;
      }
      const refreshTaskRunsBtn = ev.target.closest("[data-refresh-task-runs]");
      if (refreshTaskRunsBtn) {
        await loadTaskDetailRuns(refreshTaskRunsBtn.dataset.refreshTaskRuns);
        toast("执行记录已刷新", "ok");
        return;
      }
      const logBtn = ev.target.closest("[data-view-log]");
      if (logBtn) {
        $("logModalTitle").textContent = `日志 · ${logBtn.dataset.logName || ""}`;
        $("logSearchInput").value = "";
        $("logModalPre").textContent = "加载中...";
        $("logModal").classList.remove("hidden");
        try {
          const text = await api(`runs/${encodeURIComponent(logBtn.dataset.viewLog)}/log`);
          state.currentLogText = typeof text === "string" ? text : JSON.stringify(text, null, 2);
          state.currentLogFilename = `fngdrivesync-${logBtn.dataset.viewLog}.log`;
          $("logModalPre").textContent = state.currentLogText || "（暂无日志）";
        } catch (err) {
          $("logModalPre").textContent = `读取失败：${err.message}`;
        }
        return;
      }
      if (ev.target.closest(".task-card-foot, .detail-actions, .detail-error-actions, .live-stop-btn")) {
        return;
      }
      const openCard = ev.target.closest("[data-open-task]");
      if (openCard) {
        openTaskDetail(openCard.dataset.openTask);
      }
    });
  }

  async function initFnosBridge() {
    if (!window.FnosBridge) return;
    try {
      const info = await window.FnosBridge.init();
      if (info.hostEmbedded) $("btnOpenFnosSettings").classList.remove("hidden");
    } catch (_) {}
  }

  initShellPrefs();
  bindEvents();
  loadAll();
  connectSSE();
  if (window.FnosBridge) initFnosBridge();
  else window.addEventListener("fnos-bridge-ready", initFnosBridge, { once: true });
})();
