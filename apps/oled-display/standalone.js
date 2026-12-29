// XiaoJu Desk Standalone Mobile Suite:
// 1. Local Pomodoro (reuses OLED Pomodoro stage + cat peek + haptic/chime)
// 2. Ambient Audio Visualizer (native AmbientAudioMeter FFT or Web Audio fallback)
// 3. Minimal Frosted Settings Sheet (theme color, brightness, burn-in/night dim, manual desktop URL)
// 4. Phone Battery/Charging Sync + Bedside StandBy Clock (auto-night or manual)
// 5. Standalone AI Voice & Text Assistant (local fast intents + OpenAI-compatible LLM + native/web TTS)
// 6. Standalone Pixel Cat Camp Monitor (phone hardware stats + optional direct LAN service health probes)
// 7. Periodic Hydration Reminder (daytime timer triggering pixel-cat water-cup animation)
// 8. Android Local Media Stage Permission Entry + Motion/Shake/Face-Down Physical Interaction
(function () {
  const STORAGE_KEY = 'xiaoju_standalone_cfg_v1';
  const THEME_PRESETS = [
    { hex: '#29e3ff', name: '冰川蓝' },
    { hex: '#3b82f6', name: '晴空蓝' },
    { hex: '#ff9f0a', name: '琥珀橘' },
    { hex: '#ff6b9d', name: '樱花粉' },
    { hex: '#34d399', name: '翡翠绿' },
    { hex: '#c084fc', name: '极光紫' },
  ];

  function loadCfg() {
    try {
      const raw = JSON.parse(localStorage.getItem(STORAGE_KEY) || '{}');
      return {
        themeColor: raw.themeColor || '',
        brightness: typeof raw.brightness === 'number' ? raw.brightness : -1,
        ambientOn: !!raw.ambientOn,
        standbyClock: !!raw.standbyClock,
        clockStyle: raw.clockStyle === 'flip' ? 'flip' : 'analog',
        // Migrate old default (which used to auto-save true) back to false unless user explicitly enabled it
        autoNightClock: raw.autoNightClockUserSet ? !!raw.autoNightClock : false,
        autoNightClockUserSet: !!raw.autoNightClockUserSet,
        nightStartHour: typeof raw.nightStartHour === 'number' ? raw.nightStartHour : 23,
        nightEndHour: typeof raw.nightEndHour === 'number' ? raw.nightEndHour : 7,
        pixelShift: raw.pixelShift !== false,
        nightDim: raw.nightDim !== false,
        manualUrl: raw.manualUrl || '',
        lastDesktopUrl: raw.lastDesktopUrl || '',
        llmBaseUrl: raw.llmBaseUrl || '',
        llmModel: raw.llmModel || 'deepseek-chat',
        llmApiKey: raw.llmApiKey || '',
        wakeEnabled: raw.wakeEnabled !== false,
        wakeWord: raw.wakeWord || '小橘',
        asrMode: raw.asrMode === 'online' ? 'online' : 'local',
        useCnMirror: raw.useCnMirror !== false,
        asrReuseLlm: raw.asrReuseLlm !== false,
        asrBaseUrl: raw.asrBaseUrl || '',
        asrApiKey: raw.asrApiKey || '',
        asrModel: raw.asrModel || '',
        ttsMode: raw.ttsMode === 'custom_api' ? 'custom_api' : 'builtin',
        ttsEngine: raw.ttsEngine || 'edge_tts',
        ttsVoice: raw.ttsVoice || 'zh-CN-XiaoxiaoNeural',
        ttsReuseLlm: raw.ttsReuseLlm !== false,
        ttsBaseUrl: raw.ttsBaseUrl || '',
        ttsApiKey: raw.ttsApiKey || '',
        ttsModel: raw.ttsModel || '',
        ttsCustomVoice: raw.ttsCustomVoice || '',
        hydrateOn: raw.hydrateOn !== false,
        hydrateMins: Number(raw.hydrateMins) || 60,
        motionOn: raw.motionOn !== false,
        faceDownSleep: raw.faceDownSleep !== false,
        campEndpoints: raw.campEndpoints || '',
        mcpServers: Array.isArray(raw.mcpServers) ? raw.mcpServers : [],
      };
    } catch (_) {
      return {
        themeColor: '',
        brightness: -1,
        ambientOn: false,
        standbyClock: false,
        clockStyle: 'analog',
        autoNightClock: false,
        autoNightClockUserSet: false,
        nightStartHour: 23,
        nightEndHour: 7,
        pixelShift: true,
        nightDim: true,
        manualUrl: '',
        lastDesktopUrl: '',
        llmBaseUrl: '',
        llmModel: 'deepseek-chat',
        llmApiKey: '',
        wakeEnabled: true,
        wakeWord: '小橘',
        asrMode: 'local',
        useCnMirror: true,
        asrReuseLlm: true,
        asrBaseUrl: '',
        asrApiKey: '',
        asrModel: '',
        ttsMode: 'builtin',
        ttsEngine: 'edge_tts',
        ttsVoice: 'zh-CN-XiaoxiaoNeural',
        ttsReuseLlm: true,
        ttsBaseUrl: '',
        ttsApiKey: '',
        ttsModel: '',
        ttsCustomVoice: '',
        hydrateOn: true,
        hydrateMins: 60,
        motionOn: true,
        faceDownSleep: true,
        campEndpoints: '',
        mcpServers: [],
      };
    }
  }

  const SECRET_FIELDS = ['llmApiKey', 'asrApiKey', 'ttsApiKey'];

  function hasNativeSecretStore() {
    return Boolean(
      window.XiaoJuNative &&
      typeof window.XiaoJuNative.saveSecret === 'function' &&
      typeof window.XiaoJuNative.loadSecret === 'function'
    );
  }

  let cfg = loadCfg();
  if (hasNativeSecretStore()) {
    let migrated = false;
    for (const k of SECRET_FIELDS) {
      try {
        const stored = String(window.XiaoJuNative.loadSecret(k) || '');
        if (stored) {
          cfg[k] = stored;
        } else if (cfg[k]) {
          // Migrate legacy plaintext key from localStorage into Android KeyStore / iOS Keychain
          if (window.XiaoJuNative.saveSecret(k, String(cfg[k]))) {
            migrated = true;
          }
        }
      } catch (_) {}
    }
    if (migrated) saveCfg();
  }

  function saveCfg() {
    try {
      const toStore = { ...cfg };
      if (hasNativeSecretStore()) {
        for (const k of SECRET_FIELDS) {
          try {
            if (window.XiaoJuNative.saveSecret(k, String(cfg[k] || ''))) {
              toStore[k] = '';
            }
          } catch (_) {}
        }
      }
      localStorage.setItem(STORAGE_KEY, JSON.stringify(toStore));
    } catch (_) {}
  }

  function isStandalone() {
    const mode = window.XiaoJuBridge?.getMode?.() || 'pwa';
    const base = window.XiaoJuBridge?.getApiBase?.() || '';
    if (window.XiaoJuNative) return mode === 'standalone';
    return mode === 'standalone' && !base;
  }

  // ===== 1. Local Pomodoro =====
  let localPomoTimer = null;
  function playSoftChime() {
    try {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return;
      const ac = new AC();
      const now = ac.currentTime;
      [880, 1174.66].forEach((freq, idx) => {
        const osc = ac.createOscillator();
        const gain = ac.createGain();
        osc.type = 'sine';
        osc.frequency.value = freq;
        gain.gain.setValueAtTime(0.001, now + idx * 0.14);
        gain.gain.exponentialRampToValueAtTime(0.12, now + idx * 0.14 + 0.02);
        gain.gain.exponentialRampToValueAtTime(0.001, now + idx * 0.14 + 0.25);
        osc.connect(gain);
        gain.connect(ac.destination);
        osc.start(now + idx * 0.14);
        osc.stop(now + idx * 0.14 + 0.26);
      });
      setTimeout(() => { try { ac.close(); } catch (_) {} }, 600);
    } catch (_) {}
  }

  function startLocalPomodoro(minutes, label = '专注') {
    const dur = Math.max(1, Math.min(180, Number(minutes) || 25)) * 60;
    const now = Date.now() / 1000;
    if (typeof window.D === 'object') {
      window.D.pomodoro = {
        active: true,
        label,
        duration: dur,
        started_at: now,
        ends_at: now + dur,
        local: true,
      };
    }
    window.XiaoJuBridge?.haptic?.('light');
    if (localPomoTimer) clearTimeout(localPomoTimer);
    localPomoTimer = setTimeout(() => {
      if (typeof window.D === 'object' && window.D.pomodoro?.local) {
        window.D.pomodoro = { active: false };
      }
      window.XiaoJuBridge?.haptic?.('heavy');
      playSoftChime();
      window.XiaoJuBridge?.speakText?.(`${label}时间到，休息一下吧。`);
      if (typeof window.P === 'object') {
        window.P.task_flash = {
          ts: Date.now() / 1000,
          app: 'pomodoro',
          title: '番茄钟完成',
          status: 'ok',
          summary: `${label} · 休息一下吧`,
        };
      }
      syncSheetControls();
    }, dur * 1000);
    syncSheetControls();
  }

  function stopLocalPomodoro() {
    if (localPomoTimer) {
      clearTimeout(localPomoTimer);
      localPomoTimer = null;
    }
    if (typeof window.D === 'object') {
      window.D.pomodoro = { active: false };
    }
    window.XiaoJuBridge?.haptic?.('light');
    syncSheetControls();
  }

  // ===== 1.5. Standalone Mobile Bond System (same 10-level curve & anti-farming caps) =====
  const BOND_KEY = 'xiaoju_standalone_bond_v1';
  const BOND_LEVELS = [
    [1, 0, '初见'],
    [2, 60, '熟络'],
    [3, 220, '贴贴好友'],
    [4, 520, '默契伙伴'],
    [5, 1000, '赛博拍档'],
    [6, 1700, '心有灵犀'],
    [7, 2700, '铁杆搭子'],
    [8, 4000, '星际旅伴'],
    [9, 5800, '灵魂共振'],
    [10, 8000, '橘座本尊'],
  ];
  function todayKeyLocal(offsetDays = 0) {
    const d = new Date(Date.now() + offsetDays * 86400000);
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
  }
  function streakMultLocal(days) {
    if (days >= 30) return 1.5;
    if (days >= 14) return 1.4;
    if (days >= 7) return 1.25;
    if (days >= 3) return 1.1;
    return 1.0;
  }
  function syncStandaloneBond(b) {
    let cur = BOND_LEVELS[0];
    let nextXp = BOND_LEVELS[1][1];
    for (let i = 0; i < BOND_LEVELS.length; i++) {
      if ((b.xp || 0) >= BOND_LEVELS[i][1]) {
        cur = BOND_LEVELS[i];
        nextXp = BOND_LEVELS[i + 1] ? BOND_LEVELS[i + 1][1] : cur[1];
      }
    }
    b.level = cur[0];
    b.title = cur[2];
    b.current_level_xp = cur[1];
    b.next_level_xp = nextXp;
    b.streak_multiplier = streakMultLocal(Math.max(1, b.streak_days || 1));
    b.has_sparkle = b.level >= 5;
    const unlocked = [];
    if (b.level >= 2) unlocked.push('ears');
    if (b.level >= 3) unlocked.push('crown');
    if (b.level >= 4) unlocked.push('halo');
    b.unlocked_accessories = unlocked;
    const highest = unlocked.length ? unlocked[unlocked.length - 1] : 'none';
    const sel = String(b.selected_accessory || 'auto').toLowerCase();
    if (sel === 'none') b.unlocked_accessory = 'none';
    else if (unlocked.includes(sel)) b.unlocked_accessory = sel;
    else { b.selected_accessory = 'auto'; b.unlocked_accessory = highest; }
    return b;
  }
  function loadStandaloneBond() {
    let b = null;
    try { b = JSON.parse(localStorage.getItem(BOND_KEY) || 'null'); } catch (_) {}
    if (!b || typeof b !== 'object') {
      b = {
        xp: 0, level: 1, title: '初见', mood: 70, streak_days: 1, last_active_day: '',
        daily_date: '', daily_cowork_xp: 0, daily_care_xp: 0, daily_play_xp: 0,
        daily_checkin_done: false, selected_accessory: 'auto', last_action_ts: {},
      };
    }
    const today = todayKeyLocal(0);
    if (b.daily_date !== today) {
      const yest = todayKeyLocal(-1);
      if (b.last_active_day === yest) b.streak_days = (b.streak_days || 1) + 1;
      else if (b.last_active_day && b.last_active_day !== today) b.streak_days = 1;
      else b.streak_days = Math.max(1, b.streak_days || 1);
      b.daily_date = today;
      b.last_active_day = today;
      b.daily_cowork_xp = 0;
      b.daily_care_xp = 0;
      b.daily_play_xp = 0;
      b.daily_checkin_done = false;
      const baseMood = (b.level || 1) >= 6 ? 72 : 65;
      b.mood = Math.max(35, Math.min(90, Math.round(((b.mood ?? 70) + baseMood) / 2)));
    }
    return syncStandaloneBond(b);
  }
  function saveStandaloneBond(b) {
    try { localStorage.setItem(BOND_KEY, JSON.stringify(b)); } catch (_) {}
  }
  window.recordStandaloneBondAction = function (action, amount) {
    if (!isStandalone()) return;
    const b = loadStandaloneBond();
    const prevLvl = b.level;
    const nowSec = Math.floor(Date.now() / 1000);
    const cdOk = (k, sec) => !b.last_action_ts?.[k] || (nowSec - b.last_action_ts[k]) >= sec;
    const prevXp = b.xp || 0;
    if (!b.last_action_ts) b.last_action_ts = {};
    if (!b.daily_checkin_done && action !== 'poke_eye' && action !== 'poke_cat') {
      b.daily_checkin_done = true;
      b.xp += Math.round(10 * b.streak_multiplier);
    }
    if (action === 'pat_head' || action === 'pat_cat') {
      b.mood = Math.min(100, (b.mood ?? 70) + 4);
      if (cdOk('pat', 900) && b.daily_play_xp < 15) {
        const add = Math.min(2, 15 - b.daily_play_xp);
        b.daily_play_xp += add; b.xp += add; b.last_action_ts.pat = nowSec;
      }
    } else if (action === 'desk_knock') {
      b.mood = Math.min(100, (b.mood ?? 70) + 2);
      if (cdOk('knock', 900) && b.daily_play_xp < 15) {
        const add = Math.min(1, 15 - b.daily_play_xp);
        b.daily_play_xp += add; b.xp += add; b.last_action_ts.knock = nowSec;
      }
    } else if (action === 'catch_firefly') {
      b.mood = Math.min(100, (b.mood ?? 70) + 3);
      if (cdOk('firefly', 900) && b.daily_play_xp < 15) {
        const add = Math.min(2, 15 - b.daily_play_xp);
        b.daily_play_xp += add; b.xp += add; b.last_action_ts.firefly = nowSec;
      }
    } else if (action === 'poke_eye' || action === 'poke_cat') {
      b.mood = Math.max(0, (b.mood ?? 70) - 3);
    } else if (action === 'hydrate_done') {
      b.mood = Math.min(100, (b.mood ?? 70) + 5);
      if (cdOk('hydrate', 1800) && b.daily_care_xp < 30) {
        const add = Math.min(6, 30 - b.daily_care_xp);
        b.daily_care_xp += add; b.xp += add; b.last_action_ts.hydrate = nowSec;
      }
    } else if (action === 'pomodoro' && Number(amount) >= 15) {
      b.mood = Math.min(100, (b.mood ?? 70) + 6);
      if (b.daily_care_xp < 30) {
        const add = Math.min(10, 30 - b.daily_care_xp);
        b.daily_care_xp += add; b.xp += add;
      }
    }
    syncStandaloneBond(b);
    saveStandaloneBond(b);
    window.onPetBondUpdate?.(Object.assign({}, b, { leveled_up: b.level > prevLvl, xp_gained: Math.max(0, (b.xp || 0) - prevXp) }));
    renderMobileBondCards();
  };
  function setMobileBondAccessory(acc) {
    if (isStandalone()) {
      const b = loadStandaloneBond();
      if (['ears', 'crown', 'halo'].includes(acc) && !b.unlocked_accessories.includes(acc)) return;
      b.selected_accessory = acc;
      syncStandaloneBond(b);
      saveStandaloneBond(b);
      window.onPetBondUpdate?.(b);
      renderMobileBondCards();
      return;
    }
    fetch('/api/pet_bond/accessory', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ accessory: acc }),
    })
      .then((r) => r.json())
      .then((d) => {
        if (d && d.ok && d.pet_bond) {
          window.onPetBondUpdate?.(d.pet_bond);
          renderMobileBondCards();
        }
      })
      .catch(() => {});
  }
  function renderMobileBondCards() {
    const b = isStandalone() ? loadStandaloneBond() : (window.getPetBondState?.() || loadStandaloneBond());
    const mult = Number(b.streak_multiplier || 1).toFixed(2).replace(/\.00$/, '.0').replace(/(\.\d)0$/, '$1');
    const curBase = Number(b.current_level_xp) || 0;
    const nextXp = Number(b.next_level_xp) || 60;
    const xp = Number(b.xp) || 0;
    const pct = nextXp <= curBase ? 100 : Math.min(100, Math.max(0, Math.round(((xp - curBase) / (nextXp - curBase)) * 100)));
    const html = `
      <div class="xj-card-head">
        <span class="xj-card-title">小橘子亲密度 · Lv.${b.level || 1} ${b.title || '初见'}</span>
        <span class="xj-hint">${(b.level || 1) >= 10 ? `${xp} XP` : `${xp}/${nextXp} XP`}</span>
      </div>
      <div style="height:5px;border-radius:99px;background:rgba(255,255,255,0.1);overflow:hidden;margin:6px 0 8px;">
        <div style="width:${pct}%;height:100%;border-radius:99px;background:linear-gradient(90deg,#fb7185,#fbbf24);"></div>
      </div>
      <div class="xj-hint">心情 ${b.mood ?? 70}/100 · 连伴 ${b.streak_days || 1} 天 (${mult}x) · 今日 互动 ${b.daily_play_xp || 0}/15 · 自律 ${b.daily_care_xp || 0}/30${isStandalone() ? '' : ` · 共事 ${b.daily_cowork_xp || 0}/30`}</div>
    `;
    ['xj-bond-card-paired', 'xj-bond-card-standalone'].forEach((id) => {
      const box = document.getElementById(id);
      if (!box) return;
      box.innerHTML = html;
    });
  }
  window.refreshMobileBondCards = renderMobileBondCards;
  if (isStandalone()) {
    window.onPetBondUpdate?.(loadStandaloneBond());
  }

  // ===== 2. Ambient Audio Visualizer (Native FFT + Web Audio fallback) =====
  let webAudioCtx = null;
  let webAudioStream = null;
  let webAudioRaf = 0;
  let ambientRunning = false;

  async function startWebAudioFftFallback() {
    if (!navigator.mediaDevices?.getUserMedia) return false;
    try {
      webAudioStream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const AC = window.AudioContext || window.webkitAudioContext;
      webAudioCtx = new AC();
      const src = webAudioCtx.createMediaStreamSource(webAudioStream);
      const analyser = webAudioCtx.createAnalyser();
      analyser.fftSize = 256;
      src.connect(analyser);
      const bins = new Uint8Array(analyser.frequencyBinCount);
      const tick = () => {
        if (!ambientRunning) return;
        analyser.getByteFrequencyData(bins);
        const bands = [];
        const step = Math.max(1, Math.floor(bins.length / 8));
        let energySum = 0;
        for (let i = 0; i < 8; i++) {
          let s = 0;
          for (let j = 0; j < step; j++) s += bins[i * step + j] || 0;
          const v = Math.min(1, s / (step * 185));
          bands.push(v);
          energySum += v;
        }
        const energy = energySum / 8;
        const beat = Math.min(1, Math.max(0, (bands[0] + bands[1]) * 0.65));
        if (typeof window.liveBeat === 'object') {
          Object.assign(window.liveBeat, { energy, beat, bands, ts: Date.now() / 1000 });
        }
        webAudioRaf = requestAnimationFrame(tick);
      };
      webAudioRaf = requestAnimationFrame(tick);
      return true;
    } catch (_) {
      return false;
    }
  }

  function stopWebAudioFftFallback() {
    if (webAudioRaf) { cancelAnimationFrame(webAudioRaf); webAudioRaf = 0; }
    if (webAudioStream) {
      try { webAudioStream.getTracks().forEach((tr) => tr.stop()); } catch (_) {}
      webAudioStream = null;
    }
    if (webAudioCtx) {
      try { webAudioCtx.close(); } catch (_) {}
      webAudioCtx = null;
    }
  }

  async function setAmbientVisualizer(enabled) {
    cfg.ambientOn = !!enabled;
    saveCfg();
    if (cfg.ambientOn) {
      ambientRunning = true;
      const nativeOk = window.XiaoJuBridge?.isNative?.() && window.XiaoJuBridge.startAmbientFft();
      if (!nativeOk && !window.XiaoJuBridge?.isNative?.()) {
        await startWebAudioFftFallback();
      }
      window.XiaoJuBridge?.haptic?.('light');
    } else {
      ambientRunning = false;
      window.XiaoJuBridge?.stopAmbientFft?.();
      stopWebAudioFftFallback();
    }
    syncSheetControls();
  }

  const smoothBands = new Array(16).fill(0.06);
  function drawAmbientVisualizerStage(ctx, W, H, t) {
    const lb = window.liveBeat || {};
    const fresh = lb.ts && (Date.now() / 1000 - lb.ts) < 2.5;
    const rawBands = (fresh && Array.isArray(lb.bands) && lb.bands.length) ? lb.bands : null;
    const beat = fresh ? Math.min(1, Number(lb.beat) || 0) : (0.12 + 0.08 * Math.sin(t * 0.004));
    const energy = fresh ? Math.min(1, Number(lb.energy) || 0) : 0.14;

    const primary = (window.getActiveThemeColor?.() || cfg.themeColor || '#29e3ff');
    ctx.save();
    ctx.fillStyle = '#000000';
    ctx.fillRect(-6, -6, W + 12, H + 12);

    const rg = ctx.createRadialGradient(W * 0.5, H * 0.52, 10, W * 0.5, H * 0.52, Math.max(W, H) * 0.52);
    rg.addColorStop(0, primary + '2e');
    rg.addColorStop(0.55, primary + '0c');
    rg.addColorStop(1, 'rgba(0,0,0,0)');
    ctx.fillStyle = rg;
    ctx.fillRect(0, 0, W, H);

    const count = 16;
    const totalW = Math.min(W * 0.78, 520);
    const gap = 8;
    const barW = Math.max(6, (totalW - gap * (count - 1)) / count);
    const startX = (W - totalW) * 0.5;
    const baseY = H * 0.72;
    const maxH = H * 0.44;

    for (let i = 0; i < count; i++) {
      const idx = i < 8 ? (7 - i) : (i - 8);
      const target = rawBands
        ? Math.max(0.06, Math.min(1, (rawBands[idx % rawBands.length] || 0) * 1.15))
        : (0.10 + 0.18 * Math.abs(Math.sin(t * 0.003 + i * 0.55)));
      smoothBands[i] += (target - smoothBands[i]) * 0.24;
      const bh = Math.max(8, smoothBands[i] * maxH);
      const bx = startX + i * (barW + gap);
      const by = baseY - bh;

      ctx.shadowColor = primary;
      ctx.shadowBlur = 10 + beat * 12;
      ctx.fillStyle = primary;
      ctx.globalAlpha = 0.55 + smoothBands[i] * 0.45;
      drawRoundedBox(ctx, bx, by, barW, bh, barW * 0.5);
      ctx.fill();

      ctx.shadowBlur = 0;
      ctx.globalAlpha = 0.16;
      drawRoundedBox(ctx, bx, baseY + 6, barW, Math.max(4, bh * 0.28), barW * 0.5);
      ctx.fill();
    }

    ctx.globalAlpha = 0.78;
    ctx.fillStyle = '#e2e8f0';
    ctx.font = '600 13px -apple-system, "PingFang SC", sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    const d = new Date();
    const hh = String(d.getHours()).padStart(2, '0');
    const mm = String(d.getMinutes()).padStart(2, '0');
    ctx.fillText(`环境音律动 · ${hh}:${mm}`, W * 0.5, H * 0.16);

    ctx.globalAlpha = 0.45;
    ctx.font = '500 11px -apple-system, "PingFang SC", sans-serif';
    ctx.fillText(fresh ? `能量 ${Math.round(energy * 100)}%` : '聆听桌面声浪中…', W * 0.5, H * 0.88);
    ctx.restore();
  }

  // ===== 4. Phone Battery Sync + Bedside StandBy Clock =====
  let phoneBattery = { has: false, pct: 100, charging: false, plugged: false };

  function feedPhoneBattery(pct, charging, plugged) {
    if (pct < 0 || pct > 100) return;
    phoneBattery = { has: true, pct: Math.round(pct), charging: !!charging, plugged: !!plugged };
    if (!isStandalone()) return;
    if (typeof window.onPowerNetUpdate === 'function') {
      window.onPowerNetUpdate({
        rx_bps: 0,
        tx_bps: 0,
        has_battery: true,
        battery_pct: phoneBattery.pct,
        charging: phoneBattery.charging,
        plugged_in: phoneBattery.plugged,
        ts: Date.now() / 1000,
      });
    }
  }

  // ===== 6. Standalone Pixel Cat Camp Monitor (Phone Stats + Direct LAN Service Probes) =====
  let cachedLanServices = [];
  let lastLanProbeAt = 0;
  let campBootAt = Date.now();

  function parseCampEndpoints(raw) {
    return String(raw || '')
      .split(/[\n,;]+/)
      .map((line) => line.trim())
      .filter(Boolean)
      .slice(0, 16)
      .map((entry, idx) => {
        const eqIdx = entry.indexOf('=');
        let name = '';
        let target = entry;
        if (eqIdx > 0) {
          name = entry.slice(0, eqIdx).trim();
          target = entry.slice(eqIdx + 1).trim();
        }
        const proto = 'http://';
        const url = /^https?:\/\//i.test(target) ? target : `${proto}${target}`;
        if (!name) {
          name = target.replace(/^https?:\/\//i, '').split('/')[0] || `节点${idx + 1}`;
        }
        return { name: name.slice(0, 14), url };
      });
  }

  async function probeEndpoint(ep) {
    const start = performance.now();
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 2500);
    try {
      await fetch(ep.url, { mode: 'no-cors', cache: 'no-store', signal: ctrl.signal });
      clearTimeout(timer);
      return { name: ep.name, ok: true, ms: Math.max(1, Math.round(performance.now() - start)) };
    } catch (_) {
      clearTimeout(timer);
      return { name: ep.name, ok: false, ms: 0 };
    }
  }

  async function refreshStandaloneCampData(info) {
    if (!isStandalone() || typeof window.updateStandaloneCampData !== 'function') return;
    const now = Date.now();
    const eps = parseCampEndpoints(cfg.campEndpoints);
    if (eps.length > 0 && now - lastLanProbeAt > 18000) {
      lastLanProbeAt = now;
      if (window.XiaoJuBridge?.isNative?.() && window.XiaoJuBridge.probeCampEndpoints(eps)) {
        // Native TCP probe runs asynchronously and updates cachedLanServices via 'xiaoju:camp-probe-results'
      } else {
        cachedLanServices = await Promise.all(eps.map(probeEndpoint));
      }
    } else if (eps.length === 0) {
      cachedLanServices = [];
    }

    const memPct = Number(info?.mem_pct) || 0;
    const memUsed = Number(info?.mem_used_gb) || 0;
    const memTot = Number(info?.mem_tot_gb) || 0;
    const tempC = Number(info?.temp_c) || 34;
    const wifiOk = info ? (info.wifi_ok !== false) : navigator.onLine;
    const netName = info?.net_name || (navigator.onLine ? 'Wi-Fi' : '离线');
    const rssi = Number(info?.wifi_rssi);
    const sigText = (rssi > -120 && rssi < 0) ? `${rssi}dBm` : (wifiOk ? '在线' : '离线');
    const upMins = Math.max(1, Math.round((now - campBootAt) / 60000));
    const upStr = upMins >= 60 ? `${Math.floor(upMins / 60)}h${upMins % 60}m` : `${upMins}分钟`;

    const services = cachedLanServices.length > 0
      ? cachedLanServices.map((s) => ({ name: s.name, ok: s.ok, ms: s.ms }))
      : [
          { name: info?.model || '本机状态', ok: true, ms: 1 },
          { name: netName, ok: wifiOk, ms: 2 },
          { name: '音乐监听', ok: Boolean(window.XiaoJuBridge?.hasNotificationAccess?.()), ms: 1 },
        ];
    const svcOk = cachedLanServices.length > 0
      ? cachedLanServices.every((s) => s.ok)
      : wifiOk;

    const alerts = [];
    if (!wifiOk) alerts.push('手机网络已断开');
    if (tempC >= 43) alerts.push(`机身温度偏高 ${tempC.toFixed(1)}°C`);
    cachedLanServices.forEach((s) => {
      if (!s.ok) alerts.push(`${s.name} 无法连接`);
    });

    const diskPct = Number(info?.disk_pct) || 0;
    const freeGb = typeof info?.free_gb === 'number' ? info.free_gb : (phoneBattery.has ? phoneBattery.pct : 0);
    const netRxBps = Number(info?.net_rx_bps) || 0;
    const netTxBps = Number(info?.net_tx_bps) || 0;
    const cpuEst = Math.min(99, Math.max(5, Math.round(memPct * 0.45)));

    window.updateStandaloneCampData({
      local: {
        name: info?.model || '本机手机',
        cpu: cpuEst,
        mem: memPct || 0,
        memUsed: memUsed || 0,
        memTot: memTot || 0,
        disk_pct: diskPct,
        free_gb: freeGb,
        load1: Number((tempC > 0 ? tempC / 10 : 0).toFixed(1)),
        net_rx_bps: netRxBps,
        net_tx_bps: netTxBps,
      },
      pve: {
        cpu: cpuEst,
        mem: memPct || 38,
        memUsed: memUsed || 3.2,
        memTot: memTot || 8.0,
        freeGb: freeGb,
        stPct: diskPct || (phoneBattery.has ? phoneBattery.pct : 80),
        uptime: upStr,
        upDays: 1,
        ok: true,
      },
      hwPve: {
        cpu_temp: Math.round(tempC),
        nvme_temp: Math.round(tempC),
        board_temp: Math.round(tempC),
        cpu_ghz: 2.0,
        load1: Number((memPct / 50).toFixed(1)),
      },
      nets: [{ name: `${netName} ${sigText}`, ok: wifiOk, ms: wifiOk ? 8 : 0 }],
      services,
      runVms: services.filter((s) => s.ok).length,
      netOk: wifiOk,
      svcOk,
      alerts,
    });
  }

  async function pollPhoneTelemetry() {
    if (!isStandalone()) return;
    const info = window.XiaoJuBridge?.getDeviceInfo?.();
    if (info && typeof info.battery_pct === 'number' && info.battery_pct >= 0) {
      feedPhoneBattery(info.battery_pct, info.charging, info.plugged_in);
    } else if (typeof navigator.getBattery === 'function') {
      try {
        const b = await navigator.getBattery();
        if (!isStandalone()) return;
        feedPhoneBattery(b.level * 100, b.charging, b.charging);
      } catch (_) {}
    }
    await refreshStandaloneCampData(info);
  }
  setInterval(pollPhoneTelemetry, 5000);
  setTimeout(pollPhoneTelemetry, 800);

  // ===== 7. Periodic Hydration Reminder (Pixel Cat Water Cup Animation) =====
  let lastHydrateAt = Date.now();
  function triggerHydrateNow(manual = false) {
    lastHydrateAt = Date.now();
    window.triggerStandaloneHydrate?.(true);
    playSoftChime();
    if (!manual && !window.isVoiceStageActiveNow?.()) {
      window.XiaoJuBridge?.playPetSound?.('hydrate', 1);
    }
  }

  window.addEventListener('xiaoju:mode', () => {
    lastHydrateAt = Date.now();
  });

  setInterval(() => {
    if (!isStandalone()) {
      lastHydrateAt = Date.now();
      return;
    }
    if (!cfg.hydrateOn) return;
    if (window.isVoiceStageActiveNow?.() || sheetEl?.classList.contains('open')) return;
    const hr = new Date().getHours();
    if (hr < 8 || hr >= 22) return;
    const intervalMs = Math.max(15, Number(cfg.hydrateMins) || 60) * 60 * 1000;
    if (Date.now() - lastHydrateAt >= intervalMs) {
      triggerHydrateNow(false);
    }
  }, 30000);

  // ===== 8. Browser DeviceMotion Fallback (iOS / Mobile Web) =====
  let webMotionBound = false;
  let webLastShake = 0;
  let webFaceDownSince = 0;
  let webFaceDown = false;
  function bindWebMotionFallback() {
    if (webMotionBound || window.XiaoJuBridge?.isNative?.() || typeof window.DeviceMotionEvent === 'undefined') return;
    webMotionBound = true;
    window.addEventListener('devicemotion', (ev) => {
      if (!cfg.motionOn) return;
      const g = ev.accelerationIncludingGravity;
      const a = ev.acceleration;
      if (g && typeof g.x === 'number' && typeof g.y === 'number' && typeof g.z === 'number') {
        const tx = Math.max(-1, Math.min(1, g.y / 6.5));
        const ty = Math.max(-1, Math.min(1, (g.x - 4) / 6.5));
        window.onMotionTilt?.(tx, ty);
        if (cfg.faceDownSleep) {
          const now = Date.now();
          if (g.z < -8.2) {
            if (!webFaceDownSince) webFaceDownSince = now;
            if (!webFaceDown && now - webFaceDownSince >= 1200) {
              webFaceDown = true;
              window.onFaceDownChange?.(true);
            }
          } else if (g.z > -5.5) {
            webFaceDownSince = 0;
            if (webFaceDown) {
              webFaceDown = false;
              window.onFaceDownChange?.(false);
            }
          }
        }
      }
      if (a && typeof a.x === 'number') {
        const ax = a.x || 0, ay = a.y || 0, az = a.z || 0;
        const mag = Math.hypot(ax, ay, az);
        const now = Date.now();
        if (mag > 14 && now - webLastShake > 1400) {
          webLastShake = now;
          window.onMotionShake?.();
        }
      }
    }, { passive: true });
  }

  function isInNightWindow(hr, startHour, endHour) {
    const start = Number.isFinite(startHour) ? startHour : 23;
    const end = Number.isFinite(endHour) ? endHour : 7;
    if (start === end) return false;
    return start > end ? (hr >= start || hr < end) : (hr >= start && hr < end);
  }

  function getActiveClockPrefs() {
    if (isStandalone()) {
      return {
        standby: !!cfg.standbyClock,
        style: cfg.clockStyle === 'flip' ? 'flip' : 'analog',
        autoNight: !!cfg.autoNightClock,
        startHour: cfg.nightStartHour ?? 23,
        endHour: cfg.nightEndHour ?? 7,
        pixelShift: cfg.pixelShift !== false,
      };
    }
    const ds = window.getDesktopSensingCfg?.() || {};
    return {
      standby: !!ds.standby_clock,
      style: ds.clock_style === 'flip' ? 'flip' : 'analog',
      autoNight: !!ds.auto_night_clock,
      startHour: typeof ds.night_start_hour === 'number' ? ds.night_start_hour : 23,
      endHour: typeof ds.night_end_hour === 'number' ? ds.night_end_hour : 7,
      pixelShift: ds.oled_pixel_shift !== false,
    };
  }

  const PAGE_BOOT_AT = performance.now();
  function isNightStandbyActive() {
    const p = getActiveClockPrefs();
    if (p.standby) return true;
    if (!p.autoNight) return false;
    // Wait briefly after launch so mDNS pairing & desktop sensing sync settle without flashing clock
    if ((performance.now() - PAGE_BOOT_AT) < 2500) return false;
    return isInNightWindow(new Date().getHours(), p.startHour, p.endHour);
  }

  function drawRoundedBox(ctx, x, y, w, h, r) {
    const rr = Math.min(r, w * 0.5, h * 0.5);
    ctx.beginPath();
    ctx.moveTo(x + rr, y);
    ctx.arcTo(x + w, y, x + w, y + h, rr);
    ctx.arcTo(x + w, y + h, x, y + h, rr);
    ctx.arcTo(x, y + h, x, y, rr);
    ctx.arcTo(x, y, x + w, y, rr);
    ctx.closePath();
  }

  function getClockContextData() {
    const now = new Date();
    const hr = now.getHours();
    const hr12 = hr % 12;
    const min = now.getMinutes();
    const sec = now.getSeconds() + now.getMilliseconds() / 1000;
    const month = now.getMonth() + 1;
    const day = now.getDate();
    const weekDays = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
    const weekFull = ['星期日', '星期一', '星期二', '星期三', '星期四', '星期五', '星期六'];
    const enMonths = ['JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN', 'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC'];
    const greeting =
      (hr >= 22 || hr < 5) ? '晚安好梦' :
      (hr < 9) ? '早安时光' :
      (hr < 11) ? '上午元气' :
      (hr < 14) ? '午间小憩' :
      (hr < 18) ? '午后温柔' : '夜色温柔';
    return {
      now, hr, hr12, min, sec,
      hh: String(hr).padStart(2, '0'),
      mm: String(min).padStart(2, '0'),
      month, day,
      enMonth: enMonths[now.getMonth()],
      weekShort: weekDays[now.getDay()],
      weekFull: weekFull[now.getDay()],
      dateStr: `${month}月${day}日 · ${weekDays[now.getDay()]}`,
      greeting,
    };
  }

  // Style 1: 拟物复古双铃机械闹钟 (Pure Skeuomorphic Twin-Bell Brass Alarm Clock)
  function drawAnalogMantelClock(ctx, W, H, t, d) {
    const cx = W * 0.5;
    const R = Math.min(H * 0.34, W * 0.21, 118);
    const cy = H * 0.51;

    // 1. Subtle nightstand ambient glow & tabletop contact shadows under feet
    const halo = ctx.createRadialGradient(cx, cy, R * 0.2, cx, cy, R * 2.2);
    halo.addColorStop(0, 'rgba(255, 200, 128, 0.12)');
    halo.addColorStop(0.5, 'rgba(140, 96, 48, 0.04)');
    halo.addColorStop(1, 'rgba(0, 0, 0, 0)');
    ctx.fillStyle = halo;
    ctx.fillRect(0, 0, W, H);

    // Subtle tabletop reflection plane below feet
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

    // 3. Two angled turned-brass ball feet with contact shadows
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

    // 5. Warm vintage parchment/ivory backlit enamel dial
    const dialG = ctx.createRadialGradient(cx, cy - R * 0.15, R * 0.08, cx, cy, R);
    dialG.addColorStop(0.0, '#f7ebd2');
    dialG.addColorStop(0.68, '#e6cf9f');
    dialG.addColorStop(0.92, '#c8a76e');
    dialG.addColorStop(1.0, '#8f6f3e');
    ctx.fillStyle = dialG;
    ctx.beginPath();
    ctx.arc(cx, cy, R - 1, 0, Math.PI * 2);
    ctx.fill();

    // Railway minute track
    ctx.strokeStyle = 'rgba(54, 34, 18, 0.58)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.arc(cx, cy, R * 0.89, 0, Math.PI * 2);
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(cx, cy, R * 0.83, 0, Math.PI * 2);
    ctx.stroke();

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

    // Classic serif hour numerals (1..12)
    ctx.fillStyle = '#261508';
    ctx.font = `700 ${Math.round(R * 0.145)}px Georgia, "Times New Roman", serif`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    for (let n = 1; n <= 12; n++) {
      const ang = (n / 12) * Math.PI * 2 - Math.PI / 2;
      const nr = R * 0.68;
      ctx.fillText(String(n), cx + Math.cos(ang) * nr, cy + Math.sin(ang) * nr);
    }

    // Engraved dial signature & mechanical weekday + date apertures
    ctx.fillStyle = 'rgba(54, 34, 18, 0.72)';
    ctx.font = `600 ${Math.round(R * 0.072)}px Georgia, serif`;
    ctx.fillText('XIAOJU · CHRONO', cx, cy - R * 0.34);

    // Recessed weekday window at 9 o'clock (balancing 3 o'clock date window)
    const wkW = 30;
    const wkX = cx - R * 0.34 - wkW;
    const wkY = cy - 9;
    drawRoundedBox(ctx, wkX, wkY, wkW, 18, 3);
    ctx.fillStyle = '#23160c';
    ctx.fill();
    ctx.strokeStyle = '#b48d4e';
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.fillStyle = '#f6e6c4';
    ctx.font = '600 9.5px -apple-system, "PingFang SC", sans-serif';
    ctx.fillText(d.weekShort, wkX + wkW * 0.5, cy + 0.5);

    // Recessed date window at 3 o'clock
    const dwX = cx + R * 0.34;
    const dwY = cy - 9;
    drawRoundedBox(ctx, dwX, dwY, 24, 18, 3);
    ctx.fillStyle = '#23160c';
    ctx.fill();
    ctx.strokeStyle = '#b48d4e';
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.fillStyle = '#f6e6c4';
    ctx.font = '700 10.5px Georgia, serif';
    ctx.fillText(String(d.day), dwX + 12, cy + 0.5);

    // Sub-seconds dial at 6 o'clock
    const subCY = cy + R * 0.36;
    const subR = R * 0.17;
    ctx.strokeStyle = 'rgba(54, 34, 18, 0.45)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.arc(cx, subCY, subR, 0, Math.PI * 2);
    ctx.stroke();
    for (let i = 0; i < 12; i++) {
      const a = (i / 12) * Math.PI * 2 - Math.PI / 2;
      ctx.beginPath();
      ctx.moveTo(cx + Math.cos(a) * subR * 0.78, subCY + Math.sin(a) * subR * 0.78);
      ctx.lineTo(cx + Math.cos(a) * subR * 0.96, subCY + Math.sin(a) * subR * 0.96);
      ctx.stroke();
    }
    const subAng = (d.sec / 60) * Math.PI * 2 - Math.PI / 2;
    ctx.strokeStyle = '#991b1b';
    ctx.lineWidth = 1.3;
    ctx.beginPath();
    ctx.moveTo(cx, subCY);
    ctx.lineTo(cx + Math.cos(subAng) * subR * 0.85, subCY + Math.sin(subAng) * subR * 0.85);
    ctx.stroke();
    ctx.fillStyle = '#261508';
    ctx.beginPath();
    ctx.arc(cx, subCY, 2, 0, Math.PI * 2);
    ctx.fill();

    // Cathedral Hour & Minute Hands + Sweeping Crimson Second Hand
    const hrAng = ((d.hr12 + d.min / 60) / 12) * Math.PI * 2 - Math.PI / 2;
    const minAng = ((d.min + d.sec / 60) / 60) * Math.PI * 2 - Math.PI / 2;
    const secAng = (d.sec / 60) * Math.PI * 2 - Math.PI / 2;

    ctx.save();
    ctx.translate(cx, cy);
    ctx.rotate(hrAng);
    ctx.shadowColor = 'rgba(0,0,0,0.35)';
    ctx.shadowBlur = 4;
    ctx.fillStyle = '#1f1208';
    ctx.beginPath();
    ctx.moveTo(-R * 0.10, 0);
    ctx.lineTo(0, -3.6);
    ctx.lineTo(R * 0.36, -2.2);
    ctx.lineTo(R * 0.44, -5.0);
    ctx.lineTo(R * 0.54, 0);
    ctx.lineTo(R * 0.44, 5.0);
    ctx.lineTo(R * 0.36, 2.2);
    ctx.lineTo(0, 3.6);
    ctx.closePath();
    ctx.fill();
    ctx.restore();

    ctx.save();
    ctx.translate(cx, cy);
    ctx.rotate(minAng);
    ctx.shadowColor = 'rgba(0,0,0,0.35)';
    ctx.shadowBlur = 4;
    ctx.fillStyle = '#1f1208';
    ctx.beginPath();
    ctx.moveTo(-R * 0.12, 0);
    ctx.lineTo(0, -2.6);
    ctx.lineTo(R * 0.74, -1.2);
    ctx.lineTo(R * 0.79, 0);
    ctx.lineTo(R * 0.74, 1.2);
    ctx.lineTo(0, 2.6);
    ctx.closePath();
    ctx.fill();
    ctx.restore();

    ctx.save();
    ctx.translate(cx, cy);
    ctx.rotate(secAng);
    ctx.strokeStyle = '#991b1b';
    ctx.lineWidth = 1.4;
    ctx.beginPath();
    ctx.moveTo(-R * 0.18, 0);
    ctx.lineTo(R * 0.80, 0);
    ctx.stroke();
    ctx.fillStyle = '#991b1b';
    ctx.beginPath();
    ctx.arc(-R * 0.14, 0, 2.8, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();

    ctx.fillStyle = '#d6b274';
    ctx.beginPath();
    ctx.arc(cx, cy, 4.5, 0, Math.PI * 2);
    ctx.fill();
    ctx.strokeStyle = '#3b2511';
    ctx.lineWidth = 1;
    ctx.stroke();

    // Domed mineral glass highlight
    ctx.save();
    ctx.beginPath();
    ctx.arc(cx, cy, R - 2, 0, Math.PI * 2);
    ctx.clip();
    const domeG = ctx.createRadialGradient(cx - R * 0.35, cy - R * 0.42, R * 0.05, cx - R * 0.25, cy - R * 0.3, R * 0.9);
    domeG.addColorStop(0, 'rgba(255, 255, 255, 0.26)');
    domeG.addColorStop(0.5, 'rgba(255, 255, 255, 0.04)');
    domeG.addColorStop(1, 'rgba(255, 255, 255, 0)');
    ctx.fillStyle = domeG;
    ctx.fillRect(cx - R, cy - R, R * 2, R * 2);
    ctx.restore();
  }

  // Flip animation state for mechanical split-flap cards
  let flipState = {
    hh: null, prevHh: null, hhStart: 0,
    mm: null, prevMm: null, mmStart: 0,
    dur: 520,
  };

  function drawFlipHalf(ctx, x, y, w, h, r, text, digitSize, isTop, shadeAlpha) {
    ctx.save();
    drawRoundedBox(ctx, x, y, w, h, r);
    ctx.clip();

    // Clip to top or bottom half
    ctx.beginPath();
    if (isTop) {
      ctx.rect(x - 2, y - 2, w + 4, h * 0.5 + 2);
    } else {
      ctx.rect(x - 2, y + h * 0.5, w + 4, h * 0.5 + 2);
    }
    ctx.clip();

    const bg = ctx.createLinearGradient(x, y, x, y + h);
    if (isTop) {
      bg.addColorStop(0.0, '#2e2d30');
      bg.addColorStop(0.5, '#1e1e21');
    } else {
      bg.addColorStop(0.5, '#141416');
      bg.addColorStop(1.0, '#222124');
    }
    ctx.fillStyle = bg;
    ctx.fillRect(x, y, w, h);

    ctx.font = `700 ${Math.round(digitSize)}px -apple-system, "Helvetica Neue", sans-serif`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillStyle = '#f3ede0';
    ctx.fillText(text, x + w * 0.5, y + h * 0.52);

    if (shadeAlpha > 0.005) {
      ctx.fillStyle = `rgba(0, 0, 0, ${shadeAlpha})`;
      ctx.fillRect(x, y, w, h);
    }
    ctx.restore();
  }

  function drawAnimatedSplitFlapTile(ctx, x, y, w, h, r, curTxt, prevTxt, progress, digitSize) {
    // 1. Stacked card layers underneath for physical flap thickness
    for (let layer = 3; layer >= 1; layer--) {
      drawRoundedBox(ctx, x + layer * 0.5, y + layer * 2.1, w - layer * 1.0, h, r);
      ctx.fillStyle = layer === 1 ? '#29282b' : (layer === 2 ? '#1e1d20' : '#131315');
      ctx.fill();
    }

    const midY = y + h * 0.5;
    const flipping = progress < 1 && prevTxt && prevTxt !== curTxt;

    if (!flipping) {
      drawFlipHalf(ctx, x, y, w, h, r, curTxt, digitSize, true, 0);
      drawFlipHalf(ctx, x, y, w, h, r, curTxt, digitSize, false, 0);
    } else {
      // Base static halves: new top behind, old bottom in front until 90deg
      drawFlipHalf(ctx, x, y, w, h, r, curTxt, digitSize, true, 0);
      drawFlipHalf(ctx, x, y, w, h, r, prevTxt, digitSize, false, 0);

      // Dynamic shadow cast onto bottom half as top flap falls
      const shadowOnBot = Math.sin(progress * Math.PI) * 0.45;
      ctx.save();
      drawRoundedBox(ctx, x, y, w, h, r);
      ctx.clip();
      ctx.fillStyle = `rgba(0, 0, 0, ${shadowOnBot})`;
      ctx.fillRect(x, midY, w, h * 0.5);
      ctx.restore();

      if (progress < 0.5) {
        // 0 -> 90 deg: old top half folding down toward viewer
        const ang = (progress / 0.5) * (Math.PI * 0.5);
        const sy = Math.max(0.02, Math.cos(ang));
        const shade = (1 - sy) * 0.42;
        ctx.save();
        ctx.translate(0, midY);
        ctx.scale(1, sy);
        ctx.translate(0, -midY);
        drawFlipHalf(ctx, x, y, w, h, r, prevTxt, digitSize, true, shade);
        ctx.restore();
      } else {
        // 90 -> 180 deg: new bottom half unfolding down onto stack
        const p2 = (progress - 0.5) / 0.5;
        const ang = (1 - p2) * (Math.PI * 0.5);
        const sy = Math.max(0.02, Math.cos(ang));
        const shade = (1 - sy) * 0.30;
        ctx.save();
        ctx.translate(0, midY);
        ctx.scale(1, sy);
        ctx.translate(0, -midY);
        drawFlipHalf(ctx, x, y, w, h, r, curTxt, digitSize, false, shade);
        ctx.restore();
      }
    }

    // Card rim & mechanical split gap
    drawRoundedBox(ctx, x, y, w, h, r);
    ctx.strokeStyle = 'rgba(255, 248, 232, 0.14)';
    ctx.lineWidth = 1;
    ctx.stroke();

    ctx.fillStyle = '#060607';
    ctx.fillRect(x + 1, midY - 1.3, w - 2, 2.6);
    ctx.fillStyle = 'rgba(255, 255, 255, 0.08)';
    ctx.fillRect(x + 1, midY + 1.3, w - 2, 0.8);

    // Brushed-steel U-hinge clips on left & right
    for (const hx of [x - 2, x + w - 4]) {
      ctx.fillStyle = '#a8a29e';
      drawRoundedBox(ctx, hx, midY - 6, 6, 12, 1.5);
      ctx.fill();
      ctx.fillStyle = '#292524';
      ctx.fillRect(hx + 1.6, midY - 1, 2.8, 2);
    }
  }

  // Helper: 古老手撕日历本 (增强纸张纤维质感 + 叠纸厚度 + 卷起纸角)
  function drawVintageTearOffCalendar(ctx, x, y, w, h, d) {
    ctx.save();
    ctx.translate(x + w * 0.5, y + h * 0.5);
    ctx.rotate(-0.04);
    ctx.translate(-w * 0.5, -h * 0.5);

    // Soft ambient shadow on dark desk
    ctx.save();
    ctx.shadowColor = 'rgba(0, 0, 0, 0.82)';
    ctx.shadowBlur = 18;
    ctx.shadowOffsetY = 7;
    drawRoundedBox(ctx, 0, 0, w, h, 4);
    ctx.fillStyle = '#2e2419';
    ctx.fill();
    ctx.restore();

    // Thick multi-sheet tear-off pad layers peeking at bottom & right edges
    const stackCols = ['#d9c49e', '#bdae8e', '#a39374', '#7e7056'];
    for (let layer = 4; layer >= 1; layer--) {
      drawRoundedBox(ctx, layer * 0.9, layer * 2.1, w - layer * 0.3, h, 3.5);
      ctx.fillStyle = stackCols[layer - 1];
      ctx.fill();
      // Subtle paper sheet line
      ctx.strokeStyle = 'rgba(60, 42, 20, 0.25)';
      ctx.lineWidth = 0.6;
      ctx.stroke();
    }

    // Main front paper sheet with slight lifted bottom-right curl
    const curl = Math.min(13, w * 0.14);
    ctx.save();
    ctx.beginPath();
    ctx.moveTo(3, 0);
    ctx.lineTo(w - 3, 0);
    ctx.quadraticCurveTo(w, 0, w, 3);
    ctx.lineTo(w, h - curl);
    ctx.quadraticCurveTo(w - curl * 0.18, h - curl * 0.18, w - curl, h);
    ctx.lineTo(3, h);
    ctx.quadraticCurveTo(0, h, 0, h - 3);
    ctx.lineTo(0, 3);
    ctx.quadraticCurveTo(0, 0, 3, 0);
    ctx.closePath();
    ctx.clip();

    // Warm aged newsprint / fibrous paper gradient
    const paperG = ctx.createLinearGradient(0, 0, w, h);
    paperG.addColorStop(0.0, '#f4e6c6');
    paperG.addColorStop(0.55, '#ead5aa');
    paperG.addColorStop(1.0, '#d8bc88');
    ctx.fillStyle = paperG;
    ctx.fillRect(0, 0, w, h);

    // Fine organic paper grain & fibers
    ctx.fillStyle = 'rgba(110, 72, 32, 0.045)';
    for (let py = 18; py < h; py += 3.5) {
      ctx.fillRect(0, py, w, 0.7);
    }
    for (let i = 0; i < 48; i++) {
      const fx = ((Math.sin(i * 73.1) * 0.5 + 0.5) * 0.92 + 0.04) * w;
      const fy = ((Math.cos(i * 41.7) * 0.5 + 0.5) * 0.72 + 0.24) * h;
      ctx.fillStyle = i % 2 === 0 ? 'rgba(92, 58, 24, 0.08)' : 'rgba(255, 250, 236, 0.16)';
      ctx.fillRect(fx, fy, (i % 3) + 1.2, 0.8);
    }

    // Top vintage crimson metal clamping bar + brass rivets
    const clampH = h * 0.23;
    const clampG = ctx.createLinearGradient(0, 0, 0, clampH);
    clampG.addColorStop(0, '#991b1b');
    clampG.addColorStop(0.75, '#7f1d1d');
    clampG.addColorStop(1, '#450a0a');
    ctx.fillStyle = clampG;
    ctx.fillRect(0, 0, w, clampH);

    for (const rx of [w * 0.22, w * 0.78]) {
      ctx.fillStyle = '#e6c587';
      ctx.beginPath();
      ctx.arc(rx, clampH * 0.36, 2.3, 0, Math.PI * 2);
      ctx.fill();
    }

    // Perforated / torn paper stub under clamping bar
    ctx.fillStyle = '#fbf2de';
    ctx.beginPath();
    ctx.moveTo(0, clampH);
    const teeth = 16;
    for (let i = 0; i <= teeth; i++) {
      const tx = (i / teeth) * w;
      const ty = clampH + (i % 2 === 0 ? 1.4 : 4.4);
      ctx.lineTo(tx, ty);
    }
    ctx.lineTo(w, clampH);
    ctx.closePath();
    ctx.fill();
    ctx.strokeStyle = 'rgba(120, 78, 36, 0.28)';
    ctx.lineWidth = 0.6;
    ctx.stroke();

    // Month header inside crimson bar
    ctx.fillStyle = '#fdebd0';
    ctx.font = '700 9.5px -apple-system, "PingFang SC", sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(`${d.month}月 · ${d.enMonth}`, w * 0.5, clampH * 0.66);

    // Vintage letterpress border & divider inside paper
    ctx.strokeStyle = 'rgba(136, 19, 55, 0.26)';
    ctx.lineWidth = 0.8;
    ctx.strokeRect(5, clampH + 7, w - 10, h - clampH - 12);
    ctx.beginPath();
    ctx.moveTo(w * 0.14, h * 0.77);
    ctx.lineTo(w * 0.86, h * 0.77);
    ctx.stroke();

    // Bold letterpress day number
    const daySize = Math.min(h * 0.40, w * 0.45);
    ctx.fillStyle = '#291a10';
    ctx.font = `800 ${Math.round(daySize)}px Georgia, "Times New Roman", serif`;
    ctx.fillText(String(d.day), w * 0.5, clampH + (h * 0.77 - clampH) * 0.52);

    // Weekday at bottom
    ctx.fillStyle = '#881337';
    ctx.font = '700 10.5px -apple-system, "PingFang SC", sans-serif';
    ctx.fillText(d.weekFull, w * 0.5, h * 0.875);

    // Soft shadow under lifted bottom-right paper curl
    ctx.fillStyle = 'rgba(60, 40, 18, 0.22)';
    ctx.beginPath();
    ctx.moveTo(w, h - curl);
    ctx.lineTo(w - curl, h);
    ctx.lineTo(w - curl * 0.85, h - curl * 0.85);
    ctx.closePath();
    ctx.fill();

    ctx.restore();

    // Curled-back paper corner triangle (light underside of paper)
    const foldG = ctx.createLinearGradient(w - curl, h - curl, w, h);
    foldG.addColorStop(0, '#fbf3df');
    foldG.addColorStop(1, '#cfb382');
    ctx.fillStyle = foldG;
    ctx.beginPath();
    ctx.moveTo(w, h - curl);
    ctx.quadraticCurveTo(w - curl * 0.55, h - curl * 0.55, w - curl, h);
    ctx.lineTo(w - curl * 0.92, h - curl * 0.92);
    ctx.closePath();
    ctx.fill();
    ctx.strokeStyle = 'rgba(110, 74, 34, 0.35)';
    ctx.lineWidth = 0.7;
    ctx.stroke();

    ctx.restore();
  }

  // Style 2: 方案 A — 裸露机械轴心「无框立式翻页钟」+ 角落古老手撕日历
  function drawVintageFlipCalendarClock(ctx, W, H, t, d) {
    // Update flip animation state when HH or MM changes (or first reveal)
    if (flipState.hh === null) {
      flipState.hh = d.hh;
      flipState.prevHh = d.hh;
      flipState.mm = d.mm;
      flipState.prevMm = String((d.min + 59) % 60).padStart(2, '0');
      flipState.mmStart = t; // subtle welcome flip on entry!
    } else {
      if (d.hh !== flipState.hh) {
        flipState.prevHh = flipState.hh;
        flipState.hh = d.hh;
        flipState.hhStart = t;
      }
      if (d.mm !== flipState.mm) {
        flipState.prevMm = flipState.mm;
        flipState.mm = d.mm;
        flipState.mmStart = t;
      }
    }
    const hhProg = flipState.hhStart ? Math.min(1, (t - flipState.hhStart) / flipState.dur) : 1;
    const mmProg = flipState.mmStart ? Math.min(1, (t - flipState.mmStart) / flipState.dur) : 1;

    const cx = W * 0.5;
    const tileGap = 24;
    const tileW = Math.min(W * 0.23, H * 0.42, 148);
    const tileH = Math.round(tileW * 1.12);
    const totalW = tileW * 2 + tileGap;
    const leftX = cx - totalW * 0.5;
    const rightX = leftX + tileW + tileGap;
    const tileY = H * 0.46 - tileH * 0.5;
    const digitSize = Math.min(tileH * 0.66, tileW * 0.64);
    const axleY = tileY + tileH * 0.5;

    // 1. Soft tabletop ambient glow & shadow
    const baseW = totalW + 52;
    const baseH = 26;
    const baseX = cx - baseW * 0.5;
    const baseY = tileY + tileH + 14;

    const groundG = ctx.createRadialGradient(cx, baseY + baseH, 20, cx, baseY + baseH, baseW * 0.72);
    groundG.addColorStop(0, 'rgba(220, 208, 188, 0.11)');
    groundG.addColorStop(0.55, 'rgba(110, 100, 88, 0.03)');
    groundG.addColorStop(1, 'rgba(0, 0, 0, 0)');
    ctx.fillStyle = groundG;
    ctx.beginPath();
    ctx.ellipse(cx, baseY + baseH, baseW * 0.62, 18, 0, 0, Math.PI * 2);
    ctx.fill();

    // 2. Exposed brushed-steel side brackets & horizontal mechanical axle rod (NO enclosing box!)
    const brkLeft = leftX - 16;
    const brkRight = rightX + tileW + 16;
    for (const bx of [brkLeft, brkRight]) {
      const stG = ctx.createLinearGradient(bx - 4, axleY, bx + 4, axleY);
      stG.addColorStop(0, '#52525b');
      stG.addColorStop(0.5, '#d4d4d8');
      stG.addColorStop(1, '#3f3f46');
      ctx.fillStyle = stG;
      drawRoundedBox(ctx, bx - 4, axleY - 8, 8, baseY - axleY + 12, 3);
      ctx.fill();
    }

    // Horizontal steel axle rod running behind & through both flip stacks
    const axleG = ctx.createLinearGradient(0, axleY - 3, 0, axleY + 3);
    axleG.addColorStop(0, '#e4e4e7');
    axleG.addColorStop(0.5, '#71717a');
    axleG.addColorStop(1, '#27272a');
    ctx.fillStyle = axleG;
    ctx.fillRect(brkLeft - 2, axleY - 2.6, (brkRight - brkLeft) + 4, 5.2);

    // 3. Solid brushed dark-gunmetal / anodized aluminum base underneath
    ctx.save();
    ctx.shadowColor = 'rgba(0, 0, 0, 0.78)';
    ctx.shadowBlur = 16;
    ctx.shadowOffsetY = 6;
    drawRoundedBox(ctx, baseX, baseY, baseW, baseH, 8);
    const baseG = ctx.createLinearGradient(baseX, baseY, baseX, baseY + baseH);
    baseG.addColorStop(0.0, '#3f3f46');
    baseG.addColorStop(0.28, '#27272a');
    baseG.addColorStop(0.85, '#18181b');
    baseG.addColorStop(1.0, '#09090b');
    ctx.fillStyle = baseG;
    ctx.fill();
    ctx.restore();

    drawRoundedBox(ctx, baseX + 0.5, baseY + 0.5, baseW - 1, baseH - 1, 8);
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.14)';
    ctx.lineWidth = 1;
    ctx.stroke();

    // Date & weekday engraved cleanly on the metal base (no greeting text)
    const battTxt = phoneBattery.has ? ` · ${phoneBattery.charging ? '⚡' : ''}${phoneBattery.pct}%` : '';
    ctx.fillStyle = 'rgba(238, 226, 204, 0.84)';
    ctx.font = '500 10.5px -apple-system, "PingFang SC", sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(`${d.month}月${d.day}日 · ${d.weekFull}${battTxt}`, cx, baseY + baseH * 0.54);

    // 4. Two freestanding animated split-flap digit stacks (HH & MM)
    drawAnimatedSplitFlapTile(ctx, leftX, tileY, tileW, tileH, 10, flipState.hh, flipState.prevHh, hhProg, digitSize);
    drawAnimatedSplitFlapTile(ctx, rightX, tileY, tileW, tileH, 10, flipState.mm, flipState.prevMm, mmProg, digitSize);

    // Floating warm tungsten colon bulbs between HH & MM
    const colX = leftX + tileW + tileGap * 0.5;
    const colAlpha = 0.45 + 0.55 * Math.abs(Math.sin(t * 0.0022));
    for (const dy of [-tileH * 0.16, tileH * 0.16]) {
      ctx.save();
      ctx.fillStyle = `rgba(245, 158, 11, ${colAlpha})`;
      ctx.shadowColor = `rgba(245, 158, 11, ${colAlpha * 0.85})`;
      ctx.shadowBlur = 9;
      ctx.beginPath();
      ctx.arc(colX, axleY + dy, 3.0, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
    }
  }
  function drawStandbyClockStage(ctx, W, H, t) {
    const d = getClockContextData();
    const p = getActiveClockPrefs();
    const driftX = p.pixelShift ? Math.sin(t * 0.00018) * 2.2 : 0;
    const driftY = p.pixelShift ? Math.cos(t * 0.00013) * 1.8 : 0;

    ctx.save();
    ctx.fillStyle = '#000000';
    ctx.fillRect(-6, -6, W + 12, H + 12);
    ctx.translate(driftX, driftY);

    if (p.style === 'flip') {
      drawVintageFlipCalendarClock(ctx, W, H, t, d);
    } else {
      drawAnalogMantelClock(ctx, W, H, t, d);
    }

    ctx.restore();
  }
  window.drawStandaloneStage = function (ctx, W, H, t) {
    if (cfg.ambientOn && isStandalone()) {
      drawAmbientVisualizerStage(ctx, W, H, t);
      return 'ambient';
    }
    if (isNightStandbyActive()) {
      drawStandbyClockStage(ctx, W, H, t);
      return 'clock';
    }
    return false;
  };

  // ===== 5. Standalone AI Voice & Text Assistant =====
  let voiceClearTimer = null;
  function setLocalVoiceStage(phase, text) {
    if (typeof window.setStandaloneVoiceState === 'function') {
      window.setStandaloneVoiceState(phase, text);
    }
  }

  function tryLocalFastIntent(utterance) {
    const t = String(utterance || '').trim();
    if (!t) return null;
    if (/^(下一首|切歌|换一首|换首歌|下一曲|切下一首)/.test(t) || /(帮我|请)?(切歌|换首歌|换一首|下一首|下一曲)/.test(t)) {
      shouldContinueFollowup = false;
      const ok = window.XiaoJuBridge?.sendMediaControl?.('next');
      return ok ? '已为你切到下一首。' : '当前没有在播放音乐，或尚未开启本机音乐控制权限。';
    }
    if (/^(上一首|上一曲|切上一首)/.test(t) || /(帮我|请)?(上一首|上一曲)/.test(t)) {
      shouldContinueFollowup = false;
      const ok = window.XiaoJuBridge?.sendMediaControl?.('prev');
      return ok ? '已为你切回上一首。' : '当前没有在播放音乐，或尚未开启本机音乐控制权限。';
    }
    if (/(暂停|停止播放|别放了|别播了|不听了|关掉音乐|关音乐|停一下|把歌停|把音乐停|把音乐关)/.test(t) || /(暂停|停止|关掉|关闭)(音乐|播放|歌曲|放歌|播歌)/.test(t)) {
      shouldContinueFollowup = false;
      const ok = window.XiaoJuBridge?.sendMediaControl?.('pause');
      return ok ? '好的，已暂停播放。' : '当前没有在播放音乐。';
    }
    if (/(打开|启动|开启).*(播放器|metrolist|metro\s*list|网易云|qq\s*音乐|spotify|youtube\s*music|apple\s*music|music\s*free|酷狗|酷我|魅族音乐)/i.test(t) || /^(打开音乐|打开播放器|启动音乐)$/.test(t)) {
      shouldContinueFollowup = false;
      const ok = window.XiaoJuBridge?.openMusicPlayer?.(t);
      return ok ? '好的，已为你打开音乐播放器。' : '手机上未找到可打开的音乐播放器。';
    }
    const songMatch = t.match(/^(?:帮我|给我|请|我想|我要)?(?:点歌|点一首|点首|放一首|放首|来一首|来首|播放一首|播放|播一首|播|放|听一首|听)(?:一下|一首|首)?\s*(.+)$/);
    if (songMatch && window.XiaoJuBridge?.playSong) {
      const rawQuery = songMatch[1]
        .replace(/[。！!？?，,\s]+$/g, '')
        .replace(/(吧|呀|啊|哦|呢)$/g, '')
        .replace(/^(音乐|歌曲)\s*/, '')
        .trim();
      const isGeneric = !rawQuery || /^(音乐|歌|歌曲|一首歌|首歌|这首歌|音乐吧|歌吧|下一首|上一首)$/.test(rawQuery);
      if (!isGeneric && rawQuery.length >= 2) {
        shouldContinueFollowup = false;
        const cleanQuery = rawQuery.replace(/的(歌|歌曲)$/, '').replace(/的/g, ' ').trim() || rawQuery;
        const res = window.XiaoJuBridge.playSong(cleanQuery);
        if (res?.ok) return `已向播放器发送点歌请求，${cleanQuery}。`;
        return res?.error || `没能启动播放器播放 ${cleanQuery}。`;
      }
    }
    if (/^(继续播放|继续放|恢复播放|播放音乐|开始播放|放歌|把歌打开|播歌|播放|放首歌|听歌)/.test(t) || /(继续|恢复|开始|打开|开启)(播放|听歌|音乐|放歌|播歌)/.test(t) || /(帮我|请)?(放首歌|放歌|把歌打开|打开音乐)/.test(t)) {
      shouldContinueFollowup = false;
      const ok = window.XiaoJuBridge?.sendMediaControl?.('play');
      return ok ? '好的，继续播放。' : '当前没有可恢复的媒体播放器。';
    }
    if (/喝水/.test(t)) {
      triggerHydrateNow(true);
      return '小猫端水杯来啦，记得多喝温水哦。';
    }
    if (/(打开|展开|进入|切到|切换|看看|看下|查看).*(营地|监控|节点|服务器)|(营地监控|小猫营地)/.test(t)) {
      if (cfg.standbyClock) { cfg.standbyClock = false; saveCfg(); }
      if (cfg.ambientOn) setAmbientVisualizer(false);
      syncSheetControls();
      window.openCampView?.();
      return '好的，为你展开像素小猫营地监控。';
    }
    if (/番茄|专注|倒计时/.test(t)) {
      if (/停|取消|关闭/.test(t)) {
        stopLocalPomodoro();
        return '好的，已停止番茄钟。';
      }
      const m = t.match(/(\d+)\s*分钟/);
      const mins = m ? Number(m[1]) : 25;
      startLocalPomodoro(mins, '专注');
      return `已为你开启 ${mins} 分钟本地番茄钟。`;
    }
    if (/律动|频谱|声浪/.test(t)) {
      const on = !/关|停/.test(t);
      setAmbientVisualizer(on);
      return on ? '已开启环境音律动舞台。' : '已关闭环境音律动。';
    }
    if (/床头|时钟|待机/.test(t)) {
      const on = !/关|退出/.test(t);
      cfg.standbyClock = on;
      saveCfg();
      syncSheetControls();
      return on ? '已切换到护眼床头时钟。' : '已退出床头时钟，回到猫眼待机。';
    }
    if (/几点|时间/.test(t)) {
      const d = new Date();
      return `现在是 ${d.getHours()} 点 ${String(d.getMinutes()).padStart(2, '0')} 分。`;
    }
    if (/电量|电池/.test(t)) {
      return phoneBattery.has
        ? `手机当前电量 ${phoneBattery.pct}%${phoneBattery.charging ? '，正在充电' : ''}。`
        : '当前设备暂未返回电量信息。';
    }
    const colorMap = {
      蓝: '#29e3ff', 青: '#29e3ff',
      橘: '#ff9f0a', 橙: '#ff9f0a', 黄: '#f59e0b',
      粉: '#ff6b9d', 红: '#fb7185',
      绿: '#34d399', 紫: '#c084fc', 白: '#e2e8f0',
    };
    if (/换|变|改|切|色/.test(t)) {
      for (const [k, hex] of Object.entries(colorMap)) {
        if (t.includes(k) && (t.includes('色') || /主题|皮肤|眼睛|外观/.test(t) || /换|变|改|切/.test(t))) {
          cfg.themeColor = hex;
          saveCfg();
          window.applyThemeColor?.(hex);
          syncSheetControls();
          return `好的，已切换成${k}色主题。`;
        }
      }
      if (/主题色|换个颜色|换颜色|切个颜色|切换颜色|换个皮肤|换皮肤/.test(t)) {
        const cur = (cfg.themeColor || '#29e3ff').toLowerCase();
        const idx = THEME_PRESETS.findIndex((p) => p.hex.toLowerCase() === cur);
        const next = THEME_PRESETS[(idx + 1) % THEME_PRESETS.length];
        cfg.themeColor = next.hex;
        saveCfg();
        window.applyThemeColor?.(next.hex);
        syncSheetControls();
        return `好的，已切换成${next.name}主题。`;
      }
    }
    return null;
  }

  let cachedMcpTools = [];
  let cachedMcpToolsAt = 0;

  function getEnabledMcpServers() {
    return (Array.isArray(cfg.mcpServers) ? cfg.mcpServers : []).filter(
      (s) => s && s.enabled !== false && s.url && !String(s.transport || '').toLowerCase().includes('stdio')
    );
  }

  function getCachedMcpTools() {
    const srvs = getEnabledMcpServers();
    if (!srvs.length || !window.XiaoJuBridge?.isNative?.()) return [];
    const now = Date.now();
    if (now - cachedMcpToolsAt > 300000 || !cachedMcpTools.length) {
      cachedMcpTools = window.XiaoJuBridge.fetchMcpTools(srvs) || [];
      cachedMcpToolsAt = now;
    }
    return cachedMcpTools;
  }

  let standaloneChatHistory = [];
  let standaloneLastTurnAt = 0;
  let shouldContinueFollowup = false;

  async function askStandaloneAi(prompt) {
    const clean = String(prompt || '').trim();
    if (!clean) return;
    console.log('[XiaoJuVoice] USER:', clean);
    closeSheet();
    if (voiceClearTimer) clearTimeout(voiceClearTimer);
    setLocalVoiceStage('thinking', clean);

    if (/^(拜拜|再见|退下|没事了|好了|先这样|不用了|结束对话)[。！!~～]*$/.test(clean)) {
      shouldContinueFollowup = false;
      standaloneChatHistory = [];
      const bye = '好的，有需要随时叫我。';
      setLocalVoiceStage('speaking', bye);
      speakStandalone(bye);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 12000);
      return;
    }

    shouldContinueFollowup = true;

    const fastReply = tryLocalFastIntent(clean);
    if (fastReply) {
      setLocalVoiceStage('speaking', fastReply);
      speakStandalone(fastReply);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 20000);
      return;
    }

    if (!cfg.llmApiKey || !cfg.llmBaseUrl) {
      shouldContinueFollowup = false;
      const tip = '请先在独立设置中填写接口地址和 API Key，或点击顶部「同步桌面端配置」。';
      setLocalVoiceStage('speaking', tip);
      speakStandalone(tip);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 20000);
      return;
    }

    try {
      const botName = (cfg.wakeWord || '小橘').split(/[,，/|]/)[0].trim() || '小橘';
      const rawBase = cfg.llmBaseUrl.trim().replace(/\/+$/, '');
      const base = /^https?:\/\//i.test(rawBase) ? rawBase : `https://${rawBase}`;
      const url = base.endsWith('/chat/completions') ? base : `${base}/chat/completions`;

      const mcpTools = getCachedMcpTools();
      const toolMap = new Map();
      const oaiTools = [];
      if (window.XiaoJuBridge?.isNative?.()) {
        oaiTools.push(
          {
            type: 'function',
            function: {
              name: 'builtin_web_search',
              description: '联网实时搜索今天的新闻、热点资讯、百科知识或实时信息',
              parameters: {
                type: 'object',
                properties: {
                  query: { type: 'string', description: '简洁的中文或英文搜索关键词' },
                },
                required: ['query'],
              },
            },
          },
          {
            type: 'function',
            function: {
              name: 'builtin_get_weather',
              description: '查询指定城市或当前所在地的实时天气与温度',
              parameters: {
                type: 'object',
                properties: {
                  city: { type: 'string', description: '城市名，如北京、上海；留空则查当前所在地' },
                },
              },
            },
          },
          {
            type: 'function',
            function: {
              name: 'builtin_play_song',
              description: '按歌名、歌手或曲风在手机音乐播放器（如 Metrolist / Spotify / YouTube Music）中搜索并播放指定歌曲',
              parameters: {
                type: 'object',
                properties: {
                  query: { type: 'string', description: '歌曲名或歌手+歌名，如 周杰伦 晴天' },
                },
                required: ['query'],
              },
            },
          },
          {
            type: 'function',
            function: {
              name: 'builtin_set_theme_color',
              description: '切换小橘子 OLED 眼睛与界面主题色',
              parameters: {
                type: 'object',
                properties: {
                  color: { type: 'string', description: '颜色名称（如 冰川蓝/晴空蓝/琥珀橘/樱花粉/翡翠绿/极光紫/红/黄/白）或十六进制色值（如 #ff6b9d），传 next 表示切换到下一个预设色' },
                },
                required: ['color'],
              },
            },
          },
          {
            type: 'function',
            function: {
              name: 'builtin_pomodoro',
              description: '开启或停止手机本地番茄钟/专注倒计时',
              parameters: {
                type: 'object',
                properties: {
                  action: { type: 'string', enum: ['start', 'stop'], description: 'start 开启番茄钟，stop 停止番茄钟' },
                  minutes: { type: 'number', description: '专注分钟数（1~180，默认 25）' },
                  label: { type: 'string', description: '专注任务名（可选，默认 专注）' },
                },
                required: ['action'],
              },
            },
          },
          {
            type: 'function',
            function: {
              name: 'builtin_standby_clock',
              description: '开启或退出护眼床头时钟待机画面',
              parameters: {
                type: 'object',
                properties: {
                  enabled: { type: 'boolean', description: 'true 切到床头时钟，false 退出回到猫眼待机' },
                },
                required: ['enabled'],
              },
            },
          },
          {
            type: 'function',
            function: {
              name: 'builtin_music_control',
              description: '控制手机当前音乐播放（暂停、继续、上一首、下一首、或打开音乐播放器）',
              parameters: {
                type: 'object',
                properties: {
                  action: { type: 'string', enum: ['play', 'pause', 'next', 'prev', 'open'], description: 'play 继续播放，pause 暂停，next 下一首，prev 上一首，open 打开播放器' },
                  app: { type: 'string', description: '当 action=open 时可选指定播放器名称' },
                },
                required: ['action'],
              },
            },
          },
        );
      }
      mcpTools.forEach((t, idx) => {
        const fnName = `mcp_${idx}_${String(t.toolName || 'tool').replace(/[^a-zA-Z0-9_-]/g, '_').slice(0, 44)}`;
        toolMap.set(fnName, t);
        oaiTools.push({
          type: 'function',
          function: {
            name: fnName,
            description: `[${t.serverName}] ${t.description || t.toolName}`.slice(0, 500),
            parameters: t.parameters || { type: 'object', properties: {} },
          },
        });
      });

      if (Date.now() - standaloneLastTurnAt > 90000) {
        standaloneChatHistory = [];
      }
      const sysPrompt =
        `你是${botName}，运行在手机独立模式下的温暖简短桌面 OLED 语音伴侣，请用 1~2 句自然中文回答，不要用 Markdown。` +
        `需要查询信息或执行操作时必须在当前回合直接调用工具并拿到结果后再开口，严禁只口头回复“我帮你查/我去找找”而把球踢回给用户。` +
        `严禁虚构你没有的能力，也严禁假装已经执行了没有成功的操作：你当前能做的是语音聊天、联网查新闻/百科/天气、番茄钟/床头时钟/换主题色、控制手机音乐播放（暂停/继续/上一首/下一首/打开播放器，以及调用 builtin_play_song 点播指定歌曲）` +
        (mcpTools.length > 0
          ? '，以及调用已接入的智能家居/MCP 工具。控制智能家居设备前，如果不确定完整精确的设备名，必须先调用 GetLiveContext（或列表工具）获取完整设备名再操作；只有工具明确返回成功时才能回复已完成，若工具报错或未匹配到设备必须如实告知原因。'
          : '。当前未接入任何智能家居/MCP 工具，如果用户要求开关家电（如灯、空调、电热毯等），请直接如实说明尚未同步智能家居工具，严禁假装已经帮用户开关。');

      const messages = [
        { role: 'system', content: sysPrompt },
        ...standaloneChatHistory.slice(-6),
        { role: 'user', content: clean },
      ];

      const looksLikeEmptyPromise = (txt) => {
        const s = String(txt || '').trim();
        if (!s || s.length > 55 || s.includes('？') || s.includes('?') || s.includes('%')) return false;
        const markers = [
          '我帮你查', '我给你查', '我来查', '我去查', '我去找', '我帮你找', '我给你找',
          '我去看看', '我帮你看', '马上帮你', '立刻帮你', '稍等一下', '请稍等',
          '正在帮你查', '正在为你查', '这就去查', '这就去找', '我先查一下', '我先找一下',
        ];
        return markers.some((m) => s.includes(m));
      };

      let reply = '';
      let calledAnyTool = false;
      let retriedEmptyPromise = false;
      let forceToolNext = false;
      for (let round = 0; round < 5; round++) {
        const reqBody = {
          model: cfg.llmModel || 'deepseek-chat',
          messages,
          max_tokens: 220,
        };
        const useRequired = forceToolNext && oaiTools.length > 0;
        forceToolNext = false;
        if (oaiTools.length > 0) {
          reqBody.tools = oaiTools;
          reqBody.tool_choice = useRequired ? 'required' : 'auto';
        }
        let resp = await fetch(url, {
          method: 'POST',
          headers: {
            'Content-Type': 'application/json',
            'Authorization': `Bearer ${cfg.llmApiKey}`,
          },
          body: JSON.stringify(reqBody),
        });
        let data = await resp.json();
        if (useRequired && (!resp.ok || data?.error)) {
          reqBody.tool_choice = 'auto';
          resp = await fetch(url, {
            method: 'POST',
            headers: {
              'Content-Type': 'application/json',
              'Authorization': `Bearer ${cfg.llmApiKey}`,
            },
            body: JSON.stringify(reqBody),
          });
          data = await resp.json();
        }
        const msg = data?.choices?.[0]?.message;
        const toolCalls = Array.isArray(msg?.tool_calls) ? msg.tool_calls : [];
        if (toolCalls.length > 0 && oaiTools.length > 0) {
          calledAnyTool = true;
          messages.push({
            role: 'assistant',
            content: msg.content || '',
            tool_calls: toolCalls,
          });
          setLocalVoiceStage('thinking', '正在查询并执行…');
          for (const tc of toolCalls) {
            const fnName = tc?.function?.name || '';
            let argsObj = {};
            try { argsObj = JSON.parse(tc?.function?.arguments || '{}'); } catch (_) {}
            let resultText = '工具未找到';
            if (fnName === 'builtin_web_search') {
              console.log('[XiaoJuVoice] WEB_SEARCH:', argsObj.query || '');
              const res = window.XiaoJuBridge.webSearch(argsObj.query || '');
              resultText = JSON.stringify(res || {});
              console.log('[XiaoJuVoice] WEB_SEARCH RESULT:', resultText.slice(0, 220));
            } else if (fnName === 'builtin_get_weather') {
              console.log('[XiaoJuVoice] WEATHER:', argsObj.city || '');
              const res = window.XiaoJuBridge.getWeather(argsObj.city || '');
              resultText = JSON.stringify(res || {});
              console.log('[XiaoJuVoice] WEATHER RESULT:', resultText.slice(0, 220));
            } else if (fnName === 'builtin_play_song') {
              console.log('[XiaoJuVoice] PLAY_SONG:', argsObj.query || '');
              shouldContinueFollowup = false;
              const res = window.XiaoJuBridge.playSong(argsObj.query || '');
              resultText = JSON.stringify(res || {});
              console.log('[XiaoJuVoice] PLAY_SONG RESULT:', resultText.slice(0, 220));
            } else if (fnName === 'builtin_set_theme_color') {
              const rawCol = String(argsObj.color || '').trim();
              const lower = rawCol.toLowerCase();
              let chosen = null;
              if (!rawCol || lower === 'next' || lower === 'random') {
                const cur = (cfg.themeColor || '#29e3ff').toLowerCase();
                const idx = THEME_PRESETS.findIndex((p) => p.hex.toLowerCase() === cur);
                chosen = THEME_PRESETS[(idx + 1) % THEME_PRESETS.length];
              } else if (/^#[0-9a-f]{6}$/i.test(rawCol)) {
                chosen = { hex: rawCol, name: rawCol };
              } else {
                const preset = THEME_PRESETS.find((p) => p.name.includes(rawCol) || rawCol.includes(p.name));
                if (preset) {
                  chosen = preset;
                } else {
                  const cmap = { 蓝: '#29e3ff', 青: '#29e3ff', 橘: '#ff9f0a', 橙: '#ff9f0a', 黄: '#f59e0b', 粉: '#ff6b9d', 红: '#fb7185', 绿: '#34d399', 紫: '#c084fc', 白: '#e2e8f0' };
                  for (const [k, hex] of Object.entries(cmap)) {
                    if (rawCol.includes(k)) { chosen = { hex, name: `${k}色` }; break; }
                  }
                }
              }
              if (chosen) {
                cfg.themeColor = chosen.hex;
                saveCfg();
                window.applyThemeColor?.(chosen.hex);
                syncSheetControls();
                resultText = JSON.stringify({ ok: true, color: chosen.hex, name: chosen.name });
              } else {
                resultText = JSON.stringify({ ok: false, error: '未识别的颜色' });
              }
            } else if (fnName === 'builtin_pomodoro') {
              const act = String(argsObj.action || 'start').toLowerCase();
              if (act === 'stop') {
                stopLocalPomodoro();
                resultText = JSON.stringify({ ok: true, action: 'stop' });
              } else {
                const mins = Math.max(1, Math.min(180, Number(argsObj.minutes) || 25));
                const lbl = String(argsObj.label || '专注').trim() || '专注';
                startLocalPomodoro(mins, lbl);
                resultText = JSON.stringify({ ok: true, action: 'start', minutes: mins, label: lbl });
              }
            } else if (fnName === 'builtin_standby_clock') {
              const on = Boolean(argsObj.enabled);
              cfg.standbyClock = on;
              saveCfg();
              syncSheetControls();
              resultText = JSON.stringify({ ok: true, enabled: on });
            } else if (fnName === 'builtin_music_control') {
              const act = String(argsObj.action || '').toLowerCase();
              shouldContinueFollowup = false;
              if (act === 'open') {
                const ok = Boolean(window.XiaoJuBridge?.openMusicPlayer?.(String(argsObj.app || '')));
                resultText = JSON.stringify({ ok, action: 'open' });
              } else if (['play', 'pause', 'next', 'prev'].includes(act)) {
                const ok = Boolean(window.XiaoJuBridge?.sendMediaControl?.(act));
                resultText = JSON.stringify({ ok, action: act });
              } else {
                resultText = JSON.stringify({ ok: false, error: '不支持的音乐控制动作' });
              }
            } else {
              const meta = toolMap.get(fnName);
              if (meta) {
                // The user may have disabled or deleted a server while the model was responding.
                const server = getEnabledMcpServers().find((s) =>
                  s.url === meta.url && (!s.name || s.name === meta.serverName));
                if (!isStandalone() || !server) {
                  resultText = 'MCP 服务已停用或已断开';
                } else {
                  const res = window.XiaoJuBridge.callMcpTool(server, meta.toolName, argsObj);
                  resultText = res?.ok ? (res.text || '执行成功') : `失败：${res?.error || '未知错误'}`;
                }
              }
            }
            messages.push({
              role: 'tool',
              tool_call_id: tc.id || fnName,
              content: String(resultText).slice(0, 1200),
            });
          }
          continue;
        }
        const candidate = msg?.content?.trim() || '';
        if (
          candidate &&
          oaiTools.length > 0 &&
          !calledAnyTool &&
          !retriedEmptyPromise &&
          round + 1 < 5 &&
          looksLikeEmptyPromise(candidate)
        ) {
          retriedEmptyPromise = true;
          forceToolNext = true;
          messages.push({ role: 'assistant', content: candidate });
          messages.push({
            role: 'user',
            content: '不要只口头答应，请立刻调用相应工具执行或查询，拿到真实结果后再回答。',
          });
          continue;
        }
        reply = candidate || data?.error?.message || '刚才没听清，能再说一遍吗？';
        break;
      }
      if (!reply) reply = '操作已完成。';
      console.log('[XiaoJuVoice] REPLY:', reply);
      standaloneChatHistory.push({ role: 'user', content: clean }, { role: 'assistant', content: reply });
      if (standaloneChatHistory.length > 8) standaloneChatHistory = standaloneChatHistory.slice(-8);
      standaloneLastTurnAt = Date.now();
      setLocalVoiceStage('speaking', reply);
      speakStandalone(reply);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 25000);
    } catch (err) {
      shouldContinueFollowup = false;
      const msg = `请求失败：${err?.message || '请检查网络或接口地址'}`;
      setLocalVoiceStage('speaking', msg);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 5000);
    }
  }

  function getEffectiveAsrConfig() {
    const reuse = cfg.asrReuseLlm !== false;
    return {
      baseUrl: reuse ? (cfg.llmBaseUrl || '') : (cfg.asrBaseUrl || ''),
      apiKey: reuse ? (cfg.llmApiKey || '') : (cfg.asrApiKey || ''),
      model: cfg.asrModel || '',
    };
  }

  function getEffectiveTtsConfig(forceCustom = false) {
    const useCustom = forceCustom || cfg.ttsMode === 'custom_api';
    if (useCustom) {
      const reuse = cfg.ttsReuseLlm !== false;
      return {
        engine: 'custom_api',
        baseUrl: reuse ? (cfg.llmBaseUrl || '') : (cfg.ttsBaseUrl || ''),
        apiKey: reuse ? (cfg.llmApiKey || '') : (cfg.ttsApiKey || ''),
        model: cfg.ttsModel || '',
        voice: cfg.ttsCustomVoice || 'alloy',
      };
    }
    return {
      engine: cfg.ttsEngine === 'system' ? 'system' : 'edge_tts',
      voice: cfg.ttsVoice || 'zh-CN-XiaoxiaoNeural',
      baseUrl: '',
      apiKey: '',
      model: '',
    };
  }

  function speakStandalone(text, forceCustom = false) {
    const clean = String(text || '').trim();
    if (!clean) return;
    window.XiaoJuBridge?.speakStandaloneVoice?.(clean, getEffectiveTtsConfig(forceCustom));
  }

  function syncNativeStandaloneVoice() {
    if (!window.XiaoJuBridge?.isNative?.()) return;
    const asr = getEffectiveAsrConfig();
    window.XiaoJuBridge?.configureStandaloneVoice?.({
      enabled: cfg.wakeEnabled !== false,
      wakeWord: cfg.wakeWord || '小橘',
      asrMode: cfg.asrMode === 'online' ? 'online' : 'local',
      asrBaseUrl: asr.baseUrl,
      asrApiKey: asr.apiKey,
      asrModel: asr.model,
    });
  }

  window.onStandaloneVoicePhase = function (phase, text) {
    if (phase === 'listening' || phase === 'thinking') {
      window.returnToEyesScene?.(false);
    }
    setLocalVoiceStage(phase || 'idle', text || '');
    if (phase === 'error') {
      clearTimeout(voiceClearTimer);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 4500);
    }
  };
  window.onStandaloneSpeakingDone = function () {
    clearTimeout(voiceClearTimer);
    if (shouldContinueFollowup && isStandalone() && window.XiaoJuBridge?.isNative?.()) {
      window.XiaoJuBridge.triggerStandaloneFollowup();
    } else {
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 1200);
    }
  };
  let lastTranscriptText = '';
  let lastTranscriptAt = 0;
  window.onStandaloneVoiceTranscript = function (transcript) {
    const clean = String(transcript || '').trim();
    if (!clean) {
      setLocalVoiceStage('idle', '');
      return;
    }
    const now = Date.now();
    if (clean === lastTranscriptText && now - lastTranscriptAt < 3000) {
      return;
    }
    lastTranscriptText = clean;
    lastTranscriptAt = now;
    askStandaloneAi(clean);
  };

  function hasMicPermission() {
    return window.XiaoJuNative?.hasMicrophonePermission?.() !== false;
  }

  function requestMic() {
    if (window.XiaoJuNative?.requestMicrophone) window.XiaoJuNative.requestMicrophone();
    else window.XiaoJuNative?.openMicrophoneSettings?.();
  }

  function voiceAction(status) {
    const native = window.XiaoJuNative;
    if (!native) return 'listen';
    if (!native.triggerStandaloneListen) return 'unsupported';
    if (cfg.asrMode === 'local') {
      if (status?.downloading) return 'progress';
      if (!status?.installed) return 'download';
    } else {
      const asr = getEffectiveAsrConfig();
      if (!asr.baseUrl.trim() || !asr.model.trim()) return 'configure';
    }
    return hasMicPermission() ? 'listen' : 'permission';
  }

  function syncVoiceAction(status) {
    const btn = document.getElementById('xj-btn-voice');
    if (!btn) return;
    const action = voiceAction(status);
    btn.disabled = action === 'progress' || action === 'unsupported';
    btn.textContent = {
      progress: `下载中 ${status?.progressPct || 0}%`,
      download: status?.error ? '重新下载语音包' : '下载语音包 · 约 230 MB',
      configure: '配置在线识别',
      permission: '授权麦克风',
      listen: '🎙 立即说话',
      unsupported: '当前设备暂不支持',
    }[action];
    const wake = document.getElementById('xj-chk-wake');
    if (wake) {
      wake.checked = cfg.wakeEnabled && action === 'listen';
      wake.disabled = action !== 'listen' && action !== 'permission';
    }
  }

  function startVoiceRecognition() {
    const status = window.XiaoJuBridge?.getOfflineAsrStatus?.();
    const action = voiceAction(status);
    if (action === 'permission') { requestMic(); return; }
    if (action !== 'listen') {
      document.getElementById('xj-model-sec-asr')?.scrollIntoView({ behavior: 'smooth', block: 'center' });
      if (action === 'download') document.getElementById('xj-btn-dl-offline-asr')?.click();
      return;
    }
    if (window.XiaoJuBridge?.isNative?.()) {
      const wakeInp = document.getElementById('xj-wake-word');
      if (wakeInp && wakeInp.value.trim() && wakeInp.value.trim() !== cfg.wakeWord) {
        cfg.wakeWord = wakeInp.value.trim();
        saveCfg();
        syncNativeStandaloneVoice();
      }
      closeSheet();
      window.XiaoJuBridge?.haptic?.('medium');
      window.XiaoJuBridge?.triggerStandaloneListen?.();
      return;
    }
    const SR = window.SpeechRecognition || window.webkitSpeechRecognition;
    if (!SR) {
      openSheet('ai');
      const inp = document.getElementById('xj-ai-input');
      if (inp) {
        inp.placeholder = '当前设备暂不支持语音识别，直接打字提问…';
        inp.focus();
      }
      return;
    }
    closeSheet();
    window.XiaoJuBridge?.haptic?.('medium');
    setLocalVoiceStage('listening', '我在听，请说…');
    try {
      const rec = new SR();
      rec.lang = 'zh-CN';
      rec.interimResults = true;
      rec.maxAlternatives = 1;
      let finalTxt = '';
      rec.onresult = (ev) => {
        let interim = '';
        for (let i = ev.resultIndex; i < ev.results.length; i++) {
          const piece = ev.results[i][0]?.transcript || '';
          if (ev.results[i].isFinal) finalTxt += piece;
          else interim += piece;
        }
        setLocalVoiceStage('listening', finalTxt || interim || '我在听，请说…');
      };
      rec.onerror = () => {
        setLocalVoiceStage('idle', '');
        openSheet('ai');
      };
      rec.onend = () => {
        if (finalTxt.trim()) {
          askStandaloneAi(finalTxt.trim());
        } else {
          setLocalVoiceStage('idle', '');
        }
      };
      rec.start();
    } catch (_) {
      setLocalVoiceStage('idle', '');
      openSheet('ai');
    }
  }

  // ===== 3. Mode-Aware Mobile Control Sheet UI (Hidden in Browser, Single-Page in Paired, 4 Tabs in Standalone) =====
  let sheetEl = null;
  let triggerEl = null;
  let activeTab = 'overview';

  const STANDALONE_TABS = [
    { id: 'overview', icon: '🏠', label: '总览' },
    { id: 'display', icon: '🎨', label: '显示与互动' },
    { id: 'voice', icon: '🎙', label: 'AI 与语音' },
    { id: 'nodes', icon: '📡', label: '节点与 MCP' },
  ];

  function getTriggerInsetStyle() {
    try {
      const raw = window.XiaoJuNative?.getDisplayCutout?.();
      if (raw) {
        const d = JSON.parse(raw);
        const top = Math.max(12, (Number(d.safeTop) || 0) + 10);
        const right = Math.max(16, (Number(d.safeRight) || 0) + 14);
        return { top: `${top}px`, right: `${right}px` };
      }
    } catch (_) {}
    return {
      top: 'max(14px, env(safe-area-inset-top, 14px))',
      right: 'max(18px, env(safe-area-inset-right, 18px))',
    };
  }

  function renderToggleRow(id, label, desc = '') {
    return `
      <label class="xj-switch-row" for="${id}">
        <span class="xj-switch-text">
          <span class="xj-switch-title">${label}</span>
          ${desc ? `<span class="xj-switch-desc">${desc}</span>` : ''}
        </span>
        <span class="xj-switch">
          <input id="${id}" type="checkbox" />
          <span class="xj-slider"></span>
        </span>
      </label>
    `;
  }

  function renderClockPreviews() {
    const d = getClockContextData();
    const tNow = performance.now();
    const cAnalog = document.getElementById('xj-prev-analog');
    if (cAnalog) {
      const pCtx = cAnalog.getContext('2d');
      pCtx.save();
      pCtx.clearRect(0, 0, cAnalog.width, cAnalog.height);
      pCtx.fillStyle = '#050608';
      pCtx.fillRect(0, 0, cAnalog.width, cAnalog.height);
      pCtx.scale(0.5, 0.5);
      drawAnalogMantelClock(pCtx, cAnalog.width * 2, cAnalog.height * 2, tNow, d);
      pCtx.restore();
    }
    const cFlip = document.getElementById('xj-prev-flip');
    if (cFlip) {
      const pCtx = cFlip.getContext('2d');
      pCtx.save();
      pCtx.clearRect(0, 0, cFlip.width, cFlip.height);
      pCtx.fillStyle = '#050608';
      pCtx.fillRect(0, 0, cFlip.width, cFlip.height);
      pCtx.scale(0.5, 0.5);
      drawVintageFlipCalendarClock(pCtx, cFlip.width * 2, cFlip.height * 2, tNow + 1000, d);
      pCtx.restore();
    }
  }

  function renderOfflineAsrModelUi(st) {
    const status = st || window.XiaoJuBridge?.getOfflineAsrStatus?.() || { installed: false, downloading: false, progressPct: 0, error: '' };
    syncVoiceAction(status);
    const desc = document.getElementById('xj-offline-asr-desc');
    const act = document.getElementById('xj-offline-asr-action');
    if (!desc || !act) return;
    if (window.XiaoJuNative && !window.XiaoJuNative.downloadOfflineAsrModel) {
      desc.textContent = '当前设备不支持本地语音识别';
      act.replaceChildren();
      return;
    }
    if (status.error) {
      desc.textContent = `下载失败：${status.error}`;
      desc.style.color = '#fca5a5';
    } else if (status.downloading) {
      desc.textContent = `正在下载离线语音包… ${status.progressPct || 0}%`;
      desc.style.color = '#93c5fd';
    } else if (status.installed) {
      desc.textContent = '已就绪 · 完全本地离线识别（中/英/日/韩/粤）';
      desc.style.color = '#6ee7b7';
    } else {
      desc.textContent = '未下载（约 230MB，下载后断网可用）';
      desc.style.color = '#94a3b8';
    }
    if (status.downloading) {
      act.innerHTML = `<span class="xj-hint">下载中 ${status.progressPct || 0}%</span>`;
    } else if (status.installed) {
      act.innerHTML = `<button class="xj-chip danger" id="xj-btn-del-offline-asr" type="button" style="padding:3px 10px;font-size:11px;">清理</button>`;
      document.getElementById('xj-btn-del-offline-asr')?.addEventListener('click', () => {
        window.XiaoJuBridge?.deleteOfflineAsrModel?.();
        renderOfflineAsrModelUi();
      });
    } else {
      act.innerHTML = `<button class="xj-chip active" id="xj-btn-dl-offline-asr" type="button" style="padding:3px 10px;font-size:11px;">一键下载</button>`;
      document.getElementById('xj-btn-dl-offline-asr')?.addEventListener('click', () => {
        window.XiaoJuBridge?.downloadOfflineAsrModel?.(cfg.useCnMirror !== false);
        renderOfflineAsrModelUi({ installed: false, downloading: true, progressPct: 1, error: '' });
      });
    }
  }

  function setSheetTab(tabId) {
    closeSelectPopover();
    if (tabId === 'connect') tabId = 'overview';
    if (tabId === 'clock' || tabId === 'appearance' || tabId === 'companion') tabId = 'display';
    if (tabId === 'models' || tabId === 'ai') tabId = 'voice';
    if (activeTab !== tabId) sheetEl?.querySelector('.xj-content')?.scrollTo(0, 0);
    activeTab = STANDALONE_TABS.some((t) => t.id === tabId) ? tabId : 'overview';
    sheetEl?.querySelectorAll('.xj-nav-btn').forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.tab === activeTab);
    });
    sheetEl?.querySelectorAll('.xj-pane').forEach((pane) => {
      pane.classList.toggle('active', pane.dataset.pane === activeTab);
    });
    if (activeTab === 'display') renderClockPreviews();
    if (activeTab === 'voice') renderOfflineAsrModelUi();
  }

  function openSheet(focusSection) {
    if (!sheetEl) return;
    shouldContinueFollowup = false;
    window.returnToEyesScene?.(true);
    if (focusSection === 'ai' || focusSection === 'models') {
      setSheetTab('voice');
    } else if (focusSection === 'clock' || focusSection === 'appearance' || focusSection === 'companion') {
      setSheetTab('display');
    } else if (focusSection === 'connect') {
      setSheetTab('overview');
    } else if (focusSection && STANDALONE_TABS.some((t) => t.id === focusSection)) {
      setSheetTab(focusSection);
    }
    syncSheetControls();
    sheetEl.classList.add('open');
    if (activeTab === 'display') renderClockPreviews();
    if (activeTab === 'voice') renderOfflineAsrModelUi();
  }

  function closeSheet() {
    closeSelectPopover();
    window._xjSheetClosedAt = performance.now();
    sheetEl?.classList.remove('open');
  }

  function setChecked(id, val) {
    const el = document.getElementById(id);
    if (el) el.checked = !!val;
  }

  function setValIfIdle(id, val) {
    const el = document.getElementById(id);
    if (el && document.activeElement !== el) el.value = val;
  }

  function syncSheetControls() {
    if (!sheetEl) return;
    const mode = window.XiaoJuBridge?.getMode?.() || 'standalone';
    const base = window.XiaoJuBridge?.getApiBase?.() || '';
    const paired = mode === 'paired';
    const isNative = Boolean(window.XiaoJuBridge?.isNative?.());

    const dialog = document.getElementById('xj-panel');
    if (dialog) dialog.classList.toggle('mode-paired', paired);

    const pairedBody = document.getElementById('xj-paired-body');
    const standaloneBody = document.getElementById('xj-standalone-body');
    if (pairedBody) pairedBody.style.display = paired ? 'flex' : 'none';
    if (standaloneBody) standaloneBody.style.display = paired ? 'none' : 'flex';

    const badge = document.getElementById('xj-mode-badge');
    if (badge) {
      badge.textContent = paired ? '已连桌面' : '独立模式';
      badge.classList.toggle('paired', paired);
    }

    if (paired && base) {
      if (cfg.lastDesktopUrl !== base) {
        cfg.lastDesktopUrl = base;
        saveCfg();
      }
    }

    const detectedDesktop = window.XiaoJuBridge?.getDetectedDesktopUrl?.() || '';
    const canSyncDesktop = !paired && Boolean(detectedDesktop || cfg.lastDesktopUrl || cfg.manualUrl);
    const reconnectBtn = document.getElementById('xj-btn-reconnect-desktop');
    if (reconnectBtn) {
      reconnectBtn.style.display = paired ? 'none' : 'inline-flex';
      reconnectBtn.disabled = false;
      reconnectBtn.textContent = '一键连回桌面端';
    }
    const syncDesktopBtn = document.getElementById('xj-btn-sync-desktop');
    if (syncDesktopBtn) {
      syncDesktopBtn.style.display = canSyncDesktop ? 'inline-flex' : 'none';
      if (!syncDesktopBtn.disabled) syncDesktopBtn.textContent = '同步桌面端配置';
    }

    const pairedAddr = document.getElementById('xj-paired-addr');
    if (pairedAddr) {
      pairedAddr.textContent = `桌面端地址：${base || '自动发现中'}`;
    }

    const micControl = document.getElementById('xj-chk-paired-mic');
    if (micControl) micControl.closest('.xj-switch-row').style.display = isNative ? '' : 'none';
    const micOn = window.XiaoJuBridge?.isPairedMicEnabled?.() ?? false;
    setChecked('xj-chk-paired-mic', micOn && hasMicPermission());

    const pct = cfg.brightness >= 0 ? Math.round(cfg.brightness * 100) : 70;
    ['xj-brightness', 'xj-brightness-paired'].forEach((id) => {
      const el = document.getElementById(id);
      if (el) el.value = String(pct);
    });
    ['xj-brightness-val', 'xj-brightness-val-paired'].forEach((id) => {
      const el = document.getElementById(id);
      if (el) el.textContent = `${pct}%`;
    });

    setChecked('xj-chk-motion', cfg.motionOn !== false);
    setChecked('xj-chk-motion-paired', cfg.motionOn !== false);
    setChecked('xj-chk-facedown', cfg.faceDownSleep !== false);
    setChecked('xj-chk-facedown-paired', cfg.faceDownSleep !== false);
    renderMobileBondCards();

    setChecked('xj-chk-auto-night', !!cfg.autoNightClock);
    setChecked('xj-chk-pixel-shift', cfg.pixelShift !== false);
    setChecked('xj-chk-night-dim', cfg.nightDim !== false);
    setChecked('xj-chk-ambient', !!cfg.ambientOn && hasMicPermission());
    setChecked('xj-chk-hydrate', cfg.hydrateOn !== false);

    const selHydrate = document.getElementById('xj-hydrate-mins');
    if (selHydrate) selHydrate.value = String(cfg.hydrateMins || 60);

    const selNightStart = document.getElementById('xj-night-start');
    const selNightEnd = document.getElementById('xj-night-end');
    if (selNightStart) selNightStart.value = String(cfg.nightStartHour ?? 23);
    if (selNightEnd) selNightEnd.value = String(cfg.nightEndHour ?? 7);

    document.getElementById('xj-btn-clock-analog')?.classList.toggle('active', cfg.clockStyle !== 'flip');
    document.getElementById('xj-btn-clock-flip')?.classList.toggle('active', cfg.clockStyle === 'flip');
    const standbyBtn = document.getElementById('xj-btn-standby');
    if (standbyBtn) {
      standbyBtn.textContent = cfg.standbyClock ? '退出床头时钟' : '立即显示床头时钟';
      standbyBtn.classList.toggle('active', !!cfg.standbyClock);
    }

    const pomoActive = !!(window.D?.pomodoro?.active && window.D.pomodoro.ends_at > Date.now() / 1000);
    document.getElementById('xj-btn-pomo-stop')?.classList.toggle('active', pomoActive);

    setValIfIdle('xj-manual-url-paired', cfg.manualUrl || base || cfg.lastDesktopUrl || '');
    setValIfIdle('xj-manual-url', cfg.manualUrl || cfg.lastDesktopUrl || '');
    setValIfIdle('xj-camp-endpoints', cfg.campEndpoints || '');
    setValIfIdle('xj-llm-base', cfg.llmBaseUrl || '');
    setValIfIdle('xj-llm-model', cfg.llmModel || '');
    setValIfIdle('xj-llm-key', cfg.llmApiKey || '');

    // Voice & Models sync
    setChecked('xj-chk-wake', cfg.wakeEnabled !== false);
    setValIfIdle('xj-wake-word', cfg.wakeWord || '小橘');
    const asrModeSel = document.getElementById('xj-asr-mode');
    if (asrModeSel) asrModeSel.value = cfg.asrMode === 'online' ? 'online' : 'local';
    setChecked('xj-chk-cn-mirror', cfg.useCnMirror !== false);
    const asrLocalBox = document.getElementById('xj-asr-local-box');
    const asrOnlineBox = document.getElementById('xj-asr-online-box');
    if (asrLocalBox) asrLocalBox.style.display = cfg.asrMode === 'online' ? 'none' : 'block';
    if (asrOnlineBox) asrOnlineBox.style.display = cfg.asrMode === 'online' ? 'block' : 'none';
    renderOfflineAsrModelUi();

    setChecked('xj-chk-asr-reuse', cfg.asrReuseLlm !== false);
    setValIfIdle('xj-asr-base', cfg.asrBaseUrl || '');
    setValIfIdle('xj-asr-key', cfg.asrApiKey || '');
    setValIfIdle('xj-asr-model', cfg.asrModel || '');

    const asrCred = document.getElementById('xj-asr-custom-cred');
    if (asrCred) asrCred.style.display = cfg.asrReuseLlm !== false ? 'none' : 'block';

    const effAsr = getEffectiveAsrConfig();
    const asrReady = Boolean(effAsr.baseUrl && effAsr.model);
    const asrDesc = document.getElementById('xj-voice-asr-desc');
    const asrGoBtn = document.getElementById('xj-btn-goto-asr-model');
    if (asrDesc && asrGoBtn) {
      asrDesc.textContent = asrReady
        ? `已配置 · ${effAsr.model}${cfg.asrReuseLlm !== false ? '（复用推理接口）' : ''}`
        : '尚未配置：请先前往「模型」填写在线听写模型名';
      asrDesc.style.color = asrReady ? '#6ee7b7' : '#fca5a5';
      asrGoBtn.textContent = asrReady ? '修改' : '去配置';
      asrGoBtn.classList.toggle('active', !asrReady);
    }

    const ttsModeSel = document.getElementById('xj-tts-mode');
    if (ttsModeSel) ttsModeSel.value = cfg.ttsMode === 'custom_api' ? 'custom_api' : 'builtin';
    const ttsVoiceSel = document.getElementById('xj-tts-voice');
    if (ttsVoiceSel) {
      const key = `${cfg.ttsEngine === 'system' ? 'system' : 'edge_tts'}::${cfg.ttsVoice || 'zh-CN-XiaoxiaoNeural'}`;
      if (Array.from(ttsVoiceSel.options).some((o) => o.value === key)) ttsVoiceSel.value = key;
    }
    const ttsBuiltinBox = document.getElementById('xj-tts-builtin-box');
    const ttsCustomBox = document.getElementById('xj-tts-custom-box');
    if (ttsBuiltinBox) ttsBuiltinBox.style.display = cfg.ttsMode === 'custom_api' ? 'none' : 'block';
    if (ttsCustomBox) ttsCustomBox.style.display = cfg.ttsMode === 'custom_api' ? 'block' : 'none';

    setChecked('xj-chk-tts-reuse', cfg.ttsReuseLlm !== false);
    setValIfIdle('xj-tts-base', cfg.ttsBaseUrl || '');
    setValIfIdle('xj-tts-key', cfg.ttsApiKey || '');
    setValIfIdle('xj-tts-model', cfg.ttsModel || '');
    setValIfIdle('xj-tts-custom-voice', cfg.ttsCustomVoice || '');
    const ttsCred = document.getElementById('xj-tts-custom-cred');
    if (ttsCred) ttsCred.style.display = cfg.ttsReuseLlm !== false ? 'none' : 'block';

    const effTts = getEffectiveTtsConfig(true);
    const ttsReady = Boolean(effTts.baseUrl && (effTts.model || cfg.ttsCustomVoice));
    const ttsDesc = document.getElementById('xj-voice-tts-desc');
    const ttsGoBtn = document.getElementById('xj-btn-goto-tts-model');
    const ttsPrevBtn = document.getElementById('xj-btn-preview-tts-voice-tab');
    if (ttsDesc && ttsGoBtn) {
      ttsDesc.textContent = ttsReady
        ? `已配置 · 音色 ${cfg.ttsCustomVoice || 'alloy'}${effTts.model ? `（${effTts.model}）` : ''}`
        : '尚未配置：请先前往「模型」填写自定义音色模型';
      ttsDesc.style.color = ttsReady ? '#6ee7b7' : '#fca5a5';
      ttsGoBtn.textContent = ttsReady ? '修改' : '去配置';
      ttsGoBtn.classList.toggle('active', !ttsReady);
      if (ttsPrevBtn) ttsPrevBtn.style.display = ttsReady ? 'inline-flex' : 'none';
    }

    const mediaCard = document.getElementById('xj-media-perm-card');
    const mediaBtn = document.getElementById('xj-btn-media-perm');
    if (mediaCard && mediaBtn) {
      const localMusic = isStandalone() && typeof window.XiaoJuNative?.getInstalledMusicApps === 'function';
      mediaCard.style.display = localMusic ? 'block' : 'none';
      const granted = Boolean(window.XiaoJuBridge?.hasNotificationAccess?.());
      mediaBtn.textContent = granted ? '已授权读取本机音乐' : '去授权读取手机正在播放的音乐';
      mediaBtn.classList.toggle('active', !granted);

      const overlayBtn = document.getElementById('xj-btn-overlay-perm');
      if (overlayBtn) {
        const overlayOk = Boolean(window.XiaoJuBridge?.hasOverlayPermission?.());
        overlayBtn.style.display = overlayOk ? 'none' : 'block';
        overlayBtn.textContent = '开启「显示在上层」权限';
        overlayBtn.classList.toggle('active', !overlayOk);
      }

      const musicSel = document.getElementById('xj-music-app');
      if (localMusic && musicSel) {
        const apps = window.XiaoJuBridge?.getInstalledMusicApps?.() || [];
        const preferred = window.XiaoJuBridge?.getPreferredMusicApp?.() || '';
        const sig = apps.map((a) => `${a.pkg}:${a.label}`).join('|');
        if (musicSel.dataset.sig !== sig) {
          musicSel.dataset.sig = sig;
          musicSel.innerHTML = '';
          musicSel.closest('.xj-row').style.display = apps.length ? '' : 'none';
          if (apps.length > 1) {
            musicSel.appendChild(new Option('自动（跟随最近播放）', ''));
          }
          apps.forEach((a) => {
            const opt = document.createElement('option');
            opt.value = a.pkg;
            opt.textContent = a.label || a.pkg;
            musicSel.appendChild(opt);
          });
        }
        musicSel.value = apps.length === 1 ? apps[0].pkg
          : apps.some((app) => app.pkg === preferred) ? preferred : '';
        musicSel.disabled = apps.length < 2;
      }
    }

    sheetEl.querySelectorAll('#xj-swatches .xj-sw').forEach((btn) => {
      const active = (btn.dataset.hex || '').toLowerCase() === (cfg.themeColor || '#29e3ff').toLowerCase();
      btn.classList.toggle('active', active);
    });
    syncCustomSelectLabels();
    renderDiscoveredLanProbes();
    renderSyncedMcpList();
  }

  function applyLocalPrefs() {
    if (cfg.themeColor && isStandalone()) {
      window.applyThemeColor?.(cfg.themeColor);
    }
    if (typeof window.onSensingUpdate === 'function' && isStandalone()) {
      window.onSensingUpdate({
        oled_pixel_shift: cfg.pixelShift !== false,
        oled_night_dim: cfg.nightDim !== false,
      });
    }
    window.setMotionConfig?.({
      motionOn: cfg.motionOn !== false,
      faceDownSleep: cfg.faceDownSleep !== false,
    });
    if (cfg.brightness > 0 && window.XiaoJuBridge?.isNative?.()) {
      window.XiaoJuBridge.setBrightness(cfg.brightness);
    }
  }

  function bindCheck(id, key, after) {
    document.getElementById(id)?.addEventListener('change', (ev) => {
      cfg[key] = !!ev.target.checked;
      saveCfg();
      if (after) after(cfg[key]);
      syncSheetControls();
    });
  }

  function mountUi() {
    // Pure browser secondary display: no mobile settings gear or overlay needed
    if (!window.XiaoJuBridge?.isNative?.()) return;
    if (document.getElementById('xj-standalone-trigger')) return;

    const style = document.createElement('style');
    style.textContent = `
      #xj-standalone-trigger{
        position:fixed;z-index:50;width:36px;height:36px;border-radius:999px;
        border:1px solid rgba(255,255,255,0.22);
        background:rgba(15,23,42,0.72);color:rgba(255,255,255,0.92);
        font-size:16px;display:flex;align-items:center;justify-content:center;
        opacity:0;transition:opacity .35s ease,transform .18s ease;
        cursor:pointer;backdrop-filter:blur(8px);-webkit-backdrop-filter:blur(8px);
      }
      #xj-standalone-trigger.visible{opacity:0.92;}
      #xj-standalone-trigger:active{opacity:1;transform:scale(1.06);}

      #xj-standalone-sheet{
        position:fixed;inset:0;z-index:90;display:none;align-items:center;justify-content:center;
        padding:12px;box-sizing:border-box;
        background:rgba(0,0,0,0.62);backdrop-filter:blur(12px);-webkit-backdrop-filter:blur(12px);
        font-family:-apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif;color:#f4f4f5;
      }
      #xj-standalone-sheet.open{display:flex;}

      .xj-dialog{
        width:min(94vw,720px);height:min(90vh,420px);
        display:flex;flex-direction:column;overflow:hidden;
        background:rgba(18,20,26,0.96);border:1px solid rgba(255,255,255,0.12);
        border-radius:18px;box-shadow:0 24px 60px rgba(0,0,0,0.6);
      }
      .xj-dialog.mode-paired{
        width:min(92vw,560px);height:auto;max-height:88vh;
      }
      .xj-head{
        display:flex;align-items:center;justify-content:space-between;
        padding:11px 16px;border-bottom:1px solid rgba(255,255,255,0.08);flex:0 0 auto;
      }
      .xj-head-left{display:flex;align-items:center;gap:8px;min-width:0;overflow-x:auto;white-space:nowrap;}
      .xj-head-left>*,.xj-close{flex:none;}
      .xj-notices{flex:none;max-height:32vh;overflow-y:auto;overscroll-behavior:contain;}
      .xj-paired-body>.xj-card{flex:none;}
      .xj-title{font-size:14px;font-weight:600;letter-spacing:0.2px;}
      .xj-badge{
        font-size:10.5px;padding:2px 8px;border-radius:999px;
        background:rgba(255,255,255,0.08);color:#cbd5e1;
      }
      .xj-badge.paired{background:rgba(16,185,129,0.18);color:#6ee7b7;border:1px solid rgba(16,185,129,0.3);}
      .xj-close{
        border:none;background:rgba(255,255,255,0.1);color:#e2e8f0;
        width:26px;height:26px;border-radius:999px;font-size:13px;cursor:pointer;
      }

      .xj-paired-body{
        flex:1;min-height:0;overflow-y:auto;padding:12px 14px 16px;
        display:flex;flex-direction:column;gap:10px;box-sizing:border-box;
      }
      .xj-body{flex:1;min-height:0;display:flex;flex-direction:row;}
      .xj-nav{
        min-height:0;overflow-y:auto;overscroll-behavior:contain;
        width:132px;flex:0 0 auto;padding:10px 8px;box-sizing:border-box;
        border-right:1px solid rgba(255,255,255,0.08);
        display:flex;flex-direction:column;gap:4px;background:rgba(255,255,255,0.02);
      }
      .xj-nav-btn{
        flex:none;white-space:nowrap;
        display:flex;align-items:center;gap:8px;width:100%;padding:9px 10px;
        border:none;border-radius:10px;background:transparent;color:#94a3b8;
        font-size:12.5px;font-weight:500;cursor:pointer;text-align:left;
        transition:background .15s,color .15s;
      }
      .xj-nav-btn.active{background:rgba(10,132,255,0.2);color:#f8fafc;}
      .xj-nav-ic{font-size:13px;width:18px;text-align:center;}

      .xj-content{flex:1;min-width:0;overflow-y:auto;padding:12px 14px 16px;box-sizing:border-box;}
      .xj-pane{display:none;flex-direction:column;gap:10px;}
      .xj-pane.active{display:flex;}

      .xj-card{
        background:rgba(255,255,255,0.04);border:1px solid rgba(255,255,255,0.07);
        border-radius:12px;padding:10px 12px;
      }
      .xj-card-head{display:flex;align-items:center;justify-content:space-between;margin-bottom:6px;}
      .xj-card-title{font-size:11.5px;font-weight:600;color:#94a3b8;}
      .xj-hint{font-size:11.5px;color:#94a3b8;line-height:1.45;}

      .xj-grid{display:flex;flex-wrap:wrap;gap:6px;}
      .xj-chip{
        display:inline-flex;align-items:center;justify-content:center;gap:4px;
        padding:5px 11px;border-radius:999px;border:1px solid rgba(255,255,255,0.14);
        background:rgba(255,255,255,0.06);color:#e2e8f0;font-size:11.5px;cursor:pointer;
        transition:background .15s,border-color .15s;
      }
      .xj-chip.active{background:#0a84ff;border-color:#0a84ff;color:#fff;}
      .xj-chip.danger{color:#fca5a5;border-color:rgba(248,113,113,0.3);}

      .xj-row{display:flex;align-items:center;gap:8px;margin-top:8px;}
      .xj-row:first-child{margin-top:0;}
      .xj-inp,.xj-sel{
        flex:1;min-width:0;height:32px;padding:0 10px;border-radius:9px;
        border:1px solid rgba(255,255,255,0.14);background:rgba(0,0,0,0.42);
        color:#f8fafc;font-size:12px;outline:none;box-sizing:border-box;
      }
      .xj-inp:focus,.xj-sel:focus{border-color:rgba(10,132,255,0.7);}
      select.xj-sel.xj-sel-enhanced{display:none!important;}
      .xj-select-btn{
        flex:1;min-width:0;height:32px;padding:0 10px;border-radius:9px;
        border:1px solid rgba(255,255,255,0.14);background:rgba(255,255,255,0.06);
        color:#f8fafc;font-size:12px;outline:none;box-sizing:border-box;
        display:flex;align-items:center;justify-content:space-between;gap:8px;
        cursor:pointer;text-align:left;transition:border-color .15s,background .15s;
      }
      .xj-select-btn:active,.xj-select-btn.open{
        border-color:rgba(10,132,255,0.75);background:rgba(10,132,255,0.12);
      }
      .xj-select-btn-label{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;flex:1;min-width:0;}
      .xj-select-btn-caret{font-size:10px;color:#94a3b8;flex:0 0 auto;transition:transform .16s;}
      .xj-select-btn.open .xj-select-btn-caret{transform:rotate(180deg);color:#60a5fa;}
      #xj-select-popover{
        position:fixed;z-index:120;display:none;flex-direction:column;gap:2px;
        min-width:160px;max-height:220px;overflow-y:auto;padding:5px;box-sizing:border-box;
        background:rgba(22,25,33,0.98);border:1px solid rgba(255,255,255,0.16);
        border-radius:12px;box-shadow:0 16px 40px rgba(0,0,0,0.72);
        backdrop-filter:blur(16px);-webkit-backdrop-filter:blur(16px);
      }
      #xj-select-popover.open{display:flex;}
      .xj-opt-group{
        font-size:10px;font-weight:600;color:#64748b;padding:5px 8px 2px;
        letter-spacing:0.3px;user-select:none;
      }
      .xj-opt-item{
        display:flex;align-items:center;justify-content:space-between;gap:8px;
        width:100%;padding:7px 9px;border:none;border-radius:8px;
        background:transparent;color:#e2e8f0;font-size:12px;text-align:left;
        cursor:pointer;box-sizing:border-box;
      }
      .xj-opt-item:active{background:rgba(255,255,255,0.1);}
      .xj-opt-item.active{background:rgba(10,132,255,0.22);color:#fff;font-weight:600;}
      .xj-opt-check{font-size:11px;color:#60a5fa;flex:0 0 auto;}

      .xj-sw-row{display:flex;gap:12px;align-items:center;flex-wrap:wrap;}
      .xj-sw{width:24px;height:24px;border-radius:50%;border:2px solid transparent;cursor:pointer;transition:transform .15s;}
      .xj-sw.active{border-color:#fff;transform:scale(1.12);box-shadow:0 0 0 2px rgba(255,255,255,0.2);}

      .xj-switch-row{
        display:flex;align-items:center;justify-content:space-between;gap:12px;
        padding:7px 0;cursor:pointer;border-top:1px solid rgba(255,255,255,0.05);
      }
      .xj-switch-row:first-of-type{border-top:none;padding-top:2px;}
      .xj-switch-row:last-of-type{padding-bottom:2px;}
      .xj-switch-text{display:flex;flex-direction:column;gap:2px;min-width:0;}
      .xj-switch-title{font-size:12.5px;color:#e2e8f0;}
      .xj-switch-desc{font-size:10.5px;color:#64748b;}
      .xj-switch{position:relative;width:38px;height:22px;flex:0 0 auto;display:inline-block;}
      .xj-switch input{opacity:0;width:0;height:0;}
      .xj-slider{
        position:absolute;inset:0;border-radius:999px;background:rgba(255,255,255,0.16);
        transition:background .18s;
      }
      .xj-slider::before{
        content:"";position:absolute;width:16px;height:16px;left:3px;top:3px;border-radius:50%;
        background:#fff;transition:transform .18s;box-shadow:0 1px 3px rgba(0,0,0,0.4);
      }
      .xj-switch input:checked + .xj-slider{background:#0a84ff;}
      .xj-switch input:checked + .xj-slider::before{transform:translateX(16px);}

      .xj-clock-grid{display:grid;grid-template-columns:1fr 1fr;gap:10px;}
      .xj-clock-card{
        position:relative;display:flex;flex-direction:column;align-items:center;gap:6px;
        padding:10px 8px 8px;border-radius:12px;background:#0a0b0e;
        border:1.5px solid rgba(255,255,255,0.10);color:#cbd5e1;cursor:pointer;
        transition:border-color .16s,box-shadow .16s,transform .12s;
      }
      .xj-clock-card:active{transform:scale(0.98);}
      .xj-clock-card.active{
        border-color:#0a84ff;
        box-shadow:0 0 0 2px rgba(10,132,255,0.28), inset 0 0 18px rgba(10,132,255,0.08);
        color:#fff;
      }
      .xj-clock-card-label{font-size:11px;font-weight:600;letter-spacing:0.2px;}
      .xj-clock-card .xj-clock-check{
        position:absolute;top:6px;right:6px;width:16px;height:16px;border-radius:50%;
        background:#0a84ff;color:#fff;font-size:10px;display:none;align-items:center;justify-content:center;
      }
      .xj-clock-card.active .xj-clock-check{display:flex;}

      @media (max-width:520px){
        .xj-dialog{height:min(84vh,600px);}
        .xj-body{flex-direction:column;}
        .xj-nav{
          width:100%;flex-direction:row;border-right:none;
          border-bottom:1px solid rgba(255,255,255,0.08);padding:6px 8px;
        }
        .xj-nav-btn{width:auto;flex:1 0 auto;justify-content:center;padding:7px 6px;font-size:12px;}
      }
    `;
    document.head.appendChild(style);

    triggerEl = document.createElement('button');
    triggerEl.id = 'xj-standalone-trigger';
    triggerEl.type = 'button';
    triggerEl.title = '设置';
    triggerEl.textContent = '⚙';
    const pos = getTriggerInsetStyle();
    triggerEl.style.top = pos.top;
    triggerEl.style.right = pos.right;
    triggerEl.addEventListener('click', (ev) => {
      ev.stopPropagation();
      window.XiaoJuBridge?.haptic?.('light');
      openSheet();
    });
    document.body.appendChild(triggerEl);

    let startupGrace = true;
    let touchRevealUntil = 0;
    const syncTriggerVisibility = () => {
      if (!triggerEl) return;
      const p = getTriggerInsetStyle();
      triggerEl.style.top = p.top;
      triggerEl.style.right = p.right;
      const revealed = Date.now() < touchRevealUntil;
      triggerEl.classList.toggle('visible', startupGrace || revealed);
    };
    window.addEventListener('pointerdown', () => {
      touchRevealUntil = Date.now() + 6000;
      syncTriggerVisibility();
    }, { passive: true });
    syncTriggerVisibility();
    setTimeout(() => {
      startupGrace = false;
      syncTriggerVisibility();
    }, 5000);
    setInterval(syncTriggerVisibility, 600);

    sheetEl = document.createElement('div');
    sheetEl.id = 'xj-standalone-sheet';
    sheetEl.innerHTML = `
      <div class="xj-dialog" id="xj-panel">
        <div class="xj-head">
          <div class="xj-head-left">
            <span class="xj-title">小橘设置</span>
            <span id="xj-app-ver" class="xj-hint" style="display:none;font-size:11px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;"></span>
            <span id="xj-mode-badge" class="xj-badge">独立模式</span>
            <button id="xj-btn-reconnect-desktop" class="xj-chip active" type="button" style="display:none;padding:3px 10px;font-size:11px;margin-left:4px;">一键连回桌面端</button>
            <button id="xj-btn-sync-desktop" class="xj-chip" type="button" style="display:none;padding:3px 10px;font-size:11px;">同步桌面端配置</button>
            <button id="xj-btn-check-update" class="xj-chip" type="button" style="display:none;padding:3px 10px;font-size:11px;">检查更新</button>
            <button id="xj-btn-copy-diag" class="xj-chip" type="button" style="padding:3px 10px;font-size:11px;">复制诊断</button>
          </div>
          <button id="xj-btn-close" class="xj-close" type="button">✕</button>
        </div>
        <div class="xj-notices">
        <details id="xj-update-options" style="display:none;padding:6px 14px;font-size:12px">
          <summary>版本更新与隐私</summary>
          ${renderToggleRow('xj-auto-update', '自动检查更新', '关闭后仍可手动检查')}
          ${renderToggleRow('xj-statistics', '参与使用统计', '每天最多发送一次随机安装标识、平台、架构和版本，关闭后停止发送。')}
        </details>
        <div id="xj-update-bar" style="display:none;padding:8px 14px;border-bottom:1px solid rgba(56,189,248,0.22);background:rgba(14,165,233,0.12);align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap;">
          <div style="min-width:0;flex:1;">
            <div id="xj-update-title" style="font-size:12px;font-weight:600;color:#e0f2fe;">检查更新中…</div>
            <div id="xj-update-sub" style="font-size:11px;color:#94a3b8;margin-top:2px;"></div>
          </div>
          <div style="display:flex;align-items:center;gap:6px;">
            <button id="xj-btn-install-update" class="xj-chip active" type="button" style="display:none;padding:4px 12px;font-size:11px;font-weight:600;">立即下载安装</button>
          </div>
        </div>
        <div id="xj-desktop-picker" style="display:none;padding:8px 14px;border-bottom:1px solid rgba(255,255,255,0.08);background:rgba(10,132,255,0.08);">
          <div id="xj-desktop-picker-title" style="font-size:11px;color:#94a3b8;margin-bottom:6px;">可用桌面端，点击连接：</div>
          <div id="xj-desktop-picker-list" style="display:flex;flex-wrap:wrap;gap:6px;"></div>
        </div>
        </div>

        <!-- Paired Mode: Clean Single-Page Local Hardware & Connection View -->
        <div class="xj-paired-body" id="xj-paired-body" style="display:none;">
          <div class="xj-card">
            <div class="xj-card-head">
              <span class="xj-card-title">桌面连接</span>
              <span id="xj-paired-addr" class="xj-hint"></span>
            </div>
            <div class="xj-row" style="justify-content:flex-end;">
              <button id="xj-btn-qr-pair-paired" class="xj-chip active" type="button">扫码配对</button>
              <button id="xj-btn-unpair-paired" class="xj-chip danger" type="button">断开</button>
            </div>
          </div>

          <div class="xj-card" id="xj-bond-card-paired"></div>

          <div class="xj-card">
            <div class="xj-card-head">
              <span class="xj-card-title">本机硬件与体感</span>
              <span id="xj-brightness-val-paired" class="xj-hint">70%</span>
            </div>
            <div class="xj-row">
              <span class="xj-hint" style="white-space:nowrap;">屏幕亮度</span>
              <input id="xj-brightness-paired" type="range" min="5" max="100" value="70" style="flex:1;accent-color:#0a84ff;" />
            </div>
            ${renderToggleRow('xj-chk-paired-mic', '手机作为电脑无线麦克风', '开启后会持续将麦克风声音发送给已连接的电脑')}
            ${renderToggleRow('xj-chk-motion-paired', '陀螺仪眼神随动', '倾斜手机眼神跟随，摇一摇会晕眩')}
            ${renderToggleRow('xj-chk-facedown-paired', '扣放桌面自动休眠与静音', '屏幕朝下休眠并联动电脑静音、暂停')}
          </div>
        </div>

        <!-- Standalone Mode: 4 Unified Preference Tabs (Aligned with Desktop) -->
        <div class="xj-body" id="xj-standalone-body">
          <nav class="xj-nav">
            ${STANDALONE_TABS.map((t) => `
              <button class="xj-nav-btn${t.id === activeTab ? ' active' : ''}" data-tab="${t.id}" type="button">
                <span class="xj-nav-ic">${t.icon}</span><span>${t.label}</span>
              </button>
            `).join('')}
          </nav>

          <div class="xj-content">
            <section class="xj-pane${activeTab === 'overview' ? ' active' : ''}" data-pane="overview">
              <div class="xj-card">
                <div class="xj-card-head"><span class="xj-card-title">连接桌面端</span></div>
                <div class="xj-row">
                  <input id="xj-manual-url" class="xj-inp" type="text" placeholder="局域网地址，如 192.168.x.x:8089" />
                  <button id="xj-btn-qr-pair" class="xj-chip" type="button">扫码配对</button>
                  <button id="xj-btn-pair" class="xj-chip active" type="button">连接</button>
                </div>
                <div id="xj-pair-error" role="status" style="color:#fca5a5;font-size:12px"></div>
              </div>

              <div class="xj-card" id="xj-bond-card-standalone"></div>

              <div class="xj-card">
                <div class="xj-card-head"><span class="xj-card-title">番茄专注</span></div>
                <div class="xj-grid">
                  <button class="xj-chip" id="xj-btn-pomo-25" type="button">🍅 25 分钟</button>
                  <button class="xj-chip" id="xj-btn-pomo-45" type="button">🍅 45 分钟</button>
                  <button class="xj-chip" id="xj-btn-pomo-stop" type="button">停止专注</button>
                </div>
              </div>
            </section>

            <section class="xj-pane${activeTab === 'display' ? ' active' : ''}" data-pane="display">
              <div class="xj-card">
                <div class="xj-card-head"><span class="xj-card-title">主题配色</span></div>
                <div class="xj-sw-row" id="xj-swatches">
                  ${THEME_PRESETS.map((p) => `<button type="button" class="xj-sw" data-hex="${p.hex}" title="${p.name}" style="background:${p.hex}"></button>`).join('')}
                </div>
              </div>

              <div class="xj-card">
                <div class="xj-card-head">
                  <span class="xj-card-title">屏幕亮度</span>
                  <span id="xj-brightness-val" class="xj-hint">70%</span>
                </div>
                <div class="xj-row">
                  <input id="xj-brightness" type="range" min="5" max="100" value="70" style="flex:1;accent-color:#0a84ff;" />
                </div>
              </div>

              <div class="xj-card" id="xj-media-perm-card" style="display:none;">
                <div class="xj-card-head"><span class="xj-card-title">本机音乐自动联动</span></div>
                <button id="xj-btn-media-perm" class="xj-chip active" type="button" style="width:100%;">去授权读取手机正在播放的音乐</button>
                <div class="xj-row" style="margin-top:10px;">
                  <span class="xj-hint" style="white-space:nowrap;">点歌播放器</span>
                  <select id="xj-music-app" class="xj-sel">
                    <option value="">自动（跟随最近播放）</option>
                  </select>
                </div>
                <button id="xj-btn-overlay-perm" class="xj-chip active" type="button" style="display:none;width:100%;margin-top:8px;">开启「显示在上层」权限</button>
              </div>

              <div class="xj-card">
                <div class="xj-card-head"><span class="xj-card-title">声浪与体感</span></div>
                ${renderToggleRow('xj-chk-ambient', '环境声浪律动', '用手机麦克风捕捉外放音乐节奏')}
                ${renderToggleRow('xj-chk-motion', '陀螺仪眼神随动', '倾斜手机眼神跟随，摇一摇会晕眩')}
                ${renderToggleRow('xj-chk-facedown', '扣放桌面自动休眠', '屏幕朝下自动进入纯黑 OLED 省电态')}
              </div>

              <div class="xj-card">
                <div class="xj-card-head"><span class="xj-card-title">定时喝水提醒</span></div>
                ${renderToggleRow('xj-chk-hydrate', '白天定时喝水提醒', '仅在 08:00–22:00 提醒')}
                <div class="xj-row">
                  <span class="xj-hint" style="white-space:nowrap;">提醒间隔</span>
                  <select id="xj-hydrate-mins" class="xj-sel">
                    <option value="45">每 45 分钟</option>
                    <option value="60">每 60 分钟</option>
                    <option value="90">每 90 分钟</option>
                  </select>
                </div>
              </div>

              <div class="xj-card">
                <div class="xj-card-head">
                  <span class="xj-card-title">床头时钟</span>
                  <button class="xj-chip" id="xj-btn-standby" type="button" style="padding:3px 10px;font-size:11px;">立即显示床头时钟</button>
                </div>
                <div class="xj-clock-grid">
                  <button class="xj-clock-card" id="xj-btn-clock-analog" type="button">
                    <span class="xj-clock-check">✓</span>
                    <canvas id="xj-prev-analog" width="280" height="168" style="width:140px;height:84px;border-radius:8px;display:block;"></canvas>
                    <span class="xj-clock-card-label">双铃复古圆盘</span>
                  </button>
                  <button class="xj-clock-card" id="xj-btn-clock-flip" type="button">
                    <span class="xj-clock-check">✓</span>
                    <canvas id="xj-prev-flip" width="280" height="168" style="width:140px;height:84px;border-radius:8px;display:block;"></canvas>
                    <span class="xj-clock-card-label">机械翻页日历</span>
                  </button>
                </div>
                ${renderToggleRow('xj-chk-auto-night', '深夜自动切床头时钟', '到达下方设定的深夜时段自动进入低亮时钟')}
                <div class="xj-row" style="gap:8px;">
                  <span class="xj-hint" style="white-space:nowrap;">开始</span>
                  <select id="xj-night-start" class="xj-sel">
                    ${Array.from({ length: 24 }, (_, h) => `<option value="${h}">${String(h).padStart(2, '0')}:00</option>`).join('')}
                  </select>
                  <span class="xj-hint" style="white-space:nowrap;">结束</span>
                  <select id="xj-night-end" class="xj-sel">
                    ${Array.from({ length: 24 }, (_, h) => `<option value="${h}">${String(h).padStart(2, '0')}:00</option>`).join('')}
                  </select>
                </div>
              </div>

              <div class="xj-card">
                <div class="xj-card-head"><span class="xj-card-title">OLED 护眼</span></div>
                ${renderToggleRow('xj-chk-pixel-shift', '防烧屏微像素漂移', '定时轻微位移保护 OLED 屏幕')}
                ${renderToggleRow('xj-chk-night-dim', '夜间自动护眼压暗', '深夜时段降低发光亮度不刺眼')}
              </div>
            </section>

            <section class="xj-pane${activeTab === 'voice' ? ' active' : ''}" data-pane="voice">
              <div class="xj-card">
                <div class="xj-card-head"><span class="xj-card-title">1. 推理模型（小橘的大脑 · OpenAI 兼容）</span></div>
                <div class="xj-row">
                  <input id="xj-llm-base" class="xj-inp" type="text" placeholder="接口地址，如 https://api.openai.com/v1" />
                  <input id="xj-llm-model" class="xj-inp" type="text" placeholder="模型名" style="max-width:130px" />
                </div>
                <div class="xj-row">
                  <input id="xj-llm-key" class="xj-inp" type="password" placeholder="API Key（仅存本机，可留空用本地指令）" />
                </div>
              </div>

              <div class="xj-card">
                <div class="xj-card-head"><span class="xj-card-title">2. 怎么叫醒小橘（内置离线唤醒）</span></div>
                ${renderToggleRow('xj-chk-wake', '开启语音唤醒', '开启后会在手机上持续监听唤醒词')}
                <div class="xj-row">
                  <span class="xj-hint" style="white-space:nowrap;">唤醒词</span>
                  <input id="xj-wake-word" class="xj-inp" type="text" placeholder="任意中文唤醒词，如：小橘、小粉、小蓝" />
                  <button class="xj-chip active" id="xj-btn-voice" type="button">🎙 立即说话</button>
                </div>
              </div>

              <div class="xj-card" id="xj-model-sec-asr">
                <div class="xj-card-head"><span class="xj-card-title">3. 怎么听懂你说的话（ASR）</span></div>
                <div class="xj-row">
                  <select id="xj-asr-mode" class="xj-sel">
                    <option value="local">本地离线识别（免费 · 断网可用）</option>
                    <option value="online">在线语音识别（省空间 · 需联网）</option>
                  </select>
                </div>
                <div id="xj-asr-local-box" style="margin-top:8px;">
                  <div class="xj-row" style="justify-content:space-between;">
                    <span id="xj-offline-asr-desc" class="xj-hint">检测中…</span>
                    <div id="xj-offline-asr-action"></div>
                  </div>
                  ${renderToggleRow('xj-chk-cn-mirror', '下载使用国内加速镜像')}
                </div>
                <div id="xj-asr-online-box" style="display:none;margin-top:8px;">
                  ${renderToggleRow('xj-chk-asr-reuse', '复用推理模型的地址与 Key')}
                  <div id="xj-asr-custom-cred" style="display:none;">
                    <div class="xj-row">
                      <input id="xj-asr-base" class="xj-inp" type="text" placeholder="识别接口地址，如 https://.../v1" />
                    </div>
                    <div class="xj-row">
                      <input id="xj-asr-key" class="xj-inp" type="password" placeholder="API Key（本地自建可留空）" />
                    </div>
                  </div>
                  <div class="xj-row">
                    <input id="xj-asr-model" class="xj-inp" type="text" placeholder="识别模型名，如 whisper-1 或音频识别模型" />
                  </div>
                </div>
              </div>

              <div class="xj-card" id="xj-model-sec-tts">
                <div class="xj-card-head"><span class="xj-card-title">4. 小橘的声音（TTS）</span></div>
                <div class="xj-row">
                  <select id="xj-tts-mode" class="xj-sel">
                    <option value="builtin">免费内置音色（微软高清 / 系统离线）</option>
                    <option value="custom_api">自定义语音模型（大模型 / 声音克隆）</option>
                  </select>
                </div>
                <div id="xj-tts-builtin-box" style="margin-top:8px;">
                  <div class="xj-row">
                    <select id="xj-tts-voice" class="xj-sel">
                      <optgroup label="微软高清在线音色（免费）">
                        <option value="edge_tts::zh-CN-XiaoxiaoNeural">晓晓（温暖自然 · 女声）</option>
                        <option value="edge_tts::zh-CN-XiaoyiNeural">晓伊（活泼亲切 · 女声）</option>
                        <option value="edge_tts::zh-CN-YunxiNeural">云希（阳光青年 · 男声）</option>
                        <option value="edge_tts::zh-CN-YunjianNeural">云健（沉稳播音 · 男声）</option>
                        <option value="edge_tts::zh-CN-liaoning-XiaobeiNeural">晓北（东北方言 · 女声）</option>
                      </optgroup>
                      <optgroup label="手机系统离线音色">
                        <option value="system::default">系统自带离线语音</option>
                      </optgroup>
                    </select>
                    <button class="xj-chip" id="xj-btn-preview-tts" type="button" style="flex:0 0 auto;white-space:nowrap;padding:3px 10px;font-size:11px;">试听</button>
                  </div>
                </div>
                <div id="xj-tts-custom-box" style="display:none;margin-top:8px;">
                  ${renderToggleRow('xj-chk-tts-reuse', '复用推理模型的地址与 Key')}
                  <div id="xj-tts-custom-cred" style="display:none;">
                    <div class="xj-row">
                      <input id="xj-tts-base" class="xj-inp" type="text" placeholder="语音接口地址（/v1/audio/speech）" />
                    </div>
                    <div class="xj-row">
                      <input id="xj-tts-key" class="xj-inp" type="password" placeholder="API Key（本地自建可留空）" />
                    </div>
                  </div>
                  <div class="xj-row">
                    <input id="xj-tts-model" class="xj-inp" type="text" placeholder="合成模型名（如 tts-1）" />
                    <input id="xj-tts-custom-voice" class="xj-inp" type="text" placeholder="音色 / Voice ID" />
                    <button class="xj-chip" id="xj-btn-preview-tts-custom" type="button" style="flex:0 0 auto;padding:3px 10px;font-size:11px;">试听</button>
                  </div>
                </div>
              </div>
            </section>

            <section class="xj-pane${activeTab === 'nodes' ? ' active' : ''}" data-pane="nodes">
              <div class="xj-card">
                <div class="xj-card-head">
                  <span class="xj-card-title">营地监控节点（活动状态）</span>
                  <button id="xj-btn-discover-camp" class="xj-chip active" type="button" style="padding:3px 10px;font-size:11px;">自动探测</button>
                </div>
                <div class="xj-row">
                  <input id="xj-camp-endpoints" class="xj-inp" type="text" placeholder="如 PVE=192.168.x.x:8006, NAS=192.168.x.x:5000" />
                </div>
                <div id="xj-camp-discover-box" style="display:none;margin-top:8px;">
                  <div class="xj-row" style="justify-content:space-between;margin-top:0;margin-bottom:6px;">
                    <span id="xj-camp-discover-hint" class="xj-hint">点击即可加入或移除活动状态监控：</span>
                    <button id="xj-btn-add-all-camp" class="xj-chip active" type="button" style="display:none;flex:0 0 auto;white-space:nowrap;padding:3px 10px;font-size:11px;">一键全部添加</button>
                  </div>
                  <div id="xj-camp-discover-list" class="xj-grid"></div>
                </div>
              </div>

              <div class="xj-card">
                <div class="xj-card-head">
                  <span class="xj-card-title">外部能力（MCP）</span>
                  <div class="xj-grid" style="align-items:center;">
                    <span id="xj-mcp-count" class="xj-hint">0 个</span>
                    <button id="xj-btn-mcp-refresh" class="xj-chip" type="button" style="padding:3px 9px;font-size:11px;">刷新</button>
                    <button id="xj-btn-mcp-toggle-add" class="xj-chip active" type="button" style="padding:3px 9px;font-size:11px;">+ 添加</button>
                  </div>
                </div>
                <div id="xj-mcp-list" class="xj-grid"></div>
                <div id="xj-mcp-status" class="xj-hint" style="display:none;margin-top:6px;"></div>
                <div id="xj-mcp-add-box" style="display:none;margin-top:10px;padding-top:10px;border-top:1px solid rgba(255,255,255,0.08);">
                  <div class="xj-row">
                    <input id="xj-mcp-add-name" class="xj-inp" type="text" placeholder="名称，如 home_assistant" style="max-width:150px" />
                    <input id="xj-mcp-add-url" class="xj-inp" type="text" placeholder="地址，如 http://192.168.2.20:8123/api/mcp" />
                  </div>
                  <div class="xj-row">
                    <input id="xj-mcp-add-token" class="xj-inp" type="password" placeholder="Bearer Token（可选，如 HA 长期访问令牌）" />
                    <button id="xj-btn-mcp-save" class="xj-chip active" type="button" style="white-space:nowrap;">保存</button>
                  </div>
                </div>
              </div>
            </section>
          </div>
        </div>
      </div>
    `;
    document.body.appendChild(sheetEl);

    sheetEl.addEventListener('click', (ev) => {
      if (ev.target === sheetEl) closeSheet();
    });
    sheetEl.querySelector('.xj-nav')?.addEventListener('click', (ev) => {
      const btn = ev.target.closest('.xj-nav-btn');
      if (btn?.dataset.tab) setSheetTab(btn.dataset.tab);
    });
    document.getElementById('xj-btn-close')?.addEventListener('click', closeSheet);

    // ===== Android Native In-App Update Check & Installer =====
    (function initNativeUpdaterUi() {
      const hasNativeUpdater = Boolean(window.XiaoJuNative && typeof window.XiaoJuNative.checkForUpdates === 'function');
      const verBadge = document.getElementById('xj-app-ver');
      const btnCheck = document.getElementById('xj-btn-check-update');
      const bar = document.getElementById('xj-update-bar');
      const titleEl = document.getElementById('xj-update-title');
      const subEl = document.getElementById('xj-update-sub');
      const btnInstall = document.getElementById('xj-btn-install-update');
      if (!hasNativeUpdater || !btnCheck || !bar) return;

      const native = window.XiaoJuNative;
      if (native.isStatisticsEnabled && native.isTelemetryEnabled) {
        document.getElementById('xj-update-options').style.display = '';
        const auto = document.getElementById('xj-auto-update');
        const stats = document.getElementById('xj-statistics');
        auto.checked = native.isTelemetryEnabled();
        stats.checked = native.isStatisticsEnabled();
        if (!native.statisticsAvailable?.()) stats.closest('label').style.display = 'none';
        auto.onchange = () => native.setTelemetryEnabled(auto.checked);
        stats.onchange = () => native.setStatisticsEnabled(stats.checked);
        if (native.needsStatisticsNotice?.()) {
          const note = document.createElement('aside');
          note.setAttribute('role', 'status');
          note.style.cssText = 'position:fixed;left:50%;bottom:max(12px,env(safe-area-inset-bottom));transform:translateX(-50%);width:min(420px,82vw);padding:14px 16px;border:1px solid #334155;border-radius:16px;background:#101722f7;color:#e2e8f0;font:13px/1.6 system-ui;z-index:2147483646;text-align:left';
          note.innerHTML = `<b>帮助小橘统计装机量</b>
            <div style="color:#b8c6d9;margin-top:4px">默认开启，30 秒后开始。每天仅发送随机安装标识、平台、架构和版本，不含文件或对话。可随时在「版本更新与隐私」关闭。</div>
            <div style="display:flex;gap:10px;justify-content:flex-end;margin-top:10px">
              <button class="xj-chip" type="button">关闭统计</button>
              <button class="xj-chip" type="button">知道了</button>
            </div>`;
          let timer;
          const choose = value => {
            clearInterval(timer);
            native.setStatisticsEnabled(value);
            stats.checked = value;
            note.remove();
            stats.onchange = () => native.setStatisticsEnabled(stats.checked);
          };
          stats.checked = true;
          stats.onchange = () => choose(stats.checked);
          const [disable, accept] = note.querySelectorAll('button');
          disable.onclick = () => choose(false);
          accept.onclick = () => choose(true);
          document.body.appendChild(note);
          // Android WebView can be visible without DOM focus. Pause for system dialogs.
          let visibleTicks = 0;
          timer = setInterval(() => {
            if (document.hidden || native.isStatisticsWindowFocused?.() === false) {
              visibleTicks = 0;
            } else if (++visibleTicks >= 60) {
              choose(true);
            }
          }, 500);
        }
      }
      btnCheck.style.display = '';
      let latestDownloadUrl = '';
      let latestVer = '';
      let currentVer = '';
      try {
        currentVer = String(window.XiaoJuNative.getAppVersion?.() || '');
      } catch (_) {}
      const syncVerBadge = (v) => {
        if (verBadge && v) {
          verBadge.textContent = `v${v}`;
          verBadge.style.display = '';
        }
      };
      syncVerBadge(currentVer);
      btnCheck.textContent = '检查更新';

      const setTriggerDot = (show) => {
        if (!triggerEl) return;
        triggerEl.style.boxShadow = show
          ? '0 0 0 2px rgba(56,189,248,0.85), 0 0 12px rgba(56,189,248,0.65)'
          : '';
      };

      const renderUpdateInfo = (info, fromManual = false) => {
        if (!info || typeof info !== 'object') return;
        const cur = String(info.current_ver || currentVer || '');
        const lat = String(info.latest_ver || cur || '');
        const hasUpd = Boolean(info.has_update);
        const dlUrl = String(info.download_url || '').trim();
        const err = info.error ? String(info.error) : '';
        currentVer = cur || currentVer;
        syncVerBadge(currentVer);
        latestVer = lat;
        latestDownloadUrl = dlUrl;
        btnCheck.disabled = false;

        if (hasUpd) {
          btnCheck.textContent = `发现 v${lat}`;
          btnCheck.classList.add('active');
          setTriggerDot(true);
          bar.style.display = 'flex';
          titleEl.textContent = `发现新版本 v${lat}（当前 v${cur}）`;
          subEl.style.color = '#94a3b8';
          subEl.textContent = dlUrl ? '验证发行签名、文件摘要与应用签名后安装' : '暂无适配本机的可验证安装包';
          if (dlUrl && typeof window.XiaoJuNative?.downloadAndInstallUpdate === 'function') {
            btnInstall.style.display = '';
            btnInstall.disabled = false;
            btnInstall.textContent = '立即下载安装';
          } else {
            btnInstall.style.display = 'none';
          }
        } else {
          btnCheck.textContent = '检查更新';
          btnCheck.classList.remove('active');
          setTriggerDot(false);
          btnInstall.style.display = 'none';
          if (fromManual) {
            bar.style.display = 'flex';
            if (err) {
              titleEl.textContent = '检查更新失败';
              subEl.style.color = '#f87171';
              subEl.textContent = err;
            } else {
              titleEl.textContent = `已是最新版本 v${cur}`;
              subEl.style.color = '#86efac';
              subEl.textContent = '当前已是最新发行版';
            }
          }
        }
      };

      let awaitingManual = false;
      btnCheck.addEventListener('click', () => {
        awaitingManual = true;
        btnCheck.disabled = true;
        btnCheck.textContent = '检查中…';
        bar.style.display = 'flex';
        titleEl.textContent = '正在检查最新版本…';
        subEl.style.color = '#94a3b8';
        subEl.textContent = '';
        btnInstall.style.display = 'none';
        try { window.XiaoJuNative.checkForUpdates(); } catch (_) {}
      });

      btnInstall?.addEventListener('click', () => {
        if (!latestDownloadUrl) return;
        btnInstall.disabled = true;
        btnInstall.textContent = '准备下载…';
        subEl.style.color = '#94a3b8';
        subEl.textContent = '正在连接下载源…';
        try {
          window.XiaoJuNative.downloadAndInstallUpdate(latestDownloadUrl);
        } catch (e) {
          btnInstall.disabled = false;
          btnInstall.textContent = '重试下载';
          subEl.style.color = '#f87171';
          subEl.textContent = String(e?.message || '启动下载失败');
        }
      });

      window.addEventListener('xiaoju-update', (ev) => {
        const wasManual = awaitingManual;
        awaitingManual = false;
        renderUpdateInfo(ev?.detail, wasManual);
      });

      window.addEventListener('xiaoju-update-progress', (ev) => {
        const d = ev?.detail || {};
        const st = String(d.state || '');
        const pct = Number(d.pct) || 0;
        const msg = String(d.message || '');
        bar.style.display = 'flex';
        if (st === 'downloading') {
          btnInstall.style.display = '';
          btnInstall.disabled = true;
          btnInstall.textContent = pct > 0 ? `下载中 ${pct}%` : '下载中…';
          subEl.style.color = '#7dd3fc';
          subEl.textContent = msg;
        } else if (st === 'installing') {
          btnInstall.style.display = '';
          btnInstall.disabled = false;
          btnInstall.textContent = '重新调起安装';
          subEl.style.color = '#86efac';
          subEl.textContent = msg || '请在系统安装界面点击“安装”完成升级';
        } else if (st === 'need_permission') {
          btnInstall.style.display = '';
          btnInstall.disabled = false;
          btnInstall.textContent = '已授权，继续安装';
          subEl.style.color = '#fbbf24';
          subEl.textContent = msg || '请先允许“安装未知应用”权限';
        } else if (st === 'error') {
          btnInstall.style.display = '';
          btnInstall.disabled = false;
          btnInstall.textContent = '重试下载';
          subEl.style.color = '#f87171';
          subEl.textContent = msg || '下载失败，请重试';
        }
      });

      try {
        const cached = window.XiaoJuNative.getUpdateStatus?.();
        if (cached) renderUpdateInfo(JSON.parse(cached), false);
      } catch (_) {}
    })();
    document.getElementById('xj-btn-copy-diag')?.addEventListener('click', async (ev) => {
      const btn = ev.currentTarget;
      const orig = btn.textContent;
      btn.disabled = true;
      btn.textContent = '生成中…';
      try {
        const paired = !isStandalone();
        const bridge = window.XiaoJuBridge || null;
        const lines = [
          '<details>',
          '<summary>XiaoJu Desk 移动端/副屏诊断报告（已自动脱敏）</summary>',
          '',
          `- **运行模式**: \`${paired ? 'desktop_paired' : 'standalone'}\``,
          `- **宿主桥接**: \`${bridge ? (bridge.platform || 'native') : 'web_browser'}\``,
          `- **屏幕与方向**: \`${window.innerWidth}x${window.innerHeight}\` (dpr=\`${window.devicePixelRatio || 1}\`, orientation=\`${screen?.orientation?.type || 'unknown'}\`)`,
          `- **UserAgent**: \`${String(navigator.userAgent || '').slice(0, 140)}\``,
          `- **独立模式配置**: wakeEnabled=\`${!!cfg.wakeEnabled}\`, asrMode=\`${cfg.asrMode || 'local'}\`, ttsMode=\`${cfg.ttsMode || 'builtin'}\`, llmConfigured=\`${!!(cfg.llmApiKey && cfg.llmBaseUrl)}\`, mcpCount=\`${Array.isArray(cfg.mcpServers) ? cfg.mcpServers.length : 0}\``,
        ];
        if (paired) {
          try {
            const r = await fetch('/api/diagnostics', { cache: 'no-store' });
            if (r.ok) {
              const j = await r.json();
              if (j && j.markdown) {
                lines.push('', '---', '', j.markdown);
              }
            }
          } catch (_) {}
        }
        lines.push('', '</details>');
        const text = lines.join('\n');
        if (navigator.clipboard && navigator.clipboard.writeText) {
          await navigator.clipboard.writeText(text);
        } else {
          const ta = document.createElement('textarea');
          ta.value = text;
          ta.style.position = 'fixed';
          ta.style.opacity = '0';
          document.body.appendChild(ta);
          ta.select();
          document.execCommand('copy');
          ta.remove();
        }
        btn.textContent = '已复制 ✓';
        setTimeout(() => { btn.textContent = orig; }, 1800);
      } catch (_) {
        btn.textContent = '复制失败';
        setTimeout(() => { btn.textContent = orig; }, 1800);
      } finally {
        btn.disabled = false;
      }
    });

    // Paired mode bindings
    // The system prompt must follow a user gesture. A denied grant never arms a future stream.
    for (const id of ['xj-chk-wake', 'xj-chk-ambient']) {
      document.getElementById(id)?.addEventListener('change', ev => {
        if (!ev.target.checked || hasMicPermission()) return;
        ev.stopImmediatePropagation();
        ev.target.checked = false;
        requestMic();
      }, true);
    }
    document.getElementById('xj-chk-paired-mic')?.addEventListener('change', (ev) => {
      const enabled = ev.target.checked;
      if (!hasMicPermission()) ev.target.checked = false;
      window.XiaoJuBridge?.setPairedMicEnabled?.(enabled);
      window.XiaoJuBridge?.haptic?.('light');
    });
    const connectManual = (inputId) => {
      const input = document.getElementById(inputId);
      const raw = input.value.trim();
      const error = document.getElementById('xj-pair-error');
      let target;
      try {
        target = new URL(/^https?:\/\//i.test(raw) ? raw : 'http://' + raw);
        if (!target.hostname || target.username || target.password || target.pathname !== '/') throw Error();
      } catch (_) {
        error.textContent = '请填写电脑「总览 → 连接副屏」中的地址和端口';
        return;
      }
      error.textContent = '';
      const url = target.origin;
      input.value = url;
      cfg.manualUrl = url;
      saveCfg();
      const btn = document.getElementById('xj-btn-pair');
      btn.textContent = '连接中…';
      window.XiaoJuBridge?.setManualDesktopUrl?.(url);
    };
    window.addEventListener('xiaoju:connection-failed', () => {
      if (!isStandalone()) return;
      document.getElementById('xj-btn-pair').textContent = '重试';
      document.getElementById('xj-pair-error').textContent = '未找到小橘。请确认电脑端已启动、在同一网络，并核对地址和端口。';
    });
    const triggerQrPair = () => {
      closeSheet();
      window.XiaoJuBridge?.scanPairingQr?.();
    };
    document.getElementById('xj-btn-qr-pair-paired')?.addEventListener('click', triggerQrPair);
    document.getElementById('xj-btn-qr-pair')?.addEventListener('click', triggerQrPair);
    document.getElementById('xj-btn-pair')?.addEventListener('click', () => connectManual('xj-manual-url'));
    document.getElementById('xj-btn-reconnect-desktop')?.addEventListener('click', () => {
      const btn = document.getElementById('xj-btn-reconnect-desktop');
      const target = (cfg.lastDesktopUrl || cfg.manualUrl || '').trim();
      if (btn) {
        btn.disabled = true;
        btn.textContent = '正在搜索桌面端…';
      }
      const ok = window.XiaoJuBridge?.reconnectDesktop?.(target);
      if (!ok) {
        if (btn) { btn.disabled = false; btn.textContent = '一键连回桌面端'; }
        setSheetTab('connect');
        const inp = document.getElementById('xj-manual-url');
        if (inp) { inp.focus(); inp.select(); }
        return;
      }
      setTimeout(() => {
        if (window.XiaoJuBridge?.getMode?.() !== 'paired' && btn) {
          btn.disabled = false;
          btn.textContent = '未发现，再试一次';
        }
      }, 4500);
    });
    document.getElementById('xj-btn-sync-desktop')?.addEventListener('click', () => {
      const btn = document.getElementById('xj-btn-sync-desktop');
      const target = (
        cfg.lastDesktopUrl ||
        cfg.manualUrl ||
        window.XiaoJuBridge?.getDetectedDesktopUrl?.() ||
        ''
      ).trim();
      if (!target) {
        if (btn) btn.textContent = '未检测到桌面端';
        return;
      }
      if (btn) { btn.disabled = true; btn.textContent = '同步中…'; }
      setTimeout(() => {
        const res = window.XiaoJuBridge?.fetchDesktopSyncConfig?.(target);
        if (!res || !res.ok) {
          if (btn) {
            btn.disabled = false;
            btn.textContent = res?.error ? '同步失败，重试' : '桌面端未响应';
          }
          return;
        }
        if (res.llm) {
          if (res.llm.base_url) cfg.llmBaseUrl = res.llm.base_url;
          if (res.llm.api_key !== undefined) cfg.llmApiKey = res.llm.api_key;
          if (res.llm.model) cfg.llmModel = res.llm.model;
        }
        if (res.voice) {
          const v = res.voice;
          if (typeof v.enabled === 'boolean') cfg.wakeEnabled = v.enabled;
          if (v.wake_word) cfg.wakeWord = v.wake_word;
          if (v.asr_mode) cfg.asrMode = v.asr_mode === 'online' ? 'online' : 'local';
          if (typeof v.use_cn_mirror === 'boolean') cfg.useCnMirror = v.use_cn_mirror;
          if (typeof v.asr_reuse_llm === 'boolean') cfg.asrReuseLlm = v.asr_reuse_llm;
          if (v.asr_base_url !== undefined) cfg.asrBaseUrl = v.asr_base_url;
          if (v.asr_api_key !== undefined) cfg.asrApiKey = v.asr_api_key;
          if (v.asr_model !== undefined) cfg.asrModel = v.asr_model;
          if (v.tts_mode) cfg.ttsMode = v.tts_mode === 'custom_api' ? 'custom_api' : 'builtin';
          if (v.tts_engine) cfg.ttsEngine = v.tts_engine === 'system' ? 'system' : 'edge_tts';
          if (v.tts_voice) {
            if (v.tts_mode === 'custom_api') cfg.ttsCustomVoice = v.tts_voice;
            else cfg.ttsVoice = v.tts_voice;
          }
          if (typeof v.tts_reuse_llm === 'boolean') cfg.ttsReuseLlm = v.tts_reuse_llm;
          if (v.tts_base_url !== undefined) cfg.ttsBaseUrl = v.tts_base_url;
          if (v.tts_api_key !== undefined) cfg.ttsApiKey = v.tts_api_key;
          if (v.tts_model !== undefined) cfg.ttsModel = v.tts_model;
        }
        if (res.appearance) {
          if (res.appearance.theme_color) cfg.themeColor = res.appearance.theme_color;
          if (typeof res.appearance.oled_pixel_shift === 'boolean') cfg.pixelShift = res.appearance.oled_pixel_shift;
          if (typeof res.appearance.oled_night_dim === 'boolean') cfg.nightDim = res.appearance.oled_night_dim;
        }
        if (Array.isArray(res.camp_probes) && res.camp_probes.length) {
          const entries = parseEndpointEntries(cfg.campEndpoints);
          res.camp_probes.forEach((p) => {
            if (p?.hostPort && !hasEndpointHostPort(entries.join(','), p.hostPort)) {
              entries.push(`${p.name || p.hostPort}=${p.hostPort}`);
            }
          });
          cfg.campEndpoints = entries.slice(0, 16).join(', ');
        }
        if (Array.isArray(res.mcp_servers)) {
          cfg.mcpServers = res.mcp_servers;
          cachedMcpTools = [];
          cachedMcpToolsAt = 0;
        }
        saveCfg();
        applyLocalPrefs();
        syncNativeStandaloneVoice();
        lastLanProbeAt = 0;
        syncSheetControls();
        pollPhoneTelemetry();
        window.XiaoJuBridge?.haptic?.('medium');
        if (btn) {
          btn.disabled = false;
          btn.textContent = '已同步 ✓';
          setTimeout(() => { if (btn && !btn.disabled) btn.textContent = '同步桌面端配置'; }, 2400);
        }
      }, 30);
    });
    document.getElementById('xj-btn-add-all-camp')?.addEventListener('click', () => {
      if (!lastDiscoveredLanProbes.length) return;
      const entries = parseEndpointEntries(cfg.campEndpoints);
      lastDiscoveredLanProbes.forEach((item) => {
        if (!hasEndpointHostPort(entries.join(','), item.hostPort)) {
          entries.push(`${item.name}=${item.hostPort}`);
        }
      });
      cfg.campEndpoints = entries.slice(0, 16).join(', ');
      saveCfg();
      const inp = document.getElementById('xj-camp-endpoints');
      if (inp) inp.value = cfg.campEndpoints;
      lastLanProbeAt = 0;
      renderDiscoveredLanProbes();
      pollPhoneTelemetry();
      window.XiaoJuBridge?.haptic?.('light');
    });
    document.getElementById('xj-btn-unpair-paired')?.addEventListener('click', () => {
      const curBase = window.XiaoJuBridge?.getApiBase?.() || cfg.manualUrl || '';
      if (curBase) cfg.lastDesktopUrl = curBase;
      cfg.manualUrl = '';
      saveCfg();
      window.XiaoJuBridge?.setManualDesktopUrl?.('');
      syncSheetControls();
    });

    // Shared brightness & motion bindings
    const onBrightnessInput = (ev) => {
      const pct = Number(ev.target.value);
      const level = Math.max(0.05, Math.min(1, pct / 100));
      cfg.brightness = level;
      saveCfg();
      window.XiaoJuBridge?.setBrightness?.(level);
      syncSheetControls();
    };
    document.getElementById('xj-brightness')?.addEventListener('input', onBrightnessInput);
    document.getElementById('xj-brightness-paired')?.addEventListener('input', onBrightnessInput);
    bindCheck('xj-chk-motion', 'motionOn', applyLocalPrefs);
    bindCheck('xj-chk-motion-paired', 'motionOn', applyLocalPrefs);
    bindCheck('xj-chk-facedown', 'faceDownSleep', applyLocalPrefs);
    bindCheck('xj-chk-facedown-paired', 'faceDownSleep', applyLocalPrefs);

    // Standalone appearance & clock
    document.getElementById('xj-swatches')?.addEventListener('click', (ev) => {
      const btn = ev.target.closest('.xj-sw');
      if (!btn) return;
      cfg.themeColor = btn.dataset.hex;
      saveCfg();
      window.applyThemeColor?.(cfg.themeColor);
      window.XiaoJuBridge?.haptic?.('light');
      syncSheetControls();
    });
    document.getElementById('xj-btn-standby')?.addEventListener('click', () => {
      cfg.standbyClock = !cfg.standbyClock;
      saveCfg();
      syncSheetControls();
      if (cfg.standbyClock) closeSheet();
    });
    document.getElementById('xj-btn-clock-analog')?.addEventListener('click', () => {
      cfg.clockStyle = 'analog'; saveCfg(); syncSheetControls();
    });
    document.getElementById('xj-btn-clock-flip')?.addEventListener('click', () => {
      cfg.clockStyle = 'flip'; saveCfg(); syncSheetControls();
    });
    bindCheck('xj-chk-auto-night', 'autoNightClock', () => {
      cfg.autoNightClockUserSet = true;
      saveCfg();
    });
    bindCheck('xj-chk-pixel-shift', 'pixelShift', (v) => window.onSensingUpdate?.({ oled_pixel_shift: v }));
    bindCheck('xj-chk-night-dim', 'nightDim', (v) => window.onSensingUpdate?.({ oled_night_dim: v }));

    // Standalone companion & sensing
    document.getElementById('xj-btn-media-perm')?.addEventListener('click', () => {
      window.XiaoJuBridge?.openNotificationAccessSettings?.();
    });
    document.getElementById('xj-btn-overlay-perm')?.addEventListener('click', () => {
      window.XiaoJuBridge?.openOverlayPermissionSettings?.();
    });
    document.getElementById('xj-music-app')?.addEventListener('change', (ev) => {
      const pkg = String(ev.target.value || '').trim();
      window.XiaoJuBridge?.setPreferredMusicApp?.(pkg);
      window.XiaoJuBridge?.haptic?.('light');
      syncCustomSelectLabels();
    });
    document.getElementById('xj-chk-ambient')?.addEventListener('change', (ev) => {
      const on = !!ev.target.checked;
      setAmbientVisualizer(on);
      if (on) closeSheet();
    });
    bindCheck('xj-chk-hydrate', 'hydrateOn', () => { lastHydrateAt = Date.now(); });
    document.getElementById('xj-hydrate-mins')?.addEventListener('change', (ev) => {
      cfg.hydrateMins = Number(ev.target.value) || 60;
      lastHydrateAt = Date.now();
      saveCfg();
    });
    document.getElementById('xj-night-start')?.addEventListener('change', (ev) => {
      cfg.nightStartHour = Number(ev.target.value);
      saveCfg();
      syncSheetControls();
    });
    document.getElementById('xj-night-end')?.addEventListener('change', (ev) => {
      cfg.nightEndHour = Number(ev.target.value);
      saveCfg();
      syncSheetControls();
    });

    // Standalone tools & AI
    document.getElementById('xj-btn-pomo-25')?.addEventListener('click', () => { startLocalPomodoro(25); closeSheet(); });
    document.getElementById('xj-btn-pomo-45')?.addEventListener('click', () => { startLocalPomodoro(45); closeSheet(); });
    document.getElementById('xj-btn-pomo-stop')?.addEventListener('click', stopLocalPomodoro);
    document.getElementById('xj-btn-voice')?.addEventListener('click', startVoiceRecognition);

    // Standalone voice & model bindings (all auto-save)
    const saveAllModelFields = () => {
      cfg.llmBaseUrl = document.getElementById('xj-llm-base')?.value?.trim() || '';
      cfg.llmModel = document.getElementById('xj-llm-model')?.value?.trim() || 'deepseek-chat';
      cfg.llmApiKey = document.getElementById('xj-llm-key')?.value?.trim() || '';
      cfg.wakeWord = document.getElementById('xj-wake-word')?.value?.trim() || '小橘';
      cfg.asrBaseUrl = document.getElementById('xj-asr-base')?.value?.trim() || '';
      cfg.asrApiKey = document.getElementById('xj-asr-key')?.value?.trim() || '';
      cfg.asrModel = document.getElementById('xj-asr-model')?.value?.trim() || '';
      syncVoiceAction(window.XiaoJuBridge?.getOfflineAsrStatus?.());
      cfg.ttsBaseUrl = document.getElementById('xj-tts-base')?.value?.trim() || '';
      cfg.ttsApiKey = document.getElementById('xj-tts-key')?.value?.trim() || '';
      cfg.ttsModel = document.getElementById('xj-tts-model')?.value?.trim() || '';
      cfg.ttsCustomVoice = document.getElementById('xj-tts-custom-voice')?.value?.trim() || '';
      saveCfg();
      syncSheetControls();
      syncNativeStandaloneVoice();
    };
    [
      'xj-llm-base', 'xj-llm-model', 'xj-llm-key', 'xj-wake-word',
      'xj-asr-base', 'xj-asr-key', 'xj-asr-model',
      'xj-tts-base', 'xj-tts-key', 'xj-tts-model', 'xj-tts-custom-voice',
    ].forEach((id) => {
      document.getElementById(id)?.addEventListener('change', saveAllModelFields);
    });
    let wakeDebounce = null;
    document.getElementById('xj-wake-word')?.addEventListener('input', () => {
      clearTimeout(wakeDebounce);
      wakeDebounce = setTimeout(saveAllModelFields, 450);
    });
    bindCheck('xj-chk-wake', 'wakeEnabled', syncNativeStandaloneVoice);
    bindCheck('xj-chk-cn-mirror', 'useCnMirror');
    bindCheck('xj-chk-asr-reuse', 'asrReuseLlm', syncNativeStandaloneVoice);
    bindCheck('xj-chk-tts-reuse', 'ttsReuseLlm');

    document.getElementById('xj-asr-mode')?.addEventListener('change', (ev) => {
      cfg.asrMode = ev.target.value === 'online' ? 'online' : 'local';
      saveCfg();
      syncSheetControls();
      syncNativeStandaloneVoice();
    });

    document.getElementById('xj-tts-mode')?.addEventListener('change', (ev) => {
      cfg.ttsMode = ev.target.value === 'custom_api' ? 'custom_api' : 'builtin';
      saveCfg();
      syncSheetControls();
    });
    document.getElementById('xj-tts-voice')?.addEventListener('change', (ev) => {
      const [e, v] = String(ev.target.value || 'edge_tts::zh-CN-XiaoxiaoNeural').split('::');
      cfg.ttsEngine = e === 'system' ? 'system' : 'edge_tts';
      cfg.ttsVoice = v || 'zh-CN-XiaoxiaoNeural';
      saveCfg();
    });
    document.getElementById('xj-btn-preview-tts')?.addEventListener('click', () => {
      saveAllModelFields();
      speakStandalone(`你好呀，我是${cfg.wakeWord || '小橘'}，随时为你待命。`, false);
    });
    document.getElementById('xj-btn-preview-tts-custom')?.addEventListener('click', () => {
      saveAllModelFields();
      speakStandalone(`你好呀，我是${cfg.wakeWord || '小橘'}，随时为你待命。`, true);
    });
    document.getElementById('xj-btn-preview-tts-voice-tab')?.addEventListener('click', () => {
      saveAllModelFields();
      speakStandalone(`你好呀，我是${cfg.wakeWord || '小橘'}，随时为你待命。`, true);
    });
    document.getElementById('xj-btn-goto-asr-model')?.addEventListener('click', () => {
      setSheetTab('models');
      document.getElementById('xj-model-sec-asr')?.scrollIntoView({ behavior: 'smooth', block: 'start' });
    });
    document.getElementById('xj-btn-goto-tts-model')?.addEventListener('click', () => {
      setSheetTab('models');
      document.getElementById('xj-model-sec-tts')?.scrollIntoView({ behavior: 'smooth', block: 'start' });
    });
    document.getElementById('xj-btn-ai-send')?.addEventListener('click', () => {
      saveAllModelFields();
      const inp = document.getElementById('xj-ai-input');
      const txt = inp?.value?.trim();
      if (!txt) return;
      inp.value = '';
      askStandaloneAi(txt);
    });
    document.getElementById('xj-ai-input')?.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter') document.getElementById('xj-btn-ai-send')?.click();
    });
    document.getElementById('xj-camp-endpoints')?.addEventListener('change', () => {
      cfg.campEndpoints = document.getElementById('xj-camp-endpoints')?.value?.trim() || '';
      saveCfg();
      lastLanProbeAt = 0;
      renderDiscoveredLanProbes();
      pollPhoneTelemetry();
    });
    document.getElementById('xj-btn-mcp-toggle-add')?.addEventListener('click', () => {
      const box = document.getElementById('xj-mcp-add-box');
      const btn = document.getElementById('xj-btn-mcp-toggle-add');
      if (!box) return;
      const open = box.style.display === 'none';
      box.style.display = open ? 'block' : 'none';
      if (btn) btn.textContent = open ? '收起' : '+ 添加';
      if (open) document.getElementById('xj-mcp-add-name')?.focus();
    });
    document.getElementById('xj-btn-mcp-refresh')?.addEventListener('click', () => {
      const btn = document.getElementById('xj-btn-mcp-refresh');
      const st = document.getElementById('xj-mcp-status');
      cachedMcpTools = [];
      cachedMcpToolsAt = 0;
      if (btn) { btn.disabled = true; btn.textContent = '拉取中…'; }
      setTimeout(() => {
        const tools = getCachedMcpTools(true);
        if (btn) { btn.disabled = false; btn.textContent = '刷新'; }
        if (st) {
          st.style.display = 'block';
          st.style.color = tools.length > 0 ? '#6ee7b7' : '#fca5a5';
          st.textContent = tools.length > 0 ? `已拉取 ${tools.length} 个可用 MCP 工具` : '未拉取到工具，请检查地址与 Token';
        }
      }, 30);
    });
    document.getElementById('xj-btn-mcp-save')?.addEventListener('click', () => {
      const nameEl = document.getElementById('xj-mcp-add-name');
      const urlEl = document.getElementById('xj-mcp-add-url');
      const tokEl = document.getElementById('xj-mcp-add-token');
      const st = document.getElementById('xj-mcp-status');
      const rawUrl = String(urlEl?.value || '').trim();
      if (!rawUrl) {
        if (st) { st.style.display = 'block'; st.style.color = '#fca5a5'; st.textContent = '请填写 MCP 服务地址'; }
        urlEl?.focus();
        return;
      }
      const fullUrl = /^https?:\/\//i.test(rawUrl) ? rawUrl : `http://${rawUrl}`;
      const rawName = String(nameEl?.value || '').trim() || rawUrl.replace(/^https?:\/\//i, '').split('/')[0] || 'mcp';
      const rawTok = String(tokEl?.value || '').trim();
      const headers = {};
      if (rawTok) {
        headers.Authorization = /^bearer\s+/i.test(rawTok) ? rawTok : `Bearer ${rawTok}`;
      }
      if (!Array.isArray(cfg.mcpServers)) cfg.mcpServers = [];
      const existIdx = cfg.mcpServers.findIndex((s) => s.name === rawName || s.url === fullUrl);
      const entry = { name: rawName, url: fullUrl, headers, enabled: true };
      if (existIdx >= 0) cfg.mcpServers[existIdx] = entry;
      else cfg.mcpServers.push(entry);
      cachedMcpTools = [];
      cachedMcpToolsAt = 0;
      saveCfg();
      renderSyncedMcpList();
      if (nameEl) nameEl.value = '';
      if (urlEl) urlEl.value = '';
      if (tokEl) tokEl.value = '';
      const box = document.getElementById('xj-mcp-add-box');
      const togBtn = document.getElementById('xj-btn-mcp-toggle-add');
      if (box) box.style.display = 'none';
      if (togBtn) togBtn.textContent = '+ 添加';
      if (st) { st.style.display = 'block'; st.style.color = '#94a3b8'; st.textContent = '已保存，正在拉取工具…'; }
      setTimeout(() => {
        const tools = getCachedMcpTools(true);
        if (st) {
          st.style.display = 'block';
          st.style.color = tools.length > 0 ? '#6ee7b7' : '#fca5a5';
          st.textContent = tools.length > 0
            ? `已添加 ${rawName} · 拉取到 ${tools.length} 个工具`
            : `已保存 ${rawName}，但暂未拉取到工具，请检查地址与 Token`;
        }
      }, 40);
    });
    document.getElementById('xj-btn-discover-camp')?.addEventListener('click', () => {
      const btn = document.getElementById('xj-btn-discover-camp');
      const box = document.getElementById('xj-camp-discover-box');
      const hint = document.getElementById('xj-camp-discover-hint');
      if (btn) { btn.disabled = true; btn.textContent = '探测中…'; }
      if (box) box.style.display = 'block';
      if (hint) hint.textContent = '正在扫描局域网活跃服务，请稍候…';
      const ok = window.XiaoJuBridge?.discoverLanProbes?.();
      if (!ok) {
        if (btn) { btn.disabled = false; btn.textContent = '自动探测'; }
        if (hint) hint.textContent = '当前环境暂不支持局域网扫描，请手动填写。';
      } else {
        setTimeout(() => {
          if (btn && btn.disabled) {
            btn.disabled = false;
            btn.textContent = '自动探测';
          }
        }, 7000);
      }
    });

    enhanceCustomSelects(sheetEl);
  }

  // ===== Custom Dark Frosted Dropdowns (replaces native Android <select> dialog) =====
  let selectPopoverEl = null;
  let activeSelectBtn = null;

  function closeSelectPopover() {
    if (selectPopoverEl) selectPopoverEl.classList.remove('open');
    if (activeSelectBtn) activeSelectBtn.classList.remove('open');
    activeSelectBtn = null;
  }

  function syncCustomSelectLabels() {
    if (!sheetEl) return;
    sheetEl.querySelectorAll('select.xj-sel-enhanced').forEach((sel) => {
      const btn = sel._xjCustomBtn;
      if (!btn) return;
      btn.disabled = sel.disabled;
      const opt = sel.options[sel.selectedIndex];
      const lbl = btn.querySelector('.xj-select-btn-label');
      if (lbl) lbl.textContent = opt ? opt.textContent : '';
    });
  }

  function openSelectPopover(sel, btn) {
    if (!selectPopoverEl) {
      selectPopoverEl = document.createElement('div');
      selectPopoverEl.id = 'xj-select-popover';
      document.body.appendChild(selectPopoverEl);
      document.addEventListener('pointerdown', (ev) => {
        if (!selectPopoverEl.classList.contains('open')) return;
        if (selectPopoverEl.contains(ev.target)) return;
        if (activeSelectBtn && activeSelectBtn.contains(ev.target)) return;
        closeSelectPopover();
      }, true);
    }
    if (activeSelectBtn === btn && selectPopoverEl.classList.contains('open')) {
      closeSelectPopover();
      return;
    }
    closeSelectPopover();
    activeSelectBtn = btn;
    btn.classList.add('open');

    selectPopoverEl.innerHTML = '';
    const appendOpt = (opt) => {
      const item = document.createElement('button');
      item.type = 'button';
      const isSelected = opt.value === sel.value;
      item.className = 'xj-opt-item' + (isSelected ? ' active' : '');
      const labelSpan = document.createElement('span');
      labelSpan.style.cssText = 'overflow:hidden;text-overflow:ellipsis;white-space:nowrap;';
      labelSpan.textContent = opt.textContent || '';
      item.appendChild(labelSpan);
      if (isSelected) {
        const chkSpan = document.createElement('span');
        chkSpan.className = 'xj-opt-check';
        chkSpan.textContent = '✓';
        item.appendChild(chkSpan);
      }
      item.addEventListener('click', (ev) => {
        ev.stopPropagation();
        sel.value = opt.value;
        syncCustomSelectLabels();
        closeSelectPopover();
        sel.dispatchEvent(new Event('change', { bubbles: true }));
      });
      selectPopoverEl.appendChild(item);
    };

    Array.from(sel.children).forEach((child) => {
      if (child.tagName === 'OPTGROUP') {
        const grp = document.createElement('div');
        grp.className = 'xj-opt-group';
        grp.textContent = child.label || '';
        selectPopoverEl.appendChild(grp);
        Array.from(child.children).forEach(appendOpt);
      } else if (child.tagName === 'OPTION') {
        appendOpt(child);
      }
    });

    const rect = btn.getBoundingClientRect();
    const popW = Math.max(rect.width, 168);
    selectPopoverEl.style.width = `${Math.min(popW, window.innerWidth - 20)}px`;
    selectPopoverEl.classList.add('open');

    const popH = Math.min(selectPopoverEl.scrollHeight || 180, 220);
    const spaceBelow = window.innerHeight - rect.bottom - 10;
    const top = spaceBelow >= Math.min(popH, 120)
      ? rect.bottom + 4
      : Math.max(10, rect.top - popH - 4);
    const left = Math.max(10, Math.min(rect.left, window.innerWidth - popW - 10));
    selectPopoverEl.style.top = `${top}px`;
    selectPopoverEl.style.left = `${left}px`;

    const activeItem = selectPopoverEl.querySelector('.xj-opt-item.active');
    if (activeItem) activeItem.scrollIntoView({ block: 'nearest' });
  }

  function enhanceCustomSelects(root) {
    if (!root) return;
    root.querySelectorAll('select.xj-sel').forEach((sel) => {
      if (sel.classList.contains('xj-sel-enhanced')) return;
      sel.classList.add('xj-sel-enhanced');
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'xj-select-btn';
      btn.innerHTML = `<span class="xj-select-btn-label"></span><span class="xj-select-btn-caret">▾</span>`;
      sel.parentNode?.insertBefore(btn, sel.nextSibling);
      sel._xjCustomBtn = btn;
      btn.addEventListener('click', (ev) => {
        ev.stopPropagation();
        openSelectPopover(sel, btn);
      });
    });
    syncCustomSelectLabels();
  }

  // ===== Discovered LAN Camp Activity Probes =====
  let lastDiscoveredLanProbes = [];

  function parseEndpointEntries(raw) {
    return String(raw || '')
      .split(/[\n,;]+/)
      .map((s) => s.trim())
      .filter(Boolean);
  }

  function hasEndpointHostPort(raw, hostPort) {
    const clean = String(hostPort || '').trim().toLowerCase();
    return parseEndpointEntries(raw).some((e) => e.toLowerCase().includes(clean));
  }

  function toggleDiscoveredLanProbe(item) {
    const entries = parseEndpointEntries(cfg.campEndpoints);
    const hpLow = String(item.hostPort || '').toLowerCase();
    const idx = entries.findIndex((e) => e.toLowerCase().includes(hpLow));
    if (idx >= 0) {
      entries.splice(idx, 1);
    } else {
      entries.push(`${item.name}=${item.hostPort}`);
    }
    cfg.campEndpoints = entries.slice(0, 16).join(', ');
    saveCfg();
    const inp = document.getElementById('xj-camp-endpoints');
    if (inp) inp.value = cfg.campEndpoints;
    lastLanProbeAt = 0;
    renderDiscoveredLanProbes();
    pollPhoneTelemetry();
  }

  function renderSyncedMcpList() {
    const listEl = document.getElementById('xj-mcp-list');
    const countEl = document.getElementById('xj-mcp-count');
    if (!listEl) return;
    const srvs = Array.isArray(cfg.mcpServers) ? cfg.mcpServers : [];
    if (countEl) countEl.textContent = `${srvs.length} 个`;
    if (!srvs.length) {
      listEl.innerHTML = `<span class="xj-hint">尚未配置 · 可点右侧「+ 添加」手动填写，或点顶部「同步桌面端配置」一键导入</span>`;
      return;
    }
    listEl.innerHTML = '';
    srvs.forEach((srv, idx) => {
      const wrap = document.createElement('span');
      wrap.style.display = 'inline-flex';
      wrap.style.alignItems = 'center';
      wrap.style.gap = '2px';

      const b = document.createElement('button');
      b.type = 'button';
      const on = srv.enabled !== false;
      b.className = 'xj-chip' + (on ? ' active' : '');
      b.style.padding = '3px 10px';
      b.style.fontSize = '11px';
      b.textContent = `${on ? '✓ ' : '○ '}${srv.name || srv.url}`;
      b.title = srv.url || '';
      b.addEventListener('click', () => {
        cfg.mcpServers[idx].enabled = !on;
        cachedMcpTools = [];
        cachedMcpToolsAt = 0;
        saveCfg();
        renderSyncedMcpList();
      });

      const del = document.createElement('button');
      del.type = 'button';
      del.className = 'xj-chip danger';
      del.style.padding = '3px 6px';
      del.style.fontSize = '10px';
      del.textContent = '✕';
      del.title = '删除此 MCP 服务';
      del.addEventListener('click', (ev) => {
        ev.stopPropagation();
        cfg.mcpServers.splice(idx, 1);
        cachedMcpTools = [];
        cachedMcpToolsAt = 0;
        saveCfg();
        renderSyncedMcpList();
      });

      wrap.appendChild(b);
      wrap.appendChild(del);
      listEl.appendChild(wrap);
    });
  }

  function renderDiscoveredLanProbes() {
    const box = document.getElementById('xj-camp-discover-box');
    const listEl = document.getElementById('xj-camp-discover-list');
    const hint = document.getElementById('xj-camp-discover-hint');
    const addAllBtn = document.getElementById('xj-btn-add-all-camp');
    if (!box || !listEl) return;
    if (!lastDiscoveredLanProbes.length) {
      if (addAllBtn) addAllBtn.style.display = 'none';
      return;
    }
    box.style.display = 'block';
    if (hint) hint.textContent = `发现 ${lastDiscoveredLanProbes.length} 个服务（点击单项切换或一键全加）：`;
    const allAdded = lastDiscoveredLanProbes.every((it) => hasEndpointHostPort(cfg.campEndpoints, it.hostPort));
    if (addAllBtn) {
      addAllBtn.style.display = 'inline-flex';
      addAllBtn.disabled = allAdded;
      addAllBtn.textContent = allAdded ? '已全部添加' : '一键全部添加';
    }
    listEl.innerHTML = '';
    lastDiscoveredLanProbes.forEach((item) => {
      const added = hasEndpointHostPort(cfg.campEndpoints, item.hostPort);
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'xj-chip' + (added ? ' active' : '');
      b.style.padding = '3px 10px';
      b.style.fontSize = '11px';
      b.textContent = `${added ? '✓ ' : '+ '}${item.name} · ${item.ms}ms`;
      b.title = item.hostPort;
      b.addEventListener('click', () => toggleDiscoveredLanProbe(item));
      listEl.appendChild(b);
    });
  }

  // Discovery is a hint, not evidence of a successful connection.
  window.addEventListener('xiaoju:desktop-available', () => syncSheetControls());

  window.addEventListener('xiaoju:lan-probes', (ev) => {
    const list = Array.isArray(ev?.detail) ? ev.detail : [];
    lastDiscoveredLanProbes = list;
    const btn = document.getElementById('xj-btn-discover-camp');
    const box = document.getElementById('xj-camp-discover-box');
    const hint = document.getElementById('xj-camp-discover-hint');
    const listEl = document.getElementById('xj-camp-discover-list');
    if (btn) { btn.disabled = false; btn.textContent = '自动探测'; }
    if (!list.length) {
      if (box) box.style.display = 'block';
      if (hint) hint.textContent = '未探测到常见局域网服务，请确认已连 Wi-Fi 或手动填写。';
      if (listEl) listEl.innerHTML = '';
      return;
    }
    renderDiscoveredLanProbes();
  });

  window.addEventListener('xiaoju:camp-probe-results', (ev) => {
    const list = Array.isArray(ev?.detail) ? ev.detail : [];
    cachedLanServices = list;
    const info = window.XiaoJuBridge?.getDeviceInfo?.();
    refreshStandaloneCampData(info);
  });

  window.addEventListener('xiaoju:desktops', (ev) => {
    const list = Array.isArray(ev?.detail) ? ev.detail : [];
    const picker = document.getElementById('xj-desktop-picker');
    const box = document.getElementById('xj-desktop-picker-list');
    const recBtn = document.getElementById('xj-btn-reconnect-desktop');
    const scanBtn = document.getElementById('xj-btn-scan-paired');
    const titleEl = document.getElementById('xj-desktop-picker-title');
    if (scanBtn) { scanBtn.disabled = false; scanBtn.textContent = '搜电脑'; }
    if (!picker || !box) return;
    if (!list.length) {
      picker.style.display = 'none';
      if (recBtn && window.XiaoJuBridge?.getMode?.() !== 'paired') {
        recBtn.disabled = false;
        recBtn.textContent = '未发现，再试一次';
      }
      return;
    }
    const curBase = window.XiaoJuBridge?.getApiBase?.() || '';
    const paired = window.XiaoJuBridge?.getMode?.() === 'paired';
    if (list.length > 1 || paired) {
      if (titleEl) {
        titleEl.textContent = list.length > 1
          ? `发现 ${list.length} 台桌面端，点击切换连接：`
          : '当前局域网仅发现这一台桌面端：';
      }
      box.innerHTML = '';
      list.forEach((item) => {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'xj-chip' + (item.url === curBase ? ' active' : '');
        b.style.fontSize = '11px';
        b.textContent = `${item.name || 'XiaoJu Desk'} (${item.via === 'USB' ? 'USB' : item.url.replace(/^https?:\/\//, '')})`;
        b.addEventListener('click', () => {
          cfg.manualUrl = item.url;
          cfg.lastDesktopUrl = item.url;
          saveCfg();
          picker.style.display = 'none';
          window.XiaoJuBridge?.setManualDesktopUrl?.(item.url);
          closeSheet();
        });
        box.appendChild(b);
      });
      picker.style.display = 'block';
      if (recBtn && !paired) {
        recBtn.disabled = false;
        recBtn.textContent = '选择上方桌面端';
      }
    } else {
      picker.style.display = 'none';
    }
  });

  window.addEventListener('xiaoju:mode', (ev) => {
    const mode = ev?.detail?.mode || 'standalone';
    const base = (ev?.detail?.apiBase || '').trim();
    if (mode === 'paired') {
      const connect = document.getElementById('xj-btn-pair');
      if (connect) connect.textContent = '连接';
      const error = document.getElementById('xj-pair-error');
      if (error) error.textContent = '';
      if (base && cfg.lastDesktopUrl !== base) {
        cfg.lastDesktopUrl = base;
        saveCfg();
      }
      ambientRunning = false;
      stopWebAudioFftFallback();
      window.XiaoJuBridge?.stopAmbientFft?.();
      if (ev.detail.changed && sheetEl?.classList.contains('open')) closeSheet();
    } else {
      if (ev.detail.changed) window.onPetBondUpdate?.(loadStandaloneBond());
      applyLocalPrefs();
      syncNativeStandaloneVoice();
      if (cfg.ambientOn) setAmbientVisualizer(true);
      pollPhoneTelemetry();
    }
    syncSheetControls();
  });

  window.addEventListener('xiaoju:asr-model', (ev) => {
    renderOfflineAsrModelUi(ev?.detail);
    if (!ev?.detail?.downloading && isStandalone()) syncNativeStandaloneVoice();
  });

  window.onXiaoJuAppResume = function () {
    // Native capture is released on pause. Only resume a previously enabled
    // standalone visualizer, never a denied request or a paired session.
    if (isStandalone() && cfg.ambientOn && hasMicPermission()) {
      window.XiaoJuBridge?.startAmbientFft?.();
    }
    syncSheetControls();
    pollPhoneTelemetry();
  };
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) {
      syncSheetControls();
      pollPhoneTelemetry();
    }
  });
  window.addEventListener('focus', () => {
    syncSheetControls();
  });

  const boot = () => {
    mountUi();
    applyLocalPrefs();
    syncNativeStandaloneVoice();
    bindWebMotionFallback();
    if (cfg.ambientOn && isStandalone()) setAmbientVisualizer(true);
  };
  if (document.body) boot();
  else window.addEventListener('DOMContentLoaded', boot, { once: true });
})();
