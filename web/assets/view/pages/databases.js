/* ============================================================
   RSPanel view: databases page templates.
   ============================================================ */

/* ---------- databases ---------- */
function databasesPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>Databases</h2><div class="sub" id="db-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn sm" id="db-add-mysql">${icon('plus', 15)} MySQL database</button>
            <button class="btn sm" id="db-add-pg">${icon('plus', 15)} PostgreSQL database</button>
          </div>
        </div>
        <div id="db-list">${loadingBlock()}</div>
      </div>
      <div class="card">
        <div class="card-head"><div><h2>Backups</h2><div class="sub">SQL dumps saved under the panel data directory</div></div></div>
        <div id="db-backups">${loadingBlock()}</div>
      </div>`;
}

function databasesSummaryText(data) {
  const mlist = data?.mysql?.databases || [];
  const plist = data?.postgres?.databases || [];
  return `${mlist.length} MySQL · ${plist.length} PostgreSQL`;
}

function databasesSectionHtml(title, key, list, available, err, extra = '') {
  if (!available) return `<div class="db-section"><div class="group-label">${title}</div>${emptyState('database', `${title} unavailable`, err || 'The database server is not running or its client is not installed.')}</div>`;
  return `<div class="db-section"><div class="group-label">${title}</div>
          ${list.length ? `<div class="table-wrap"><table class="data">
            <thead><tr><th>Database</th><th class="num">Size</th><th style="width:1%">Actions</th></tr></thead>
            <tbody>${list.map((d) => `
              <tr>
                <td class="cell-title">${esc(d.name)}</td>
                <td class="num sub">${d.size != null ? fmtBytes(d.size) : '—'}</td>
                <td><div class="row-actions">
                  ${key === 'mysql'
                    ? `<button class="btn sm" data-backup="${esc(d.name)}" data-engine="mysql">${icon('download', 14)} Backup</button>
                       <button class="btn sm danger" data-drop="${esc(d.name)}" data-engine="mysql">${icon('trash', 14)}</button>`
                    : `<button class="btn sm" data-backup="${esc(d.name)}" data-engine="pg">${icon('download', 14)} Backup</button>
                       <button class="btn sm danger" data-drop="${esc(d.name)}" data-engine="pg">${icon('trash', 14)}</button>`}
                </div></td>
              </tr>`).join('')}
            </tbody></table></div>` : emptyState('database', 'No databases', 'Create your first database above.')}
          ${extra}
        </div>`;
}

function databasesListHtml(data) {
  const mysql = data?.mysql || {};
  const pg = data?.postgres || {};
  return databasesSectionHtml('MariaDB / MySQL', 'mysql', mysql.databases || [], !!mysql.available, data?.mysql_error)
    + databasesSectionHtml('PostgreSQL', 'pg', pg.databases || [], !!pg.available);
}

function databasesBackupsHtml(backups) {
  return backups.length
    ? `<div class="table-wrap"><table class="data">
            <thead><tr><th>File</th><th class="num">Size</th><th>Created</th></tr></thead>
            <tbody>${backups.map((f) => `<tr><td class="mono">${esc(f.name)}</td><td class="num sub">${fmtBytes(f.size)}</td><td class="sub">${esc(fmtTime(f.modified))}</td></tr>`).join('')}</tbody>
          </table></div>`
    : emptyState('download', 'No backups yet', 'Use the Backup button on a database to create a scheduled or ad-hoc SQL dump.');
}

function databasesCreateBodyHtml(pgMode) {
  return `
          <div class="form-error" id="db-form-error" hidden></div>
          <div class="field"><label for="db-name">Database name</label><input class="input" id="db-name" placeholder="myapp" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="db-user">Database user <span class="muted">(optional)</span></label><input class="input" id="db-user" placeholder="myapp_user" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="db-pass">Password</label><input class="input" id="db-pass" type="password" placeholder="At least 8 characters" autocomplete="new-password"></div>`;
}
