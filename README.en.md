# XiaoJu Desk

**Turn a spare phone into a desk companion for coding.** XiaoJu puts on glasses while your coding agent works. Review supported approval requests on the phone, then play a song and watch XiaoJu put on headphones.

[**Download the latest release**](https://github.com/fang-unknown/xiaoju-desk-app/releases/latest) · [Quick start](#quick-start) · [Troubleshooting](#troubleshooting) · [简体中文](README.md) · [Source available for noncommercial use](LICENSE)

> **Intel Mac owners** — [v0.1.2](https://github.com/fang-unknown/xiaoju-desk-app/releases/tag/v0.1.2) has no Intel build. The older updater may pick the wrong architecture. Keep your working installation until a release offers `_x64.dmg`, then download it manually. Avoid `_aarch64.dmg` on Intel.

## Quick start

**Just an Android phone?** Install the matching APK and stay in standalone mode (独立模式). Try tapping the eyes or starting a focus timer. You can do both without a computer, coding agent or API key.

**Want a second screen for your computer?**

1. Open the Mac disk image and drag XiaoJu Desk into Applications. On Windows, run the installer or extract the entire portable ZIP before launching the app.
2. Connect both devices to the same trusted local network. On the computer, find Connect display (连接副屏) in Overview (总览). The upcoming v0.1.3 hides pairing details by default. Wait for 运行中, then click 连接副屏 or the onboarding button 查看二维码. In the Android app, tap the screen, then the gear in the upper right → 总览 → 扫码配对. On iPhone, iPad or another phone, scan the QR code with the system camera and open the link in a browser.
3. Tap the eyes on the phone. To try agent monitoring, open Agent 与 MCP on the computer, find your installed tool under 本机编程工具接入, click 接入 and start a new task. You can also try playing a song on the computer.

If the panel stays open after pairing, collapse it. In v0.1.2 it may open automatically on startup or disconnection. Hide the QR code, pairing code and full connection URL before sharing screenshots or recordings.

## Downloads and compatibility

Open **Assets** on the [release page](https://github.com/fang-unknown/xiaoju-desk-app/releases/latest). Match the end of the filename to your device. The table lists what shipped in v0.1.2. This source tree also describes changes prepared for v0.1.3. Check the release page for available files.

| Device | File or connection | Available in v0.1.2 |
| --- | --- | --- |
| Apple silicon Mac | `_aarch64.dmg` | Yes, without Apple notarization |
| Intel Mac | `_x64.dmg` | No |
| Windows x64 | `_x64-setup.exe` or `-windows-x64-portable.zip` | Both |
| Android 8.0+ with an ARM64 OS | Standard `-android.apk` (`arm64-v8a` only) | Yes |
| Android 8.0+ with an x86_64 OS | Compatibility `-android-x86_64.apk` (`arm64-v8a` and `x86_64`) | No |
| iPhone, iPad or another browser | Scan the desktop QR code | Web display included with the desktop app. No iOS binary. |

**Which Android build should I choose?** v0.1.2 shipped only for ARM64. For the upcoming v0.1.3, choose Standard on ARM64 phones and Compatibility on x86_64 devices. Despite its `-android-x86_64.apk` filename, Compatibility also includes ARM64 support. Both APKs must support upgrading v0.1.2 in place on ARM64. Verify the matching APK and install it over the existing app without uninstalling.

![XiaoJu showing music, retro TV, system metrics, a flip clock, reading glasses, a meeting light, a host alert and agent activity](docs/ui-overview.jpg)

## What can I do with XiaoJu?

- **Follow coding tasks.** Monitor Claude Code, Codex, Cursor, Gemini, Antigravity and other tools. Logs, usage indicators and touch approvals depend on the integration.
- **See what's playing.** Album art, lyrics, an audio spectrum and a retro TV view respond to supported players. System permissions and player metadata affect what appears.
- **Focus or take a break.** Try the timer, bedside clock or meeting light. The OLED interface includes pixel shifting and nighttime dimming.
- **Watch your machines.** Check CPU, memory, disk and network activity. Add monitoring nodes and watch for service outages.
- **Use voice or vision.** Download offline speech recognition on demand. You can enable wireless microphone input on a paired Android phone. Fresh v0.1.3 installs leave it off. Upgrades preserve explicit choices and leave the microphone off if you never chose a setting. Connect a compatible model for image analysis or use MCP to access services you authorize.

## Troubleshooting

[See the v0.1.3 candidate release notes and upgrade instructions in Chinese](docs/RELEASE_NOTES.md).

**The Mac app won't open.** Current release builds use ad hoc signing and have no Apple notarization. Drag XiaoJu Desk to Applications and try opening it once. If macOS only says it cannot verify the developer or check the app for malware, verify the source and SHA-256 digest first. If you trust the download, go to **System Settings → Privacy & Security**, find XiaoJu Desk, select **Open Anyway** and confirm. [Apple's instructions](https://support.apple.com/en-us/102445)

**Windows shows a security warning.** The installer and portable app lack a Windows code-signing certificate. You may see an unknown publisher or [SmartScreen warning](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation). Check the source and SHA-256 digest before continuing.

On either platform, stop if the file is damaged, the digest differs, the source is uncertain or the system detects malware. Keep system protections enabled.

**The phone can't connect.** Keep the desktop app running. Check that both devices can reach each other on a trusted network and that the desktop firewall permits XiaoJu on that network. If v0.1.3 shows 监听失败, check the reported cause, resolve any port conflict and click 重试端口. Wait for 运行中, then click 连接副屏 to reveal the QR code and scan it again. If you shared the code by mistake, click 重置配对码 (轮换令牌 in v0.1.2) under 连接副屏 and pair trusted devices again.

**Voice input does nothing.** In standalone mode, open AI 与语音, select 本地离线识别, tap 下载语音包 or 一键下载, wait for 已就绪 and allow microphone access. In paired mode, check the desktop voice settings. To switch back to standalone mode on Android, tap 桌面连接 → 断开.

**How can I verify an update?** Compare the downloaded file's SHA-256 with the GitHub release digest. The v0.1.3 workflow requires a signed checksum list (`SHA256SUMS` and `SHA256SUMS.sig`) and build attestations. The new desktop and Android clients check the signature and digest before automatic installation. v0.1.2 lacks that signed list. [Verification commands and further help in Chinese](docs/TROUBLESHOOTING.md)

## Privacy and permissions

The phone and computer communicate over local HTTP. Paired displays may receive status, logs, audio or images. Keep pairing protection enabled and use a trusted network. Local transcription runs on the device. Online speech, vision, chat and MCP tools may send audio, screenshots, camera images or tool results to services you configure.

The v0.1.2 desktop app combines usage reporting with update checks. Switching it off can still leave update requests active. The v0.1.3 source separates these controls. Official builds with a configured reporting service enable installation counts by default. Tap 关闭统计 on the first notice to opt out before reporting starts. Acknowledging the notice or leaving it in the foreground for 30 seconds starts reporting. Reports include a random installation ID, platform, system information, architecture where applicable and app version. Ordinary source builds and browser displays do not participate by default. [Privacy details in Chinese](PRIVACY.md)

## Build and contribute

Follow the [build guide](docs/BUILD.md) to prepare the native libraries. The Rust and Tauri desktop client, Android and iOS apps and browser display share the [OLED interface](apps/oled-display/). The [native iOS project](apps/mobile-ios/README.md) requires building and signing on a Mac.

[Contributing](CONTRIBUTING.md) · [Release checklist in Chinese](docs/RELEASE_CHECKLIST.md) · [Report a problem](https://github.com/fang-unknown/xiaoju-desk-app/issues) · [Third-party notices](THIRD_PARTY_NOTICES.md)

## License

XiaoJu Desk is available under the [PolyForm Noncommercial License 1.0.0](LICENSE). For commercial use, resale, preinstalled hardware or paid customization, contact the author through [GitHub Issues](https://github.com/fang-unknown/xiaoju-desk-app/issues) for written authorization. The author reserves the project names, icons and original character artwork for official identification. Please change the name and icon when redistributing a noncommercial fork.
