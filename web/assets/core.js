/* ============================================================
   RSPanel core — state, API, theme, formatters, charts, toast,
   confirm dialog and modal helpers. Classic script (no build).
   ============================================================ */

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

/* ---------- formatters ---------- */
const fmtBytes = (n) => {
  n = Number(n) || 0;
  const u = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${n.toFixed(n >= 100 || i === 0 ? 0 : 1)} ${u[i]}`;
};
const fmtBps = (n) => `${fmtBytes(n)}/s`;
const fmtPct = (n, d = 1) => `${(Number(n) || 0).toFixed(d)}%`;
const fmtNum = (n) => Number(n || 0).toLocaleString();
const fmtDur = (s) => {
  s = Math.floor(Number(s) || 0);
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  return d > 0 ? `${d}d ${h}h ${m}m` : h > 0 ? `${h}h ${m}m` : `${m}m ${s % 60}s`;
};
const fmtTime = (ts) => {
  const d = new Date(ts);
  if (isNaN(d)) return '—';
  return d.toLocaleString(undefined, { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' });
};
const fmtShortTime = (ts) => {
  const d = new Date(ts * 1000 || ts);
  if (isNaN(d)) return '—';
  return d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
};
const fmtDays = (d) => (d == null ? '—' : d <= 0 ? 'expired' : `${d}d`);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

/* ---------- theme ---------- */
const THEME_KEY = 'rspanel.theme';
const THEME_MODES = ['auto', 'light', 'dark'];
function getThemePref() {
  try { const v = localStorage.getItem(THEME_KEY); return THEME_MODES.includes(v) ? v : 'auto'; } catch { return 'auto'; }
}
function resolvedTheme(pref = getThemePref()) {
  if (pref === 'auto') {
    return window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  return pref;
}
function applyTheme(pref = getThemePref()) {
  const resolved = resolvedTheme(pref);
  document.documentElement.dataset.theme = resolved;
  document.documentElement.dataset.themePref = pref;
  updateThemeControls(pref);
  // Let charts and other canvas-based UI redraw with the new palette.
  window.dispatchEvent(new CustomEvent('rspanel:theme', { detail: { resolved, pref } }));
}
function setTheme(pref) {
  if (!THEME_MODES.includes(pref)) pref = 'auto';
  try { localStorage.setItem(THEME_KEY, pref); } catch {}
  applyTheme(pref);
}
function toggleTheme() {
  setTheme(resolvedTheme() === 'dark' ? 'light' : 'dark');
}
function updateThemeControls(pref = getThemePref()) {
  // topbar icon: show the icon of the mode you'd switch to
  $$('[data-theme-toggle]').forEach((b) => {
    b.innerHTML = icon(resolvedTheme(pref) === 'dark' ? 'sun' : 'moon', 18);
    b.setAttribute('aria-label', resolvedTheme(pref) === 'dark' ? 'Switch to light mode' : 'Switch to dark mode');
    b.title = resolvedTheme(pref) === 'dark' ? 'Light mode' : 'Dark mode';
  });
  $$('[data-theme-seg]').forEach((b) => {
    const active = b.dataset.themeSeg === pref;
    b.classList.toggle('active', active);
    b.setAttribute('aria-pressed', active ? 'true' : 'false');
  });
}
if (window.matchMedia) {
  const mq = window.matchMedia('(prefers-color-scheme: dark)');
  const onChange = () => { if (getThemePref() === 'auto') applyTheme('auto'); };
  if (mq.addEventListener) mq.addEventListener('change', onChange);
  else if (mq.addListener) mq.addListener(onChange);
}

// Delegate clicks on any theme toggle button (auth page, topbar).
document.addEventListener('click', (e) => {
  const btn = e.target.closest('[data-theme-toggle]');
  if (btn) { e.preventDefault(); toggleTheme(); }
});

/* ---------- base path / API ---------- */
// When RSPanel is served under a secret entrance ("/my-secret-entrance"), every URL the
// browser uses must carry that prefix. The server rewrites the prefix away, so
// fetch()/WebSocket URLs are built from the current document location.
const BASE_PATH = (() => {
  // Derive from the initial document URL at script load, e.g. "/my-secret-entrance".
  const p = location.pathname.replace(/\/+$/, '');
  return p === '' ? '' : p;
})();
function apiUrl(path) {
  if (path.startsWith('http://') || path.startsWith('https://')) return path;
  if (path.startsWith(BASE_PATH + '/')) return path;
  return BASE_PATH + (path.startsWith('/') ? path : '/' + path);
}
function wsUrl(path) {
  const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${proto}//${location.host}${apiUrl(path)}`;
}
// History routes stay relative to the entrance: "#/sites" is just a hash, and
// the document URL is always BASE_PATH + "/".
function pageBase() {
  return (BASE_PATH || '') + '/';
}
class ApiError extends Error {
  constructor(message, status) { super(message); this.status = status; }
}
let unauthorizedHandler = () => {};
function setUnauthorizedHandler(fn) { unauthorizedHandler = fn; }

