// XiaoJu Desk progressive enhancement bridge:
// - Native mobile app (window.XiaoJuNative): OS-level FLAG_KEEP_SCREEN_ON / isIdleTimerDisabled
// - Browser / PWA: Screen Wake Lock API (HTTPS/localhost) + full-viewport 320x180 pure-black
//   silent-audio H.264 video backdrop (satisfies Chromium VideoWakeLock size/visibility thresholds on HTTP LAN)
(function () {
  let wakeLock = null;
  let noSleepVideo = null;
  let noSleepActive = false;
  let wakeHintEl = null;
  let eventSource = null;
  let connectionGeneration = 0;
  let currentMode = window.XiaoJuNative?.getMode?.() || 'pwa';
  let apiBase = (window.XiaoJuNative?.getDesktopBaseUrl?.() || '').replace(/\/+$/, '');
  const TOKEN_KEY = 'xiaoju_lan_token';
  const CLIENT_ID_KEY = 'xiaoju_client_id';
  let authBannerEl = null;

  function loadClientId() {
    try {
      let id = (localStorage.getItem(CLIENT_ID_KEY) || '').trim();
      if (!id) {
        id = 'xj-' + Math.random().toString(36).slice(2, 10) + '-' + Date.now().toString(36);
        localStorage.setItem(CLIENT_ID_KEY, id);
      }
      return id;
    } catch (_) {
      return 'xj-' + Math.random().toString(36).slice(2, 10);
    }
  }
  const clientId = loadClientId();

  function normalizeLanToken(tok) {
    return String(tok || '').replace(/[\s-]+/g, '').trim();
  }

  function syncNativeLanToken(tok) {
    try {
      if (window.XiaoJuNative && typeof window.XiaoJuNative.setLanToken === 'function') {
        window.XiaoJuNative.setLanToken(String(tok || ''));
      }
    } catch (_) {}
  }

  function loadLanToken() {
    try {
      const qs = new URLSearchParams(window.location.search || '');
      const fromUrl = normalizeLanToken(qs.get('token') || '');
      if (fromUrl) {
        localStorage.setItem(TOKEN_KEY, fromUrl);
        syncNativeLanToken(fromUrl);
        qs.delete('token');
        const nextSearch = qs.toString();
        const cleanUrl = window.location.pathname + (nextSearch ? '?' + nextSearch : '') + (window.location.hash || '');
        try { window.history.replaceState({}, '', cleanUrl); } catch (_) {}
        return fromUrl;
      }
      const fromStorage = normalizeLanToken(localStorage.getItem(TOKEN_KEY) || '');
      if (fromStorage) {
        syncNativeLanToken(fromStorage);
        return fromStorage;
      }
      const fromNative = normalizeLanToken(window.XiaoJuNative?.getLanToken?.() || '');
      if (fromNative) {
        localStorage.setItem(TOKEN_KEY, fromNative);
        return fromNative;
      }
      return '';
    } catch (_) {
      return '';
    }
  }

  let lanToken = loadLanToken();

  function setLanToken(tok) {
    lanToken = normalizeLanToken(tok);
    try {
      if (lanToken) localStorage.setItem(TOKEN_KEY, lanToken);
      else localStorage.removeItem(TOKEN_KEY);
    } catch (_) {}
    syncNativeLanToken(lanToken);
    hideAuthBanner();
    connectEventStream();
    window.dispatchEvent(new CustomEvent('xiaoju:token', { detail: { token: lanToken } }));
  }

  function hideAuthBanner() {
    if (authBannerEl) {
      try { authBannerEl.remove(); } catch (_) {}
      authBannerEl = null;
    }
  }

  function showAuthBanner() {
    if (authBannerEl || !document.body) return;
    const el = document.createElement('div');
    el.style.cssText =
      'position:fixed;left:50%;top:max(18px,env(safe-area-inset-top));width:max-content;max-width:calc(100vw - 24px);box-sizing:border-box;transform:translateX(-50%);z-index:10000;' +
      'padding:10px 16px;border-radius:14px;background:rgba(15,23,42,0.92);' +
      'border:1px solid rgba(255,159,10,0.65);color:#fff;font-size:12px;' +
      'font-family:-apple-system,"PingFang SC",sans-serif;display:flex;align-items:center;gap:10px;' +
      'backdrop-filter:blur(12px);-webkit-backdrop-filter:blur(12px);';
    el.innerHTML = '<span>请在电脑「总览 → 连接副屏」查看 6 位配对码</span>';
    if (window.XiaoJuNative && typeof window.XiaoJuNative.scanPairingQr === 'function') {
      const scanBtn = document.createElement('button');
      scanBtn.type = 'button';
      scanBtn.textContent = '扫码配对';
      scanBtn.style.cssText =
        'padding:4px 12px;border-radius:8px;border:none;' +
        'background:#ff9f0a;color:#000;font-weight:600;font-size:11px;cursor:pointer;';
      scanBtn.addEventListener('click', (ev) => {
        ev.stopPropagation();
        try { window.XiaoJuNative.scanPairingQr(); } catch (_) {}
      });
      el.appendChild(scanBtn);
    }
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.textContent = '输入配对码';
    btn.style.cssText =
      'padding:4px 10px;border-radius:8px;border:1px solid rgba(255,255,255,0.28);' +
      'background:rgba(255,255,255,0.12);color:#fff;font-size:11px;cursor:pointer;';
    btn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      const entered = window.prompt('请输入电脑上的 6 位配对码：', lanToken || '');
      const clean = String(entered || '').replace(/[\s-]+/g, '').trim();
      if (clean) setLanToken(clean);
    });
    btn.style.flexShrink = '0';
    el.appendChild(btn);
    document.body.appendChild(el);
    authBannerEl = el;
  }

  function appendTokenQuery(url) {
    if (!lanToken) return url;
    if (url.includes('token=')) return url;
    return url + (url.includes('?') ? '&' : '?') + 'token=' + encodeURIComponent(lanToken);
  }

  // 4s 320x180 pure-black H.264 Baseline + silent 8kHz mono AAC MP4 (2.7KB).
  // Rendered full-viewport (100vw x 100vh, opacity: 1, z-index: 0) behind the transparent OLED canvas
  // so Chromium's VideoWakeLock size_observer_ (>=20% viewport) & visibility_observer_ trigger
  // Android PowerSaveBlocker -> View.setKeepScreenOn(true) even on plain HTTP LAN URLs.
  const NOSLEEP_MP4_B64 =
    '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MjY0Lmh0bWwgLSBvcHRpb25zOiBjYWJhYz0wIHJlZj0zIGRlYmxvY2s9MTowOjAgYW5hbHlzZT0weDE6MHgxMTEgbWU9aGV4IHN1Ym1lPTcgcHN5PTEgcHN5X3JkPTEuMDA6MC4wMCBtaXhlZF9yZWY9MSBtZV9yYW5nZT0xNiBjaHJvbWFfbWU9MSB0cmVsbGlzPTEgOHg4ZGN0PTAgY3FtPTAgZGVhZHpvbmU9MjEsMTEgZmFzdF9wc2tpcD0xIGNocm9tYV9xcF9vZmZzZXQ9LTIgdGhyZWFkcz02IGxvb2thaGVhZF90aHJlYWRzPTEgc2xpY2VkX3RocmVhZHM9MCBucj0wIGRlY2ltYXRlPTEgaW50ZXJsYWNlZD0wIGJsdXJheV9jb21wYXQ9MCBjb25zdHJhaW5lZF9pbnRyYT0wIGJmcmFtZXM9MCB3ZWlnaHRwPTAga2V5aW50PTI1MCBrZXlpbnRfbWluPTIgc2NlbmVjdXQ9NDAgaW50cmFfcmVmcmVzaD0wIHJjX2xvb2thaGVhZD00MCByYz1jcmYgbWJ0cmVlPTEgY3JmPTIzLjAgcWNvbXA9MC42MCBxcG1pbj0wIHFwbWF4PTY5IHFwc3RlcD00IGlwX3JhdGlvPTEuNDAgYXE9MToxLjAwAIAAAADGZYiEBX///w9FAAFC3ycnJycnJycnJycnJycnJycnJyddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddeAAAAgBwAAIAcAACAHAAAgBwAAAAdBmjgK+A8YAAAgBwAAIAcAACAHAAAgBwAAAAdBmlQCvgPGAAAgBwAAIAcAACAHAAAgBwAAAAdBmmAV8B4wAAAgBwAAIAcAACAHAAAgBwAAAAdBmoAU8B4wAAAgBwAAIAcAACAHAAAgBwAAAAdBmqAU8B4wAAAgBwAAIAcAACAHAAAgBwAAAAdBmsAU8B4wAAAgBwAAIAcAACAHAAAgBwAAAAdBmuAS8B4wAAAgBwAAIAcAACAHAAAgBw==';

  const nativeFetch = window.fetch ? window.fetch.bind(window) : null;
  if (nativeFetch) {
    window.fetch = function (input, init) {
      let url = input;
      const rawUrlStr = typeof input === 'string'
        ? input
        : (input && typeof input.url === 'string' ? input.url : '');
      const isRelApi = typeof input === 'string' && input.startsWith('/api/');
      if (apiBase && isRelApi) {
        url = apiBase + input;
      }
      const isApiReq = isRelApi
        || (apiBase && rawUrlStr.startsWith(apiBase + '/api/'))
        || rawUrlStr.startsWith(window.location.origin + '/api/');
      let nextInit = init;
      if (isApiReq) {
        const headers = new Headers((init && init.headers) || (input && input.headers) || {});
        if (lanToken && !headers.has('X-XiaoJu-Token')) {
          headers.set('X-XiaoJu-Token', lanToken);
        }
        if (clientId && !headers.has('X-XiaoJu-Client-Id')) {
          headers.set('X-XiaoJu-Client-Id', clientId);
        }
        nextInit = Object.assign({}, init || {}, { headers });
      }
      const generation = connectionGeneration;
      return nativeFetch(url, nextInit).then((resp) => {
        if (isApiReq && generation !== connectionGeneration) throw new DOMException('连接已切换', 'AbortError');
        if (resp && resp.status === 401 && isApiReq) {
          showAuthBanner();
        } else if (resp && resp.ok && isApiReq && authBannerEl) {
          hideAuthBanner();
        }
        return resp;
      });
    };
  }

  function isMobileBrowser() {
    if (window.XiaoJuNative) return false;
    return /Android|iPhone|iPad|iPod|Mobile/i.test(navigator.userAgent || '');
  }

  function showWakeHint() {
    if (!isMobileBrowser() || wakeHintEl || wakeLock || noSleepActive) return;
    const attach = () => {
      if (!document.body || wakeHintEl || wakeLock || noSleepActive) return;
      const el = document.createElement('button');
      el.type = 'button';
      el.textContent = '轻触此处保持常亮';
      el.style.cssText =
        'position:fixed;left:50%;bottom:16px;transform:translateX(-50%);z-index:9999;' +
        'padding:7px 16px;border-radius:999px;background:rgba(255,255,255,0.16);' +
        'border:1px solid rgba(255,255,255,0.28);color:rgba(255,255,255,0.92);' +
        'font-size:12px;font-family:-apple-system,sans-serif;cursor:pointer;' +
        'backdrop-filter:blur(10px);-webkit-backdrop-filter:blur(10px);';
      el.addEventListener('click', (ev) => {
        ev.stopPropagation();
        acquireWakeLock(true);
      });
      document.body.appendChild(el);
      wakeHintEl = el;
    };
    if (document.body) attach();
    else window.addEventListener('DOMContentLoaded', attach, { once: true });
  }

  let noSleepStarting = false;

  function hideWakeHint() {
    if (wakeHintEl) {
      try { wakeHintEl.remove(); } catch (_) {}
      wakeHintEl = null;
    }
  }

  function flashWakeBadge(text) {
    if (!isMobileBrowser() || !document.body) return;
    const badge = document.createElement('div');
    badge.textContent = text;
    badge.style.cssText =
      'position:fixed;left:50%;bottom:16px;transform:translateX(-50%);z-index:9999;' +
      'padding:6px 14px;border-radius:999px;background:rgba(48,209,88,0.22);' +
      'border:1px solid rgba(48,209,88,0.48);color:rgba(255,255,255,0.95);' +
      'font-size:12px;font-family:-apple-system,sans-serif;pointer-events:none;' +
      'transition:opacity 0.35s ease;backdrop-filter:blur(10px);-webkit-backdrop-filter:blur(10px);';
    document.body.appendChild(badge);
    setTimeout(() => { badge.style.opacity = '0'; }, 1600);
    setTimeout(() => { try { badge.remove(); } catch (_) {} }, 2000);
  }

  function isIosBrowser() {
    if (window.XiaoJuNative) return false;
    return /iPhone|iPad|iPod/i.test(navigator.userAgent || '');
  }

  function ensureNoSleepVideo() {
    if (noSleepVideo) return noSleepVideo;
    const v = document.createElement('video');
    v.setAttribute('playsinline', '');
    v.setAttribute('webkit-playsinline', '');
    v.setAttribute('loop', '');
    v.setAttribute('disablepictureinpicture', '');
    v.loop = true;
    v.playsInline = true;
    // Keep muted on iOS Safari so we never hijack background music / media session
    const ios = isIosBrowser();
    v.muted = ios;
    v.volume = ios ? 0 : 0.01;
    v.src = 'data:video/mp4;base64,' + NOSLEEP_MP4_B64;
    // Full-viewport pure-black backdrop behind canvas#stage (z-index: 1) so Chromium's
    // VideoWakeLock size & visibility observers pass and call Android setKeepScreenOn(true).
    v.style.cssText =
      'position:fixed;inset:0;width:100vw;height:100vh;object-fit:cover;opacity:1;pointer-events:none;z-index:0;background:#000;';
    v.addEventListener('playing', () => {
      if (ios || !v.muted) {
        const wasActive = noSleepActive;
        noSleepActive = true;
        hideWakeHint();
        if (!wasActive) flashWakeBadge('常亮已开启');
      }
    });
    v.addEventListener('pause', () => {
      noSleepActive = false;
      if (document.visibilityState === 'visible') showWakeHint();
    });
    const mount = () => {
      if (document.body && !v.parentNode) {
        document.body.insertBefore(v, document.body.firstChild);
      }
    };
    if (document.body) mount();
    else window.addEventListener('DOMContentLoaded', mount, { once: true });
    noSleepVideo = v;
    return v;
  }

  async function startNoSleepFallback(fromGesture) {
    if (noSleepStarting) return;
    noSleepStarting = true;
    try {
      const v = ensureNoSleepVideo();
      if (document.body && !v.parentNode) {
        document.body.insertBefore(v, document.body.firstChild);
      }
      v.muted = isIosBrowser() ? true : !fromGesture;
      const p = v.play();
      if (p && typeof p.then === 'function') {
        await p;
      }
      if (!v.paused && fromGesture) {
        const wasActive = noSleepActive;
        noSleepActive = true;
        hideWakeHint();
        if (!wasActive) flashWakeBadge('常亮已开启');
      } else {
        noSleepActive = false;
        showWakeHint();
      }
    } catch (_) {
      noSleepActive = false;
      showWakeHint();
    } finally {
      noSleepStarting = false;
    }
  }

  async function acquireWakeLock(fromGesture = false) {
    if (window.XiaoJuNative && typeof window.XiaoJuNative.setKeepScreenOn === 'function') {
      try { window.XiaoJuNative.setKeepScreenOn(true); } catch (_) {}
      hideWakeHint();
      return;
    }
    if ('wakeLock' in navigator && navigator.wakeLock) {
      try {
        wakeLock = await navigator.wakeLock.request('screen');
        wakeLock.addEventListener('release', () => { wakeLock = null; });
        hideWakeHint();
        if (fromGesture) flashWakeBadge('常亮已开启');
        return;
      } catch (_) {
        wakeLock = null;
      }
    }
    await startNoSleepFallback(fromGesture);
  }

  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible' && !wakeLock && !noSleepActive) {
      acquireWakeLock(false);
    }
  });
  const unlockOnGesture = () => {
    if (!wakeLock && !noSleepActive) {
      acquireWakeLock(true);
    }
  };
  window.addEventListener('pointerdown', unlockOnGesture, { passive: true });
  window.addEventListener('touchstart', unlockOnGesture, { passive: true });
  window.addEventListener('click', unlockOnGesture, { passive: true });

  setInterval(() => {
    if (document.visibilityState === 'visible' && !wakeLock && noSleepVideo && noSleepVideo.paused) {
      noSleepActive = false;
      showWakeHint();
    }
  }, 15000);

  acquireWakeLock(false);

  let sseRetryTimer = null;

  function scheduleSseRetry() {
    if (sseRetryTimer) clearTimeout(sseRetryTimer);
    sseRetryTimer = setTimeout(() => {
      sseRetryTimer = null;
      connectEventStream();
    }, 3000);
  }

  function connectEventStream() {
    if (sseRetryTimer) {
      clearTimeout(sseRetryTimer);
      sseRetryTimer = null;
    }
    if (eventSource) {
      try { eventSource.close(); } catch (_) {}
      eventSource = null;
    }
    if (typeof EventSource === 'undefined') return;
    if (window.XiaoJuNative && currentMode === 'standalone') return;

    const rawStreamUrl = apiBase ? `${apiBase}/api/stream` : '/api/stream';
    const streamUrl = appendTokenQuery(rawStreamUrl);
    try {
      const es = new EventSource(streamUrl);
      es.onmessage = (ev) => {
        if (eventSource !== es) return;
        try {
          const msg = JSON.parse(ev.data);
          if (!msg || !msg.type) return;
          if (msg.type === 'beat' && typeof window.liveBeat === 'object' && msg.data) {
            Object.assign(window.liveBeat, msg.data);
          } else if (msg.type === 'music' && typeof window.M === 'object' && msg.data) {
            Object.assign(window.M, msg.data);
          } else if (msg.type === 'agent_busy' && typeof window.P === 'object') {
            window.P.agent_busy = msg.data;
          } else if (msg.type === 'agent_log' && typeof window.pushAgentHudLog === 'function') {
            window.pushAgentHudLog(msg.data);
          } else if (msg.type === 'pomodoro' && typeof window.D === 'object') {
            if (typeof window.setRemotePomodoro === 'function') {
              window.setRemotePomodoro(msg.data);
            } else {
              window.D.pomodoro = msg.data;
            }
          } else if (msg.type === 'theme_color' && typeof window.applyThemeColor === 'function') {
            window.applyThemeColor(msg.data?.color || msg.data);
          } else if (msg.type === 'sensing' && typeof window.onSensingUpdate === 'function') {
            window.onSensingUpdate(msg.data);
          } else if (msg.type === 'system_volume' && typeof window.onSystemVolumeUpdate === 'function') {
            window.onSystemVolumeUpdate(msg.data, !!msg.snapshot);
          } else if (msg.type === 'mic_activity' && typeof window.onMicActivityUpdate === 'function') {
            window.onMicActivityUpdate(msg.data);
          } else if (msg.type === 'foreground_app' && typeof window.onForegroundAppUpdate === 'function') {
            window.onForegroundAppUpdate(msg.data);
          } else if (msg.type === 'screen_lock' && typeof window.onScreenLockUpdate === 'function') {
            window.onScreenLockUpdate(msg.data);
          } else if (msg.type === 'focus_mode' && typeof window.onFocusModeUpdate === 'function') {
            window.onFocusModeUpdate(msg.data);
          } else if (msg.type === 'power_net' && typeof window.onPowerNetUpdate === 'function') {
            window.onPowerNetUpdate(msg.data, !!msg.snapshot);
          } else if (msg.type === 'peripheral_event' && typeof window.onPeripheralEvent === 'function') {
            window.onPeripheralEvent(msg.data);
          } else if (msg.type === 'ambient_notice' && typeof window.onAmbientNotice === 'function') {
            window.onAmbientNotice(msg.data);
          } else if (msg.type === 'thermal_gpu' && typeof window.onThermalGpuUpdate === 'function') {
            window.onThermalGpuUpdate(msg.data);
          } else if (msg.type === 'unread_badges' && typeof window.onUnreadBadgesUpdate === 'function') {
            window.onUnreadBadgesUpdate(msg.data);
          } else if (msg.type === 'calendar_next' && typeof window.onCalendarNextUpdate === 'function') {
            window.onCalendarNextUpdate(msg.data);
          } else if (msg.type === 'dev_context' && typeof window.onDevContextUpdate === 'function') {
            window.onDevContextUpdate(msg.data);
          } else if (msg.type === 'clipboard_relay' && typeof window.onClipboardRelayUpdate === 'function') {
            window.onClipboardRelayUpdate(msg.data);
          } else if (msg.type === 'display_env' && typeof window.onDisplayEnvUpdate === 'function') {
            window.onDisplayEnvUpdate(msg.data);
          } else if (msg.type === 'desktop_interaction' && typeof window.onDesktopInteractionUpdate === 'function') {
            window.onDesktopInteractionUpdate(msg.data);
          } else if (msg.type === 'pet_bond' && typeof window.onPetBondUpdate === 'function') {
            window.onPetBondUpdate(msg.data);
          } else if (msg.type === 'approval' && typeof window.P === 'object') {
            const prevAppId = window.P.approval?.id || '';
            window.P.approval = msg.data;
            if (msg.data && msg.data.id && msg.data.id !== prevAppId) {
              window.XiaoJuBridge?.haptic('heavy');
              if (msg.data.risk === 'high') {
                setTimeout(() => window.XiaoJuBridge?.haptic('heavy'), 160);
              }
            }
          } else if (msg.type === 'dashboard_card' && typeof window.P === 'object') {
            const prevCardId = window.P.dashboard_card?.id || '';
            window.P.dashboard_card = msg.data;
            if (msg.data && (!msg.data.id || msg.data.id !== prevCardId)) {
              window.XiaoJuBridge?.haptic(msg.data.level === 'error' ? 'heavy' : 'light');
            }
          } else if (msg.type === 'node_alert') {
            if (typeof window.onNodeAlertEvent === 'function') {
              window.onNodeAlertEvent(msg.data);
            }
            if (msg.data && !msg.data.cleared && Array.isArray(msg.data.alerts) && msg.data.alerts.length > 0) {
              window.XiaoJuBridge?.haptic('heavy');
            }
          } else if (msg.type === 'followup_hint' && typeof window.P === 'object') {
            window.P.followup_hint = msg.data;
            if (msg.data?.active) window.XiaoJuBridge?.haptic('light');
          } else if (msg.type === 'active_dispatch' && typeof window.P === 'object') {
            window.P.active_dispatch = msg.data;
          } else if (msg.type === 'voice_state') {
            if (typeof window.P === 'object') window.P.voice_state = msg.data;
            if (typeof window.onVoiceStateUpdate === 'function') {
              window.onVoiceStateUpdate(msg.data);
            }
          } else if (msg.type === 'camera_request' && window.XiaoJuNative?.captureCameraFrame) {
            try {
              const imgB64 = window.XiaoJuNative.captureCameraFrame();
              if (imgB64) {
                fetch('/api/camera/upload', {
                  method: 'POST',
                  headers: { 'Content-Type': 'application/json' },
                  body: JSON.stringify({ image_b64: imgB64 }),
                }).catch(() => {});
              }
            } catch (_) {}
          }
        } catch (_) {}
      };
      es.onerror = () => {
        if (eventSource !== es) return;
        if (es.readyState === EventSource.CLOSED) {
          try { es.close(); } catch (_) {}
          if (eventSource === es) eventSource = null;
          scheduleSseRetry();
        }
      };
      eventSource = es;
    } catch (_) {
      scheduleSseRetry();
    }
  }

  connectEventStream();

  window.XiaoJuBridge = {
    isNative() {
      return Boolean(window.XiaoJuNative);
    },
    isStandalone() {
      return Boolean(window.XiaoJuNative) && currentMode === 'standalone';
    },
    getMode() {
      return currentMode;
    },
    getApiBase() {
      return apiBase;
    },
    isSseConnected() {
      return Boolean(eventSource && eventSource.readyState === EventSource.OPEN);
    },
    apiUrl(path) {
      if (!path) return apiBase;
      if (/^https?:\/\//i.test(path)) return path;
      const full = apiBase ? `${apiBase}${path.startsWith('/') ? '' : '/'}${path}` : path;
      return path.startsWith('/api/') ? appendTokenQuery(full) : full;
    },
    getLanToken() {
      return lanToken;
    },
    setLanToken(tok) {
      setLanToken(tok);
    },
    scanPairingQr() {
      try { window.XiaoJuNative?.scanPairingQr?.(); } catch (_) {}
    },
    onModeChange(mode, baseUrl) {
      const previousMode = currentMode;
      const previousBase = apiBase;
      currentMode = mode || 'standalone';
      apiBase = (baseUrl || '').replace(/\/+$/, '');
      const changed = previousMode !== currentMode || previousBase !== apiBase;
      if (changed) connectionGeneration++;
      if (currentMode === 'standalone') {
        hideAuthBanner();
      } else {
        try {
          const nativeTok = normalizeLanToken(window.XiaoJuNative?.getLanToken?.() || '');
          if (nativeTok && nativeTok !== lanToken) {
            lanToken = nativeTok;
          }
        } catch (_) {}
      }
      connectEventStream();
      if (changed && currentMode === 'paired') {
        this.haptic('medium');
      }
      window.dispatchEvent(new CustomEvent('xiaoju:mode', {
        detail: { mode: currentMode, apiBase, changed },
      }));
    },
    haptic(style = 'light') {
      if (window.XiaoJuNative && typeof window.XiaoJuNative.haptic === 'function') {
        try { window.XiaoJuNative.haptic(style); } catch (_) {}
      } else if (navigator.vibrate) {
        navigator.vibrate(style === 'heavy' ? 28 : 12);
      }
    },
    playPetSound(event, count = 1) {
      try { window.XiaoJuNative?.playPetSound?.(String(event || ''), Number(count) || 1); } catch (_) {}
    },
    setBrightness(level) {
      if (window.XiaoJuNative && typeof window.XiaoJuNative.setBrightness === 'function') {
        try { window.XiaoJuNative.setBrightness(level); } catch (_) {}
      }
    },
    startAmbientFft() {
      return Boolean(window.XiaoJuNative?.startAmbientFft?.());
    },
    stopAmbientFft() {
      try { window.XiaoJuNative?.stopAmbientFft?.(); } catch (_) {}
    },
    startMicStream() {
      return Boolean(window.XiaoJuNative?.startMicStream?.());
    },
    stopMicStream() {
      try { window.XiaoJuNative?.stopMicStream?.(); } catch (_) {}
    },
    isPairedMicEnabled() {
      try {
        if (window.XiaoJuNative && typeof window.XiaoJuNative.isPairedMicEnabled === 'function') {
          return Boolean(window.XiaoJuNative.isPairedMicEnabled());
        }
      } catch (_) {}
      return false;
    },
    setPairedMicEnabled(enabled) {
      try { window.XiaoJuNative?.setPairedMicEnabled?.(Boolean(enabled)); } catch (_) {}
    },
    configureStandaloneVoice(cfg) {
      try { window.XiaoJuNative?.configureStandaloneVoice?.(JSON.stringify(cfg || {})); } catch (_) {}
    },
    triggerStandaloneListen() {
      try { window.XiaoJuNative?.triggerStandaloneListen?.(); } catch (_) {}
    },
    triggerStandaloneFollowup() {
      try { window.XiaoJuNative?.triggerStandaloneFollowup?.(); } catch (_) {}
    },
    speakStandaloneVoice(text, cfg) {
      const clean = String(text || '').trim();
      if (!clean) return;
      if (window.XiaoJuNative && typeof window.XiaoJuNative.speakStandaloneVoice === 'function') {
        try { window.XiaoJuNative.speakStandaloneVoice(clean, JSON.stringify(cfg || {})); return; } catch (_) {}
      }
      this.speakText(clean);
    },
    getOfflineAsrStatus() {
      try {
        const raw = window.XiaoJuNative?.getOfflineAsrStatus?.();
        if (raw) return JSON.parse(raw);
      } catch (_) {}
      return { installed: false, downloading: false, progressPct: 0, error: '' };
    },
    downloadOfflineAsrModel(useCnMirror) {
      try { window.XiaoJuNative?.downloadOfflineAsrModel?.(useCnMirror !== false); } catch (_) {}
    },
    deleteOfflineAsrModel() {
      try { return Boolean(window.XiaoJuNative?.deleteOfflineAsrModel?.()); } catch (_) { return false; }
    },
    setManualDesktopUrl(url) {
      const clean = String(url || '').trim().replace(/\/+$/, '');
      if (window.XiaoJuNative && typeof window.XiaoJuNative.setManualDesktopUrl === 'function') {
        try { window.XiaoJuNative.setManualDesktopUrl(clean); } catch (_) {}
        return;
      }
      if (clean) {
        this.onModeChange('paired', clean);
      } else {
        this.onModeChange('standalone', '');
      }
    },
    reconnectDesktop(fallbackUrl) {
      if (window.XiaoJuNative && typeof window.XiaoJuNative.reconnectDesktop === 'function') {
        try { window.XiaoJuNative.reconnectDesktop(); return true; } catch (_) {}
      }
      const clean = String(fallbackUrl || '').trim().replace(/\/+$/, '');
      if (clean) {
        this.onModeChange('paired', clean);
        return true;
      }
      if (/^https?:\/\//i.test(window.location.origin)) {
        this.onModeChange('paired', window.location.origin);
        return true;
      }
      return false;
    },
    scanDesktops() {
      if (window.XiaoJuNative && typeof window.XiaoJuNative.scanDesktops === 'function') {
        try { window.XiaoJuNative.scanDesktops(); return true; } catch (_) {}
      }
      return false;
    },
    discoverLanProbes() {
      if (window.XiaoJuNative && typeof window.XiaoJuNative.discoverLanProbes === 'function') {
        try { window.XiaoJuNative.discoverLanProbes(); return true; } catch (_) {}
      }
      return false;
    },
    probeCampEndpoints(endpoints) {
      if (window.XiaoJuNative && typeof window.XiaoJuNative.probeCampEndpoints === 'function') {
        try { window.XiaoJuNative.probeCampEndpoints(JSON.stringify(endpoints || [])); return true; } catch (_) {}
      }
      return false;
    },
    getDetectedDesktopUrl() {
      try { return String(window.XiaoJuNative?.getDetectedDesktopUrl?.() || '').trim(); } catch (_) { return ''; }
    },
    fetchDesktopSyncConfig(baseUrl) {
      try {
        const raw = window.XiaoJuNative?.fetchDesktopSyncConfig?.(String(baseUrl || ''));
        if (raw) return JSON.parse(raw);
      } catch (_) {}
      return { ok: false, error: '无法连接桌面端' };
    },
    fetchMcpTools(servers) {
      try {
        const raw = window.XiaoJuNative?.fetchMcpTools?.(JSON.stringify(servers || []));
        if (raw) return JSON.parse(raw);
      } catch (_) {}
      return [];
    },
    callMcpTool(server, toolName, argsObj) {
      try {
        const raw = window.XiaoJuNative?.callMcpTool?.(
          JSON.stringify(server || {}),
          String(toolName || ''),
          JSON.stringify(argsObj || {}),
        );
        if (raw) return JSON.parse(raw);
      } catch (_) {}
      return { ok: false, error: '调用失败' };
    },
    webSearch(query) {
      try {
        const raw = window.XiaoJuNative?.webSearch?.(String(query || ''));
        if (raw) return JSON.parse(raw);
      } catch (_) {}
      return { ok: false, error: '搜索失败' };
    },
    getWeather(city) {
      try {
        const raw = window.XiaoJuNative?.getWeather?.(String(city || ''));
        if (raw) return JSON.parse(raw);
      } catch (_) {}
      return { ok: false, error: '天气查询失败' };
    },
    speakText(text) {
      const clean = String(text || '').trim();
      if (!clean) return;
      if (window.XiaoJuNative && typeof window.XiaoJuNative.speakText === 'function') {
        try { window.XiaoJuNative.speakText(clean); return; } catch (_) {}
      }
      if (typeof window.speechSynthesis !== 'undefined' && typeof SpeechSynthesisUtterance !== 'undefined') {
        try {
          window.speechSynthesis.cancel();
          const u = new SpeechSynthesisUtterance(clean);
          u.lang = 'zh-CN';
          window.speechSynthesis.speak(u);
        } catch (_) {}
      }
    },
    getDeviceInfo() {
      if (window.XiaoJuNative && typeof window.XiaoJuNative.getDeviceInfo === 'function') {
        try {
          return JSON.parse(window.XiaoJuNative.getDeviceInfo() || '{}');
        } catch (_) {}
      }
      return null;
    },
    hasNotificationAccess() {
      try {
        return Boolean(window.XiaoJuNative?.hasNotificationAccess?.());
      } catch (_) {
        return false;
      }
    },
    openNotificationAccessSettings() {
      try {
        window.XiaoJuNative?.openNotificationAccessSettings?.();
      } catch (_) {}
    },
    hasOverlayPermission() {
      try {
        return Boolean(window.XiaoJuNative?.hasOverlayPermission?.());
      } catch (_) {
        return false;
      }
    },
    openOverlayPermissionSettings() {
      try {
        window.XiaoJuNative?.openOverlayPermissionSettings?.();
      } catch (_) {}
    },
    sendMediaControl(action) {
      try {
        return Boolean(window.XiaoJuNative?.sendMediaControl?.(String(action || '')));
      } catch (_) {
        return false;
      }
    },
    openMusicPlayer(appHint = '') {
      try {
        return Boolean(window.XiaoJuNative?.openMusicPlayer?.(String(appHint || '')));
      } catch (_) {
        return false;
      }
    },
    playSong(query = '') {
      try {
        const raw = window.XiaoJuNative?.playSong?.(String(query || ''));
        if (!raw) return { ok: false };
        return JSON.parse(raw);
      } catch (_) {
        return { ok: false };
      }
    },
    getInstalledMusicApps() {
      try {
        const raw = window.XiaoJuNative?.getInstalledMusicApps?.();
        if (!raw) return [];
        const arr = JSON.parse(raw);
        return Array.isArray(arr) ? arr : [];
      } catch (_) {
        return [];
      }
    },
    getPreferredMusicApp() {
      try {
        return String(window.XiaoJuNative?.getPreferredMusicApp?.() || '');
      } catch (_) {
        return '';
      }
    },
    setPreferredMusicApp(pkg = '') {
      try {
        window.XiaoJuNative?.setPreferredMusicApp?.(String(pkg || ''));
      } catch (_) {}
    },
    getDisplayCutout() {
      try {
        const raw = window.XiaoJuNative?.getDisplayCutout?.();
        if (raw) return JSON.parse(raw);
      } catch (_) {}
      return { safeLeft: 0, safeTop: 0, safeRight: 0, safeBottom: 0, cutouts: [] };
    },
  };
})();
