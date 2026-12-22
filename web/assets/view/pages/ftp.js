/* ============================================================
   RSPanel view: FTP accounts page templates.
   ============================================================ */

/* ---------- FTP ---------- */
function ftpPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>FTP accounts</h2><div class="sub" id="ftp-summary">Loading…</div></div>
          <div class="toolbar"><button class="btn sm primary" id="ftp-add">${icon('plus', 15)} Add account</button></div>
        </div>
        <div id="ftp-list">${loadingBlock()}</div>
      </div>`;
}

function ftpSummaryText(accounts) {
  return accounts.length ? `${accounts.length} account${accounts.length === 1 ? '' : 's'} · chrooted to their home directory` : 'No FTP accounts';
}

function ftpEmptyHtml() {
  return emptyState('folder', 'No FTP accounts', 'Create an FTP account to upload to a website directory.');
}

function ftpTableHtml(accounts) {
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Login</th><th>Home directory</th><th style="width:1%">Actions</th></tr></thead>
        <tbody>${accounts.map((a) => `
          <tr>
            <td class="cell-title">${esc(a.login)}</td>
            <td class="mono">${esc(a.home)}</td>
            <td><div class="row-actions">
              <button class="btn sm" data-pw="${esc(a.login)}" title="Set a new password" aria-label="Set a new password">${icon('key', 14)} Password</button>
              <button class="btn sm danger" data-del="${esc(a.login)}" title="Delete account" aria-label="Delete account">${icon('trash', 14)}</button>
            </div></td>
          </tr>`).join('')}</tbody>
      </table></div>`;
}

function ftpAddBodyHtml() {
  return `
          <div class="form-error" id="ftp-form-error" hidden></div>
          <div class="field"><label for="ftp-login">Login</label><input class="input" id="ftp-login" placeholder="myuser" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="ftp-home">Home directory</label><input class="input mono" id="ftp-home" placeholder="/www/wwwroot/example.com" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="ftp-pass">Password</label><input class="input" id="ftp-pass" type="password" placeholder="At least 8 characters" autocomplete="new-password"></div>`;
}
