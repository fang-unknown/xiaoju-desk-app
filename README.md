# XiaoJu Desk

将闲置旧手机（Android / iPhone / iPad）或电脑副屏变成 **AI Agent 桌面实体控制台 + 离线语音伴侣 + 音乐律动终端**。

![XiaoJu Desk 界面总览](./docs/ui-overview.jpg)

## 使用方式

- **桌面合体模式（推荐：电脑端 + 手机/平板副屏）**：
  - **电脑端 + 安卓 App（完全体）**：同 Wi-Fi 下 mDNS 自动发现秒连，旧手机瞬间变身电脑的 AI Agent 实体控制台（活跃状态、5H/7D 额度光环、触控震动审批、实时日志流）、听歌/看视频陪伴舞台，同时开放手机物理亮度、相机识物与无线拾音；电脑离线时手机无缝退回单机模式。
  - **电脑端 + iPhone / iPad 扫码（免装手机 App）**：电脑端自带局域网副屏服务，iPhone / iPad 等设备用浏览器扫码添加到主屏幕（PWA）即可当副屏；临时没有副屏时，也可从托盘弹出桌面纯黑迷你悬浮窗。
- **单机伴侣模式（只装安卓 App）**：不需要电脑，旧安卓手机装上即变纯黑 OLED AI 桌宠、本地离线语音助手、环境音 FFT 律动台与本机听歌陪伴终端。

## 核心功能

1. **纯黑 OLED 桌宠与状态感知**：大眼待机、防烧屏漂移、在座检测、久坐喝水提醒、番茄钟、会议 `ON AIR` 勿扰灯箱与自定义眼睛主题色板。
2. **AI Agent 实体控制台**：
   - 支持 **Claude Code / Codex / Antigravity** 及常见桌面 Agent 活跃状态与实时日志流展示；
   - 5H / 7D 额度监控与悬浮光环；
   - 权限审批双块触控弹窗 + 语音放行/拒绝，后台派活与原会话追问。
3. **音乐舞台与复古影院**：
   - 自动区分听歌（耳机大眼 + 封面 + 歌词 + 实时 FFT 频谱）与看视频（复古 CRT 显像管陪看）；
   - 原生支持 macOS（MediaRemote + CoreAudio）与 Windows（SMTC + WASAPI），适配 Apple Music / Spotify / 网易云 / QQ 音乐 / Metrolist / YouTube Music 等主流播放器。
4. **纯 Rust 离线语音 & 双向 MCP**：
   - 内置 `sherpa-onnx` + SenseVoice 离线唤醒词与语音转写，按需下载模型；
   - 大模型统一走 OpenAI 兼容协议，支持通过双向 MCP 接入外部工具与编程 Agent。

## 目录结构

```text
xiaoju-desk-app/
├── README.md
├── docs/                       # 架构与各端设计文档
├── crates/
│   └── xiaoju-core/            # 桌面端共享 Rust 核心（配置 / 协议 / 共享模型）
└── apps/
    ├── oled-display/           # 共享纯黑 OLED Canvas 前端（手机 App / PWA / 桌面小窗共用）
    ├── desktop/                # Tauri v2 (Rust) 桌面客户端（macOS / Windows）
    ├── mobile-android/         # Android Kotlin 极薄原生壳
    └── mobile-ios/             # iOS Swift 极薄原生壳
```

## 下载与安装

### 一键命令安装 / 升级（推荐，免浏览器隔离弹窗）

- **macOS（自动识别 Apple Silicon / Intel）**：
  ```bash
  curl -fsSL https://raw.githubusercontent.com/fang-unknown/xiaoju-desk-app/main/scripts/install-macos.sh | bash
  ```
- **Windows（PowerShell）**：
  ```powershell
  irm https://raw.githubusercontent.com/fang-unknown/xiaoju-desk-app/main/scripts/install-windows.ps1 | iex
  ```
- **Windows（CMD 命令提示符）**：
  ```cmd
  powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://raw.githubusercontent.com/fang-unknown/xiaoju-desk-app/main/scripts/install-windows.ps1 | iex"
  ```

### 手动下载安装包

也可直接前往 [GitHub Releases](../../releases) 下载对应平台的预编译安装包（Windows `.exe` 安装包 / 免安装便携 ZIP、macOS Apple Silicon / Intel `.dmg`、Android `.apk`）。

- **macOS 手动安装说明**：由于开源版本未使用 Apple 付费开发者证书公证，从浏览器下载的 `.dmg` 首次打开可能提示 **「“XiaoJu Desk”已损坏，无法打开」**。将 `XiaoJu Desk.app` 拖入「应用程序」后，在终端执行以下一行命令去掉浏览器下载隔离标记即可正常打开：
  ```bash
  xattr -cr "/Applications/XiaoJu Desk.app"
  ```
- **Windows 手动安装说明**：浏览器下载首次运行若出现 SmartScreen 蓝框提示，点击 **「更多信息」→「仍要运行」** 即可。

> 装好客户端后，后续版本更新可直接在桌面端设置页点击 **「立即更新」**，由客户端后台下载并原地更新，不再触发浏览器隔离弹窗。

## 本地构建

### 桌面端（macOS / Windows）

```bash
cd apps/desktop/src-tauri
cargo tauri build
```

### Android 端（需 JDK 17 与 Android SDK）

```bash
cd apps/mobile-android
gradle assembleRelease
```

## 隐私说明

- 所有离线语音识别、桌面状态感知、Agent 日志监听与本地记忆均在你的设备本地完成，不上传任何代码、录音或屏幕内容。
- 官方发行版默认启用版本更新检查（仅用于查询最新版本，随时可在设置页或通过环境变量 `DO_NOT_TRACK=1` 关闭）；源码自行构建的版本默认不发送更新检查请求。

## 开源与许可协议

本项目采用 **[PolyForm Noncommercial License 1.0.0](./LICENSE)** 许可协议：

- **个人免费使用**：允许个人用于学习、研究及非商业自用，可自由下载、编译、修改和分享非商业衍生版本。
- **禁止一切商业用途**：未经作者书面授权，**禁止**将本项目（含修改后的衍生版本、安装包或预装硬件）用于任何商业用途，包括但不限于售卖软件、预装至旧手机/硬件设备对外销售、提供收费服务或用于企业商业运营。
- **名称与视觉形象声明**：`XiaoJu Desk`、`小橘` / `小橘子` 名称、图标及原创猫眼/桌宠视觉形象仅用于本项目官方标识；非商业二次分发请更换名称与图标。
- **商业授权**：如需商业使用、硬件预装或定制合作，请通过 GitHub Issues 联系作者获取商业授权。
