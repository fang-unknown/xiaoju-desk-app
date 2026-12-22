const invoke = window.__TAURI__?.core?.invoke;
let currentPreset = 'gemini';

// 左侧导航切换
function initNavigation() {
  const nav = document.getElementById('sidebar-nav');
  if (!nav) return;
  nav.addEventListener('click', (ev) => {
    const btn = ev.target.closest('button[data-tab]');
    if (!btn) return;
    const tab = btn.getAttribute('data-tab');
    document.querySelectorAll('.nav-item').forEach((el) => {
      el.classList.toggle('active', el.getAttribute('data-tab') === tab);
    });
    document.querySelectorAll('.panel').forEach((el) => {
      el.classList.toggle('active', el.getAttribute('data-panel') === tab);
    });
  });
}

// 浅色 / 深色主题切换（默认浅色）
function initTheme() {
  const root = document.documentElement;
  const btn = document.getElementById('btn-theme');
  const saved = localStorage.getItem('xiaoju_console_theme') || 'light';
  const apply = (mode) => {
    if (mode === 'dark') {
      root.setAttribute('data-theme', 'dark');
      if (btn) btn.textContent = '切换浅色外观';
    } else {
      root.removeAttribute('data-theme');
      if (btn) btn.textContent = '切换深色外观';
    }
    localStorage.setItem('xiaoju_console_theme', mode);
  };
  apply(saved);
  btn?.addEventListener('click', () => {
    const next = root.getAttribute('data-theme') === 'dark' ? 'light' : 'dark';
    apply(next);
  });
}

function flashButtonText(btn, text) {
  if (!btn) return;
  const orig = btn.textContent;
  btn.textContent = text;
  setTimeout(() => {
    btn.textContent = orig;
  }, 1200);
}

async function refreshSummary() {
  if (!invoke) return;
  try {
    const s = await invoke('get_desktop_summary');
    document.getElementById('lan-url').textContent = s.lan_url;
    document.getElementById('mcp-url').textContent = s.mcp_endpoint || '--';
    document.getElementById('qr-box').innerHTML = s.qr_svg;

    const appsEl = document.getElementById('active-apps');
    if (s.active_apps && s.active_apps.length > 0) {
      appsEl.innerHTML = s.active_apps.map((a) => `<span class="chip">${a}</span>`).join('');
    } else {
      appsEl.textContent = '当前无活跃 Agent';
    }

    const qEl = document.getElementById('quotas');
    const q = s.ai_quotas || {};
    const rows = [];
    if (q.codex) {
      rows.push(`<div class="q-row"><span>Codex</span><span>5H 剩 ${q.codex.rem_5h ?? '--'}% · 7D 剩 ${q.codex.rem_7d ?? '--'}%</span></div>`);
    }
    if (q.claude) {
      rows.push(`<div class="q-row"><span>Claude</span><span>5H 剩 ${q.claude.rem_5h ?? '--'}%</span></div>`);
    }
    if (q.antigravity) {
      rows.push(`<div class="q-row"><span>Antigravity</span><span>今日 ${q.antigravity.runs_today ?? 0} 次</span></div>`);
    }
    qEl.innerHTML = rows.length ? rows.join('') : '<div class="q-row"><span class="muted">暂未检测到本机用量</span><span class="muted">--</span></div>';

    const mEl = document.getElementById('music-now');
    const m = s.music || {};
    if (m.title && m.state !== 'stopped') {
      const tag = m.state === 'playing' ? '▶' : '⏸';
      mEl.textContent = `${tag} ${m.title}${m.artist ? ' - ' + m.artist : ''}`;
    } else {
      mEl.textContent = '未在播放';
    }

    const ltEl = document.getElementById('last-task-box');
    if (ltEl) {
      const lt = s.last_task;
      if (lt && lt.summary) {
        const badge = lt.ok ? '✅' : '⚠️';
        const sidTag = lt.session_id ? ` · 会话 ${lt.session_id.slice(0, 8)}` : '';
        ltEl.innerHTML = `<div class="item-title">${badge} ${lt.summary}</div><div class="item-sub">${lt.agent}${sidTag} · ${lt.workdir}</div>`;
      } else {
        ltEl.innerHTML = '<span class="muted">暂无最近后台任务</span>';
      }
    }

    const vsEl = document.getElementById('voice-state-box');
    if (vsEl && s.voice_state) {
      const vs = s.voice_state;
      const readyTag = vs.models_ready ? '离线模型就绪' : '未下载离线模型（可用指令模拟）';
      const statusText = vs.status === 'followup_window'
        ? `播后追问窗（剩余 ${vs.followup_remaining_sec}s）`
        : vs.status;
      vsEl.innerHTML = `<div style="display:flex;justify-content:space-between;gap:8px;"><span class="item-title">状态：${statusText}</span><span class="text-accent" style="font-size:11px;">${readyTag}</span></div>` +
        (vs.last_reply ? `<div class="item-sub">最近回复：${vs.last_reply}</div>` : '');
    }
  } catch (e) {
    console.error(e);
  }
}

