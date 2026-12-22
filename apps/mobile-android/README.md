# XiaoJu Desk Android 极薄原生壳

面向旧安卓手机的 3–5 MB 极薄原生壳：

- **零重复前端资产**：构建时由 Gradle 任务 `syncOledAssets` 自动同步仓库内的 `apps/oled-display`，通过 `WebViewAssetLoader` 离线加载，断网零白屏。
- **单机可用 + mDNS 自动合体**：
  - 未发现电脑时自动运行在 `standalone` 单机模式（支持环境音律动 `AmbientAudioMeter`、纯黑常亮护屏、物理亮度与马达震动）。
  - 同 Wi-Fi 下 `DesktopDiscovery`（`NsdManager`）自动发现桌面端 `_xiaoju-desk._tcp.` 服务，3 秒内无感切换为 `paired` 副屏模式，电脑离线后自动退回单机模式。
- **原生硬件桥接（`window.XiaoJuNative`）**：提供 `setKeepScreenOn`、`setBrightness`、`haptic`、`getMode`、`getDesktopBaseUrl`、`startAmbientFft`、`stopAmbientFft`、`getDeviceInfo`。

## 本地构建命令（需安装 Android SDK 与 JDK 17）

```bash
cd apps/mobile-android
gradle assembleRelease
```

产物位于 `app/build/outputs/apk/release/app-release-unsigned.apk`。
