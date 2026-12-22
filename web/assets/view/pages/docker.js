/* ============================================================
   RSPanel view: docker page templates.
   ============================================================ */

/* ---------- docker ---------- */
function dockerPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>Containers</h2><div class="sub" id="dk-summary">Loading…</div></div>
          <div class="toolbar">
            <div class="search">
              <span class="search-icon">${icon('search', 15)}</span>
              <input class="input" id="dk-search" placeholder="Search containers…" autocomplete="off">
            </div>
            <button class="btn sm" id="dk-refresh">${icon('refresh', 15)} Refresh</button>
          </div>
        </div>
        <div id="dk-list"></div>
      </div>`;
}

function dockerSummaryText(containers) {
  const running = containers.filter((c) => String(c.state).toLowerCase() === 'running').length;
  return containers.length
    ? `${containers.length} container${containers.length === 1 ? '' : 's'} · ${running} running`
    : 'Docker is reachable, but no containers exist yet';
}

function dockerActionButtonsHtml(c) {
  const st = String(c.state).toLowerCase();
  const running = st === 'running';
  return `
        ${running
          ? `<button class="btn sm" data-action="stop" data-id="${esc(c.id)}" title="Stop" aria-label="Stop">${icon('stop', 14)}</button>
             <button class="btn sm" data-action="restart" data-id="${esc(c.id)}" title="Restart" aria-label="Restart">${icon('restart', 14)}</button>`
          : `<button class="btn sm" data-action="start" data-id="${esc(c.id)}" title="Start" aria-label="Start">${icon('play', 14)}</button>`}
        <button class="btn sm" data-logs="${esc(c.id)}" title="View logs" aria-label="View logs">${icon('file', 14)}</button>
        <button class="btn sm danger" data-action="remove" data-id="${esc(c.id)}" title="Remove container" aria-label="Remove container">${icon('trash', 14)}</button>`;
}

function dockerNoContainersHtml() {
  return emptyState('box', 'No containers', 'Run a container or create a Compose app under Apps to get started.');
}

function dockerNoMatchHtml(q) {
  return emptyState('search', 'No matches', `Nothing matches “${q}”.`);
}

function dockerTableHtml(list) {
  return `
        <div class="table-wrap">
        <table class="data">
          <thead><tr><th>Container</th><th>Image</th><th>State</th><th>Ports</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>
          ${list.map((c) => {
            const st = String(c.state).toLowerCase();
            const tone = st === 'running' ? 'green' : ['exited', 'dead', 'created'].includes(st) ? (st === 'created' ? 'amber' : 'red') : 'amber';
            return `
            <tr>
              <td>
                <div class="cell-title">${esc(c.name)}</div>
                <div class="cell-sub mono">${esc(c.id)}${c.project ? ` · ${esc(c.project)}` : ''}</div>
              </td>
              <td class="mono" style="max-width:260px;overflow-wrap:anywhere">${esc(c.image)}</td>
              <td>
                ${badge(esc(c.state), tone)}
                <div class="cell-sub">${esc(c.status)}</div>
              </td>
              <td class="mono" style="font-size:12px;max-width:220px;overflow-wrap:anywhere">${(c.ports || []).map(esc).join('<br>') || '<span class="muted">—</span>'}</td>
              <td><div class="row-actions">${dockerActionButtonsHtml(c)}</div></td>
            </tr>`;
          }).join('')}
          </tbody>
        </table>
        </div>`;
}