async function refreshHooks() {
  if (!invoke) return;
  try {
    const list = await invoke('get_hook_statuses');
    const el = document.getElementById('hooks-list');
    el.innerHTML = list.map((item) => {
      const actionBtn = item.tool === 'antigravity'
        ? '<span class="text-ok" style="font-size:12px;font-weight:600;">自动监听</span>'
        : (item.installed
          ? `<button class="btn" data-hook-action="uninstall" data-tool="${item.tool}">还原</button>`
          : `<button class="btn primary" data-hook-action="install" data-tool="${item.tool}">一键接入</button>`);
      return `<div class="q-row">
        <div>
          <div class="item-title">${item.label}</div>
          <div class="item-sub">${item.detail}</div>
        </div>
        ${actionBtn}
      </div>`;
    }).join('');
  } catch (e) {
    console.error(e);
  }
}

async function refreshVoiceModels() {
  if (!invoke) return;
  try {
    const list = await invoke('get_voice_models');
    const el = document.getElementById('voice-models-list');
    if (!el) return;
    el.innerHTML = list.map((m) => {
      let btn = '';
      if (m.downloading) {
        btn = `<span class="text-accent" style="font-size:12px;font-weight:600;">下载中 ${m.progress_pct}%</span>`;
      } else if (m.installed) {
        btn = `<button class="btn" data-voice-action="delete" data-model-id="${m.id}">清理</button>`;
      } else {
        btn = `<button class="btn primary" data-voice-action="download" data-model-id="${m.id}">下载 (${m.size_mb}MB)</button>`;
      }
      const errHtml = m.error ? `<div class="item-sub text-err">${m.error}</div>` : '';
      return `<div class="q-row">
        <div>
          <div class="item-title">${m.name}</div>
          <div class="item-sub">${m.installed ? '已就绪' : '未安装'} · ${m.kind.toUpperCase()}</div>
          ${errHtml}
        </div>
        ${btn}
      </div>`;
    }).join('');
  } catch (e) {
    console.error(e);
  }
}

function renderMcpServers(list) {
  const el = document.getElementById('mcp-servers-list');
  if (!el) return;
  if (!list || list.length === 0) {
    el.innerHTML = '<div class="q-row"><span class="muted">暂未导入外部 MCP Server</span><span class="muted">0</span></div>';
    return;
  }
  el.innerHTML = list.map((s) => {
    const detail = s.transport === 'http'
      ? (s.url || '')
      : `${s.command || ''} ${(s.args || []).join(' ')}`.trim();
    return `<div class="q-row col">
      <div style="display:flex;justify-content:space-between;width:100%;">
        <span class="item-title">${s.name}</span>
        <span class="text-accent" style="font-weight:600;">${s.transport}</span>
      </div>
      <div class="item-sub">${detail}</div>
    </div>`;
  }).join('');
}

