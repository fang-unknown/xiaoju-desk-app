// XiaoJu Desk progressive enhancement bridge:
// - Native mobile app (window.XiaoJuNative): physical brightness, haptics, ambient FFT, mDNS pairing
// - Browser / PWA / Desktop Mini Window: Screen Wake Lock API + HTTP LAN NoSleep video fallback + SSE
(function () {
  let wakeLock = null;
  let noSleepVideo = null;
  let noSleepActive = false;
  let wakeHintEl = null;
  let eventSource = null;
  let currentMode = window.XiaoJuNative?.getMode?.() || 'pwa';
  let apiBase = (window.XiaoJuNative?.getDesktopBaseUrl?.() || '').replace(/\/+$/, '');

  // Minimal 16x16 2s silent black H.264 Baseline MP4 for HTTP LAN keep-awake on iOS/Android browsers
  const NOSLEEP_MP4_B64 =
    'AAAAIGZ0eXBpc29tAAACAGlzb21pc28yYXZjMW1wNDEAAAMrbW9vdgAAAGxtdmhkAAAAAAAAAAAAAAAAAAAD6AAAB9AAAQAAAQAAAAAAAAAAAAAAAAEAAAAAAAAAAAAAAAAAAAABAAAAAAAAAAAAAAAAAABAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAgAAAlV0cmFrAAAAXHRraGQAAAADAAAAAAAAAAAAAAABAAAAAAAAB9AAAAAAAAAAAAAAAAAAAAAAAAEAAAAAAAAAAAAAAAAAAAABAAAAAAAAAAAAAAAAAABAAAAAABAAAAAQAAAAAAAkZWR0cwAAABxlbHN0AAAAAAAAAAEAAAfQAAAAAAABAAAAAAHNbWRpYQAAACBtZGhkAAAAAAAAAAAAAAAAAABAAAAAgABVxAAAAAAALWhkbHIAAAAAAAAAAHZpZGUAAAAAAAAAAAAAAABWaWRlb0hhbmRsZXIAAAABeG1pbmYAAAAUdm1oZAAAAAEAAAAAAAAAAAAAACRkaW5mAAAAHGRyZWYAAAAAAAAAAQAAAAx1cmwgAAAAAQAAAThzdGJsAAAAuHN0c2QAAAAAAAAAAQAAAKhhdmMxAAAAAAAAAAEAAAAAAAAAAAAAAAAAAAAAABAAEABIAAAASAAAAAAAAAABFUxhdmM2My4yNC4xMDAgbGlieDI2NAAAAAAAAAAAAAAAGP//AAAALmF2Y0MBQsAe/+EAFmdCwB7ZHsBEAAADAAQAAAMACDxYuSABAAVoy4PLIAAAABBwYXNwAAAAAQAAAAEAAAAUYnRydAAAAAAAAApAAAAAAAAAABhzdHRzAAAAAAAAAAEAAAACAABAAAAAABRzdHNzAAAAAAAAAAEAAAABAAAAHHN0c2MAAAAAAAAAAQAAAAEAAAACAAAAAQAAABxzdHN6AAAAAAAAAAAAAAACAAAChgAAAAoAAAAUc3RjbwAAAAAAAAABAAADWwAAAGJ1ZHRhAAAAWm1ldGEAAAAAAAAAIWhkbHIAAAAAAAAAAG1kaXJhcHBsAAAAAAAAAAAAAAAALWlsc3QAAAAlqXRvbwAAAB1kYXRhAAAAAQAAAABMYXZmNjMuMTYuMTAwAAAACGZyZWUAAAKYbWRhdAAAAnAGBf//bNxF6b3m2Ui3lizYINkj7u94MjY0IC0gY29yZSAxNjUgcjMyMjIgYjM1NjA1YSAtIEguMjY0L01QRUctNCBBVkMgY29kZWMgLSBDb3B5bGVmdCAyMDAzLTIwMjUgLSBodHRwOi8vd3d3LnZpZGVvbGFuLm9yZy94MjY0Lmh0bWwgLSBvcHRpb25zOiBjYWJhYz0wIHJlZj0zIGRlYmxvY2s9MTowOjAgYW5hbHlzZT0weDE6MHgxMTEgbWU9aGV4IHN1Ym1lPTcgcHN5PTEgcHN5X3JkPTEuMDA6MC4wMCBtaXhlZF9yZWY9MSBtZV9yYW5nZT0xNiBjaHJvbWFfbWU9MSB0cmVsbGlzPTEgOHg4ZGN0PTAgY3FtPTAgZGVhZHpvbmU9MjEsMTEgZmFzdF9wc2tpcD0xIGNocm9tYV9xcF9vZmZzZXQ9LTIgdGhyZWFkcz0xIGxvb2thaGVhZF90aHJlYWRzPTEgc2xpY2VkX3RocmVhZHM9MCBucj0wIGRlY2ltYXRlPTEgaW50ZXJsYWNlZD0wIGJsdXJheV9jb21wYXQ9MCBjb25zdHJhaW5lZF9pbnRyYT0wIGJmcmFtZXM9MCB3ZWlnaHRwPTAga2V5aW50PTI1MCBrZXlpbnRfbWluPTEgc2NlbmVjdXQ9NDAgaW50cmFfcmVmcmVzaD0wIHJjX2xvb2thaGVhZD00MCByYz1jcmYgbWJ0cmVlPTEgY3JmPTIzLjAgcWNvbXA9MC42MCBxcG1pbj0wIHFwbWF4PTY5IHFwc3RlcD00IGlwX3JhdGlvPTEuNDAgYXE9MToxLjAwAIAAAAAOZYiEBb///w9FAAFPf4AAAAAGQZo4CvqA';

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
      const el = document.createElement('div');
      el.textContent = '轻触屏幕开启防熄屏常亮';
      el.style.cssText =
        'position:fixed;left:50%;bottom:14px;transform:translateX(-50%);z-index:9999;' +
        'padding:6px 14px;border-radius:999px;background:rgba(255,255,255,0.14);' +
        'border:1px solid rgba(255,255,255,0.22);color:rgba(255,255,255,0.88);' +
        'font-size:12px;font-family:-apple-system,sans-serif;pointer-events:none;' +
        'backdrop-filter:blur(8px);-webkit-backdrop-filter:blur(8px);';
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
    v.setAttribute('muted', '');
    v.setAttribute('loop', '');
    v.muted = true;
    v.loop = true;
    v.playsInline = true;
    v.src = 'data:video/mp4;base64,' + NOSLEEP_MP4_B64;
    v.style.cssText =
      'position:fixed;top:0;left:0;width:1px;height:1px;opacity:0.001;pointer-events:none;z-index:-1;';
    v.addEventListener('playing', () => {
      noSleepActive = true;
      hideWakeHint();
    });
    v.addEventListener('pause', () => {
      noSleepActive = false;
    });
    const mount = () => {
      if (document.body && !v.parentNode) document.body.appendChild(v);
    };
    if (document.body) mount();
    else window.addEventListener('DOMContentLoaded', mount, { once: true });
    noSleepVideo = v;
    return v;
  }

  async function startNoSleepFallback() {
    try {
      const v = ensureNoSleepVideo();
      if (document.body && !v.parentNode) document.body.appendChild(v);
      const p = v.play();
      if (p && typeof p.then === 'function') {
        await p;
      }
      noSleepActive = !v.paused;
      if (noSleepActive) hideWakeHint();
      else showWakeHint();
    } catch (_) {
      noSleepActive = false;
      showWakeHint();
    }
  }

  async function acquireWakeLock() {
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
    // Plain HTTP LAN fallback (where navigator.wakeLock is unavailable on mobile browsers)
    await startNoSleepFallback();
  }

  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible' && !wakeLock && !noSleepActive) {
      acquireWakeLock();
    }
  });
  const unlockOnGesture = () => {
    if (!wakeLock && !noSleepActive) {
      acquireWakeLock();
    }
  };
  window.addEventListener('pointerdown', unlockOnGesture, { passive: true });
  window.addEventListener('touchstart', unlockOnGesture, { passive: true });
  window.addEventListener('click', unlockOnGesture, { passive: true });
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