async function api(method, path, body) {
  const opts = { method, headers: {}, credentials: 'same-origin' };
  if (body !== undefined) {
    opts.headers['Content-Type'] = 'application/json';
    opts.body = JSON.stringify(body);
  }
  let res;
  try {
    res = await fetch(apiUrl(path), opts);
  } catch (e) {
    throw new ApiError('Cannot reach the server. Is it still running?', 0);
  }
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch { data = { raw: text }; }
  if (res.status === 401 && !path.startsWith('/api/auth/login') && !path.startsWith('/api/auth/bootstrap')) {
    unauthorizedHandler();
    throw new ApiError(data?.error || 'Unauthorized', 401);
  }
  if (!res.ok) {
    const msg = data?.error || data?.raw || `${res.status} ${res.statusText}`;
    throw new ApiError(typeof msg === 'string' ? msg : JSON.stringify(msg), res.status);
  }
  return data;
}
const GET = (p) => api('GET', p);
const POST = (p, b = {}) => api('POST', p, b);
const PUT = (p, b) => api('PUT', p, b);
const DEL = (p) => api('DELETE', p);

/* ---------- global state ---------- */
const state = {
  user: null,
  hasUsers: true,
  route: '/',
  meta: { version: '', hostname: '' },
  health: null,
  healthTimer: null,
  cleanups: [],
  live: null, // active view's live resources: {ws, timers: [], ...}
};

function registerCleanup(fn) { state.cleanups.push(fn); }
function runCleanups() {
  while (state.cleanups.length) {
    const fn = state.cleanups.pop();
    try { fn(); } catch {}
  }
  state.live = null;
}
/* Views call this to keep a handle on live resources; runCleanups
   closes it automatically if it has a close() method. */
function liveHandle(ws) {
  state.live = ws;
  state.cleanups.push(() => { try { ws.close(); } catch {} });
}

/* ---------- DOM helpers ---------- */
function emptyState(iconName, title, text, extra = '') {
  return `<div class="empty">
    <div class="empty-icon">${icon(iconName, 22)}</div>
    <b>${esc(title)}</b>
    ${text ? `<p>${esc(text)}</p>` : ''}
    ${extra}
  </div>`;
}
function loadingBlock(text = 'Loading…') {
  return `<div class="view-loading"><span class="spinner"></span><span class="sub" style="margin-left:10px">${esc(text)}</span></div>`;
}
function errorBlock(msg) {
  return `<div class="card card-pad"><div class="form-error" style="margin:0">${icon('alert', 16)}<span>${esc(msg)}</span></div></div>`;
}
function debounce(fn, ms = 150) {
  let t;
  return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); };
}
function initials(name) {
  const s = String(name || '?').trim();
  const parts = s.split(/[\s._-]+/).filter(Boolean);
  if (!parts.length) return '?';
  return (parts[0][0] + (parts[1]?.[0] || parts[0][1] || '')).toUpperCase();
}

/* ---------- toast ---------- */
function toastContainer() {
  let c = $('#toasts');
  if (!c) { c = document.createElement('div'); c.id = 'toasts'; c.className = 'toasts'; document.body.appendChild(c); }
  return c;
}
function toast(msg, kind = 'ok', timeout = 4200) {
  const c = toastContainer();
  const icons = { ok: 'check', error: 'alert', info: 'info' };
  const el = document.createElement('div');
  el.className = `toast ${kind === 'error' ? 'error' : kind === 'info' ? 'info' : ''}`;
  el.innerHTML = `${icon(icons[kind] || 'check', 16)}<div style="flex:1">${esc(msg)}</div>`;
  c.appendChild(el);
  setTimeout(() => {
    el.style.opacity = '0';
    el.style.transform = 'translateY(6px)';
    setTimeout(() => el.remove(), 200);
  }, timeout);
}

