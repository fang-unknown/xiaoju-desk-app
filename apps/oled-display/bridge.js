// XiaoJu Desk progressive enhancement bridge:
// - Native mobile app (window.XiaoJuNative): OS-level FLAG_KEEP_SCREEN_ON / isIdleTimerDisabled
// - Browser / PWA: Screen Wake Lock API (HTTPS/localhost) + unmuted silent-audio H.264 NoSleep video fallback (HTTP LAN)
(function () {
  let wakeLock = null;
  let noSleepVideo = null;
  let noSleepActive = false;
  let wakeHintEl = null;
  let eventSource = null;
  let currentMode = window.XiaoJuNative?.getMode?.() || 'pwa';
  let apiBase = (window.XiaoJuNative?.getDesktopBaseUrl?.() || '').replace(/\/+$/, '');

  // 4s 16x16 H.264 Baseline + silent 8kHz mono AAC MP4 (2.5KB).
  // iOS Safari & Android Chrome require an audio track (unmuted, silent PCM) and a rendered video layer
  // to hold a display sleep assertion on plain HTTP LAN pages.
  const NOSLEEP_MP4_B64 =
    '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';

  const nativeFetch = window.fetch ? window.fetch.bind(window) : null;
  if (nativeFetch) {
    window.fetch = function (input, init) {
      if (apiBase && typeof input === 'string' && input.startsWith('/api/')) {
        return nativeFetch(apiBase + input, init);
      }
      return nativeFetch(input, init);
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

  function hideWakeHint() {
    if (wakeHintEl) {
      try { wakeHintEl.remove(); } catch (_) {}
      wakeHintEl = null;
    }
  }

  function ensureNoSleepVideo() {
    if (noSleepVideo) return noSleepVideo;
    const v = document.createElement('video');
    v.setAttribute('playsinline', '');
    v.setAttribute('webkit-playsinline', '');
    v.setAttribute('loop', '');
    v.loop = true;
    v.playsInline = true;
    v.muted = false;
    v.volume = 0.01;
    v.src = 'data:video/mp4;base64,' + NOSLEEP_MP4_B64;
    // Must stay in the visible render layer (not z-index:-1 / 1x1) so iOS/Android keeps display awake
    v.style.cssText =
      'position:fixed;right:2px;bottom:2px;width:10px;height:10px;opacity:0.01;pointer-events:none;z-index:1;';
    v.addEventListener('playing', () => {
      noSleepActive = true;
      hideWakeHint();
    });
    v.addEventListener('pause', () => {
      noSleepActive = false;
      if (document.visibilityState === 'visible') showWakeHint();
    });
    const mount = () => {
      if (document.body && !v.parentNode) document.body.appendChild(v);
    };
    if (document.body) mount();
    else window.addEventListener('DOMContentLoaded', mount, { once: true });
    noSleepVideo = v;
    return v;
  }

  async function startNoSleepFallback(fromGesture) {
    try {
      const v = ensureNoSleepVideo();
      if (document.body && !v.parentNode) document.body.appendChild(v);
      // Unmuted silent-audio playback requires a user gesture on iOS/Android
      v.muted = !fromGesture;
      const p = v.play();
      if (p && typeof p.then === 'function') {
        await p;
      }
      if (!v.paused && fromGesture) {
        noSleepActive = true;
        hideWakeHint();
      } else {
        // Muted autoplay does not reliably hold display sleep lock on iOS Safari; keep hint until tapped
        noSleepActive = false;
        showWakeHint();
      }
    } catch (_) {
      noSleepActive = false;
      showWakeHint();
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

  // Watchdog: if mobile OS suspends the video, re-surface the tap hint instead of silently locking
  setInterval(() => {
    if (document.visibilityState === 'visible' && !wakeLock && noSleepVideo && noSleepVideo.paused) {
      noSleepActive = false;
      showWakeHint();
    }
  }, 15000);

  acquireWakeLock(false);

  function connectEventStream() {
    if (eventSource) {
      try { eventSource.close(); } catch (_) {}
      eventSource = null;
    }
    if (typeof EventSource === 'undefined') return;
    if (window.XiaoJuNative && currentMode === 'standalone') return;

    const streamUrl = apiBase ? `${apiBase}/api/stream` : '/api/stream';
    try {
      const es = new EventSource(streamUrl);
      es.onmessage = (ev) => {
        try {
          const msg = JSON.parse(ev.data);
          if (!msg || !msg.type) return;
          if (msg.type === 'beat' && typeof window.liveBeat === 'object' && msg.data) {
            Object.assign(window.liveBeat, msg.data);
          } else if (msg.type === 'music' && typeof window.M === 'object' && msg.data) {
            Object.assign(window.M, msg.data);
          } else if (msg.type === 'agent_busy' && typeof window.P === 'object') {
            window.P.agent_busy = msg.data;
          } else if (msg.type === 'approval' && typeof window.P === 'object') {
            window.P.approval = msg.data;
            if (msg.data) window.XiaoJuBridge?.haptic('heavy');
          } else if (msg.type === 'followup_hint' && typeof window.P === 'object') {
            window.P.followup_hint = msg.data;
            if (msg.data?.active) window.XiaoJuBridge?.haptic('light');
          } else if (msg.type === 'voice_state' && typeof window.P === 'object') {
            window.P.voice_state = msg.data;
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
      eventSource = es;
    } catch (_) {}
  }

  connectEventStream();

  window.XiaoJuBridge = {
    isNative() {
      return Boolean(window.XiaoJuNative);
    },
    getMode() {
      return currentMode;
    },
    getApiBase() {
      return apiBase;
    },
    onModeChange(mode, baseUrl) {
      currentMode = mode || 'standalone';
      apiBase = (baseUrl || '').replace(/\/+$/, '');
      connectEventStream();
      if (currentMode === 'paired') {
        this.haptic('medium');
      }
      window.dispatchEvent(new CustomEvent('xiaoju:mode', {
        detail: { mode: currentMode, apiBase },
      }));
    },
    haptic(style = 'light') {
      if (window.XiaoJuNative && typeof window.XiaoJuNative.haptic === 'function') {
        try { window.XiaoJuNative.haptic(style); } catch (_) {}
      } else if (navigator.vibrate) {
        navigator.vibrate(style === 'heavy' ? 28 : 12);
      }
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
  };
})();
