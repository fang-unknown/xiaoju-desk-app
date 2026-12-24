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
        autoNightClock: raw.autoNightClock !== false,
        pixelShift: raw.pixelShift !== false,
        nightDim: raw.nightDim !== false,
        manualUrl: raw.manualUrl || '',
        llmBaseUrl: raw.llmBaseUrl || '',
        llmModel: raw.llmModel || 'deepseek-chat',
        llmApiKey: raw.llmApiKey || '',
        hydrateOn: raw.hydrateOn !== false,
        hydrateMins: Number(raw.hydrateMins) || 60,
        motionOn: raw.motionOn !== false,
        faceDownSleep: raw.faceDownSleep !== false,
        campEndpoints: raw.campEndpoints || '',
      };
    } catch (_) {
      return {
        themeColor: '',
        brightness: -1,
        ambientOn: false,
        standbyClock: false,
        autoNightClock: true,
        pixelShift: true,
        nightDim: true,
        manualUrl: '',
        llmBaseUrl: '',
        llmModel: 'deepseek-chat',
        llmApiKey: '',
        hydrateOn: true,
        hydrateMins: 60,
        motionOn: true,
        faceDownSleep: true,
        campEndpoints: '',
      };
    }
  }

  let cfg = loadCfg();
  function saveCfg() {
    try { localStorage.setItem(STORAGE_KEY, JSON.stringify(cfg)); } catch (_) {}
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
      ctx.beginPath();
      ctx.roundRect(bx, by, barW, bh, barW * 0.5);
      ctx.fill();

      ctx.shadowBlur = 0;
      ctx.globalAlpha = 0.16;
      ctx.beginPath();
      ctx.roundRect(bx, baseY + 6, barW, Math.max(4, bh * 0.28), barW * 0.5);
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
      .slice(0, 6)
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
      cachedLanServices = await Promise.all(eps.map(probeEndpoint));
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

    window.updateStandaloneCampData({
      pve: {
        cpu: Math.min(99, Math.max(5, Math.round(memPct * 0.45))),
        mem: memPct || 38,
        memUsed: memUsed || 3.2,
        memTot: memTot || 8.0,
        freeGb: phoneBattery.has ? phoneBattery.pct : 100,
        stPct: phoneBattery.has ? phoneBattery.pct : 80,
        uptime: upStr,
        upDays: 1,
        ok: wifiOk,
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
    if (!manual) {
      window.XiaoJuBridge?.speakText?.('该喝口水啦，顺便活动一下眼睛吧。');
    }
  }

  setInterval(() => {
    if (!isStandalone() || !cfg.hydrateOn) return;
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
      if (!isStandalone() || !cfg.motionOn) return;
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
        const mag = Math.hypot(a.x || 0, a.y || 0, a.z || 0);
        const now = Date.now();
        if (mag > 14 && now - webLastShake > 1400) {
          webLastShake = now;
          window.onMotionShake?.();
        }
      }
    }, { passive: true });
  }

  function isNightStandbyActive() {
    if (cfg.standbyClock) return true;
    if (!isStandalone() || !cfg.autoNightClock) return false;
    const hr = new Date().getHours();
    return hr >= 23 || hr < 7;
  }

  function drawStandbyClockStage(ctx, W, H, t) {
    const now = new Date();
    const hh = String(now.getHours()).padStart(2, '0');
    const mm = String(now.getMinutes()).padStart(2, '0');
    const weekDays = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
    const dateStr = `${now.getMonth() + 1}月${now.getDate()}日 ${weekDays[now.getDay()]}`;

    ctx.save();
    ctx.fillStyle = '#000000';
    ctx.fillRect(-6, -6, W + 12, H + 12);

    const colMain = '#ff6b4a';
    const colSub = 'rgba(255, 138, 101, 0.72)';
    const fontSize = Math.min(H * 0.56, W * 0.25, 156);

    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.font = `700 ${Math.round(fontSize)}px -apple-system, BlinkMacSystemFont, "SF Pro Rounded", sans-serif`;
    ctx.fillStyle = colMain;
    ctx.shadowColor = 'rgba(255, 80, 40, 0.28)';
    ctx.shadowBlur = 18;

    const colonAlpha = 0.45 + 0.55 * Math.abs(Math.sin(t * 0.0022));
    const sepW = ctx.measureText(':').width;
    const halfGap = sepW * 0.52;
    const cy = H * 0.48;

    ctx.textAlign = 'right';
    ctx.fillText(hh, W * 0.5 - halfGap, cy);
    ctx.textAlign = 'left';
    ctx.fillText(mm, W * 0.5 + halfGap, cy);
    ctx.textAlign = 'center';
    ctx.globalAlpha = colonAlpha;
    ctx.fillText(':', W * 0.5, cy - fontSize * 0.05);

    ctx.shadowBlur = 0;
    ctx.globalAlpha = 1;
    ctx.fillStyle = colSub;
    ctx.font = '500 15px -apple-system, "PingFang SC", sans-serif';
    const battText = phoneBattery.has
      ? ` · ${phoneBattery.charging ? '⚡' : ''}${phoneBattery.pct}%`
      : '';
    ctx.fillText(`${dateStr}${battText}`, W * 0.5, cy + fontSize * 0.46);
    ctx.restore();
  }

  window.drawStandaloneStage = function (ctx, W, H, t) {
    if (cfg.ambientOn && isStandalone()) {
      drawAmbientVisualizerStage(ctx, W, H, t);
      return true;
    }
    if (isNightStandbyActive()) {
      drawStandbyClockStage(ctx, W, H, t);
      return true;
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
    if (/喝水/.test(t)) {
      triggerHydrateNow(true);
      return '小猫端水杯来啦，记得多喝温水哦。';
    }
    if (/营地|监控|节点|服务器/.test(t)) {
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
    const colorMap = { 蓝: '#29e3ff', 橘: '#ff9f0a', 橙: '#ff9f0a', 粉: '#ff6b9d', 绿: '#34d399', 紫: '#c084fc' };
    for (const [k, hex] of Object.entries(colorMap)) {
      if (t.includes(k) && /换|变|改|色/.test(t)) {
        cfg.themeColor = hex;
        saveCfg();
        window.applyThemeColor?.(hex);
        syncSheetControls();
        return `好的，已切换成${k}色主题。`;
      }
    }
    return null;
  }

  async function askStandaloneAi(prompt) {
    const clean = String(prompt || '').trim();
    if (!clean) return;
    closeSheet();
    if (voiceClearTimer) clearTimeout(voiceClearTimer);
    setLocalVoiceStage('thinking', clean);

    const fastReply = tryLocalFastIntent(clean);
    if (fastReply) {
      setLocalVoiceStage('speaking', fastReply);
      window.XiaoJuBridge?.speakText?.(fastReply);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 4800);
      return;
    }

    if (!cfg.llmApiKey || !cfg.llmBaseUrl) {
      const tip = '请先在独立设置中填写接口地址和 API Key，或直接说「开启25分钟番茄钟」「展开营地监控」等本地指令。';
      setLocalVoiceStage('speaking', tip);
      window.XiaoJuBridge?.speakText?.(tip);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 6500);
      return;
    }

    try {
      const rawBase = cfg.llmBaseUrl.trim().replace(/\/+$/, '');
      const base = /^https?:\/\//i.test(rawBase) ? rawBase : `https://${rawBase}`;
      const url = base.endsWith('/chat/completions') ? base : `${base}/chat/completions`;
      const resp = await fetch(url, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'Authorization': `Bearer ${cfg.llmApiKey}`,
        },
        body: JSON.stringify({
          model: cfg.llmModel || 'deepseek-chat',
          messages: [
            { role: 'system', content: '你是小橘，一个温暖简短的桌面 OLED 语音伴侣，请用 1~2 句自然中文回答，不要用 Markdown。' },
            { role: 'user', content: clean },
          ],
          max_tokens: 160,
        }),
      });
      const data = await resp.json();
      const reply = data?.choices?.[0]?.message?.content?.trim() || data?.error?.message || '刚才没听清，能再说一遍吗？';
      setLocalVoiceStage('speaking', reply);
      window.XiaoJuBridge?.speakText?.(reply);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), Math.min(12000, Math.max(4800, reply.length * 160)));
    } catch (err) {
      const msg = `请求失败：${err?.message || '请检查网络或接口地址'}`;
      setLocalVoiceStage('speaking', msg);
      voiceClearTimer = setTimeout(() => setLocalVoiceStage('idle', ''), 5000);
    }
  }

  function startVoiceRecognition() {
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

  // ===== 3. Minimal Frosted Control Sheet UI =====
  let sheetEl = null;
  let triggerEl = null;

  function openSheet(focusSection) {
    if (!sheetEl) return;
    syncSheetControls();
    sheetEl.classList.add('open');
    if (focusSection === 'ai') {
      document.getElementById('xj-ai-input')?.focus();
    }
  }

  function closeSheet() {
    sheetEl?.classList.remove('open');
  }

  function syncSheetControls() {
    if (!sheetEl) return;
    const mode = window.XiaoJuBridge?.getMode?.() || 'pwa';
    const base = window.XiaoJuBridge?.getApiBase?.() || '';
    const badge = document.getElementById('xj-mode-badge');
    if (badge) {
      badge.textContent = mode === 'paired' ? `已连桌面 · ${base || '局域网'}` : (mode === 'standalone' ? '独立模式' : '浏览器模式');
    }
    const pomoActive = !!(window.D?.pomodoro?.active && window.D.pomodoro.ends_at > Date.now() / 1000);
    document.getElementById('xj-btn-pomo-stop')?.classList.toggle('active', pomoActive);
    document.getElementById('xj-btn-ambient')?.classList.toggle('active', !!cfg.ambientOn);
    document.getElementById('xj-btn-standby')?.classList.toggle('active', !!cfg.standbyClock);

    const chkNight = document.getElementById('xj-chk-auto-night');
    if (chkNight) chkNight.checked = cfg.autoNightClock !== false;
    const chkShift = document.getElementById('xj-chk-pixel-shift');
    if (chkShift) chkShift.checked = cfg.pixelShift !== false;
    const chkDim = document.getElementById('xj-chk-night-dim');
    if (chkDim) chkDim.checked = cfg.nightDim !== false;

    const chkHydrate = document.getElementById('xj-chk-hydrate');
    if (chkHydrate) chkHydrate.checked = cfg.hydrateOn !== false;
    const selHydrate = document.getElementById('xj-hydrate-mins');
    if (selHydrate) selHydrate.value = String(cfg.hydrateMins || 60);

    const chkMotion = document.getElementById('xj-chk-motion');
    if (chkMotion) chkMotion.checked = cfg.motionOn !== false;
    const chkFaceDown = document.getElementById('xj-chk-facedown');
    if (chkFaceDown) chkFaceDown.checked = cfg.faceDownSleep !== false;

    const campInp = document.getElementById('xj-camp-endpoints');
    if (campInp && document.activeElement !== campInp) campInp.value = cfg.campEndpoints || '';

    const mediaRow = document.getElementById('xj-media-perm-row');
    const mediaBtn = document.getElementById('xj-btn-media-perm');
    if (mediaRow && mediaBtn) {
      const isNative = Boolean(window.XiaoJuBridge?.isNative?.());
      mediaRow.style.display = isNative ? 'flex' : 'none';
      const granted = Boolean(window.XiaoJuBridge?.hasNotificationAccess?.());
      mediaBtn.textContent = granted ? '✅ 已授权本机音乐黑胶舞台' : '去授权读取手机正在放的歌';
      mediaBtn.classList.toggle('active', !granted);
    }

    const br = document.getElementById('xj-brightness');
    if (br && cfg.brightness >= 0) br.value = String(Math.round(cfg.brightness * 100));

    const urlInp = document.getElementById('xj-manual-url');
    if (urlInp && document.activeElement !== urlInp) urlInp.value = cfg.manualUrl || base || '';

    const llmBase = document.getElementById('xj-llm-base');
    if (llmBase && document.activeElement !== llmBase) llmBase.value = cfg.llmBaseUrl;
    const llmModel = document.getElementById('xj-llm-model');
    if (llmModel && document.activeElement !== llmModel) llmModel.value = cfg.llmModel;
    const llmKey = document.getElementById('xj-llm-key');
    if (llmKey && document.activeElement !== llmKey) llmKey.value = cfg.llmApiKey;

    document.querySelectorAll('#xj-swatches .xj-sw').forEach((btn) => {
      const active = (btn.dataset.hex || '').toLowerCase() === (cfg.themeColor || '#29e3ff').toLowerCase();
      btn.classList.toggle('active', active);
    });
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

  function mountUi() {
    if (document.getElementById('xj-standalone-trigger')) return;
    const style = document.createElement('style');
    style.textContent = `
      #xj-standalone-trigger{
        position:fixed;
        top:max(14px, env(safe-area-inset-top, 14px));
        right:max(20px, env(safe-area-inset-right, 20px));
        z-index:50;
        width:36px;height:36px;border-radius:999px;
        border:1px solid rgba(255,255,255,0.22);
        background:rgba(15,23,42,0.72);color:rgba(255,255,255,0.9);
        font-size:16px;display:flex;align-items:center;justify-content:center;
        opacity:0;transition:opacity .35s ease,transform .18s ease;
        cursor:pointer;backdrop-filter:blur(8px);-webkit-backdrop-filter:blur(8px);
      }
      #xj-standalone-trigger.visible{opacity:0.92;}
      #xj-standalone-trigger:active{opacity:1;transform:scale(1.06);}
      #xj-standalone-sheet{
        position:fixed;inset:0;z-index:90;display:none;align-items:flex-end;justify-content:center;
        background:rgba(0,0,0,0.58);backdrop-filter:blur(10px);-webkit-backdrop-filter:blur(10px);
        font-family:-apple-system,BlinkMacSystemFont,"PingFang SC",sans-serif;color:#f4f4f5;
      }
      #xj-standalone-sheet.open{display:flex;}
      .xj-panel{
        width:min(94vw,460px);max-height:84vh;overflow-y:auto;
        background:rgba(20,22,28,0.94);border:1px solid rgba(255,255,255,0.12);
        border-radius:18px 18px 0 0;padding:16px 16px 22px;box-sizing:border-box;
      }
      .xj-head{display:flex;align-items:center;justify-content:space-between;margin-bottom:12px;}
      .xj-title{font-size:14px;font-weight:600;}
      .xj-badge{font-size:11px;color:#94a3b8;margin-left:8px;}
      .xj-close{border:none;background:rgba(255,255,255,0.1);color:#e2e8f0;width:26px;height:26px;border-radius:999px;cursor:pointer;}
      .xj-sec{margin-top:12px;padding-top:10px;border-top:1px solid rgba(255,255,255,0.08);}
      .xj-sec-lbl{font-size:11px;color:#94a3b8;margin-bottom:7px;}
      .xj-grid{display:flex;flex-wrap:wrap;gap:7px;}
      .xj-chip{
        padding:6px 11px;border-radius:999px;border:1px solid rgba(255,255,255,0.14);
        background:rgba(255,255,255,0.06);color:#e2e8f0;font-size:12px;cursor:pointer;
      }
      .xj-chip.active{background:#0a84ff;border-color:#0a84ff;color:#fff;}
      .xj-row{display:flex;align-items:center;gap:8px;margin-top:7px;}
      .xj-inp,.xj-sel{
        flex:1;min-width:0;height:30px;padding:0 9px;border-radius:8px;
        border:1px solid rgba(255,255,255,0.14);background:rgba(0,0,0,0.45);
        color:#f8fafc;font-size:12px;outline:none;
      }
      .xj-sw-row{display:flex;gap:10px;align-items:center;}
      .xj-sw{width:20px;height:20px;border-radius:50%;border:2px solid transparent;cursor:pointer;}
      .xj-sw.active{border-color:#fff;transform:scale(1.12);}
      .xj-chk-row{display:flex;align-items:center;justify-content:space-between;font-size:12px;color:#cbd5e1;margin-top:7px;}
    `;
    document.head.appendChild(style);

    // Top-right safe-area trigger: visible for 5s on startup and whenever in 'camp' scene,
    // completely invisible (opacity: 0) on pure-black OLED eyes idle while remaining tappable.
    triggerEl = document.createElement('button');
    triggerEl.id = 'xj-standalone-trigger';
    triggerEl.type = 'button';
    triggerEl.title = '独立模式与快捷控制';
    triggerEl.textContent = '⚙';
    triggerEl.addEventListener('click', (ev) => {
      ev.stopPropagation();
      window.XiaoJuBridge?.haptic?.('light');
      openSheet();
    });
    document.body.appendChild(triggerEl);

    let startupGrace = true;
    const syncTriggerVisibility = () => {
      if (!triggerEl) return;
      const inCamp = typeof scene !== 'undefined' && scene === 'camp';
      triggerEl.classList.toggle('visible', startupGrace || inCamp);
    };
    syncTriggerVisibility();
    setTimeout(() => {
      startupGrace = false;
      syncTriggerVisibility();
    }, 5000);
    setInterval(syncTriggerVisibility, 400);

    sheetEl = document.createElement('div');
    sheetEl.id = 'xj-standalone-sheet';
    sheetEl.innerHTML = `
      <div class="xj-panel" id="xj-panel">
        <div class="xj-head">
          <div><span class="xj-title">小橘独立控制台</span><span id="xj-mode-badge" class="xj-badge">独立模式</span></div>
          <button id="xj-btn-close" class="xj-close" type="button">✕</button>
        </div>

        <div class="xj-sec-lbl">快捷舞台与互动</div>
        <div class="xj-grid">
          <button class="xj-chip" id="xj-btn-camp" type="button">🏕 小猫营地</button>
          <button class="xj-chip" id="xj-btn-hydrate-now" type="button">💧 喝水动画</button>
          <button class="xj-chip" id="xj-btn-pomo-25" type="button">🍅 25m</button>
          <button class="xj-chip" id="xj-btn-pomo-45" type="button">🍅 45m</button>
          <button class="xj-chip" id="xj-btn-pomo-stop" type="button">停止专注</button>
          <button class="xj-chip" id="xj-btn-ambient" type="button">🎵 声浪律动</button>
          <button class="xj-chip" id="xj-btn-standby" type="button">🌙 床头时钟</button>
          <button class="xj-chip" id="xj-btn-voice" type="button">🎙 语音问小橘</button>
        </div>

        <div class="xj-sec">
          <div class="xj-sec-lbl">独立模式专属能力</div>
          <div class="xj-row" id="xj-media-perm-row" style="display:none;margin-top:0;">
            <button id="xj-btn-media-perm" class="xj-chip active" type="button" style="width:100%;">去授权读取手机正在放的歌</button>
          </div>
          <label class="xj-chk-row"><span>白天定时喝水提醒（08:00–22:00）</span><input id="xj-chk-hydrate" type="checkbox" /></label>
          <div class="xj-row">
            <span style="font-size:12px;color:#94a3b8;white-space:nowrap;">提醒间隔</span>
            <select id="xj-hydrate-mins" class="xj-sel">
              <option value="45">每 45 分钟</option>
              <option value="60">每 60 分钟</option>
              <option value="90">每 90 分钟</option>
            </select>
          </div>
          <label class="xj-chk-row"><span>陀螺仪眼神随动与摇一摇晕眩互动</span><input id="xj-chk-motion" type="checkbox" /></label>
          <label class="xj-chk-row"><span>手机扣放桌面自动纯黑 OLED 休眠</span><input id="xj-chk-facedown" type="checkbox" /></label>
          <div class="xj-row">
            <input id="xj-camp-endpoints" class="xj-inp" type="text" placeholder="营地监控节点（可选，如 PVE=192.168.x.x:8006, NAS=192.168.x.x:5000）" />
            <button id="xj-btn-camp-save" class="xj-chip" type="button">保存</button>
          </div>
        </div>

        <div class="xj-sec">
          <div class="xj-sec-lbl">外观与护眼</div>
          <div class="xj-sw-row" id="xj-swatches">
            ${THEME_PRESETS.map((p) => `<button type="button" class="xj-sw" data-hex="${p.hex}" title="${p.name}" style="background:${p.hex}"></button>`).join('')}
          </div>
          <div class="xj-row">
            <span style="font-size:12px;color:#94a3b8;white-space:nowrap;">屏幕亮度</span>
            <input id="xj-brightness" type="range" min="5" max="100" value="70" style="flex:1" />
          </div>
          <label class="xj-chk-row"><span>深夜（23:00–07:00）自动切床头时钟</span><input id="xj-chk-auto-night" type="checkbox" /></label>
          <label class="xj-chk-row"><span>OLED 防烧屏微像素漂移</span><input id="xj-chk-pixel-shift" type="checkbox" /></label>
          <label class="xj-chk-row"><span>夜间自动护眼压暗</span><input id="xj-chk-night-dim" type="checkbox" /></label>
        </div>

        <div class="xj-sec">
          <div class="xj-sec-lbl">独立 AI 对话（支持本地指令或云端 LLM）</div>
          <div class="xj-row">
            <input id="xj-ai-input" class="xj-inp" type="text" placeholder="输入问题或指令，如：开启25分钟番茄钟" />
            <button id="xj-btn-ai-send" class="xj-chip active" type="button">发送</button>
          </div>
          <div class="xj-row">
            <input id="xj-llm-base" class="xj-inp" type="text" placeholder="OpenAI 兼容接口地址" />
            <input id="xj-llm-model" class="xj-inp" type="text" placeholder="模型名" style="max-width:130px" />
          </div>
          <div class="xj-row">
            <input id="xj-llm-key" class="xj-inp" type="password" placeholder="API Key（仅存本机，可留空用本地指令）" />
          </div>
        </div>

        <div class="xj-sec">
          <div class="xj-sec-lbl">手动连接桌面端（mDNS 搜不到时使用）</div>
          <div class="xj-row">
            <input id="xj-manual-url" class="xj-inp" type="text" placeholder="局域网地址，如 192.168.x.x:8089" />
            <button id="xj-btn-pair" class="xj-chip active" type="button">连接</button>
            <button id="xj-btn-unpair" class="xj-chip" type="button">断开</button>
          </div>
        </div>
      </div>
    `;
    document.body.appendChild(sheetEl);

    sheetEl.addEventListener('click', (ev) => {
      if (ev.target === sheetEl) closeSheet();
    });
    document.getElementById('xj-btn-close')?.addEventListener('click', closeSheet);
    document.getElementById('xj-btn-camp')?.addEventListener('click', () => {
      closeSheet();
      window.openCampView?.();
    });
    document.getElementById('xj-btn-hydrate-now')?.addEventListener('click', () => {
      closeSheet();
      triggerHydrateNow(true);
    });
    document.getElementById('xj-btn-pomo-25')?.addEventListener('click', () => { startLocalPomodoro(25); closeSheet(); });
    document.getElementById('xj-btn-pomo-45')?.addEventListener('click', () => { startLocalPomodoro(45); closeSheet(); });
    document.getElementById('xj-btn-pomo-stop')?.addEventListener('click', stopLocalPomodoro);
    document.getElementById('xj-btn-ambient')?.addEventListener('click', () => setAmbientVisualizer(!cfg.ambientOn));
    document.getElementById('xj-btn-standby')?.addEventListener('click', () => {
      cfg.standbyClock = !cfg.standbyClock;
      saveCfg();
      syncSheetControls();
      if (cfg.standbyClock) closeSheet();
    });
    document.getElementById('xj-btn-voice')?.addEventListener('click', startVoiceRecognition);

    document.getElementById('xj-btn-media-perm')?.addEventListener('click', () => {
      window.XiaoJuBridge?.openNotificationAccessSettings?.();
    });
    document.getElementById('xj-chk-hydrate')?.addEventListener('change', (ev) => {
      cfg.hydrateOn = !!ev.target.checked;
      lastHydrateAt = Date.now();
      saveCfg();
    });
    document.getElementById('xj-hydrate-mins')?.addEventListener('change', (ev) => {
      cfg.hydrateMins = Number(ev.target.value) || 60;
      lastHydrateAt = Date.now();
      saveCfg();
    });
    document.getElementById('xj-chk-motion')?.addEventListener('change', (ev) => {
      cfg.motionOn = !!ev.target.checked;
      saveCfg();
      applyLocalPrefs();
    });
    document.getElementById('xj-chk-facedown')?.addEventListener('change', (ev) => {
      cfg.faceDownSleep = !!ev.target.checked;
      saveCfg();
      applyLocalPrefs();
    });
    document.getElementById('xj-btn-camp-save')?.addEventListener('click', () => {
      cfg.campEndpoints = document.getElementById('xj-camp-endpoints')?.value?.trim() || '';
      saveCfg();
      lastLanProbeAt = 0;
      pollPhoneTelemetry();
      window.XiaoJuBridge?.haptic?.('light');
    });

    document.getElementById('xj-swatches')?.addEventListener('click', (ev) => {
      const btn = ev.target.closest('.xj-sw');
      if (!btn) return;
      cfg.themeColor = btn.dataset.hex;
      saveCfg();
      window.applyThemeColor?.(cfg.themeColor);
      syncSheetControls();
    });

    document.getElementById('xj-brightness')?.addEventListener('input', (ev) => {
      const level = Math.max(0.05, Math.min(1, Number(ev.target.value) / 100));
      cfg.brightness = level;
      saveCfg();
      window.XiaoJuBridge?.setBrightness?.(level);
    });

    document.getElementById('xj-chk-auto-night')?.addEventListener('change', (ev) => {
      cfg.autoNightClock = !!ev.target.checked;
      saveCfg();
    });
    document.getElementById('xj-chk-pixel-shift')?.addEventListener('change', (ev) => {
      cfg.pixelShift = !!ev.target.checked;
      saveCfg();
      window.onSensingUpdate?.({ oled_pixel_shift: cfg.pixelShift });
    });
    document.getElementById('xj-chk-night-dim')?.addEventListener('change', (ev) => {
      cfg.nightDim = !!ev.target.checked;
      saveCfg();
      window.onSensingUpdate?.({ oled_night_dim: cfg.nightDim });
    });

    const saveLlmFields = () => {
      cfg.llmBaseUrl = document.getElementById('xj-llm-base')?.value?.trim() || '';
      cfg.llmModel = document.getElementById('xj-llm-model')?.value?.trim() || 'deepseek-chat';
      cfg.llmApiKey = document.getElementById('xj-llm-key')?.value?.trim() || '';
      saveCfg();
    };
    ['xj-llm-base', 'xj-llm-model', 'xj-llm-key'].forEach((id) => {
      document.getElementById(id)?.addEventListener('change', saveLlmFields);
    });

    document.getElementById('xj-btn-ai-send')?.addEventListener('click', () => {
      saveLlmFields();
      const inp = document.getElementById('xj-ai-input');
      const txt = inp?.value?.trim();
      if (!txt) return;
      inp.value = '';
      askStandaloneAi(txt);
    });
    document.getElementById('xj-ai-input')?.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter') {
        document.getElementById('xj-btn-ai-send')?.click();
      }
    });

    document.getElementById('xj-btn-pair')?.addEventListener('click', () => {
      const raw = document.getElementById('xj-manual-url')?.value?.trim() || '';
      if (!raw) return;
      const proto = 'http://';
      const url = /^https?:\/\//i.test(raw) ? raw : `${proto}${raw}`;
      cfg.manualUrl = url;
      saveCfg();
      window.XiaoJuBridge?.setManualDesktopUrl?.(url);
      closeSheet();
    });
    document.getElementById('xj-btn-unpair')?.addEventListener('click', () => {
      cfg.manualUrl = '';
      saveCfg();
      window.XiaoJuBridge?.setManualDesktopUrl?.('');
      syncSheetControls();
    });
  }

  window.addEventListener('xiaoju:mode', (ev) => {
    const mode = ev?.detail?.mode || 'standalone';
    if (mode === 'paired') {
      ambientRunning = false;
      stopWebAudioFftFallback();
      window.XiaoJuBridge?.stopAmbientFft?.();
    } else {
      applyLocalPrefs();
      if (cfg.ambientOn) setAmbientVisualizer(true);
      pollPhoneTelemetry();
    }
    syncSheetControls();
  });

  const boot = () => {
    mountUi();
    applyLocalPrefs();
    bindWebMotionFallback();
    if (cfg.ambientOn && isStandalone()) setAmbientVisualizer(true);
  };
  if (document.body) boot();
  else window.addEventListener('DOMContentLoaded', boot, { once: true });
})();
