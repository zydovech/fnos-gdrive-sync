# Google Drive 同步（飞牛 fnOS 原生应用 · Rust）

面向 **飞牛 fnOS (x86_64)** 打造的轻量原生 Google Drive 同步应用：采用 **Rust（Tokio + Axum + notify + cron + rust-embed）静态编译二进制** + **内置官方 rclone v1.76.1 同步引擎**，无需 Docker、无需安装 Python/Node 运行时，直接通过飞牛应用中心上传 `.fpk` 安装包即可使用。

## 核心特性

- **原生零依赖 · 静态 musl 编译**：主程序采用 Rust 针对 `x86_64-unknown-linux-musl` 静态编译，无 glibc 版本冲突风险，空载内存仅数 MB。
- **飞牛统一网关深度集成**：采用 fnOS 官方推荐的统一网关（`/app/fngdrivesync` + Unix Socket `app.sock`），自动复用飞牛管理员登录态，**原生支持局域网、DDNS 及 FN Connect 远程访问**，无需额外放行端口。
- **最小权限与目录授权安全**：以专用非 root 包用户 `fngdrivesync` 运行；所有本地目录操作均严格校验飞牛授权目录边界与符号链接防逃逸。
- **内置 HTTP / HTTPS / SOCKS5 代理**：统一作用于 Google OAuth 令牌换取、云盘容量查询、云端目录浏览与全部 rclone 同步进程，内置一键连通性延迟检测。
- **极简免配置 Google Drive 授权登录（免 SSH、免申请 Client ID）**：
  1. **一键快捷授权（默认推荐）**：内置 `rclone` 官方认证 OAuth，打开直接点「使用 Google 账号授权登录」即可跳转 Google 同意授权，粘贴回调链接自动完成登录（也兼容本机直连免粘贴）。
  2. **高级方式（折叠可选）**：自有 Google Cloud OAuth 弹窗自动回调、`rclone authorize "drive"` Token 导入、Service Account 团队共享盘密钥导入。
- **丰富的同步策略**：
  - **真双向同步（`bisync`）**：支持在 Google Drive 或飞牛任意一端新增、删除照片、重命名文件或调整目录结构并双向互相同步；首次运行自动建立基线，内置跨目录移动/重命名零流量追踪（`--track-renames`）、双端冲突解决策略与单次最大删除比例防误删保护
  - 单向增量备份（`copy`：仅新增/更新，不删目标）与完全镜像（`sync`：支持云端回收站保护及 `--backup-dir` 归档）
  - 单向支持方向配置：`飞牛 → Google Drive` 或 `Google Drive → 飞牛`
  - 固定间隔 / 标准 5 段式 Cron 定时调度（带未来 5 次执行时间预览）
  - 基于 Linux `inotify` 的递归文件变动实时监控 + 可配置防抖延迟
  - 内置 NAS / macOS / Windows / 临时文件 / 开发缓存排除预设 + 自定义 glob 规则
  - `--dry-run` 试运行预览 + SSE 实时传输进度条、速度、ETA 与完整日志查看下载

- **软件自动更新（无需 root）**：
  - 支持在「设置 → 软件更新」定时检查 GitHub Releases、开启**空闲自动热更新**或手动一键在线升级；
  - 每次更新均经过 `SHA256SUMS` 哈希校验 + ELF64 x86_64 架构校验 + `--version` 自检，原子替换后通过 `exec` 原地重启（保持 PID 不变），启动异常自动回退内置版本；
  - 同时支持私有仓库只读 Token（`Contents: Read`）、应用内经代理下载最新 `.fpk`，以及可选的 NAS 定时脚本 [`scripts/fnos-auto-update.sh`](scripts/fnos-auto-update.sh)（调用 `appcenter-cli install-fpk` 完成完整包级自动升级）。

---

## 安装到飞牛 fnOS（x86_64）

