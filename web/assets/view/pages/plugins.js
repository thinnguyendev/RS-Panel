/* ============================================================
   RSPanel view: plugins (software components) page templates.
   ============================================================ */

/* ---------- plugins ---------- */
const PLUGIN_KIND_LABELS = {
  'web-server': 'Web server',
  runtime: 'Runtime',
  database: 'Database',
  ftp: 'FTP',
  container: 'Containers',
  security: 'Security',
  panel: 'Panel',
};

function pluginsPageHtml() {
  return `
      <div class="page-head">
        <div><h2>Software</h2><div class="sub" id="pl-summary">Loading…</div></div>
        <div class="toolbar">
          <button class="btn sm" id="pl-refresh">${icon('refresh', 15)} Refresh</button>
        </div>
      </div>
      <div id="pl-list">${loadingBlock()}</div>`;
}

function pluginsSummaryText(components) {
  if (!components.length) return 'No components found';
  const running = components.filter((c) => c.service?.active).length;
  const installed = components.filter((c) => c.installed).length;
  return `${running} of ${installed} running · ${components.length} components`;
}

function pluginsEmptyHtml() {
  return emptyState('box', 'No components', 'No software components from the supported catalogue were found.');
}

function pluginVersionText(c) {
  if (!c.installed) return 'not installed';
  return c.version || 'unknown';
}

function pluginActionsHtml(c) {
  const s = c.service || {};
  if (!c.unit) {
    return `<a class="btn sm" href="#/firewall">${icon('shield', 14)} Firewall rules</a>`;
  }
  if (!s.exists) return `<span class="sub">Unit not found</span>`;
  const out = [];
  if (s.active) {
    out.push(`<button class="btn sm danger" data-pl-act="stop" data-id="${esc(c.id)}" title="Stop">${icon('stop', 14)} Stop</button>`);
    out.push(`<button class="btn sm" data-pl-act="restart" data-id="${esc(c.id)}" title="Restart">${icon('restart', 14)} Restart</button>`);
    if (s.can_reload) out.push(`<button class="btn sm" data-pl-act="reload" data-id="${esc(c.id)}" title="Reload configuration">${icon('refresh', 14)} Reload</button>`);
  } else {
    out.push(`<button class="btn sm primary" data-pl-act="start" data-id="${esc(c.id)}" title="Start">${icon('play', 14)} Start</button>`);
  }
  out.push(`<button class="btn sm" data-pl-act="${s.enabled ? 'disable' : 'enable'}" data-id="${esc(c.id)}" title="${s.enabled ? 'Disable at boot' : 'Enable at boot'}">${icon('power', 14)} ${s.enabled ? 'Disable' : 'Enable'}</button>`);
  return out.join('');
}

function pluginCardHtml(c) {
  const s = c.service || {};
  const st = s.exists
    ? (s.active ? statusPill('running', true) : statusPill('stopped', false, s.state))
    : '<span class="sub">not running</span>';
  const meta = [];
  if (c.kind) meta.push(PLUGIN_KIND_LABELS[c.kind] || c.kind);
  if (c.unit) meta.push(c.unit);
  if (s.exists && s.enabled) meta.push('starts at boot');
  return `
      <div class="pl-card" data-id="${esc(c.id)}">
        <div class="pl-head">
          <div class="pl-title">
            <b>${esc(c.name)}</b>
            ${st}
          </div>
          <div class="pl-version mono">${esc(pluginVersionText(c))}</div>
        </div>
        <div class="pl-meta sub">${meta.map(esc).join(' · ')}</div>
        <div class="pl-actions">
          <div class="toolbar">${pluginActionsHtml(c)}</div>
          <div class="toolbar">
            ${c.has_test ? `<button class="btn sm" data-pl-test="${esc(c.id)}" title="Test configuration">${icon('check', 14)} Test config</button>` : ''}
            ${c.config ? `<button class="btn sm" data-pl-config="${esc(c.id)}" title="Edit configuration">${icon('edit', 14)} Config</button>` : ''}
          </div>
        </div>
      </div>`;
}

function pluginsGridHtml(components) {
  return `<div class="pl-grid">${components.map(pluginCardHtml).join('')}</div>`;
}

function pluginConfigBodyHtml(path, content) {
  return `
      <div class="pl-config-path sub mono">${esc(path)}</div>
      <div class="pl-config-editor">
        <textarea class="editor-text pl-cfg-text" id="pl-config-content" spellcheck="false">${esc(content || '')}</textarea>
      </div>`;
}

function pluginTestResultHtml(r) {
  if (!r.supported) return `<span class="sub">No config test is available for this component.</span>`;
  return r.ok
    ? `<pre class="log-pre" style="margin:0">${esc(r.output || 'OK')}</pre>`
    : `<div class="form-error" style="margin:0 0 10px">${icon('alert', 16)}<span>Config test failed</span></div><pre class="log-pre" style="margin:0">${esc(r.output || '')}</pre>`;
}
