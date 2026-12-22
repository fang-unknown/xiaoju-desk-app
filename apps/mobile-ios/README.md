# XiaoJu Desk iOS 极薄原生壳

面向旧 iPhone / iPad 的 2–3 MB 极薄原生壳（纯 Swift + 系统框架，零第三方依赖）：

- **零重复前端资产**：构建前由 `project.yml` 内的脚本自动同步仓库里的 `apps/oled-display` 到 `Resources/oled-display`，通过 `OledSchemeHandler`（`xiaoju://oled/index.html`）离线加载，断网零白屏。
- **单机可用 + Bonjour 自动合体**：
  - 未发现电脑时运行在 `standalone` 单机模式（`AmbientAudioMeter` 采集环境音律动、`UIScreen.main.brightness` 物理亮度、`isIdleTimerDisabled` 常亮护屏、Taptic 线性震动）。
  - 同 Wi-Fi 下 `DesktopDiscovery`（`NWBrowser`）自动发现 Mac 桌面端广播的 `_xiaoju-desk._tcp` 服务，自动切入 `paired` 副屏模式，电脑离线后无感退回单机模式。
- **与 Android 100% 同协议的 `window.XiaoJuNative`**：一份 `apps/oled-display/bridge.js` 同时驱动 Android 与 iOS 原生壳。

## 本地生成 Xcode 工程并真机运行

```bash
cd apps/mobile-ios
brew install xcodegen   # 首次需要
xcodegen generate
open XiaoJuDeskMobile.xcodeproj
```

在 Xcode 中选择你的 Apple ID 签名并连接 iPhone 即可直接真机运行。注：无付费开发者账号时，免费个人签名每 7 天需要续签一次；如果不想定期续签，也可以继续使用桌面端托管的零安装 Safari PWA 模式。
