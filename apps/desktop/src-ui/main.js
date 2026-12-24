const invoke = window.__TAURI__?.core?.invoke;
let currentPreset = 'gemini';
let activeTab = 'overview';

const TTS_VOICE_PRESETS = {
  edge_tts: [
    { value: 'zh-CN-XiaoxiaoNeural', label: '晓晓（温暖自然 · 女声）' },
    { value: 'zh-CN-XiaoyiNeural', label: '晓伊（活泼亲切 · 女声）' },
    { value: 'zh-CN-YunxiNeural', label: '云希（阳光青年 · 男声）' },
    { value: 'zh-CN-YunjianNeural', label: '云健（沉稳播音 · 男声）' },
    { value: 'zh-CN-liaoning-XiaobeiNeural', label: '晓北（东北方言 · 女声）' },
    { value: 'zh-TW-HsiaoChenNeural', label: '曉臻（台湾国语 · 女声）' },
  ],
  macos_say: [
    { value: 'Tingting', label: 'Tingting（中文普通话）' },
    { value: 'Meijia', label: 'Meijia（台湾国语）' },
    { value: 'Sinji', label: 'Sinji（粤语）' },
    { value: 'Samantha', label: 'Samantha（English）' },
  ],
};

function populateTtsVoiceOptions(engine, selectedVoice) {
  const sel = document.getElementById('voice-tts-voice');
  if (!sel) return;
  const list = TTS_VOICE_PRESETS[engine] || TTS_VOICE_PRESETS.edge_tts;
  const opts = [...list];
  const cur = String(selectedVoice || '').trim();
  if (cur && !opts.some((o) => o.value === cur)) {
    opts.push({ value: cur, label: `${cur}（自定义）` });
  }
  sel.innerHTML = opts.map((o) => `<option value="${o.value}">${o.label}</option>`).join('');
  sel.value = cur && opts.some((o) => o.value === cur) ? cur : list[0].value;
}

function switchTab(tab) {
  activeTab = tab;
  document.querySelectorAll('.nav-item').forEach((el) => {
    el.classList.toggle('active', el.getAttribute('data-tab') === tab);
  });
  document.querySelectorAll('.panel').forEach((el) => {
    el.classList.toggle('active', el.getAttribute('data-panel') === tab);
  });
}

const OB_DISMISS_KEY = 'xiaoju_onboarding_dismissed_v1';
const OB_STEP1_KEY = 'xiaoju_onboarding_step1_done';
const obState = { step1: localStorage.getItem(OB_STEP1_KEY) === '1', step2: false, step3: false };

function renderOnboarding() {
  const card = document.getElementById('onboarding-card');
  if (!card) return;
  if (localStorage.getItem(OB_DISMISS_KEY) === '1') {
    card.style.display = 'none';
    return;
  }
  card.style.display = '';
  const mark = (id, done) => {
    const el = document.getElementById(id);
    if (!el) return;
    el.classList.toggle('done', !!done);
    const num = el.querySelector('.ob-num');
    if (num) num.textContent = done ? '✓' : id.slice(-1);
  };
  mark('ob-step-1', obState.step1);
  mark('ob-step-2', obState.step2);
  mark('ob-step-3', obState.step3);
  const d2 = document.getElementById('ob-step-2-desc');
  if (d2) d2.textContent = obState.step2 ? '已接入本机 Agent，可在副屏实时显示状态' : '一键关联 Claude / Codex / Cursor';
  const d3 = document.getElementById('ob-step-3-desc');
  if (d3) d3.textContent = obState.step3 ? '离线语音模型已就绪，喊唤醒词即可交互' : '本地唤醒词与离线识别，零云端延迟';
}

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
    case 'paused_external_mic': return '语音输入中，已暂停监听';
    case 'listening': return '正在听你说话…';
    case 'thinking': return '思考中…';
    case 'speaking': return '正在播报…';
    case 'followup_window': return `追问窗口（剩余 ${vs.followup_remaining_sec}s）`;
    case 'error': return '唤醒服务异常';
    default: return vs.models_ready ? '就绪' : '空闲';
  }
}

