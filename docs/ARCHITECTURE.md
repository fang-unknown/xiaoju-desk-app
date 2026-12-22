# 系统总架构与模块拆解

## 1. 整体架构（单桌面端 + 手机零安装 PWA）

将原本分散在服务器、Mac 脚本和手机上的能力全部收拢到单个跨平台桌面端 App（Mac / Windows），手机端只作为纯黑 OLED 显示与触控终端，通过局域网 WebSocket 与桌面端直连。

```mermaid
flowchart LR
    desktop["桌面端 App (Tauri v2 / Rust)\n托盘常驻 · axum服务 · AI监控 · 音乐FFT · 语音大脑"]
    pwa["旧手机浏览器 / PWA (Android / iPhone / iPad)\n纯黑 OLED Canvas · Wake Lock · 触控交互"]
    agents["本机编程 Agent\nClaude Code / Codex / Cursor / Antigravity"]
    mcps["第三方 MCP Servers\nObsidian / Notion / HA / Jellyfin / GitHub"]

    desktop -- "局域网 WebSocket (状态 / 额度 / 审批 / 60fps FFT)" --> pwa
    pwa -- "触控事件 (放行拒绝 / 点此追问 / 切歌 / 摸头)" --> desktop
    agents <--> desktop
    desktop <--> mcps
```

## 2. 桌面端核心模块（`apps/desktop/src-tauri/src/`）

| 模块 | 职责说明 |
| :--- | :--- |
| `main.rs` | 主程序入口；同时支持 `xiaoju-desk hook <event>` 子命令，给外部 CLI 做毫秒级（< 5ms）回调入口，彻底淘汰 Python Hook 脚本 |
| `tray.rs` | 系统托盘菜单、开机自启（`tauri-plugin-autostart`）、单实例锁；默认不建窗口，点开设置才动态创建 WebView，关闭即销毁 |
| `server/` | 内嵌 `axum` HTTP + WebSocket 服务，通过 `rust-embed` 托管 `apps/oled-display` 静态页，生成局域网扫码配对二维码 |
| `agents/busy.rs` | 用 `notify` 原生文件系统事件（FSEvents / ReadDirectoryChangesW）监听 AI 工具活跃状态，配合进程与通知中心兜底 |
| `agents/quota.rs` | 读取本机 Codex / Claude / Antigravity 用量与重置倒计时，推送给 VR 5H 光环与营地监控页 |
| `agents/hooks.rs` | 为头部工具提供无损增量 Hook 安装/备份/还原，并维护 OLED 实体审批的长轮询队列 |
| `agents/dispatch.rs` | 后台派活（Claude `--output-format json` 提 `session_id` / Codex `exec resume --last` / AGY 上下文拼接）与 `LastAgentTask` 原会话追问 |
| `media/macos.rs` | 薄 Swift/ObjC 桥接：MediaRemote 获取 Now Playing 与播控 + CoreAudio Process Tap（macOS 14.2+）零驱动抓取系统音频 + `rustfft` |
| `media/windows.rs` | Windows GSMTC 系统媒体同步与播控 + WASAPI Loopback 系统音频捕获 + `rustfft` |
| `presence/` | 跨平台键鼠空闲检测（macOS `CGEvent` / Windows `GetLastInputInfo`），驱动息屏护屏、久坐喝水提醒与语音输入法避让 |
| `voice/` | 按需启用的本地语音流水线：`cpal` 采电脑麦 -> `sherpa-onnx` 本地唤醒与 SenseVoice 转写 -> OpenAI 兼容 LLM -> TTS 流式播报 -> 播后 6 秒追问窗 |
| `mcp/` | 双向 MCP 引擎（基于 Rust `rmcp`），详见 `docs/MCP_AGENT_DESIGN.md` |

## 3. 手机端（`apps/oled-display/`）

- 100% 复用现有纯黑 `#000000` OLED Canvas 前端资产：大眼待机、VR 镜片多图标（1–6 个自适应排版）+ 5H 额度光环、营地监控 3 页、独占审批弹层、25 秒一键追问胶囊、黑胶音乐舞台与律动波形。
- 接入 `Screen Wake Lock API` 防息屏，配合 `manifest.json` 添加到主屏幕全屏显示，零安装、支持旧 Android / iPhone / iPad。

## 4. 全功能用户上手清单

### 主线全功能（零额外软件，App 引导内 3 分钟完成）
涵盖桌宠护屏、AI Agent 实体控制台、触控审批与追问、全播放器音乐舞台与 FFT 律动、本地语音助手：
1. **系统权限授权**：麦克风（电脑麦拾音）、系统音频录制（免驱 FFT 律动）、辅助功能/输入监控（在座检测与输入法避让）。
2. **手机扫码连副屏**：同 Wi-Fi 下浏览器扫码，点一次「添加到主屏幕」全屏打开。
3. **一键接入 AI 工具**：勾选本机已装工具，点击自动安装 Hooks（可一键还原）。
4. **开启语音与插件（按需）**：填入 OpenAI 兼容 API Key，点一次自动下载离线语音包（约 220MB）；第三方服务通过 MCP 管理页导入 `mcp.json`。

### 硬件级极客扩展（默认关闭，开启时需额外配置）
1. **手机前置摄像头识物 / 追脸**：因浏览器强制 HTTPS 才能调摄像头，需扫码下载桌面端生成的本地自签证书并在手机系统里手动信任一次。
2. **旧安卓机充当跨电脑全局共享麦克风**：需手机插 USB 开启调试模式，且电脑安装虚拟声卡驱动（macOS BlackHole 2ch / Windows VB-CABLE）。
