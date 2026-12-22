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
  },
});
