/* ============================================================
   RSPanel view: apps (Compose projects) page templates.
   ============================================================ */

/* ---------- apps ---------- */
const APP_COMPOSE_SKELETON = `services:
  web:
    image: nginx:alpine
    ports:
      - "127.0.0.1:8081:80"
    restart: unless-stopped`;

function appsPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h3>Compose projects</h3><div class="sub" id="apps-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn primary sm" id="app-new">${icon('plus', 15)} New app</button>
          </div>
        </div>
        <div id="apps-list"></div>
      </div>`;
}

function appsEditorBodyHtml(name, content) {
  return `
          <div class="form-error" id="app-form-error" hidden></div>
          <div class="form-stack">
            ${name ? '' : `<div class="field"><label for="app-name">Name</label><input class="input" id="app-name" placeholder="myapp" autocomplete="off" spellcheck="false"><span class="hint">Lowercase letters, digits, dash, underscore or dot. This becomes the folder name.</span></div>`}
            <div class="field"><label for="app-compose">docker-compose.yml</label><textarea class="input compose" id="app-compose" spellcheck="false">${esc(content)}</textarea></div>
          </div>`;
}

function appsSummaryText(apps) {
  return apps.length
    ? `${apps.length} project${apps.length === 1 ? '' : 's'} under the apps directory`
    : 'No Compose projects yet';
}

function appsEmptyHtml() {
  return emptyState('layers', 'No apps yet', 'Create a Compose project and RSPanel will manage its folder and lifecycle.', `<button class="btn primary sm" style="margin-top:8px" id="empty-new">${icon('plus', 15)} New app</button>`);
}

function appsGridHtml(apps) {
  return `<div class="apps-grid card-pad">
        ${apps.map((a) => `
          <div class="card app-card">
            <div class="card-head">
              <div style="min-width:0">
                <h3>${esc(a.name)}</h3>
                <div class="sub mono" style="overflow-wrap:anywhere">${esc(a.dir)}</div>
              </div>
              ${a.has_compose ? badge('Compose', 'green') : badge('No compose file', 'amber')}
            </div>
            <div class="app-actions">
              <button class="btn sm" data-up="${esc(a.name)}" style="color:var(--green)">${icon('play', 14)} Up</button>
              <button class="btn sm" data-down="${esc(a.name)}">${icon('stop', 14)} Down</button>
              <button class="btn sm" data-logs="${esc(a.name)}">${icon('terminal', 14)} Logs</button>
              <button class="btn sm" data-edit="${esc(a.name)}">${icon('edit', 14)} Compose</button>
              <button class="btn sm danger" data-del="${esc(a.name)}">${icon('trash', 14)}</button>
            </div>
          </div>`).join('')}
      </div>`;
}
