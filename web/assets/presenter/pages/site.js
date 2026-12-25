/* ============================================================
   RSPanel presenter: per-site settings page (/site/:name).
   Availability (active / maintenance / suspended), hostnames, config
   for managed sites, and deletion.
   ============================================================ */

/* ---------- site settings ---------- */
registerView('/site/:name', {
  title: 'Website',
  subtitle: '',
  nav: '/sites',
  async render(root, params) {
    const name = params?.name || '';
    root.innerHTML = siteSettingsPageHtml();

    let data = null;

    const showLogs = async () => {
      const modal = openModal({
        title: `Logs · ${name}`,
        icon: 'file',
        wide: true,
        body: siteLogsBodyHtml(name),
        foot: `<button class="btn" data-close>Close</button>`,
      });
      const loadLog = async (kind) => {
        const box = document.getElementById('log-body');
        if (!box) return;
        box.innerHTML = loadingBlock();
        try {
          const r = await GET(`/api/sites/logs/${encodeURIComponent(name)}?tail=300${kind === 'error' ? '&error=true' : ''}`);
          box.innerHTML = siteLogLinesHtml(r.lines, r.size, r.file);
        } catch (e) { box.innerHTML = errorBlock(e.message); }
      };
      modal.el.querySelectorAll('#log-seg button').forEach((b) => {
        b.onclick = () => {
          modal.el.querySelectorAll('#log-seg button').forEach((x) => x.classList.toggle('active', x === b));
          loadLog(b.dataset.kind);
        };
      });
      loadLog('access');
    };

    const header = () => {
      const s = data.site;
      const state = s.state === 'active' ? 'active' : s.state;
      document.title = `${s.name} · RSPanel`;
      $('#page-title').textContent = s.name;
      $('#page-sub').textContent = `${siteFacts(s)} · ${state}`;
    };

    const bindState = () => {
      let chosen = data.site.state;
      const seg = $('#ss-state-seg');
      const fields = $('#ss-maintenance-fields');
      seg.querySelectorAll('button').forEach((b) => {
        b.onclick = () => {
          chosen = b.dataset.state;
          seg.querySelectorAll('button').forEach((x) => x.classList.toggle('active', x === b));
          fields.hidden = chosen !== 'maintenance';
        };
      });
      $('#ss-state-apply').onclick = async () => {
        const err = $('#ss-state-error');
        err.hidden = true;
        const msg = $('#ss-message').value.trim();
        const msgChanged = chosen === 'maintenance' && msg !== (data.site.maintenance_message || '');
        if (chosen === data.site.state && !msgChanged) {
          toast('Nothing changed');
          return;
        }
        if (chosen !== data.site.state && chosen !== 'active') {
          const label = chosen === 'maintenance' ? 'Put in maintenance mode' : 'Suspend';
          const ok = await confirmDialog({
            title: `${label} ${data.site.name}?`,
            message: chosen === 'maintenance'
              ? 'Visitors will get a 503 maintenance page until you switch it back to Active. SSL and the site configuration are preserved.'
              : 'Visitors will get a 503 “site suspended” page until you switch it back to Active. SSL and the site configuration are preserved.',
            confirmLabel: label,
          });
          if (!ok) return;
        }
        const btn = $('#ss-state-apply');
        btn.disabled = true;
        try {
          const r = await PUT(`/api/sites/${encodeURIComponent(name)}/state`, { state: chosen, message: chosen === 'maintenance' ? msg : '' });
          data.site = r.site;
          data.status = r.status;
          toast(chosen === 'active' ? 'Website is active again' : `Website switched to ${chosen}`);
          await load();
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
          btn.disabled = false;
        }
      };
    };

    const bindAliases = () => {
      $('#ss-alias-form').onsubmit = async (e) => {
        e.preventDefault();
        const err = $('#ss-alias-error');
        err.hidden = true;
        const aliases = $('#ss-aliases').value.split(',').map((x) => x.trim()).filter(Boolean);
        try {
          const r = await PUT(`/api/sites/${encodeURIComponent(name)}/aliases`, { aliases });
          data.site = r.site;
          toast('Hostnames saved');
          await load();
        } catch (ex) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(ex.message)}</span>`;
        }
      };
    };

    const bindConfig = () => {
      const save = $('#ss-config-save');
      if (!save) return;
      const syncKind = () => {
        const kind = $('#site-kind').value;
        $('#site-proxy-wrap').hidden = kind !== 'proxy';
        $('#site-php-wrap').hidden = kind !== 'php';
        $('#site-redirect-wrap').hidden = kind !== 'redirect';
      };
      $('#site-kind').onchange = syncKind;
      syncKind();
      save.onclick = async () => {
        const err = $('#site-form-error');
        err.hidden = true;
        const s = data.site;
        const payload = {
          name: s.name,
          root: $('#site-root').value.trim(),
          kind: $('#site-kind').value,
          proxy_target: $('#site-proxy').value.trim(),
          php_version: $('#site-php').value.trim(),
          redirect_url: $('#site-redirect').value.trim(),
          ssl: $('#site-ssl').checked,
          ssl_mode: $('#site-ssl').checked ? (s.ssl_mode || 'acme') : 'none',
          aliases: s.aliases || [],
          extra: $('#site-extra').value,
        };
        try {
          const r = await PUT(`/api/sites/${encodeURIComponent(s.name)}`, payload);
          data.site = r.site;
          data.status = r.status;
          toast('Website configuration saved');
          await load();
        } catch (ex) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(ex.message)}</span>`;
        }
      };
    };

    const bindDanger = () => {
      $('#ss-delete').onclick = async () => {
        const delFiles = $('#ss-delete-files').checked;
        const ok = await confirmDialog({
          title: `Delete ${data.site.name}?`,
          message: `Remove the Nginx vhost and the panel entry for ${data.site.name}?${delFiles ? ' The document root will be deleted too — this cannot be undone.' : ' Its files are kept.'} A copy of the vhost is saved in the panel's data directory first.`,
          confirmLabel: delFiles ? 'Delete website and files' : 'Delete website',
          danger: true,
        });
        if (!ok) return;
        try {
          await DEL(`/api/sites/${encodeURIComponent(data.site.name)}?delete_files=${delFiles}`);
          toast('Website deleted', 'ok', 5000);
          location.hash = '#/sites';
        } catch (e) { toast(e.message, 'error'); }
      };
    };

    const load = async () => {
      try {
        data = await GET(`/api/sites/${encodeURIComponent(name)}`);
        header();
        $('#ss-body').innerHTML = ssStatusHtml(data) + ssStateHtml(data.site) + ssAliasesHtml(data.site) + ssConfigHtml(data.site) + ssDangerHtml(data.site, data);
        bindState();
        bindAliases();
        bindConfig();
        bindDanger();
      } catch (e) {
        $('#ss-body').innerHTML = errorBlock(e.message);
      }
    };

    const showVhost = async () => {
      let content = '';
      try {
        const r = await GET(`/api/sites/${encodeURIComponent(name)}/vhost`);
        content = r.content || '';
      } catch (e) {
        toast(e.message, 'error');
        return;
      }
      openModal({
        title: `Nginx configuration · ${name}`,
        icon: 'code',
        wide: true,
        body: `<div class="sub" style="margin-bottom:10px">Read-only copy of the vhost file. ${data.site.managed ? 'This site is managed by RSPanel and the file is regenerated when settings change.' : 'This site was imported; RSPanel does not rewrite its custom directives.'}</div><pre class="log-pre">${esc(content)}</pre>`,
        foot: `<button class="btn" data-modal-close>Close</button>`,
      });
    };

    $('#ss-reload').onclick = load;
    $('#ss-vhost').onclick = showVhost;
    $('#ss-logs').onclick = showLogs;
    await load();
  },
});