async function loadAppConfig() {
  if (!invoke) return;
  try {
    const cfg = await invoke('get_app_config');
    if (cfg?.llm) {
      currentPreset = cfg.llm.preset || 'gemini';
      document.getElementById('llm-base-url').value = cfg.llm.base_url || '';
      document.getElementById('llm-model').value = cfg.llm.model || '';
      document.getElementById('llm-api-key').value = cfg.llm.api_key || '';
    }
    document.getElementById('workspace-root').value = cfg?.workspace_root || '';
    renderMcpServers(cfg?.mcp_servers || []);
    if (cfg?.voice) {
      document.getElementById('voice-wake-word').value = cfg.voice.wake_word || '小橘';
      document.getElementById('voice-tts-voice').value = cfg.voice.tts_voice || 'Tingting';
      document.getElementById('voice-cn-mirror').checked = cfg.voice.use_cn_mirror !== false;
    }
  } catch (e) {
    console.error(e);
  }
}

document.getElementById('hooks-list')?.addEventListener('click', async (ev) => {
  const btn = ev.target.closest('button[data-hook-action]');
  if (!btn || !invoke) return;
  const action = btn.getAttribute('data-hook-action');
  const tool = btn.getAttribute('data-tool');
  const toast = document.getElementById('hook-toast');
  try {
    const msg = await invoke(action === 'install' ? 'install_tool_hook' : 'uninstall_tool_hook', { tool });
    toast.textContent = msg;
    refreshHooks();
  } catch (err) {
    toast.textContent = String(err);
  }
});

document.getElementById('voice-models-list')?.addEventListener('click', async (ev) => {
  const btn = ev.target.closest('button[data-voice-action]');
  if (!btn || !invoke) return;
  const action = btn.getAttribute('data-voice-action');
  const modelId = btn.getAttribute('data-model-id');
  const useCnMirror = document.getElementById('voice-cn-mirror')?.checked ?? true;
  const toast = document.getElementById('voice-model-toast');
  try {
    if (action === 'download') {
      await invoke('download_voice_model', { modelId, useCnMirror });
      toast.textContent = `已启动 ${modelId} 双源按需下载…`;
    } else {
      const msg = await invoke('delete_voice_model', { modelId });
      toast.textContent = msg;
    }
    refreshVoiceModels();
  } catch (err) {
    toast.textContent = String(err);
  }
});

document.getElementById('btn-save-voice')?.addEventListener('click', async () => {
  if (!invoke) return;
  const toast = document.getElementById('voice-cfg-toast');
  try {
    const voice = {
      enabled: true,
      wake_word: document.getElementById('voice-wake-word').value.trim() || '小橘',
      tts_engine: 'macos_say',
      tts_voice: document.getElementById('voice-tts-voice').value.trim() || 'Tingting',
      followup_window_sec: 6,
      use_cn_mirror: document.getElementById('voice-cn-mirror').checked,
      custom_mirror_base: '',
    };
    await invoke('save_voice_config', { voice });
    toast.textContent = '语音设置已保存';
  } catch (err) {
    toast.textContent = String(err);
  }
});

document.getElementById('btn-voice-sim')?.addEventListener('click', async () => {
  if (!invoke) return;
  const input = document.getElementById('voice-sim-input');
  const text = input.value.trim();
  if (!text) return;
  try {
    await invoke('simulate_voice_utterance', { text, speak: false });
    input.value = '';
    refreshSummary();
  } catch (err) {
    console.error(err);
  }
});

document.querySelectorAll('button[data-music-cmd]').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const action = btn.getAttribute('data-music-cmd');
    if (action) {
      await invoke?.('music_control', { action });
      setTimeout(refreshSummary, 350);
    }
  });
});

document.querySelectorAll('button[data-preset]').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const preset = btn.getAttribute('data-preset');
    if (!preset || !invoke) return;
    try {
      const llm = await invoke('apply_llm_preset_cmd', { preset });
      currentPreset = llm.preset;
      document.getElementById('llm-base-url').value = llm.base_url || '';
      document.getElementById('llm-model').value = llm.model || '';
      document.getElementById('llm-toast').textContent = `已切换至 ${preset} 预设`;
    } catch (err) {
      document.getElementById('llm-toast').textContent = String(err);
    }
  });
});

