/* ============================================================
   RSPanel view: websites page templates and shared site badges.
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
function sitesPageHtml() {
  return `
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
}

function sitesSummaryText(sites) {
  const https = sites.filter((s) => s.ssl).length;
  const expiring = sites.filter((s) => s.status?.cert && s.status.cert.days_left <= 21).length;
  return sites.length
    ? `${sites.length} website${sites.length === 1 ? '' : 's'} · ${https} HTTPS${expiring ? ` · ${expiring} certificate${expiring === 1 ? '' : 's'} expiring` : ''}`
    : 'No websites found';
}

function sitesEmptyHtml() {
  return emptyState('server', 'No websites yet', 'Add a website to serve a folder, a PHP application or a proxy to an app running on this server.');
}

function sitesNoMatchHtml(q) {
  return emptyState('search', 'No matches', `Nothing matches “${q}”.`);
}

function sitesTableHtml(list) {
  return `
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
}

function siteLogsBodyHtml(name) {
  return `
          <div class="segmented" id="log-seg" style="margin-bottom:12px">
            <button class="active" data-kind="access">Access log</button>
            <button data-kind="error">Error log</button>
          </div>
          <div id="log-body">${loadingBlock()}</div>`;
}

function siteLogLinesHtml(lines, size, file) {
  return lines?.length
    ? `<pre class="log-pre">${esc(lines.join('\n'))}</pre><div class="sub" style="margin-top:8px">${lines.length} lines · ${fmtBytes(size)} · ${esc(file)}</div>`
    : emptyState('file', 'No log entries', 'There are no log lines for this site yet.');
}

function siteFormBodyHtml(s, isNew) {
  return `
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
          </div>`;
}
