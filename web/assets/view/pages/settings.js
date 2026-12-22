/* ============================================================
   RSPanel view: settings page templates.
   ============================================================ */

/* ---------- settings ---------- */
function settingsPageHtml(me) {
  return `
      <div class="settings-grid">
        <div class="settings-col">
        <div class="card">
          <div class="card-head"><h2>Appearance</h2><div class="sub">Applies to this browser only</div></div>
          <div class="card-pad">
            <div class="setting-row">
              <div>
                <div style="font-weight:550;font-size:13px">Theme</div>
                <div class="sub">Choose a light or dark interface, or follow your system setting.</div>
              </div>
              <div class="segmented" role="group" aria-label="Theme">
                <button data-theme-seg="light" title="Light mode" aria-label="Light mode">${icon('sun', 15)} Light</button>
                <button data-theme-seg="auto" title="Follow system" aria-label="Follow system">${icon('monitor', 15)} Auto</button>
                <button data-theme-seg="dark" title="Dark mode" aria-label="Dark mode">${icon('moon', 15)} Dark</button>
              </div>
            </div>
          </div>
        </div>

        <div class="card">
          <div class="card-head"><h2>Server</h2></div>
          <div class="card-pad" id="server-box"></div>
        </div>
        </div>
        <div class="settings-col">
        <div class="card">
          <div class="card-head"><h2>Account</h2><div class="sub">Signed in as <b>${esc(me.username)}</b></div></div>
          <div class="card-pad">
            <div class="form-error" id="pw-error" hidden></div>
            <form id="pw-form" class="form-stack" novalidate>
              <div class="field"><label for="pw-current">Current password</label><input class="input" id="pw-current" type="password" autocomplete="current-password" required></div>
              <div class="field"><label for="pw-new">New password</label><input class="input" id="pw-new" type="password" autocomplete="new-password" minlength="10" required><span class="hint">At least 10 characters.</span></div>
              <div class="field"><label for="pw-confirm">Confirm new password</label><input class="input" id="pw-confirm" type="password" autocomplete="new-password" minlength="10" required></div>
              <button class="btn primary" type="submit">${icon('key', 16)} Change password</button>
            </form>
          </div>
        </div>

        <div class="card">
          <div class="card-head">
            <h2>Two-factor authentication</h2>
            ${me.totp_enabled ? badge('Enabled', 'green') : badge('Not enabled')}
          </div>
          <div class="card-pad" id="totp-box"></div>
        </div>
        </div>
      </div>`;
}

function settingsTotpEnabledHtml() {
  return `
          <p class="sub" style="margin:0 0 14px">Two-factor authentication is protecting this account. You will be asked for a code at sign-in.</p>
          <div class="form-error" id="totp-error" hidden></div>
          <form id="totp-off-form" class="form-stack" novalidate>
            <div class="field"><label for="totp-off-password">Password</label><input class="input" id="totp-off-password" type="password" autocomplete="current-password" required></div>
            <div class="field"><label for="totp-off-code">Authenticator code</label><input class="input" id="totp-off-code" inputmode="numeric" maxlength="6" placeholder="6-digit code" autocomplete="one-time-code" style="letter-spacing:.35em;font-family:var(--mono)"></div>
            <button class="btn danger" type="submit">${icon('shield', 16)} Disable two-factor authentication</button>
          </form>`;
}

function settingsTotpDisabledHtml() {
  return `
          <p class="sub" style="margin:0 0 14px">Add a second factor: a code from your authenticator app in addition to your password.</p>
          <button class="btn primary" id="totp-start">${icon('shield', 16)} Set up two-factor authentication</button>`;
}

function settingsTotpSetupBodyHtml(r) {
  return `
                <div style="display:flex;gap:20px;flex-wrap:wrap;align-items:flex-start">
                  <div style="text-align:center">
                    <div class="qr">${r.qr_svg}</div>
                    <div class="sub" style="margin-top:8px">Scan with your authenticator app</div>
                  </div>
                  <div style="flex:1;min-width:220px">
                    <p class="sub" style="margin:0 0 8px">Or enter this setup key manually:</p>
                    <div class="mono" style="word-break:break-all;background:var(--surface-2);border:1px solid var(--border);border-radius:10px;padding:10px 12px">${esc(r.secret)}</div>
                    <div class="field" style="margin-top:16px">
                      <label for="totp-code">6-digit code</label>
                      <input class="input" id="totp-code" inputmode="numeric" maxlength="6" placeholder="000000" autocomplete="one-time-code" style="letter-spacing:.35em;font-family:var(--mono);font-size:16px">
                    </div>
                    <div class="form-error" id="totp-enable-error" hidden style="margin-top:12px"></div>
                  </div>
                </div>`;
}

function settingsServerHtml(h) {
  return `
        <div class="kv"><span>Hostname</span><b>${esc(h.hostname || '—')}</b></div>
        <div class="kv"><span>Panel version</span><b>RSPanel v${esc(h.version || '—')}</b></div>
        <div class="kv"><span>Docker</span><b>${h.docker ? badge('Available', 'green') : badge('Unavailable', 'red')}</b></div>
        ${h.hosting
          ? `<div class="kv"><span>Web server</span><b>${h.nginx?.running ? badge('Nginx running', 'green') : badge('Nginx stopped', 'red')}</b></div>
             <div class="kv"><span>Entrance</span><b>${h.entrance ? badge('Secret path only', 'green') : badge('Open root')}</b></div>`
          : `<div class="kv"><span>Caddy</span><b>${h.caddy?.running ? badge('Running', 'green') : h.caddy?.installed ? badge('Stopped', 'amber') : badge('Not installed', 'red')}</b></div>
             <div class="kv"><span>Caddy version</span><b class="mono">${esc(h.caddy?.version || '—')}</b></div>`}`;
}
