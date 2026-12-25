/* ============================================================
   RSPanel view: reverse proxy (domains) page templates.
   ============================================================ */

/* ---------- domains ---------- */
function domainsPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>Add a domain</h2><div class="sub">Point the domain's DNS at this server, then add the local upstream here.</div></div>
        </div>
        <div class="card-pad">
          <div class="form-error" id="dom-error" hidden></div>
          <form id="dom-form" class="domain-form" novalidate>
            <div class="field">
              <label for="dom-host">Domain</label>
              <input class="input" id="dom-host" name="host" placeholder="app.example.com" autocomplete="off" spellcheck="false" required>
            </div>
            <div class="field">
              <label for="dom-upstream">Upstream</label>
              <input class="input" id="dom-upstream" name="upstream" placeholder="127.0.0.1:3000" autocomplete="off" spellcheck="false" required>
            </div>
            <label class="switch" title="Request a Let's Encrypt certificate and redirect HTTP to HTTPS">
              <input type="checkbox" name="tls" checked><span class="track"></span>Automatic HTTPS
            </label>
            <button class="btn primary" type="submit">${icon('plus', 16)} Add domain</button>
          </form>
        </div>
      </div>
      <div class="card">
        <div class="card-head">
          <div><h2>Managed domains</h2><div class="sub" id="dom-summary">Loading…</div></div>
          <div class="toolbar">
            <div class="search">
              <span class="search-icon">${icon('search', 15)}</span>
              <input class="input" id="dom-search" placeholder="Search domains…" autocomplete="off">
            </div>
            <button class="btn sm" id="sync-btn" title="Render the Caddyfile from this list and reload Caddy" aria-label="Render the Caddyfile from this list and reload Caddy">${icon('refresh', 15)} Sync Caddy</button>
          </div>
        </div>
        <div id="dom-list"></div>
      </div>`;
}

/* One status line per row. A healthy domain is plain text; colour appears
   only when something is wrong. */
function domainsStatusHtml(d) {
  const c = d.check;
  const marks = [];
  if (!d.enabled) marks.push(badge('Disabled', 'amber'));
  if (!c) {
    marks.push('<span class="muted">Not checked yet</span>');
    return marks.join(' ');
  }
  const facts = [];
  if (c.http_status != null) {
    const ok = c.http_status < 400;
    marks.push(ok ? `<span class="sub">HTTP ${c.http_status}</span>` : badge(`HTTP ${c.http_status}`, 'red'));
    if (ok && c.http_ms != null) facts.push(`${c.http_ms} ms`);
  } else {
    marks.push(badge('Unreachable', 'red'));
  }
  if (!c.dns_ok) marks.push(c.dns_ips ? badge('DNS mismatch', 'red') : badge('No DNS', 'red'));
  if (c.tls_days_left != null) {
    const dl = c.tls_days_left;
    if (dl <= 0) marks.push(badge('Cert expired', 'red'));
    else if (dl < 21) marks.push(badge(`Cert ${dl}d`, dl < 7 ? 'red' : 'amber'));
    else facts.push(`cert ${dl}d`);
  }
  const line = marks.length ? marks.join(' ') : `<span class="sub">${esc(facts.join(' · '))}</span>`;
  return marks.length && facts.length ? `${line} <span class="sub">${esc(facts.join(' · '))}</span>` : line;
}

function domainsSummaryText(domains) {
  const okCount = domains.filter((d) => d.check && d.check.http_status != null && d.check.http_status < 400 && d.check.dns_ok).length;
  const issueCount = domains.filter((d) => d.check && (!d.check.dns_ok || d.check.http_status == null || d.check.http_status >= 400 || (d.check.tls_days_left != null && d.check.tls_days_left < 7))).length;
  return domains.length
    ? `${domains.length} domain${domains.length === 1 ? '' : 's'} · ${okCount} healthy${issueCount ? ` · ${issueCount} need attention` : ''}`
    : 'No domains configured yet';
}

function domainsEmptyHtml() {
  return emptyState('globe', 'No domains yet', 'Add your first domain above. RSPanel will write it to the Caddyfile and Caddy will request the certificate automatically.');
}

function domainsNoMatchHtml(q) {
  return emptyState('search', 'No matches', `Nothing matches “${q}”.`);
}

function domainsTableHtml(list) {
  return `
        <div class="table-wrap">
        <table class="data">
          <thead><tr><th>Domain</th><th>Status</th><th class="num">Checked</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>
          ${list.map((d) => `
            <tr>
              <td>
                <div class="cell-title">${esc(d.host)}</div>
                <div class="cell-sub mono">${esc(d.upstream)}</div>
              </td>
              <td>
                <div class="domain-status">${d.tls ? '<span class="sub">HTTPS</span> ' : ''}${domainsStatusHtml(d)}</div>
                ${d.check?.error ? `<div class="cell-sub error-text" style="margin-top:5px">${esc(d.check.error)}</div>` : ''}
                ${d.check?.dns_ips ? `<div class="cell-sub mono" style="margin-top:3px">DNS → ${esc(d.check.dns_ips)}</div>` : ''}
              </td>
              <td class="num sub">${d.check ? esc(fmtTime(d.check.ts)) : '—'}</td>
              <td>
                <div class="row-actions">
                  <button class="btn sm" data-check="${d.id}" title="Run DNS, HTTP and TLS checks now" aria-label="Run DNS, HTTP and TLS checks now">${icon('zap', 14)} Check</button>
                  <button class="btn sm" data-hist="${d.id}" title="Check history" aria-label="Check history">${icon('history', 14)}</button>
                  <button class="btn sm" data-edit="${d.id}" title="Edit domain" aria-label="Edit domain">${icon('edit', 14)}</button>
                  <button class="btn sm danger" data-del="${d.id}" title="Delete domain" aria-label="Delete domain">${icon('trash', 14)}</button>
                </div>
              </td>
            </tr>`).join('')}
          </tbody>
        </table>
        </div>`;
}

function domainsHistoryTableHtml(history) {
  const rows = (history || []).map((x) => `
              <tr>
                <td class="mono">${esc(fmtTime(x.ts))}</td>
                <td>${x.http_status ?? '—'}</td>
                <td class="num">${x.http_ms != null ? x.http_ms + ' ms' : '—'}</td>
                <td>${x.tls_days_left != null ? x.tls_days_left + 'd' : '—'}</td>
                <td>${x.dns_ok ? badge('OK', 'green') : badge('Fail', 'red')}</td>
              </tr>`).join('');
  return history.length
    ? `<div class="table-wrap" style="border:1px solid var(--border);border-radius:10px"><table class="data"><thead><tr><th>Time</th><th>HTTP</th><th class="num">Latency</th><th>Cert</th><th>DNS</th></tr></thead><tbody>${rows}</tbody></table></div>`
    : emptyState('history', 'No history yet', 'Run a check to record results.');
}

function domainsEditBodyHtml(d) {
  return `
              <div class="form-error" id="edit-error" hidden></div>
              <div class="form-stack">
                <div class="field"><label>Upstream</label><input class="input" id="edit-upstream" value="${esc(d.upstream)}" spellcheck="false"></div>
                <label class="switch"><input type="checkbox" id="edit-tls" ${d.tls ? 'checked' : ''}><span class="track"></span>Automatic HTTPS</label>
                <label class="switch"><input type="checkbox" id="edit-enabled" ${d.enabled ? 'checked' : ''}><span class="track"></span>Enabled</label>
              </div>`;
}
