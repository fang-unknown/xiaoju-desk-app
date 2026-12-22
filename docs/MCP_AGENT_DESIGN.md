# 双向 MCP 与低延迟语音 Agent 设计

## 1. 双向 MCP 定位

小橘子在 MCP 生态中同时扮演两个角色，一套协议同时解决「外部服务碎片化」和「新 AI 工具难适配」两个问题：

```mermaid
flowchart LR
    extAgents["外部编程 Agent\nClaude Code / Codex / Cursor / Antigravity"]
    core["XiaoJu Desk 核心 (Rust / rmcp)\nMCP Server + 语音 Agent 环 + MCP Client"]
    thirdParty["用户自配第三方 MCP Servers\nObsidian / Notion / HA / Jellyfin / GitHub"]
    phone["手机 OLED 副屏 + 语音播报"]

    extAgents -- "调用小橘子 MCP Server" --> core
    core -- "调用第三方 MCP Servers" --> thirdParty
    core <--> phone
```

### 方向 A：作为 MCP Client（消费第三方能力）
- 支持标准 `stdio`（本地子进程）和 `Streamable HTTP / SSE`（局域网或远程服务）。
- 支持直接导入 Claude Desktop / Cursor 现成的 `mcp.json`，自动拉取 `tools/list` 并转为 OpenAI 兼容 `tools` Schema 供语音大脑调用。

### 方向 B：作为 MCP Server（向外部编程 Agent 开放实体硬件）
在本地暴露极简 MCP 端点（如 `127.0.0.1:18093/mcp`），向所有支持 MCP 的外部 Agent 提供 4 个原生实体工具：
1. `xiaoju_speak(text, priority)`：任务完成后主动让桌面小橘子开口汇报。
2. `xiaoju_ask_approval(summary, options, timeout_sec)`：遇到高危操作或方案二选一，在手机 OLED 副屏弹出「拒绝 / 放行」或自定义选项让主人一键拍板。
3. `xiaoju_set_status(app, state, detail)`：主动点亮、更新或熄灭 VR 镜片上的对应应用图标。
4. `xiaoju_look_camera(question)`：按需调用手机摄像头拍照，让外部 Agent 也能识别实物、电路板或报错屏幕。

## 2. 面向语音场景的内部 Agent 环设计

语音交互对延迟极其敏感，不能把上百个 MCP 工具全塞进单次 Prompt，也绝不能直接朗读 JSON/Markdown。

### 核心执行链路
1. **常驻内置工具 + 动态 MCP 工具召回**：
   - 高频核心工具（后台派活、原会话追问、审批放行/拒绝、音乐播控、查额度）作为 6–8 个静态工具常驻 Prompt，零延迟命中。
   - 外部 MCP 工具总数较多时，本地按工具名与描述做轻量检索（关键词/轻量向量召回），每次只向大模型注入最相关的 Top 8–12 个工具，降低 Token 成本与误调率。
2. **并发 ReAct 执行 + 垫场反馈 + 口语压缩**：
   - 模型返回 `tool_calls` 时由 Rust `tokio` 并发执行 `tools/call`，副屏立刻切到思考/执行动画；耗时超过 1.2 秒可播极短提示音或一句垫场反馈。
   - 工具结果回传模型后，强制约束最终输出为 1–2 句自然纯口语中文（过滤代码块、符号与长表格），分段流式送 TTS。
3. **写操作自动触发 OLED 实体审批**：
   - 根据 MCP 工具的 `annotations.readOnlyHint` 或用户在设置页勾选的高危名单分级：只读查询直接放行；删除、发消息、控制关键家电等写操作自动拉起手机端「拒绝 / 放行」弹窗，确认后再执行 `tools/call`。

## 3. 工程稳定性与隔离策略

- **懒启动与闲置回收**：开机不拉起所有 `stdio` MCP 子进程；首次配置时缓存工具元数据，真正调用时再按需启动，闲置 10 分钟自动回收释放内存。
- **单工具超时熔断**：每个 `tools/call` 严格限制超时（默认 10 秒），卡死或子进程崩溃时立即隔离并口播告知用户哪个插件无响应，绝不阻塞主语音循环与副屏渲染。
- **Rust 实现选型**：直接使用 Rust 社区 MCP SDK（`rmcp`）嵌入 Tauri v2 的 `tokio` 运行时，客户端与服务端同源实现，主程序保持极简包体；第三方 MCP 依赖的 `npx` / `uvx` 由用户本机按需提供，与主程序完全解耦。
