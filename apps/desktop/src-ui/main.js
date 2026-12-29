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
  windows_sapi: [
    { value: 'default', label: 'Windows 系统默认音色（离线）' },
  ],
};

function isWindowsPlatform() {
  return /Windows|Win32|Win64/i.test(navigator.userAgent || navigator.platform || '');
}

function populateTtsVoiceOptions(engine, selectedVoice) {
  const sel = document.getElementById('voice-tts-voice');
  if (!sel) return;
  const isWin = isWindowsPlatform();
  const sysPresets = isWin ? TTS_VOICE_PRESETS.windows_sapi : TTS_VOICE_PRESETS.macos_say;
  const targetEngine = engine === 'macos_say' ? 'macos_say' : 'edge_tts';
  const defaultSysVoice = isWin ? 'default' : 'Tingting';
  const targetVoice = String(selectedVoice || '').trim() || (targetEngine === 'edge_tts' ? 'zh-CN-XiaoxiaoNeural' : defaultSysVoice);
  const targetKey = (isWin && targetEngine === 'macos_say')
    ? 'macos_say::default'
    : `${targetEngine}::${targetVoice}`;

  const edgeHtml = TTS_VOICE_PRESETS.edge_tts
    .map((o) => `<option value="edge_tts::${o.value}">${o.label}</option>`)
    .join('');
  const sysHtml = sysPresets
    .map((o) => `<option value="macos_say::${o.value}">${o.label}</option>`)
    .join('');
  sel.innerHTML = `<optgroup label="微软高清在线音色（免费）">${edgeHtml}</optgroup><optgroup label="本机系统离线音色">${sysHtml}</optgroup>`;

  const hasExact = Array.from(sel.options).some((opt) => opt.value === targetKey);
  if (hasExact) {
    sel.value = targetKey;
  } else {
    sel.value = 'edge_tts::zh-CN-XiaoxiaoNeural';
  }
}

function syncVoiceSectionVisibility() {
  const asrMode = document.getElementById('voice-asr-mode')?.value || 'local';
  const localBox = document.getElementById('voice-asr-local-box');
  const onlineBox = document.getElementById('voice-asr-online-box');
  if (localBox) localBox.style.display = asrMode === 'local' ? 'block' : 'none';
  if (onlineBox) onlineBox.style.display = asrMode === 'online' ? 'block' : 'none';

  const reuseLlm = document.getElementById('voice-asr-reuse-llm')?.checked !== false;
  const credBox = document.getElementById('voice-asr-custom-cred');
  if (credBox) credBox.style.display = reuseLlm ? 'none' : 'block';

  const ttsMode = document.getElementById('voice-tts-mode')?.value || 'builtin';
  const builtinBox = document.getElementById('voice-tts-builtin-box');
  const customBox = document.getElementById('voice-tts-custom-box');
  if (builtinBox) builtinBox.style.display = ttsMode === 'builtin' ? 'block' : 'none';
  if (customBox) customBox.style.display = ttsMode === 'custom_api' ? 'block' : 'none';

  // Sync Voice-tab status summaries for ASR & Custom TTS models (configured in '模型' tab)
  const asrBase = reuseLlm
    ? (document.getElementById('llm-base-url')?.value?.trim() || '')
    : (document.getElementById('voice-asr-base-url')?.value?.trim() || '');
  const asrModel = document.getElementById('voice-asr-model')?.value?.trim() || '';
  const asrReady = Boolean(asrBase && asrModel);
  const asrDesc = document.getElementById('voice-asr-online-desc');
  const asrBtn = document.getElementById('btn-goto-asr-model');
  if (asrDesc && asrBtn) {
    if (asrReady) {
      asrDesc.textContent = `已配置 · ${asrModel}${reuseLlm ? '（复用推理模型接口）' : ''}`;
      asrDesc.classList.remove('text-err');
      asrBtn.textContent = '修改配置';
      asrBtn.classList.remove('primary');
    } else {
      asrDesc.textContent = '尚未配置：请先前往「模型」页面填写在线听写模型名';
      asrDesc.classList.add('text-err');
      asrBtn.textContent = '去「模型」配置';
      asrBtn.classList.add('primary');
    }
  }

  const ttsReuseLlm = document.getElementById('voice-tts-reuse-llm')?.checked !== false;
  const ttsCredBox = document.getElementById('voice-tts-custom-cred');
  if (ttsCredBox) ttsCredBox.style.display = ttsReuseLlm ? 'none' : 'block';

  const ttsBase = ttsReuseLlm
    ? (document.getElementById('llm-base-url')?.value?.trim() || '')
    : (document.getElementById('voice-tts-base-url')?.value?.trim() || '');
  const ttsModel = document.getElementById('voice-tts-model')?.value?.trim() || '';
  const ttsVoice = document.getElementById('voice-tts-custom-voice')?.value?.trim() || '';
  const ttsReady = Boolean(ttsBase && (ttsModel || ttsVoice));
  const ttsDesc = document.getElementById('voice-tts-custom-desc');
  const ttsBtn = document.getElementById('btn-goto-tts-model');
  const ttsPrev = document.getElementById('btn-preview-tts-voice-tab');
  if (ttsDesc && ttsBtn) {
    if (ttsReady) {
      ttsDesc.textContent = `已配置 · 音色 ${ttsVoice || 'alloy'}${ttsModel ? `（${ttsModel}）` : ''}${ttsReuseLlm ? ' · 复用推理模型接口' : ''}`;
      ttsDesc.classList.remove('text-err');
      ttsBtn.textContent = '修改配置';
      ttsBtn.classList.remove('primary');
      if (ttsPrev) ttsPrev.style.display = 'inline-flex';
    } else {
      ttsDesc.textContent = '尚未配置：请先前往「模型」页面设置自定义语音合成模型';
      ttsDesc.classList.add('text-err');
      ttsBtn.textContent = '去「模型」配置';
      ttsBtn.classList.add('primary');
      if (ttsPrev) ttsPrev.style.display = 'none';
    }
  }
}

function switchTab(tab) {
  if (tab !== 'overview') hidePairing();
  activeTab = tab;
  document.querySelectorAll('.nav-item').forEach((el) => {
    el.classList.toggle('active', el.getAttribute('data-tab') === tab);
  });
  document.querySelectorAll('.panel').forEach((el) => {
    el.classList.toggle('active', el.getAttribute('data-panel') === tab);
  });
  if (tab === 'nodes' && typeof loadCampNodes === 'function') {
    loadCampNodes();
  }
}

const OB_DISMISS_KEY = 'xiaoju_onboarding_dismissed_v1';
const obState = { step1: false, step2: false, step3: false };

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
  if (meta) {
    return `<span class="agent-icon ${size} ${meta.cls}"><img src="${meta.src}" alt="${escapeHtml(name)}" /></span>`;
  }
  const initial = escapeHtml((String(name || '?').trim().slice(0, 2) || '?').toUpperCase());
  return `<span class="agent-icon ${size}" style="display:inline-flex;align-items:center;justify-content:center;background:rgba(56,189,248,0.16);color:#38bdf8;font-weight:700;font-size:11px;border-radius:7px;">${initial}</span>`;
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

const pairCard = document.getElementById('pair-details-card');
const pairQr = document.getElementById('qr-box');
const pairUrl = document.getElementById('lan-url');
const pairDescription = document.getElementById('lan-auth-desc');
const pairAuth = document.getElementById('chk-lan-auth');
const pairCopy = document.getElementById('btn-copy-lan-token');
const pairRotate = document.getElementById('btn-rotate-lan-token');
const pairOnboarding = document.getElementById('ob-act-pair');
let listenerReady = false;
let pairStatus = '';
let pairClients = 0;
let revealFor = null;
let visiblePin = '';
let summaryRequest = 0;
let summaryApplied = 0;

function clearPairingContent() {
  visiblePin = '';
  pairQr.textContent = listenerReady ? '加载中…' : '暂不可连接';
  pairUrl.textContent = listenerReady ? '加载中…' : '服务未就绪';
  pairDescription.textContent = '仅在查看配对信息时显示配对码';
  pairCopy.style.display = pairRotate.style.display = 'none';
}

function hidePairing() {
  revealFor = null;
  pairCard.open = false;
  clearPairingContent();
}

function openPairing() {
  pairCard.open = true;
  clearPairingContent();
  // An unavailable service only exposes port settings. Recovery requires a new click.
  revealFor = listenerReady ? pairClients : null;
  if (revealFor !== null) refreshSummary();
}

pairCard.querySelector('summary').addEventListener('click', ev => {
  ev.preventDefault();
  if (pairCard.open) hidePairing();
  else openPairing();
});
pairCard.addEventListener('toggle', () => {
  if (!pairCard.open) hidePairing();
});
window.addEventListener('pagehide', hidePairing);
document.addEventListener('visibilitychange', () => {
  if (document.hidden) hidePairing();
});

function renderPairing(s, count, requested) {
  if (pairStatus !== s.listener.state || pairClients !== count) {
    pairStatus = s.listener.state;
    pairClients = count;
    hidePairing();
  }
  pairOnboarding.disabled = !listenerReady;
  if (!listenerReady || !pairCard.open || revealFor === null || requested !== revealFor) return;
  if (!s.lan_url || !s.qr_svg) {
    hidePairing();
    return;
  }
  const [address, query] = s.lan_url.split('?');
  const pin = new URLSearchParams(query).get('token') || '';
  if (pairUrl.textContent === address && visiblePin === pin && pairQr.firstElementChild) return;
  pairUrl.textContent = address;
  pairQr.innerHTML = s.qr_svg;
  visiblePin = pin;
  pairDescription.textContent = pin
    ? `已开启 · 配对码 ${pin.slice(0, 3)} ${pin.slice(3)}（二维码已自动内嵌）`
    : '未开启，局域网内的设备无需配对码即可连接';
  pairCopy.style.display = pairRotate.style.display = pin ? '' : 'none';
}

const retryListener = document.getElementById('retry-listener');
retryListener.addEventListener('click', async () => {
  hidePairing();
  retryListener.disabled = true;
  try {
    await invoke('retry_listener');
    await refreshSummary();
  } catch (err) {
    document.getElementById('listener-message').textContent = '重试失败：' + err;
  } finally {
    retryListener.disabled = false;
  }
});

function fetchLocal(url, options) {
  if (!listenerReady) throw new Error('副屏服务未就绪，请在总览检查端口');
  return fetch(url, options);
}

