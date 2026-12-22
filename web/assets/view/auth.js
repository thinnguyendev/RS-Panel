/* ============================================================
   RSPanel view: auth / bootstrap layouts, brand mark and health
   pill markup (pure templates).
   ============================================================ */

/* ---------- auth / bootstrap ---------- */
function authLayout({ mode = 'login', hostname = '', version = '' } = {}) {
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
      <div class="auth-aside-foot">${esc(hostname || '')}${version ? ` · RSPanel v${esc(version)}` : ''}</div>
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

function authErrorHtml(msg) {
  return msg ? `${icon('alert', 16)}<span>${esc(msg)}</span>` : '';
}

/* ---------- health pills ---------- */
function healthPillsHtml(h) {
  if (!h) return '';
  const dockerPill = statusPill('Docker', !!h.docker, h.docker ? 'Docker daemon reachable' : 'Docker daemon unreachable');
  const webPill = h.hosting
    ? statusPill('Nginx', !!(h.nginx && h.nginx.running), h.nginx?.running ? 'Nginx is running' : 'Nginx is not running')
    : (() => {
        const ok = !!(h.caddy && h.caddy.running);
        const title = h.caddy?.running ? 'Caddy is running' : (h.caddy?.installed ? 'Caddy is installed but not reachable' : 'Caddy is not installed');
        return statusPill('Caddy', ok, title);
      })();
  const lockedPill = h.entrance ? statusPill('Secret path', true, 'Only the configured secret entrance serves this panel') : '';
  return dockerPill + webPill + lockedPill;
}
