/* ============================================================
   RSPanel view: DNS tools page templates.
   ============================================================ */

/* ---------- dns ---------- */
const DNS_TYPES = ['A', 'AAAA', 'CNAME', 'MX', 'NS', 'TXT', 'SOA', 'PTR', 'SRV', 'CAA'];

function dnsPageHtml() {
  return `
      <div class="page-head">
        <div><h2>DNS</h2><div class="sub">Record lookups, propagation, site checks, hosts file and Cloudflare DNS</div></div>
        <div class="segmented" id="dns-tabs" role="group" aria-label="DNS sections">
          <button data-dns-tab="tools" class="active">Tools</button>
          <button data-dns-tab="cloudflare">Cloudflare</button>
        </div>
      </div>
      <div id="dns-tools">
      <div class="card">
        <div class="card-head"><h2>Lookup</h2></div>
        <div class="card-pad">
          <form id="dns-lookup-form" class="domain-form" novalidate>
            <div class="field"><label for="dns-name">Domain or host</label>
              <input class="input mono" id="dns-name" placeholder="example.com" autocomplete="off" spellcheck="false" required></div>
            <div class="field"><label for="dns-type">Type</label>
              <select class="input" id="dns-type">${DNS_TYPES.map((t) => `<option value="${t}">${t}</option>`).join('')}</select></div>
            <div class="field"><label for="dns-server">Resolver <span class="muted">(optional IP)</span></label>
              <input class="input mono" id="dns-server" placeholder="1.1.1.1" autocomplete="off" spellcheck="false"></div>
            <button class="btn primary" type="submit">${icon('search', 15)} Look up</button>
          </form>
        </div>
        <div id="dns-lookup-result"></div>
      </div>
      <div class="card">
        <div class="card-head"><div><h2>Propagation</h2><div class="sub">Same record against four public resolvers</div></div></div>
        <div id="dns-propagation"></div>
      </div>
      <div class="card">
        <div class="card-head">
          <div><h2>Managed sites</h2><div class="sub">A/AAAA, MX, NS, SPF and DMARC for every website on this server</div></div>
          <button class="btn sm" id="dns-check-sites">${icon('refresh', 15)} Check sites</button>
        </div>
        <div id="dns-sites"></div>
      </div>
      <div class="settings-grid">
        <div class="card">
          <div class="card-head">
            <div><h2>Hosts file</h2><div class="sub" id="dns-hosts-path"></div></div>
            <button class="btn sm primary" id="dns-hosts-add">${icon('plus', 14)} Add entry</button>
          </div>
          <div id="dns-hosts"></div>
        </div>
        <div class="card">
          <div class="card-head"><h2>Resolver configuration</h2></div>
          <div class="card-pad" id="dns-resolv"></div>
        </div>
      </div>
      </div>
      <div id="dns-cloudflare" hidden></div>`;
}

