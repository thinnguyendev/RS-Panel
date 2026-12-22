/* ============================================================
   RSPanel views (part 1): auth, shell, dashboard, domains
   ============================================================ */

/* ---------- route table ---------- */
const VIEWS = {};
function registerView(path, def) { VIEWS[path] = def; }

const NAV_GROUPS = [
  { label: '', items: [{ path: '/', label: 'Dashboard', icon: 'dashboard' }] },
  { label: 'Hosting', items: [
    { path: '/sites', label: 'Websites', icon: 'server' },
    { path: '/ssl', label: 'SSL Certificates', icon: 'lock' },
    { path: '/databases', label: 'Databases', icon: 'database' },
    { path: '/ftp', label: 'FTP Accounts', icon: 'folder_open' },
    { path: '/domains', label: 'Reverse Proxy', icon: 'globe' },
  ] },
  { label: 'Services', items: [
    { path: '/docker', label: 'Docker', icon: 'box' },
    { path: '/apps', label: 'Apps', icon: 'layers' },
    { path: '/services', label: 'Services', icon: 'activity' },
  ] },
  { label: 'Server', items: [
    { path: '/files', label: 'Files', icon: 'folder' },
    { path: '/terminal', label: 'Terminal', icon: 'terminal' },
    { path: '/cron', label: 'Cron Jobs', icon: 'clock' },
    { path: '/firewall', label: 'Firewall', icon: 'shield' },
  ] },
  { label: 'System', items: [
    { path: '/audit', label: 'Activity', icon: 'activity' },
    { path: '/settings', label: 'Settings', icon: 'settings' },
  ] },
];

/* ---------- boot / auth ---------- */
async function boot() {
  applyTheme();
  try {
    const s = await GET('/api/auth/status');
    state.hasUsers = s.has_users;
    state.authenticated = !!s.authenticated;
    state.meta.version = s.version || '';
    state.meta.hostname = s.hostname || '';
  } catch { state.hasUsers = true; }
  if (!state.hasUsers) return renderBootstrap();
  if (!state.authenticated) return renderAuth();
  try {
    state.user = await GET('/api/auth/me');
    await pollHealth();
    renderShell();
  } catch {
    renderAuth();
  }
}

function authLayout({ mode = 'login' } = {}) {
  const features = [
    ['box', 'Docker apps, Node and Python services in one place'],
    ['shield', 'Nginx sites and automatic Let\'s Encrypt certificates'],
    ['activity', 'Live server health and domain monitoring'],
    ['terminal', 'File manager and web terminal when you need them'],
  ];
  return `
  <div class="auth">
    <aside class="auth-aside">
      <div class="brand brand-lg">${brandMark()} <span class="brand-name"><b>RS</b>Panel</span></div>
      <h2>Your server,<br>without the bloat.</h2>
      <p>A lightweight Rust control panel for Docker apps, domains, SSL and system health.</p>
      <ul class="auth-features">
        ${features.map(([ic, t]) => `<li>${icon(ic, 18)}<span>${esc(t)}</span></li>`).join('')}
      </ul>
      <div class="auth-aside-foot">${esc(state.meta.hostname || '')}${state.meta.version ? ` · RSPanel v${esc(state.meta.version)}` : ''}</div>
    </aside>
    <main class="auth-main">
      <button class="icon-btn auth-theme" data-theme-toggle title="Toggle theme"></button>
      <div class="auth-card">
        <div class="brand auth-brand">${brandMark()} <span class="brand-name"><b>RS</b>Panel</span></div>
        ${mode === 'bootstrap' ? bootstrapFormHtml() : loginFormHtml()}
      </div>
    </main>
  </div>`;
}

function brandMark() {
  return `<span class="brand-mark" aria-hidden="true">
    <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
      <path d="M4 20V4"/><path d="M4 4h11l-2 4 2 4H4"/><circle cx="19" cy="17" r="3"/>
    </svg></span>`;
}

function loginFormHtml() {
  return `
    <h1>Welcome back</h1>
    <p class="lead">Sign in to manage this server.</p>
    <div class="form-error" id="auth-error" hidden></div>
    <form id="login-form" novalidate>
      <div class="field">
        <label for="login-username">Username</label>
        <input class="input" id="login-username" name="username" autocomplete="username" required autofocus>
      </div>
      <div class="field">
        <label for="login-password">Password</label>
        <div class="pw">
          <input class="input" id="login-password" name="password" type="password" autocomplete="current-password" required>
          <button type="button" class="icon-btn pw-toggle" data-pw-toggle="login-password" aria-label="Show password"></button>
        </div>
      </div>
      <div class="field" id="totp-field" hidden>
        <label for="login-totp">Authenticator code</label>
        <input class="input" id="login-totp" name="totp" inputmode="numeric" autocomplete="one-time-code" maxlength="6" placeholder="6-digit code" style="letter-spacing:.35em;font-family:var(--mono)">
      </div>
      <button class="btn primary block" type="submit">Sign in</button>
    </form>`;
}

