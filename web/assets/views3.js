/* ============================================================
   RSPanel hosting views: websites, SSL, services, databases,
   cron, firewall and FTP — the aaPanel features, rebuilt.
   ============================================================ */

/* ---------- helpers ---------- */
function hostBadge(text, tone = '') { return badge(text, tone); }

function certTone(days) {
  if (days == null) return '';
  if (days <= 7) return 'red';
  if (days <= 21) return 'amber';
  return 'green';
}

function siteTypeBadge(s) {
  const kind = s.kind || 'static';
  const map = { static: 'Static', php: 'PHP', proxy: 'Proxy', redirect: 'Redirect' };
  return badge(map[kind] || kind);
}

function sslBadge(site) {
  const c = site.status?.cert;
  if (!site.ssl) return badge('HTTP only');
  if (!c) return badge('No certificate', 'red');
  if (c.days_left <= 0) return badge('Expired', 'red');
  return badge(`HTTPS · ${c.days_left}d`, certTone(c.days_left));
}

function rootExistsBadge(site) {
  return site.root_exists ? '' : badge('Root missing', 'amber');
}

/* ---------- websites ---------- */
registerView('/sites', {
  title: 'Websites',
  subtitle: 'Nginx virtual hosts, PHP and reverse proxies',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>Websites</h3><div class="sub" id="site-summary">Loading…</div></div>
          <div class="toolbar">
            <div class="search">
              <span class="search-icon">${icon('search', 15)}</span>
              <input class="input" id="site-search" placeholder="Search sites…" autocomplete="off">
            </div>
            <button class="btn sm" id="site-nginx" title="Test the Nginx configuration">${icon('shield', 15)} Nginx test</button>
            <button class="btn sm primary" id="site-add">${icon('plus', 15)} Add site</button>
          </div>
        </div>
        <div id="site-list">${loadingBlock()}</div>
      </div>`;

    let sites = [];
    let filter = '';

    const render = () => {
      const q = filter.trim().toLowerCase();
      const list = q ? sites.filter((s) => s.name.includes(q) || (s.aliases || []).some((a) => a.includes(q))) : sites;
      const https = sites.filter((s) => s.ssl).length;
      const expiring = sites.filter((s) => s.status?.cert && s.status.cert.days_left <= 21).length;
      $('#site-summary').textContent = sites.length
        ? `${sites.length} website${sites.length === 1 ? '' : 's'} · ${https} HTTPS${expiring ? ` · ${expiring} certificate${expiring === 1 ? '' : 's'} expiring` : ''}`
        : 'No websites found';
      if (!sites.length) {
        $('#site-list').innerHTML = emptyState('server', 'No websites yet', 'Add a website to serve a folder, a PHP application or a proxy to an app running on this server.');
        return;
      }
      if (!list.length) {
        $('#site-list').innerHTML = emptyState('search', 'No matches', `Nothing matches “${q}”.`);
        return;
      }
      $('#site-list').innerHTML = `
        <div class="table-wrap">
        <table class="data">
          <thead><tr><th>Website</th><th>Type</th><th>Document root</th><th>HTTPS</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>
          ${list.map((s) => `
            <tr>
              <td>
                <div class="cell-title">${esc(s.name)} ${s.managed ? badge('Managed', 'green') : badge('Imported', 'amber')}</div>
                <div class="cell-sub">${s.aliases?.length ? `Aliases: ${esc(s.aliases.join(', '))}` : 'No aliases'}${s.php_version && s.kind === 'php' ? ` · PHP ${esc(s.php_version)}` : ''}</div>
              </td>
              <td>${siteTypeBadge(s)} ${rootExistsBadge(s)}</td>
              <td class="mono">${esc(s.root)}</td>
              <td>${sslBadge(s)}</td>
              <td>
                <div class="row-actions">
                  <button class="btn sm" data-logs="${esc(s.name)}" title="View access logs">${icon('file', 14)} Logs</button>
                  ${s.managed ? `<button class="btn sm" data-edit="${esc(s.name)}" title="Edit website">${icon('edit', 14)}</button>
                  <button class="btn sm danger" data-del="${esc(s.name)}" title="Delete website">${icon('trash', 14)}</button>` : ''}
                </div>
              </td>
            </tr>`).join('')}
          </tbody>
        </table>
        </div>`;

      $$('#site-list [data-logs]').forEach((b) => { b.onclick = () => showSiteLogs(b.dataset.logs); });
      $$('#site-list [data-edit]').forEach((b) => { b.onclick = () => siteForm(sites.find((x) => x.name === b.dataset.edit)); });
      $$('#site-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          const name = b.dataset.del;
          if (!(await confirmDialog({ title: 'Delete website', message: `Delete ${name} from RSPanel and remove its Nginx vhost? Files are kept unless you tick the box in the dialog that follows.`, confirmLabel: 'Continue', danger: true }))) return;
          const deleteFiles = await confirmDialog({ title: 'Delete files too?', message: `Also delete the document root of ${name}? This cannot be undone.`, confirmLabel: 'Delete files', danger: true });
          try {
            await DEL(`/api/sites/${encodeURIComponent(name)}?delete_files=${deleteFiles}`);
            toast('Website deleted');
            await load();
          } catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const showSiteLogs = async (name) => {
      const modal = openModal({
        title: `Logs · ${name}`,
        icon: 'file',
        wide: true,
        body: `<div class="segmented" id="log-seg" style="margin-bottom:12px">
            <button class="active" data-kind="access">Access log</button>
            <button data-kind="error">Error log</button>
          </div>
          <div id="log-body">${loadingBlock()}</div>`,
        foot: `<button class="btn" data-close>Close</button>`,
      });
      const pid = modal.id;
      const loadLog = async (kind) => {
        const box = document.getElementById(`log-body`);
        if (!box) return;
        box.innerHTML = loadingBlock();
        try {
          const r = await GET(`/api/sites/logs/${encodeURIComponent(name)}?tail=300${kind === 'error' ? '&error=true' : ''}`);
          box.innerHTML = r.lines?.length
            ? `<pre class="log-pre">${esc(r.lines.join('\n'))}</pre><div class="sub" style="margin-top:8px">${r.lines.length} lines · ${fmtBytes(r.size)} · ${esc(r.file)}</div>`
            : emptyState('file', 'No log entries', 'There are no log lines for this site yet.');
        } catch (e) { box.innerHTML = errorBlock(e.message); }
      };
      document.querySelectorAll('#log-seg button').forEach((b) => {
        b.onclick = () => {
          document.querySelectorAll('#log-seg button').forEach((x) => x.classList.toggle('active', x === b));
          loadLog(b.dataset.kind);
        };
      });
      loadLog('access');
      void pid;
    };

    const siteForm = (site) => {
      const isNew = !site;
      if (!isNew && !site.managed) {
        toast('Imported sites are read-only to protect their custom Nginx configuration', 'error');
        return;
      }
      const s = site || { name: '', root: '', kind: 'static', proxy_target: '', php_version: '', redirect_url: '', ssl: true, ssl_mode: 'acme', aliases: [], extra: '' };
      const modal = openModal({
        title: isNew ? 'Add website' : `Edit ${s.name}`,
        icon: 'server',
        wide: true,
        body: `
          <div class="form-error" id="site-form-error" hidden></div>
          <input type="hidden" id="site-name" value="${esc(s.name)}">
          <div class="form-grid">
            <div class="field">
              <label for="site-domain">Domain</label>
              <input class="input" id="site-domain" value="${esc(s.name)}" placeholder="example.com" ${isNew ? '' : 'disabled'} autocomplete="off" spellcheck="false">
              <div class="hint">${isNew ? 'DNS must already point at this server. The domain is also used as the website name.' : 'The domain cannot be changed. Create a new website to rename it.'}</div>
            </div>
            <div class="field">
              <label for="site-aliases">Aliases <span class="muted">(comma separated)</span></label>
              <input class="input" id="site-aliases" value="${esc((s.aliases || []).join(', '))}" placeholder="www.example.com" autocomplete="off" spellcheck="false">
            </div>
            <div class="field">
              <label for="site-kind">Type</label>
              <select class="input" id="site-kind">
                <option value="static" ${s.kind === 'static' ? 'selected' : ''}>Static website</option>
                <option value="php" ${s.kind === 'php' ? 'selected' : ''}>PHP website</option>
                <option value="proxy" ${s.kind === 'proxy' ? 'selected' : ''}>Reverse proxy</option>
                <option value="redirect" ${s.kind === 'redirect' ? 'selected' : ''}>Redirect</option>
              </select>
            </div>
            <div class="field">
              <label for="site-root">Document root</label>
              <input class="input mono" id="site-root" value="${esc(s.root)}" placeholder="Leave empty for /www/wwwroot/<domain>" autocomplete="off" spellcheck="false">
            </div>
            <div class="field" id="site-proxy-wrap" hidden>
              <label for="site-proxy">Proxy target</label>
              <input class="input mono" id="site-proxy" value="${esc(s.proxy_target)}" placeholder="127.0.0.1:3000" autocomplete="off" spellcheck="false">
            </div>
            <div class="field" id="site-php-wrap" hidden>
              <label for="site-php">PHP version</label>
              <input class="input" id="site-php" value="${esc(s.php_version || '84')}" placeholder="84" autocomplete="off" spellcheck="false">
              <div class="hint">Matches the PHP-FPM socket /tmp/php-cgi-&lt;version&gt;.sock</div>
            </div>
            <div class="field" id="site-redirect-wrap" hidden>
              <label for="site-redirect">Redirect to</label>
              <input class="input" id="site-redirect" value="${esc(s.redirect_url)}" placeholder="https://example.com/" autocomplete="off" spellcheck="false">
            </div>
            <div class="field" style="grid-column:1/-1">
              <label class="switch">
                <input type="checkbox" id="site-ssl" ${s.ssl ? 'checked' : ''}><span class="track"></span>Enable HTTPS
              </label>
              <div class="hint">RSPanel writes the Nginx SSL block. Issue the Let's Encrypt certificate from the SSL page after saving.</div>
            </div>
            <div class="field" style="grid-column:1/-1">
              <label for="site-extra">Extra Nginx configuration</label>
              <textarea class="input mono" id="site-extra" rows="4" placeholder="# optional directives included inside the server block">${esc(s.extra || '')}</textarea>
            </div>
          </div>`,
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

/* ---------- SSL ---------- */
registerView('/ssl', {
  title: 'SSL Certificates',
  subtitle: "Let's Encrypt certificates for websites, issued with acme.sh",
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>Certificates</h3><div class="sub" id="ssl-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn sm" id="ssl-upload">${icon('upload', 15)} Upload certificate</button>
            <button class="btn sm" id="ssl-renew">${icon('refresh', 15)} Renew all</button>
          </div>
        </div>
        <div id="ssl-list">${loadingBlock()}</div>
      </div>
      <div class="card">
        <div class="card-head">
          <div><h3>acme.sh registrations</h3><div class="sub">Certificates already tracked by acme.sh on this server</div></div>
        </div>
        <div id="acme-list">${loadingBlock()}</div>
      </div>`;

    let data = { sites: [], acme: [] };
    let filter = '';

    const render = () => {
      const rows = data.sites.filter((s) => {
        const c = s.status?.cert;
        return !filter || s.name.includes(filter) || (c?.sans || []).some((x) => x.includes(filter));
      });
      const certs = rows.filter((s) => s.status?.cert);
      const expiring = certs.filter((s) => s.status.cert.days_left <= 21).length;
      $('#ssl-summary').textContent = certs.length
        ? `${certs.length} certificate${certs.length === 1 ? '' : 's'} · ${expiring ? `${expiring} expiring within 21 days` : 'all healthy'}`
        : 'No certificates found yet';
      if (!rows.length) {
        $('#ssl-list').innerHTML = emptyState('lock', 'No certificates', 'Enable HTTPS on a website and issue a certificate to see it here.');
        return;
      }
      $('#ssl-list').innerHTML = `
        <div class="table-wrap">
        <table class="data">
          <thead><tr><th>Website</th><th>Certificate</th><th>Expires</th><th>Domains</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>
          ${rows.map((s) => {
            const c = s.status?.cert;
            const sans = (c?.sans || []).join(', ');
            return `
            <tr>
              <td><div class="cell-title">${esc(s.name)}</div>${s.ssl_mode ? `<div class="cell-sub">${esc(s.ssl_mode)}</div>` : ''}</td>
              <td>${c ? `${badge(`${c.days_left}d left`, certTone(c.days_left))}<div class="cell-sub" style="margin-top:4px">${esc(c.issuer || '')}</div>` : badge('Not issued', 'red')}</td>
              <td class="sub">${c ? esc(fmtTime(c.expires)) : '—'}</td>
              <td class="mono sub">${esc(sans || '—')}</td>
              <td>
                <div class="row-actions">
                  ${s.ssl
                    ? `<button class="btn sm primary" data-issue="${esc(s.name)}">${c ? icon('refresh', 14) : icon('lock', 14)} ${c ? 'Renew' : 'Issue'}</button>`
                    : (s.managed ? badge('HTTP only') : badge('Imported · no HTTPS', 'amber'))}
                  ${s.managed ? `<button class="btn sm" data-upload="${esc(s.name)}" title="Upload a custom certificate">${icon('upload', 14)}</button>` : ''}
                </div>
              </td>
            </tr>`;
          }).join('')}
          </tbody>
        </table>
        </div>`;
      $$('#ssl-list [data-issue]').forEach((b) => {
        b.onclick = async () => {
          const name = b.dataset.issue;
          b.disabled = true;
          const old = b.innerHTML;
          b.innerHTML = '<span class="spinner"></span>';
          try {
            await POST(`/api/sites/${encodeURIComponent(name)}/ssl/issue`, {});
            toast('Certificate issued and installed');
            await load();
          } catch (e) {
            toast(e.message, 'error', 9000);
            b.disabled = false;
            if (b.isConnected) b.innerHTML = old;
          }
        };
      });
      $$('#ssl-list [data-upload]').forEach((b) => { b.onclick = () => uploadModal(b.dataset.upload); });
    };

    const uploadModal = (name) => {
      const modal = openModal({
        title: `Upload certificate · ${name}`,
        icon: 'upload',
        wide: true,
        body: `
          <div class="form-error" id="cert-error" hidden></div>
          <div class="field"><label for="cert-chain">Certificate chain (PEM)</label>
            <textarea class="input mono" id="cert-chain" rows="7" placeholder="-----BEGIN CERTIFICATE-----"></textarea></div>
          <div class="field"><label for="cert-key">Private key (PEM)</label>
            <textarea class="input mono" id="cert-key" rows="5" placeholder="-----BEGIN PRIVATE KEY-----"></textarea></div>`,
        foot: `<button class="btn" data-close>Cancel</button><button class="btn primary" id="cert-save">Install certificate</button>`,
      });
      $('#cert-save').onclick = async () => {
        try {
          await POST(`/api/sites/${encodeURIComponent(name)}/ssl/cert`, { fullchain: $('#cert-chain').value, key: $('#cert-key').value });
          modal.close();
          toast('Certificate installed');
          await load();
        } catch (e) {
          const err = $('#cert-error');
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        data = await GET('/api/ssl');
        render();
        const acme = data.acme || [];
        $('#acme-list').innerHTML = acme.length
          ? `<div class="table-wrap"><table class="data">
              <thead><tr><th>Main domain</th><th>Key</th><th>CA</th><th>Created</th><th>Next renewal</th></tr></thead>
              <tbody>${acme.map((a) => `
                <tr><td class="cell-title">${esc(a.domain)}</td><td>${esc(a.key_length)}</td><td>${esc(a.ca)}</td><td class="sub">${esc(a.created)}</td><td class="sub">${esc(a.renew)}</td></tr>`).join('')}
              </tbody></table></div>`
          : emptyState('lock', 'No acme.sh entries', 'Issue a certificate from this page to register it with acme.sh.');
      } catch (e) { $('#acme-list').innerHTML = errorBlock(e.message); }
    };

    $('#ssl-renew').onclick = async () => {
      const btn = $('#ssl-renew');
      btn.disabled = true;
      try {
        await POST('/api/ssl/renew', {});
        toast('Renewal completed');
        await load();
      } catch (e) { toast(e.message, 'error', 9000); }
      btn.disabled = false;
    };
    $('#ssl-upload').onclick = () => {
      const first = data.sites.find((s) => s.ssl) || data.sites[0];
      if (!first) { toast('Add a website first', 'error'); return; }
      uploadModal(first.name);
    };

    await load();
  },
});

