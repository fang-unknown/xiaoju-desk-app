# XiaoJu Desk App 落地路线图

按依赖顺序与「每阶段独立可验收、不返工」原则拆分为 6 个阶段：

## Step 1：Phase 1 闭环 — AI 实体控制台（当前阶段）
- [x] 抽离共享纯黑 OLED 前端（`apps/oled-display`）+ 6 个 AI 图标 + `bridge.js`（Wake Lock）
- [x] 搭建 Tauri v2（Rust）托盘、内嵌 `axum` 服务、SVG 二维码配对、迷你 OLED 小窗、本机 AI 活跃与 Codex 额度监听
- [x] 实现无损 Hook 管理器（`hooks.rs`）：Claude Code / Codex / Antigravity 自动备份、增量注入与一键还原
- [x] 实现 `< 5ms` 审批与事件子命令（`main.rs`：`hook claude-permission` / `claude-pre` / `claude-stop` / `agy-pre` / `agy-stop` / `codex-done`）
- [x] 实现本机在座与久坐检测（`presence.rs`，macOS `CGEvent` 驱动离座自动护屏与久坐提醒）

## Step 2：Phase 2 — 音乐舞台同步与零驱动 FFT 律动（已全部完成）
- [x] macOS MediaRemote 实时同步系统音乐（封面、进度、本地 LRC 歌词解析、原生 MediaRemote 切歌/暂停控制）
- [x] ScreenCaptureKit + Accelerate vDSP 零驱动 FFT 律动自动按需拉起与 30fps 广播（`/api/live_beat` 双向读写）
- [x] 长连接实时推送流（`GET /api/stream` SSE + `bridge.js` 自动订阅，实时推送律动、音乐、VR 图标与审批弹窗）

## Step 3：v0.1.0 首次真机验收与极简包体达标
- [ ] `cargo tauri build` 输出首个 Release `.dmg`，实测包体（目标 8–12 MB）与常驻内存（目标 20–40 MB）
- [ ] 旧手机扫码真机联调完整链路（VR 多图标 -> 真审批 -> 音乐律动 -> 离座息屏），打 `v0.1.0` 标签

## Step 4：Phase 3A — OpenAI 兼容大脑 + 双向 MCP + 原会话追问（已全部完成）
- [x] 在 `crates/xiaoju-core` 与 `config.rs` 落地 OpenAI 兼容协议、多模型预设（OpenAI / Gemini / DeepSeek / 通义千问 / Ollama）与 `~/.xiaoju-desk/config.json` 持久化
- [x] 落地双向 MCP：Client 支持标准 `mcp.json`（stdio / http）解析导入；Server 暴露 `POST /mcp` JSON-RPC 2.0 端点与 4 个原生硬件工具（`xiaoju_speak` / `xiaoju_ask_approval` / `xiaoju_set_status` / `xiaoju_dispatch_agent`）
- [x] 迁入后台编程派活（`dispatch.rs`）与 `LastAgentTask` 原会话续接（Claude `--resume` / Codex `exec resume --last`）+ 25 秒追问胶囊广播与桌面控制台 UI

## Step 5：Phase 3B — 按需下载离线语音助手（已全部完成）
- [x] `voice/model_manager.rs` 双源按需下载 `sherpa-onnx` 唤醒词、SenseVoice Int8 与 Silero VAD 模型（不进安装包，支持国内镜像优先 + 自动回退 + 自定义局域网镜像）
- [x] `voice/pipeline.rs` 离线意图路由（语音审批放行/拒绝、音乐切歌/暂停、后台派活与原会话续接）+ macOS 原生免费 TTS + 播后 6 秒追问窗 SSE 实时倒计时广播与控制台面板

## Step 6：Phase 4 — 手机端极薄原生 App（Android + iOS 双端骨架已全部完成）
- [x] Android Kotlin 极薄原生壳（`apps/mobile-android`，目标 3–5 MB：`MainActivity.kt` 纯黑沉浸式 WebView + `WebViewAssetLoader` 离线内嵌 `apps/oled-display` + `XiaoJuNativeBridge.kt` + `AmbientAudioMeter.kt` + `DesktopDiscovery.kt`）
- [x] iOS Swift 极薄原生壳（`apps/mobile-ios`，目标 2–3 MB：`OledSchemeHandler.swift` 离线加载 + `XiaoJuNativeBridge.swift` 同协议桥接 + `DesktopDiscovery.swift` `NWBrowser` 自动合体 + `AmbientAudioMeter.swift` + Taptic 震动与物理亮度）
- [x] 桌面端 Bonjour mDNS 广播（`discovery.rs` `_xiaoju-desk._tcp`）+ 轻量 CORS 放行 + `bridge.js` 单机/合体无感切换
