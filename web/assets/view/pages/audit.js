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
  password_reset_cli: 'Reset password (CLI)',
  totp_disabled_cli: 'Disabled 2FA (CLI)',
  user_created_cli: 'Created user (CLI)',
  user_renamed_cli: 'Renamed user (CLI)',
  service_action: 'Service action',
  ssl_issue: 'Issued certificate',
  ssl_upload: 'Uploaded certificate',
  ssl_renew: 'Renewed certificates',
  db_create: 'Created database',
  db_delete: 'Deleted database',
  db_backup: 'Backed up database',
  cron_add: 'Added cron job',
  cron_delete: 'Deleted cron job',
  firewall_add: 'Added firewall rule',
  firewall_delete: 'Deleted firewall rule',
  firewall_toggle: 'Toggled firewall',
  ftp_create: 'Created FTP account',
  ftp_password: 'Changed FTP password',
  ftp_delete: 'Deleted FTP account',
  entrance_rotate: 'Rotated entrance path',
  mail_alias: 'Updated mail alias',
  mail_alias_delete: 'Deleted mail alias',
  mail_hostname_add: 'Added mail hostname',
  mail_hostname_delete: 'Removed mail hostname',
  mail_flush: 'Flushed mail queue',
  mail_toggle: 'Toggled mail service',
  mail_reload: 'Reloaded mail service',
  mail_test: 'Sent test email',
  hosts_add: 'Added hosts entry',
  alerts_settings: 'Updated alert rules',
  alerts_run: 'Ran alert check',
  alert_resolve: 'Resolved alert',
  alerts_test: 'Sent alert test',
  panel_restore: 'Restored panel backup',
  prefs_timezone: 'Changed time zone',
  cloudflare_token: 'Updated Cloudflare token',
  cloudflare_record_create: 'Created Cloudflare record',
  cloudflare_record_update: 'Updated Cloudflare record',
  cloudflare_record_delete: 'Deleted Cloudflare record',
  cloudflare_site_ensure: 'Pointed site at server in Cloudflare',
  user_create: 'Created panel account',
  user_rename: 'Renamed panel account',
  user_delete: 'Deleted panel account',
  user_password_reset: 'Reset panel password',
  panel_backup: 'Created panel backup',
  backup_delete: 'Deleted backup',
  file_archive: 'Created archive',
  file_extract: 'Extracted archive',
  site_create: 'Created website',
  site_update: 'Updated website',
  site_delete: 'Deleted website',
  site_state: 'Changed website availability',
  site_aliases: 'Updated website aliases',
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
          <div><h2>Recent activity</h2><div class="sub" id="audit-summary">Loading…</div></div>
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
  /* The readable label carries the meaning; the raw action code is only a
     tooltip, so a row is one fact rather than a label plus its database key. */
  return `
        <div class="table-wrap"><table class="data">
          <thead><tr><th>Time</th><th>User</th><th>Event</th><th>Detail</th></tr></thead>
          <tbody>
          ${list.map((e) => `
            <tr>
              <td class="sub" style="white-space:nowrap" title="${esc(fmtTime(e.ts))}">${esc(fmtDbShort(e.ts))}</td>
              <td>${esc(e.user)}</td>
              <td title="${esc(e.action)}">${badge(esc(AUDIT_ACTION_LABELS[e.action] || e.action), auditToneFor(e.action))}</td>
              <td class="sub" style="overflow-wrap:anywhere">${esc(e.detail || '—')}</td>
            </tr>`).join('')}
          </tbody>
        </table></div>`;
}
