/* ============================================================
   RSPanel presenter: settings controller.
   ============================================================ */

/* ---------- settings ---------- */
registerView('/settings', {
  title: 'Settings',
  subtitle: 'Account security and appearance',
  async render(root) {
    const me = await GET('/api/auth/me');
    const pref = getThemePref();
    root.innerHTML = settingsPageHtml(me);

    // Theme segmented control
    $$('[data-theme-seg]').forEach((b) => {
      b.onclick = () => setTheme(b.dataset.themeSeg);
    });
    updateThemeControls(pref);

    // Password
    const pwErr = (m) => {
      const el = $('#pw-error');
      el.hidden = !m;
      el.innerHTML = m ? `${icon('alert', 16)}<span>${esc(m)}</span>` : '';
    };
    $('#pw-form').onsubmit = async (e) => {
      e.preventDefault();
      pwErr('');
      const current = $('#pw-current').value;
      const next = $('#pw-new').value;
      const confirm = $('#pw-confirm').value;
      if (next.length < 10) { pwErr('New password must be at least 10 characters.'); return; }
      if (next !== confirm) { pwErr('The new passwords do not match.'); return; }
      const btn = $('button[type=submit]', e.target);
      btn.disabled = true;
      btn.innerHTML = `<span class="spinner"></span> Saving…`;
      try {
        await POST('/api/auth/password', { current, new: next });
        toast('Password changed');
        e.target.reset();
      } catch (ex) { pwErr(ex.message); }
      btn.disabled = false;
      btn.innerHTML = `${icon('key', 16)} Change password`;
    };

    // TOTP
    const renderTotp = (enabled) => {
      const box = $('#totp-box');
      if (enabled) {
        box.innerHTML = settingsTotpEnabledHtml();
        $('#totp-off-form').onsubmit = async (e) => {
          e.preventDefault();
          const err = $('#totp-error');
          err.hidden = true;
          try {
            await POST('/api/auth/totp/disable', { password: $('#totp-off-password').value, code: $('#totp-off-code').value });
            toast('Two-factor authentication disabled');
            me.totp_enabled = false;
            const card = box.closest('.card');
            const head = $('.card-head', card);
            const b = head.querySelector('.badge');
            if (b) { b.className = 'badge'; b.textContent = 'Not enabled'; }
            renderTotp(false);
          } catch (ex) {
            err.hidden = false;
            err.innerHTML = `${icon('alert', 16)}<span>${esc(ex.message)}</span>`;
          }
        };
      } else {
        box.innerHTML = settingsTotpDisabledHtml();
        $('#totp-start').onclick = async () => {
          try {
            const r = await POST('/api/auth/totp/setup');
            const modal = openModal({
              title: 'Set up two-factor authentication',
              icon: 'shield',
              body: settingsTotpSetupBodyHtml(r),
              foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="totp-enable">Enable</button>`,
            });
            const btn = $('#totp-enable', modal.el);
            btn.onclick = async () => {
              const err = $('#totp-enable-error', modal.el);
              err.hidden = true;
              btn.disabled = true;
              btn.innerHTML = `<span class="spinner"></span> Verifying…`;
              try {
                await POST('/api/auth/totp/enable', { code: $('#totp-code', modal.el).value });
                toast('Two-factor authentication enabled');
                modal.close();
                me.totp_enabled = true;
                const head = box.closest('.card').querySelector('.card-head');
                const b = head.querySelector('.badge');
                if (b) { b.className = 'badge green'; b.textContent = 'Enabled'; }
                renderTotp(true);
              } catch (ex) {
                err.hidden = false;
                err.innerHTML = `${icon('alert', 16)}<span>${esc(ex.message)}</span>`;
                btn.disabled = false;
                btn.textContent = 'Enable';
              }
            };
          } catch (e) { toast(e.message, 'error'); }
        };
      }
    };
    renderTotp(me.totp_enabled);

    // Server info
    try {
      const h = state.health || await GET('/api/health');
      $('#server-box').innerHTML = settingsServerHtml(h);
    } catch { /* ignore */ }

    // Time zone
    const loadTimezone = async () => {
      try {
        const [prefs, tz] = await Promise.all([GET('/api/prefs'), GET('/api/timezones')]);
        $('#tz-state').textContent = prefs.timezone;
        $('#tz-box').innerHTML = settingsTimezoneHtml(prefs, tz.zones || []);
        $('#tz-server-note').textContent = prefs.server_timezone && prefs.server_timezone !== prefs.timezone
          ? `The host clock is on ${prefs.server_timezone}; the panel displays dates in ${prefs.timezone}.`
          : '';
        const tick = setInterval(() => {
          const el = $('#tz-now');
          if (!el) { clearInterval(tick); return; }
          el.textContent = fmtTime(Date.now());
        }, 1000);
        registerCleanup(() => clearInterval(tick));
        $('#tz-save').onclick = async () => {
          const err = $('#tz-error');
          err.hidden = true;
          const next = $('#tz-select').value;
          try {
            const r = await PUT('/api/prefs', { timezone: next });
            state.tz = r.timezone;
            await pollHealth();
            toast(`Time zone set to ${r.timezone}`);
            await loadTimezone();
            renderRoute();
          } catch (e) {
            err.hidden = false;
            err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
          }
        };
      } catch (e) {
        $('#tz-box').innerHTML = errorBlock(e.message);
      }
    };
    await loadTimezone();

    // Secret entrance
    const loadEntrance = async () => {
      try {
        const info = await GET('/api/entrance');
        $('#ent-state').innerHTML = info.entrance ? badge('Secret path only', 'green') : badge('Open root', 'amber');
        $('#ent-box').innerHTML = settingsEntranceHtml(info);
        $('#ent-rotate').onclick = async () => {
          const path = $('#ent-path').value.trim();
          const err = $('#ent-error');
          err.hidden = true;
          if (!path && !(await confirmDialog({
            title: 'Generate a new entrance',
            message: 'Generate a random entrance path? The panel will restart and the old URL will stop working.',
            confirmLabel: 'Generate', danger: true,
          }))) return;
          if (path && !(await confirmDialog({
            title: 'Change the entrance',
            message: `Use ${path} as the new entrance path? The panel will restart and the old URL will stop working.`,
            confirmLabel: 'Change entrance', danger: true,
          }))) return;
          try {
            const r = await POST('/api/entrance/rotate', path ? { path } : { generate: true });
            $('#ent-box').innerHTML = `<div class="sub">Entrance changed. Sign in again at:</div>
              <div class="mono" style="margin-top:8px;overflow-wrap:anywhere"><a href="${esc(r.url)}" target="_blank" rel="noopener">${esc(r.url)}</a></div>`;
            $('#ent-state').innerHTML = badge('Restarted', 'green');
            toast('Entrance changed; sign in again at the new URL', 'ok', 9000);
          } catch (e) {
            err.hidden = false;
            err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
          }
        };
      } catch { /* leave the card empty */ }
    };
    await loadEntrance();
  },
});