async function refreshSummary() {
  if (!invoke) return;
  const request = ++summaryRequest;
  const requested = revealFor;
  try {
    const s = await invoke('get_desktop_summary', { pairingForClients: requested });
    if (request < summaryApplied) return;
    summaryApplied = request;
    const failed = s.listener.state === 'failed';
    listenerReady = s.listener.state === 'running';
    const stateLabel = failed ? '监听失败' : listenerReady ? '运行中' : '启动中';
    document.getElementById('listener-error').style.display = failed ? 'flex' : 'none';
    document.getElementById('listener-message').textContent = s.listener.message || '';
    retryListener.textContent = '重试端口 ' + s.port;
    document.querySelectorAll('#btn-copy-mcp,#btn-copy-mcp-snippet,button[data-pomo-min],button[data-pomo-stop]').forEach(el => el.disabled = !listenerReady);
    document.getElementById('mcp-url').textContent = s.mcp_endpoint || '--';
    const portBadge = document.getElementById('sidebar-port-badge');
    if (portBadge && s.port) {
      if (s.port !== activeServerPort || window._listenerReady !== listenerReady) {
        activeServerPort = s.port;
        window._listenerReady = listenerReady;
        updateCampPushCommand();
      }
      portBadge.textContent = `${stateLabel} · :${s.port}`;
    }

    const connCount = listenerReady ? Number(s.connected_clients) || 0 : 0;
    const isConnected = connCount > 0;
    obState.step1 = isConnected;
    renderOnboarding();
    renderPairing(s, connCount, requested);
    const pairBadge = document.getElementById('pair-conn-badge');
    const pairSub = document.getElementById('pair-conn-sub');
    if (pairBadge) {
      pairBadge.textContent = !listenerReady ? stateLabel : isConnected ? `已连接 ${connCount} 台` : '未连接';
      pairBadge.style.color = isConnected ? 'var(--green)' : 'var(--text-secondary)';
    }
    if (pairSub) {
      pairSub.textContent = listenerReady
        ? '点击查看二维码、局域网地址与配对设置'
        : '副屏服务未就绪，点击查看端口设置';
    }

    const appsEl = document.getElementById('active-apps');
    if (s.active_apps && s.active_apps.length > 0) {
      appsEl.innerHTML = s.active_apps.map((a) => `<span class="chip agent-chip">${agentIconHtml(a, 'xs')}<span>${escapeHtml(a)}</span></span>`).join('');
      appsEl.classList.remove('muted');
    } else {
      appsEl.textContent = '当前空闲';
      appsEl.classList.add('muted');
    }

    const qEl = document.getElementById('quotas');
    const q = s.ai_quotas || {};
    const fmtResetEta = (ts) => {
      const n = Number(ts);
      if (!Number.isFinite(n) || n * 1000 <= Date.now()) return '';
      const d = new Date(n * 1000);
      const hh = String(d.getHours()).padStart(2, '0');
      const mm = String(d.getMinutes()).padStart(2, '0');
      return `<span class="muted" style="font-size:11px;margin-left:4px;">${hh}:${mm} 恢复</span>`;
    };
    const meterHtml = (label, pct, resetTs) => {
      const val = Number(pct);
      const valid = Number.isFinite(val);
      const clamped = valid ? Math.max(0, Math.min(100, val)) : 0;
      const cls = !valid ? '' : clamped <= 15 ? 'low' : clamped <= 40 ? 'warn' : '';
      const eta = valid && clamped <= 5 ? fmtResetEta(resetTs) : '';
      return `<span class="quota-meter">
        <span class="quota-label">${label}</span>
        <span class="quota-track"><span class="quota-fill ${cls}" style="width:${clamped}%"></span></span>
        <span class="quota-pct">${valid ? clamped + '%' : '--'}</span>${eta}
      </span>`;
    };
    const rows = [];
    if (q.codex) {
      rows.push(`<div class="cell"><span class="cell-label with-icon">${agentIconHtml('codex', 'sm')}<span>Codex</span></span><div class="quota-bars">${meterHtml('5H', q.codex.rem_5h, q.codex.reset_5h)}${meterHtml('7D', q.codex.rem_7d, q.codex.reset_7d)}</div></div>`);
    }
    if (q.claude) {
      rows.push(`<div class="cell"><span class="cell-label with-icon">${agentIconHtml('claude', 'sm')}<span>Claude</span></span><div class="quota-bars">${meterHtml('5H', q.claude.rem_5h, q.claude.reset_5h)}</div></div>`);
    }
    if (q.antigravity) {
      const hasAgyBars = Number.isFinite(Number(q.antigravity.rem_5h)) || Number.isFinite(Number(q.antigravity.rem_7d));
      const agyRight = hasAgyBars
        ? `<div class="quota-bars">${meterHtml('5H', q.antigravity.rem_5h, q.antigravity.reset_5h)}${meterHtml('7D', q.antigravity.rem_7d, q.antigravity.reset_7d)}</div>`
        : `<span class="cell-value muted">今日 ${q.antigravity.runs_today ?? 0} 次</span>`;
      rows.push(`<div class="cell"><span class="cell-label with-icon">${agentIconHtml('antigravity', 'sm')}<span>Antigravity</span></span>${agyRight}</div>`);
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
        ltEl.innerHTML = `<div class="row-title">${escapeHtml(lt.summary)}</div><div class="row-desc">${escapeHtml(lt.agent)}${escapeHtml(sidTag)} · ${escapeHtml(lt.workdir)}</div>`;
      } else {
        ltEl.innerHTML = '<span class="muted">暂无最近任务</span>';
      }
    }

    const vsEl = document.getElementById('voice-state-box');
    const voicePill = document.getElementById('overview-voice-pill');
    refreshDailyReportCard();
    if (s.voice_state) {
      const vs = s.voice_state;
      const readyTag = vs.models_ready ? '离线模型就绪' : '仅指令模拟（未下载模型）';
      const wakeWord = document.getElementById('voice-wake-word')?.value?.trim() || '小橘';
      const statusText = formatVoiceStatus(vs, wakeWord);
      if (vsEl) {
        vsEl.innerHTML = `<div style="display:flex;justify-content:space-between;gap:8px;"><span class="row-title">状态：${escapeHtml(statusText)}</span><span class="muted" style="font-size:11px;">${escapeHtml(readyTag)}</span></div>` +
          (vs.last_reply ? `<div class="row-desc">${escapeHtml(vs.status === 'error' ? vs.last_reply : '最近回复：' + vs.last_reply)}</div>` : '');
      }
      if (voicePill) {
        const dotCls = (vs.status === 'error' || vs.status === 'paused_external_mic') ? '' : (vs.status === 'listening_kws' ? 'ok' : 'accent');
        voicePill.innerHTML = `<span class="dot ${dotCls}"></span><span>${escapeHtml(statusText)}</span>`;
      }
      obState.step3 = !!vs.models_ready;
      renderOnboarding();
    }
  } catch (e) {
    if (request >= summaryApplied) {
      summaryApplied = request;
      hidePairing();
    }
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
          <span class="hook-inline-err text-err" data-hook-err="${escapeHtml(item.tool)}" style="font-size:12px;"></span>
          <span class="status-badge"><span class="dot ok"></span>已接入</span>
          <button class="mac-btn" data-hook-action="uninstall" data-tool="${escapeHtml(item.tool)}">还原</button>
        </div>`;
      } else if (item.mode === 'uninstalled') {
        rightHtml = `<div class="btn-row">
          <span class="hook-inline-err text-err" data-hook-err="${escapeHtml(item.tool)}" style="font-size:12px;"></span>
          <span class="status-badge"><span class="dot"></span>未接入</span>
          <button class="mac-btn primary" data-hook-action="install" data-tool="${escapeHtml(item.tool)}">接入</button>
        </div>`;
      } else {
        rightHtml = '<span class="status-badge"><span class="dot"></span>未检测到</span>';
      }
      return `<div class="cell">
        <div class="agent-row-left">
          ${agentIconHtml(item.tool || item.label, 'md')}
          <div>
            <div class="row-title">${escapeHtml(item.label)}</div>
            <div class="row-desc">${escapeHtml(item.detail)}</div>
          </div>
        </div>
        ${rightHtml}
      </div>`;
    }).join('');
  } catch (e) {
    console.error(e);
  }
}

function renderSingleVoiceModelSlot(m, descEl, actionEl, readyText) {
  if (!descEl || !actionEl || !m) return;
  if (m.error) {
    descEl.textContent = m.error;
    descEl.classList.add('text-err');
  } else {
    descEl.classList.remove('text-err');
    descEl.textContent = m.installed ? readyText : `未下载（约 ${m.size_mb} MB）`;
  }
  if (m.downloading) {
    actionEl.innerHTML = `<span class="status-badge"><span class="dot accent"></span>下载中 ${Number(m.progress_pct) || 0}%</span>`;
  } else if (m.installed) {
    actionEl.innerHTML = `<div class="btn-row">
      <span class="status-badge"><span class="dot ok"></span>已就绪</span>
      <button class="mac-btn" data-voice-action="delete" data-model-id="${escapeHtml(m.id)}">清理</button>
    </div>`;
  } else {
    actionEl.innerHTML = `<button class="mac-btn primary" data-voice-action="download" data-model-id="${escapeHtml(m.id)}">一键下载 (${Number(m.size_mb) || 0} MB)</button>`;
  }
}

async function refreshVoiceModels() {
  if (!invoke) return;
  try {
    const list = await invoke('get_voice_models');
    const kws = list.find((m) => m.kind === 'kws');
    const asr = list.find((m) => m.kind === 'asr');
    renderSingleVoiceModelSlot(
      kws,
      document.getElementById('voice-kws-desc'),
      document.getElementById('voice-kws-action'),
      '纯本地低功耗监听，改完唤醒词直接生效',
    );
    renderSingleVoiceModelSlot(
      asr,
      document.getElementById('voice-asr-model-desc'),
      document.getElementById('voice-asr-model-action'),
      '完全本地运行，支持中/英/日/韩/粤',
    );
    const anyDownloading = list.some((m) => m.downloading);
    const toast = document.getElementById('voice-model-toast');
    if (!anyDownloading && toast && toast.textContent.includes('已开始下载')) {
      toast.textContent = '';
    }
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
        <div class="row-title">${escapeHtml(s.name)}</div>
        <div class="row-desc">${escapeHtml(detail)}</div>
      </div>
      <div style="display:flex;align-items:center;gap:8px;flex-shrink:0;">
        <span class="chip">${escapeHtml(s.transport)}</span>
        <button class="btn-mcp-del" data-name="${escapeHtml(s.name)}" style="padding:3px 9px;font-size:11.5px;border-radius:6px;border:1px solid rgba(255,69,58,0.35);background:rgba(255,69,58,0.10);color:#ff6961;cursor:pointer;">删除</button>
      </div>
    </div>`;
  }).join('');
  el.querySelectorAll('.btn-mcp-del').forEach((btn) => {
    btn.addEventListener('click', async () => {
      const name = btn.getAttribute('data-name');
      if (!name || !invoke) return;
      try {
        const updated = await invoke('delete_mcp_server', { name });
        renderMcpServers(updated);
        const toast = document.getElementById('mcp-toast');
        if (toast) {
          toast.textContent = `已删除 MCP 服务：${name}`;
          toast.className = 'footnote text-ok';
        }
      } catch (e) {
        const toast = document.getElementById('mcp-toast');
        if (toast) {
          toast.textContent = `删除失败：${e}`;
          toast.className = 'footnote text-err';
        }
      }
    });
  });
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
      telEl.checked = !!cfg.telemetry.enabled;
      const stats = document.getElementById('statistics-enabled');
      const [available, firstRun] = await invoke('statistics_available');
      stats.checked = firstRun || !!cfg.telemetry.statistics;
      stats.closest('.cell').style.display = available ? '' : 'none';
      if (firstRun) showStatisticsNotice();
    }
    renderMcpServers(cfg?.mcp_servers || []);
    if (cfg?.sensing) {
      const s = cfg.sensing;
      const setChk = (id, v, defVal = true) => {
        const el = document.getElementById(id);
        if (el) el.checked = v === undefined ? defVal : !!v;
      };
      setChk('sensing-media-stage', s.media_stage, true);
      setChk('sensing-foreground-props', s.foreground_props, true);
      setChk('sensing-power-net', s.power_net, true);
      setChk('sensing-peripherals', s.peripherals, true);
      setChk('sensing-cursor-gaze', s.cursor_gaze, true);
      setChk('sensing-oled-pixel-shift', s.oled_pixel_shift, true);
      setChk('sensing-oled-night-dim', s.oled_night_dim, true);
      setChk('sensing-standby-clock', s.standby_clock, false);
      setChk('sensing-auto-night-clock', s.auto_night_clock, false);
      setDesktopClockStyle(s.clock_style === 'flip' ? 'flip' : 'analog');
      const nsEl = document.getElementById('sensing-night-start');
      const neEl = document.getElementById('sensing-night-end');
      if (nsEl) nsEl.value = String(typeof s.night_start_hour === 'number' ? s.night_start_hour : 23);
      if (neEl) neEl.value = String(typeof s.night_end_hour === 'number' ? s.night_end_hour : 7);
    }
    const playerRowEl = document.getElementById('music-player-row');
    const playerEl = document.getElementById('select-music-player');
    const playerDescEl = document.getElementById('music-player-desc');
    if (playerRowEl && playerEl) {
      let detected = [];
      try {
        detected = (await invoke('get_installed_music_players')) || [];
      } catch (_) {}
      if (detected.length === 0) {
        playerRowEl.style.display = 'none';
      } else {
        playerRowEl.style.display = '';
        playerEl.innerHTML = detected
          .map((p) => `<option value="${escapeHtml(p.id)}">${escapeHtml(p.label)}</option>`)
          .join('');
        const validIds = new Set(detected.map((p) => p.id));
        const saved = cfg?.preferred_music_player || '';
        const chosen = validIds.has(saved) ? saved : detected[0].id;
        playerEl.value = chosen;
        playerEl.disabled = detected.length === 1;
        if (saved !== chosen) {
          invoke('save_preferred_music_player', { player: chosen }).catch(() => {});
        }
        if (playerDescEl) {
          playerDescEl.textContent = detected.length === 1
            ? `已自动选定本机 ${detected[0].label} 用于语音点歌（手动播放任意软件均会自动同屏）`
            : `已检测到本机：${detected.map((p) => p.label).join('、')}（仅用于语音点歌，放歌默认全支持）`;
        }
      }
    }
    pairAuth.checked = !!cfg?.lan_auth_enabled;
    pairAuth.disabled = false;
    if (cfg?.node_alerts) {
      const na = cfg.node_alerts;
      const setV = (id, v) => { const el = document.getElementById(id); if (el) el.value = String(v); };
      const setC = (id, v) => { const el = document.getElementById(id); if (el) el.checked = !!v; };
      setC('node-alert-enabled', na.enabled !== false);
      setV('node-alert-cpu', na.cpu_threshold ?? 90);
      setV('node-alert-mem', na.mem_threshold ?? 90);
      setV('node-alert-disk', na.disk_threshold ?? 92);
      setC('node-alert-offline', na.alert_on_offline !== false);
      setC('node-alert-speak', !!na.speak_on_alert);
    }
    try {
      const autoOn = await invoke('get_autostart_enabled');
      const autoEl = document.getElementById('chk-autostart');
      if (autoEl) autoEl.checked = !!autoOn;
    } catch (_) {}
    if (cfg?.voice) {
      const v = cfg.voice;
      document.getElementById('voice-wake-word').value = v.wake_word || '小橘';
      const asrModeEl = document.getElementById('voice-asr-mode');
      if (asrModeEl) asrModeEl.value = v.asr_mode === 'online' ? 'online' : 'local';
      const reuseEl = document.getElementById('voice-asr-reuse-llm');
      if (reuseEl) reuseEl.checked = v.asr_reuse_llm !== false;
      const setVal = (id, val) => { const el = document.getElementById(id); if (el) el.value = val || ''; };
      setVal('voice-asr-base-url', v.asr_base_url);
      setVal('voice-asr-api-key', v.asr_api_key);
      setVal('voice-asr-model', v.asr_model);
      document.getElementById('voice-cn-mirror').checked = v.use_cn_mirror !== false;

      const eng = v.tts_engine || 'edge_tts';
      const ttsModeEl = document.getElementById('voice-tts-mode');
      if (ttsModeEl) ttsModeEl.value = eng === 'custom_api' ? 'custom_api' : 'builtin';
      populateTtsVoiceOptions(eng === 'macos_say' ? 'macos_say' : 'edge_tts', eng === 'custom_api' ? 'zh-CN-XiaoxiaoNeural' : v.tts_voice);
      const ttsReuseEl = document.getElementById('voice-tts-reuse-llm');
      if (ttsReuseEl) ttsReuseEl.checked = v.tts_reuse_llm !== false;
      setVal('voice-tts-base-url', v.tts_base_url);
      setVal('voice-tts-model', v.tts_model);
      setVal('voice-tts-custom-voice', eng === 'custom_api' ? v.tts_voice : '');
      setVal('voice-tts-api-key', v.tts_api_key);
      syncVoiceSectionVisibility();
    } else {
      populateTtsVoiceOptions('edge_tts', 'zh-CN-XiaoxiaoNeural');
      syncVoiceSectionVisibility();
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
    ev.preventDefault();
    serverPortEl.blur();
  }
});

