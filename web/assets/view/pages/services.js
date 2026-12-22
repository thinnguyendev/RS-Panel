/* ============================================================
   RSPanel view: system services page templates.
   ============================================================ */

/* ---------- services ---------- */
function servicesPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>System services</h2><div class="sub" id="svc-summary">Loading…</div></div>
          <div class="toolbar"><button class="btn sm" id="svc-refresh">${icon('refresh', 15)} Refresh</button></div>
        </div>
        <div id="svc-list">${loadingBlock()}</div>
      </div>`;
}

function servicesSummaryText(services) {
  return services.length
    ? `${services.filter((s) => s.active).length} of ${services.length} running`
    : 'No supported services detected';
}

function servicesEmptyHtml() {
  return emptyState('activity', 'No services', 'None of the supported systemd units were found on this machine.');
}

function servicesGroupsHtml(services) {
  const cats = [...new Set(services.map((s) => s.category))];
  return cats.map((cat) => {
    const rows = services.filter((s) => s.category === cat);
    return `<div class="svc-group"><div class="group-label">${esc(cat)}</div>
          <div class="table-wrap"><table class="data">
            <thead><tr><th>Service</th><th>State</th><th style="width:1%">Actions</th></tr></thead>
            <tbody>${rows.map((s) => `
              <tr>
                <td><div class="cell-title">${esc(s.label)}</div><div class="cell-sub mono">${esc(s.name)}</div></td>
                <td>${statusPill(s.active ? 'running' : 'stopped', s.active, s.state)}<div class="cell-sub">${s.enabled ? 'starts on boot' : 'manual start'}</div></td>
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
}
