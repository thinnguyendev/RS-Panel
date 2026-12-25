/* ============================================================
   RSPanel view: mail (MTA) page templates.
   ============================================================ */

/* ---------- mail ---------- */
function mailPageHtml() {
  return `
      <div class="page-head">
        <div><h2>Mail server</h2><div class="sub" id="mail-summary">Loading…</div></div>
        <div class="toolbar">
          <button class="btn sm" id="mail-refresh">${icon('refresh', 15)} Refresh</button>
        </div>
      </div>
      <div id="mail-overview">${loadingBlock()}</div>
      <div class="card">
        <div class="card-head">
          <div><h2>Mail queue</h2><div class="sub" id="mail-queue-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn sm" id="mail-flush">${icon('refresh', 14)} Flush queue</button>
          </div>
        </div>
        <div id="mail-queue"></div>
      </div>
      <div class="settings-grid">
        <div class="card">
          <div class="card-head">
            <div><h2>Aliases</h2><div class="sub" id="mail-alias-summary"></div></div>
            <button class="btn sm primary" id="mail-alias-add">${icon('plus', 14)} Add alias</button>
          </div>
          <div id="mail-aliases"></div>
        </div>
        <div class="card">
          <div class="card-head">
            <div><h2>Local hostnames</h2><div class="sub">Accepted for local delivery</div></div>
            <button class="btn sm primary" id="mail-host-add">${icon('plus', 14)} Add hostname</button>
          </div>
          <div id="mail-hostnames"></div>
        </div>
      </div>
      <div class="card">
        <div class="card-head">
          <div><h2>Send a test message</h2><div class="sub">Delivered through this host's local MTA</div></div>
        </div>
        <div class="card-pad">
          <div class="form-error" id="mail-test-error" hidden></div>
          <form id="mail-test-form" class="domain-form" novalidate>
            <div class="field"><label for="mail-test-to">Recipient</label>
              <input class="input mono" id="mail-test-to" placeholder="you@example.com" autocomplete="off" spellcheck="false" required></div>
            <div class="field"><label for="mail-test-subject">Subject</label>
              <input class="input" id="mail-test-subject" value="RSPanel test message" autocomplete="off"></div>
            <button class="btn primary" type="submit">${icon('mail', 15)} Send test</button>
          </form>
        </div>
      </div>
      <div class="card">
        <div class="card-head"><h2>Mail log</h2><div class="sub">Last lines of /var/log/mail.log</div></div>
        <div id="mail-log" class="card-pad"></div>
      </div>`;
}

function mailSummaryText(s) {
  if (!s.installed) return 'No mail transport agent installed';
  return `${s.mta} · ${s.active ? 'running' : 'stopped'} · ${s.enabled ? 'starts at boot' : 'manual start'}${s.smtp_local ? ' · SMTP on 127.0.0.1:25' : ' · SMTP not listening'}`;
}

function mailOverviewHtml(s) {
  if (!s.installed) {
    return emptyState('mail', 'No mail server', 'No sendmail or postfix binary was found on this host.');
  }
  return `
      <div class="card">
        <div class="card-pad">
          <div class="kv"><span>Transport agent</span><b>${esc(s.mta)}</b></div>
          <div class="kv"><span>Hostname</span><b class="mono">${esc(s.hostname)}</b></div>
          <div class="kv"><span>State</span><b>${s.active ? badge('running', 'green') : badge('stopped', 'red')} ${s.enabled ? '<span class="sub">starts at boot</span>' : '<span class="sub">manual start</span>'}</b></div>
          <div class="kv"><span>Local SMTP</span><b>${s.smtp_local ? badge('127.0.0.1:25 listening', 'green') : badge('not listening', 'amber')}</b></div>
          <div class="kv"><span>Queue</span><b>${s.queue_len} message${s.queue_len === 1 ? '' : 's'}</b></div>
          <div class="sys-badges">
            <button class="btn sm" id="mail-toggle">${s.active ? `${icon('power', 14)} Stop MTA` : `${icon('play', 14)} Start MTA`}</button>
            <button class="btn sm" id="mail-reload">${icon('refresh', 14)} Reload</button>
          </div>
        </div>
      </div>`;
}

function mailQueueHtml(queue) {
  if (!queue.length) return emptyState('inbox', 'Queue is empty', 'No messages are waiting for delivery.');
  const rows = queue.map((m) => `
      <tr>
        <td class="mono">${esc(String(m.id || '').slice(0, 16))}</td>
        <td class="mono sub">${esc(m.sender || '—')}</td>
        <td class="mono sub">${esc((m.recipients || []).join(', ') || '—')}</td>
        <td class="num sub">${m.size ? fmtBytes(m.size) : '—'}</td>
        <td class="sub">${m.modified ? esc(fmtTime(m.modified)) : '—'}</td>
      </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>ID</th><th>Sender</th><th>Recipients</th><th class="num">Size</th><th>Modified</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

function mailAliasesHtml(data) {
  const list = data.aliases || [];
  if (!list.length) return emptyState('mail', 'No aliases', 'Add an alias such as postmaster or root to forward local mail.');
  const rows = list.map((a) => `
      <tr>
        <td class="mono">${esc(a.name)}</td>
        <td class="mono sub">${esc((a.targets || []).join(', '))}</td>
        <td><div class="row-actions">
          <button class="btn sm" data-alias-edit="${esc(a.name)}" data-targets="${esc((a.targets || []).join(', '))}" title="Edit" aria-label="Edit">${icon('pencil', 14)}</button>
          <button class="btn sm danger" data-alias-del="${esc(a.name)}" title="Delete" aria-label="Delete">${icon('trash', 14)}</button>
        </div></td>
      </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Alias</th><th>Delivers to</th><th style="width:1%">Actions</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

function mailHostnamesHtml(data) {
  const list = data.hostnames || [];
  if (!list.length) return emptyState('globe', 'No local hostnames', 'The MTA accepts mail for its hostname by default.');
  const rows = list.map((h) => `
      <tr>
        <td class="mono">${esc(h)}</td>
        <td><div class="row-actions"><button class="btn sm danger" data-host-del="${esc(h)}" title="Remove" aria-label="Remove">${icon('trash', 14)}</button></div></td>
      </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Hostname</th><th style="width:1%">Actions</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

function mailAliasBodyHtml(name = '', targets = '') {
  return `
      <div class="form-error" id="mail-alias-error" hidden></div>
      <div class="form-stack">
        <div class="field"><label for="ma-name">Alias name</label>
          <input class="input mono" id="ma-name" value="${esc(name)}" placeholder="postmaster" autocomplete="off" spellcheck="false">
          <span class="hint">e.g. root, postmaster, abuse. Reloading aliases applies the change.</span></div>
        <div class="field"><label for="ma-targets">Deliver to</label>
          <input class="input mono" id="ma-targets" value="${esc(targets)}" placeholder="admin@example.com" autocomplete="off" spellcheck="false">
          <span class="hint">Comma-separated addresses or local users.</span></div>
      </div>`;
}

function mailHostBodyHtml() {
  return `
      <div class="form-error" id="mail-host-error" hidden></div>
      <div class="form-stack">
        <div class="field"><label for="mh-host">Hostname</label>
          <input class="input mono" id="mh-host" placeholder="mail.example.com" autocomplete="off" spellcheck="false"></div>
      </div>`;
}
