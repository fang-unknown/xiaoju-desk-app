# XiaoJu Desk App

将闲置旧手机（Android / iPhone / iPad）在 30 秒内变成 **AI Agent 桌面实体控制台 + 语音伴侣 + 全播放器音乐律动副屏**。

## 产品定位与形态

- **单桌面端 App + 手机零安装 PWA**：无需独立服务器（摆脱 `.21` / Docker 依赖），无需在手机上安装 APK/IPA，旧手机扫码添加到主屏幕即可全屏运行纯黑 `#000000` OLED 副屏。
- **极简安装包**：采用 **Tauri v2（Rust）+ 系统原生 WebView**，彻底移除 Python 运行时依赖，目标安装包体积控制在 **8–12 MB**，后台托盘常驻内存 **20–40 MB**。
- **开放协议底座**：主程序聚焦通用核心体验，第三方大模型走 OpenAI 兼容协议，第三方服务联动统一走 **双向 MCP**。

## 核心功能模块

1. **纯黑 OLED 桌宠与在座护屏**：大眼待机、防烧屏漂移、键鼠在座检测与久坐喝水提醒。
2. **AI Agent 实体控制台**：VR 镜片多图标并发（1–6 个）、5H 剩余额度光环与额度面板、Claude Code / Codex / Antigravity 触控放行/拒绝审批、后台派活与 6 秒/25 秒一键追问。
3. **系统级音乐舞台与实时 FFT 律动**：走 macOS MediaRemote + CoreAudio Process Tap（及 Windows SMTC + WASAPI Loopback），免装虚拟声卡，支持所有主流音乐播放器封面、歌词与 60fps 鼓点律动。
4. **本地语音助手（按需下载模型）**：电脑麦克风拾音，`sherpa-onnx` 本地唤醒词 + SenseVoice-Small 秒转文字，流式口播回复。

## 规划目录结构

```text
xiaoju-desk-app/
├── README.md
├── docs/
│   ├── ARCHITECTURE.md           # 系统总架构、模块拆解与用户上手清单
│   ├── PACKAGING_AND_COMPAT.md   # 8-12MB 极简打包控制与兼容性防坑方案
│   └── MCP_AGENT_DESIGN.md       # 双向 MCP 与低延迟语音 Agent 设计
├── apps/
│   ├── oled-display/             # 手机端纯黑 OLED PWA（复用现有 Canvas 前端）
│   └── desktop/                  # Tauri v2 (Rust) 桌面主工程
└── scripts/                      # 签名、公证与双端构建脚本
```

## 三阶段落地路线

- **Phase 1（MVP 实体控制台，包体 < 10 MB）**：Tauri v2 托盘常驻 + `axum` 托管 OLED PWA + 扫码配对 + AI 忙碌监听、额度读取与触控审批。
- **Phase 2（音乐舞台与零驱动 FFT 律动）**：接入 macOS MediaRemote / CoreAudio Process Tap 与 Windows SMTC / WASAPI + `rustfft`。
- **Phase 3（本地语音 + 双向 MCP + 原会话追问）**：按需下载 `sherpa-onnx` 模型、OpenAI 兼容语音 ReAct 环、双向 MCP 生态与后台派活续接。
