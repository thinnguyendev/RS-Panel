/* ============================================================
   RSPanel view: system services page templates.
   ============================================================ */

/* ---------- services ---------- */
const SERVICE_CATEGORY_LABELS = {
  web: 'Web server',
  php: 'PHP',
  database: 'Databases',
  cache: 'Cache',
  container: 'Containers',
  security: 'Security',
  mail: 'Mail',
  ftp: 'FTP',
  system: 'System',
  panel: 'Panel',
};

function servicesPageHtml() {
  return `
      <div class="page-head">
        <div><h2>System services</h2><div class="sub" id="svc-summary">Loading…</div></div>
        <div class="toolbar">
          <div class="search">
            <span class="search-icon">${icon('search', 15)}</span>
            <input class="input" id="svc-search" placeholder="Search services…" autocomplete="off">
          </div>
          <button class="btn sm" id="svc-refresh">${icon('refresh', 15)} Refresh</button>
        </div>
      </div>
      <div class="card">
        <div id="svc-filters" class="svc-filters"></div>
        <div id="svc-list">${loadingBlock()}</div>
      </div>`;
}

function servicesSummaryText(services) {
  if (!services.length) return 'No supported services detected';
  const running = services.filter((s) => s.active).length;
  const stopped = services.length - running;
  const disabled = services.filter((s) => !s.enabled).length;
  return `${running} of ${services.length} running`
    + (stopped ? ` · ${stopped} stopped` : '')
    + (disabled ? ` · ${disabled} not enabled at boot` : '');
}

function servicesEmptyHtml() {
  return emptyState('activity', 'No services', 'None of the supported systemd units were found on this machine.');
}

function servicesNoMatchHtml(q) {
  return emptyState('search', 'No matches', `Nothing matches “${q}”.`);
}

/* Category tabs plus an "All" tab. Count is per category so a stopped service
   is visible before opening the tab. */
function servicesFiltersHtml(services, active) {
  const cats = [...new Set(services.map((s) => s.category))];
  const buttons = [
    { key: 'all', label: 'All', count: services.length },
    ...cats.map((c) => ({
      key: c,
      label: SERVICE_CATEGORY_LABELS[c] || c,
      count: services.filter((s) => s.category === c).length,
    })),
  ];
  return `<div class="segmented" role="group" aria-label="Service category">${buttons.map((b) => `
    <button data-cat="${esc(b.key)}" class="${active === b.key ? 'active' : ''}" aria-pressed="${active === b.key}">
      ${esc(b.label)} <span class="seg-count">${b.count}</span>
    </button>`).join('')}</div>`;
}

function serviceStateHtml(s) {
  const mark = s.active
    ? statusPill('running', true)
    : statusPill('stopped', false, s.state);
  const lines = [mark];
  if (s.since && s.active) lines.push(`<div class="cell-sub">since ${esc(fmtTime(s.since))}</div>`);
  if (s.memory) lines.push(`<div class="cell-sub">${esc(s.memory)}</div>`);
  return lines.join('');
}

function serviceRowHtml(s) {
  const actions = [];
  if (s.active) {
    actions.push(`<button class="btn sm" data-act="restart" data-name="${esc(s.name)}">${icon('restart', 14)} Restart</button>`);
    if (s.can_reload) actions.push(`<button class="btn sm" data-act="reload" data-name="${esc(s.name)}" title="Reload configuration without dropping connections">${icon('refresh', 14)} Reload</button>`);
    actions.push(`<button class="btn sm danger" data-act="stop" data-name="${esc(s.name)}">${icon('stop', 14)} Stop</button>`);
  } else {
    actions.push(`<button class="btn sm primary" data-act="start" data-name="${esc(s.name)}">${icon('play', 14)} Start</button>`);
  }
  return `
              <tr>
                <td>
                  <div class="cell-title">${esc(s.label)}</div>
                  <div class="cell-sub mono">${esc(s.name)}</div>
                </td>
                <td>${serviceStateHtml(s)}</td>
                <td>
                  <label class="switch switch-boot" title="${s.enabled ? 'Enabled at boot' : 'Disabled at boot — start manually'}">
                    <input type="checkbox" data-boot="${esc(s.name)}" ${s.enabled ? 'checked' : ''} aria-label="Start ${esc(s.name)} at boot">
                    <span class="track"></span>
                    <span class="sub">${s.enabled ? 'Enabled' : 'Disabled'}</span>
                  </label>
                </td>
                <td><div class="row-actions">
                  ${actions.join('')}
                  <button class="btn sm" data-logs="${esc(s.name)}" title="View logs" aria-label="View logs">${icon('file', 14)}</button>
                </div></td>
              </tr>`;
}

function servicesTableHtml(list) {
  return `<div class="table-wrap"><table class="data">
            <thead><tr><th>Service</th><th>State</th><th>Start at boot</th><th style="width:1%">Actions</th></tr></thead>
            <tbody>${list.map(serviceRowHtml).join('')}</tbody>
          </table></div>`;
}

function serviceLogsBodyHtml(name) {
  return `<div class="svc-log" id="svc-log">${loadingBlock('Loading logs…')}</div>
          <div class="sub" style="margin-top:10px">Last 200 journal lines for <span class="mono">${esc(name)}</span>.</div>`;
}

function serviceLogsHtml(result) {
  if (result.error && !result.lines?.length) {
    return `<div class="form-error" style="margin:0">${icon('alert', 16)}<span>${esc(result.error)}</span></div>`;
  }
  if (!result.lines?.length) {
    return emptyState('file', 'No log lines', 'This service has not written to the journal yet.');
  }
  return `<pre class="log-pre svc-log-pre">${esc(result.lines.join('\n'))}</pre>`;
}
