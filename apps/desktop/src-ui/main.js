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
  } catch (e) {
    console.error(e);
  }
}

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
setInterval(refreshSummary, 2500);
