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
  let currentMode = window.XiaoJuNative?.getMode?.() || 'pwa';
  let apiBase = (window.XiaoJuNative?.getDesktopBaseUrl?.() || '').replace(/\/+$/, '');

  // 4s 320x180 pure-black H.264 Baseline + silent 8kHz mono AAC MP4 (2.7KB).
  // Rendered full-viewport (100vw x 100vh, opacity: 1, z-index: 0) behind the transparent OLED canvas
  // so Chromium's VideoWakeLock size_observer_ (>=20% viewport) & visibility_observer_ trigger
  // Android PowerSaveBlocker -> View.setKeepScreenOn(true) even on plain HTTP LAN URLs.
  const NOSLEEP_MP4_B64 =
    'AAAAIGZ0eXBpc29tAAACAGlzb21pc28yYXZjMW1wNDEAAAZDbW9vdgAAAGxtdmhkAAAAAAAAAAAAAAAAAAAfQAAAfQAAAQAAAQAAAAAAAAAAAAAAAAEAAAAAAAAAAAAAAAAAAAABAAAAAAAAAAAAAAAAAABAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAwAAAox0cmFrAAAAXHRraGQAAAADAAAAAAAAAAAAAAABAAAAAAAAfQAAAAAAAAAAAAAAAAAAAAAAAAEAAAAAAAAAAAAAAAAAAAABAAAAAAAAAAAAAAAAAABAAAAAAUAAAAC0AAAAAAAkZWR0cwAAABxlbHN0AAAAAAAAAAEAAH0AAAAAAAABAAAAAAIEbWRpYQAAACBtZGhkAAAAAAAAAAAAAAAAAABAAAABAABVxAAAAAAALWhkbHIAAAAAAAAAAHZpZGUAAAAAAAAAAAAAAABWaWRlb0hhbmRsZXIAAAABr21pbmYAAAAUdm1oZAAAAAEAAAAAAAAAAAAAACRkaW5mAAAAHGRyZWYAAAAAAAAAAQAAAAx1cmwgAAAAAQAAAW9zdGJsAAAAu3N0c2QAAAAAAAAAAQAAAKthdmMxAAAAAAAAAAEAAAAAAAAAAAAAAAAAAAAAAUAAtABIAAAASAAAAAAAAAABFUxhdmM2My4yNC4xMDAgbGlieDI2NAAAAAAAAAAAAAAAGP//AAAAMWF2Y0MBQsAe/+EAGWdCwB7ZAUGfnwEQAAADABAAAAMAQPFi5IABAAVoy4PLIAAAABBwYXNwAAAAAQAAAAEAAAAUYnRydAAAAAAAAAcWAAAAAAAAABhzdHRzAAAAAAAAAAEAAAAIAAAgAAAAABRzdHNzAAAAAAAAAAEAAAABAAAAHHN0c2MAAAAAAAAAAQAAAAEAAAABAAAAAQAAADRzdHN6AAAAAAAAAAAAAAAIAAADPgAAAAsAAAALAAAACwAAAAsAAAALAAAACwAAAAsAAAAwc3RjbwAAAAAAAAAIAAAGiAAACdYAAAnxAAAKDAAACicAAApCAAAKXQAACngAAALhdHJhawAAAFx0a2hkAAAAAwAAAAAAAAAAAAAAAgAAAAAAAH0AAAAAAAAAAAAAAAABAQAAAAABAAAAAAAAAAAAAAAAAAAAAQAAAAAAAAAAAAAAAAAAQAAAAAAAAAAAAAAAAAAAJGVkdHMAAAAcZWxzdAAAAAAAAAABAAB9AAAABAAAAQAAAAACWW1kaWEAAAAgbWRoZAAAAAAAAAAAAAAAAAAAH0AAAIQAVcQAAAAAAC1oZGxyAAAAAAAAAABzb3VuAAAAAAAAAAAAAAAAU291bmRIYW5kbGVyAAAAAgRtaW5mAAAAEHNtaGQAAAAAAAAAAAAAACRkaW5mAAAAHGRyZWYAAAAAAAAAAQAAAAx1cmwgAAAAAQAAAchzdGJsAAAAfnN0c2QAAAAAAAAAAQAAAG5tcDRhAAAAAAAAAAEAAAAAAAAAAAABABAAAAAAH0AAAAAAADZlc2RzAAAAAAOAgIAlAAIABICAgBdAFQAAAAAAH0AAAAEaBYCAgAUViFblAAaAgIABAgAAABRidHJ0AAAAAAAAH0AAAAEaAAAAGHN0dHMAAAAAAAAAAQAAACEAAAQAAAAAKHN0c2MAAAAAAAAAAgAAAAEAAAABAAAAAQAAAAIAAAAEAAAAAQAAAJhzdHN6AAAAAAAAAAAAAAAhAAAAFQAAAAQAAAAEAAAABAAAAAQAAAAEAAAABAAAAAQAAAAEAAAABAAAAAQAAAAEAAAABAAAAAQAAAAEAAAABAAAAAQAAAAEAAAABAAAAAQAAAAEAAAABAAAAAQAAAAEAAAABAAAAAQAAAAEAAAABAAAAAQAAAAEAAAABAAAAAQAAAAEAAAANHN0Y28AAAAAAAAACQAABnMAAAnGAAAJ4QAACfwAAAoXAAAKMgAACk0AAApoAAAKgwAAABpzZ3BkAQAAAHJvbGwAAAACAAAAAf//AAAAHHNiZ3AAAAAAcm9sbAAAAAEAAAAhAAAAAQAAAGJ1ZHRhAAAAWm1ldGEAAAAAAAAAIWhkbHIAAAAAAAAAAG1kaXJhcHBsAAAAAAAAAAAAAAAALWlsc3QAAAAlqXRvbwAAAB1kYXRhAAAAAQAAAABMYXZmNjMuMTYuMTAwAAAACGZyZWUAAAQobWRhdN4CAExhdmM2My4yNC4xMDAAAABADgAAAnAGBf//bNxF6b3m2Ui3lizYINkj7u94MjY0IC0gY29yZSAxNjUgcjMyMjIgYjM1NjA1YSAtIEguMjY0L01QRUctNCBBVkMgY29kZWMgLSBDb3B5bGVmdCAyMDAzLTIwMjUgLSBodHRwOi8vd3d3LnZpZGVvbGFuLm9yZy94MjY0Lmh0bWwgLSBvcHRpb25zOiBjYWJhYz0wIHJlZj0zIGRlYmxvY2s9MTowOjAgYW5hbHlzZT0weDE6MHgxMTEgbWU9aGV4IHN1Ym1lPTcgcHN5PTEgcHN5X3JkPTEuMDA6MC4wMCBtaXhlZF9yZWY9MSBtZV9yYW5nZT0xNiBjaHJvbWFfbWU9MSB0cmVsbGlzPTEgOHg4ZGN0PTAgY3FtPTAgZGVhZHpvbmU9MjEsMTEgZmFzdF9wc2tpcD0xIGNocm9tYV9xcF9vZmZzZXQ9LTIgdGhyZWFkcz02IGxvb2thaGVhZF90aHJlYWRzPTEgc2xpY2VkX3RocmVhZHM9MCBucj0wIGRlY2ltYXRlPTEgaW50ZXJsYWNlZD0wIGJsdXJheV9jb21wYXQ9MCBjb25zdHJhaW5lZF9pbnRyYT0wIGJmcmFtZXM9MCB3ZWlnaHRwPTAga2V5aW50PTI1MCBrZXlpbnRfbWluPTIgc2NlbmVjdXQ9NDAgaW50cmFfcmVmcmVzaD0wIHJjX2xvb2thaGVhZD00MCByYz1jcmYgbWJ0cmVlPTEgY3JmPTIzLjAgcWNvbXA9MC42MCBxcG1pbj0wIHFwbWF4PTY5IHFwc3RlcD00IGlwX3JhdGlvPTEuNDAgYXE9MToxLjAwAIAAAADGZYiEBX///w9FAAFC3ycnJycnJycnJycnJycnJycnJyddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddeAAAAgBwAAIAcAACAHAAAgBwAAAAdBmjgK+A8YAAAgBwAAIAcAACAHAAAgBwAAAAdBmlQCvgPGAAAgBwAAIAcAACAHAAAgBwAAAAdBmmAV8B4wAAAgBwAAIAcAACAHAAAgBwAAAAdBmoAU8B4wAAAgBwAAIAcAACAHAAAgBwAAAAdBmqAU8B4wAAAgBwAAIAcAACAHAAAgBwAAAAdBmsAU8B4wAAAgBwAAIAcAACAHAAAgBwAAAAdBmuAS8B4wAAAgBwAAIAcAACAHAAAgBw==';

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

  function ensureNoSleepVideo() {
    if (noSleepVideo) return noSleepVideo;
    const v = document.createElement('video');
    v.setAttribute('playsinline', '');
    v.setAttribute('webkit-playsinline', '');
    v.setAttribute('loop', '');
    v.setAttribute('disablepictureinpicture', '');
    v.loop = true;
    v.playsInline = true;
    v.muted = false;
    v.volume = 0.01;
    v.src = 'data:video/mp4;base64,' + NOSLEEP_MP4_B64;
    // Full-viewport pure-black backdrop behind canvas#stage (z-index: 1) so Chromium's
    // VideoWakeLock size & visibility observers pass and call Android setKeepScreenOn(true).
    v.style.cssText =
      'position:fixed;inset:0;width:100vw;height:100vh;object-fit:cover;opacity:1;pointer-events:none;z-index:0;background:#000;';
    v.addEventListener('playing', () => {
      if (!v.muted) {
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
      v.muted = !fromGesture;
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
          } else if (msg.type === 'agent_log' && typeof window.pushAgentHudLog === 'function') {
            window.pushAgentHudLog(msg.data);
          } else if (msg.type === 'pomodoro' && typeof window.D === 'object') {
            window.D.pomodoro = msg.data;
          } else if (msg.type === 'theme_color' && typeof window.applyThemeColor === 'function') {
            window.applyThemeColor(msg.data?.color || msg.data);
          } else if (msg.type === 'sensing' && typeof window.onSensingUpdate === 'function') {
            window.onSensingUpdate(msg.data);
          } else if (msg.type === 'system_volume' && typeof window.onSystemVolumeUpdate === 'function') {
            window.onSystemVolumeUpdate(msg.data);
          } else if (msg.type === 'mic_activity' && typeof window.onMicActivityUpdate === 'function') {
            window.onMicActivityUpdate(msg.data);
          } else if (msg.type === 'foreground_app' && typeof window.onForegroundAppUpdate === 'function') {
            window.onForegroundAppUpdate(msg.data);
          } else if (msg.type === 'screen_lock' && typeof window.onScreenLockUpdate === 'function') {
            window.onScreenLockUpdate(msg.data);
          } else if (msg.type === 'focus_mode' && typeof window.onFocusModeUpdate === 'function') {
            window.onFocusModeUpdate(msg.data);
          } else if (msg.type === 'power_net' && typeof window.onPowerNetUpdate === 'function') {
            window.onPowerNetUpdate(msg.data);
          } else if (msg.type === 'peripheral_event' && typeof window.onPeripheralEvent === 'function') {
            window.onPeripheralEvent(msg.data);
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
      es.onerror = () => {
        if (es.readyState === EventSource.CLOSED) {
          try { es.close(); } catch (_) {}
          if (eventSource === es) eventSource = null;
          setTimeout(connectEventStream, 3000);
        }
      };
      eventSource = es;
    } catch (_) {
      setTimeout(connectEventStream, 3000);
    }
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
    apiUrl(path) {
      if (!path) return apiBase;
      if (/^https?:\/\//i.test(path)) return path;
      return apiBase ? `${apiBase}${path.startsWith('/') ? '' : '/'}${path}` : path;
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
    sendMediaControl(action) {
      try {
        return Boolean(window.XiaoJuNative?.sendMediaControl?.(String(action || '')));
      } catch (_) {
        return false;
      }
    },
  };
})();
