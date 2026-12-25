/* ============================================================
   RSPanel view: websites page templates and shared site badges.
   ============================================================ */

function certTone(days) {
  if (days == null) return '';
  if (days <= 7) return 'red';
  if (days <= 21) return 'amber';
  return 'green';
}

/* The row's facts are plain text; only an exception earns a coloured mark.
   A healthy website shows zero badges. */
function siteTypeLabel(s) {
  const kind = s.kind || 'static';
  const map = { static: 'Static', php: 'PHP', proxy: 'Proxy', redirect: 'Redirect' };
  return map[kind] || kind;
}

function siteFacts(s) {
  const facts = [];
  if (s.kind === 'php') facts.push(s.php_version ? `PHP ${s.php_version}` : 'PHP');
  else facts.push(siteTypeLabel(s));
  return facts.join(' · ');
}

function siteAttention(s) {
  const c = s.status?.cert;
  const marks = [];
  if (s.state === 'suspended') marks.push(badge('Suspended', 'amber'));
  else if (s.state === 'maintenance') marks.push(badge('Maintenance', 'amber'));
  if (s.root_exists === false) marks.push(badge('Root missing', 'amber'));
  if (s.ssl && !c) marks.push(badge('No certificate', 'red'));
  else if (s.ssl && c && c.days_left <= 0) marks.push(badge('Expired', 'red'));
  else if (s.ssl && c && c.days_left <= 21) marks.push(badge(`${c.days_left}d left`, certTone(c.days_left)));
  return marks.join(' ');
}

function siteSslText(s) {
  const c = s.status?.cert;
  if (!s.ssl) return 'HTTP only';
  if (!c) return 'HTTPS';
  if (c.days_left <= 21) return 'HTTPS';
  return `HTTPS · ${c.days_left}d`;
}

/* ---------- websites ---------- */
function sitesPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>Websites</h2><div class="sub" id="site-summary">Loading…</div></div>
          <div class="toolbar">
            <div class="search">
              <span class="search-icon">${icon('search', 15)}</span>
              <input class="input" id="site-search" placeholder="Search sites…" autocomplete="off">
            </div>
            <button class="btn sm" id="site-nginx" title="Test the Nginx configuration" aria-label="Test the Nginx configuration">${icon('shield', 15)} Nginx test</button>
            <button class="btn sm primary" id="site-add">${icon('plus', 15)} Add site</button>
          </div>
        </div>
        <div id="site-list">${loadingBlock()}</div>
      </div>`;
}

function sitesSummaryText(sites) {
  const https = sites.filter((s) => s.ssl).length;
  const expiring = sites.filter((s) => s.status?.cert && s.status.cert.days_left <= 21).length;
  const imported = sites.filter((s) => !s.managed).length;
  const importedNote = imported === sites.length && sites.length > 0 ? ' · all imported' : imported ? ` · ${imported} imported` : '';
  const paused = sites.filter((s) => s.state === 'suspended' || s.state === 'maintenance').length;
  return sites.length
    ? `${sites.length} website${sites.length === 1 ? '' : 's'} · ${https} HTTPS${paused ? ` · ${paused} paused` : ''}${expiring ? ` · ${expiring} certificate${expiring === 1 ? '' : 's'} expiring` : ''}${importedNote}`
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
          <thead><tr><th>Website</th><th>Document root</th><th>HTTPS</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>
          ${list.map((s) => `
            <tr>
              <td>
                <a class="cell-title" href="#/site/${encodeURIComponent(s.name)}" data-edit="${esc(s.name)}">${esc(s.name)}</a>
                <div class="cell-sub">${siteFacts(s)}${s.aliases?.length ? ` · ${esc(s.aliases.join(', '))}` : ''}${s.managed ? ' · managed' : ''}</div>
              </td>
              <td class="mono sub">${esc(s.root)}</td>
              <td class="sub">${s.state === 'active' ? siteSslText(s) : ''} ${siteAttention(s)}</td>
              <td>
                <div class="row-actions">
                  <button class="btn sm" data-settings="${esc(s.name)}" title="Website settings" aria-label="Website settings">${icon('settings', 14)} Settings</button>
                  <button class="btn sm" data-toggle="${esc(s.name)}" data-paused="${s.state !== 'active' ? '1' : ''}" title="${s.state === 'active' ? 'Pause website' : 'Serve website again'}" aria-label="${s.state === 'active' ? 'Pause website' : 'Serve website again'}">${icon(s.state === 'active' ? 'stop' : 'play', 14)}</button>
                  <button class="btn sm" data-logs="${esc(s.name)}" title="View access logs" aria-label="View access logs">${icon('file', 14)}</button>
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

function siteFormBodyHtml(s, isNew, hideAliases = false) {
  return `
          <div class="form-error" id="site-form-error" hidden></div>
          <input type="hidden" id="site-name" value="${esc(s.name)}">
          <div class="form-grid">
            <div class="field">
              <label for="site-domain">Domain</label>
              <input class="input" id="site-domain" value="${esc(s.name)}" placeholder="example.com" ${isNew ? '' : 'disabled'} autocomplete="off" spellcheck="false">
              <div class="hint">${isNew ? 'DNS must already point at this server. The domain is also used as the website name.' : 'The domain cannot be changed. Create a new website to rename it.'}</div>
            </div>
            ${hideAliases ? '' : `<div class="field">
              <label for="site-aliases">Aliases <span class="muted">(comma separated)</span></label>
              <input class="input" id="site-aliases" value="${esc((s.aliases || []).join(', '))}" placeholder="www.example.com" autocomplete="off" spellcheck="false">
            </div>`}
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