/* ---------- modal ---------- */
let modalStack = [];
function openModal({ title = '', icon: iconName = '', body = '', foot = '', wide = false, onClose = null, dismissible = true }) {
  const backdrop = document.createElement('div');
  backdrop.className = 'modal-backdrop';
  backdrop.innerHTML = `
    <div class="modal ${wide ? 'wide' : ''}" role="dialog" aria-modal="true">
      <div class="modal-head">
        <div class="modal-title">${iconName ? icon(iconName, 18) : ''}<span>${esc(title)}</span></div>
        <button class="icon-btn" data-modal-close aria-label="Close">${icon('x', 18)}</button>
      </div>
      <div class="modal-body"></div>
      ${foot ? `<div class="modal-foot"></div>` : ''}
    </div>`;
  const bodyEl = $('.modal-body', backdrop);
  const footEl = $('.modal-foot', backdrop);
  if (typeof body === 'string') bodyEl.innerHTML = body; else if (body) bodyEl.appendChild(body);
  if (footEl) { if (typeof foot === 'string') footEl.innerHTML = foot; else if (foot) footEl.appendChild(foot); }
  const handle = {
    el: backdrop, body: bodyEl, foot: footEl,
    close() {
      if (!backdrop.isConnected) return;
      backdrop.remove();
      modalStack = modalStack.filter((h) => h !== handle);
      if (onClose) onClose();
    },
  };
  const close = () => { if (dismissible) handle.close(); };
  $$('[data-modal-close]', backdrop).forEach((b) => (b.onclick = close));
  backdrop.addEventListener('mousedown', (e) => { if (e.target === backdrop) close(); });
  document.body.appendChild(backdrop);
  modalStack.push(handle);
  setTimeout(() => {
    const f = bodyEl.querySelector('input:not([type=hidden]), textarea, select');
    if (f) f.focus();
  }, 30);
  return handle;
}
function closeAllModals() { [...modalStack].reverse().forEach((m) => m.close()); }
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && modalStack.length) {
    const top = modalStack[modalStack.length - 1];
    const btn = top.el.querySelector('[data-modal-close]');
    if (btn && !btn.disabled) btn.click();
  }
});
function closeModal() { if (modalStack.length) modalStack[modalStack.length - 1].close(); }

function confirmDialog({ title = 'Confirm', message = '', confirmLabel = 'Confirm', danger = false } = {}) {
  return new Promise((resolve) => {
    let decided = false;
    const done = (v) => { if (decided) return; decided = true; resolve(v); };
    const h = openModal({
      title,
      icon: danger ? 'alert' : 'info',
      body: `<p style="margin:0;color:var(--text-2);font-size:13px;line-height:1.6">${esc(message)}</p>`,
      foot: `<button class="btn" data-no>Cancel</button><button class="btn primary ${danger ? 'danger-solid' : ''}" data-yes>${esc(confirmLabel)}</button>`,
      onClose: () => done(false),
    });
    $('[data-no]', h.el).onclick = () => { done(false); h.close(); };
    $('[data-yes]', h.el).onclick = () => { done(true); h.close(); };
    $('[data-yes]', h.el).focus();
  });
}

