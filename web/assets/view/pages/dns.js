/* ============================================================
   RSPanel view: DNS tools page templates.
   ============================================================ */

/* ---------- dns ---------- */
const DNS_TYPES = ['A', 'AAAA', 'CNAME', 'MX', 'NS', 'TXT', 'SOA', 'PTR', 'SRV', 'CAA'];

function dnsPageHtml() {
  return `
      <div class="page-head">
        <div><h2>DNS tools</h2><div class="sub">Record lookups, propagation, site checks, hosts file and resolver config</div></div>
      </div>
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
      </div>`;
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
