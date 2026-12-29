# 参与 XiaoJu Desk

欢迎反馈问题、改进文档和提交代码。项目采用 [PolyForm Noncommercial 1.0.0](LICENSE)，引入模型、图标或运行库前，请确认允许再分发并补充[第三方声明](THIRD_PARTY_NOTICES.md)。

## 反馈问题

先搜索[已有 Issue](https://github.com/fang-unknown/xiaoju-desk-app/issues)，有相同问题可直接补充信息。新问题请在[反馈入口](https://github.com/fang-unknown/xiaoju-desk-app/issues/new/choose)选择「报告故障」或「功能建议」。连接问题请写明电脑和手机各自的版本，以及故障发生在配对、断开还是重连时。

**Issue 和附件会公开。** 上传前请裁掉二维码，遮住配对码、连接地址、令牌、设备标识、用户名和项目路径。只摘录必要的报错，勿上传整份配置、对话或日志。详见[数据与隐私说明](PRIVACY.md)。

**疑似安全漏洞请勿公开复现步骤或附件。** 如果仓库的 Security 页面提供「Report a vulnerability」，请使用该私密入口。若没有，请新建空白 Issue，仅询问维护者的私下联系方式。如已泄露配对码，请立即在桌面端重置，其他凭据请到对应服务撤销。

## 修改与验证

从最新主分支新建工作分支，每次 Pull Request 聚焦一个问题。按[构建指南](docs/BUILD.md)准备原生依赖和工具链，无需正式签名密钥。请按改动范围验证以下场景。

| 改动范围 | 验证要点 |
| --- | --- |
| 桌面端与共享 Rust 代码 | 在 macOS、Windows 运行 `cargo test --locked`，构建对应安装包，验证启动和受影响的操作。Windows 使用原生系统接口。 |
| 手机与网页副屏 | Android 使用 Gradle Wrapper 运行 `test lintDebug assembleDebug`，分别验证独立和连接模式。iOS 按[原生端指南](apps/mobile-ios/README.md)构建。网页使用桌面端提供的副屏页面验证。 |
| 配对、语音、媒体或状态同步 | 在受影响的各端实测首次连接、断线、重连和权限拒绝。Android 切回独立模式后检查桌面监控与 Agent 用量是否清空。 |
| 文档 | 检查链接和命令，区分已发布版本与开发版，检查截图是否脱敏。 |

## 提交前的本地检查

在仓库根目录执行以下命令。脚本使用 Python 3.9+ 和 Node.js 22。Windows 下用 `py -3 scripts\check_web.py` 和 `py -3 -B scripts\test_release_manifest.py`。检查工作流和凭据分别使用 actionlint 和 Gitleaks 8.30.1。

```sh
python3 scripts/check_web.py
python3 -B scripts/test_release_manifest.py
actionlint
gitleaks git --redact --ignore-gitleaks-allow --staged .
gitleaks git --redact --ignore-gitleaks-allow --log-opts=--all .
```

第一条扫描命令只检查已暂存的改动，请先核对准备提交的文件。第二条检查本地所有引用可达的历史，浅克隆需要先补全历史。发现新告警时先停止提交，在本机用 `--verbose` 配合 `--redact` 定位文件。真实凭据应移出仓库，已暴露的凭据应立即撤销并私下通知维护者。疑似误报请记录规则、位置和脱敏理由供复核，勿在公开讨论中粘贴原值或扫描报告。

`.gitleaksignore` 只记录四条已复核的历史指纹，涉及两个存储键名、一条模拟数据和一个公开的语音服务常量。请勿扩大忽略范围或用行内注释跳过检查。

## 提交 Pull Request

- 说明用户遇到的问题、修改后的行为和关联 Issue。界面改动可附脱敏前后对比图。
- 列出实际测试的平台、命令、操作步骤与结果。缺少设备时标注未验证项，区分编译检查与真机测试。
- 检查 `git status --short` 和 `git diff --cached`，排除私钥、个人配置、内部地址及构建产物。新增依赖请说明用途和对[包体与兼容性](docs/PACKAGING_AND_COMPAT.md)的影响。
