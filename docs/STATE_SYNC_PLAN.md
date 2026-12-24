# XiaoJu Desk 状态同步与场景联动规划

> 本清单记录桌面端（macOS / Windows）可同步至 OLED 副屏的所有状态与场景联动计划，按优先级逐项打磨验收。

---

## 一、媒体与视听场景（优先级最高）

- [x] **1. 听歌 vs 看视频精准区分 + 平台识别**
  - 信号组合：App 白黑名单（网易云/QQ音乐/Spotify/Apple Music vs IINA/VLC/B站/爱奇艺/腾讯视频等）+ 系统原生媒体类型（macOS `MediaType` / Windows SMTC `PlaybackType`）+ 浏览器封面宽高比（1:1 专辑封面 vs 16:9 / 9:16 视频画面）+ 窗口标题/标签页域名识别平台。
  - **听歌** → 戴耳机大猫眼 + 封面 + 歌词 + 实时 FFT 频谱舞台。
  - **看视频** → **复古显像管（CRT）老电视舞台**：
    - 微弧面显像管玻璃框 + 经典 CRT 扫描线 + 暗角微光（外围保持纯黑 `#000000` 防烧屏）；
    - 角落放置对应视频网站的**复古电视台台标**（B站 / YouTube / 抖音 / 爱奇艺 / 腾讯视频 / Netflix / 本地影院等，切台时可选 0.3s 复古换台雪花 + 绿色 OSD 频道号 `CH-02`）；
    - 显像管屏幕中央展示带微弱扫描线与荧光辉光的**小橘猫眼**（沉浸陪看神态，瞳孔带轻微画面反光闪烁）。
- [x] **2. 系统音量与静音状态同步**
  - 副屏显示音量微变化提示，支持在副屏滑动/点按调节电脑音量或静音。
- [x] **3. 麦克风 / 摄像头占用感知（会议 / 通话勿扰 + 全语音输入通用避让）**
  - macOS 原生 CoreAudio (`DeviceIsRunningSomewhere`) + `Fn`/微信输入法，Windows 注册表 `CapabilityAccessManager`（麦克风 + 摄像头，自动排除小橘自身）；
  - 检测到腾讯会议 / Zoom / 飞书 / 钉钉 / Teams / Discord 等会议或摄像头占用时，副屏自动切录音棚 **`ON AIR` 勿扰灯箱舞台**；检测到 Wispr Flow / Typeless / Superwhisper / CapsWriter / 系统听写 / 微信输入法等任意语音输入工具时，顶部弹出琥珀色听写胶囊并自动暂停/恢复音乐；
  - 两种占用期间均自动抑制本地 KWS 唤醒词防误触。

---

## 二、前台场景与专注联动

- [x] **4. 前台 App 与全屏状态感知**
  - 免录屏权限跨平台采集（macOS `lsappinfo` + CoreGraphics 窗口几何，Windows 纯 Rust Win32 `GetForegroundWindow` + `MonitorInfo`），暴露 `GET /api/foreground_app` + SSE `foreground_app`；
  - 专属硬件道具联动（不与 AI 干活 AR 眼镜冲突）：`reading`（Obsidian/Notion/微信读书/PDF）戴复古拉丝金丝圆框阅读眼镜 + 暖琥珀光、`gaming`（Steam/游戏）配棚拍哑光黑无线电竞手柄、`creative`（剪映/Premiere/Figma/DaVinci）配 CNC 三滚轮调色台、`coding` 静音防打扰；
  - 任意 App 进入全屏时自动柔光压暗护眼并暂停自动切营地巡逻。
- [x] **5. 系统锁屏 / 解锁即时联动**
  - macOS 原生 `CGSessionCopyCurrentDictionary` (`CGSSessionScreenIsLocked`)、Windows 原生 `OpenInputDesktop()`（500ms 高频零开销检测，免任何权限）；
  - 锁屏瞬间 SSE `screen_lock` 瞬时推送，副屏执行 0.45s 优雅渐黑后立刻 100% 纯黑休眠并暂停久坐计时；解锁瞬间立刻亮屏并触发薄荷绿欢迎睁眼动画。
- [x] **6. 系统专注模式 / 勿扰模式同步**
  - macOS 原生读取 `~/Library/DoNotDisturb/DB/Assertions.json` + `ModeConfigurations.json`，Windows 原生 `SHQueryUserNotificationState`，零权限暴露 `GET /api/focus_mode` + SSE `focus_mode`；
  - 开启专注/勿扰时顶部浮现静谧靛紫新月微徽章（睡眠模式切暖金半闭眼）、整体微压暗柔光，并自动屏蔽小老鼠与营地巡逻。
- [x] **7. 番茄钟同步（居中机械表盘 + 每 5 分钟猫眼偷看）**
  - 已补齐 `GET/POST /api/pomodoro`（支持启动/停止、到期自动触发完成闪灯提醒）、桌面端总览页 25m/45m/停止快捷控制，以及副屏居中机械秒表 + 每 5 分钟猫眼从暗处探头偷看（轻点表盘也可随时触发偷看）。

---

## 三、硬件、外设与日程开发事件

- [x] **8. 实时网速 & 笔记本电量/充电状态**
  - macOS `netstat -ibn` + `pmset -g batt`、Windows `Get-NetAdapterStatistics` + Win32 `GetSystemPowerStatus`（台式机自动静默无电池），暴露 `GET /api/power_net` + SSE `power_net` 并回填监控页实时网速；
  - 高速下载/上传（≥ 2 MB/s）顶部自动浮现速率胶囊，笔记本插电瞬间弹 3.4s 翡翠绿充电闪电胶囊，≤ 20% 未插电时底部柔和呼吸提醒插电。
- [x] **9. 外设连接彩蛋（蓝牙耳机 / 游戏手柄）**
  - macOS `system_profiler SPBluetoothDataType -json`（含耳机/手柄电量）+ Windows `Get-PnpDevice` 5 秒差值巡检，暴露 `GET /api/peripherals` + SSE `peripheral_event`；
  - 蓝牙耳机连上瞬间弹出 4 秒动态连接胶囊（含电量），游戏手柄连上瞬间弹出 4.6 秒连接胶囊 + 悬浮哑光黑无线手柄握手彩蛋。
- [ ] **10. 日历下一场会议倒计时 & 长耗时构建完成闪灯（暂缓）**
  - 产品克制评估：国内会议多在飞书/钉钉而非系统日历，暂不引入额外系统日历权限弹窗；长耗时任务已由 AI Agent 全屏任务双闪覆盖，后续视真实需求再按需接入。

---

## 隐私红线（绝不触碰）
- 不读取网页/聊天具体内容、不监听剪贴板、不常驻录屏截屏、不存储用户观影/浏览历史。
