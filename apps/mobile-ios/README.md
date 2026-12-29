# XiaoJu Desk · iOS 原生端

支持 iOS / iPadOS 16 及以上。只想把手机或平板当副屏时，可以直接用系统相机扫描桌面端的二维码，在 Safari 打开，无需编译。二维码含配对凭据，请勿公开。

原生端使用 Swift 和系统框架。首次连接时允许访问本地网络，应用通过 Bonjour（`_xiaoju-desk._tcp`）寻找电脑。未连接时可使用独立模式。麦克风用于环境音律动或无线拾音，相机用于扫码、识物或追脸。详见[隐私说明](../../PRIVACY.md)。

## 从源码运行

在 Mac 上安装完整 Xcode 和 XcodeGen。仅有 Command Line Tools 无法编译 iOS 应用。使用 Homebrew 时可执行 `brew install xcodegen`。先确认当前命令行能找到 Xcode 和模拟器 SDK。

```sh
xcodebuild -version
xcrun --sdk iphonesimulator --show-sdk-path
xcodegen --version
```

若已安装 Xcode 但系统仍指向 `CommandLineTools`，请在 [Xcode 的 Settings → Locations](https://developer.apple.com/documentation/xcode/configuring-command-line-tools-settings) 中选择完整 Xcode 的命令行工具。若找不到模拟器 SDK，请确认 Xcode 已安装 iOS 平台支持。

从仓库根目录运行以下命令。保留同级的 `apps/oled-display` 目录，生成工程时会引用它。

```sh
cd apps/mobile-ios
xcodegen generate
open XiaoJuDeskMobile.xcodeproj
```

选择 `XiaoJuDeskMobile` 方案和目标设备。真机运行时，在 Signing & Capabilities 选择自己的开发团队，按 Xcode 提示设置唯一的 Bundle Identifier。不要把个人签名信息写进仓库。添加或删除 Swift 源文件后请重新生成工程。

## 验证模拟器构建

在 `apps/mobile-ios` 中生成工程后，使用与持续集成相同的方案执行以下命令。此步骤无需真机签名。

```sh
xcodebuild -project XiaoJuDeskMobile.xcodeproj -scheme XiaoJuDeskMobile \
  -configuration Debug -destination 'generic/platform=iOS Simulator' \
  CODE_SIGNING_ALLOWED=NO build
```

构建后应用包的 `oled-display/` 目录中应存在 `index.html`、`bridge.js` 和 `standalone.js`，供 `OledSchemeHandler` 离线加载。工程引用仓库中的 `Info.plist`，生成工程时应保留其中的权限说明和 Bonjour 服务名。

真机验收时先断网冷启动，确认能加载猫眼画面，再加入可信局域网测试扫码配对、授权拒绝与恢复、电脑离线后切回独立模式。