function dnsLookupHtml(r) {
  if (!r.records || !r.records.length) {
    return emptyState('search', 'No records', `${r.name} has no ${r.type} answer from ${r.server}.`);
  }
  const rows = r.records.map((x) => `
      <tr>
        <td class="mono">${esc(x.name)}</td>
        <td class="sub">${x.ttl ?? '—'}</td>
        <td>${esc(x.type)}</td>
        <td class="mono">${esc(x.value)}</td>
      </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Name</th><th>TTL</th><th>Type</th><th>Value</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

function dnsPropagationHtml(r) {
  if (!r) return `<div class="card-pad sub">Run a lookup to compare resolvers.</div>`;
  const rows = (r.resolvers || []).map((x) => `
      <tr>
        <td>${esc(x.resolver)}</td>
        <td class="mono sub">${esc(x.ip)}</td>
        <td class="mono">${esc((x.values || []).join(', ') || x.error || 'no answer')}</td>
        <td>${x.ok ? badge('answered', 'green') : badge('no answer', 'amber')}</td>
        <td>${x.consistent ? badge('consistent', 'green') : badge('differs', 'amber')}</td>
      </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Resolver</th><th>Address</th><th>Answer</th><th>Status</th><th>Consistency</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

function dnsSitesHtml(rows) {
  if (!rows || !rows.length) return emptyState('globe', 'No sites', 'Add a website to check its DNS records.');
  return rows.map((s) => {
    const checks = (s.checks || []).map((c) => `
        <div class="kv"><span>${esc(c.label)}</span><b class="mono" style="overflow-wrap:anywhere">${esc(c.value || '—')} ${c.ok ? '' : badge('missing', 'amber')}</b></div>`).join('');
    return `<div class="db-section"><div class="group-label">${esc(s.domain)}</div><div class="card-pad">${checks}</div></div>`;
  }).join('');
}

function dnsHostsHtml(cfg) {
  const rows = (cfg.hosts || []).map((h) => `
      <tr><td class="mono">${esc(h.ip)}</td><td class="mono">${esc((h.names || []).join(' '))}</td></tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Address</th><th>Names</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

function dnsResolvHtml(cfg) {
  const ns = (cfg.nameservers || []).map((n) => `<div class="kv"><span>Nameserver</span><b class="mono">${esc(n)}</b></div>`).join('');
  return ns + `<pre class="log-pre" style="margin-top:10px">${esc(cfg.resolv || '')}</pre>`;
}

function dnsHostsAddBodyHtml() {
  return `
      <div class="form-error" id="dns-hosts-error" hidden></div>
      <div class="form-stack">
        <div class="field"><label for="dns-hosts-ip">IP address</label>
          <input class="input mono" id="dns-hosts-ip" placeholder="10.0.0.5" autocomplete="off" spellcheck="false"></div>
        <div class="field"><label for="dns-hosts-names">Hostname(s)</label>
          <input class="input mono" id="dns-hosts-names" placeholder="app.internal app" autocomplete="off" spellcheck="false">
          <span class="hint">Space-separated names mapped to that address.</span></div>
      </div>`;
}

/* ---------- cloudflare ---------- */
const CF_TYPES = ['A', 'AAAA', 'CNAME', 'TXT', 'MX', 'NS', 'CAA', 'SRV', 'PTR'];

function cfTokenHtml(st) {
  if (!st || !st.configured) {
    return `<div class="card">
      <div class="card-head"><div><h2>Cloudflare API token</h2><div class="sub">Needed to manage DNS records through the Cloudflare API</div></div></div>
      <div class="card-pad">
        <div class="form-error" id="cf-token-error" hidden></div>
        <div class="form-stack">
          <div class="field">
            <label for="cf-token">API token</label>
            <input class="input mono" id="cf-token" type="password" placeholder="Paste a scoped Zone:DNS:Edit token" autocomplete="off" spellcheck="false">
            <span class="hint">Create one at Cloudflare → My Profile → API Tokens with <b>Zone → DNS → Edit</b> and <b>Zone → Zone → Read</b>. It is checked against the API before being saved.</span>
          </div>
          <button class="btn primary" id="cf-token-save">Verify &amp; save token</button>
        </div>
      </div>
    </div>`;
  }
  return `<div class="card">
    <div class="card-head">
      <div><h2>Cloudflare API token</h2><div class="sub">Token ${esc(st.token_hint || '')} · ${st.verified ? 'verified' : 'verification failed'}</div></div>
      <div class="toolbar">
        <button class="btn sm danger" id="cf-token-clear">Remove token</button>
      </div>
    </div>
    <div class="card-pad">
      ${st.verified ? '' : `<div class="form-error" style="margin:0 0 12px">${icon('alert', 16)}<span>${esc(st.error || 'The saved token is not accepted by Cloudflare.')}</span></div>`}
      <div class="kv"><span>Status</span><b>${esc(st.status || '—')}</b></div>
      <div class="kv"><span>Expires</span><b class="mono">${esc(st.expires_on || 'never')}</b></div>
      <div class="kv"><span>Zones visible</span><b>${st.zone_count ?? 0}</b></div>
    </div>
  </div>`;
}

function cfZonesHtml(zones) {
  if (!zones || !zones.length) return emptyState('globe', 'No zones', 'This token can not read any Cloudflare zone.');
  const rows = zones.map((z) => `
      <tr>
        <td><div class="cell-title">${esc(z.name)}</div><div class="cell-sub mono">${esc(z.id)}</div></td>
        <td>${badge(esc(z.status || '—'), z.status === 'active' ? 'green' : 'amber')}</td>
        <td class="mono sub">${esc((z.name_servers || []).join(', ') || '—')}</td>
        <td class="sub">${esc(z.plan || '—')}</td>
        <td><button class="btn sm" data-cf-zone="${esc(z.id)}" data-cf-zone-name="${esc(z.name)}">Records</button></td>
      </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Zone</th><th>Status</th><th>Nameservers</th><th>Plan</th><th style="width:1%"></th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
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
        <tbody>${rows || '<tr><td colspan="6" class="sub">No records for this zone.</td></tr>'}</tbody></table></div>`;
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
  const value = r || { type: 'A', name: '', content: '', ttl: 1, proxied: false, priority: null, comment: '' };
  const types = CF_TYPES.map((t) => `<option value="${t}" ${t === value.type ? 'selected' : ''}>${t}</option>`).join('');
  return `
      <div class="form-error" id="cf-record-error" hidden></div>
      <div class="form-grid">
        <div class="field"><label for="cf-r-type">Type</label><select class="input" id="cf-r-type">${types}</select></div>
        <div class="field"><label for="cf-r-name">Name</label>
          <input class="input mono" id="cf-r-name" value="${esc(value.name || '')}" placeholder="www.${esc(zoneName || 'example.com')}" autocomplete="off" spellcheck="false"></div>
        <div class="field" style="grid-column:1/-1"><label for="cf-r-content">Content</label>
          <input class="input mono" id="cf-r-content" value="${esc(value.content || '')}" placeholder="203.0.113.10" autocomplete="off" spellcheck="false"></div>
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
