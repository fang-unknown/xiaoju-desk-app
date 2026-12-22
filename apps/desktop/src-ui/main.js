const invoke = window.__TAURI__?.core?.invoke;
let currentPreset = 'gemini';

const AGENT_ICONS = {
  antigravity: { src: 'icons/antigravity.png', cls: 'is-antigravity' },
  agy: { src: 'icons/antigravity.png', cls: 'is-antigravity' },
  claude: { src: 'icons/claude.png', cls: '' },
  codex: { src: 'icons/codex.png', cls: '' },
  cursor: { src: 'icons/cursor.png', cls: '' },
  doubao: { src: 'icons/doubao.png', cls: '' },
  gemini: { src: 'icons/gemini.png', cls: 'is-gemini' },
};

function agentIconHtml(name, size = 'md') {
  const key = String(name || '').toLowerCase().trim();
  const meta = AGENT_ICONS[key] || Object.entries(AGENT_ICONS).find(([k]) => key.includes(k))?.[1];
  if (!meta) return '';
  return `<span class="agent-icon ${size} ${meta.cls}"><img src="${meta.src}" alt="${name}" /></span>`;
}

function formatVoiceStatus(vs, wakeWord) {
  const wakeLbl = wakeWord || '小橘';
  switch (vs.status) {
    case 'listening_kws': return `麦克风待命（喊「${wakeLbl}」唤醒）`;
    case 'listening': return '正在听你说话…';
    case 'thinking': return '思考中…';
    case 'speaking': return '正在播报…';
    case 'followup_window': return `追问窗口（剩余 ${vs.followup_remaining_sec}s）`;
    case 'error': return '唤醒服务异常';
    default: return vs.models_ready ? '就绪' : '空闲';
  }
}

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

