use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchTarget {
    pub path: PathBuf,
    pub exts: Vec<String>,
    pub depth: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredAgent {
    pub key: String,
    pub label: String,
    /// "core" | "domestic" | "global" | "custom"
    pub category: String,
    /// "desktop" | "ide" | "cli" | "extension"
    pub kind: String,
    /// macOS `.app` bundle path OR Windows `.exe` path
    pub app_bundle: Option<String>,
    pub bundle_id: Option<String>,
    pub cli_path: Option<String>,
    pub watch_paths: Vec<WatchTarget>,
    pub notify_patterns: Vec<String>,
    /// Integration capabilities: "hook", "mcp", "log", "heartbeat", "notify"
    pub capabilities: Vec<String>,
    pub has_icon: bool,
    /// "builtin" | "custom" | "heuristic"
    pub source: String,
}

#[derive(Debug, Clone, Deserialize)]
struct CustomAgentSpec {
    key: String,
    label: String,
    #[serde(default)]
    app_names: Vec<String>,
    #[serde(default)]
    win_exes: Vec<String>,
    #[serde(default)]
    watch_dirs: Vec<String>,
    #[serde(default)]
    exts: Vec<String>,
    #[serde(default)]
    cli_bins: Vec<String>,
    #[serde(default)]
    notify_patterns: Vec<String>,
}

struct BuiltinAgentSpec {
    key: &'static str,
    label: &'static str,
    category: &'static str,
    kind: &'static str,
    /// Exact macOS .app bundle names (without .app) in /Applications and ~/Applications
    mac_apps: &'static [&'static str],
    /// Windows relative install candidates (folder/exe or exe stem) under %LOCALAPPDATA%\Programs, %LOCALAPPDATA%, Program Files
    win_exes: &'static [&'static str],
    /// Relative paths under $HOME (covers macOS Library/Application Support, Windows AppData/Roaming & AppData/Local, and cross-platform dotfiles)
    home_dirs: &'static [&'static str],
    /// File suffix filters when watching mtime (empty = any file)
    exts: &'static [&'static str],
    depth: usize,
    /// CLI executable names in PATH / common bin dirs
    cli_bins: &'static [&'static str],
    /// VS Code / Cursor / Trae / Qoder / CodeBuddy globalStorage extension IDs
    ide_ext_ids: &'static [&'static str],
    /// Notification bundle_id / app name substrings
    notify_patterns: &'static [&'static str],
    /// Integration capabilities: "hook", "mcp", "log", "heartbeat", "notify"
    capabilities: &'static [&'static str],
}

const DEFAULT_ACTIVITY_EXTS: &[&str] = &[
    ".jsonl",
    ".json",
    ".log",
    "-wal",
    "store-wal",
    ".store",
    ".ldb",
    ".sqlite-wal",
    ".vscdb-wal",
    ".db-wal",
];