function applyDesktopThemeAccent(hex) {
  const norm = String(hex || '#29e3ff').trim().toLowerCase();
  const picker = document.getElementById('theme-color-picker');
  if (picker && /^#[0-9a-f]{6}$/.test(norm)) picker.value = norm;
  const lbl = document.getElementById('theme-hex-label');
  if (lbl) lbl.textContent = norm.toUpperCase();
  const dot = document.getElementById('picker-preview-dot');
  if (dot && /^#[0-9a-f]{6}$/.test(norm)) dot.style.background = norm;
  document.querySelectorAll('#theme-swatches .swatch').forEach((btn) => {
    btn.classList.toggle('active', (btn.getAttribute('data-color') || '').toLowerCase() === norm);
  });
  if (/^#[0-9a-f]{6}$/.test(norm)) {
    document.documentElement.style.setProperty('--theme-dot', norm);
  }
}

let themePushTimer = null;
function pushThemeColor(hex, persist = true) {
  applyDesktopThemeAccent(hex);
  if (!invoke) return;
  if (!persist) {
    clearTimeout(themePushTimer);
    themePushTimer = setTimeout(() => {
      invoke('save_theme_color', { color: hex, persist: false }).catch(() => {});
    }, 45);
    return;
  }
  invoke('save_theme_color', { color: hex, persist: true }).catch(() => {});
}

function initNavigation() {
  const nav = document.getElementById('sidebar-nav');
  if (!nav) return;
  nav.addEventListener('click', (ev) => {
    const btn = ev.target.closest('button[data-tab]');
    if (!btn) return;
    const tab = btn.getAttribute('data-tab');
    if (tab) switchTab(tab);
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
    const portBadge = document.getElementById('sidebar-port-badge');
    if (portBadge && s.port) {
      activeServerPort = s.port;
      portBadge.textContent = `运行中 · :${s.port}`;
    }

    const appsEl = document.getElementById('active-apps');
    if (s.active_apps && s.active_apps.length > 0) {
      appsEl.innerHTML = s.active_apps.map((a) => `<span class="chip agent-chip">${agentIconHtml(a, 'xs')}<span>${a}</span></span>`).join('');
      appsEl.classList.remove('muted');
    } else {
      appsEl.textContent = '当前空闲';
      appsEl.classList.add('muted');
    }

    const qEl = document.getElementById('quotas');
    const q = s.ai_quotas || {};
    const meterHtml = (label, pct) => {
      const val = Number(pct);
      const valid = Number.isFinite(val);
      const clamped = valid ? Math.max(0, Math.min(100, val)) : 0;
      const cls = !valid ? '' : clamped <= 15 ? 'low' : clamped <= 40 ? 'warn' : '';
      return `<span class="quota-meter">
        <span class="quota-label">${label}</span>
        <span class="quota-track"><span class="quota-fill ${cls}" style="width:${clamped}%"></span></span>
        <span class="quota-pct">${valid ? clamped + '%' : '--'}</span>
      </span>`;
    };
    const rows = [];
    if (q.codex) {
      rows.push(`<div class="cell"><span class="cell-label with-icon">${agentIconHtml('codex', 'sm')}<span>Codex</span></span><div class="quota-bars">${meterHtml('5H', q.codex.rem_5h)}${meterHtml('7D', q.codex.rem_7d)}</div></div>`);
    }
    if (q.claude) {
      rows.push(`<div class="cell"><span class="cell-label with-icon">${agentIconHtml('claude', 'sm')}<span>Claude</span></span><div class="quota-bars">${meterHtml('5H', q.claude.rem_5h)}</div></div>`);
    }
    if (q.antigravity) {
      rows.push(`<div class="cell"><span class="cell-label with-icon">${agentIconHtml('antigravity', 'sm')}<span>Antigravity</span></span><span class="cell-value muted">今日 ${q.antigravity.runs_today ?? 0} 次</span></div>`);
    }
    qEl.innerHTML = rows.length ? rows.join('') : '<div class="cell"><span class="muted">暂未检测到本机用量</span></div>';

    const mEl = document.getElementById('music-now');
    const eqEl = document.getElementById('music-eq');
    const m = s.music || {};
    if (m.title && m.state !== 'stopped') {
      const tag = m.state === 'playing' ? '▶' : '⏸';
      mEl.textContent = `${tag} ${m.title}${m.artist ? ' — ' + m.artist : ''}`;
      mEl.classList.remove('muted');
      if (eqEl) eqEl.classList.toggle('playing', m.state === 'playing');
    } else {
      mEl.textContent = '未在播放';
      mEl.classList.add('muted');
      if (eqEl) eqEl.classList.remove('playing');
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
    const voicePill = document.getElementById('overview-voice-pill');
    if (s.voice_state) {
      const vs = s.voice_state;
      const readyTag = vs.models_ready ? '离线模型就绪' : '仅指令模拟（未下载模型）';
      const wakeWord = document.getElementById('voice-wake-word')?.value?.trim() || '小橘';
      const statusText = formatVoiceStatus(vs, wakeWord);
      if (vsEl) {
        vsEl.innerHTML = `<div style="display:flex;justify-content:space-between;gap:8px;"><span class="row-title">状态：${statusText}</span><span class="muted" style="font-size:11px;">${readyTag}</span></div>` +
          (vs.last_reply ? `<div class="row-desc">${vs.status === 'error' ? vs.last_reply : '最近回复：' + vs.last_reply}</div>` : '');
      }
      if (voicePill) {
        const dotCls = (vs.status === 'error' || vs.status === 'paused_external_mic') ? '' : (vs.status === 'listening_kws' ? 'ok' : 'accent');
        voicePill.innerHTML = `<span class="dot ${dotCls}"></span><span>${statusText}</span>`;
      }
      obState.step3 = !!vs.models_ready;
      renderOnboarding();
    }
  } catch (e) {
    console.error(e);
  }
}

async function refreshHooks() {
  if (!invoke) return;
  try {
    const list = await invoke('get_hook_statuses');
    obState.step2 = Array.isArray(list) && list.some((it) => it.mode === 'hook' || it.mode === 'passive');
    renderOnboarding();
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
    const portInput = document.getElementById('server-port');
    if (portInput) portInput.value = cfg?.server_port || 8089;
    applyDesktopThemeAccent(cfg?.theme_color || '#29e3ff');
    const telEl = document.getElementById('telemetry-enabled');
    if (telEl && cfg?.telemetry) {
      telEl.checked = cfg.telemetry.enabled !== false;
    }
    renderMcpServers(cfg?.mcp_servers || []);
    if (cfg?.sensing) {
      const s = cfg.sensing;
      const setChk = (id, v) => { const el = document.getElementById(id); if (el) el.checked = v !== false; };
      setChk('sensing-media-stage', s.media_stage);
      setChk('sensing-foreground-props', s.foreground_props);
      setChk('sensing-power-net', s.power_net);
      setChk('sensing-peripherals', s.peripherals);
      setChk('sensing-oled-pixel-shift', s.oled_pixel_shift);
      setChk('sensing-oled-night-dim', s.oled_night_dim);
    }
    const playerEl = document.getElementById('select-music-player');
    if (playerEl) {
      const pVal = cfg?.preferred_music_player || 'auto';
      playerEl.value = ['auto', 'metrolist', 'apple_music', 'youtube_music'].includes(pVal) ? pVal : 'auto';
    }
    try {
      const autoOn = await invoke('get_autostart_enabled');
      const autoEl = document.getElementById('chk-autostart');
      if (autoEl) autoEl.checked = !!autoOn;
    } catch (_) {}
    if (cfg?.voice) {
      document.getElementById('voice-wake-word').value = cfg.voice.wake_word || '小橘';
      const eng = cfg.voice.tts_engine || 'edge_tts';
      const engEl = document.getElementById('voice-tts-engine');
      if (engEl) engEl.value = eng;
      populateTtsVoiceOptions(eng, cfg.voice.tts_voice || (eng === 'edge_tts' ? 'zh-CN-XiaoxiaoNeural' : 'Tingting'));
      document.getElementById('voice-cn-mirror').checked = cfg.voice.use_cn_mirror !== false;
    } else {
      populateTtsVoiceOptions('edge_tts', 'zh-CN-XiaoxiaoNeural');
    }
  } catch (e) {
    console.error(e);
  }
}

document.getElementById('theme-swatches')?.addEventListener('click', (ev) => {
  const btn = ev.target.closest('button[data-color]');
  if (!btn) return;
  pushThemeColor(btn.getAttribute('data-color'), true);
});

const themePickerEl = document.getElementById('theme-color-picker');
themePickerEl?.addEventListener('input', (ev) => {
  pushThemeColor(ev.target.value, false);
});
themePickerEl?.addEventListener('change', (ev) => {
  pushThemeColor(ev.target.value, true);
});

async function autoSavePort() {
  if (!invoke) return;
  const toast = document.getElementById('port-toast');
  const raw = Number(document.getElementById('server-port')?.value);
  if (!Number.isInteger(raw) || raw < 1024 || raw > 65535) {
    if (toast) toast.textContent = '端口需在 1024 ~ 65535 之间';
    return;
  }
  try {
    await invoke('save_server_port', { port: raw });
    if (toast) toast.textContent = `已保存为 ${raw}（重启生效）`;
  } catch (err) {
    if (toast) toast.textContent = `保存失败：${err}`;
  }
}

const serverPortEl = document.getElementById('server-port');
serverPortEl?.addEventListener('change', autoSavePort);
serverPortEl?.addEventListener('keydown', (ev) => {
  if (ev.key === 'Enter') {
    serverPortEl.blur();
    autoSavePort();
  }
});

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

async function autoSaveVoiceConfig() {
  if (!invoke) return;
  const toast = document.getElementById('voice-cfg-toast');
  try {
    const ttsEngine = document.getElementById('voice-tts-engine')?.value || 'edge_tts';
    const defaultVoice = ttsEngine === 'edge_tts' ? 'zh-CN-XiaoxiaoNeural' : 'Tingting';
    const voice = {
      enabled: true,
      wake_word: document.getElementById('voice-wake-word').value.trim() || '小橘',
      tts_engine: ttsEngine,
      tts_voice: document.getElementById('voice-tts-voice').value.trim() || defaultVoice,
      followup_window_sec: 6,
      use_cn_mirror: document.getElementById('voice-cn-mirror').checked,
      custom_mirror_base: '',
    };
    await invoke('save_voice_config', { voice });
    if (toast) toast.textContent = '';
    setTimeout(refreshSummary, 800);
  } catch (err) {
    if (toast) toast.textContent = String(err);
  }
}

document.getElementById('voice-tts-engine')?.addEventListener('change', (ev) => {
  const eng = ev.target.value || 'edge_tts';
  const defaultVoice = eng === 'edge_tts' ? 'zh-CN-XiaoxiaoNeural' : 'Tingting';
  populateTtsVoiceOptions(eng, defaultVoice);
  autoSaveVoiceConfig();
});

['voice-wake-word', 'voice-tts-voice', 'voice-cn-mirror'].forEach((id) => {
  const el = document.getElementById(id);
  el?.addEventListener('change', autoSaveVoiceConfig);
  if (el?.tagName === 'INPUT' && el.type === 'text') {
    el.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter') {
        el.blur();
        autoSaveVoiceConfig();
      }
    });
  }
});

document.getElementById('btn-preview-tts')?.addEventListener('click', async (ev) => {
  if (!invoke) return;
  const btn = ev.currentTarget;
  const engine = document.getElementById('voice-tts-engine')?.value || 'edge_tts';
  const voice = document.getElementById('voice-tts-voice')?.value || 'zh-CN-XiaoxiaoNeural';
  const wakeWord = document.getElementById('voice-wake-word')?.value?.trim() || '小橘';
  const orig = btn.textContent;
  btn.disabled = true;
  btn.textContent = '播报中…';
  try {
    await invoke('preview_tts_voice', {
      engine,
      voice,
      text: `你好呀，我是${wakeWord}，随时为你待命。`,
    });
  } catch (err) {
    const toast = document.getElementById('voice-cfg-toast');
    if (toast) toast.textContent = `试听失败：${err}`;
  } finally {
    btn.disabled = false;
    btn.textContent = orig;
  }
});

async function autoSaveSensingConfig() {
  if (!invoke) return;
  const toast = document.getElementById('sensing-toast');
  const sensing = {
    media_stage: document.getElementById('sensing-media-stage')?.checked !== false,
    foreground_props: document.getElementById('sensing-foreground-props')?.checked !== false,
    power_net: document.getElementById('sensing-power-net')?.checked !== false,
    peripherals: document.getElementById('sensing-peripherals')?.checked !== false,
    oled_pixel_shift: document.getElementById('sensing-oled-pixel-shift')?.checked !== false,
    oled_night_dim: document.getElementById('sensing-oled-night-dim')?.checked !== false,
  };
  try {
    await invoke('save_sensing_config', { sensing });
    if (toast) {
      toast.textContent = '';
      toast.className = 'footnote';
    }
  } catch (err) {
    if (toast) {
      toast.textContent = `保存失败：${err}`;
      toast.className = 'footnote text-err';
    }
  }
}

[
  'sensing-media-stage',
  'sensing-foreground-props',
  'sensing-power-net',
  'sensing-peripherals',
  'sensing-oled-pixel-shift',
  'sensing-oled-night-dim',
].forEach((id) => {
  document.getElementById(id)?.addEventListener('change', autoSaveSensingConfig);
});

document.getElementById('chk-autostart')?.addEventListener('change', async (ev) => {
  const el = ev.target;
  const toast = document.getElementById('sensing-toast');
  try {
    const res = await invoke('set_autostart_enabled', { enabled: !!el.checked });
    el.checked = !!res;
    if (toast) {
      toast.textContent = '';
      toast.className = 'footnote';
    }
  } catch (err) {
    el.checked = !el.checked;
    if (toast) {
      toast.textContent = `开机自启设置失败：${err}`;
      toast.className = 'footnote text-err';
    }
  }
});

document.getElementById('select-music-player')?.addEventListener('change', async (ev) => {
  const toast = document.getElementById('sensing-toast');
  try {
    await invoke('save_preferred_music_player', { player: ev.target.value || 'auto' });
    if (toast) {
      toast.textContent = '';
      toast.className = 'footnote';
    }
  } catch (err) {
    if (toast) {
      toast.textContent = `保存失败：${err}`;
      toast.className = 'footnote text-err';
    }
  }
});

document.getElementById('btn-dismiss-onboarding')?.addEventListener('click', () => {
  localStorage.setItem(OB_DISMISS_KEY, '1');
  renderOnboarding();
});
document.getElementById('ob-act-mini')?.addEventListener('click', () => {
  obState.step1 = true;
  localStorage.setItem(OB_STEP1_KEY, '1');
  renderOnboarding();
  invoke?.('open_mini_oled_window');
});
document.getElementById('ob-act-agents')?.addEventListener('click', () => switchTab('agents'));
document.getElementById('ob-act-voice')?.addEventListener('click', () => switchTab('voice'));

let micPollBusy = false;
async function pollMicLevel() {
  if (!invoke || activeTab !== 'voice' || micPollBusy) return;
  micPollBusy = true;
  try {
    const lvl = Number(await invoke('get_mic_level')) || 0;
    const pct = Math.max(0, Math.min(100, Math.round(lvl * 100)));
    const fill = document.getElementById('mic-meter-fill');
    const lbl = document.getElementById('mic-meter-label');
    if (fill) {
      fill.style.width = `${pct}%`;
      fill.classList.toggle('hot', pct >= 65);
    }
    if (lbl) {
      lbl.textContent = pct >= 12 ? `收音中 ${pct}%` : '静音';
      lbl.classList.toggle('muted', pct < 12);
    }
  } catch (_) {
  } finally {
    micPollBusy = false;
  }
}
setInterval(pollMicLevel, 160);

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
    obState.step1 = true;
    localStorage.setItem(OB_STEP1_KEY, '1');
    renderOnboarding();
  } catch (_) {}
});