function syncPresetHighlight(preset) {
  document.querySelectorAll('button[data-preset]').forEach((btn) => {
    btn.classList.toggle('active', btn.getAttribute('data-preset') === preset);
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
      appsEl.innerHTML = s.active_apps.map((a) => `<span class="chip agent-chip">${agentIconHtml(a, 'xs')}<span>${a}</span></span>`).join('');
    } else {
      appsEl.textContent = '无';
    }

    const qEl = document.getElementById('quotas');
    const q = s.ai_quotas || {};
    const rows = [];
    if (q.codex) {
      rows.push(`<div class="cell"><span class="cell-label with-icon">${agentIconHtml('codex', 'sm')}<span>Codex</span></span><span class="cell-value muted">5H 剩 ${q.codex.rem_5h ?? '--'}% · 7D 剩 ${q.codex.rem_7d ?? '--'}%</span></div>`);
    }
    if (q.claude) {
      rows.push(`<div class="cell"><span class="cell-label with-icon">${agentIconHtml('claude', 'sm')}<span>Claude</span></span><span class="cell-value muted">5H 剩 ${q.claude.rem_5h ?? '--'}%</span></div>`);
    }
    if (q.antigravity) {
      rows.push(`<div class="cell"><span class="cell-label with-icon">${agentIconHtml('antigravity', 'sm')}<span>Antigravity</span></span><span class="cell-value muted">今日 ${q.antigravity.runs_today ?? 0} 次</span></div>`);
    }
    qEl.innerHTML = rows.length ? rows.join('') : '<div class="cell"><span class="muted">暂未检测到本机用量</span></div>';

    const mEl = document.getElementById('music-now');
    const m = s.music || {};
    if (m.title && m.state !== 'stopped') {
      const tag = m.state === 'playing' ? '▶' : '⏸';
      mEl.textContent = `${tag} ${m.title}${m.artist ? ' — ' + m.artist : ''}`;
      mEl.classList.remove('muted');
    } else {
      mEl.textContent = '未在播放';
      mEl.classList.add('muted');
    }

    const ltEl = document.getElementById('last-task-box');
    if (ltEl) {
      const lt = s.last_task;
      if (lt && lt.summary) {
        const sidTag = lt.session_id ? ` · ${lt.session_id.slice(0, 8)}` : '';
        ltEl.innerHTML = `<div class="row-title">${lt.summary}</div><div class="row-desc">${lt.agent}${sidTag} · ${lt.workdir}</div>`;
      } else {
        ltEl.innerHTML = '<span class="muted">暂无最近任务</span>';
      }
    }

    const vsEl = document.getElementById('voice-state-box');
    if (vsEl && s.voice_state) {
      const vs = s.voice_state;
      const readyTag = vs.models_ready ? '离线模型就绪' : '仅指令模拟（未下载模型）';
      const wakeWord = document.getElementById('voice-wake-word')?.value?.trim() || '小橘';
      const statusText = formatVoiceStatus(vs, wakeWord);
      vsEl.innerHTML = `<div style="display:flex;justify-content:space-between;gap:8px;"><span class="row-title">状态：${statusText}</span><span class="muted" style="font-size:11px;">${readyTag}</span></div>` +
        (vs.last_reply ? `<div class="row-desc">${vs.status === 'error' ? vs.last_reply : '最近回复：' + vs.last_reply}</div>` : '');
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
      let rightHtml = '';
      if (item.mode === 'passive') {
        rightHtml = '<span class="status-badge"><span class="dot ok"></span>监听中</span>';
      } else if (item.mode === 'hook') {
        rightHtml = `<div class="btn-row">
          <span class="status-badge"><span class="dot ok"></span>已接入</span>
          <button class="mac-btn" data-hook-action="uninstall" data-tool="${item.tool}">还原</button>
        </div>`;
      } else if (item.mode === 'uninstalled') {
        rightHtml = `<div class="btn-row">
          <span class="status-badge"><span class="dot"></span>未接入</span>
          <button class="mac-btn primary" data-hook-action="install" data-tool="${item.tool}">接入</button>
        </div>`;
      } else {
        rightHtml = '<span class="status-badge"><span class="dot"></span>未检测到</span>';
      }
      return `<div class="cell">
        <div class="agent-row-left">
          ${agentIconHtml(item.tool || item.label, 'md')}
          <div>
            <div class="row-title">${item.label}</div>
            <div class="row-desc">${item.detail}</div>
          </div>
        </div>
        ${rightHtml}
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
      let rightHtml = '';
      if (m.downloading) {
        rightHtml = `<span class="status-badge"><span class="dot accent"></span>下载中 ${m.progress_pct}%</span>`;
      } else if (m.installed) {
        rightHtml = `<div class="btn-row">
          <span class="status-badge"><span class="dot ok"></span>已就绪</span>
          <button class="mac-btn" data-voice-action="delete" data-model-id="${m.id}">清理</button>
        </div>`;
      } else {
        rightHtml = `<button class="mac-btn" data-voice-action="download" data-model-id="${m.id}">下载 (${m.size_mb} MB)</button>`;
      }
      const errHtml = m.error ? `<div class="row-desc text-err">${m.error}</div>` : '';
      return `<div class="cell">
        <div>
          <div class="row-title">${m.name}</div>
          <div class="row-desc">${m.kind.toUpperCase()}</div>
          ${errHtml}
        </div>
        ${rightHtml}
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
    el.innerHTML = '<div class="cell"><span class="muted">暂无外部服务</span></div>';
    return;
  }
  el.innerHTML = list.map((s) => {
    const detail = s.transport === 'http'
      ? (s.url || '')
      : `${s.command || ''} ${(s.args || []).join(' ')}`.trim();
    return `<div class="cell">
      <div style="min-width:0;">
        <div class="row-title">${s.name}</div>
        <div class="row-desc">${detail}</div>
      </div>
      <span class="chip">${s.transport}</span>
    </div>`;
  }).join('');
}

async function loadAppConfig() {
  if (!invoke) return;
  try {
    const cfg = await invoke('get_app_config');
    if (cfg?.llm) {
      currentPreset = cfg.llm.preset || 'gemini';
      syncPresetHighlight(currentPreset);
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
      toast.textContent = `已启动 ${modelId} 下载…`;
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
    toast.textContent = `已保存，正在监听「${voice.wake_word}」`;
    setTimeout(refreshSummary, 800);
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
      syncPresetHighlight(currentPreset);
      document.getElementById('llm-base-url').value = llm.base_url || '';
      document.getElementById('llm-model').value = llm.model || '';
      document.getElementById('llm-toast').textContent = `已切换至 ${preset}`;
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
    toast.textContent = '已保存到本机配置';
  } catch (err) {
    toast.textContent = String(err);
  }
});

document.getElementById('btn-import-mcp')?.addEventListener('click', async () => {
  if (!invoke) return;
  const rawJson = document.getElementById('mcp-json-input').value.trim();
  const toast = document.getElementById('mcp-toast');
  if (!rawJson) {
    toast.textContent = '请先粘贴 mcp.json';
    return;
  }
  try {
    const list = await invoke('import_mcp_servers', { rawJson });
    renderMcpServers(list);
    toast.textContent = `已导入 ${list.length} 个服务`;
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
    ltEl.innerHTML = `<span class="text-accent">已派发给 ${agent} 执行中…</span>`;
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
loadAppConfig();
refreshSummary();
refreshHooks();
refreshVoiceModels();
setInterval(() => {
  refreshSummary();
  refreshVoiceModels();
}, 2000);
