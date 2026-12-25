/* ============================================================
   RSPanel presenter: accounts and panel backups controller.
   ============================================================ */

/* ---------- accounts ---------- */
registerView('/accounts', {
  title: 'Accounts',
  subtitle: 'Panel users and panel backups',
  async render(root) {
    root.innerHTML = accountsPageHtml();

    let users = [];
    let backups = [];

    const renderUsers = () => {
      $('#acc-summary').textContent = accountsSummaryText(users);
      if (!users.length) {
        $('#acc-list').innerHTML = accountsEmptyHtml();
        return;
      }
      $('#acc-list').innerHTML = accountsTableHtml(users);

      $$('#acc-list [data-acc-rename]').forEach((b) => {
        b.onclick = () => renameAccount(b.dataset.accRename);
      });
      $$('#acc-list [data-acc-pw]').forEach((b) => {
        b.onclick = () => resetPassword(b.dataset.accPw);
      });
      $$('#acc-list [data-acc-del]').forEach((b) => {
        b.onclick = async () => {
          const name = b.dataset.accDel;
          if (!(await confirmDialog({
            title: 'Delete account',
            message: `Delete the panel account ${name}? Its sessions are signed out immediately.`,
            confirmLabel: 'Delete account', danger: true,
          }))) return;
          try {
            await DEL(`/api/users/${encodeURIComponent(name)}`);
            toast(`Account ${name} deleted`);
            await loadUsers();
          } catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const renderBackups = () => {
      $('#pb-summary').textContent = panelBackupsSummaryText(backups);
      if (!backups.length) {
        $('#pb-list').innerHTML = panelBackupsEmptyHtml();
        return;
      }
      $('#pb-list').innerHTML = panelBackupsTableHtml(backups);
      $$('#pb-list [data-pb-restore]').forEach((b) => {
        b.onclick = async () => {
          const name = b.dataset.pbRestore;
          if (!(await confirmDialog({
            title: 'Restore panel database',
            message: `Replace the live panel database with the snapshot in ${name}?\n\nA safety copy of the current database is kept first. The panel restarts and you must sign in again.`,
            confirmLabel: 'Restore database', danger: true,
          }))) return;
          b.disabled = true;
          try {
            const r = await POST(`/api/backups/${encodeURIComponent(name)}/restore`, {});
            toast(`Database restored from ${r.restored}. Restarting the panel…`, 'ok', 8000);
            if (r.restart_required) {
              setTimeout(() => {
                toast('Reconnecting…', 'info');
              }, 300);
            }
          } catch (e) { toast(e.message, 'error', 9000); b.disabled = false; }
        };
      });
      $$('#pb-list [data-pb-del]').forEach((b) => {
        b.onclick = async () => {
          const name = b.dataset.pbDel;
          if (!(await confirmDialog({
            title: 'Delete backup',
            message: `Delete ${name}? This cannot be undone.`,
            confirmLabel: 'Delete backup', danger: true,
          }))) return;
          try {
            await DEL(`/api/backups/${encodeURIComponent(name)}`);
            toast('Backup deleted');
            await loadBackups();
          } catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const loadUsers = async () => {
      try {
        const r = await GET('/api/users');
        users = r.users || [];
        renderUsers();
      } catch (e) { $('#acc-list').innerHTML = errorBlock(e.message); }
    };

    const loadBackups = async () => {
      try {
        const r = await GET('/api/backups');
        backups = r.backups || [];
        renderBackups();
      } catch (e) { $('#pb-list').innerHTML = errorBlock(e.message); }
    };

    const createAccount = () => {
      const modal = openModal({
        title: 'Add panel account',
        icon: 'users',
        body: accountsCreateBodyHtml(),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="acc-create">Create account</button>`,
      });
      const err = $('#acc-error', modal.el);
      const showErr = (m) => { err.hidden = !m; err.innerHTML = m ? `${icon('alert', 16)}<span>${esc(m)}</span>` : ''; };
      $('#acc-create', modal.el).onclick = async () => {
        const username = $('#acc-username', modal.el).value.trim();
        const password = $('#acc-password', modal.el).value;
        const confirm = $('#acc-password2', modal.el).value;
        if (!username) { showErr('Enter a username.'); return; }
        if (password.length < 10) { showErr('Password must be at least 10 characters.'); return; }
        if (password !== confirm) { showErr('Passwords do not match.'); return; }
        try {
          await POST('/api/users', { username, password });
          modal.close();
          toast(`Account ${username} created`);
          await loadUsers();
        } catch (e) { showErr(e.message); }
      };
    };

    const renameAccount = (name) => {
      const modal = openModal({
        title: `Rename · ${name}`,
        icon: 'pencil',
        body: accountsRenameBodyHtml(name),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="acc-rename-save">Rename</button>`,
      });
      const err = $('#acc-rename-error', modal.el);
      $('#acc-rename-save', modal.el).onclick = async () => {
        const next = $('#acc-rename', modal.el).value.trim();
        err.hidden = true;
        try {
          await PUT(`/api/users/${encodeURIComponent(name)}`, { username: name, new_username: next });
          modal.close();
          toast('Account renamed');
          await loadUsers();
          if (name === state.user?.username) {
            state.user = await GET('/api/auth/me');
            toast('Your username changed; reloading', 'info');
            setTimeout(() => location.reload(), 1500);
          }
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const resetPassword = (name) => {
      const modal = openModal({
        title: `Reset password · ${name}`,
        icon: 'key',
        body: accountsPasswordBodyHtml(name),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="acc-pw-save">Reset password</button>`,
      });
      const err = $('#acc-pw-error', modal.el);
      $('#acc-pw-save', modal.el).onclick = async () => {
        const pw = $('#acc-new-pw', modal.el).value;
        err.hidden = true;
        if (pw.length < 10) { err.hidden = false; err.textContent = 'Password must be at least 10 characters.'; return; }
        try {
          await POST(`/api/users/${encodeURIComponent(name)}/password`, { password: pw });
          modal.close();
          toast(`Password reset for ${name}`);
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const createBackup = async () => {
      const btn = $('#pb-create');
      btn.disabled = true;
      const old = btn.innerHTML;
      btn.innerHTML = `<span class="spinner"></span> Creating…`;
      try {
        const r = await POST('/api/backups', { include_config: true });
        toast(`Backup created · ${r.name}`);
        await loadBackups();
      } catch (e) { toast(e.message, 'error', 8000); }
      btn.disabled = false;
      btn.innerHTML = old;
    };

    $('#acc-add').onclick = createAccount;
    $('#acc-refresh').onclick = () => loadUsers();
    $('#pb-create').onclick = createBackup;
    $('#pb-refresh').onclick = () => loadBackups();

    await Promise.all([loadUsers(), loadBackups()]);
  },
});
