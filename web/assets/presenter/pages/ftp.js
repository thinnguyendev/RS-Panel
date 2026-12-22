/* ============================================================
   RSPanel presenter: FTP accounts controller.
   ============================================================ */

/* ---------- FTP ---------- */
registerView('/ftp', {
  title: 'FTP Accounts',
  subtitle: 'Pure-FTPd virtual accounts',
  async render(root) {
    root.innerHTML = ftpPageHtml();

    let accounts = [];

    const render = () => {
      $('#ftp-summary').textContent = ftpSummaryText(accounts);
      if (!accounts.length) {
        $('#ftp-list').innerHTML = ftpEmptyHtml();
        return;
      }
      $('#ftp-list').innerHTML = ftpTableHtml(accounts);
      $$('#ftp-list [data-pw]').forEach((b) => {
        b.onclick = async () => {
          const login = b.dataset.pw;
          const pw = window.prompt(`New password for ${login} (at least 8 characters)`);
          if (!pw) return;
          try { await POST(`/api/ftp/${encodeURIComponent(login)}/password`, { password: pw }); toast('Password updated'); }
          catch (e) { toast(e.message, 'error'); }
        };
      });
      $$('#ftp-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          if (!(await confirmDialog({ title: 'Delete FTP account', message: `Delete FTP login ${b.dataset.del}? Files are kept.`, confirmLabel: 'Delete account', danger: true }))) return;
          try { await DEL(`/api/ftp/${encodeURIComponent(b.dataset.del)}`); toast('FTP account deleted'); await load(); }
          catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const addModal = () => {
      const modal = openModal({
        title: 'Add FTP account',
        icon: 'folder',
        body: ftpAddBodyHtml(),
        foot: `<button class="btn" data-close>Cancel</button><button class="btn primary" id="ftp-save">Create account</button>`,
      });
      $('#ftp-save').onclick = async () => {
        try {
          await POST('/api/ftp', { login: $('#ftp-login').value.trim(), password: $('#ftp-pass').value, home: $('#ftp-home').value.trim() });
          modal.close();
          toast('FTP account created');
          await load();
        } catch (e) {
          const err = $('#ftp-form-error');
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        const r = await GET('/api/ftp');
        accounts = r.accounts || [];
        render();
      } catch (e) { $('#ftp-list').innerHTML = errorBlock(e.message); }
    };

    $('#ftp-add').onclick = addModal;
    await load();
  },
});
