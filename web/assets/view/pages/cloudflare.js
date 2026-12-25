/* ============================================================
   RSPanel view: Cloudflare DNS page templates.
   A standalone page: token setup, zone picker, records, site sync.
   ============================================================ */

/* ---------- cloudflare ---------- */
const CF_TYPES = ['A', 'AAAA', 'CNAME', 'TXT', 'MX', 'NS', 'CAA', 'SRV', 'PTR'];

function cloudflarePageHtml() {
  return `
      <div class="page-head">
        <div><h2>Cloudflare DNS</h2><div class="sub" id="cf-summary">Loading…</div></div>
        <div class="toolbar">
          <button class="btn sm" id="cf-refresh">${icon('refresh', 15)} Refresh</button>
        </div>
      </div>
      <div id="cf-body">${loadingBlock()}</div>`;
}

/* Setup card shown until a token is saved and verified. */
function cfSetupHtml() {
  return `<div class="card">
      <div class="card-head"><div><h2>Connect Cloudflare</h2><div class="sub">Manage DNS records for your zones from this panel</div></div></div>
      <div class="card-pad">
        <div class="form-error" id="cf-token-error" hidden></div>
        <div class="form-stack">
          <div class="field">
            <label for="cf-token">API token</label>
            <input class="input mono" id="cf-token" type="password" placeholder="Paste an API token with Zone:DNS:Edit" autocomplete="off" spellcheck="false">
            <span class="hint">
              Create one at Cloudflare → My Profile → API Tokens, with
              <b>Zone → Zone → Read</b> and <b>Zone → DNS → Edit</b>
              (optionally limited to specific zones). The token is verified before it is saved;
              only its last four characters are shown afterwards.
            </span>
          </div>
          <button class="btn primary" id="cf-token-save">${icon('check', 15)} Verify &amp; save token</button>
        </div>
      </div>
    </div>`;
}

/* A slim status strip for a configured token. */
function cfTokenStripHtml(st) {
  return `<div class="card">
      <div class="card-pad cf-strip">
        <div class="cf-strip-main">
          <span class="attn-flag ${st.verified ? 'ok' : 'bad'}">${icon(st.verified ? 'check' : 'alert', 15)}${st.verified ? 'Token verified' : 'Token rejected'}</span>
          <span class="sub">token ${esc(st.token_hint || '')} · ${esc(st.status || '—')} · ${st.zone_count ?? 0} zone${st.zone_count === 1 ? '' : 's'}</span>
        </div>
        <button class="btn sm danger" id="cf-token-clear">${icon('trash', 14)} Remove token</button>
      </div>
      ${st.verified ? '' : `<div class="card-pad" style="padding-top:0"><div class="form-error" style="margin:0">${icon('alert', 16)}<span>${esc(st.error || 'The saved token is no longer accepted by Cloudflare. Replace or remove it.')}</span></div></div>`}
    </div>`;
}

function cfZonesHtml(zones, activeId) {
  if (!zones || !zones.length) return emptyState('globe', 'No zones', 'This token cannot read any Cloudflare zone.');
  return zones.map((z) => `
      <button class="cf-zone ${z.id === activeId ? 'active' : ''}" data-cf-zone="${esc(z.id)}" data-cf-zone-name="${esc(z.name)}">
        <span class="cf-zone-name">${esc(z.name)}</span>
        <span class="sub">${esc(z.status || '—')} · ${esc(z.plan || '—')}</span>
      </button>`).join('');
}

function cfRecordsHtml(zone, records) {
  const rows = (records || []).map((r) => `
      <tr>
        <td class="mono">${esc(r.name)}</td>
        <td>${badge(esc(r.type), '')}</td>
        <td class="mono" style="overflow-wrap:anywhere">${esc(r.content)}</td>
        <td class="sub">${r.ttl === 1 ? 'auto' : (r.ttl ?? '—')}</td>
        <td>${r.proxied ? badge('proxied', 'green') : '<span class="sub">DNS only</span>'}</td>
        <td><div class="row-actions">
          <button class="btn sm" data-cf-edit="${esc(r.id)}" title="Edit" aria-label="Edit">${icon('edit', 14)}</button>
          <button class="btn sm danger" data-cf-del="${esc(r.id)}" title="Delete" aria-label="Delete">${icon('trash', 14)}</button>
        </div></td>
      </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Name</th><th>Type</th><th>Content</th><th>TTL</th><th>Proxy</th><th style="width:1%">Actions</th></tr></thead>
        <tbody>${rows || '<tr><td colspan="6" class="sub">No records in this zone.</td></tr>'}</tbody></table></div>`;
}

function cfSitesHtml(rows) {
  if (!rows || !rows.length) return emptyState('server', 'No managed sites', 'Add a website first.');
  const body = rows.map((s) => `
      <tr>
        <td><div class="cell-title">${esc(s.site)}</div><div class="cell-sub">${s.zone ? esc(s.zone) : 'no Cloudflare zone'}</div></td>
        <td>${s.zone ? (s.match ? badge('A → server IP', 'green') : badge('not pointing here', 'amber')) : '<span class="sub">not in Cloudflare</span>'}</td>
        <td class="mono sub">${esc(s.public_ip || '—')}</td>
        <td>${s.zone ? `<button class="btn sm" data-cf-fix="${esc(s.site)}">${s.match ? 'Refresh' : 'Point to server'}</button>` : ''}</td>
      </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Site</th><th>Cloudflare A record</th><th>Server IP</th><th style="width:1%"></th></tr></thead>
        <tbody>${body}</tbody></table></div>`;
}

function cfRecordBodyHtml(r, zoneName) {
  const value = r || { type: 'A', name: '', content: '', ttl: 1, proxied: false, priority: null };
  const types = CF_TYPES.map((t) => `<option value="${t}" ${t === value.type ? 'selected' : ''}>${t}</option>`).join('');
  return `
      <div class="form-error" id="cf-record-error" hidden></div>
      <div class="form-grid">
        <div class="field"><label for="cf-r-type">Type</label><select class="input" id="cf-r-type">${types}</select></div>
        <div class="field"><label for="cf-r-name">Name</label>
          <input class="input mono" id="cf-r-name" value="${esc(value.name || '')}" placeholder="www.${esc(zoneName || 'example.com')}" autocomplete="off" spellcheck="false"></div>
        <div class="field" style="grid-column:1/-1"><label for="cf-r-content">Content</label>
          <input class="input mono" id="cf-r-content" value="${esc(value.content || '')}" placeholder="203.0.113.10" autocomplete="off" spellcheck="false">
          <span class="hint">A/AAAA: an IP address · CNAME/MX: a hostname · TXT: text</span></div>
        <div class="field"><label for="cf-r-ttl">TTL</label>
          <input class="input" id="cf-r-ttl" type="number" min="1" value="${value.ttl ?? 1}">
          <span class="hint">1 = automatic.</span></div>
        <div class="field"><label for="cf-r-priority">Priority <span class="muted">(MX/SRV)</span></label>
          <input class="input" id="cf-r-priority" type="number" min="0" value="${value.priority ?? ''}"></div>
        <div class="field" style="grid-column:1/-1">
          <label class="switch"><input type="checkbox" id="cf-r-proxied" ${value.proxied ? 'checked' : ''}><span class="track"></span><span>Proxy through Cloudflare</span></label>
        </div>
      </div>`;
}
