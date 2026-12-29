# 从干净仓库构建 XiaoJu Desk

每个平台的命令都从仓库根目录开始。请保留完整目录结构，桌面端和手机端共用 `apps/oled-display`。桌面端与 Android 的构建准备脚本使用 Python 3.9+ 标准库和 curl，对下载的原生运行库校验固定的 SHA-256。也可以传入 `--archive 文件路径` 验证并使用已有文件。不要提交生成的 libs、签名私钥或私有服务地址。

## 桌面端

先安装 Rust stable 和 Tauri CLI 2，参考 [Tauri 平台构建依赖](https://v2.tauri.app/start/prerequisites/)。

```sh
cargo install tauri-cli --version "^2" --locked
```

### macOS

安装 Xcode Command Line Tools，确保 swiftc、lipo 和 codesign 可用。脚本按当前架构提取 sherpa-onnx v1.12.35 及 ONNX Runtime，并统一动态库路径。默认使用本地临时签名，无需作者证书。

```sh
python3 scripts/bootstrap.py macos
cargo test --locked
cd apps/desktop/src-tauri
cargo tauri build --bundles app
```

应用位于根目录的 `target/release/bundle/macos/`。日常开发有固定签名证书时，通过 Tauri 的 `--config` 覆盖 bundle.macOS.signingIdentity，不要将本机证书名写回公共配置。发布任务分别使用原生 arm64 和 Intel 运行器。

### Windows x64

安装 Visual Studio C++ 桌面工作负载、Windows SDK、WebView2 及带 py 启动器的 Python。打开 CMD，在仓库根目录执行。

```cmd
py -3 scripts\bootstrap.py windows
set "PATH=%CD%\apps\desktop\src-tauri\libs;%PATH%"
cargo test --locked
cd apps\desktop\src-tauri
cargo tauri build --bundles nsis
```

PowerShell 下准备依赖的命令相同，设置 DLL 搜索路径用 `$env:Path = "$PWD\apps\desktop\src-tauri\libs;$env:Path"`。安装程序在根目录的 `target/release/bundle/nsis/`。两个可执行文件由 Cargo 构建，原生 DLL 由 tauri.windows.conf.json 放入安装目录。

## Android

安装 JDK 17 并将 `JAVA_HOME` 指向 JDK 根目录。使用 Android SDK Manager 安装 SDK Platform 35 和 Build Tools 34.0.0（[Android Gradle 插件 8.7 的默认版本](https://developer.android.com/build/releases/agp-8-7-0-release-notes#compatibility)）。如需执行发布工作流中的 APK 验签和包信息检查，另装 Build Tools 35.0.0。设置 `ANDROID_HOME` 指向 Android SDK 根目录，或在 `apps/mobile-android/local.properties` 中指定 `sdk.dir`。后者只配置 SDK，不能代替 JDK。

准备脚本下载 sherpa-onnx 2.0.4 AAR。仓库自带 Gradle Wrapper，无需另装 Gradle。首次构建需要访问 Gradle、Google Maven 和 Maven Central。构建时会同步共享 OLED 资源、第三方声明及发行公钥。

```sh
python3 scripts/bootstrap.py android
cd apps/mobile-android
./gradlew test assembleDebug
```

Windows 下执行以下命令。

```cmd
py -3 scripts\bootstrap.py android
cd apps\mobile-android
gradlew.bat test assembleDebug
```

调试 APK 位于 `app/build/outputs/apk/debug/`，文件名分别为 `app-arm64-v8a-debug.apk` 和 `app-universal-debug.apk`。正式构建使用 `assembleRelease`，配置 ANDROID_KEYSTORE_PATH、ANDROID_KEYSTORE_PASSWORD、ANDROID_KEY_ALIAS、ANDROID_KEY_PASSWORD。无密钥时只生成带 `-unsigned` 后缀的未签名包。调试包不能覆盖正式签名包，勿为测试卸载存有个人数据的版本。

| 选择 | 支持的 ABI | Gradle 签名产物（release/） | GitHub 文件名 |
| --- | --- | --- | --- |
| 普通版，ARM64 手机优先 | arm64-v8a | `app-arm64-v8a-release.apk` | `XiaoJu-Desk-vX.Y.Z-android.apk` |
| 兼容版，含 x86_64 设备支持 | arm64-v8a、x86_64 | `app-universal-release.apk` | `XiaoJu-Desk-vX.Y.Z-android-x86_64.apk` |

两个包由同一次 Gradle 构建签名，使用相同应用 ID、版本号和签名证书。兼容版沿用原更新地址。旧客户端可能拿到任意一个 APK，因此两个包都必须有 ARM64 的完整运行库。不要额外上传仅含 x86_64 的 APK，也不要在签名后修改包内容。两版均不支持 32 位设备。

## iOS 与网页

[iOS 本地构建](../apps/mobile-ios/README.md) 需要完整 Xcode、iOS SDK 和 XcodeGen，无需运行桌面或 Android 的依赖准备脚本。网页由桌面端嵌入，无需 npm 或额外服务器。单独检查前端脚本时，安装 Node.js 22 并执行 `python3 scripts/check_web.py`（Windows 使用 `py -3 scripts\check_web.py`）。

## 发布

1. 保持桌面 Cargo.toml、tauri.conf.json、Android versionName 和 iOS project.yml 的 MARKETING_VERSION 与 vMAJOR.MINOR.PATCH 标签一致。iOS Info.plist 必须引用 `$(MARKETING_VERSION)`。增加 Android versionCode。提交 Cargo.lock。XIAOJU_UPDATE_ENDPOINT 可选，仅使用适合公开的 HTTPS 地址。
2. Android CI 还需配置 ANDROID_KEYSTORE_BASE64 及上述密码与别名。工作流核对正式签名证书指纹，分支项目需换为自己的公开证书指纹，并修改更新仓库地址。
3. 先在仓库根目录运行 `python3 -B scripts/test_release_manifest.py` 和 `python3 scripts/release_manifest.py --preflight vX.Y.Z`，将示例标签替换为待发布版本。Windows 可使用 `py -3`。分支手动运行只构建，标签任务才创建草稿。iOS 参与版本核对，不发布 IPA。
4. 标签任务分别验证挂载后的两个 DMG、Windows 安装包和便携 ZIP、两个 Android APK。四个构建任务独立收集，检查平台目录与文件名、非空文件、便携包的 x64 程序与 DLL、APK 的包名、版本、签名证书、更新公钥与各 ABI 的三份原生库。缺少匹配架构时，旧 Mac 更新器可能选择其他 DMG，因此不得单独发布其中一个。
5. 六份安装包通过后生成 SHA256SUMS、SHA256SUMS.sig 和 GitHub 构建证明。签名前和上传前重新计算摘要，创建草稿后核对八个附件的名称、上传状态、大小与远程 SHA-256。检查失败时先排查同标签的现有草稿，避免重跑冲突。只有在各端安装、升级及启动都验收后才可公开。


### 发行签名

发布任务从 GitHub Actions Secret `XIAOJU_RELEASE_SIGNING_KEY` 读取独立的 RSA-3072 私钥，通过标准输入交给 `bash scripts/sign-release.sh packages vX.Y.Z`。该脚本复核安装包摘要，再签署清单并验签。私钥应保存在仓库外并单独加密备份，不能放入源码、构建产物或日志。仅向受信任的发布标签开放密钥。请保护发布分支及标签并审查发布工作流的变更。

`scripts/release-key.pem`、`scripts/release-key.der` 和 `scripts/release-modulus.b64` 分别是同一公钥的 SPKI、PKCS#1 和模数表示。分支项目必须换用自己的密钥和测试签名。更换发行密钥前须确保旧客户端已经信任新公钥，否则升级会中断。安装脚本需与公钥文件一起使用。

从已信任的源码版本取得公钥后，可在存放发行文件的目录执行以下命令。

```sh
openssl dgst -sha256 -verify /path/to/scripts/release-key.pem -signature SHA256SUMS.sig SHA256SUMS
shasum -a 256 -c SHA256SUMS
```

### 装机统计

只有官方构建显式设置 `XIAOJU_OFFICIAL_BUILD=1` 并配置 HTTPS 的 `XIAOJU_UPDATE_ENDPOINT` 才会展示默认开启的首次告知。iOS 使用同名 Xcode 构建设置。普通源码构建不设置官方标记。统计沿用原有 install_id 和请求格式，客户端按 UTC 日期控制每日上报，服务端运营看板按北京时间（UTC+8）接收日期和安装标识去重。切换前的历史记录仅有 UTC 日期，保留原日期。旧版统计接口继续按 UTC 汇总。同一用户的电脑和手机会分别计数。使用独立测试环境验证，不要向正式统计库发送测试数据。
