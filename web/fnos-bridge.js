import { TrimApp } from "./vendor/trim-web-app.mjs";

const APP_NAME = "fngdrivesync";
// Include "storage" so fnOS administrators can browse and authorize any folder across all NAS storage pools (/vol1, /vol2, all users, etc.).
const SIDEBAR_GROUPS = [
  "myFiles",
  "storage",
  "team",
  "external",
  "remote",
  "otherShare",
  "favorites",
];

let sdk = null;
let initDone = false;
let pendingCallbackHandler = null;

async function ensureSdk() {
  if (initDone) return sdk;
  initDone = true;
  try {
    sdk = new TrimApp({ appName: APP_NAME });
    // Avoid blocking indefinitely outside fnOS host.
    await Promise.race([
      sdk.ready().catch(() => {}),
      new Promise((resolve) => setTimeout(resolve, 1200)),
    ]);
  } catch (err) {
    console.warn("[FnosBridge] TrimApp init skipped:", err);
    sdk = null;
  }
  return sdk;
}

window.addEventListener("message", (event) => {
  if (event.origin !== window.location.origin) return;
  if (event.data?.type !== "fngdrivesync:auth-result") return;
  const result = event.data.result || {};
  const expected = sessionStorage.getItem("fngdrivesync_auth_state") || "";
  if (expected && result.state && result.state !== expected) return;
  sessionStorage.removeItem("fngdrivesync_auth_state");
  if (typeof pendingCallbackHandler === "function") {
    const fn = pendingCallbackHandler;
    pendingCallbackHandler = null;
    fn(result);
  }
});

function randomState() {
  const arr = new Uint8Array(12);
  crypto.getRandomValues(arr);
  return Array.from(arr, (b) => b.toString(16).padStart(2, "0")).join("");
}

window.FnosBridge = {
  async init() {
    const s = await ensureSdk();
    return {
      sdkLoaded: !!s,
      isWeb: !!s?.isWeb,
      isStandaloneWeb: s ? !!s.isStandaloneWeb : true,
      hostEmbedded: Boolean(s && !s.isStandaloneWeb),
    };
  },

  /**
   * Opens fnOS native shared folder picker (`pickSharedFile`).
   * - Inside fnOS Desktop/App host: invokes `sdk.pickSharedFile(...)` directly.
   * - Standalone browser over fnOS Unified Gateway: opens `sdk.openAppAuth('pickSharedFile', ...)`.
   * - Local/non-fnOS browser: returns `{ unsupported: true }`.
   */
  async pickSharedFolder({ viaGateway = false, multiple = false, onStandaloneResult = null } = {}) {
    const s = await ensureSdk();
    if (!s) {
      return { unsupported: true };
    }

    // 1. Inside fnOS Desktop iframe or fnOS mobile App WebView
    if (!s.isStandaloneWeb) {
      const res = await s.pickSharedFile({
        title: "选择要同步到 Google Drive 的飞牛文件夹",
        okText: "确认并授权",
        sidebarGroup: SIDEBAR_GROUPS,
        multiple: !!multiple,
        creatable: true,
      });
      if (!res) {
        return { canceled: true, paths: [] };
      }
      if (res.code !== 0) {
        throw new Error(res.msg || `飞牛目录选择失败 (code=${res.code})`);
      }
      const paths = Array.isArray(res.data) ? res.data.filter(Boolean) : [];
      return { ok: true, paths };
    }

    // 2. Standalone browser tab opened via fnOS Unified Gateway (/app/fngdrivesync/)
    if (viaGateway) {
      const authState = randomState();
      sessionStorage.setItem("fngdrivesync_auth_state", authState);
      pendingCallbackHandler = onStandaloneResult;
      await s.openAppAuth(
        "pickSharedFile",
        {
          appName: APP_NAME,
          sidebarGroup: SIDEBAR_GROUPS,
          redirectUri: "/app/fngdrivesync/callback.html",
          state: authState,
        },
        {
          target: "_blank",
          features: "width=780,height=640",
        }
      );
      return { openedExternal: true };
    }

    // 3. Running locally outside fnOS
    return { unsupported: true };
  },

  async openAppSetting() {
    const s = await ensureSdk();
    if (s && !s.isStandaloneWeb && typeof s.openAppSetting === "function") {
      await s.openAppSetting();
      return true;
    }
    return false;
  },
};

window.dispatchEvent(new CustomEvent("fnos-bridge-ready"));
