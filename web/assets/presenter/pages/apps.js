/* ============================================================
   RSPanel presenter: apps (Compose) controller.
   ============================================================ */

/* ---------- apps ---------- */
registerView('/apps', {
  title: 'Apps',
  subtitle: 'Docker Compose projects under the apps directory',
  async render(root) {
    root.innerHTML = appsPageHtml();

    let apps = [];

    const openEditor = async (name = null) => {
      let content = APP_COMPOSE_SKELETON;
      if (name) {
        try {
          const r = await GET(`/api/apps/${encodeURIComponent(name)}/compose`);
          content = r.content;
        } catch (e) { toast(e.message, 'error'); return; }
      }
      const modal = openModal({
        title: name ? `Edit ${name}` : 'New Compose app',
        icon: name ? 'edit' : 'plus',
        wide: true,
        body: appsEditorBodyHtml(name, content),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="app-save">${name ? 'Save' : 'Create app'}</button>`,
      });
      const err = $('#app-form-error', modal.el);
      const showErr = (m) => { err.hidden = !m; err.innerHTML = m ? `${icon('alert', 16)}<span>${esc(m)}</span>` : ''; };
      $('#app-save', modal.el).onclick = async () => {
        const compose = $('#app-compose', modal.el).value;
        try {
          if (name) {
            await PUT(`/api/apps/${encodeURIComponent(name)}`, { compose });
            toast('Compose file saved');
          } else {
            const n = $('#app-name', modal.el).value.trim();
            if (!n) throw new Error('Enter a name for the app.');
            await POST('/api/apps', { name: n, compose });
            toast('App created');
          }
          modal.close();
          await load();
        } catch (e) { showErr(e.message); }
      };
    };

    const render = () => {
      $('#apps-summary').textContent = appsSummaryText(apps);
      if (!apps.length) {
        $('#apps-list').innerHTML = appsEmptyHtml();
        const b = $('#empty-new');
        if (b) b.onclick = () => openEditor();
        return;
      }
      $('#apps-list').innerHTML = appsGridHtml(apps);

      $$('#apps-list [data-up], #apps-list [data-down]').forEach((b) => {
        b.onclick = async () => {
          const action = b.dataset.up ? 'up' : 'down';
          const name = b.dataset.up || b.dataset.down;
          b.disabled = true;
          const old = b.innerHTML;
          b.innerHTML = `<span class="spinner"></span> ${action === 'up' ? 'Starting…' : 'Stopping…'}`;
          try {
            const r = await POST(`/api/apps/${encodeURIComponent(name)}/action`, { action });
            toast(`docker compose ${action} finished${r.output ? ' · ' + r.output.trim().split('\n').slice(-1)[0] : ''}`);
          } catch (e) { toast(e.message, 'error', 8000); }
          if (b.isConnected) { b.disabled = false; b.innerHTML = old; }
        };
      });
      $$('#apps-list [data-logs]').forEach((b) => {
        b.onclick = async () => {
          const name = b.dataset.logs;
          const modal = openModal({
            title: `Compose logs · ${name}`, icon: 'terminal', wide: true,
            body: loadingBlock('Loading logs…'),
            foot: `<button class="btn" data-modal-close>Close</button>`,
          });
          try {
            const r = await POST(`/api/apps/${encodeURIComponent(name)}/action`, { action: 'logs' });
            const pre = document.createElement('pre');
            pre.className = 'logs';
            pre.textContent = r.output || 'No output.';
            modal.body.innerHTML = '';
            modal.body.appendChild(pre);
            pre.scrollTop = pre.scrollHeight;
          } catch (e) { modal.body.innerHTML = errorBlock(e.message); }
        };
      });
      $$('#apps-list [data-edit]').forEach((b) => { b.onclick = () => openEditor(b.dataset.edit); });
      $$('#apps-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          const ok = await confirmDialog({
            title: 'Delete app',
            message: `Stop and delete the project ${b.dataset.del} including its folder? Container volumes declared as named volumes are kept by Docker.`,
            confirmLabel: 'Delete app', danger: true,
          });
          if (!ok) return;
          try { await DEL(`/api/apps/${encodeURIComponent(b.dataset.del)}`); toast('App deleted'); await load(); }
          catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const load = async () => {
      const data = await GET('/api/apps');
      apps = data.apps || [];
      render();
    };

    $('#app-new').onclick = () => openEditor();
    await load();
  },
});