/* ---------- services ---------- */
registerView('/services', {
  title: 'Services',
  subtitle: 'Web server, PHP, databases, Docker and other system services',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>System services</h3><div class="sub" id="svc-summary">Loading…</div></div>
          <div class="toolbar"><button class="btn sm" id="svc-refresh">${icon('refresh', 15)} Refresh</button></div>
        </div>
        <div id="svc-list">${loadingBlock()}</div>
      </div>`;

    let services = [];

    const render = () => {
      $('#svc-summary').textContent = services.length
        ? `${services.filter((s) => s.active).length} of ${services.length} running`
        : 'No supported services detected';
      if (!services.length) {
        $('#svc-list').innerHTML = emptyState('activity', 'No services', 'None of the supported systemd units were found on this machine.');
        return;
      }
      const cats = [...new Set(services.map((s) => s.category))];
      $('#svc-list').innerHTML = cats.map((cat) => {
        const rows = services.filter((s) => s.category === cat);
        return `<div class="svc-group"><div class="group-label">${esc(cat)}</div>
          <div class="table-wrap"><table class="data">
            <thead><tr><th>Service</th><th>Status</th><th>Enabled</th><th style="width:1%">Actions</th></tr></thead>
            <tbody>${rows.map((s) => `
              <tr>
                <td><div class="cell-title">${esc(s.label)}</div><div class="cell-sub mono">${esc(s.name)}</div></td>
                <td>${statusPill(s.active ? 'running' : 'stopped', s.active, s.state)}</td>
                <td>${s.enabled ? badge('enabled', 'green') : badge('disabled')}</td>
                <td><div class="row-actions">
                  ${s.active
                    ? `<button class="btn sm" data-act="restart" data-name="${esc(s.name)}">${icon('restart', 14)} Restart</button>
                       <button class="btn sm danger" data-act="stop" data-name="${esc(s.name)}">${icon('stop', 14)} Stop</button>`
                    : `<button class="btn sm primary" data-act="start" data-name="${esc(s.name)}">${icon('play', 14)} Start</button>`}
                </div></td>
              </tr>`).join('')}</tbody>
          </table></div>
        </div>`;
      }).join('');

      $$('#svc-list [data-act]').forEach((b) => {
        b.onclick = async () => {
          const { name, act } = b.dataset;
          if (act === 'stop' && !(await confirmDialog({ title: 'Stop service', message: `Stop ${name}? Websites or apps that depend on it will go offline.`, confirmLabel: `Stop ${name}`, danger: true }))) return;
          if (act === 'stop' && name === 'nginx') {
            if (!(await confirmDialog({ title: 'Are you sure?', message: 'Stopping Nginx takes every hosted website offline, including this panel if it is proxied by Nginx.', confirmLabel: 'Yes, stop Nginx', danger: true }))) return;
          }
          b.disabled = true;
          try {
            await POST(`/api/services/${encodeURIComponent(name)}/action/${act}`, {});
            toast(`${name} ${act} succeeded`);
            await load();
          } catch (e) { toast(e.message, 'error'); b.disabled = false; }
        };
      });
    };

    const load = async () => {
      try {
        const r = await GET('/api/services');
        services = r.services || [];
        render();
      } catch (e) { $('#svc-list').innerHTML = errorBlock(e.message); }
    };

    $('#svc-refresh').onclick = load;
    await load();
  },
});

/* ---------- databases ---------- */
registerView('/databases', {
  title: 'Databases',
  subtitle: 'MariaDB and PostgreSQL databases, users and backups',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>Databases</h3><div class="sub" id="db-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn sm" id="db-add-mysql">${icon('plus', 15)} MySQL database</button>
            <button class="btn sm" id="db-add-pg">${icon('plus', 15)} PostgreSQL database</button>
          </div>
        </div>
        <div id="db-list">${loadingBlock()}</div>
      </div>
      <div class="card">
        <div class="card-head"><div><h3>Backups</h3><div class="sub">SQL dumps saved under the panel data directory</div></div></div>
        <div id="db-backups">${loadingBlock()}</div>
      </div>`;

    let data = null;
    let backups = [];

    const render = () => {
      const mysql = data?.mysql || {};
      const pg = data?.postgres || {};
      const mlist = mysql.databases || [];
      const plist = pg.databases || [];
      $('#db-summary').textContent = `${mlist.length} MySQL · ${plist.length} PostgreSQL`;
      const section = (title, key, list, available, err, extra = '') => {
        if (!available) return `<div class="db-section"><div class="group-label">${title}</div>${emptyState('database', `${title} unavailable`, err || 'The database server is not running or its client is not installed.')}</div>`;
        return `<div class="db-section"><div class="group-label">${title}</div>
          ${list.length ? `<div class="table-wrap"><table class="data">
            <thead><tr><th>Database</th><th class="num">Size</th><th style="width:1%">Actions</th></tr></thead>
            <tbody>${list.map((d) => `
              <tr>
                <td class="cell-title">${esc(d.name)}</td>
                <td class="num sub">${d.size != null ? fmtBytes(d.size) : '—'}</td>
                <td><div class="row-actions">
                  ${key === 'mysql'
                    ? `<button class="btn sm" data-backup="${esc(d.name)}" data-engine="mysql">${icon('download', 14)} Backup</button>
                       <button class="btn sm danger" data-drop="${esc(d.name)}" data-engine="mysql">${icon('trash', 14)}</button>`
                    : `<button class="btn sm" data-backup="${esc(d.name)}" data-engine="pg">${icon('download', 14)} Backup</button>
                       <button class="btn sm danger" data-drop="${esc(d.name)}" data-engine="pg">${icon('trash', 14)}</button>`}
                </div></td>
              </tr>`).join('')}
            </tbody></table></div>` : emptyState('database', 'No databases', 'Create your first database above.')}
          ${extra}
        </div>`;
      };
      $('#db-list').innerHTML = section('MariaDB / MySQL', 'mysql', mlist, !!mysql.available, data?.mysql_error)
        + section('PostgreSQL', 'pg', plist, !!pg.available);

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
      $('#db-backups').innerHTML = backups.length
        ? `<div class="table-wrap"><table class="data">
            <thead><tr><th>File</th><th class="num">Size</th><th>Created</th></tr></thead>
            <tbody>${backups.map((f) => `<tr><td class="mono">${esc(f.name)}</td><td class="num sub">${fmtBytes(f.size)}</td><td class="sub">${esc(fmtTime(f.modified))}</td></tr>`).join('')}</tbody>
          </table></div>`
        : emptyState('download', 'No backups yet', 'Use the Backup button on a database to create a scheduled or ad-hoc SQL dump.');
    };

    const createModal = (pgMode) => {
      const modal = openModal({
        title: pgMode ? 'Create PostgreSQL database' : 'Create MySQL database',
        icon: 'database',
        body: `
          <div class="form-error" id="db-form-error" hidden></div>
          <div class="field"><label for="db-name">Database name</label><input class="input" id="db-name" placeholder="myapp" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="db-user">Database user <span class="muted">(optional)</span></label><input class="input" id="db-user" placeholder="myapp_user" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="db-pass">Password</label><input class="input" id="db-pass" type="password" placeholder="At least 8 characters" autocomplete="new-password"></div>`,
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

/* ---------- cron ---------- */
registerView('/cron', {
  title: 'Cron Jobs',
  subtitle: 'Scheduled commands in the root crontab',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>Scheduled tasks</h3><div class="sub" id="cron-summary">Loading…</div></div>
          <div class="toolbar"><button class="btn sm primary" id="cron-add">${icon('plus', 15)} Add cron job</button></div>
        </div>
        <div id="cron-list">${loadingBlock()}</div>
      </div>`;

    let jobs = [];
    let presets = [];

    const render = () => {
      $('#cron-summary').textContent = jobs.length ? `${jobs.length} scheduled task${jobs.length === 1 ? '' : 's'}` : 'No cron jobs configured';
      if (!jobs.length) {
        $('#cron-list').innerHTML = emptyState('clock', 'No cron jobs', 'Add a scheduled command above. RSPanel keeps track of jobs it creates in the crontab.');
        return;
      }
      $('#cron-list').innerHTML = `<div class="table-wrap"><table class="data">
        <thead><tr><th>Schedule</th><th>Command</th><th>Note</th><th style="width:1%">Actions</th></tr></thead>
        <tbody>${jobs.map((j) => `
          <tr>
            <td class="mono">${esc(j.schedule)}${j.managed ? ' ' + badge('RSPanel', 'green') : ''}</td>
            <td class="mono">${esc(j.command)}</td>
            <td class="sub">${esc(j.comment || '—')}</td>
            <td><div class="row-actions"><button class="btn sm danger" data-del="${esc(j.line)}">${icon('trash', 14)} Delete</button></div></td>
          </tr>`).join('')}</tbody>
      </table></div>`;
      $$('#cron-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          if (!(await confirmDialog({ title: 'Delete cron job', message: `Remove this cron job?\n\n${b.dataset.del}`, confirmLabel: 'Delete', danger: true }))) return;
          try {
            await DEL(`/api/cron?line=${encodeURIComponent(b.dataset.del)}`);
            toast('Cron job deleted');
            await load();
          } catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const addModal = () => {
      const options = presets.map((p) => `<option value="${esc(p.schedule)}">${esc(p.label)} — ${esc(p.schedule)}</option>`).join('');
      const modal = openModal({
        title: 'Add cron job',
        icon: 'clock',
        wide: true,
        body: `
          <div class="form-error" id="cron-error" hidden></div>
          <div class="field"><label for="cron-preset">Preset</label>
            <select class="input" id="cron-preset">${options}<option value="">Custom…</option></select></div>
          <div class="field"><label for="cron-schedule">Schedule (minute hour day month weekday)</label>
            <input class="input mono" id="cron-schedule" placeholder="0 2 * * *" value="${esc(presets[3]?.schedule || '0 2 * * *')}" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="cron-command">Command</label>
            <input class="input mono" id="cron-command" placeholder="/root/backup.sh" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="cron-comment">Note <span class="muted">(optional)</span></label>
            <input class="input" id="cron-comment" placeholder="Nightly backup"></div>`,
        foot: `<button class="btn" data-close>Cancel</button><button class="btn primary" id="cron-save">Add job</button>`,
      });
      $('#cron-preset').onchange = (e) => { if (e.target.value) $('#cron-schedule').value = e.target.value; };
      $('#cron-save').onclick = async () => {
        try {
          await POST('/api/cron', {
            schedule: $('#cron-schedule').value.trim(),
            command: $('#cron-command').value.trim(),
            comment: $('#cron-comment').value.trim(),
          });
          modal.close();
          toast('Cron job added');
          await load();
        } catch (e) {
          const err = $('#cron-error');
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        const r = await GET('/api/cron');
        jobs = r.jobs || [];
        presets = r.presets || [];
        render();
      } catch (e) { $('#cron-list').innerHTML = errorBlock(e.message); }
    };

    $('#cron-add').onclick = addModal;
    await load();
  },
});

/* ---------- firewall ---------- */
registerView('/firewall', {
  title: 'Firewall',
  subtitle: 'UFW rules protecting this server',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>Firewall</h3><div class="sub" id="fw-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn sm" id="fw-refresh">${icon('refresh', 15)} Refresh</button>
            <button class="btn sm primary" id="fw-add">${icon('plus', 15)} Add rule</button>
          </div>
        </div>
        <div id="fw-list">${loadingBlock()}</div>
      </div>`;

    let data = { available: false, active: false, rules: [] };

    const render = () => {
      if (!data.available) {
        $('#fw-summary').textContent = 'UFW is not available';
        $('#fw-list').innerHTML = emptyState('shield', 'UFW unavailable', 'The ufw command is not installed or the firewall service is not reachable.');
        return;
      }
      $('#fw-summary').textContent = `${data.active ? 'Active' : 'Inactive'} · ${data.rules.length} rule${data.rules.length === 1 ? '' : 's'}`;
      $('#fw-list').innerHTML = `
        <div class="card-pad" style="border-bottom:1px solid var(--border);display:flex;align-items:center;gap:12px;flex-wrap:wrap">
          <label class="switch" title="Enable or disable UFW">
            <input type="checkbox" id="fw-enabled" ${data.active ? 'checked' : ''}><span class="track"></span>
          </label>
          <span class="sub">${data.active ? 'Firewall is enabled' : 'Firewall is disabled — all traffic is allowed'}</span>
        </div>
        ${data.rules.length ? `<div class="table-wrap"><table class="data">
          <thead><tr><th>#</th><th>To</th><th>Action</th><th>From</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>${data.rules.map((r) => `
            <tr>
              <td class="sub num">${r.number}</td>
              <td class="mono">${esc(r.to)}</td>
              <td>${badge(esc(r.action), /ALLOW|LIMIT/.test(r.action) ? 'green' : 'red')}</td>
              <td class="mono">${esc(r.from)}${r.comment ? `<div class="cell-sub">${esc(r.comment)}</div>` : ''}</td>
              <td><div class="row-actions"><button class="btn sm danger" data-del="${r.number}">${icon('trash', 14)}</button></div></td>
            </tr>`).join('')}</tbody>
        </table></div>` : emptyState('shield', 'No rules', 'The firewall has no rules yet.')}`;

      $('#fw-enabled').onchange = async (e) => {
        const want = e.target.checked;
        if (!want && !(await confirmDialog({ title: 'Disable firewall', message: 'Disabling UFW removes all port filtering. Continue?', confirmLabel: 'Disable firewall', danger: true }))) { e.target.checked = true; return; }
        try { await POST('/api/firewall/toggle', { enabled: want }); toast(`Firewall ${want ? 'enabled' : 'disabled'}`); await load(); }
        catch (err) { toast(err.message, 'error'); await load(); }
      };
      $$('#fw-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          if (!(await confirmDialog({ title: 'Delete rule', message: `Delete firewall rule #${b.dataset.del}?`, confirmLabel: 'Delete rule', danger: true }))) return;
          try { await DEL(`/api/firewall/rules/${b.dataset.del}`); toast('Rule deleted'); await load(); }
          catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const addModal = () => {
      const modal = openModal({
        title: 'Add firewall rule',
        icon: 'shield',
        body: `
          <div class="form-error" id="fw-form-error" hidden></div>
          <div class="field"><label for="fw-port">Port or range</label><input class="input" id="fw-port" placeholder="8080 or 3000:3010" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="fw-proto">Protocol</label><select class="input" id="fw-proto"><option value="tcp">TCP</option><option value="udp">UDP</option><option value="any">Any</option></select></div>
          <div class="field"><label for="fw-action">Action</label><select class="input" id="fw-action"><option value="allow">Allow</option><option value="deny">Deny</option><option value="limit">Limit</option><option value="reject">Reject</option></select></div>
          <div class="field"><label for="fw-from">From <span class="muted">(optional IP or CIDR)</span></label><input class="input" id="fw-from" placeholder="any" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="fw-comment">Comment <span class="muted">(optional)</span></label><input class="input" id="fw-comment" placeholder="App port"></div>`,
        foot: `<button class="btn" data-close>Cancel</button><button class="btn primary" id="fw-save">Add rule</button>`,
      });
      $('#fw-save').onclick = async () => {
        try {
          await POST('/api/firewall/rules', {
            port: $('#fw-port').value.trim(), protocol: $('#fw-proto').value, action: $('#fw-action').value,
            from: $('#fw-from').value.trim(), comment: $('#fw-comment').value.trim(),
          });
          modal.close();
          toast('Rule added');
          await load();
        } catch (e) {
          const err = $('#fw-form-error');
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        data = await GET('/api/firewall');
        render();
      } catch (e) { $('#fw-list').innerHTML = errorBlock(e.message); $('#fw-summary').textContent = 'Failed to load firewall'; }
    };

    $('#fw-refresh').onclick = load;
    $('#fw-add').onclick = addModal;
    await load();
  },
});

/* ---------- FTP ---------- */
registerView('/ftp', {
  title: 'FTP Accounts',
  subtitle: 'Pure-FTPd virtual accounts',
  async render(root) {
    root.innerHTML = `
      <div class="card">
        <div class="card-head">
          <div><h3>FTP accounts</h3><div class="sub" id="ftp-summary">Loading…</div></div>
          <div class="toolbar"><button class="btn sm primary" id="ftp-add">${icon('plus', 15)} Add account</button></div>
        </div>
        <div id="ftp-list">${loadingBlock()}</div>
      </div>`;

    let accounts = [];

    const render = () => {
      $('#ftp-summary').textContent = accounts.length ? `${accounts.length} account${accounts.length === 1 ? '' : 's'} · chrooted to their home directory` : 'No FTP accounts';
      if (!accounts.length) {
        $('#ftp-list').innerHTML = emptyState('folder', 'No FTP accounts', 'Create an FTP account to upload to a website directory.');
        return;
      }
      $('#ftp-list').innerHTML = `<div class="table-wrap"><table class="data">
        <thead><tr><th>Login</th><th>Home directory</th><th style="width:1%">Actions</th></tr></thead>
        <tbody>${accounts.map((a) => `
          <tr>
            <td class="cell-title">${esc(a.login)}</td>
            <td class="mono">${esc(a.home)}</td>
            <td><div class="row-actions">
              <button class="btn sm" data-pw="${esc(a.login)}" title="Set a new password">${icon('key', 14)} Password</button>
              <button class="btn sm danger" data-del="${esc(a.login)}" title="Delete account">${icon('trash', 14)}</button>
            </div></td>
          </tr>`).join('')}</tbody>
      </table></div>`;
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
        body: `
          <div class="form-error" id="ftp-form-error" hidden></div>
          <div class="field"><label for="ftp-login">Login</label><input class="input" id="ftp-login" placeholder="myuser" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="ftp-home">Home directory</label><input class="input mono" id="ftp-home" placeholder="/www/wwwroot/example.com" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="ftp-pass">Password</label><input class="input" id="ftp-pass" type="password" placeholder="At least 8 characters" autocomplete="new-password"></div>`,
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