function bootstrapFormHtml() {
  return `
    <h1>Set up RSPanel</h1>
    <p class="lead">Create the administrator account for this server.</p>
    <div class="form-error" id="auth-error" hidden></div>
    <form id="boot-form" novalidate>
      <div class="field">
        <label for="boot-username">Username</label>
        <input class="input" id="boot-username" name="username" autocomplete="username" required minlength="3" autofocus>
        <span class="hint">3–32 characters: letters, digits, dot, dash or underscore.</span>
      </div>
      <div class="field">
        <label for="boot-password">Password</label>
        <div class="pw">
          <input class="input" id="boot-password" name="password" type="password" autocomplete="new-password" required minlength="10">
          <button type="button" class="icon-btn pw-toggle" data-pw-toggle="boot-password" aria-label="Show password"></button>
        </div>
        <span class="hint">At least 10 characters.</span>
      </div>
      <div class="field">
        <label for="boot-confirm">Confirm password</label>
        <input class="input" id="boot-confirm" name="confirm" type="password" autocomplete="new-password" required minlength="10">
      </div>
      <button class="btn primary block" type="submit">Create account</button>
    </form>`;
}

function showAuthError(msg) {
  const el = $('#auth-error');
  if (!el) return;
  el.hidden = !msg;
  el.innerHTML = msg ? `${icon('alert', 16)}<span>${esc(msg)}</span>` : '';
}

function wirePasswordToggles(root) {
  $$('[data-pw-toggle]', root).forEach((btn) => {
    btn.innerHTML = icon('eye', 17);
    btn.onclick = () => {
      const inp = $('#' + btn.dataset.pwToggle);
      if (!inp) return;
      const show = inp.type === 'password';
      inp.type = show ? 'text' : 'password';
      btn.innerHTML = icon(show ? 'eye_off' : 'eye', 17);
      btn.setAttribute('aria-label', show ? 'Hide password' : 'Show password');
      inp.focus();
    };
  });
}

function renderAuth() {
  runCleanups();
  document.title = 'Sign in · RSPanel';
  $('#app').innerHTML = authLayout({ mode: 'login' });
  applyTheme();
  wirePasswordToggles($('#app'));
  const form = $('#login-form');
  const btn = $('button[type=submit]', form);
  form.onsubmit = async (e) => {
    e.preventDefault();
    showAuthError('');
    const f = new FormData(form);
    if (!f.get('username') || !f.get('password')) { showAuthError('Enter your username and password.'); return; }
    btn.disabled = true;
    btn.innerHTML = `<span class="spinner"></span> Signing in…`;
    try {
      await POST('/api/auth/login', {
        username: String(f.get('username')).trim(),
        password: f.get('password'),
        totp: f.get('totp') || undefined,
      });
      state.user = await GET('/api/auth/me');
      await pollHealth();
      if (!location.hash) location.hash = '/';
      renderShell();
    } catch (ex) {
      btn.disabled = false;
      btn.textContent = 'Sign in';
      if (ex.message === 'totp_required') {
        $('#totp-field').hidden = false;
        $('#login-totp').focus();
        showAuthError('Enter the 6-digit code from your authenticator app.');
      } else if (ex.status === 429) {
        showAuthError('Too many failed attempts. Wait a few minutes and try again.');
      } else {
        showAuthError(ex.message || 'Sign in failed.');
      }
    }
  };
}

function renderBootstrap() {
  runCleanups();
  document.title = 'Setup · RSPanel';
  $('#app').innerHTML = authLayout({ mode: 'bootstrap' });
  applyTheme();
  wirePasswordToggles($('#app'));
  const form = $('#boot-form');
  const btn = $('button[type=submit]', form);
  form.onsubmit = async (e) => {
    e.preventDefault();
    showAuthError('');
    const f = new FormData(form);
    const username = String(f.get('username')).trim();
    const password = String(f.get('password'));
    if (password.length < 10) { showAuthError('Password must be at least 10 characters.'); return; }
    if (password !== f.get('confirm')) { showAuthError('Passwords do not match.'); return; }
    btn.disabled = true;
    btn.innerHTML = `<span class="spinner"></span> Creating account…`;
    try {
      await POST('/api/auth/bootstrap', { username, password });
      state.hasUsers = true;
      state.user = await GET('/api/auth/me');
      await pollHealth();
      if (!location.hash) location.hash = '/';
      renderShell();
    } catch (ex) {
      btn.disabled = false;
      btn.textContent = 'Create account';
      showAuthError(ex.message || 'Could not create the account.');
    }
  };
}