document.getElementById('hooks-list')?.addEventListener('click', async (ev) => {
  const btn = ev.target.closest('button[data-hook-action]');
  if (!btn || !invoke) return;
  const action = btn.getAttribute('data-hook-action');
  const tool = btn.getAttribute('data-tool');
  const row = btn.closest('.btn-row');
  const inlineErr = row?.querySelector('.hook-inline-err');
  const statusBadge = row?.querySelector('.status-badge');
  const toast = document.getElementById('hook-toast');
  if (inlineErr) inlineErr.textContent = '';
  if (toast) toast.textContent = '';
  try {
    await invoke(action === 'install' ? 'install_tool_hook' : 'uninstall_tool_hook', { tool });
    refreshHooks();
  } catch (err) {
    if (inlineErr) {
      inlineErr.textContent = String(err);
      if (statusBadge) statusBadge.style.display = 'none';
    } else if (toast) {
      toast.textContent = String(err);
    }
  }
});

document.querySelector('section[data-panel="voice"]')?.addEventListener('click', async (ev) => {
  const btn = ev.target.closest('button[data-voice-action]');
  if (!btn || !invoke) return;
  const action = btn.getAttribute('data-voice-action');
  const modelId = btn.getAttribute('data-model-id');
  const useCnMirror = document.getElementById('voice-cn-mirror')?.checked ?? true;
  const toast = document.getElementById('voice-model-toast');
  try {
    if (action === 'download') {
      await invoke('download_voice_model', { modelId, useCnMirror });
      toast.textContent = '已开始下载，请稍候…';
    } else {
      const msg = await invoke('delete_voice_model', { modelId });
      toast.textContent = msg;
    }
    refreshVoiceModels();
  } catch (err) {
    toast.textContent = String(err);
  }
});

function readSelectedVoiceConfig() {
  const ttsMode = document.getElementById('voice-tts-mode')?.value || 'builtin';
  let ttsEngine = 'edge_tts';
  let ttsVoice = 'zh-CN-XiaoxiaoNeural';
  if (ttsMode === 'custom_api') {
    ttsEngine = 'custom_api';
    ttsVoice = document.getElementById('voice-tts-custom-voice')?.value?.trim() || 'alloy';
  } else {
    const combined = document.getElementById('voice-tts-voice')?.value || 'edge_tts::zh-CN-XiaoxiaoNeural';
    const [e, v] = combined.split('::');
    ttsEngine = e || 'edge_tts';
    ttsVoice = v || 'zh-CN-XiaoxiaoNeural';
  }
  return {
    enabled: true,
    wake_word: document.getElementById('voice-wake-word')?.value?.trim() || '小橘',
    tts_engine: ttsEngine,
    tts_voice: ttsVoice,
    followup_window_sec: 6,
    use_cn_mirror: document.getElementById('voice-cn-mirror')?.checked !== false,
    custom_mirror_base: '',
    asr_mode: document.getElementById('voice-asr-mode')?.value || 'local',
    asr_reuse_llm: document.getElementById('voice-asr-reuse-llm')?.checked !== false,
    asr_base_url: document.getElementById('voice-asr-base-url')?.value?.trim() || '',
    asr_api_key: document.getElementById('voice-asr-api-key')?.value?.trim() || '',
    asr_model: document.getElementById('voice-asr-model')?.value?.trim() || '',
    tts_reuse_llm: document.getElementById('voice-tts-reuse-llm')?.checked !== false,
    tts_base_url: document.getElementById('voice-tts-base-url')?.value?.trim() || '',
    tts_api_key: document.getElementById('voice-tts-api-key')?.value?.trim() || '',
    tts_model: document.getElementById('voice-tts-model')?.value?.trim() || '',
  };
}

async function autoSaveVoiceConfig() {
  if (!invoke) return;
  const toast = document.getElementById('voice-cfg-toast');
  const mToast = document.getElementById('voice-model-cfg-toast');
  try {
    const voice = readSelectedVoiceConfig();
    await invoke('save_voice_config', { voice });
    syncVoiceSectionVisibility();
    if (toast) toast.textContent = '';
    if (mToast) mToast.textContent = '';
    setTimeout(refreshSummary, 800);
  } catch (err) {
    if (toast) toast.textContent = String(err);
    if (mToast) mToast.textContent = String(err);
  }
}

document.getElementById('btn-goto-asr-model')?.addEventListener('click', () => {
  switchTab('voice');
  document.getElementById('model-sec-asr')?.scrollIntoView({ behavior: 'smooth', block: 'start' });
});
document.getElementById('btn-goto-tts-model')?.addEventListener('click', () => {
  switchTab('voice');
  document.getElementById('model-sec-tts')?.scrollIntoView({ behavior: 'smooth', block: 'start' });
});

['voice-asr-mode', 'voice-asr-reuse-llm', 'voice-tts-mode', 'voice-tts-reuse-llm'].forEach((id) => {
  document.getElementById(id)?.addEventListener('change', () => {
    syncVoiceSectionVisibility();
    autoSaveVoiceConfig();
  });
});

[
  'voice-wake-word', 'voice-tts-voice', 'voice-cn-mirror',
  'voice-asr-base-url', 'voice-asr-api-key', 'voice-asr-model',
  'voice-tts-base-url', 'voice-tts-model', 'voice-tts-custom-voice', 'voice-tts-api-key',
].forEach((id) => {
  const el = document.getElementById(id);
  el?.addEventListener('change', autoSaveVoiceConfig);
  if (el?.tagName === 'INPUT' && (el.type === 'text' || el.type === 'password')) {
    el.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter') {
        el.blur();
        autoSaveVoiceConfig();
      }
    });
  }
});

async function runTtsPreview(btn, forceCustom = false) {
  if (!invoke) return;
  const v = readSelectedVoiceConfig();
  const useCustom = forceCustom || v.tts_engine === 'custom_api';
  const engine = useCustom ? 'custom_api' : v.tts_engine;
  const voice = useCustom
    ? (document.getElementById('voice-tts-custom-voice')?.value?.trim() || 'alloy')
    : v.tts_voice;
  const orig = btn.textContent;
  btn.disabled = true;
  btn.textContent = '播报中…';
  const toast = document.getElementById(activeTab === 'llm' ? 'voice-model-cfg-toast' : 'voice-cfg-toast');
  if (toast) toast.textContent = '';
  try {
    await invoke('preview_tts_voice', {
      engine,
      voice,
      text: `你好呀，我是${v.wake_word}，随时为你待命。`,
      reuseLlm: v.tts_reuse_llm,
      baseUrl: v.tts_base_url,
      apiKey: v.tts_api_key,
      model: v.tts_model,
    });
  } catch (err) {
    if (toast) toast.textContent = `试听失败：${err}`;
  } finally {
    btn.disabled = false;
    btn.textContent = orig;
  }
}

document.getElementById('btn-preview-tts')?.addEventListener('click', (ev) => runTtsPreview(ev.currentTarget, false));
document.getElementById('btn-preview-tts-custom')?.addEventListener('click', (ev) => runTtsPreview(ev.currentTarget, true));
document.getElementById('btn-preview-tts-voice-tab')?.addEventListener('click', (ev) => runTtsPreview(ev.currentTarget, true));

let currentDesktopClockStyle = 'analog';

function setDesktopClockStyle(style) {
  currentDesktopClockStyle = style === 'flip' ? 'flip' : 'analog';
  document.getElementById('desk-clock-analog')?.classList.toggle('active', currentDesktopClockStyle !== 'flip');
  document.getElementById('desk-clock-flip')?.classList.toggle('active', currentDesktopClockStyle === 'flip');
}

function drawDeskRoundedBox(ctx, x, y, w, h, r) {
  const rr = Math.min(r, w * 0.5, h * 0.5);
  ctx.beginPath();
  ctx.moveTo(x + rr, y);
  ctx.arcTo(x + w, y, x + w, y + h, rr);
  ctx.arcTo(x + w, y + h, x, y + h, rr);
  ctx.arcTo(x, y + h, x, y, rr);
  ctx.arcTo(x, y, x + w, y, rr);
  ctx.closePath();
}