document.getElementById('btn-copy-mcp')?.addEventListener('click', async (ev) => {
  const txt = document.getElementById('mcp-url').textContent;
  try {
    await navigator.clipboard.writeText(txt);
    flashButtonText(ev.currentTarget, '已复制');
  } catch (_) {}
});

document.getElementById('btn-mini')?.addEventListener('click', () => {
  obState.step1 = true;
  localStorage.setItem(OB_STEP1_KEY, '1');
  renderOnboarding();
  invoke?.('open_mini_oled_window');
});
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

function renderUpdateResult(res) {
  const txt = document.getElementById('update-status-text');
  const link = document.getElementById('update-download-link');
  if (!txt || !res) return;
  if (res.error) {
    txt.textContent = `当前 v${res.current_ver || '0.1.0'} · ${res.error}`;
    if (link) link.style.display = 'none';
    return;
  }
  if (res.has_update) {
    txt.textContent = `发现新版本 v${res.latest_ver}（当前 v${res.current_ver}）`;
    if (link && (res.download_url || res.release_url)) {
      link.href = res.download_url || res.release_url;
      link.style.display = '';
    }
  } else {
    txt.textContent = `已是最新版本 v${res.current_ver || '0.1.0'}`;
    if (link) link.style.display = 'none';
  }
}