/* ---------- shell ---------- */
function renderShell() {
  document.title = 'RSPanel';
  const cur = normalizePath(location.hash);
  const nav = NAV_GROUPS.map((g) => {
    const items = g.items.filter((it) => !(state.health?.hosting && it.path === '/domains'));
    if (!items.length) return '';
    return `
    <div class="nav-group">
      ${g.label ? `<div class="group">${esc(g.label)}</div>` : ''}
      ${items.map((it) => `
        <a href="#${it.path}" data-nav="${it.path}" class="${cur === it.path ? 'active' : ''}">
          ${icon(it.icon, 18)}<span>${esc(it.label)}</span>
        </a>`).join('')}
    </div>`;
  }).join('');
  $('#app').innerHTML = `
  <div class="app">
    <aside class="sidebar" id="sidebar">
      <div class="brand">${brandMark()}<span class="brand-name"><b>RS</b>Panel</span></div>
      <nav class="side-nav">${nav}</nav>
      <div class="sidebar-foot">
        <span>${esc(state.meta.hostname || '')}</span>
        <span>${state.meta.version ? `RSPanel v${esc(state.meta.version)}` : ''}</span>
      </div>
    </aside>
    <div class="scrim" id="scrim"></div>
    <div class="content">
      <header class="topbar">
        <button class="icon-btn only-mobile" id="menu-btn" aria-label="Open navigation">${icon('menu', 18)}</button>
        <div class="topbar-title"><h1 id="page-title"></h1><p id="page-sub"></p></div>
        <div class="topbar-spacer"></div>
        <div class="status-pills" id="status-pills"></div>
        <button class="icon-btn" data-theme-toggle title="Toggle theme"></button>
        <div class="topbar-user">
          <span class="avatar" title="${esc(state.user?.username || '')}">${esc(initials(state.user?.username || '?'))}</span>
          <span class="uname">${esc(state.user?.username || '')}</span>
          <button class="icon-btn" id="logout-btn" title="Sign out" aria-label="Sign out">${icon('logout', 17)}</button>
        </div>
      </header>
      <div class="page" id="view-root"></div>
    </div>
  </div>`;
  applyTheme();
  $('#menu-btn').onclick = () => { $('#sidebar').classList.add('open'); $('#scrim').classList.add('show'); };
  $('#scrim').onclick = closeSidebar;
  $$('[data-nav]').forEach((a) => a.addEventListener('click', closeSidebar));
  $('#logout-btn').onclick = async () => {
    const ok = await confirmDialog({ title: 'Sign out', message: 'End this session and return to the sign-in screen?', confirmLabel: 'Sign out' });
    if (!ok) return;
    try { await POST('/api/auth/logout'); } catch {}
    logout();
  };
  pollHealth();
  if (state.healthTimer) clearInterval(state.healthTimer);
  state.healthTimer = setInterval(pollHealth, 15000);
  renderRoute();
}
function closeSidebar() { $('#sidebar')?.classList.remove('open'); $('#scrim')?.classList.remove('show'); }
function logout() {
  runCleanups();
  if (state.healthTimer) { clearInterval(state.healthTimer); state.healthTimer = null; }
  modalStack.forEach((m) => m.el.remove());
  modalStack = [];
  state.user = null;
  state.health = null;
  document.title = 'Sign in · RSPanel';
  renderAuth();
}

