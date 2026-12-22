// XiaoJu Desk progressive enhancement bridge:
// - Native mobile app (window.XiaoJuNative): physical brightness, haptics, ambient FFT, mDNS pairing
// - Browser / PWA / Desktop Mini Window: Screen Wake Lock API + SSE real-time push stream
(function () {
  let wakeLock = null;
  let eventSource = null;
  let currentMode = window.XiaoJuNative?.getMode?.() || 'pwa';
  let apiBase = (window.XiaoJuNative?.getDesktopBaseUrl?.() || '').replace(/\/+$/, '');

  const nativeFetch = window.fetch ? window.fetch.bind(window) : null;
  if (nativeFetch) {
    window.fetch = function (input, init) {
      if (apiBase && typeof input === 'string' && input.startsWith('/api/')) {
        return nativeFetch(apiBase + input, init);
      }
      return nativeFetch(input, init);
    };
  }

  async function acquireWakeLock() {
    if (window.XiaoJuNative && typeof window.XiaoJuNative.setKeepScreenOn === 'function') {
      try { window.XiaoJuNative.setKeepScreenOn(true); } catch (_) {}
      return;
    }
    if (!('wakeLock' in navigator)) return;
    try {
      wakeLock = await navigator.wakeLock.request('screen');
      wakeLock.addEventListener('release', () => { wakeLock = null; });
    } catch (_) {}
  }

  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible' && !wakeLock) {
      acquireWakeLock();
    }
  });
  window.addEventListener('pointerdown', () => {
    if (!wakeLock) acquireWakeLock();
  }, { passive: true });
  acquireWakeLock();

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
