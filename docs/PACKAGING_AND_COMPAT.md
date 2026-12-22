# 极简安装包控制与兼容性防坑方案

## 1. 最小安装包体积控制（目标 8–12 MB）

### 体积预算表

| 组成部分 | 目标体积 | 控制策略 |
| :--- | :--- | :--- |
| Rust 主程序（Tauri v2 + axum + notify + rustfft + 媒体桥） | 5–7 MB | Release 极致体积编译 + 精简依赖特性 |
| 内嵌桌面设置 UI + 手机 OLED PWA + 图标 | 0.5 MB | 零重型前端框架，`rust-embed` 预压缩 |
| 本地语音运行时与模型（`onnxruntime` + `sherpa-onnx` + SenseVoice） | 0 MB（安装包内） | 按需下载至应用数据目录，不打进安装包 |
| 最终安装包（macOS DMG / Windows NSIS） | 8–12 MB | 按 CPU 架构独立打包 |

### 6 条瘦身硬规则

1. **语音模型与推理库全部按需下载**：唤醒模型（~3.3MB）、SenseVoice-Small（~220MB）和推理动态库绝不打进初始安装包；用户首次开启语音功能时通过双源（GitHub + 国内加速镜像）自动拉取并校验到 `app_data_dir/models/`。
2. **Cargo Release 编译期极致优化**：
   ```toml
   [profile.release]
   opt-level = "z"
   lto = true
   codegen-units = 1
   strip = true
   panic = "abort"
   ```
3. **严控 Rust 依赖树**：
   - `tokio` 仅启用 `rt-multi-thread`、`net`、`time`、`sync`、`process`，禁止 `features = ["full"]`。
   - `reqwest` 优先使用系统原生 TLS（`native-tls`），减少自带根证书与密码学库体积。
   - SQLite 在 macOS 动态链接系统自带 `libsqlite3`，避免重复静态编译。
4. **设置页极简前端**：采用 Preact / Svelte 或纯 TypeScript，不引入大型 UI 组件库，压缩后控制在 150KB 内。
5. **常驻内存压到 ~20MB**：开机仅驻留托盘与 Rust 后台，不创建 WebView；用户点开设置再动态创建窗口，关闭时调用 `destroy()` 彻底释放 WebView 内存。
6. **分架构构建**：macOS 分别发布 `aarch64`（Apple Silicon）与 `x86_64` 包，不默认构建 Universal 胖二进制；Windows 使用压缩率更高的 NSIS 安装包，配合 `tauri-plugin-updater` 做增量更新。

## 2. 兼容性大坑与防坑边界

核心原则：**主程序只做通用协议底座 + 3 个头部工具的极致体验，把碎片化的第三方工具、模型与外部服务全部交给开放标准协议。**

### 坑 1：AI 编程工具五花八门、配置格式频繁变更
风险：各家 CLI 配置文件路径与格式随时改版，且用户可能已有其他插件链（例如 Codex `config.toml` 中的 `notify` 链式包裹），粗暴覆盖会破坏用户原有环境。

解法（三层降级接入）：
- **L0 零配置通用兜底**：监听系统进程与通知中心，任何未适配的新 AI 工具弹窗或活跃时均可点亮通用状态。
- **L1 开放本地 Webhook / CLI 协议**：固定暴露 `127.0.0.1:18093/v1/agent_event` 与单行子命令 `xiaoju-desk emit --app <name> --state <busy|idle>`，小众工具或自定义脚本一行命令即可接入。
- **L2 头部工具无损一键接入**：仅对 Claude Code、Codex、Cursor、Antigravity 提供一键安装 Hook；写入前强制备份 `*.bak`，采用增量追加不覆盖原有链，并提供「一键还原」。

### 坑 2：大模型与语音服务商碎片化
解法：
- **LLM 统一收口到 OpenAI 兼容协议**（`/v1/chat/completions` + Tool Calling），内置常见预设（OpenAI、Gemini 兼容端点、DeepSeek、通义千问、OpenRouter、本地 Ollama），填 Base URL + Key + Model 通吃 99% 模型。
- **TTS 分级**：默认自带免 Key 的系统原生语音 / Edge-TTS 开箱即用；进阶用户可配置自定义 OpenAI TTS / 本地 Qwen3-TTS 地址。

### 坑 3：外部知识库、智能家居、Homelab 生态过于分散
解法：
- **主程序坚持做减法**：核心只内置 3 项所有用户通用的能力（OLED 桌宠护屏、AI Agent 实体控制台、系统级音乐与实时 FFT 律动）。
- **第三方服务全面交给 MCP**：Obsidian、Notion、Home Assistant、Jellyfin、Navidrome、GitHub、Linear 等不再写死在主程序里，统一在 MCP 管理页加载外部 MCP Server。