function renderDesktopClockPreviews() {
  const now = new Date();
  const wk = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'][now.getDay()];
  const wkFull = ['星期日', '星期一', '星期二', '星期三', '星期四', '星期五', '星期六'][now.getDay()];
  const hr12 = now.getHours() % 12;
  const min = now.getMinutes();
  const sec = now.getSeconds();
  const hh = String(now.getHours()).padStart(2, '0');
  const mm = String(min).padStart(2, '0');

  const cA = document.getElementById('desk-prev-analog');
  if (cA) {
    const ctx = cA.getContext('2d');
    const W = cA.width * 2, H = cA.height * 2;
    ctx.save();
    ctx.fillStyle = '#050608';
    ctx.fillRect(0, 0, cA.width, cA.height);
    ctx.scale(0.5, 0.5);

    const cx = W * 0.5;
    const R = Math.min(H * 0.34, W * 0.21, 118);
    const cy = H * 0.51;

    // 1. Ambient halo & tabletop reflection
    const halo = ctx.createRadialGradient(cx, cy, R * 0.2, cx, cy, R * 2.2);
    halo.addColorStop(0, 'rgba(255, 200, 128, 0.12)');
    halo.addColorStop(0.5, 'rgba(140, 96, 48, 0.04)');
    halo.addColorStop(1, 'rgba(0, 0, 0, 0)');
    ctx.fillStyle = halo;
    ctx.fillRect(0, 0, W, H);

    const groundY = cy + R + 28;
    const groundG = ctx.createRadialGradient(cx, groundY, 10, cx, groundY, R * 1.45);
    groundG.addColorStop(0, 'rgba(218, 178, 112, 0.11)');
    groundG.addColorStop(0.6, 'rgba(120, 90, 50, 0.03)');
    groundG.addColorStop(1, 'rgba(0, 0, 0, 0)');
    ctx.fillStyle = groundG;
    ctx.beginPath();
    ctx.ellipse(cx, groundY, R * 1.35, 16, 0, 0, Math.PI * 2);
    ctx.fill();

    // 2. Top curved brass carrying handle + twin domed alarm bells + center hammer
    ctx.save();
    ctx.strokeStyle = '#d4af6e';
    ctx.lineWidth = 3.4;
    ctx.beginPath();
    ctx.arc(cx, cy - R * 0.42, R * 0.92, Math.PI * 1.24, Math.PI * 1.76);
    ctx.stroke();

    for (const side of [-1, 1]) {
      const ang = -Math.PI / 2 + side * 0.62;
      const bx = cx + Math.cos(ang) * (R + 20);
      const by = cy + Math.sin(ang) * (R + 20);

      ctx.strokeStyle = '#b48b48';
      ctx.lineWidth = 4.4;
      ctx.beginPath();
      ctx.moveTo(cx + Math.cos(ang) * (R + 2), cy + Math.sin(ang) * (R + 2));
      ctx.lineTo(bx, by);
      ctx.stroke();

      ctx.save();
      ctx.translate(bx, by);
      ctx.rotate(side * 0.62);
      const bellR = R * 0.26;
      const bellG = ctx.createRadialGradient(-bellR * 0.28, -bellR * 0.45, 2, 0, 0, bellR);
      bellG.addColorStop(0, '#fff0c8');
      bellG.addColorStop(0.45, '#d6af6c');
      bellG.addColorStop(1, '#6b4e24');
      ctx.fillStyle = bellG;
      ctx.beginPath();
      ctx.arc(0, 2, bellR, Math.PI, 0);
      ctx.closePath();
      ctx.fill();
      ctx.strokeStyle = 'rgba(255, 236, 192, 0.5)';
      ctx.lineWidth = 1;
      ctx.stroke();
      ctx.fillStyle = '#f5dc9f';
      ctx.beginPath();
      ctx.arc(0, -bellR + 1, 3.2, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
    }

    ctx.strokeStyle = '#c8a15e';
    ctx.lineWidth = 2.8;
    ctx.beginPath();
    ctx.moveTo(cx, cy - R - 4);
    ctx.lineTo(cx, cy - R - 20);
    ctx.stroke();
    ctx.fillStyle = '#f3d8a0';
    ctx.beginPath();
    ctx.arc(cx, cy - R - 22, 4.4, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();

    // 3. Turned-brass ball feet
    for (const side of [-1, 1]) {
      const ang = Math.PI / 2 - side * 0.52;
      const fx1 = cx + Math.cos(ang) * (R + 4);
      const fy1 = cy + Math.sin(ang) * (R + 4);
      const fx2 = cx + Math.cos(ang) * (R + 22);
      const fy2 = cy + Math.sin(ang) * (R + 22);

      ctx.fillStyle = 'rgba(0, 0, 0, 0.72)';
      ctx.beginPath();
      ctx.ellipse(fx2, fy2 + 6, 10, 3.5, 0, 0, Math.PI * 2);
      ctx.fill();

      ctx.strokeStyle = '#b48b48';
      ctx.lineWidth = 4.8;
      ctx.lineCap = 'round';
      ctx.beginPath();
      ctx.moveTo(fx1, fy1);
      ctx.lineTo(fx2, fy2);
      ctx.stroke();

      const ballG = ctx.createRadialGradient(fx2 - 2, fy2 - 2, 1, fx2, fy2, 6);
      ballG.addColorStop(0, '#fff0c8');
      ballG.addColorStop(0.6, '#c49b5a');
      ballG.addColorStop(1, '#583f1c');
      ctx.fillStyle = ballG;
      ctx.beginPath();
      ctx.arc(fx2, fy2, 5.8, 0, Math.PI * 2);
      ctx.fill();
    }

    // 4. Multi-layered brushed brass round clock case
    ctx.save();
    ctx.shadowColor = 'rgba(218, 174, 108, 0.22)';
    ctx.shadowBlur = 24;
    const outerG = ctx.createLinearGradient(cx - R, cy - R, cx + R, cy + R);
    outerG.addColorStop(0.0, '#f3d8a0');
    outerG.addColorStop(0.28, '#b58d4e');
    outerG.addColorStop(0.55, '#594222');
    outerG.addColorStop(0.82, '#cfa767');
    outerG.addColorStop(1.0, '#785a30');
    ctx.fillStyle = outerG;
    ctx.beginPath();
    ctx.arc(cx, cy, R + 9.5, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();

    const innerRimG = ctx.createLinearGradient(cx + R, cy - R, cx - R, cy + R);
    innerRimG.addColorStop(0, '#463319');
    innerRimG.addColorStop(0.5, '#d6b274');
    innerRimG.addColorStop(1, '#2b1e0d');
    ctx.fillStyle = innerRimG;
    ctx.beginPath();
    ctx.arc(cx, cy, R + 2.5, 0, Math.PI * 2);
    ctx.fill();

    // 5. Warm vintage parchment enamel dial + railway track
    const dialG = ctx.createRadialGradient(cx, cy - R * 0.15, R * 0.08, cx, cy, R);
    dialG.addColorStop(0.0, '#f7ebd2');
    dialG.addColorStop(0.68, '#e6cf9f');
    dialG.addColorStop(0.92, '#c8a76e');
    dialG.addColorStop(1.0, '#8f6f3e');
    ctx.fillStyle = dialG;
    ctx.beginPath();
    ctx.arc(cx, cy, R - 1, 0, Math.PI * 2);
    ctx.fill();

    ctx.strokeStyle = 'rgba(54, 34, 18, 0.58)';
    ctx.lineWidth = 1;
    ctx.beginPath(); ctx.arc(cx, cy, R * 0.89, 0, Math.PI * 2); ctx.stroke();
    ctx.beginPath(); ctx.arc(cx, cy, R * 0.83, 0, Math.PI * 2); ctx.stroke();

    for (let i = 0; i < 60; i++) {
      const ang = (i / 60) * Math.PI * 2 - Math.PI / 2;
      const isHr = i % 5 === 0;
      const r1 = R * (isHr ? 0.81 : 0.84);
      const r2 = R * 0.89;
      ctx.strokeStyle = isHr ? '#2b190b' : 'rgba(54, 34, 18, 0.55)';
      ctx.lineWidth = isHr ? 2.1 : 0.9;
      ctx.beginPath();
      ctx.moveTo(cx + Math.cos(ang) * r1, cy + Math.sin(ang) * r1);
      ctx.lineTo(cx + Math.cos(ang) * r2, cy + Math.sin(ang) * r2);
      ctx.stroke();
    }

    ctx.fillStyle = '#261508';
    ctx.font = `700 ${Math.round(R * 0.145)}px Georgia, "Times New Roman", serif`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    for (let n = 1; n <= 12; n++) {
      const ang = (n / 12) * Math.PI * 2 - Math.PI / 2;
      const nr = R * 0.68;
      ctx.fillText(String(n), cx + Math.cos(ang) * nr, cy + Math.sin(ang) * nr);
    }

    ctx.fillStyle = 'rgba(54, 34, 18, 0.72)';
    ctx.font = `600 ${Math.round(R * 0.072)}px Georgia, serif`;
    ctx.fillText('XIAOJU · CHRONO', cx, cy - R * 0.34);

    // Weekday & Date apertures
    const wkW = 30;
    const wkX = cx - R * 0.34 - wkW;
    drawDeskRoundedBox(ctx, wkX, cy - 9, wkW, 18, 3);
    ctx.fillStyle = '#23160c'; ctx.fill();
    ctx.strokeStyle = '#b48d4e'; ctx.lineWidth = 1; ctx.stroke();
    ctx.fillStyle = '#f6e6c4'; ctx.font = '600 9.5px -apple-system, "PingFang SC", sans-serif';
    ctx.fillText(wk, wkX + wkW * 0.5, cy + 0.5);

    const dwX = cx + R * 0.34;
    drawDeskRoundedBox(ctx, dwX, cy - 9, 24, 18, 3);
    ctx.fillStyle = '#23160c'; ctx.fill();
    ctx.strokeStyle = '#b48d4e'; ctx.lineWidth = 1; ctx.stroke();
    ctx.fillStyle = '#f6e6c4'; ctx.font = '700 10.5px Georgia, serif';
    ctx.fillText(String(now.getDate()), dwX + 12, cy + 0.5);

    // Sub-seconds dial at 6 o'clock
    const subCY = cy + R * 0.36;
    const subR = R * 0.17;
    ctx.strokeStyle = 'rgba(54, 34, 18, 0.45)';
    ctx.lineWidth = 1;
    ctx.beginPath(); ctx.arc(cx, subCY, subR, 0, Math.PI * 2); ctx.stroke();
    for (let i = 0; i < 12; i++) {
      const a = (i / 12) * Math.PI * 2 - Math.PI / 2;
      ctx.beginPath();
      ctx.moveTo(cx + Math.cos(a) * subR * 0.78, subCY + Math.sin(a) * subR * 0.78);
      ctx.lineTo(cx + Math.cos(a) * subR * 0.96, subCY + Math.sin(a) * subR * 0.96);
      ctx.stroke();
    }
    const subAng = (sec / 60) * Math.PI * 2 - Math.PI / 2;
    ctx.strokeStyle = '#991b1b'; ctx.lineWidth = 1.3;
    ctx.beginPath();
    ctx.moveTo(cx, subCY);
    ctx.lineTo(cx + Math.cos(subAng) * subR * 0.85, subCY + Math.sin(subAng) * subR * 0.85);
    ctx.stroke();
    ctx.fillStyle = '#261508';
    ctx.beginPath(); ctx.arc(cx, subCY, 2, 0, Math.PI * 2); ctx.fill();

    // Cathedral Hour & Minute Hands + Crimson Second Hand
    const hrAng = ((hr12 + min / 60) / 12) * Math.PI * 2 - Math.PI / 2;
    const minAng = ((min + sec / 60) / 60) * Math.PI * 2 - Math.PI / 2;
    const secAng = (sec / 60) * Math.PI * 2 - Math.PI / 2;

    ctx.save();
    ctx.translate(cx, cy); ctx.rotate(hrAng);
    ctx.shadowColor = 'rgba(0,0,0,0.35)'; ctx.shadowBlur = 4;
    ctx.fillStyle = '#1f1208';
    ctx.beginPath();
    ctx.moveTo(-R * 0.10, 0); ctx.lineTo(0, -3.6); ctx.lineTo(R * 0.36, -2.2);
    ctx.lineTo(R * 0.44, -5.0); ctx.lineTo(R * 0.54, 0); ctx.lineTo(R * 0.44, 5.0);
    ctx.lineTo(R * 0.36, 2.2); ctx.lineTo(0, 3.6); ctx.closePath(); ctx.fill();
    ctx.restore();

    ctx.save();
    ctx.translate(cx, cy); ctx.rotate(minAng);
    ctx.shadowColor = 'rgba(0,0,0,0.35)'; ctx.shadowBlur = 4;
    ctx.fillStyle = '#1f1208';
    ctx.beginPath();
    ctx.moveTo(-R * 0.12, 0); ctx.lineTo(0, -2.6); ctx.lineTo(R * 0.74, -1.2);
    ctx.lineTo(R * 0.79, 0); ctx.lineTo(R * 0.74, 1.2); ctx.lineTo(0, 2.6);
    ctx.closePath(); ctx.fill();
    ctx.restore();

    ctx.save();
    ctx.translate(cx, cy); ctx.rotate(secAng);
    ctx.strokeStyle = '#991b1b'; ctx.lineWidth = 1.4;
    ctx.beginPath(); ctx.moveTo(-R * 0.18, 0); ctx.lineTo(R * 0.80, 0); ctx.stroke();
    ctx.fillStyle = '#991b1b';
    ctx.beginPath(); ctx.arc(-R * 0.14, 0, 2.8, 0, Math.PI * 2); ctx.fill();
    ctx.restore();

    ctx.fillStyle = '#d6b274';
    ctx.beginPath(); ctx.arc(cx, cy, 4.5, 0, Math.PI * 2); ctx.fill();
    ctx.strokeStyle = '#3b2511'; ctx.lineWidth = 1; ctx.stroke();

    // Domed mineral glass highlight
    ctx.save();
    ctx.beginPath(); ctx.arc(cx, cy, R - 2, 0, Math.PI * 2); ctx.clip();
    const domeG = ctx.createRadialGradient(cx - R * 0.35, cy - R * 0.42, R * 0.05, cx - R * 0.25, cy - R * 0.3, R * 0.9);
    domeG.addColorStop(0, 'rgba(255, 255, 255, 0.26)');
    domeG.addColorStop(0.5, 'rgba(255, 255, 255, 0.04)');
    domeG.addColorStop(1, 'rgba(255, 255, 255, 0)');
    ctx.fillStyle = domeG;
    ctx.fillRect(cx - R, cy - R, R * 2, R * 2);
    ctx.restore();

    ctx.restore();
  }

  const cF = document.getElementById('desk-prev-flip');
  if (cF) {
    const ctx = cF.getContext('2d');
    const W = cF.width * 2, H = cF.height * 2;
    ctx.save();
    ctx.fillStyle = '#050608';
    ctx.fillRect(0, 0, cF.width, cF.height);
    ctx.scale(0.5, 0.5);
    const cx = W * 0.5, tileGap = 24;
    const tileW = Math.min(W * 0.23, H * 0.42, 148), tileH = Math.round(tileW * 1.12);
    const totalW = tileW * 2 + tileGap;
    const leftX = cx - totalW * 0.5, rightX = leftX + tileW + tileGap;
    const tileY = H * 0.46 - tileH * 0.5, axleY = tileY + tileH * 0.5;
    const baseW = totalW + 52, baseH = 26, baseX = cx - baseW * 0.5, baseY = tileY + tileH + 14;

    const brkL = leftX - 16, brkR = rightX + tileW + 16;
    for (const bx of [brkL, brkR]) {
      const stG = ctx.createLinearGradient(bx - 4, axleY, bx + 4, axleY);
      stG.addColorStop(0, '#52525b'); stG.addColorStop(0.5, '#d4d4d8'); stG.addColorStop(1, '#3f3f46');
      ctx.fillStyle = stG;
      drawDeskRoundedBox(ctx, bx - 4, axleY - 8, 8, baseY - axleY + 12, 3);
      ctx.fill();
    }
    const axleG = ctx.createLinearGradient(0, axleY - 3, 0, axleY + 3);
    axleG.addColorStop(0, '#e4e4e7'); axleG.addColorStop(0.5, '#71717a'); axleG.addColorStop(1, '#27272a');
    ctx.fillStyle = axleG;
    ctx.fillRect(brkL - 2, axleY - 2.6, (brkR - brkL) + 4, 5.2);

    drawDeskRoundedBox(ctx, baseX, baseY, baseW, baseH, 8);
    const baseG = ctx.createLinearGradient(baseX, baseY, baseX, baseY + baseH);
    baseG.addColorStop(0, '#3f3f46'); baseG.addColorStop(0.3, '#27272a'); baseG.addColorStop(1, '#09090b');
    ctx.fillStyle = baseG; ctx.fill();
    drawDeskRoundedBox(ctx, baseX + 0.5, baseY + 0.5, baseW - 1, baseH - 1, 8);
    ctx.strokeStyle = 'rgba(255,255,255,0.14)'; ctx.lineWidth = 1; ctx.stroke();
    ctx.fillStyle = 'rgba(238,226,204,0.84)';
    ctx.font = '500 10.5px -apple-system, "PingFang SC", sans-serif';
    ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
    ctx.fillText(`${now.getMonth() + 1}月${now.getDate()}日 · ${wkFull}`, cx, baseY + baseH * 0.54);

    const digitSize = Math.round(Math.min(tileH * 0.66, tileW * 0.64));
    for (const [tx, txt] of [[leftX, hh], [rightX, mm]]) {
      for (let l = 3; l >= 1; l--) {
        drawDeskRoundedBox(ctx, tx + l * 0.5, tileY + l * 2.1, tileW - l, tileH, 10);
        ctx.fillStyle = l === 1 ? '#29282b' : (l === 2 ? '#1e1d20' : '#131315'); ctx.fill();
      }
      drawDeskRoundedBox(ctx, tx, tileY, tileW, tileH, 10);
      const bg = ctx.createLinearGradient(tx, tileY, tx, tileY + tileH);
      bg.addColorStop(0, '#2e2d30'); bg.addColorStop(0.5, '#1e1e21'); bg.addColorStop(0.51, '#141416'); bg.addColorStop(1, '#222124');
      ctx.fillStyle = bg; ctx.fill();
      ctx.strokeStyle = 'rgba(255,248,232,0.14)'; ctx.lineWidth = 1; ctx.stroke();
      ctx.fillStyle = '#f3ede0';
      ctx.font = `700 ${digitSize}px -apple-system, "Helvetica Neue", sans-serif`;
      ctx.fillText(txt, tx + tileW * 0.5, tileY + tileH * 0.52);
      ctx.fillStyle = '#060607';
      ctx.fillRect(tx + 1, axleY - 1.3, tileW - 2, 2.6);
      ctx.fillStyle = 'rgba(255,255,255,0.08)';
      ctx.fillRect(tx + 1, axleY + 1.3, tileW - 2, 0.8);
      for (const hx of [tx - 2, tx + tileW - 4]) {
        ctx.fillStyle = '#a8a29e';
        drawDeskRoundedBox(ctx, hx, axleY - 6, 6, 12, 1.5); ctx.fill();
        ctx.fillStyle = '#292524';
        ctx.fillRect(hx + 1.6, axleY - 1, 2.8, 2);
      }
    }
    ctx.save();
    ctx.fillStyle = '#f59e0b';
    ctx.shadowColor = 'rgba(245, 158, 11, 0.85)';
    ctx.shadowBlur = 9;
    for (const dy of [-tileH * 0.16, tileH * 0.16]) {
      ctx.beginPath(); ctx.arc(leftX + tileW + tileGap * 0.5, axleY + dy, 3.0, 0, Math.PI * 2); ctx.fill();
    }
    ctx.restore();
    ctx.restore();
  }
}

document.getElementById('desk-clock-analog')?.addEventListener('click', () => {
  setDesktopClockStyle('analog');
  autoSaveSensingConfig();
});
document.getElementById('desk-clock-flip')?.addEventListener('click', () => {
  setDesktopClockStyle('flip');
  autoSaveSensingConfig();
});
renderDesktopClockPreviews();
setInterval(renderDesktopClockPreviews, 30000);

['sensing-night-start', 'sensing-night-end'].forEach((id) => {
  const sel = document.getElementById(id);
  if (!sel || sel.options.length > 0) return;
  for (let h = 0; h < 24; h++) {
    const opt = document.createElement('option');
    opt.value = String(h);
    opt.textContent = `${String(h).padStart(2, '0')}:00`;
    sel.appendChild(opt);
  }
  sel.value = id === 'sensing-night-start' ? '23' : '7';
});

async function autoSaveSensingConfig() {
  if (!invoke) return;
  const toast = document.getElementById('sensing-toast');
  const sensing = {
    media_stage: document.getElementById('sensing-media-stage')?.checked !== false,
    foreground_props: document.getElementById('sensing-foreground-props')?.checked !== false,
    power_net: document.getElementById('sensing-power-net')?.checked !== false,
    peripherals: document.getElementById('sensing-peripherals')?.checked !== false,
    cursor_gaze: document.getElementById('sensing-cursor-gaze')?.checked !== false,
    oled_pixel_shift: document.getElementById('sensing-oled-pixel-shift')?.checked !== false,
    oled_night_dim: document.getElementById('sensing-oled-night-dim')?.checked !== false,
    standby_clock: !!document.getElementById('sensing-standby-clock')?.checked,
    clock_style: currentDesktopClockStyle,
    auto_night_clock: !!document.getElementById('sensing-auto-night-clock')?.checked,
    night_start_hour: Number(document.getElementById('sensing-night-start')?.value ?? 23),
    night_end_hour: Number(document.getElementById('sensing-night-end')?.value ?? 7),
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
  'sensing-cursor-gaze',
  'sensing-oled-pixel-shift',
  'sensing-oled-night-dim',
  'sensing-standby-clock',
  'sensing-auto-night-clock',
  'sensing-night-start',
  'sensing-night-end',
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
document.getElementById('ob-act-pair')?.addEventListener('click', () => {
  if (!listenerReady) return;
  openPairing();
  pairCard.scrollIntoView({ behavior: 'smooth', block: 'center' });
  const qr = document.getElementById('qr-box');
  if (qr) {
    qr.style.transition = 'box-shadow 0.25s ease, transform 0.25s ease';
    qr.style.boxShadow = '0 0 0 3px var(--accent, #29e3ff)';
    qr.style.transform = 'scale(1.04)';
    setTimeout(() => {
      qr.style.boxShadow = '';
      qr.style.transform = '';
    }, 1000);
  }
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
      syncVoiceSectionVisibility();
      document.getElementById('llm-toast').textContent = '';
    } catch (err) {
      document.getElementById('llm-toast').textContent = String(err);
    }
  });
});

async function autoSaveLlmConfig() {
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
    syncVoiceSectionVisibility();
    if (toast) toast.textContent = '';
  } catch (err) {
    if (toast) toast.textContent = String(err);
  }
}

['llm-base-url', 'llm-model', 'llm-api-key', 'workspace-root'].forEach((id) => {
  const el = document.getElementById(id);
  el?.addEventListener('change', autoSaveLlmConfig);
  el?.addEventListener('keydown', (ev) => {
    if (ev.key === 'Enter') {
      el.blur();
      autoSaveLlmConfig();
    }
  });
});

document.getElementById('mcp-form-transport')?.addEventListener('change', (ev) => {
  const isStdio = ev.target.value === 'stdio';
  document.getElementById('mcp-form-http-url-row').style.display = isStdio ? 'none' : '';
  document.getElementById('mcp-form-http-token-row').style.display = isStdio ? 'none' : '';
  document.getElementById('mcp-form-stdio-cmd-row').style.display = isStdio ? '' : 'none';
  document.getElementById('mcp-form-stdio-args-row').style.display = isStdio ? '' : 'none';
});

document.getElementById('btn-add-mcp-form')?.addEventListener('click', async () => {
  if (!invoke) return;
  const toast = document.getElementById('mcp-toast');
  const name = document.getElementById('mcp-form-name')?.value.trim() || '';
  const transport = document.getElementById('mcp-form-transport')?.value || 'http';
  const url = document.getElementById('mcp-form-url')?.value.trim() || '';
  const token = document.getElementById('mcp-form-token')?.value.trim() || '';
  const command = document.getElementById('mcp-form-cmd')?.value.trim() || '';
  const argsStr = document.getElementById('mcp-form-args')?.value.trim() || '';
  try {
    const list = await invoke('add_mcp_server_form', { name, transport, url, token, command, argsStr });
    renderMcpServers(list);
    if (document.getElementById('mcp-form-name')) document.getElementById('mcp-form-name').value = '';
    if (document.getElementById('mcp-form-url')) document.getElementById('mcp-form-url').value = '';
    if (document.getElementById('mcp-form-token')) document.getElementById('mcp-form-token').value = '';
    if (document.getElementById('mcp-form-cmd')) document.getElementById('mcp-form-cmd').value = '';
    if (document.getElementById('mcp-form-args')) document.getElementById('mcp-form-args').value = '';
    if (toast) {
      toast.textContent = `已添加服务：${name}`;
      toast.className = 'footnote inline text-ok';
    }
  } catch (err) {
    if (toast) {
      toast.textContent = String(err);
      toast.className = 'footnote inline text-err';
    }
  }
});

document.getElementById('btn-auto-import-mcp')?.addEventListener('click', async () => {
  if (!invoke) return;
  const toast = document.getElementById('mcp-toast');
  try {
    const res = await invoke('import_local_agent_mcps');
    if (Array.isArray(res?.servers)) renderMcpServers(res.servers);
    if (toast) {
      if ((res?.imported_count || 0) > 0) {
        toast.textContent = `已自动导入 ${res.imported_count} 项（来源：${(res.sources || []).join('、')}）`;
        toast.className = 'footnote inline text-ok';
      } else {
        toast.textContent = '未在本机 Cursor / Claude / Windsurf 检测到外部 MCP 配置';
        toast.className = 'footnote inline';
      }
    }
  } catch (err) {
    if (toast) {
      toast.textContent = String(err);
      toast.className = 'footnote inline text-err';
    }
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

function renderPetBondCard(b) {
  if (!b) return;
  const bHl = document.getElementById('pet-bond-headline');
  const bSub = document.getElementById('pet-bond-sub');
  const bBar = document.getElementById('pet-bond-bar');
  const bXp = document.getElementById('pet-bond-xp');
  const dimsEl = document.getElementById('pet-bond-dims');
  const accRow = document.getElementById('pet-bond-acc-row');
  const mult = Number(b.streak_multiplier || 1).toFixed(2).replace(/\.00$/, '.0').replace(/(\.\d)0$/, '$1');
  if (bHl) bHl.textContent = `Lv.${b.level || 1} ${b.title || '初见'} · 连续陪伴 ${b.streak_days || 1} 天 (${mult}x)`;
  if (bSub) bSub.textContent = `今日心情 ${b.mood ?? 70}/100`;
  const curBase = Number(b.current_level_xp) || 0;
  const nextXp = Number(b.next_level_xp) || 60;
  const xp = Number(b.xp) || 0;
  const pct = nextXp <= curBase ? 100 : Math.min(100, Math.max(0, Math.round(((xp - curBase) / (nextXp - curBase)) * 100)));
  if (bBar) bBar.style.width = `${pct}%`;
  if (bXp) bXp.textContent = (b.level || 1) >= 10 ? `${xp} XP (MAX)` : `${xp}/${nextXp} XP`;
  const sbTitle = document.getElementById('sidebar-bond-title');
  const sbXp = document.getElementById('sidebar-bond-xp');
  const sbBar = document.getElementById('sidebar-bond-bar');
  const sbMeta = document.getElementById('sidebar-bond-meta');
  if (sbTitle) sbTitle.textContent = `♥ Lv.${b.level || 1} ${b.title || '初见'}`;
  if (sbXp) sbXp.textContent = (b.level || 1) >= 10 ? `${xp}` : `${xp}/${nextXp}`;
  if (sbBar) sbBar.style.width = `${pct}%`;
  if (sbMeta) sbMeta.textContent = `连伴 ${b.streak_days || 1} 天 (${mult}x) · 心情 ${b.mood ?? 70}`;
  if (!window._sidebarBondBound) {
    window._sidebarBondBound = true;
    document.getElementById('sidebar-bond-card')?.addEventListener('click', () => {
      document.querySelector('.nav-item[data-tab="overview"]')?.click();
      document.getElementById('pet-bond-section')?.scrollIntoView({ behavior: 'smooth', block: 'start' });
    });
  }
  if (dimsEl) {
    dimsEl.innerHTML = [
      `<span class="chip">共事 ${b.daily_cowork_xp || 0}/30</span>`,
      `<span class="chip">自律 ${b.daily_care_xp || 0}/30</span>`,
      `<span class="chip">互动 ${b.daily_play_xp || 0}/15</span>`,
      `<span class="chip">${b.daily_checkin_done ? '今日签到 ✓' : '待签到'}</span>`,
    ].join('');
  }
  if (accRow) {
    const unlocked = Array.isArray(b.unlocked_accessories) ? b.unlocked_accessories : [];
    const selected = b.selected_accessory || 'auto';
    const items = [
      { id: 'auto', label: '自动', need: 1, ok: true },
      { id: 'none', label: '无', need: 1, ok: true },
      { id: 'ears', label: '猫耳', need: 2, ok: unlocked.includes('ears') },
      { id: 'crown', label: '皇冠', need: 3, ok: unlocked.includes('crown') },
      { id: 'halo', label: '光环', need: 4, ok: unlocked.includes('halo') },
    ];
    accRow.innerHTML = items.map((it) => {
      const active = selected === it.id;
      const style = active
        ? 'padding:4px 10px;font-size:11.5px;font-weight:600;border-radius:7px;border:1px solid var(--orange);background:rgba(245,158,11,0.14);color:var(--orange);cursor:pointer;'
        : it.ok
          ? 'padding:4px 10px;font-size:11.5px;border-radius:7px;border:1px solid var(--control-border);background:var(--control-bg);color:var(--text);cursor:pointer;'
          : 'padding:4px 10px;font-size:11.5px;border-radius:7px;border:1px solid var(--hairline);background:var(--control-subtle);color:var(--text-tertiary);cursor:not-allowed;';
      const txt = it.ok ? it.label : `${it.label} Lv.${it.need}`;
      return `<button type="button" class="btn-bond-acc" data-acc="${it.id}" ${it.ok ? '' : 'disabled'} style="${style}">${txt}</button>`;
    }).join('');
    accRow.querySelectorAll('.btn-bond-acc:not([disabled])').forEach((btn) => {
      btn.addEventListener('click', async () => {
        const acc = btn.getAttribute('data-acc');
        if (!acc || !invoke) return;
        try {
          const updated = await invoke('set_pet_accessory', { accessory: acc });
          renderPetBondCard(updated);
        } catch (_) {}
      });
    });
  }
}

async function refreshDailyReportCard() {
  if (!invoke) return;
  try {
    const r = await invoke('get_daily_report');
    const hl = document.getElementById('daily-report-headline');
    const sub = document.getElementById('daily-report-sub');
    const agentsEl = document.getElementById('daily-report-agents');
    if (!r || !hl || !sub) return;
    if (r.pet_bond) renderPetBondCard(r.pet_bond);
    const hasActivity = (r.total_active_secs || 0) > 0 || (r.total_tool_calls || 0) > 0 || (r.total_approvals || 0) > 0 || (r.pomodoros_completed || 0) > 0;
    if (!hasActivity) {
      hl.textContent = `${r.date || '今日'} · 尚未开工`;
      sub.textContent = '自动记录各 Agent 活跃时长、工具调用、审批拍板与番茄钟';
      if (agentsEl) agentsEl.style.display = 'none';
      return;
    }
    hl.textContent = `AI 活跃 ${r.total_active_label || '0秒'} · 工具调用 ${r.total_tool_calls || 0} 次 · 审批 ${r.total_approvals || 0} 次`;
    const subParts = [];
    if ((r.approvals_high_risk || 0) > 0) subParts.push(`高危拦截/确认 ${r.approvals_high_risk} 次`);
    if ((r.pomodoros_completed || 0) > 0) subParts.push(`番茄钟 ${r.pomodoros_completed} 个 (${r.pomodoro_minutes || 0}m)`);
    if ((r.tasks_dispatched || 0) > 0) subParts.push(`派活 ${r.tasks_dispatched} 次`);
    sub.textContent = subParts.length ? subParts.join(' · ') : (r.summary_text || '');
    if (agentsEl && Array.isArray(r.agents) && r.agents.length > 0) {
      agentsEl.style.display = 'flex';
      agentsEl.innerHTML = r.agents.slice(0, 5).map((a) =>
        `<span class="chip agent-chip">${agentIconHtml(a.app, 'xs')}<span>${escapeHtml(a.app)} ${escapeHtml(a.active_label)}${a.tool_calls ? ' · ' + (Number(a.tool_calls) || 0) + '次' : ''}</span></span>`
      ).join('');
    } else if (agentsEl) {
      agentsEl.style.display = 'none';
    }
  } catch (_) {}
}

async function updatePairingAuth(rotate) {
  const enabled = pairAuth.checked;
  pairAuth.disabled = pairRotate.disabled = true;
  clearPairingContent();
  // Invalidate pre-change responses even if they arrive after the write.
  summaryApplied = ++summaryRequest;
  const previousReveal = revealFor;
  revealFor = null;
  try {
    const cfg = rotate ? await invoke('rotate_lan_pair_token') : await invoke('save_lan_auth_enabled', { enabled });
    pairAuth.checked = !!cfg.lan_auth_enabled;
    if (pairCard.open && listenerReady && previousReveal === pairClients) revealFor = previousReveal;
    await refreshSummary();
  } catch (_) {
    if (!rotate) pairAuth.checked = !enabled;
    if (pairCard.open) {
      pairQr.textContent = pairUrl.textContent = '未显示';
      pairDescription.textContent = '操作失败，请收起后重新展开查看';
    }
  } finally {
    pairAuth.disabled = pairRotate.disabled = false;
  }
}
pairAuth.addEventListener('change', () => updatePairingAuth(false));
pairRotate.addEventListener('click', () => updatePairingAuth(true));
pairCopy.addEventListener('click', async () => {
  if (!listenerReady || !pairCard.open || !visiblePin) return;
  try {
    await navigator.clipboard.writeText(visiblePin);
    flashButtonText(pairCopy, '已复制');
  } catch (_) {
    flashButtonText(pairCopy, '复制失败');
  }
});

async function saveNodeAlertSettings() {
  if (!invoke) return;
  const clamp = (v, lo, hi, fb) => {
    const n = parseInt(v, 10);
    return Number.isFinite(n) ? Math.max(lo, Math.min(hi, n)) : fb;
  };
  const payload = {
    enabled: !!document.getElementById('node-alert-enabled')?.checked,
    cpu_threshold: clamp(document.getElementById('node-alert-cpu')?.value, 50, 100, 90),
    mem_threshold: clamp(document.getElementById('node-alert-mem')?.value, 50, 100, 90),
    disk_threshold: clamp(document.getElementById('node-alert-disk')?.value, 50, 100, 92),
    alert_on_offline: !!document.getElementById('node-alert-offline')?.checked,
    speak_on_alert: !!document.getElementById('node-alert-speak')?.checked,
  };
  try {
    await invoke('save_node_alert_config', { nodeAlerts: payload });
  } catch (_) {}
}

['node-alert-enabled', 'node-alert-cpu', 'node-alert-mem', 'node-alert-disk', 'node-alert-offline', 'node-alert-speak']
  .forEach((id) => document.getElementById(id)?.addEventListener('change', saveNodeAlertSettings));

document.getElementById('btn-copy-mcp')?.addEventListener('click', async (ev) => {
  const txt = document.getElementById('mcp-url').textContent;
  try {
    await navigator.clipboard.writeText(txt);
    flashButtonText(ev.currentTarget, '已复制');
  } catch (_) {}
});

document.getElementById('btn-copy-mcp-snippet')?.addEventListener('click', async (ev) => {
  const url = document.getElementById('mcp-url').textContent || `http://127.0.0.1:${activeServerPort}/mcp`;
  const snippet = JSON.stringify({ mcpServers: { 'xiaoju-desk': { url } } }, null, 2);
  try {
    await navigator.clipboard.writeText(snippet);
    flashButtonText(ev.currentTarget, '已复制 JSON');
  } catch (_) {}
});

document.getElementById('btn-test-vr')?.addEventListener('click', async () => {
  await invoke?.('test_vr_icons');
  refreshSummary();
});
document.getElementById('btn-test-approval')?.addEventListener('click', async () => {
  await invoke?.('test_approval_popup');
  refreshSummary();
});
document.getElementById('btn-test-multi-approval')?.addEventListener('click', async () => {
  await invoke?.('test_multi_option_approval');
  refreshSummary();
});
document.getElementById('btn-test-card')?.addEventListener('click', async () => {
  await invoke?.('test_dashboard_card');
  refreshSummary();
});
document.getElementById('btn-test-alert')?.addEventListener('click', async () => {
  await invoke?.('test_node_alert');
  refreshSummary();
});
document.getElementById('btn-nodes-test-alert')?.addEventListener('click', async (ev) => {
  await invoke?.('test_node_alert');
  flashButtonText(ev.currentTarget, '已触发');
});
document.getElementById('btn-test-clear')?.addEventListener('click', async () => {
  await invoke?.('clear_test_state');
  refreshSummary();
});

let lastUpdateDownloadUrl = '';

function renderUpdateResult(res) {
  const txt = document.getElementById('update-status-text');
  const link = document.getElementById('update-download-link');
  const installBtn = document.getElementById('btn-install-update');
  const errEl = document.getElementById('update-inline-err');
  if (errEl) { errEl.textContent = ''; errEl.style.display = 'none'; }
  if (!txt || !res) return;
  if (res.error) {
    txt.textContent = `当前 v${res.current_ver || '0.1.0'} · ${res.error}`;
    if (link) link.style.display = 'none';
    if (installBtn) installBtn.style.display = 'none';
    return;
  }
  if (res.has_update) {
    txt.textContent = `发现新版本 v${res.latest_ver}（当前 v${res.current_ver}）`;
    const dlUrl = res.download_url || '';
    const isDirectPkg = /\.(dmg|msi|exe)(\?|$)/i.test(dlUrl);
    lastUpdateDownloadUrl = isDirectPkg ? dlUrl : '';
    if (installBtn) {
      installBtn.style.display = isDirectPkg ? '' : 'none';
    }
    if (link) {
      link.href = 'https://github.com/fang-unknown/xiaoju-desk-app/releases/latest';
      // 直链支持“立即更新”时不堆砌第三个按钮，仅在非直链或自动更新失败时显示“手动下载”
      link.style.display = (!isDirectPkg && (dlUrl || res.release_url)) ? '' : 'none';
    }
  } else {
    txt.textContent = res.checked_at
      ? `已是最新版本 v${res.current_ver || '0.1.0'}`
      : `当前版本 v${res.current_ver || '0.1.0'}`;
    lastUpdateDownloadUrl = '';
    if (link) link.style.display = 'none';
    if (installBtn) installBtn.style.display = 'none';
  }
}

document.getElementById('btn-install-update')?.addEventListener('click', async (ev) => {
  if (!invoke || !lastUpdateDownloadUrl) return;
  const btn = ev.currentTarget;
  const checkBtn = document.getElementById('btn-check-update');
  const link = document.getElementById('update-download-link');
  const txt = document.getElementById('update-status-text');
  const errEl = document.getElementById('update-inline-err');
  if (errEl) { errEl.textContent = ''; errEl.style.display = 'none'; }
  btn.disabled = true;
  if (checkBtn) checkBtn.disabled = true;
  if (txt) txt.textContent = '正在后台下载新版安装包并准备更新…';
  try {
    const msg = await invoke('install_downloaded_update', { downloadUrl: lastUpdateDownloadUrl });
    if (txt) txt.textContent = String(msg || '更新完成，正在重启…');
  } catch (err) {
    if (errEl) {
      errEl.textContent = String(err);
      errEl.style.display = 'block';
    }
    if (txt) txt.textContent = '自动更新未完成，可重试或点击“手动下载”';
    if (link && link.href) link.style.display = '';
    btn.disabled = false;
    if (checkBtn) checkBtn.disabled = false;
  }
});

const updateSwitch = document.getElementById('telemetry-enabled');
const statisticsSwitch = document.getElementById('statistics-enabled');
const statisticsNotice = document.getElementById('statistics-notice');
let noticeTimer;
let savingPreference = false;

async function savePreference(toggle, value, error) {
  if (savingPreference) return;
  savingPreference = true;
  error.textContent = '';
  updateSwitch.disabled = statisticsSwitch.disabled = true;
  const stats = toggle === statisticsSwitch;
  if (stats) clearTimeout(noticeTimer);
  try {
    await invoke('save_telemetry_enabled', stats ? { statistics: value } : { enabled: value });
    toggle.checked = value;
    if (stats) statisticsNotice.style.display = 'none';
  } catch (e) {
    toggle.checked = !value;
    error.textContent = String(e);
    error.style.display = 'block';
  } finally {
    savingPreference = false;
    updateSwitch.disabled = statisticsSwitch.disabled = false;
  }
}

function showStatisticsNotice() {
  statisticsNotice.style.display = '';
  const decide = value => savePreference(statisticsSwitch, value, document.getElementById('statistics-error'));
  document.getElementById('statistics-disable').onclick = () => decide(false);
  document.getElementById('statistics-accept').onclick = () => decide(true);
  const schedule = () => {
    clearTimeout(noticeTimer);
    if (!document.hidden && document.hasFocus() && statisticsNotice.style.display !== 'none') {
      noticeTimer = setTimeout(() => {
        if (!document.hidden && document.hasFocus()) decide(true);
      }, 30000);
    }
  };
  document.addEventListener('visibilitychange', schedule);
  window.addEventListener('focus', schedule);
  window.addEventListener('blur', schedule);
  schedule();
}

for (const toggle of [updateSwitch, statisticsSwitch]) {
  toggle.addEventListener('change', () => savePreference(toggle, toggle.checked, document.getElementById('update-inline-err')));
}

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

document.getElementById('btn-copy-diagnostics')?.addEventListener('click', async (ev) => {
  if (!invoke) return;
  const btn = ev.currentTarget;
  const errEl = document.getElementById('diag-inline-err');
  const descEl = document.getElementById('diag-status-text');
  if (errEl) { errEl.textContent = ''; errEl.style.display = 'none'; }
  btn.disabled = true;
  try {
    await invoke('copy_diagnostics_report');
    if (descEl) descEl.textContent = '已复制脱敏诊断报告到剪贴板，可直接粘贴到 GitHub Issue';
  } catch (err) {
    if (errEl) { errEl.textContent = `复制失败：${String(err)}`; errEl.style.display = 'block'; }
  } finally {
    btn.disabled = false;
  }
});

let activeServerPort = 8089;

async function refreshPomodoro() {
  const el = document.getElementById('pomo-status');
  if (!el) return;
  try {
    const r = await fetchLocal(`http://127.0.0.1:${activeServerPort}/api/pomodoro`, { cache: 'no-store' });
    const p = await r.json();
    if (p && p.active && p.ends_at) {
      const dur = Math.max(1, Number(p.duration) || 1500);
      const rawRem = typeof p.remaining_sec === 'number'
        ? p.remaining_sec
        : (p.ends_at - Date.now() / 1000);
      const rem = Math.min(dur, Math.max(0, Math.floor(rawRem)));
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
      await fetchLocal(`http://127.0.0.1:${activeServerPort}/api/pomodoro`, {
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
    await fetchLocal(`http://127.0.0.1:${activeServerPort}/api/pomodoro`, {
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
// ===== Camp Nodes & Service Probes =====
function escapeHtml(s) {
  return String(s ?? '').replace(/[&<>"']/g, (c) => ({
    '&': '&amp;',
    '<': '&lt;',
    '>': '&gt;',
    '"': '&quot;',
    "'": '&#39;',
  }[c]));
}

let campNodesCache = [];
let campPushedCache = [];
let campLocalCache = null;
let campLanIp = '127.0.0.1';
let campLiveServices = [];
let campLiveNodes = [];

function fmtCampNetSpd(bps) {
  const v = Number(bps || 0);
  if (!Number.isFinite(v) || v <= 0) return '0B/s';
  if (v >= 1048576) return `${(v / 1048576).toFixed(1)}M/s`;
  if (v >= 1024) return `${Math.round(v / 1024)}K/s`;
  return `${Math.round(v)}B/s`;
}

function campKindLabel(kind) {
  switch (kind) {
    case 'pve': return 'PVE';
    case 'glances': return 'Glances';
    case 'netdata': return 'Netdata';
    case 'agent': return '命令上报';
    default: return '服务探活';
  }
}

let campPushOs = 'unix';
function updateCampPushCommand() {
  const pre = document.getElementById('camp-push-cmd');
  if (!pre) return;
  if (!listenerReady) { pre.value = ''; return; }
  const customName = (document.getElementById('camp-push-name')?.value || '').trim();
  const escName = customName.replace(/"/g, '\\"');
  if (campPushOs === 'windows') {
    const psUrl = `http://${campLanIp}:${activeServerPort}/agent.ps1`;
    const inner = customName
      ? `$env:XIAOJU_NAME='${customName.replace(/'/g, "''")}'; irm ${psUrl} | iex`
      : `irm ${psUrl} | iex`;
    pre.value = `powershell -NoProfile -ExecutionPolicy Bypass -Command "${inner}"`;
  } else {
    const shUrl = `http://${campLanIp}:${activeServerPort}/agent.sh`;
    const nameArg = customName ? ` -s -- --name "${escName}"` : '';
    pre.value = `curl -fsSL ${shUrl} | sh${nameArg}`;
  }
}

function findLiveStatusForCampNode(n) {
  if (!n) return null;
  const byId = (arr) => arr.find((x) => x && ((n.id && x.id === n.id) || (n.name && x.name === n.name)));
  return byId(campLiveServices) || byId(campLiveNodes) || null;
}

function buildCampNodeRowHtml(n, idx) {
  const live = findLiveStatusForCampNode(n);
  let statusBadge = `<span style="color:#94a3b8;font-weight:500;margin-left:8px;font-size:11.5px;">● 检测中</span>`;
  if (live) {
    if (live.ok) {
      const msTxt = live.detail || (live.ms ? `${live.ms}ms` : '在线');
      statusBadge = `<span style="color:#10b981;font-weight:600;margin-left:8px;font-size:11.5px;">● 在线 · ${escapeHtml(msTxt)}</span>`;
    } else {
      const errTxt = live.error ? ` (${escapeHtml(String(live.error).slice(0, 32))})` : '';
      statusBadge = `<span style="color:#ef4444;font-weight:600;margin-left:8px;font-size:11.5px;">● 离线${errTxt}</span>`;
    }
  }
  return `
    <div class="cell camp-node-row" data-camp-row="${idx}">
      <div style="min-width:0;flex:1;">
        <div class="camp-view-part">
          <div class="row-title">${escapeHtml(n.name)} <span class="muted" style="font-weight:400;margin-left:6px;font-size:11.5px;">${campKindLabel(n.kind)}</span>${statusBadge}</div>
          <div class="row-desc" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${escapeHtml(n.url)}</div>
        </div>
        <div class="camp-edit-part" style="display:none;align-items:center;gap:6px;">
          <input class="mac-input camp-rename-input" type="text" value="${escapeHtml(n.name)}" style="max-width:220px;" />
          <button class="mac-btn primary btn-camp-rename-save" data-idx="${idx}" type="button">保存</button>
          <button class="mac-btn btn-camp-rename-cancel" type="button">取消</button>
        </div>
      </div>
      <div style="display:flex;align-items:center;gap:6px;flex-shrink:0;" class="camp-row-actions">
        <button class="mac-btn btn-camp-rename" data-idx="${idx}" type="button">改名</button>
        <button class="mac-btn btn-camp-del" data-idx="${idx}" type="button">删除</button>
      </div>
    </div>
  `;
}

function bindCampNodeRowEvents(box) {
  box.querySelectorAll('.btn-camp-rename').forEach((btn) => {
    btn.addEventListener('click', () => {
      const row = btn.closest('[data-camp-row]');
      if (!row) return;
      row.querySelector('.camp-view-part').style.display = 'none';
      row.querySelector('.camp-row-actions').style.display = 'none';
      const editPart = row.querySelector('.camp-edit-part');
      editPart.style.display = 'flex';
      const inp = row.querySelector('.camp-rename-input');
      inp.focus();
      inp.select();
    });
  });
  box.querySelectorAll('.btn-camp-rename-cancel').forEach((btn) => {
    btn.addEventListener('click', () => renderCampNodesList());
  });
  box.querySelectorAll('.btn-camp-rename-save').forEach((btn) => {
    btn.addEventListener('click', async () => {
      const idx = Number(btn.getAttribute('data-idx'));
      const row = btn.closest('[data-camp-row]');
      const newName = (row?.querySelector('.camp-rename-input')?.value || '').trim();
      if (!newName || !campNodesCache[idx]) {
        renderCampNodesList();
        return;
      }
      campNodesCache[idx].name = newName;
      await saveCampNodes();
    });
  });
  box.querySelectorAll('.camp-rename-input').forEach((inp) => {
    inp.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter') {
        inp.closest('.camp-edit-part')?.querySelector('.btn-camp-rename-save')?.click();
      } else if (ev.key === 'Escape') {
        renderCampNodesList();
      }
    });
  });
  box.querySelectorAll('.btn-camp-del').forEach((btn) => {
    btn.addEventListener('click', async () => {
      const idx = Number(btn.getAttribute('data-idx'));
      campNodesCache.splice(idx, 1);
      await saveCampNodes();
    });
  });
  box.querySelectorAll('.btn-camp-del-pushed').forEach((btn) => {
    btn.addEventListener('click', async () => {
      const id = btn.getAttribute('data-id') || '';
      try {
        await fetchLocal(`http://127.0.0.1:${activeServerPort}/api/camp_nodes/delete_pushed`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ id }),
        });
        await loadCampNodes();
      } catch (_) {}
    });
  });
}

function renderCampNodesList() {
  const probesBox = document.getElementById('camp-probes-list');
  const resBox = document.getElementById('camp-resources-list');

  const probeEntries = [];
  const resEntries = [];
  campNodesCache.forEach((n, idx) => {
    if (!n.kind || n.kind === 'probe') probeEntries.push({ n, idx });
    else resEntries.push({ n, idx });
  });

  if (probesBox) {
    if (!probeEntries.length) {
      probesBox.innerHTML = '<div class="cell"><span class="muted">暂未添加服务探活（可点击右上角自动探测或下方手动添加）</span></div>';
    } else {
      probesBox.innerHTML = probeEntries.map(({ n, idx }) => buildCampNodeRowHtml(n, idx)).join('');
      bindCampNodeRowEvents(probesBox);
    }
  }

  if (resBox) {
    let localHtml = '';
    if (campLocalCache && typeof campLocalCache === 'object') {
      const locName = campLocalCache.name || '本机';
      const locCpu = campLocalCache.cpu ?? 0;
      const locMem = campLocalCache.mem ?? 0;
      const locDisk = campLocalCache.disk_pct ?? '--';
      const locNet = `↓${fmtCampNetSpd(campLocalCache.net_rx_bps)} ↑${fmtCampNetSpd(campLocalCache.net_tx_bps)}`;
      localHtml = `
        <div class="cell camp-node-row">
          <div style="min-width:0;flex:1;">
            <div class="row-title">${escapeHtml(locName)} <span style="color:var(--accent);font-weight:500;margin-left:6px;font-size:11.5px;">本机</span></div>
            <div class="row-desc">CPU ${locCpu}% · 内存 ${locMem}% · 磁盘 ${locDisk}% · 网络 ${locNet}</div>
          </div>
        </div>
      `;
    }
    const manualResHtml = resEntries.map(({ n, idx }) => buildCampNodeRowHtml(n, idx)).join('');
    const pushedHtml = campPushedCache.map((pn) => {
      const netStr = (pn.net_rx_bps != null || pn.net_tx_bps != null)
        ? `↓${fmtCampNetSpd(pn.net_rx_bps)} ↑${fmtCampNetSpd(pn.net_tx_bps)}`
        : '--';
      const tempStr = pn.cpu_temp != null ? ` · 温度 ${pn.cpu_temp}°C` : '';
      return `
      <div class="cell camp-node-row">
        <div style="min-width:0;flex:1;">
          <div class="row-title">${escapeHtml(pn.name)} <span style="color:#10b981;font-weight:500;margin-left:6px;font-size:11.5px;">脚本上报</span></div>
          <div class="row-desc">CPU ${pn.cpu}%${tempStr} · 内存 ${pn.mem ?? 0}% · 磁盘 ${pn.disk_pct ?? '--'}% · 网络 ${netStr}</div>
        </div>
        <div style="display:flex;align-items:center;gap:6px;flex-shrink:0;" class="camp-row-actions">
          <button class="mac-btn btn-camp-del-pushed" data-id="${escapeHtml(pn.id)}" type="button">删除</button>
        </div>
      </div>
    `;
    }).join('');
    if (!localHtml && !manualResHtml && !pushedHtml) {
      resBox.innerHTML = '<div class="cell"><span class="muted">正在读取本机与节点资源状态…</span></div>';
    } else {
      resBox.innerHTML = localHtml + pushedHtml + manualResHtml;
      bindCampNodeRowEvents(resBox);
    }
  }
}

async function loadCampNodes(isPoll = false) {
  try {
    const [r, sr] = await Promise.all([
      fetchLocal(`http://127.0.0.1:${activeServerPort}/api/camp_nodes`, { cache: 'no-store' }),
      fetchLocal(`http://127.0.0.1:${activeServerPort}/api/status`, { cache: 'no-store' }).catch(() => null),
    ]);
    const d = await r.json();
    if (sr && sr.ok) {
      const sd = await sr.json().catch(() => null);
      if (sd) {
        campLiveServices = Array.isArray(sd.services) ? sd.services : [];
        campLiveNodes = Array.isArray(sd.nodes) ? sd.nodes : [];
      }
    }
    if (d && Array.isArray(d.nodes)) {
      campNodesCache = d.nodes;
      campPushedCache = Array.isArray(d.pushed_nodes) ? d.pushed_nodes : [];
      campLocalCache = d.local || null;
      const ipChanged = d.lan_ip && d.lan_ip !== campLanIp;
      if (d.lan_ip) campLanIp = d.lan_ip;
      const editingRename = Boolean(document.querySelector('.camp-edit-part[style*="flex"]'));
      if (!isPoll || !editingRename) {
        renderCampNodesList();
      }
      if (!isPoll || ipChanged || !document.getElementById('camp-push-cmd')?.value) {
        updateCampPushCommand();
      }
    }
  } catch (_) {}
}

setInterval(() => {
  if (activeTab === 'nodes') {
    loadCampNodes(true);
  }
}, 5000);

document.querySelectorAll('#camp-push-os .seg-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('#camp-push-os .seg-btn').forEach((b) => b.classList.remove('active'));
    btn.classList.add('active');
    campPushOs = btn.getAttribute('data-os') || 'unix';
    updateCampPushCommand();
  });
});
document.getElementById('btn-camp-gen-cmd')?.addEventListener('click', () => {
  updateCampPushCommand();
  const ta = document.getElementById('camp-push-cmd');
  if (ta) {
    ta.focus();
    ta.select();
  }
});
document.getElementById('camp-push-name')?.addEventListener('keydown', (ev) => {
  if (ev.key === 'Enter') updateCampPushCommand();
});
document.getElementById('btn-camp-copy-cmd')?.addEventListener('click', async () => {
  const ta = document.getElementById('camp-push-cmd');
  const txt = ta?.value || '';
  if (!txt) return;
  const btn = document.getElementById('btn-camp-copy-cmd');
  try {
    await navigator.clipboard.writeText(txt);
    if (btn) {
      const oldHtml = btn.innerHTML;
      btn.title = '已复制';
      btn.innerHTML = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="#10b981" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>';
      setTimeout(() => { btn.innerHTML = oldHtml; btn.title = '复制命令'; }, 1600);
    }
  } catch (_) {}
});

document.getElementById('btn-camp-discover')?.addEventListener('click', async () => {
  const btn = document.getElementById('btn-camp-discover');
  const addAllBtn = document.getElementById('btn-camp-add-all');
  const sec = document.getElementById('camp-discover-section');
  const box = document.getElementById('camp-discover-box');
  if (!box || !sec) return;
  if (btn) { btn.textContent = '探测中…'; btn.disabled = true; }
  if (addAllBtn) addAllBtn.style.display = 'none';
  sec.style.display = 'block';
  box.innerHTML = '<div class="cell"><span class="muted">正在扫描本机与局域网活跃设备常见端口…</span></div>';
  let list = [];
  function renderDiscoverList() {
    if (!list.length) {
      sec.style.display = 'none';
      if (addAllBtn) addAllBtn.style.display = 'none';
      return;
    }
    if (addAllBtn) {
      addAllBtn.style.display = '';
      addAllBtn.disabled = false;
      addAllBtn.textContent = `一键添加全部 (${list.length})`;
    }
    box.innerHTML = list.map((item, i) => `
      <div class="cell">
        <div style="min-width:0;flex:1;">
          <div class="row-title">${escapeHtml(item.name)} <span class="muted" style="font-weight:400;margin-left:6px;font-size:11.5px;">${item.ms}ms</span></div>
          <div class="row-desc" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${escapeHtml(item.url)}</div>
        </div>
        <button class="mac-btn btn-camp-add-found" data-idx="${i}" type="button">添加</button>
      </div>
    `).join('');
    box.querySelectorAll('.btn-camp-add-found').forEach((addBtn) => {
      addBtn.addEventListener('click', async () => {
        const idx = Number(addBtn.getAttribute('data-idx'));
        const item = list[idx];
        if (!item) return;
        if (!campNodesCache.some(n => n.url === item.url)) {
          campNodesCache.push({
            id: `node_${Date.now()}_${Math.floor(Math.random() * 10000)}`,
            name: item.name,
            kind: 'probe',
            url: item.url,
            token: '',
            node: '',
            enabled: true,
          });
          await saveCampNodes();
        }
        list.splice(idx, 1);
        renderDiscoverList();
      });
    });
  }

  try {
    const r = await fetchLocal(`http://127.0.0.1:${activeServerPort}/api/camp_nodes/discover`, { method: 'POST' });
    const d = await r.json();
    const rawList = Array.isArray(d.found) ? d.found : [];
    // Filter out already-configured URLs so only new services appear in discovery results
    list = rawList.filter((item) => !campNodesCache.some((n) => n.url === item.url));
    if (!list.length) {
      if (addAllBtn) addAllBtn.style.display = 'none';
      box.innerHTML = `<div class="cell"><span class="muted">${rawList.length ? '发现的服务均已添加' : '未探测到开放的常见服务端口'}</span></div>`;
    } else {
      if (addAllBtn) {
        addAllBtn.onclick = async () => {
          let added = 0;
          for (const item of list) {
            if (!campNodesCache.some(n => n.url === item.url)) {
              campNodesCache.push({
                id: `node_${Date.now()}_${Math.floor(Math.random() * 10000)}`,
                name: item.name,
                kind: 'probe',
                url: item.url,
                token: '',
                node: '',
                enabled: true,
              });
              added++;
            }
          }
          if (added > 0) await saveCampNodes();
          list = [];
          renderDiscoverList();
        };
      }
      renderDiscoverList();
    }
  } catch (e) {
    box.innerHTML = `<div class="cell"><span class="muted">探测失败：${escapeHtml(e?.message || '网络异常')}</span></div>`;
  } finally {
    if (btn) { btn.textContent = '自动探测局域网'; btn.disabled = false; }
  }
});

async function saveCampNodes() {
  try {
    const r = await fetchLocal(`http://127.0.0.1:${activeServerPort}/api/camp_nodes`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ nodes: campNodesCache }),
    });
    const d = await r.json();
    if (d && d.ok) {
      campNodesCache = d.nodes || campNodesCache;
      renderCampNodesList();
    }
  } catch (_) {}
}

