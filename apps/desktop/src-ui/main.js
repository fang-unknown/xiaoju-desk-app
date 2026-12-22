const invoke = window.__TAURI__?.core?.invoke;

async function refreshSummary() {
  if (!invoke) return;
  try {
    const s = await invoke('get_desktop_summary');
    document.getElementById('lan-url').textContent = s.lan_url;
    document.getElementById('qr-box').innerHTML = s.qr_svg;

    const appsEl = document.getElementById('active-apps');
    if (s.active_apps && s.active_apps.length > 0) {
      appsEl.innerHTML = s.active_apps.map((a) => `<span class="chip">${a}</span>`).join('');
    } else {
      appsEl.textContent = '当前无活跃 Agent';
    }

    const qEl = document.getElementById('quotas');
    const q = s.ai_quotas || {};
    const rows = [];
    if (q.codex) {
      rows.push(`<div class="q-row"><span>Codex</span><span>5H 剩 ${q.codex.rem_5h ?? '--'}% · 7D 剩 ${q.codex.rem_7d ?? '--'}%</span></div>`);
    }
    if (q.claude) {
      rows.push(`<div class="q-row"><span>Claude</span><span>5H 剩 ${q.claude.rem_5h ?? '--'}%</span></div>`);
    }
    if (q.antigravity) {
      rows.push(`<div class="q-row"><span>Antigravity</span><span>今日 ${q.antigravity.runs_today ?? 0} 次</span></div>`);
    }
    qEl.innerHTML = rows.length ? rows.join('') : '<div class="q-row"><span>暂未检测到本机用量</span><span>--</span></div>';

    const mEl = document.getElementById('music-now');
    const m = s.music || {};
    if (m.title && m.state !== 'stopped') {
      const tag = m.state === 'playing' ? '▶' : '⏸';
      mEl.textContent = `${tag} ${m.title}${m.artist ? ' - ' + m.artist : ''}`;
    } else {
      mEl.textContent = '未在播放';
    }
  } catch (e) {
    console.error(e);
  }
}

async function refreshHooks() {
  if (!invoke) return;
  try {
    const list = await invoke('get_hook_statuses');
    const el = document.getElementById('hooks-list');
    el.innerHTML = list.map((item) => {
      const actionBtn = item.tool === 'antigravity'
        ? '<span style="color:#69f0ae;font-size:11px;">自动监听</span>'
        : (item.installed
          ? `<button class="btn" data-hook-action="uninstall" data-tool="${item.tool}">还原</button>`
          : `<button class="btn primary" data-hook-action="install" data-tool="${item.tool}">一键接入</button>`);
      return `<div class="q-row" style="align-items:center;">
        <div>
          <div style="font-weight:600;">${item.label}</div>
          <div style="font-size:11px;color:#94a3b8;margin-top:2px;">${item.detail}</div>
        </div>
        ${actionBtn}
      </div>`;
    }).join('');
  } catch (e) {
    console.error(e);
  }
}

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

document.querySelectorAll('button[data-music-cmd]').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const action = btn.getAttribute('data-music-cmd');
    if (action) {
      await invoke?.('music_control', { action });
      setTimeout(refreshSummary, 350);
    }
  });
});

document.getElementById('btn-copy')?.addEventListener('click', async () => {
  const txt = document.getElementById('lan-url').textContent;
  try { await navigator.clipboard.writeText(txt); } catch (_) {}
});

document.getElementById('btn-mini')?.addEventListener('click', () => invoke?.('open_mini_oled_window'));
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

refreshSummary();
refreshHooks();
setInterval(refreshSummary, 2000);
