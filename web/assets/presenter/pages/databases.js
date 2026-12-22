/* ============================================================
   RSPanel presenter: databases controller.
   ============================================================ */

/* ---------- databases ---------- */
registerView('/databases', {
  title: 'Databases',
  subtitle: 'MariaDB and PostgreSQL databases, users and backups',
  async render(root) {
    root.innerHTML = databasesPageHtml();

    let data = null;
    let backups = [];

    const render = () => {
      $('#db-summary').textContent = databasesSummaryText(data);
      $('#db-list').innerHTML = databasesListHtml(data);

      $$('#db-list [data-drop]').forEach((b) => {
        b.onclick = async () => {
          const area = b.closest('.db-section').querySelector('.group-label').textContent;
          if (!(await confirmDialog({ title: 'Drop database', message: `Permanently drop ${b.dataset.drop} from ${area}? All tables and data are deleted.`, confirmLabel: 'Drop database', danger: true }))) return;
          try {
            await DEL(`/api/databases/${b.dataset.engine === 'pg' ? 'postgres' : 'mysql'}/${encodeURIComponent(b.dataset.drop)}`);
            toast('Database dropped');
            await load();
          } catch (e) { toast(e.message, 'error'); }
        };
      });
      $$('#db-list [data-backup]').forEach((b) => {
        b.onclick = async () => {
          b.disabled = true;
          try {
            await POST(`/api/databases/${b.dataset.engine === 'pg' ? 'postgres' : 'mysql'}/${encodeURIComponent(b.dataset.backup)}/backup`, {});
            toast('Backup created');
            await load();
          } catch (e) { toast(e.message, 'error', 8000); b.disabled = false; }
        };
      });
    };

    const renderBackups = () => {
      $('#db-backups').innerHTML = databasesBackupsHtml(backups);
    };

    const createModal = (pgMode) => {
      const modal = openModal({
        title: pgMode ? 'Create PostgreSQL database' : 'Create MySQL database',
        icon: 'database',
        body: databasesCreateBodyHtml(pgMode),
        foot: `<button class="btn" data-close>Cancel</button><button class="btn primary" id="db-save">Create database</button>`,
      });
      $('#db-save').onclick = async () => {
        try {
          await POST(pgMode ? '/api/databases/postgres' : '/api/databases/mysql', {
            name: $('#db-name').value.trim(),
            user: $('#db-user').value.trim(),
            password: $('#db-pass').value,
          });
          modal.close();
          toast('Database created');
          await load();
        } catch (e) {
          const err = $('#db-form-error');
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        data = await GET('/api/databases');
        render();
        const b = await GET('/api/databases/backups');
        backups = b.backups || [];
        renderBackups();
      } catch (e) {
        $('#db-list').innerHTML = errorBlock(e.message);
        $('#db-backups').innerHTML = '';
      }
    };

    $('#db-add-mysql').onclick = () => createModal(false);
    $('#db-add-pg').onclick = () => createModal(true);
    await load();
  },
});
