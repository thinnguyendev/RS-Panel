/* ============================================================
   RSPanel view: accounts (panel users) page templates.
   ============================================================ */

/* ---------- accounts ---------- */
function accountsPageHtml() {
  return `
      <div class="page-head">
        <div><h2>Panel accounts</h2><div class="sub" id="acc-summary">Loading…</div></div>
        <div class="toolbar">
          <button class="btn sm primary" id="acc-add">${icon('plus', 15)} Add account</button>
          <button class="btn sm" id="acc-refresh">${icon('refresh', 15)} Refresh</button>
        </div>
      </div>
      <div class="card">
        <div id="acc-list">${loadingBlock()}</div>
      </div>
      <div class="card">
        <div class="card-head">
          <div><h2>Panel backups</h2><div class="sub" id="pb-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn sm" id="pb-create">${icon('download', 15)} New backup</button>
            <button class="btn sm" id="pb-refresh">${icon('refresh', 15)} Refresh</button>
          </div>
        </div>
        <div id="pb-list">${loadingBlock()}</div>
      </div>`;
}

function accountsSummaryText(users) {
  if (!users.length) return 'No accounts';
  return `${users.length} account${users.length === 1 ? '' : 's'} · ${users.filter((u) => u.totp_enabled).length} with 2FA`;
}

function accountsEmptyHtml() {
  return emptyState('users', 'No accounts', 'Create the first account to sign in.');
}

function accountsTableHtml(users) {
  const rows = users.map((u) => `
        <tr>
          <td>
            <div class="cell-title">${esc(u.username)}${u.current ? ` ${badge('You', 'green')}` : ''}</div>
            <div class="cell-sub">id ${u.id}</div>
          </td>
          <td>${u.totp_enabled ? badge('2FA on', 'green') : '<span class="sub">no 2FA</span>'}</td>
          <td>
            <div class="row-actions">
              <button class="btn sm" data-acc-rename="${esc(u.username)}" title="Rename" aria-label="Rename">${icon('pencil', 14)}</button>
              ${u.current ? '' : `<button class="btn sm" data-acc-pw="${esc(u.username)}" title="Reset password" aria-label="Reset password">${icon('key', 14)}</button>`}
              ${u.current ? '' : `<button class="btn sm danger" data-acc-del="${esc(u.username)}" title="Delete account" aria-label="Delete account">${icon('trash', 14)}</button>`}
            </div>
          </td>
        </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Account</th><th>Two-factor</th><th style="width:1%">Actions</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

function accountsCreateBodyHtml() {
  return `
          <div class="form-error" id="acc-error" hidden></div>
          <div class="form-stack">
            <div class="field"><label for="acc-username">Username</label>
              <input class="input" id="acc-username" autocomplete="off" spellcheck="false" placeholder="operator">
              <span class="hint">3–32 characters: letters, digits, dot, dash or underscore.</span></div>
            <div class="field"><label for="acc-password">Password</label>
              <input class="input" id="acc-password" type="password" autocomplete="new-password" minlength="10" placeholder="At least 10 characters"></div>
            <div class="field"><label for="acc-password2">Confirm password</label>
              <input class="input" id="acc-password2" type="password" autocomplete="new-password" minlength="10"></div>
          </div>`;
}

function accountsRenameBodyHtml(name) {
  return `
          <div class="form-error" id="acc-rename-error" hidden></div>
          <div class="form-stack">
            <div class="field"><label for="acc-rename">New username</label>
              <input class="input" id="acc-rename" value="${esc(name)}" autocomplete="off" spellcheck="false"></div>
          </div>`;
}

function accountsPasswordBodyHtml(name) {
  return `
          <div class="form-error" id="acc-pw-error" hidden></div>
          <div class="form-stack">
            <div class="field"><label for="acc-new-pw">New password for ${esc(name)}</label>
              <input class="input" id="acc-new-pw" type="password" autocomplete="new-password" minlength="10" placeholder="At least 10 characters"></div>
            <div class="sub">This action signs ${esc(name)} out of every session.</div>
          </div>`;
}

/* ---------- panel backups ---------- */
function panelBackupsSummaryText(backups) {
  return backups.length
    ? `${backups.length} archive${backups.length === 1 ? '' : 's'} under the data directory`
    : 'No backups yet';
}

function panelBackupsEmptyHtml() {
  return emptyState('download', 'No backups yet', 'Create a backup to snapshot the panel database and configuration.');
}

function panelBackupsTableHtml(backups) {
  const label = (k) => k === 'panel' ? 'Panel' : k === 'database' ? 'SQL dump' : 'Archive';
  const rows = backups.map((b) => `
        <tr>
          <td>
            <div class="cell-title">${esc(label(b.kind))}</div>
            <div class="cell-sub mono">${esc(b.name)}</div>
          </td>
          <td class="num sub">${fmtBytes(b.size)}</td>
          <td class="sub">${b.modified ? esc(fmtTime(b.modified)) : '—'}</td>
          <td>
            <div class="row-actions">
              <a class="btn sm" href="${esc(apiUrl('/api/backups/' + encodeURIComponent(b.name)))}" download title="Download" aria-label="Download">${icon('download', 14)}</a>
              ${b.kind === 'panel' ? `<button class="btn sm" data-pb-restore="${esc(b.name)}" title="Restore panel database from this backup" aria-label="Restore">${icon('history', 14)}</button>` : ''}
              <button class="btn sm danger" data-pb-del="${esc(b.name)}" title="Delete backup" aria-label="Delete backup">${icon('trash', 14)}</button>
            </div>
          </td>
        </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Backup</th><th class="num">Size</th><th>Created</th><th style="width:1%">Actions</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}
