# XiaoJu Desk App

将闲置旧手机（Android / iPhone / iPad）或电脑副屏变成 **AI Agent 桌面实体控制台 + 语音伴侣 + 音乐律动终端**。

## 产品定位：三态合一，按需安装

- **只装手机端 App（单机伴侣版）**：零电脑配置，旧手机下载即变纯黑 OLED AI 桌宠、本地语音助手、原生相机睁眼识物、环境音 FFT 律动台与远程 MCP 终端。
- **只装电脑端 App（极简桌面控制台）**：Tauri v2（Rust）打造 **8–12 MB** 极简安装包（零 Python 依赖，托盘常驻内存 20–40 MB）；旧手机/平板扫码进零安装 PWA 秒变副屏，没有旧手机也可在电脑桌面弹出纯黑迷你悬浮小窗。
- **双端都装（完全体合体模式）**：局域网 mDNS 自动发现秒连，手机自动接管电脑的 AI Agent VR 多图标、5H 额度光环、触控震动审批、原会话追问与电脑音乐舞台，并把原生相机、物理亮度、无线拾音开放给桌面端；电脑离线时手机无缝退回单机模式。

## 核心功能模块

1. **纯黑 OLED 桌宠与护屏**：大眼待机、防烧屏漂移、跨设备在座检测、久坐喝水提醒与物理亮度接管。
2. **AI Agent 实体控制台**：VR 镜片多图标并发（1–6 个）、5H 剩余额度光环与额度面板、Claude Code / Codex / Antigravity 触控审批、后台派活与 6 秒/25 秒一键追问。
3. **音乐舞台与实时 FFT 律动**：桌面端走 macOS MediaRemote + CoreAudio Process Tap（及 Windows SMTC + WASAPI Loopback）零驱动同步全播放器；手机单机支持本机媒体与麦克风听环境音实时踩点。
4. **本地语音与双向 MCP**：按需下载 `sherpa-onnx` + SenseVoice 离线语音包，大模型统一走 OpenAI 兼容协议，第三方服务与外部编程 Agent 统一通过双向 MCP 接入。

## 规划目录结构

```text
xiaoju-desk-app/
├── README.md
├── docs/
│   ├── ARCHITECTURE.md           # 三态合一总架构、模块拆解与用户上手清单
│   ├── MOBILE_APP_DESIGN.md      # 手机端单机模式、原生硬件能力与双端自动合体设计
│   ├── PACKAGING_AND_COMPAT.md   # 8-12MB 极简打包控制与兼容性防坑方案
│   └── MCP_AGENT_DESIGN.md       # 双向 MCP 与低延迟语音 Agent 设计
├── crates/
│   └── xiaoju-core/              # 桌面端与手机端共享的 Rust 内核（协议 / LLM / 远程 MCP / 语音流水线）
├── apps/
│   ├── oled-display/             # 共享纯黑 OLED Canvas 前端（同时跑在手机 App / PWA / 桌面小窗）
│   ├── desktop/                  # Tauri v2 (Rust) 桌面主工程（Mac / Windows）
│   └── mobile/                   # 手机端原生壳工程（Android Kotlin 优先，后续 iOS Swift）
└── scripts/                      # 签名、公证与多端构建脚本
```

## 四阶段落地路线

- **Phase 1（桌面端 MVP，包体 < 10 MB）**：Tauri v2 托盘 + 桌面迷你小窗 + `axum` 托管 OLED PWA + 扫码配对 + AI 忙碌监听、额度读取与触控审批。
- **Phase 2（桌面端音乐与零驱动 FFT 律动）**：接入 macOS MediaRemote / CoreAudio Process Tap 与 Windows SMTC / WASAPI + `rustfft`。
- **Phase 3（本地语音 + 双向 MCP + 原会话追问）**：抽离 `crates/xiaoju-core`，按需下载 `sherpa-onnx` 模型、接入双向 MCP 与后台派活续接。
- **Phase 4（手机端 App 单机版与双端合体）**：发布 3–5 MB Android 极薄原生壳，解锁单机伴侣模式、免证书相机识物、环境音 FFT、物理亮度、震动反馈与 mDNS 自动合体。