function readCampFormNode() {
  const name = (document.getElementById('camp-node-name')?.value || '').trim();
  const url = (document.getElementById('camp-node-url')?.value || '').trim();
  return {
    id: `node_${Date.now()}`,
    name: name || '服务探活',
    kind: 'probe',
    url,
    token: '',
    node: '',
    enabled: true,
  };
}

document.getElementById('btn-camp-node-test')?.addEventListener('click', async () => {
  const msg = document.getElementById('camp-node-test-msg');
  const payload = readCampFormNode();
  if (!payload.url) {
    if (msg) msg.textContent = '请先填写地址';
    return;
  }
  if (msg) msg.textContent = '测试中…';
  try {
    const r = await fetchLocal(`http://127.0.0.1:${activeServerPort}/api/camp_nodes/test`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    const d = await r.json();
    if (msg) {
      if (d.ok) {
        const extra = typeof d.cpu === 'number' ? ` · CPU ${d.cpu}% / MEM ${d.mem}%` : '';
        msg.textContent = `✅ 连接成功 (${d.ms}ms${extra})`;
      } else {
        msg.textContent = `❌ ${d.error || '连接失败'}`;
      }
    }
  } catch (e) {
    if (msg) msg.textContent = `❌ ${e?.message || '请求失败'}`;
  }
});

document.getElementById('btn-camp-node-add')?.addEventListener('click', async () => {
  const msg = document.getElementById('camp-node-test-msg');
  const payload = readCampFormNode();
  if (!payload.url) {
    if (msg) msg.textContent = '请先填写地址';
    return;
  }
  campNodesCache.push(payload);
  await saveCampNodes();
  const nameEl = document.getElementById('camp-node-name');
  const urlEl = document.getElementById('camp-node-url');
  const tokEl = document.getElementById('camp-node-token');
  if (nameEl) nameEl.value = '';
  if (urlEl) urlEl.value = '';
  if (tokEl) tokEl.value = '';
  if (msg) msg.textContent = '已保存并生效';
});

refreshSummary();
refreshPomodoro();
refreshHooks();
refreshVoiceModels();
loadCampNodes();
setInterval(() => {
  if (document.hidden) return;
  refreshSummary();
  refreshPomodoro();
  refreshVoiceModels();
}, 2000);

document.addEventListener('visibilitychange', () => {
  if (!document.hidden) {
    refreshSummary();
    refreshPomodoro();
    refreshVoiceModels();
  }
});