/* ---------- charts ---------- */
const chartInstances = new WeakMap();
function getChartTip() {
  let tip = $('#chart-tip');
  if (!tip) {
    tip = document.createElement('div');
    tip.id = 'chart-tip';
    document.body.appendChild(tip);
  }
  return tip;
}
function drawChart(canvas, cfg) {
  if (!canvas) return;
  const prev = chartInstances.get(canvas);
  const geo = prev ? prev.geo : {};
  const cfgMerged = { yMin: 0, ...(prev ? prev.cfg : {}), ...cfg };
  canvas._chartCfg = cfgMerged;
  const dpr = window.devicePixelRatio || 1;
  const w = Math.max(120, canvas.clientWidth || 300);
  const h = Math.max(80, canvas.clientHeight || 156);
  canvas.width = Math.round(w * dpr);
  canvas.height = Math.round(h * dpr);
  const ctx = canvas.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);

  const css = getComputedStyle(document.documentElement);
  const gridColor = css.getPropertyValue('--border').trim() || '#e3e8f0';
  const textColor = css.getPropertyValue('--muted').trim() || '#6b7a90';
  const font = '11px Inter, system-ui, -apple-system, sans-serif';

  const pad = { l: 40, r: 10, t: 8, b: 20 };
  const cw = w - pad.l - pad.r;
  const ch = h - pad.t - pad.b;
  const series = cfgMerged.series || [];
  const n = Math.max(1, ...series.map((s) => s.data.length));
  const allVals = series.flatMap((s) => s.data).filter((v) => Number.isFinite(v));
  let max = cfgMerged.yMax != null ? cfgMerged.yMax : Math.max(1, ...allVals);
  if (!Number.isFinite(max) || max <= 0) max = 1;
  const min = cfgMerged.yMin ?? 0;
  const ySpan = max - min || 1;
  const xAt = (i) => pad.l + (n <= 1 ? 0 : (i / (n - 1)) * cw);
  const yAt = (v) => pad.t + ch - ((Math.min(max, Math.max(min, v)) - min) / ySpan) * ch;

  // grid + y labels
  ctx.font = font;
  ctx.textAlign = 'right';
  ctx.textBaseline = 'middle';
  const gridLines = 4;
  ctx.strokeStyle = gridColor;
  ctx.lineWidth = 1;
  ctx.fillStyle = textColor;
  for (let g = 0; g <= gridLines; g++) {
    const y = pad.t + (ch / gridLines) * g;
    ctx.beginPath();
    ctx.moveTo(pad.l, Math.round(y) + 0.5);
    ctx.lineTo(w - pad.r, Math.round(y) + 0.5);
    ctx.stroke();
    const val = max - (ySpan / gridLines) * g;
    ctx.fillText((cfgMerged.fmt ? cfgMerged.fmt(val) : String(Math.round(val))), pad.l - 7, y);
  }

  // x labels (first / middle / last)
  if (cfgMerged.times && cfgMerged.times.length) {
    ctx.textAlign = 'center';
    ctx.textBaseline = 'top';
    const labels = [
      { i: 0, align: 'left' },
      { i: Math.floor((n - 1) / 2), align: 'center' },
      { i: n - 1, align: 'right' },
    ];
    labels.forEach(({ i, align }) => {
      const t = cfgMerged.times[i];
      if (!t) return;
      ctx.textAlign = align;
      const x = align === 'left' ? pad.l : align === 'right' ? w - pad.r : pad.l + cw / 2;
      ctx.fillText(fmtShortTime(t), x, pad.t + ch + 6);
    });
  }

  // series
  series.forEach((s) => {
    const data = s.data || [];
    if (!data.length) return;
    ctx.strokeStyle = s.color;
    ctx.lineWidth = 1.8;
    ctx.lineJoin = 'round';
    ctx.lineCap = 'round';
    ctx.beginPath();
    let started = false;
    data.forEach((v, i) => {
      if (v == null || !Number.isFinite(v)) { started = false; return; }
      const x = xAt(i), y = yAt(v);
      if (!started) { ctx.moveTo(x, y); started = true; } else ctx.lineTo(x, y);
    });
    ctx.stroke();
    if (s.fill !== false) {
      const grad = ctx.createLinearGradient(0, pad.t, 0, pad.t + ch);
      grad.addColorStop(0, hexAlpha(s.color, 0.22));
      grad.addColorStop(1, hexAlpha(s.color, 0));
      ctx.save();
      ctx.beginPath();
      let firstX = null, lastX = null;
      data.forEach((v, i) => {
        if (v == null || !Number.isFinite(v)) return;
        const x = xAt(i), y = yAt(v);
        if (firstX == null) { ctx.moveTo(x, y); firstX = x; } else ctx.lineTo(x, y);
        lastX = x;
      });
      if (firstX != null) {
        ctx.lineTo(lastX, pad.t + ch);
        ctx.lineTo(firstX, pad.t + ch);
        ctx.closePath();
        ctx.fillStyle = grad;
        ctx.fill();
      }
      ctx.restore();
    }
    // last point dot
    for (let i = data.length - 1; i >= 0; i--) {
      if (data[i] != null && Number.isFinite(data[i])) {
        ctx.beginPath();
        ctx.arc(xAt(i), yAt(data[i]), 2.6, 0, Math.PI * 2);
        ctx.fillStyle = s.color;
        ctx.fill();
        break;
      }
    }
  });

  geo.pad = pad; geo.w = w; geo.h = h; geo.n = n; geo.cw = cw;

  if (!prev) {
    chartInstances.set(canvas, { cfg: cfgMerged, geo });
    canvas.addEventListener('mousemove', (ev) => {
      const c = canvas._chartCfg;
      if (!c) return;
      const rect = canvas.getBoundingClientRect();
      const x = ev.clientX - rect.left;
      const g = chartInstances.get(canvas).geo;
      const s = c.series || [];
      const nn = Math.max(1, ...s.map((q) => q.data.length));
      if (x < g.pad.l || x > g.pad.l + g.cw || !nn) { hideChartTip(); return; }
      const idx = Math.round(((x - g.pad.l) / (g.cw || 1)) * (nn - 1));
      const tip = getChartTip();
      const rows = s.map((q) => {
        const v = q.data[idx];
        if (v == null) return '';
        return `<div class="tip-row"><span class="legend-dot" style="background:${q.color}"></span><span>${esc(q.name)}</span><b style="margin-left:auto;padding-left:10px">${esc(c.fmt ? c.fmt(v) : v.toFixed(1))}</b></div>`;
      }).filter(Boolean).join('');
      if (!rows) { hideChartTip(); return; }
      const time = c.times && c.times[idx] ? fmtShortTime(c.times[idx]) : '';
      tip.innerHTML = `${time ? `<div class="tip-time">${esc(time)}</div>` : ''}${rows}`;
      tip.style.display = 'block';
      const tw = tip.offsetWidth, th = tip.offsetHeight;
      let left = ev.clientX + 14, top = ev.clientY - th - 10;
      if (left + tw > window.innerWidth - 8) left = ev.clientX - tw - 14;
      if (top < 8) top = ev.clientY + 14;
      tip.style.left = `${left}px`;
      tip.style.top = `${top}px`;
    });
    canvas.addEventListener('mouseleave', hideChartTip);
    if (window.ResizeObserver) {
      const ro = new ResizeObserver(() => {
        const c = canvas._chartCfg;
        if (c && canvas.isConnected) drawChart(canvas, c);
      });
      ro.observe(canvas);
    }
  } else {
    prev.cfg = cfgMerged;
  }
}
function hideChartTip() {
  const tip = $('#chart-tip');
  if (tip) tip.style.display = 'none';
}
function hexAlpha(color, alpha) {
  // accepts #rrggbb / #rgb / rgb()/rgba(); returns rgba()
  const c = String(color || '#2563eb').trim();
  if (c.startsWith('#')) {
    let h = c.slice(1);
    if (h.length === 3) h = h.split('').map((x) => x + x).join('');
    const r = parseInt(h.slice(0, 2), 16), g = parseInt(h.slice(2, 4), 16), b = parseInt(h.slice(4, 6), 16);
    return `rgba(${r},${g},${b},${alpha})`;
  }
  const m = c.match(/rgba?\(([^)]+)\)/);
  if (m) {
    const parts = m[1].split(',').map((x) => x.trim());
    return `rgba(${parts[0]},${parts[1]},${parts[2]},${alpha})`;
  }
  return `rgba(37,99,235,${alpha})`;
}

/* ---------- small UI builders ---------- */
function badge(text, tone = '') {
  return `<span class="badge ${tone}">${text}</span>`;
}
function statusPill(text, ok, title = '') {
  return `<span class="pill ${ok ? 'ok' : 'bad'}" ${title ? `title="${esc(title)}"` : ''}><span class="dot"></span>${esc(text)}</span>`;
}
function iconAction(name, title, attrs = '') {
  return `<button class="icon-btn" title="${esc(title)}" aria-label="${esc(title)}" ${attrs}>${icon(name, 16)}</button>`;
}
