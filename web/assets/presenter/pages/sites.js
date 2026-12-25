/* ============================================================
   RSPanel presenter: websites controller.
   ============================================================ */

/* ---------- websites ---------- */
registerView('/sites', {
  title: 'Websites',
  subtitle: 'Nginx virtual hosts, PHP and reverse proxies',
  async render(root) {
    root.innerHTML = sitesPageHtml();

    let sites = [];
    let filter = '';

    const render = () => {
      const q = filter.trim().toLowerCase();
      const list = q ? sites.filter((s) => s.name.includes(q) || (s.aliases || []).some((a) => a.includes(q))) : sites;
      $('#site-summary').textContent = sitesSummaryText(sites);
      if (!sites.length) {
        $('#site-list').innerHTML = sitesEmptyHtml();
        return;
      }
      if (!list.length) {
        $('#site-list').innerHTML = sitesNoMatchHtml(q);
        return;
      }
      $('#site-list').innerHTML = sitesTableHtml(list);

      $$('#site-list [data-logs]').forEach((b) => { b.onclick = () => showSiteLogs(b.dataset.logs); });
      $$('#site-list [data-settings]').forEach((b) => { b.onclick = () => { location.hash = '#/site/' + encodeURIComponent(b.dataset.settings); }; });
      $$('#site-list [data-toggle]').forEach((b) => {
        b.onclick = async () => {
          const name = b.dataset.toggle;
          const paused = b.dataset.paused === '1';
          const next = paused ? 'active' : 'suspended';
          if (!paused && !(await confirmDialog({ title: `Pause ${name}?`, message: 'Visitors will get a 503 “site suspended” page until you serve it again. Its configuration and certificate are kept.', confirmLabel: 'Pause website' }))) return;
          b.disabled = true;
          try {
            await PUT(`/api/sites/${encodeURIComponent(name)}/state`, { state: next, message: '' });
            toast(next === 'active' ? `${name} is serving again` : `${name} paused`);
            await load();
          } catch (e) { toast(e.message, 'error'); b.disabled = false; }
        };
      });
    };

    const showSiteLogs = async (name) => {
      const modal = openModal({
        title: `Logs · ${name}`,
        icon: 'file',
        wide: true,
        body: siteLogsBodyHtml(name),
        foot: `<button class="btn" data-close>Close</button>`,
      });
      const loadLog = async (kind) => {
        const box = document.getElementById(`log-body`);
        if (!box) return;
        box.innerHTML = loadingBlock();
        try {
          const r = await GET(`/api/sites/logs/${encodeURIComponent(name)}?tail=300${kind === 'error' ? '&error=true' : ''}`);
          box.innerHTML = siteLogLinesHtml(r.lines, r.size, r.file);
        } catch (e) { box.innerHTML = errorBlock(e.message); }
      };
      document.querySelectorAll('#log-seg button').forEach((b) => {
        b.onclick = () => {
          document.querySelectorAll('#log-seg button').forEach((x) => x.classList.toggle('active', x === b));
          loadLog(b.dataset.kind);
        };
      });
      loadLog('access');
    };

    const siteForm = (site) => {
      const isNew = !site;
      const s = site || { name: '', root: '', kind: 'static', proxy_target: '', php_version: '', redirect_url: '', ssl: true, ssl_mode: 'acme', aliases: [], extra: '' };
      const modal = openModal({
        title: isNew ? 'Add website' : `Edit ${s.name}`,
        icon: 'server',
        wide: true,
        body: siteFormBodyHtml(s, isNew),
        foot: `<button class="btn" data-close>Cancel</button>
               <button class="btn primary" id="site-save">${isNew ? 'Create website' : 'Save changes'}</button>`,
      });

      const syncKind = () => {
        const kind = $('#site-kind').value;
        $('#site-proxy-wrap').hidden = kind !== 'proxy';
        $('#site-php-wrap').hidden = kind !== 'php';
        $('#site-redirect-wrap').hidden = kind !== 'redirect';
      };
      $('#site-kind').onchange = syncKind;
      syncKind();

      $('#site-save').onclick = async () => {
        const err = $('#site-form-error');
        err.hidden = true;
        const payload = {
          name: (isNew ? $('#site-domain').value : s.name).trim(),
          root: $('#site-root').value.trim(),
          kind: $('#site-kind').value,
          proxy_target: $('#site-proxy').value.trim(),
          php_version: $('#site-php').value.trim(),
          redirect_url: $('#site-redirect').value.trim(),
          ssl: $('#site-ssl').checked,
          ssl_mode: $('#site-ssl').checked ? (isNew ? 'acme' : (s.ssl_mode || 'acme')) : 'none',
          aliases: $('#site-aliases').value.split(',').map((x) => x.trim()).filter(Boolean),
          extra: $('#site-extra').value,
        };
        try {
          if (isNew) await POST('/api/sites', payload);
          else await PUT(`/api/sites/${encodeURIComponent(s.name)}`, payload);
          modal.close();
          toast(isNew ? 'Website created. Issue its certificate from SSL Certificates.' : 'Website updated');
          await load();
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        const r = await GET('/api/sites');
        sites = r.sites || [];
        render();
      } catch (e) {
        $('#site-list').innerHTML = errorBlock(e.message);
        $('#site-summary').textContent = 'Failed to load websites';
      }
    };

    $('#site-search').oninput = (e) => { filter = e.target.value; render(); };
    $('#site-add').onclick = () => siteForm(null);
    $('#site-nginx').onclick = async () => {
      const btn = $('#site-nginx');
      btn.disabled = true;
      try { const r = await GET('/api/nginx/status'); toast(r.test_ok ? 'Nginx configuration is valid' : `Nginx test failed: ${r.test_output}`, r.test_ok ? 'ok' : 'error', 6000); }
      catch (e) { toast(e.message, 'error'); }
      btn.disabled = false;
    };
    await load();
  },
});