document.getElementById('telemetry-enabled')?.addEventListener('change', async (ev) => {
  if (!invoke) return;
  try {
    await invoke('save_telemetry_enabled', { enabled: !!ev.target.checked });
  } catch (_) {}
});

document.getElementById('btn-check-update')?.addEventListener('click', async (ev) => {
  if (!invoke) return;
  const btn = ev.currentTarget;
  const txt = document.getElementById('update-status-text');
  btn.disabled = true;
  if (txt) txt.textContent = '正在检查更新…';
  try {
    const res = await invoke('check_for_updates');
    renderUpdateResult(res);
  } catch (err) {
    if (txt) txt.textContent = `检查失败：${String(err)}`;
  } finally {
    btn.disabled = false;
  }
});

let activeServerPort = 8089;

async function refreshPomodoro() {
  const el = document.getElementById('pomo-status');
  if (!el) return;
  try {
    const r = await fetch(`http://127.0.0.1:${activeServerPort}/api/pomodoro`, { cache: 'no-store' });
    const p = await r.json();
    if (p && p.active && p.ends_at) {
      const rem = Math.max(0, Math.round(p.ends_at - Date.now() / 1000));
      const mm = String(Math.floor(rem / 60)).padStart(2, '0');
      const ss = String(rem % 60).padStart(2, '0');
      el.textContent = `🍅 ${p.label || '专注'} · ${mm}:${ss}`;
      el.classList.remove('muted');
    } else {
      el.textContent = '未开启';
      el.classList.add('muted');
    }
  } catch (_) {}
}

document.querySelectorAll('button[data-pomo-min]').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const mins = parseInt(btn.getAttribute('data-pomo-min') || '25', 10);
    try {
      await fetch(`http://127.0.0.1:${activeServerPort}/api/pomodoro`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ action: 'start', minutes: mins, label: '专注' }),
      });
      refreshPomodoro();
    } catch (_) {}
  });
});

document.querySelector('button[data-pomo-stop]')?.addEventListener('click', async () => {
  try {
    await fetch(`http://127.0.0.1:${activeServerPort}/api/pomodoro`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action: 'stop' }),
    });
    refreshPomodoro();
  } catch (_) {}
});

initNavigation();
renderOnboarding();
loadAppConfig();
invoke?.('get_update_status').then((r) => { if (r) renderUpdateResult(r); }).catch(() => {});
refreshSummary();
refreshPomodoro();
refreshHooks();
refreshVoiceModels();
setInterval(() => {
  refreshSummary();
  refreshPomodoro();
  refreshVoiceModels();
}, 2000);