document.getElementById('btn-save-llm')?.addEventListener('click', async () => {
  if (!invoke) return;
  const toast = document.getElementById('llm-toast');
  try {
    const llm = {
      preset: currentPreset,
      base_url: document.getElementById('llm-base-url').value.trim(),
      model: document.getElementById('llm-model').value.trim(),
      api_key: document.getElementById('llm-api-key').value.trim(),
    };
    const workspaceRoot = document.getElementById('workspace-root').value.trim();
    await invoke('save_llm_config', { llm, workspaceRoot });
    toast.textContent = '配置已保存到 ~/.xiaoju-desk/config.json';
  } catch (err) {
    toast.textContent = String(err);
  }
});

document.getElementById('btn-import-mcp')?.addEventListener('click', async () => {
  if (!invoke) return;
  const rawJson = document.getElementById('mcp-json-input').value.trim();
  const toast = document.getElementById('mcp-toast');
  if (!rawJson) {
    toast.textContent = '请先粘贴 mcp.json 内容';
    return;
  }
  try {
    const list = await invoke('import_mcp_servers', { rawJson });
    renderMcpServers(list);
    toast.textContent = `导入成功，共 ${list.length} 个 MCP Server`;
  } catch (err) {
    toast.textContent = String(err);
  }
});

document.getElementById('btn-dispatch')?.addEventListener('click', async () => {
  if (!invoke) return;
  const agent = document.getElementById('dispatch-agent').value;
  const promptEl = document.getElementById('dispatch-prompt');
  const prompt = promptEl.value.trim();
  const ltEl = document.getElementById('last-task-box');
  if (!prompt) return;
  try {
    await invoke('dispatch_agent_task', { agent, prompt, workdir: null });
    promptEl.value = '';
    ltEl.innerHTML = `<span class="text-accent">已派发给 ${agent} 后台执行中…</span>`;
    setTimeout(refreshSummary, 500);
  } catch (err) {
    ltEl.innerHTML = `<span class="text-err">${String(err)}</span>`;
  }
});

document.getElementById('btn-followup')?.addEventListener('click', async () => {
  if (!invoke) return;
  const promptEl = document.getElementById('dispatch-prompt');
  const prompt = promptEl.value.trim();
  const ltEl = document.getElementById('last-task-box');
  if (!prompt) return;
  try {
    await invoke('followup_agent_task', { prompt });
    promptEl.value = '';
    ltEl.innerHTML = '<span class="text-accent">已续接原会话执行追问…</span>';
    setTimeout(refreshSummary, 500);
  } catch (err) {
    ltEl.innerHTML = `<span class="text-err">${String(err)}</span>`;
  }
});

document.getElementById('btn-copy')?.addEventListener('click', async (ev) => {
  const txt = document.getElementById('lan-url').textContent;
  try {
    await navigator.clipboard.writeText(txt);
    flashButtonText(ev.currentTarget, '已复制');
  } catch (_) {}
});

document.getElementById('btn-copy-mcp')?.addEventListener('click', async (ev) => {
  const txt = document.getElementById('mcp-url').textContent;
  try {
    await navigator.clipboard.writeText(txt);
    flashButtonText(ev.currentTarget, '已复制');
  } catch (_) {}
});

document.getElementById('btn-mini')?.addEventListener('click', () => invoke?.('open_mini_oled_window'));
document.getElementById('btn-test-vr')?.addEventListener('click', async () => {
  await invoke?.('test_vr_icons');
  refreshSummary();
});
document.getElementById('btn-test-approval')?.addEventListener('click', async () => {
  await invoke?.('test_approval_popup');
  refreshSummary();
});
document.getElementById('btn-test-clear')?.addEventListener('click', async () => {
  await invoke?.('clear_test_state');
  refreshSummary();
});

initNavigation();
initTheme();
loadAppConfig();
refreshSummary();
refreshHooks();
refreshVoiceModels();
setInterval(() => {
  refreshSummary();
  refreshVoiceModels();
}, 2000);
