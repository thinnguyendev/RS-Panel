/* ============================================================
   RSPanel presenter: boot, auth, shell, routing, health polling
   and startup (uses model + view).
   ============================================================ */

/* ---------- auth show-error / password toggles ---------- */
function showAuthError(msg) {
  const el = $('#auth-error');
  if (!el) return;
  el.hidden = !msg;
  el.innerHTML = authErrorHtml(msg);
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

/* ---------- boot / auth ---------- */
async function boot() {
  applyTheme();
  try {
    const s = await GET('/api/auth/status');
    state.hasUsers = s.has_users;
    state.authenticated = !!s.authenticated;
    state.meta.version = s.version || '';
    state.meta.hostname = s.hostname || '';
    if (s.timezone) state.tz = s.timezone;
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

function renderAuth() {
  runCleanups();
  document.title = 'Sign in · RSPanel';
  $('#app').innerHTML = authLayout({ mode: 'login', hostname: state.meta.hostname, version: state.meta.version });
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
  $('#app').innerHTML = authLayout({ mode: 'bootstrap', hostname: state.meta.hostname, version: state.meta.version });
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
  $('#app').innerHTML = shellLayoutHtml({
    nav: shellNavHtml(NAV_GROUPS, cur, !!state.health?.hosting),
    hostname: state.meta.hostname,
    version: state.meta.version,
    username: state.user?.username,
    initials: initials(state.user?.username || '?'),
  });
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
  clearModals();
  state.user = null;
  state.health = null;
  document.title = 'Sign in · RSPanel';
  renderAuth();
}
function navigate(path) {
  if (location.hash !== '#' + path) location.hash = path;
  else renderRoute();
}
/* Resolve a route to a view definition. Exact matches win; patterns such as
   '/site/:name' capture one path segment and decode it. */
function resolveView(path) {
  if (VIEWS[path]) return { def: VIEWS[path], params: {}, nav: VIEWS[path].nav || path };
  for (const key of Object.keys(VIEWS)) {
    if (!key.includes(':')) continue;
    const kparts = key.split('/');
    const pparts = path.split('/');
    if (kparts.length !== pparts.length) continue;
    const params = {};
    let ok = true;
    for (let i = 0; i < kparts.length; i++) {
      if (kparts[i].startsWith(':')) {
        let val = pparts[i];
        try { val = decodeURIComponent(val); } catch { /* keep raw */ }
        if (!val) { ok = false; break; }
        params[kparts[i].slice(1)] = val;
      } else if (kparts[i] !== pparts[i]) { ok = false; break; }
    }
    if (ok) {
      const def = VIEWS[key];
      return { def, params, nav: def.nav || key };
    }
  }
  return { def: VIEWS['/'], params: {}, nav: '/' };
}
function normalizePath(hash) {
  let p = String(hash || '').replace(/^#/, '') || '/';
  p = p.split('?')[0];
  if (p.length > 1) p = p.replace(/\/+$/, '') || '/';
  return p;
}

/* ---------- routing / health ---------- */
async function pollHealth() {
  try {
    state.health = await GET('/api/health');
    state.meta.version = state.health.version || state.meta.version;
    state.meta.hostname = state.health.hostname || state.meta.hostname;
    if (state.health.timezone) state.tz = state.health.timezone;
    if (state.health.server_timezone) state.serverTz = state.health.server_timezone;
  } catch { /* keep last known */ }
  renderHealthPills();
}
function renderHealthPills() {
  const el = $('#status-pills');
  if (!el) return;
  el.innerHTML = healthPillsHtml(state.health);
}

async function renderRoute() {
  const path = normalizePath(location.hash);
  state.route = path;
  const hiddenCaddy = state.health?.hosting && path === '/domains';
  const resolved = hiddenCaddy ? { def: VIEWS['/sites'], params: {}, nav: '/sites' } : resolveView(path);
  const def = resolved.def;
  const params = resolved.params;
  const activePath = hiddenCaddy ? '/sites' : (resolved.nav || (VIEWS[path] ? path : '/'));
  // update nav
  $$('[data-nav]').forEach((a) => a.classList.toggle('active', a.dataset.nav === activePath));
  document.title = `${def.title} · RSPanel`;
  $('#page-title').textContent = def.title;
  $('#page-sub').textContent = def.subtitle || '';
  closeSidebar();
  hideChartTip();
  runCleanups();
  const root = $('#view-root');
  if (!root) return;
  /* Each navigation starts a new render; a slower view from the previous
     route must not write into the new route's DOM or surface its error. */
  state.renderSeq = (state.renderSeq || 0) + 1;
  const seq = state.renderSeq;
  // Views render into root and may return a promise; show a spinner immediately.
  root.innerHTML = loadingBlock();
  try {
    // Wait one frame so the spinner paints before heavy work.
    await new Promise((r) => requestAnimationFrame(() => r()));
    if (seq !== state.renderSeq) return;
    const head = await def.render(root, params);
    if (head && typeof head === 'object') {
      if (head.title) { document.title = `${head.title} · RSPanel`; $('#page-title').textContent = head.title; }
      if (head.subtitle != null) $('#page-sub').textContent = head.subtitle;
    }
  } catch (ex) {
    if (seq !== state.renderSeq) return;
    if (ex.status === 401) { logout(); return; }
    root.innerHTML = errorBlock(ex.message || 'Failed to load this page.');
  }
  // Views can return an ActionResult {title, subtitle} to fine-tune the header.
}

window.addEventListener('hashchange', renderRoute);

setUnauthorizedHandler(() => {
  if (state.user) logout();
});

boot().catch(() => renderAuth());