function normalizePath(hash) {
  let p = String(hash || '').replace(/^#/, '') || '/';
  p = p.split('?')[0];
  if (p.length > 1) p = p.replace(/\/+$/, '') || '/';
  return p;
}

async function pollHealth() {
  try {
    state.health = await GET('/api/health');
    state.meta.version = state.health.version || state.meta.version;
    state.meta.hostname = state.health.hostname || state.meta.hostname;
  } catch { /* keep last known */ }
  renderHealthPills();
}
function renderHealthPills() {
  const el = $('#status-pills');
  if (!el) return;
  const h = state.health;
  if (!h) { el.innerHTML = ''; return; }
  const dockerPill = statusPill('Docker', !!h.docker, h.docker ? 'Docker daemon reachable' : 'Docker daemon unreachable');
  const webPill = h.hosting
    ? statusPill('Nginx', !!(h.nginx && h.nginx.running), h.nginx?.running ? 'Nginx is running' : 'Nginx is not running')
    : (() => {
        const ok = !!(h.caddy && h.caddy.running);
        const title = h.caddy?.running ? 'Caddy is running' : (h.caddy?.installed ? 'Caddy is installed but not reachable' : 'Caddy is not installed');
        return statusPill('Caddy', ok, title);
      })();
  const lockedPill = h.entrance ? statusPill('Secret path', true, 'Only the configured secret entrance serves this panel') : '';
  el.innerHTML = dockerPill + webPill + lockedPill;
}

async function renderRoute() {
  const path = normalizePath(location.hash);
  state.route = path;
  const hiddenCaddy = state.health?.hosting && path === '/domains';
  const def = hiddenCaddy ? VIEWS['/sites'] : (VIEWS[path] || VIEWS['/']);
  const activePath = hiddenCaddy ? '/sites' : path;
  // update nav
  $$('[data-nav]').forEach((a) => a.classList.toggle('active', a.dataset.nav === (VIEWS[activePath] ? activePath : '/')));
  document.title = `${def.title} · RSPanel`;
  $('#page-title').textContent = def.title;
  $('#page-sub').textContent = def.subtitle || '';
  closeSidebar();
  hideChartTip();
  runCleanups();
  const root = $('#view-root');
  if (!root) return;
  // Views render into root and may return a promise; show a spinner immediately.
  root.innerHTML = loadingBlock();
  try {
    // Wait one frame so the spinner paints before heavy work.
    await new Promise((r) => requestAnimationFrame(() => r()));
    await def.render(root);
  } catch (ex) {
    if (ex.status === 401) { logout(); return; }
    root.innerHTML = errorBlock(ex.message || 'Failed to load this page.');
  }
  // Views can return an ActionResult {title, subtitle} to fine-tune the header.
}

/* ---------- dashboard ---------- */
registerView('/', {
  title: 'Dashboard',
  subtitle: 'Live resource usage and system status',
  async render(root) {
    root.innerHTML = `
      <div class="stats-grid" id="stats"></div>
      <div class="charts-grid">
        <div class="card chart-card">
          <div class="card-head"><h3>CPU</h3><div class="legend" id="legend-cpu"></div></div>
          <div class="chart-wrap"><canvas class="chart" id="chart-cpu" aria-label="CPU usage history"></canvas></div>
        </div>
        <div class="card chart-card">
          <div class="card-head"><h3>Memory</h3><div class="legend" id="legend-mem"></div></div>
          <div class="chart-wrap"><canvas class="chart" id="chart-mem" aria-label="Memory usage history"></canvas></div>
        </div>
        <div class="card chart-card">
          <div class="card-head"><h3>Network</h3><div class="legend" id="legend-net"></div></div>
          <div class="chart-wrap"><canvas class="chart" id="chart-net" aria-label="Network throughput history"></canvas></div>
        </div>
      </div>
      <div class="dash-grid">
        <div class="card">
          <div class="card-head"><h3>System</h3></div>
          <div class="card-pad" id="sys-meta"></div>
        </div>
        <div class="card">
          <div class="card-head"><h3>Disks</h3><span class="sub" id="disk-count"></span></div>
          <div class="card-pad" id="disks"></div>
        </div>
        <div class="card">
          <div class="card-head"><h3>Top processes</h3><span class="sub">by CPU</span></div>
          <div class="card-pad" id="procs"></div>
        </div>
      </div>`;

    const st = { info: null, history: [], timer: null, ws: null };

    const styles = () => {
      const css = getComputedStyle(document.documentElement);
      return {
        accent: css.getPropertyValue('--accent').trim() || '#2563eb',
        green: css.getPropertyValue('--green').trim() || '#15803d',
        amber: css.getPropertyValue('--amber').trim() || '#b45309',
      };
    };

    const renderStats = () => {
      const info = st.info;
      if (!info) return;
      const s = styles();
      const memPct = info.total_mem ? (info.used_mem / info.total_mem) * 100 : 0;
      const diskPct = info.disks.length ? Math.max(...info.disks.map((d) => d.percent)) : 0;
      const disk = info.disks.length
        ? info.disks.reduce((a, b) => (b.percent > a.percent ? b : a), info.disks[0])
        : null;
      const meter = (pct) => `<div class="meter ${pct > 90 ? 'danger' : pct > 75 ? 'warn' : ''}"><i style="width:${Math.max(0, Math.min(100, pct))}%"></i></div>`;
      $('#stats').innerHTML = `
        <div class="stat">
          <div class="stat-top"><span class="stat-label">CPU usage</span><span class="stat-icon" style="background:${hexAlpha(s.accent, .12)};color:${s.accent}">${icon('cpu', 17)}</span></div>
          <div class="stat-value">${fmtPct(info.host_cpu_percent)}</div>
          <div class="stat-sub">${info.cpus} cores · load ${info.load1.toFixed(2)}</div>
          ${meter(info.host_cpu_percent)}
        </div>
        <div class="stat">
          <div class="stat-top"><span class="stat-label">Memory</span><span class="stat-icon" style="background:${hexAlpha(s.green, .12)};color:${s.green}">${icon('memory', 17)}</span></div>
          <div class="stat-value">${fmtBytes(info.used_mem)}</div>
          <div class="stat-sub">of ${fmtBytes(info.total_mem)} (${fmtPct(memPct)})</div>
          ${meter(memPct)}
        </div>
        <div class="stat">
          <div class="stat-top"><span class="stat-label">Disk</span><span class="stat-icon" style="background:${hexAlpha(s.amber, .12)};color:${s.amber}">${icon('disk', 17)}</span></div>
          <div class="stat-value">${disk ? fmtPct(diskPct) : '—'}</div>
          <div class="stat-sub">${disk ? `${esc(disk.mount)} · ${fmtBytes(disk.used)} / ${fmtBytes(disk.total)}` : 'no filesystems'}</div>
          ${meter(diskPct)}
        </div>
        <div class="stat">
          <div class="stat-top"><span class="stat-label">Network</span><span class="stat-icon" style="background:${hexAlpha(s.accent, .12)};color:${s.accent}">${icon('network', 17)}</span></div>
          <div class="stat-value">${fmtBps(info.rx_bps)}</div>
          <div class="stat-sub">↑ ${fmtBps(info.tx_bps)} outbound</div>
        </div>`;

      const meta = $('#sys-meta');
      const panel = st.panel || {};
      const dockerOk = !!panel.docker;
      const caddy = panel.caddy;
      const nginx = panel.nginx;
      const caddyBadge = nginx
        ? (nginx.running ? badge('Nginx running', 'green') : badge('Nginx stopped', 'red'))
        : caddy?.running
          ? badge('Caddy running', 'green')
          : caddy?.installed ? badge('Caddy stopped', 'amber') : badge('Caddy not installed', 'red');
      meta.innerHTML = `
        <div class="kv"><span>Host</span><b>${esc(info.hostname)}</b></div>
        <div class="kv"><span>Operating system</span><b>${esc(info.os || '—')}</b></div>
        <div class="kv"><span>Kernel</span><b class="mono">${esc(info.kernel || '—')}</b></div>
        <div class="kv"><span>Architecture</span><b class="mono">${esc(info.arch || '—')}</b></div>
        <div class="kv"><span>Uptime</span><b>${fmtDur(info.uptime)}</b></div>
        <div class="kv"><span>Load average</span><b>${info.load1.toFixed(2)} / ${info.load5.toFixed(2)} / ${info.load15.toFixed(2)}</b></div>
        <div class="kv"><span>Swap</span><b>${fmtBytes(info.used_swap)} / ${fmtBytes(info.total_swap)}</b></div>
        <div class="sys-badges">
          ${dockerOk ? badge('Docker up', 'green') : badge('Docker unavailable', 'red')}
          ${caddyBadge}
          ${badge(`Panel v${esc(panel.version || state.meta.version || '')}`)}
        </div>`;

      $('#disk-count').textContent = `${info.disks.length} filesystem${info.disks.length === 1 ? '' : 's'}`;
      $('#disks').innerHTML = info.disks.length
        ? info.disks.map((d) => `
          <div class="disk">
            <div class="disk-head">
              <span class="mono">${esc(d.mount)}</span>
              <span class="sub num">${fmtBytes(d.used)} / ${fmtBytes(d.total)} · ${fmtPct(d.percent)}</span>
            </div>
            <div class="meter ${d.percent > 90 ? 'danger' : d.percent > 75 ? 'warn' : ''}"><i style="width:${Math.max(0, Math.min(100, d.percent))}%"></i></div>
            <div class="disk-sub">${esc(d.name)} · ${esc(d.fs)}</div>
          </div>`).join('')
        : emptyState('disk', 'No filesystems', 'Nothing to show for disks.', '', true);

      $('#legend-cpu').innerHTML = `<span class="legend"><span class="legend-dot" style="background:${s.accent}"></span>usage %</span>`;
      $('#legend-mem').innerHTML = `<span class="legend"><span class="legend-dot" style="background:${s.green}"></span>used %</span>`;
      $('#legend-net').innerHTML = `
        <span class="legend"><span class="legend-dot" style="background:${s.accent}"></span>in</span>
        <span class="legend"><span class="legend-dot" style="background:${s.amber}"></span>out</span>`;

      drawCharts();
    };

    const drawCharts = () => {
      const h = st.history;
      const s = styles();
      const times = h.map((m) => m.ts);
      drawChart($('#chart-cpu'), {
        series: [{ name: 'CPU', data: h.map((m) => m.cpu), color: s.accent }],
        yMin: 0, yMax: 100, times, fmt: (v) => `${v.toFixed(0)}%`,
      });
      drawChart($('#chart-mem'), {
        series: [{ name: 'Memory', data: h.map((m) => m.mem), color: s.green }],
        yMin: 0, yMax: 100, times, fmt: (v) => `${v.toFixed(0)}%`,
      });
      drawChart($('#chart-net'), {
        series: [
          { name: 'In', data: h.map((m) => m.rx / 1024 / 1024), color: s.accent },
          { name: 'Out', data: h.map((m) => m.tx / 1024 / 1024), color: s.amber },
        ],
        yMin: 0, times, fmt: (v) => `${v.toFixed(1)}M`,
      });
    };

    const loadProcesses = async () => {
      try {
        const p = await GET('/api/processes');
        const rows = p.processes.slice(0, 8).map((x) => `
          <tr>
            <td><span class="cell-title" style="font-weight:500">${esc(x.name)}</span><div class="cell-sub mono">PID ${x.pid}</div></td>
            <td class="num">${x.cpu.toFixed(1)}%</td>
            <td class="num">${fmtBytes(x.mem)}</td>
          </tr>`).join('');
        $('#procs').innerHTML = p.processes.length
          ? `<table class="mini"><thead><tr><th>Process</th><th class="num">CPU</th><th class="num">Memory</th></tr></thead><tbody>${rows}</tbody></table>`
          : emptyState('cpu', 'No processes', 'The process list is empty.', '', true);
      } catch { /* keep old table */ }
    };

    const refresh = async () => {
      const [sys, hist] = await Promise.all([GET('/api/system'), GET('/api/metrics?minutes=60')]);
      st.info = sys.info;
      st.panel = sys.panel;
      st.history = hist.metrics || [];
      renderStats();
      loadProcesses();
    };

    await refresh();
    st.timer = setInterval(() => { refresh().catch(() => {}); }, 5000);
    state.cleanups.push(() => clearInterval(st.timer));

    // live WebSocket updates
    try {
      const ws = new WebSocket(wsUrl('/ws/metrics'));
      liveHandle(ws);
      ws.onmessage = (ev) => {
        try {
          const msg = JSON.parse(ev.data);
          if (msg.event !== 'metrics') return;
          const d = msg.data;
          const last = st.history[st.history.length - 1];
          if (!last || last.ts < d.ts) {
            st.history.push({ ts: d.ts, cpu: d.cpu, mem: d.mem, load1: d.load1, rx: d.rx_bps, tx: d.tx_bps });
            if (st.history.length > 720) st.history.shift();
          }
          if (st.info) {
            st.info.host_cpu_percent = d.cpu;
            st.info.load1 = d.load1;
            st.info.rx_bps = d.rx_bps;
            st.info.tx_bps = d.tx_bps;
            renderStats();
          } else {
            drawCharts();
          }
        } catch {}
      };
      ws.onerror = () => {};
    } catch {}

    // re-draw on theme change (canvas colors don't follow CSS variables automatically)
    registerCleanup(() => clearInterval(st.timer));
    const onTheme = () => { if ($('#chart-cpu')) { renderStats(); } };
    window.addEventListener('rspanel:theme', onTheme);
    state.cleanups.push(() => window.removeEventListener('rspanel:theme', onTheme));
  },
});

/* ---------- domains ---------- */
registerView('/domains', {
  title: 'Reverse Proxy (Caddy)',
  subtitle: 'Caddy reverse proxy — optional, for hosts where Caddy is installed',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>Add a domain</h3><div class="sub">Point the domain's DNS at this server, then add the local upstream here.</div></div>
        </div>
        <div class="card-pad">
          <div class="form-error" id="dom-error" hidden></div>
          <form id="dom-form" class="domain-form" novalidate>
            <div class="field">
              <label for="dom-host">Domain</label>
              <input class="input" id="dom-host" name="host" placeholder="app.example.com" autocomplete="off" spellcheck="false" required>
            </div>
            <div class="field">
              <label for="dom-upstream">Upstream</label>
              <input class="input" id="dom-upstream" name="upstream" placeholder="127.0.0.1:3000" autocomplete="off" spellcheck="false" required>
            </div>
            <label class="switch" title="Request a Let's Encrypt certificate and redirect HTTP to HTTPS">
              <input type="checkbox" name="tls" checked><span class="track"></span>Automatic HTTPS
            </label>
            <button class="btn primary" type="submit">${icon('plus', 16)} Add domain</button>
          </form>
        </div>
      </div>
      <div class="card">
        <div class="card-head">
          <div><h3>Managed domains</h3><div class="sub" id="dom-summary">Loading…</div></div>
          <div class="toolbar">
            <div class="search">
              <span class="search-icon">${icon('search', 15)}</span>
              <input class="input" id="dom-search" placeholder="Search domains…" autocomplete="off">
            </div>
            <button class="btn sm" id="sync-btn" title="Render the Caddyfile from this list and reload Caddy">${icon('refresh', 15)} Sync Caddy</button>
          </div>
        </div>
        <div id="dom-list"></div>
      </div>`;

    let domains = [];
    let filter = '';

    const error = (msg) => {
      const el = $('#dom-error');
      el.hidden = !msg;
      el.innerHTML = msg ? `${icon('alert', 16)}<span>${esc(msg)}</span>` : '';
    };

    const statusBadges = (d) => {
      const c = d.check;
      const parts = [];
      if (!d.enabled) parts.push(badge('Disabled', 'amber'));
      if (!c) {
        parts.push(badge('Not checked yet'));
        return parts.join(' ');
      }
      if (c.http_status != null) {
        const ok = c.http_status < 400;
        parts.push(badge(`HTTP ${c.http_status}`, ok ? 'green' : 'red'));
      } else {
        parts.push(badge('Unreachable', 'red'));
      }
      if (c.http_ms != null && c.http_status != null && c.http_status < 400) {
        parts.push(badge(`${c.http_ms} ms`));
      }
      if (c.dns_ok) parts.push(badge('DNS OK', 'green'));
      else if (c.dns_ips) parts.push(badge('DNS mismatch', 'red'));
      else parts.push(badge('No DNS', 'red'));
      if (c.tls_days_left != null) {
        const dl = c.tls_days_left;
        parts.push(badge(dl <= 0 ? 'Cert expired' : `Cert ${dl}d`, dl < 7 ? 'red' : dl < 21 ? 'amber' : 'green'));
      }
      return parts.join(' ');
    };

    const render = () => {
      const q = filter.trim().toLowerCase();
      const list = q ? domains.filter((d) => d.host.includes(q) || d.upstream.toLowerCase().includes(q)) : domains;
      const okCount = domains.filter((d) => d.check && d.check.http_status != null && d.check.http_status < 400 && d.check.dns_ok).length;
      const issueCount = domains.filter((d) => d.check && (!d.check.dns_ok || d.check.http_status == null || d.check.http_status >= 400 || (d.check.tls_days_left != null && d.check.tls_days_left < 7))).length;
      $('#dom-summary').textContent = domains.length
        ? `${domains.length} domain${domains.length === 1 ? '' : 's'} · ${okCount} healthy${issueCount ? ` · ${issueCount} need attention` : ''}`
        : 'No domains configured yet';
      if (!domains.length) {
        $('#dom-list').innerHTML = emptyState('globe', 'No domains yet', 'Add your first domain above. RSPanel will write it to the Caddyfile and Caddy will request the certificate automatically.');
        return;
      }
      if (!list.length) {
        $('#dom-list').innerHTML = emptyState('search', 'No matches', `Nothing matches “${q}”.`);
        return;
      }
      $('#dom-list').innerHTML = `
        <div class="table-wrap">
        <table class="data">
          <thead><tr><th>Domain</th><th>Status</th><th class="num">Checked</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>
          ${list.map((d) => `
            <tr>
              <td>
                <div class="cell-title">${esc(d.host)}</div>
                <div class="cell-sub mono">${esc(d.upstream)}</div>
              </td>
              <td>
                <div style="display:flex;gap:5px;flex-wrap:wrap;align-items:center">
                  ${d.tls ? badge('HTTPS', 'green') : badge('HTTP')}
                  ${statusBadges(d)}
                </div>
                ${d.check?.error ? `<div class="cell-sub error-text" style="margin-top:5px">${esc(d.check.error)}</div>` : ''}
                ${d.check?.dns_ips ? `<div class="cell-sub mono" style="margin-top:3px">DNS → ${esc(d.check.dns_ips)}</div>` : ''}
              </td>
              <td class="num sub">${d.check ? esc(d.check.ts) : '—'}</td>
              <td>
                <div class="row-actions">
                  <button class="btn sm" data-check="${d.id}" title="Run DNS, HTTP and TLS checks now">${icon('zap', 14)} Check</button>
                  <button class="btn sm" data-hist="${d.id}" title="Check history">${icon('history', 14)}</button>
                  <button class="btn sm" data-edit="${d.id}" title="Edit domain">${icon('edit', 14)}</button>
                  <button class="btn sm danger" data-del="${d.id}" title="Delete domain">${icon('trash', 14)}</button>
                </div>
              </td>
            </tr>`).join('')}
          </tbody>
        </table>
        </div>`;

      $$('#dom-list [data-check]').forEach((b) => {
        b.onclick = async () => {
          b.disabled = true;
          const old = b.innerHTML;
          b.innerHTML = `<span class="spinner"></span>`;
          try { await POST(`/api/domains/${b.dataset.check}/check`); await load(); }
          catch (e) { toast(e.message, 'error'); }
          if (b.isConnected) { b.disabled = false; b.innerHTML = old; }
        };
      });
      $$('#dom-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          const d = domains.find((x) => String(x.id) === b.dataset.del);
          const ok = await confirmDialog({
            title: 'Delete domain',
            message: `Remove ${d?.host || 'this domain'} from RSPanel and reload Caddy? The upstream service is not affected.`,
            confirmLabel: 'Delete domain', danger: true,
          });
          if (!ok) return;
          try { await DEL(`/api/domains/${b.dataset.del}`); toast('Domain deleted'); await load(); }
          catch (e) { toast(e.message, 'error'); }
        };
      });
      $$('#dom-list [data-hist]').forEach((b) => {
        b.onclick = async () => {
          try {
            const d = domains.find((x) => String(x.id) === b.dataset.hist);
            const h = await GET(`/api/domains/${b.dataset.hist}/history`);
            const rows = (h.history || []).map((x) => `
              <tr>
                <td class="mono">${esc(x.ts)}</td>
                <td>${x.http_status ?? '—'}</td>
                <td class="num">${x.http_ms != null ? x.http_ms + ' ms' : '—'}</td>
                <td>${x.tls_days_left != null ? x.tls_days_left + 'd' : '—'}</td>
                <td>${x.dns_ok ? badge('OK', 'green') : badge('Fail', 'red')}</td>
              </tr>`).join('');
            openModal({
              title: d ? `Check history · ${d.host}` : 'Check history',
              icon: 'history',
              wide: true,
              body: h.history.length
                ? `<div class="table-wrap" style="border:1px solid var(--border);border-radius:10px"><table class="data"><thead><tr><th>Time</th><th>HTTP</th><th class="num">Latency</th><th>Cert</th><th>DNS</th></tr></thead><tbody>${rows}</tbody></table></div>`
                : emptyState('history', 'No history yet', 'Run a check to record results.'),
            });
          } catch (e) { toast(e.message, 'error'); }
        };
      });
      $$('#dom-list [data-edit]').forEach((b) => {
        b.onclick = () => {
          const d = domains.find((x) => String(x.id) === b.dataset.edit);
          if (!d) return;
          const modal = openModal({
            title: `Edit ${d.host}`,
            icon: 'edit',
            body: `
              <div class="form-error" id="edit-error" hidden></div>
              <div class="form-stack">
                <div class="field"><label>Upstream</label><input class="input" id="edit-upstream" value="${esc(d.upstream)}" spellcheck="false"></div>
                <label class="switch"><input type="checkbox" id="edit-tls" ${d.tls ? 'checked' : ''}><span class="track"></span>Automatic HTTPS</label>
                <label class="switch"><input type="checkbox" id="edit-enabled" ${d.enabled ? 'checked' : ''}><span class="track"></span>Enabled</label>
              </div>`,
            foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="edit-save">Save changes</button>`,
          });
          $('#edit-save', modal.el).onclick = async () => {
            const err = $('#edit-error', modal.el);
            err.hidden = true;
            try {
              await PUT(`/api/domains/${d.id}`, {
                upstream: $('#edit-upstream', modal.el).value.trim(),
                tls: $('#edit-tls', modal.el).checked,
                enabled: $('#edit-enabled', modal.el).checked,
              });
              toast('Domain updated');
              modal.close();
              await load();
            } catch (e) {
              err.hidden = false;
              err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
            }
          };
        };
      });
    };

    const load = async () => {
      const data = await GET('/api/domains');
      domains = data.domains || [];
      render();
    };

    $('#dom-form').onsubmit = async (e) => {
      e.preventDefault();
      error('');
      const f = new FormData(e.target);
      const host = String(f.get('host')).trim().toLowerCase();
      const upstream = String(f.get('upstream')).trim();
      if (!host || !upstream) { error('Enter both a domain and an upstream.'); return; }
      const btn = $('button[type=submit]', e.target);
      btn.disabled = true;
      const old = btn.innerHTML;
      btn.innerHTML = `<span class="spinner"></span> Adding…`;
      try {
        const r = await POST('/api/domains', { host, upstream, tls: !!f.get('tls') });
        if (r.caddy_synced === false) toast(`Domain added, but Caddy reload failed: ${r.caddy_error || 'unknown error'}`, 'error', 8000);
        else toast('Domain added and Caddy reloaded');
        e.target.reset();
        e.target.querySelector('[name=tls]').checked = true;
        await load();
      } catch (ex) {
        error(ex.message);
      } finally {
        btn.disabled = false;
        btn.innerHTML = old;
      }
    };
    $('#dom-search').oninput = debounce((e) => { filter = e.target.value; render(); }, 120);
    $('#sync-btn').onclick = async () => {
      const btn = $('#sync-btn');
      btn.disabled = true;
      const old = btn.innerHTML;
      btn.innerHTML = `<span class="spinner"></span> Syncing…`;
      try { await POST('/api/caddy/sync'); toast('Caddyfile regenerated and reloaded'); }
      catch (e) { toast(e.message, 'error'); }
      btn.disabled = false;
      btn.innerHTML = old;
    };

    await load();
  },
});