1. 从 GitHub Releases 获取最新的 `fngdrivesync-<version>-x86.fpk` 文件并下载到电脑或 NAS。
2. 登录飞牛 fnOS 桌面，打开 **「应用中心」**。
3. 点击右上角 **「手动安装」**（或 **「设置 → 手动安装应用」**），选择 `.fpk` 安装包并确认安装。
4. 点击飞牛桌面上的 **「Google Drive 同步」** 图标打开中文 Web 管理面板。
5. **在应用内直接选择飞牛文件夹（无需重启）**：
   - 在 **「新建同步任务」** 或 **「设置 → 飞牛已授权文件夹」** 中点击 **「+ 从飞牛选择」**，应用会直接调起飞牛系统原生文件夹选择器，选择确认后立即写入 ACL 授权并自动回填，无需离开应用或重启。
   - 如需同步某个已授权文件夹下的特定子目录，点击 **「浏览子目录」** 即可逐级浏览或新建文件夹。
   - *兼容旧版 fnOS (< 1.2.0401)*：也可在 **「应用中心 → Google Drive 同步 → 应用设置 → 文件夹权限」** 中勾选共享目录后重启应用；安装时亦默认提供 `fngdrivesync/sync` 共享目录。

> **安全说明**：本应用入口配置为仅限飞牛管理员可见与访问（`allUsers: false` + 后端校验 `X-Trim-Isadmin`）。

---

## 首次使用配置流程

1. **配置网络代理（如需要）**：若飞牛 NAS 已通过 Mihomo/Clash 旁路由开启 TUN 透明代理，直接保持「关闭（直连）」并点击 **「测试连接 Google」** 验证即可；否则开启代理填入 `127.0.0.1:7890` 等地址保存。
2. **绑定 Google Drive 账号**：点击右上角 **「授权登录 Google」**，按界面提示完成一键弹窗 OAuth 授权（或导入 `rclone authorize "drive"` 令牌）。建议在 Google Cloud 控制台将 OAuth 同意屏幕发布为「生产环境（Publish App）」以免测试态 7 天后过期。
3. **创建同步任务**：点击 **「+ 新建任务」**，选择飞牛文件夹与云端目录、同步模式（推荐初次使用 `增量备份 copy`）、定时计划或实时监控，并可先点击 **「试运行」** 预览文件清单后再正式同步。
4. **开启软件自动更新（可选）**：进入 **「设置 → 软件更新」**，若仓库保持私有，在「更新源与私有仓库配置」中填入只读 Fine-grained Token（`Contents: Read`），勾选「发现新版本且空闲时自动热更新」并保存。

---

## 从源码本地构建与调试

### 环境要求

- Rust 工具链（`rustup target add x86_64-unknown-linux-musl`）
- `musl-tools`（Linux 静态编译 `ring` 所需：`sudo apt-get install musl-tools`）
- Python 3（用于生成图标 PNG）
- `tools/rclone`（Linux amd64 二进制）与 `tools/fnpack`（飞牛官方打包工具）

### 一键重新打包 `.fpk` 与热更新二进制

```bash
chmod +x scripts/build-fpk.sh
./scripts/build-fpk.sh
```

构建产物输出至 `dist/fngdrivesync-<version>-x86.fpk`、`dist/fngdrivesync-<version>-linux-x86_64` 及 `dist/SHA256SUMS`。

### 可选：NAS 侧完整 `.fpk` 定时自动升级（Cron）

如希望连同飞牛应用中心版本号与 `manifest` 元数据一并自动升级，可在飞牛 SSH 中配合 [`scripts/fnos-auto-update.sh`](scripts/fnos-auto-update.sh) 添加每日定时任务：

```bash
chmod +x /vol1/scripts/fnos-auto-update.sh
# 示例：每天凌晨 4 点检测并调用 appcenter-cli install-fpk 原地无损升级
# 0 4 * * * GITHUB_TOKEN="github_pat_xxx" /vol1/scripts/fnos-auto-update.sh >> /var/log/fngdrivesync-update.log 2>&1
```

### 本地独立调试运行（开发机）

```bash
cargo run -- \
  --data-dir ./dev-data \
  --rclone-bin ./tools/rclone \
  --http 127.0.0.1:18456 \
  --dev
```

随后在浏览器访问 `http://127.0.0.1:18456/` 即可体验完整管理界面（`--dev` 模式会自动在 `./dev-data/local-sync` 创建一个测试同步目录）。
