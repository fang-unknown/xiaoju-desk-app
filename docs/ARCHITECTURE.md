# 系统总架构与模块拆解

## 1. 整体架构（单机手机 / 电脑 + 网页副屏 / 双端合体）

通过 **共享 OLED 渲染层（`apps/oled-display`）+ 共享 Rust 核心（`crates/xiaoju-core`）+ mDNS 主从自动切换**，一套代码同时支撑三种使用形态：

```mermaid
flowchart LR
    desktop["桌面端 App (Tauri v2 / Rust)\n托盘常驻 · 迷你小窗 · axum服务 · AI控制台 · 电脑音乐FFT"]
    mobile["手机端 App (单机可用 / 自动合体)\n本地大脑 · 原生相机 · 物理亮度 · 环境音FFT · 震动反馈"]
    pwa["免安装手机浏览器 / PWA\nAndroid / iPhone / iPad 扫码即用"]
    agents["本机编程 Agent\nClaude Code / Codex / Cursor / Antigravity"]
    mcps["第三方 MCP Servers\n本地 stdio + 远程 Streamable HTTP/SSE"]

    desktop -- "局域网 mDNS 自动合体 (WebSocket + 硬件能力互通)" --> mobile
    desktop -- "局域网扫码直连 (WebSocket)" --> pwa
    agents <--> desktop
    desktop <--> mcps
    mobile -- "单机模式直连远程 MCP" --> mcps
```

### 三态能力矩阵

| 能力模块 | 单机伴侣（只装手机 App） | 电脑端 + 手机网页扫码（PWA / 桌面小窗） | 电脑端 + 手机 App（完全体合体） |
| :--- | :--- | :--- | :--- |
| OLED 桌宠 / 番茄钟 / 护屏 | 完整支持（含物理亮度） | 完整支持（手机 PWA 或电脑置顶小窗） | 完整支持 + 跨设备在座息屏 |
| 语音助手「小橘子」 | 手机麦 + 本地唤醒 + OpenAI 兼容 | 电脑麦 + 本地唤醒 + OpenAI 兼容 | 自动协同 + 手机无线拾音直推电脑 |
| 睁眼识物 / 追脸 | 原生相机零配置直接用 | 需本地 HTTPS 证书（或用电脑摄像头） | 免证书相机，且可开放给电脑端编程 Agent |
| 音乐舞台与 FFT 律动 | 手机媒体同步 + 麦克风听环境音踩点 | 电脑全播放器同步 + 零驱动系统音频 FFT | 电脑全播放器同步 + 手机物理屏 60fps 律动 |
| AI Agent 实体控制台 | 不支持（无电脑本机 CLI / Hook） | 完整支持（VR 多图标 / 额度 / 审批 / 追问） | 完整支持 + 线性马达震动审批 |
| MCP 生态 | 远程 MCP（Streamable HTTP / SSE） | 本地 stdio + 远程 MCP + 双向 MCP Server | 完整双向 MCP + 手机硬件能力开放 |

## 2. 共享内核与桌面端核心模块

### 共享核心（`crates/xiaoju-core/`）
- 统一状态机与 WebSocket 协议定义（`Presence`、`AgentBusy`、`AiQuotas`、`Approval`、`FollowupHint`、`MusicFft`）。
- OpenAI 兼容 LLM Client、低延迟语音 ReAct 环、远程 MCP Client（`rmcp`）以及按需下载的 `sherpa-onnx` 语音流水线抽象。

### 桌面端模块（`apps/desktop/src-tauri/src/`）

| 模块 | 职责说明 |
| :--- | :--- |
| `main.rs` | 主程序入口；同时支持 `xiaoju-desk hook <event>` 子命令，给外部 CLI 做毫秒级（< 5ms）回调入口，彻底淘汰 Python Hook 脚本 |
| `tray.rs` | 系统托盘菜单、开机自启（`tauri-plugin-autostart`）、单实例锁；默认不建设置窗口，点开才动态创建并在关闭时销毁；另提供可选的「桌面置顶迷你 OLED 小窗」给没有旧手机的用户 |
| `server/` | 内嵌 `axum` HTTP + WebSocket 服务与 mDNS 广播，通过 `rust-embed` 托管 `apps/oled-display`，生成局域网扫码配对二维码 |
| `agents/busy.rs` | 用 `notify` 原生文件系统事件监听 AI 工具活跃状态，配合进程与通知中心兜底 |
| `agents/quota.rs` | 读取本机 Codex / Claude / Antigravity 用量与重置倒计时，推送给 VR 5H 光环与营地监控页 |
| `agents/hooks.rs` | 为头部工具提供无损增量 Hook 安装/备份/还原，并维护 OLED 实体审批的长轮询队列 |
| `agents/dispatch.rs` | 后台派活（Claude `--output-format json` 提 `session_id` / Codex `exec resume --last` / AGY 上下文拼接）与 `LastAgentTask` 原会话追问 |
| `media/macos.rs` | 薄 Swift/ObjC 桥接：MediaRemote 获取 Now Playing 与播控 + CoreAudio Process Tap（macOS 14.2+）零驱动抓系统音频 + `rustfft` |
| `media/windows.rs` | Windows GSMTC 系统媒体同步与播控 + WASAPI Loopback 系统音频捕获 + `rustfft` |
| `presence/` | 跨平台键鼠空闲检测（macOS `CGEvent` / Windows `GetLastInputInfo`），驱动息屏护屏、久坐提醒与语音输入法避让 |
| `mcp/` | 双向 MCP 引擎（Client + 暴露 4 个实体工具的本地 Server），详见 `docs/MCP_AGENT_DESIGN.md` |

## 3. 共享渲染层（`apps/oled-display/`）

- 100% 复用现有纯黑 `#000000` OLED Canvas 前端：大眼待机、VR 镜片多图标（1–6 个自适应排版）+ 5H 额度光环、营地监控 3 页、独占审批弹层、25 秒一键追问胶囊、黑胶音乐舞台与律动波形。
- 内置 `bridge.js` 渐进增强层：在手机原生 App 内自动启用物理亮度、原生相机、震动与无线拾音；在普通手机浏览器 PWA 或桌面迷你小窗内自动平滑降级。

## 4. 全功能用户上手清单

### 路线 1：只装手机端 App（单机伴侣）
下载安装手机 App -> 授予麦克风与相机权限 -> 填一个 OpenAI 兼容 API Key（仅开语音/识物时需要）-> 即刻使用桌宠、番茄钟、环境音律动、语音对话与识物。

### 路线 2：电脑端 + iPhone / iPad 浏览器扫码（免装手机 App，3 分钟完成）
1. **系统权限授权**：麦克风、系统音频录制（免驱 FFT 律动）、辅助功能/输入监控（在座检测与输入法避让）。
2. **手机扫码连副屏（或开电脑迷你小窗）**：同 Wi-Fi 浏览器扫码并添加到主屏幕（PWA）。
3. **一键接入 AI 工具**：勾选本机 Claude Code / Codex / Antigravity，点自动安装 Hooks。
4. **开启语音与插件（按需）**：填 OpenAI 兼容 API Key、自动拉取离线语音包（~220MB）、在 MCP 页导入 `mcp.json`。

### 路线 3：双端都装（完全体合体）
同时装上手机端与电脑端后，在同 Wi-Fi 下通过 mDNS 自动配对，无需任何自签 HTTPS 证书即可解锁免弹窗相机识物、物理亮度护屏、震动审批与无线拾音。只有把旧安卓机变成电脑的「系统全局共享麦克风」（给微信/会议软件用）时，才仍需按需安装虚拟声卡驱动（BlackHole / VB-CABLE）。
