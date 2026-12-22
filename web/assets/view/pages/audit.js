/* ============================================================
   RSPanel view: audit trail page templates.
   ============================================================ */

/* ---------- audit ---------- */
const AUDIT_ACTION_LABELS = {
  bootstrap: 'Panel initialized',
  login: 'Signed in',
  logout: 'Signed out',
  login_failed: 'Failed sign-in',
  login_totp_failed: 'Failed 2FA sign-in',
  password_changed: 'Changed password',
  totp_enabled: 'Enabled 2FA',
  totp_disabled: 'Disabled 2FA',
  domain_add: 'Added domain',
  domain_update: 'Updated domain',
  domain_delete: 'Deleted domain',
  domain_check: 'Checked domain',
  caddy_sync: 'Synced Caddy',
  docker_action: 'Docker action',
  app_create: 'Created app',
  app_update: 'Updated app',
  app_delete: 'Deleted app',
  app_action: 'App action',
  file_write: 'Edited file',
  file_mkdir: 'Created folder',
  file_delete: 'Deleted file',
  file_rename: 'Renamed file',
  file_copy: 'Copied file',
  file_chmod: 'Changed permissions',
  file_upload: 'Uploaded file',
  terminal_open: 'Opened terminal',
};

function auditToneFor(action) {
  if (action.includes('failed')) return 'red';
  if (action.includes('delete') || action === 'app_delete') return 'red';
  if (action.includes('create') || action.includes('add') || action.includes('enable')) return 'green';
  return '';
}

function auditPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h3>Recent activity</h3><div class="sub" id="audit-summary">Loading…</div></div>
          <div class="toolbar">
            <div class="search">
              <span class="search-icon">${icon('search', 15)}</span>
              <input class="input" id="audit-search" placeholder="Filter activity…" autocomplete="off">
            </div>
            <button class="btn sm" id="audit-refresh">${icon('refresh', 15)} Refresh</button>
          </div>
        </div>
        <div id="audit-list"></div>
      </div>`;
}

function auditSummaryText(entries) {
  return entries.length ? `Last ${entries.length} event${entries.length === 1 ? '' : 's'}` : 'No activity recorded yet';
}

function auditNoEntriesHtml() {
  return emptyState('activity', 'No activity yet', 'Sign-ins, domain changes and file edits will appear here.');
}

function auditNoMatchHtml(q) {
  return emptyState('search', 'No matches', `Nothing matches “${q}”.`);
}

function auditTableHtml(list) {
  return `
        <div class="table-wrap"><table class="data">
          <thead><tr><th>Time</th><th>User</th><th>Event</th><th>Detail</th></tr></thead>
          <tbody>
          ${list.map((e) => `
            <tr>
              <td class="sub" style="white-space:nowrap">${esc(e.ts)}</td>
              <td>${esc(e.user)}</td>
              <td>${badge(esc(AUDIT_ACTION_LABELS[e.action] || e.action), auditToneFor(e.action))}<div class="cell-sub mono">${esc(e.action)}</div></td>
              <td class="mono sub" style="overflow-wrap:anywhere">${esc(e.detail || '—')}</td>
            </tr>`).join('')}
          </tbody>
        </table></div>`;
}