const BUILTIN_SPECS: &[BuiltinAgentSpec] = &[
    // =========================================================================
    // 1. Core 4 (已具备深度 Hook / 会话日志解析 / 额度监控，保持 100% 兼容)
    // =========================================================================
    BuiltinAgentSpec {
        key: "claude",
        label: "Claude Code",
        category: "core",
        kind: "cli",
        mac_apps: &["Claude"],
        win_exes: &["Claude/Claude.exe", "AnthropicClaude/claude.exe"],
        home_dirs: &[
            ".claude/projects",
            ".claude",
            "Library/Application Support/Claude",
            "AppData/Roaming/Claude",
        ],
        exts: &[".jsonl", ".json", "-wal", ".ldb"],
        depth: 5,
        cli_bins: &["claude"],
        ide_ext_ids: &["anthropic.claude-code"],
        notify_patterns: &["com.anthropic.claudefordesktop", "claude"],
        capabilities: &["hook", "mcp", "log", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "codex",
        label: "Codex",
        category: "core",
        kind: "cli",
        mac_apps: &["Codex"],
        win_exes: &["Codex/Codex.exe"],
        home_dirs: &[".codex/sessions", ".codex", "AppData/Roaming/Codex"],
        exts: &[".jsonl", ".json", "-wal"],
        depth: 5,
        cli_bins: &["codex"],
        ide_ext_ids: &["openai.chatgpt"],
        notify_patterns: &["com.openai.codex"],
        capabilities: &["hook", "mcp", "log", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "antigravity",
        label: "Antigravity",
        category: "core",
        kind: "ide",
        mac_apps: &["Antigravity", "Antigravity IDE"],
        win_exes: &["Antigravity/Antigravity.exe", "Antigravity IDE/Antigravity.exe"],
        home_dirs: &[
            ".gemini/antigravity/brain",
            ".gemini/antigravity",
            ".antigravity-ide",
            "AppData/Roaming/Antigravity",
        ],
        exts: &["transcript.jsonl", ".jsonl"],
        depth: 5,
        cli_bins: &["antigravity", "agy"],
        ide_ext_ids: &[],
        notify_patterns: &["com.google.antigravity", "antigravity"],
        capabilities: &["mcp", "log", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "gemini",
        label: "Gemini",
        category: "core",
        kind: "cli",
        mac_apps: &["Gemini"],
        win_exes: &["Gemini/Gemini.exe"],
        home_dirs: &[
            ".gemini/tmp",
            "Library/Caches/com.google.GeminiMacOS/Gemini",
            "AppData/Local/Gemini",
        ],
        exts: &[".json", "store-wal", ".store"],
        depth: 4,
        cli_bins: &["gemini"],
        ide_ext_ids: &["google.geminicodeassist"],
        notify_patterns: &["com.google.gemini", "gemini"],
        capabilities: &["mcp", "log", "heartbeat", "notify"],
    },

    // =========================================================================
    // 2. 国产 AI 编程 IDE / CLI / 插件（macOS + Windows 全路径兼容）
    // =========================================================================
    BuiltinAgentSpec {
        key: "trae",
        label: "Trae (字节)",
        category: "domestic",
        kind: "ide",
        mac_apps: &["Trae", "Trae CN", "Trae Work"],
        win_exes: &["Trae/Trae.exe", "Trae CN/Trae CN.exe", "Trae Work/Trae Work.exe"],
        home_dirs: &[
            ".trae",
            ".trae-cn",
            "Library/Application Support/Trae/User/workspaceStorage",
            "Library/Application Support/Trae/User/globalStorage",
            "Library/Application Support/Trae CN/User/workspaceStorage",
            "Library/Application Support/Trae CN/User/globalStorage",
            "Library/Application Support/Trae Work",
            "AppData/Roaming/Trae/User/workspaceStorage",
            "AppData/Roaming/Trae/User/globalStorage",
            "AppData/Roaming/Trae CN/User/workspaceStorage",
            "AppData/Roaming/Trae CN/User/globalStorage",
            "AppData/Roaming/Trae Work",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["trae", "trae-cn"],
        ide_ext_ids: &[],
        notify_patterns: &["com.trae", "trae"],
        capabilities: &["hook", "mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "workbuddy",
        label: "CodeBuddy / WorkBuddy (腾讯)",
        category: "domestic",
        kind: "ide",
        mac_apps: &["WorkBuddy", "CodeBuddy", "CodeBuddy IDE", "CodeBuddy CN"],
        win_exes: &[
            "WorkBuddy/WorkBuddy.exe",
            "CodeBuddy/CodeBuddy.exe",
            "CodeBuddy IDE/CodeBuddy IDE.exe",
            "CodeBuddy CN/CodeBuddy CN.exe",
        ],
        home_dirs: &[
            ".workbuddy",
            ".codebuddy",
            "Library/Application Support/WorkBuddy",
            "Library/Application Support/CodeBuddy/User/workspaceStorage",
            "Library/Application Support/CodeBuddy/User/globalStorage",
            "Library/Application Support/CodeBuddy IDE",
            "AppData/Roaming/WorkBuddy",
            "AppData/Roaming/CodeBuddy/User/workspaceStorage",
            "AppData/Roaming/CodeBuddy/User/globalStorage",
            "AppData/Roaming/CodeBuddy IDE",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["workbuddy", "codebuddy"],
        ide_ext_ids: &["tencent.coding-copilot", "tencent.codebuddy"],
        notify_patterns: &["workbuddy", "codebuddy", "com.tencent.workbuddy"],
        capabilities: &["mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "qoder",
        label: "Qoder (阿里)",
        category: "domestic",
        kind: "ide",
        mac_apps: &["Qoder", "Qoder CN", "QoderWork"],
        win_exes: &["Qoder/Qoder.exe", "Qoder CN/Qoder CN.exe", "QoderWork/QoderWork.exe"],
        home_dirs: &[
            ".qoder",
            ".qoder-cn",
            "Library/Application Support/Qoder/User/workspaceStorage",
            "Library/Application Support/Qoder/User/globalStorage",
            "Library/Application Support/Qoder CN/User/workspaceStorage",
            "Library/Application Support/QoderWork",
            "AppData/Roaming/Qoder/User/workspaceStorage",
            "AppData/Roaming/Qoder/User/globalStorage",
            "AppData/Roaming/Qoder CN/User/workspaceStorage",
            "AppData/Roaming/QoderWork",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["qoder", "qodercli"],
        ide_ext_ids: &[],
        notify_patterns: &["qoder", "com.alibaba.qoder"],
        capabilities: &["mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "lingma",
        label: "通义灵码 (阿里)",
        category: "domestic",
        kind: "ide",
        mac_apps: &["Lingma", "通义灵码"],
        win_exes: &["Lingma/Lingma.exe"],
        home_dirs: &[
            ".lingma",
            ".tongyi",
            "Library/Application Support/Lingma",
            "AppData/Roaming/Lingma",
            "AppData/Local/Lingma",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["lingma"],
        ide_ext_ids: &["alibaba-cloud.tongyi-lingma"],
        notify_patterns: &["lingma", "tongyi"],
        capabilities: &["mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "comate",
        label: "文心快码 Comate (百度)",
        category: "domestic",
        kind: "ide",
        mac_apps: &["Comate", "文心快码"],
        win_exes: &["Comate/Comate.exe"],
        home_dirs: &[
            ".comate",
            ".baidu-comate",
            "Library/Application Support/Comate",
            "AppData/Roaming/Comate",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["comate"],
        ide_ext_ids: &["baidu.comate"],
        notify_patterns: &["comate"],
        capabilities: &["mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "kimi",
        label: "Kimi Code / Kimi Work",
        category: "domestic",
        kind: "cli",
        mac_apps: &["Kimi", "Kimi Work", "Kimi Desktop"],
        win_exes: &["Kimi/Kimi.exe", "Kimi Work/Kimi Work.exe"],
        home_dirs: &[
            ".kimi-code/sessions",
            ".kimi-code",
            ".kimi",
            "Library/Application Support/Kimi",
            "Library/Application Support/Kimi Work",
            "Library/Application Support/moonshot-kimi",
            "AppData/Roaming/Kimi",
            "AppData/Roaming/Kimi Work",
            "AppData/Local/Kimi",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["kimi", "kimi-code", "kimi-cli"],
        ide_ext_ids: &["moonshot.kimi-code"],
        notify_patterns: &["moonshot", "kimi"],
        capabilities: &["hook", "mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "qwen",
        label: "Qwen Code (通义千问 CLI)",
        category: "domestic",
        kind: "cli",
        mac_apps: &["Qwen", "通义"],
        win_exes: &["Qwen/Qwen.exe"],
        home_dirs: &[
            ".qwen",
            "Library/Application Support/Qwen",
            "AppData/Roaming/Qwen",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["qwen", "qwen-code"],
        ide_ext_ids: &[],
        notify_patterns: &["qwen"],
        capabilities: &["mcp", "heartbeat"],
    },
    BuiltinAgentSpec {
        key: "openclaw",
        label: "OpenClaw",
        category: "domestic",
        kind: "cli",
        mac_apps: &["OpenClaw"],
        win_exes: &["OpenClaw/OpenClaw.exe"],
        home_dirs: &[
            ".openclaw",
            "Library/Application Support/OpenClaw",
            "AppData/Roaming/OpenClaw",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["openclaw"],
        ide_ext_ids: &[],
        notify_patterns: &["openclaw"],
        capabilities: &["mcp", "heartbeat"],
    },
    BuiltinAgentSpec {
        key: "iflow",
        label: "心流 iFlow",
        category: "domestic",
        kind: "cli",
        mac_apps: &["iFlow"],
        win_exes: &["iFlow/iFlow.exe"],
        home_dirs: &[".iflow", "AppData/Roaming/iFlow"],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["iflow"],
        ide_ext_ids: &[],
        notify_patterns: &["iflow"],
        capabilities: &["mcp", "heartbeat"],
    },
    BuiltinAgentSpec {
        key: "catpaw",
        label: "CatPaw (美团)",
        category: "domestic",
        kind: "ide",
        mac_apps: &["CatPaw"],
        win_exes: &["CatPaw/CatPaw.exe"],
        home_dirs: &[
            ".catpaw",
            "Library/Application Support/CatPaw",
            "AppData/Roaming/CatPaw",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["catpaw"],
        ide_ext_ids: &[],
        notify_patterns: &["catpaw"],
        capabilities: &["mcp", "heartbeat", "notify"],
    },

    // =========================================================================
    // 3. 国产桌面端 AI 助手 / 聚合客户端 / AI 浏览器（macOS + Windows）
    // =========================================================================
    BuiltinAgentSpec {
        key: "doubao",
        label: "豆包",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["Doubao", "豆包", "豆包浏览器"],
        win_exes: &["Doubao/Doubao.exe", "Doubao/app/Doubao.exe", "豆包/Doubao.exe"],
        home_dirs: &[
            "Library/Application Support/Doubao/Default/IndexedDB/chrome_doubao-chat_0.indexeddb.leveldb",
            "Library/Application Support/Doubao/Default/IndexedDB",
            "Library/Application Support/豆包/Default/IndexedDB",
            "Library/Caches/com.bot.pc.doubao",
            "AppData/Local/Doubao/User Data/Default/IndexedDB/chrome_doubao-chat_0.indexeddb.leveldb",
            "AppData/Local/Doubao/User Data/Default/IndexedDB",
            "AppData/Roaming/Doubao/Default/IndexedDB",
            "AppData/Roaming/Doubao",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &[],
        ide_ext_ids: &[],
        notify_patterns: &["com.bot.pc.doubao", "doubao"],
        capabilities: &["heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "yuanbao",
        label: "腾讯元宝",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["Yuanbao", "腾讯元宝", "Tencent Yuanbao"],
        win_exes: &["Yuanbao/Yuanbao.exe", "Tencent/Yuanbao/Yuanbao.exe", "腾讯元宝/Yuanbao.exe"],
        home_dirs: &[
            "Library/Application Support/Yuanbao",
            "Library/Application Support/腾讯元宝",
            "Library/Application Support/TencentYuanbao",
            "Library/Containers/com.tencent.yuanbao",
            "AppData/Roaming/Yuanbao",
            "AppData/Local/Yuanbao",
            "AppData/Local/Tencent/Yuanbao",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &[],
        ide_ext_ids: &[],
        notify_patterns: &["yuanbao", "com.tencent.yuanbao"],
        capabilities: &["heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "ima",
        label: "腾讯 ima",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["ima", "ima.copilot"],
        win_exes: &["ima/ima.exe", "ima.copilot/ima.copilot.exe", "Tencent/ima/ima.exe"],
        home_dirs: &[
            "Library/Application Support/ima",
            "Library/Application Support/ima.copilot",
            "AppData/Roaming/ima",
            "AppData/Local/ima",
            "AppData/Local/Tencent/ima",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &[],
        ide_ext_ids: &[],
        notify_patterns: &["com.tencent.ima", "ima.copilot"],
        capabilities: &["heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "cherrystudio",
        label: "Cherry Studio",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["Cherry Studio"],
        win_exes: &["Cherry Studio/Cherry Studio.exe", "cherry-studio/Cherry Studio.exe"],
        home_dirs: &[
            "Library/Application Support/CherryStudio",
            "Library/Application Support/cherry-studio",
            ".cherrystudio",
            "AppData/Roaming/CherryStudio",
            "AppData/Roaming/cherry-studio",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &[],
        ide_ext_ids: &[],
        notify_patterns: &["cherrystudio", "cherry-studio"],
        capabilities: &["mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "chatbox",
        label: "Chatbox",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["Chatbox"],
        win_exes: &["Chatbox/Chatbox.exe", "xyz.chatboxapp.app/Chatbox.exe"],
        home_dirs: &[
            "Library/Application Support/chatbox-ai",
            "Library/Application Support/xyz.chatboxapp.app",
            "AppData/Roaming/chatbox-ai",
            "AppData/Roaming/xyz.chatboxapp.app",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &[],
        ide_ext_ids: &[],
        notify_patterns: &["chatbox"],
        capabilities: &["mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "deepseek",
        label: "DeepSeek",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["DeepSeek"],
        win_exes: &["DeepSeek/DeepSeek.exe"],
        home_dirs: &[
            ".deepseek",
            "Library/Application Support/DeepSeek",
            "AppData/Roaming/DeepSeek",
            "AppData/Local/DeepSeek",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["deepseek"],
        ide_ext_ids: &[],
        notify_patterns: &["deepseek"],
        capabilities: &["heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "coze",
        label: "扣子 / Coze",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["Coze", "扣子"],
        win_exes: &["Coze/Coze.exe"],
        home_dirs: &[
            ".coze",
            "Library/Application Support/Coze",
            "AppData/Roaming/Coze",
            "AppData/Local/Coze",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["coze"],
        ide_ext_ids: &[],
        notify_patterns: &["coze"],
        capabilities: &["mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "chatglm",
        label: "智谱清言",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["ChatGLM", "智谱清言", "Zhipu"],
        win_exes: &["ChatGLM/ChatGLM.exe", "智谱清言/ChatGLM.exe"],
        home_dirs: &[
            ".glm",
            "Library/Application Support/ChatGLM",
            "Library/Application Support/智谱清言",
            "AppData/Roaming/ChatGLM",
            "AppData/Local/ChatGLM",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["glm"],
        ide_ext_ids: &["zhipu.codegeex"],
        notify_patterns: &["chatglm", "zhipu"],
        capabilities: &["heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "wenxin",
        label: "文心一言 / 文小言",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["Wenxin", "文心一言", "文小言"],
        win_exes: &["Wenxin/Wenxin.exe", "文小言/Wenxin.exe"],
        home_dirs: &[
            "Library/Application Support/Wenxin",
            "Library/Application Support/文小言",
            "AppData/Roaming/Wenxin",
            "AppData/Local/Wenxin",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &[],
        ide_ext_ids: &[],
        notify_patterns: &["wenxin", "yiyan"],
        capabilities: &["heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "manus",
        label: "Manus",
        category: "domestic",
        kind: "desktop",
        mac_apps: &["Manus"],
        win_exes: &["Manus/Manus.exe"],
        home_dirs: &[
            ".manus",
            "Library/Application Support/Manus",
            "AppData/Roaming/Manus",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["manus"],
        ide_ext_ids: &[],
        notify_patterns: &["manus"],
        capabilities: &["heartbeat", "notify"],
    },

    // =========================================================================
    // 4. 海外主流 AI IDE / CLI / 桌面端 Agent（macOS + Windows）
    // =========================================================================
    BuiltinAgentSpec {
        key: "cursor",
        label: "Cursor",
        category: "global",
        kind: "ide",
        mac_apps: &["Cursor"],
        win_exes: &["cursor/Cursor.exe", "Cursor/Cursor.exe"],
        home_dirs: &[
            ".cursor",
            "Library/Application Support/Cursor/User/workspaceStorage",
            "Library/Application Support/Cursor/User/globalStorage",
            "AppData/Roaming/Cursor/User/workspaceStorage",
            "AppData/Roaming/Cursor/User/globalStorage",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["cursor"],
        ide_ext_ids: &[],
        notify_patterns: &["com.todesktop.230313mzl4w4u92", "com.cursor", "cursor"],
        capabilities: &["hook", "mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "windsurf",
        label: "Windsurf",
        category: "global",
        kind: "ide",
        mac_apps: &["Windsurf"],
        win_exes: &["Windsurf/Windsurf.exe"],
        home_dirs: &[
            ".codeium/windsurf",
            "Library/Application Support/Windsurf/User/workspaceStorage",
            "Library/Application Support/Windsurf/User/globalStorage",
            "AppData/Roaming/Windsurf/User/workspaceStorage",
            "AppData/Roaming/Windsurf/User/globalStorage",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["windsurf"],
        ide_ext_ids: &[],
        notify_patterns: &["windsurf", "codeium"],
        capabilities: &["mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "kiro",
        label: "Kiro",
        category: "global",
        kind: "ide",
        mac_apps: &["Kiro"],
        win_exes: &["Kiro/Kiro.exe"],
        home_dirs: &[
            ".kiro",
            "Library/Application Support/Kiro/User/workspaceStorage",
            "AppData/Roaming/Kiro/User/workspaceStorage",
            "AppData/Roaming/Kiro/User/globalStorage",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["kiro", "kiro-cli"],
        ide_ext_ids: &[],
        notify_patterns: &["kiro"],
        capabilities: &["hook", "mcp", "heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "cline",
        label: "Cline",
        category: "global",
        kind: "extension",
        mac_apps: &[],
        win_exes: &[],
        home_dirs: &[".cline"],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 5,
        cli_bins: &["cline"],
        ide_ext_ids: &["saoudrizwan.claude-dev"],
        notify_patterns: &[],
        capabilities: &["mcp", "heartbeat"],
    },
    BuiltinAgentSpec {
        key: "roocode",
        label: "Roo Code",
        category: "global",
        kind: "extension",
        mac_apps: &[],
        win_exes: &[],
        home_dirs: &[".roo"],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 5,
        cli_bins: &[],
        ide_ext_ids: &["rooveterinaryinc.roo-cline"],
        notify_patterns: &[],
        capabilities: &["mcp", "heartbeat"],
    },
    BuiltinAgentSpec {
        key: "opencode",
        label: "OpenCode",
        category: "global",
        kind: "cli",
        mac_apps: &["OpenCode"],
        win_exes: &["OpenCode/OpenCode.exe"],
        home_dirs: &[
            ".opencode",
            ".local/share/opencode",
            "AppData/Roaming/opencode",
            "AppData/Local/opencode",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["opencode"],
        ide_ext_ids: &[],
        notify_patterns: &["opencode"],
        capabilities: &["mcp", "heartbeat"],
    },
    BuiltinAgentSpec {
        key: "pi",
        label: "Pi Agent",
        category: "global",
        kind: "cli",
        mac_apps: &[],
        win_exes: &[],
        home_dirs: &[".pi"],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["pi"],
        ide_ext_ids: &[],
        notify_patterns: &[],
        capabilities: &["mcp", "heartbeat"],
    },
    BuiltinAgentSpec {
        key: "aider",
        label: "Aider",
        category: "global",
        kind: "cli",
        mac_apps: &[],
        win_exes: &[],
        home_dirs: &[".aider"],
        exts: &[".md", ".log", ".json", ".jsonl"],
        depth: 3,
        cli_bins: &["aider"],
        ide_ext_ids: &[],
        notify_patterns: &[],
        capabilities: &["heartbeat"],
    },
    BuiltinAgentSpec {
        key: "chatgpt",
        label: "ChatGPT",
        category: "global",
        kind: "desktop",
        mac_apps: &["ChatGPT"],
        win_exes: &["ChatGPT/ChatGPT.exe"],
        home_dirs: &[
            "Library/Application Support/com.openai.chat",
            "Library/Caches/com.openai.chat",
            "AppData/Roaming/ChatGPT",
            "AppData/Local/Packages/OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0/LocalCache/Roaming/ChatGPT",
        ],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &[],
        ide_ext_ids: &[],
        notify_patterns: &["com.openai.chat"],
        capabilities: &["heartbeat", "notify"],
    },
    BuiltinAgentSpec {
        key: "copilot",
        label: "GitHub Copilot",
        category: "global",
        kind: "extension",
        mac_apps: &[],
        win_exes: &[],
        home_dirs: &[".copilot"],
        exts: DEFAULT_ACTIVITY_EXTS,
        depth: 4,
        cli_bins: &["copilot"],
        ide_ext_ids: &["github.copilot-chat"],
        notify_patterns: &[],
        capabilities: &["mcp", "heartbeat"],
    },
];

static DISCOVERY_CACHE: OnceLock<RwLock<(f64, Vec<DiscoveredAgent>)>> = OnceLock::new();

fn cache_cell() -> &'static RwLock<(f64, Vec<DiscoveredAgent>)> {
    DISCOVERY_CACHE.get_or_init(|| RwLock::new((0.0, Vec::new())))
}

pub fn icon_cache_dir() -> Option<PathBuf> {
    let dir = dirs::home_dir()?.join(".xiaoju-desk").join("icon_cache");
    let _ = fs::create_dir_all(&dir);
    Some(dir)
}

fn find_cli_binary(bin_name: &str) -> Option<String> {
    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(path_var) = std::env::var("PATH") {
        for p in std::env::split_paths(&path_var) {
            search_dirs.push(p);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        search_dirs.push(PathBuf::from("/opt/homebrew/bin"));
        search_dirs.push(PathBuf::from("/usr/local/bin"));
        if let Some(home) = dirs::home_dir() {
            search_dirs.push(home.join(".local/bin"));
            search_dirs.push(home.join(".npm-global/bin"));
            search_dirs.push(home.join(".cargo/bin"));
            search_dirs.push(home.join(".bun/bin"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(home) = dirs::home_dir() {
            search_dirs.push(home.join(".local").join("bin"));
            search_dirs.push(home.join(".cargo").join("bin"));
            search_dirs.push(home.join(".bun").join("bin"));
            search_dirs.push(home.join("AppData").join("Roaming").join("npm"));
        }
    }
    let mut seen = HashSet::new();
    for dir in search_dirs {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let cand = dir.join(bin_name);
        if cand.is_file() {
            return Some(cand.display().to_string());
        }
        #[cfg(target_os = "windows")]
        {
            for ext in ["exe", "cmd", "bat"] {
                let cand_ext = dir.join(format!("{}.{}", bin_name, ext));
                if cand_ext.is_file() {
                    return Some(cand_ext.display().to_string());
                }
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn find_desktop_app_path(mac_apps: &[&str], _win_exes: &[&str]) -> Option<PathBuf> {
    let mut roots = vec![PathBuf::from("/Applications")];
    if let Some(home) = dirs::home_dir() {
        roots.push(home.join("Applications"));
    }
    for root in roots {
        for name in mac_apps {
            let p = root.join(format!("{}.app", name));
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn find_desktop_app_path(_mac_apps: &[&str], win_exes: &[&str]) -> Option<PathBuf> {
    if win_exes.is_empty() {
        return None;
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let lp = PathBuf::from(local);
        roots.push(lp.join("Programs"));
        roots.push(lp);
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        roots.push(PathBuf::from(pf));
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        roots.push(PathBuf::from(pf86));
    }
    for root in roots {
        for rel in win_exes {
            let p = root.join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
fn find_desktop_app_path(_mac_apps: &[&str], _win_exes: &[&str]) -> Option<PathBuf> {
    None
}

fn find_ide_extension_storage_dirs(home: &Path, ext_ids: &[&str]) -> Vec<PathBuf> {
    if ext_ids.is_empty() {
        return Vec::new();
    }
    let ide_bases = [
        "Library/Application Support/Code/User/globalStorage",
        "Library/Application Support/Cursor/User/globalStorage",
        "Library/Application Support/Trae/User/globalStorage",
        "Library/Application Support/Trae CN/User/globalStorage",
        "Library/Application Support/Windsurf/User/globalStorage",
        "Library/Application Support/Qoder/User/globalStorage",
        "Library/Application Support/Qoder CN/User/globalStorage",
        "Library/Application Support/CodeBuddy/User/globalStorage",
        "AppData/Roaming/Code/User/globalStorage",
        "AppData/Roaming/Cursor/User/globalStorage",
        "AppData/Roaming/Trae/User/globalStorage",
        "AppData/Roaming/Trae CN/User/globalStorage",
        "AppData/Roaming/Windsurf/User/globalStorage",
        "AppData/Roaming/Qoder/User/globalStorage",
        "AppData/Roaming/Qoder CN/User/globalStorage",
        "AppData/Roaming/CodeBuddy/User/globalStorage",
    ];
    let mut out = Vec::new();
    for base in ide_bases {
        let bdir = home.join(base);
        if !bdir.is_dir() {
            continue;
        }
        for ext_id in ext_ids {
            let cand = bdir.join(ext_id);
            if cand.is_dir() {
                out.push(cand);
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn read_plist_string_value(plist_path: &Path, key: &str) -> Option<String> {
    if let Ok(raw) = fs::read_to_string(plist_path) {
        let needle = format!("<key>{}</key>", key);
        if let Some(idx) = raw.find(&needle) {
            let rest = &raw[idx + needle.len()..];
            if let Some(s_start) = rest.find("<string>") {
                let after = &rest[s_start + "<string>".len()..];
                if let Some(s_end) = after.find("</string>") {
                    let val = after[..s_end].trim();
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
    }
    let out = std::process::Command::new("/usr/bin/defaults")
        .arg("read")
        .arg(plist_path)
        .arg(key)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

#[cfg(target_os = "macos")]
pub fn ensure_app_icon_png(key: &str, app_bundle: &Path) -> Option<PathBuf> {
    let cache_dir = icon_cache_dir()?;
    let out_png = cache_dir.join(format!("{}.png", key));
    if out_png.is_file() {
        return Some(out_png);
    }

    let plist = app_bundle.join("Contents/Info.plist");
    let resources = app_bundle.join("Contents/Resources");
    if !resources.is_dir() {
        return None;
    }

    let mut icns_path: Option<PathBuf> = None;
    for plist_key in ["CFBundleIconFile", "CFBundleIconName"] {
        if let Some(mut icon_name) = read_plist_string_value(&plist, plist_key) {
            if !icon_name.ends_with(".icns") {
                icon_name.push_str(".icns");
            }
            let cand = resources.join(&icon_name);
            if cand.is_file() {
                icns_path = Some(cand);
                break;
            }
        }
    }

    if icns_path.is_none() {
        if let Ok(rd) = fs::read_dir(&resources) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()) == Some("icns") {
                    icns_path = Some(p);
                    break;
                }
            }
        }
    }

    let icns = icns_path?;
    let status = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "png", "-z", "128", "128"])
        .arg(&icns)
        .arg("--out")
        .arg(&out_png)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    if status.success() && out_png.is_file() {
        Some(out_png)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
pub fn ensure_app_icon_png(key: &str, exe_path: &Path) -> Option<PathBuf> {
    let cache_dir = icon_cache_dir()?;
    let out_png = cache_dir.join(format!("{}.png", key));
    if out_png.is_file() {
        return Some(out_png);
    }
    if crate::win_native::extract_exe_icon_png(exe_path, &out_png) && out_png.is_file() {
        Some(out_png)
    } else {
        None
    }
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn ensure_app_icon_png(_key: &str, _app_path: &Path) -> Option<PathBuf> {
    None
}

/// Returns cached dynamic icon PNG bytes for an agent key if available (extracting lazily on macOS/Windows).
pub fn get_dynamic_icon_bytes(key: &str) -> Option<Vec<u8>> {
    let norm = key.trim().to_lowercase();
    if norm.is_empty() || norm.contains('/') || norm.contains('\\') || norm.contains("..") {
        return None;
    }
    if let Some(cache_dir) = icon_cache_dir() {
        let p = cache_dir.join(format!("{}.png", norm));
        if p.is_file() {
            if let Ok(bytes) = fs::read(&p) {
                return Some(bytes);
            }
        }
    }
    let agents = get_discovered_agents_cached();
    if let Some(agent) = agents.iter().find(|a| a.key == norm) {
        if let Some(bundle_str) = &agent.app_bundle {
            if let Some(png_path) = ensure_app_icon_png(&norm, Path::new(bundle_str)) {
                return fs::read(png_path).ok();
            }
        }
    }
    None
}

fn load_custom_agents(home: &Path) -> Vec<DiscoveredAgent> {
    let cfg_path = home.join(".xiaoju-desk").join("custom_agents.json");
    let Ok(raw) = fs::read_to_string(&cfg_path) else {
        return Vec::new();
    };
    let Ok(specs) = serde_json::from_str::<Vec<CustomAgentSpec>>(&raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for sp in specs {
        let key = sp.key.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        let app_names_refs: Vec<&str> = sp.app_names.iter().map(|s| s.as_str()).collect();
        let win_exes_refs: Vec<&str> = sp.win_exes.iter().map(|s| s.as_str()).collect();
        let app_bundle = find_desktop_app_path(&app_names_refs, &win_exes_refs);
        #[cfg(target_os = "macos")]
        let bundle_id = app_bundle
            .as_ref()
            .and_then(|b| read_plist_string_value(&b.join("Contents/Info.plist"), "CFBundleIdentifier"));
        #[cfg(not(target_os = "macos"))]
        let bundle_id: Option<String> = None;

        let cli_path = sp.cli_bins.iter().find_map(|b| find_cli_binary(b));
        let exts: Vec<String> = if sp.exts.is_empty() {
            DEFAULT_ACTIVITY_EXTS.iter().map(|s| s.to_string()).collect()
        } else {
            sp.exts.clone()
        };
        let mut watch_paths = Vec::new();
        for d in &sp.watch_dirs {
            let expanded = if let Some(rest) = d.strip_prefix("~/") {
                home.join(rest)
            } else {
                PathBuf::from(d)
            };
            if expanded.is_dir() {
                watch_paths.push(WatchTarget {
                    path: expanded,
                    exts: exts.clone(),
                    depth: 4,
                });
            }
        }
        if app_bundle.is_none() && cli_path.is_none() && watch_paths.is_empty() {
            continue;
        }
        let has_icon = app_bundle
            .as_ref()
            .and_then(|p| ensure_app_icon_png(&key, p))
            .is_some();
        out.push(DiscoveredAgent {
            key,
            label: sp.label,
            category: "custom".into(),
            kind: if app_bundle.is_some() { "desktop" } else { "cli" }.into(),
            app_bundle: app_bundle.map(|p| p.display().to_string()),
            bundle_id,
            cli_path,
            watch_paths,
            notify_patterns: sp.notify_patterns,
            capabilities: vec!["heartbeat".into()],
            has_icon,
            source: "custom".into(),
        });
    }
    out
}

/// Scans the local machine for all known (domestic + global) and custom AI Agents (macOS + Windows).
pub fn discover_local_agents() -> Vec<DiscoveredAgent> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut results: Vec<DiscoveredAgent> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();

    for spec in BUILTIN_SPECS {
        let app_bundle = find_desktop_app_path(spec.mac_apps, spec.win_exes);
        let cli_path = spec.cli_bins.iter().find_map(|b| find_cli_binary(b));

        let mut watch_paths: Vec<WatchTarget> = Vec::new();
        let exts_vec: Vec<String> = spec.exts.iter().map(|s| s.to_string()).collect();

        for rel in spec.home_dirs {
            let p = home.join(rel);
            if p.is_dir() {
                watch_paths.push(WatchTarget {
                    path: p,
                    exts: exts_vec.clone(),
                    depth: spec.depth,
                });
            }
        }
        for ext_dir in find_ide_extension_storage_dirs(&home, spec.ide_ext_ids) {
            watch_paths.push(WatchTarget {
                path: ext_dir,
                exts: exts_vec.clone(),
                depth: spec.depth,
            });
        }

        let detected = app_bundle.is_some() || cli_path.is_some() || !watch_paths.is_empty();
        if !detected {
            continue;
        }

        #[cfg(target_os = "macos")]
        let bundle_id = app_bundle
            .as_ref()
            .and_then(|b| read_plist_string_value(&b.join("Contents/Info.plist"), "CFBundleIdentifier"));
        #[cfg(not(target_os = "macos"))]
        let bundle_id: Option<String> = None;

        let mut notify_patterns: Vec<String> = spec
            .notify_patterns
            .iter()
            .map(|s| s.to_lowercase())
            .collect();
        if let Some(ref bid) = bundle_id {
            let b_low = bid.to_lowercase();
            if !notify_patterns.contains(&b_low) {
                notify_patterns.push(b_low);
            }
        }

        let embedded = matches!(
            spec.key,
            "antigravity" | "codex" | "claude" | "gemini" | "doubao" | "cursor"
        );
        let has_icon = if embedded {
            true
        } else if let Some(ref bundle) = app_bundle {
            ensure_app_icon_png(spec.key, bundle).is_some()
        } else {
            false
        };

        seen_keys.insert(spec.key.to_string());
        results.push(DiscoveredAgent {
            key: spec.key.to_string(),
            label: spec.label.to_string(),
            category: spec.category.to_string(),
            kind: spec.kind.to_string(),
            app_bundle: app_bundle.map(|p| p.display().to_string()),
            bundle_id,
            cli_path,
            watch_paths,
            notify_patterns,
            capabilities: spec.capabilities.iter().map(|s| s.to_string()).collect(),
            has_icon,
            source: "builtin".into(),
        });
    }

    for custom in load_custom_agents(&home) {
        if seen_keys.insert(custom.key.clone()) {
            results.push(custom);
        }
    }

    results
}

/// Cached discovery (refreshes every 60 seconds so newly installed apps show up automatically).
pub fn get_discovered_agents_cached() -> Vec<DiscoveredAgent> {
    let now = crate::state::now_secs();
    if let Ok(guard) = cache_cell().read() {
        if now - guard.0 < 60.0 && !guard.1.is_empty() {
            return guard.1.clone();
        }
    }
    let fresh = discover_local_agents();
    if let Ok(mut guard) = cache_cell().write() {
        *guard = (now, fresh.clone());
    }
    fresh
}

/// Match a macOS NotificationCenter bundle_id against all discovered agents (beyond the 6 hardcoded ones).
#[allow(dead_code)]
pub fn match_discovered_notify_app(bundle_id: &str) -> Option<(String, String, String)> {
    let bid = bundle_id.trim().to_lowercase();
    if bid.is_empty() {
        return None;
    }
    let agents = get_discovered_agents_cached();
    for ag in agents {
        if ag
            .notify_patterns
            .iter()
            .any(|p| !p.is_empty() && bid.contains(p))
        {
            let summary = if ag.kind == "desktop" {
                "有新回复".to_string()
            } else {
                "任务完成".to_string()
            };
            return Some((ag.key, ag.label, summary));
        }
    }
    None
}

#[allow(dead_code)]
pub fn agent_label_map() -> HashMap<String, String> {
    get_discovered_agents_cached()
        .into_iter()
        .map(|a| (a.key, a.label))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_discover_local_agents_smoke() {
        let found = discover_local_agents();
        let keys: HashSet<&str> = found.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(keys.len(), found.len());
    }

    #[test]
    fn test_all_desktop_specs_have_windows_coverage() {
        for spec in BUILTIN_SPECS {
            if !spec.mac_apps.is_empty() {
                assert!(
                    !spec.win_exes.is_empty(),
                    "Agent `{}` has mac_apps but is missing win_exes for Windows compatibility",
                    spec.key
                );
            }
            let has_mac_lib = spec
                .home_dirs
                .iter()
                .any(|d| d.starts_with("Library/Application Support/") || d.starts_with("Library/Caches/"));
            if has_mac_lib {
                let has_win_appdata = spec
                    .home_dirs
                    .iter()
                    .any(|d| d.starts_with("AppData/Roaming/") || d.starts_with("AppData/Local/"));
                assert!(
                    has_win_appdata,
                    "Agent `{}` has macOS Library path but is missing Windows AppData path",
                    spec.key
                );
            }
        }
    }
}
