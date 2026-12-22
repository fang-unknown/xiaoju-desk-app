// XiaoJu Desk progressive enhancement bridge:
// - Native mobile app (window.XiaoJuNative): physical brightness, haptics, camera, wake lock
// - Browser / PWA / Desktop Mini Window: Screen Wake Lock API + SSE real-time push stream
(function () {
  let wakeLock = null;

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

  // Persistent real-time push stream (SSE) for instant beat, music, VR icons, and approval updates
  if (typeof EventSource !== 'undefined') {
    try {
      const es = new EventSource('/api/stream');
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
          }
        } catch (_) {}
      };
    } catch (_) {}
  }

  window.XiaoJuBridge = {
    isNative() {
      return Boolean(window.XiaoJuNative);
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
  };
})();
