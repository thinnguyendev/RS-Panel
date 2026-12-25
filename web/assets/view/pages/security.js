/* ============================================================
   RSPanel view: security & access overview templates.
   ============================================================ */

/* ---------- security ---------- */
const SECURITY_TABS = [
  ['overview', 'Overview'],
  ['ports', 'Ports'],
  ['ssh', 'SSH'],
  ['fail2ban', 'Fail2Ban'],
  ['access', 'Access logs'],
  ['connections', 'Connections'],
  ['ssh-attempts', 'SSH attempts'],
  ['ufw', 'Firewall events'],
  ['accounts', 'Accounts'],
];

function securityPageHtml() {
  return `
      <div class="page-head">
        <div><h2>Security</h2><div class="sub" id="sec-summary">Loading…</div></div>
        <div class="toolbar">
          <button class="btn sm" id="sec-refresh">${icon('refresh', 15)} Refresh</button>
        </div>
      </div>
      <div class="card">
        <div class="card-head" style="padding-bottom:10px">
          <div class="segmented" id="sec-tabs" role="tablist" aria-label="Security sections"></div>
          <span class="sub" id="sec-hint"></span>
        </div>
        <div id="sec-body">${loadingBlock()}</div>
      </div>`;
}

function securityTabsHtml(active) {
  return SECURITY_TABS.map(([key, label]) =>
    `<button data-tab="${key}" class="${active === key ? 'active' : ''}" role="tab" aria-selected="${active === key}">${esc(label)}</button>`).join('');
}

/* ---------- overview ---------- */
function securityOverviewHtml(o) {
  const checks = (o.checks || []).map((c) => `
        <div class="sec-check ${c.ok ? 'ok' : 'bad'}">
          <span class="sec-dot"></span>
          <span>${esc(c.label)}</span>
          <span class="sec-state">${c.ok ? 'OK' : 'Check'}</span>
        </div>`).join('');
  return `
      <div class="sec-overview">
        <div class="sec-score">
          <div class="sec-score-value">${o.score}<span>/ ${o.score_max}</span></div>
          <div class="sub">posture checks passing</div>
        </div>
        <div class="sec-checks">${checks}</div>
      </div>
      <div class="sec-stats">
        <div class="sec-stat"><span class="sub">Listening sockets</span><b>${o.open_ports}</b><span class="sub">${o.public_ports} public</span></div>
        <div class="sec-stat"><span class="sub">Firewall</span><b>${o.firewall_active ? 'Active' : 'Inactive'}</b><span class="sub">UFW ${o.firewall_active ? 'filtering' : 'allowing all'}</span></div>
        <div class="sec-stat"><span class="sub">Banned right now</span><b>${o.banned_now}</b><span class="sub">${o.fail2ban_active ? 'Fail2Ban active' : 'Fail2Ban unavailable'}</span></div>
        <div class="sec-stat"><span class="sub">Access requests</span><b>${o.access_requests}</b><span class="sub">${o.access_denied} denied (4xx/5xx)</span></div>
      </div>
      <div class="card-pad sub">SSH hardening: ${o.ssh_hardened ? 'all checks pass' : 'some checks need review'}. Firewall events in log: ${o.ufw_events}.${o.risky_public_ports?.length ? ` Public database listeners: ${esc(o.risky_public_ports.map((r) => r.port + ' (' + r.addr + ')').join(', '))}.` : ''}${o.weak_tls_vhosts?.length ? ` Weak TLS (1.0/1.1) still allowed in ${o.weak_tls_vhosts.length} vhost${o.weak_tls_vhosts.length === 1 ? '' : 's'}: ${esc(o.weak_tls_vhosts.slice(0, 6).join(', '))}${o.weak_tls_vhosts.length > 6 ? '…' : ''}.` : ''}</div>`;
}

/* ---------- ports ---------- */
function securityPortsHtml(data) {
  const ports = data.ports || [];
  if (!ports.length) return emptyState('server', 'No listening ports', 'ss returned no TCP or UDP listeners.');
  const rows = ports.map((p) => {
    const publicAddr = !(String(p.addr).startsWith('127.') || p.addr === '::1' || String(p.addr).startsWith('::ffff:127.'));
    return `
        <tr>
          <td class="mono">${esc(p.local)}</td>
          <td>${esc(p.proto)} · ${publicAddr ? '<span class="badge amber">public</span>' : '<span class="sub">loopback</span>'}</td>
          <td>${p.process?.length ? p.process.map(esc).join(', ') : '<span class="sub">—</span>'}</td>
          <td class="sub mono">${p.pids?.length ? 'PID ' + p.pids.map(esc).join(', ') : ''}</td>
        </tr>`;
  }).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Address</th><th>Protocol</th><th>Process</th><th>PIDs</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

/* ---------- connections + access logs merged under Logs tab ---------- */
function securityConnectionsHtml(c) {
  const top = (c.top_remote || []).map((r) =>
    `<tr><td class="mono">${esc(r.addr)}</td><td class="num">${r.connections}</td></tr>`).join('');
  const local = Object.entries(c.by_local_port || {})
    .sort((a, b) => b[1] - a[1])
    .slice(0, 20)
    .map(([port, n]) => `<tr><td class="mono">${esc(port)}</td><td class="num">${n}</td></tr>`).join('');
  return `
      <div class="card-pad sub">${c.total} established connection${c.total === 1 ? '' : 's'}; showing the top local ports and remote addresses.</div>
      <div class="sec-cols">
        <div class="sec-col">
          <div class="card-head" style="border:0;padding-left:0"><h3 style="margin:0;font-size:12.5px">Busiest local ports</h3></div>
          <div class="table-wrap"><table class="mini"><thead><tr><th>Local port</th><th class="num">Connections</th></tr></thead><tbody>${local || '<tr><td colspan="2" class="sub">No established connections.</td></tr>'}</tbody></table></div>
        </div>
        <div class="sec-col">
          <div class="card-head" style="border:0;padding-left:0"><h3 style="margin:0;font-size:12.5px">Top remote addresses</h3></div>
          <div class="table-wrap"><table class="mini"><thead><tr><th>Remote</th><th class="num">Connections</th></tr></thead><tbody>${top || '<tr><td colspan="2" class="sub">No remote peers.</td></tr>'}</tbody></table></div>
        </div>
      </div>`;
}

function securitySshHtml(s) {
  if (!s.available) return emptyState('terminal', 'SSH config unavailable', 'sshd -T could not be run on this host.');
  const checks = (s.findings || []).map((f) => `
        <tr>
          <td>${esc(f.label)}</td>
          <td class="mono">${esc(f.value)}</td>
          <td>${f.ok ? badge('OK', 'green') : badge('Review', 'amber')}</td>
        </tr>`).join('');
  const settingKeys = ['port', 'maxauthtries', 'permitrootlogin', 'passwordauthentication', 'pubkeyauthentication', 'kbdinteractiveauthentication', 'x11forwarding', 'permitemptypasswords', 'challengeresponseauthentication', 'allowusers', 'allowgroups'];
  const settings = s.settings || {};
  const rows = Object.keys(settings)
    .filter((k) => settingKeys.includes(k))
    .sort()
    .map((k) => `<div class="kv"><span class="mono">${esc(k)}</span><b class="mono">${esc(settings[k])}</b></div>`)
    .join('');
  return `
      <div class="sec-cols">
        <div class="sec-col">
          <div class="card-head" style="border:0;padding-left:0"><h3 style="margin:0;font-size:12.5px">Hardening checks</h3></div>
          <div class="table-wrap"><table class="data">
            <thead><tr><th>Setting</th><th>Effective value</th><th>State</th></tr></thead>
            <tbody>${checks}</tbody></table></div>
        </div>
        <div class="sec-col">
          <div class="card-head" style="border:0;padding-left:0"><h3 style="margin:0;font-size:12.5px">Effective sshd settings</h3></div>
          <div class="card-pad" style="padding:0">${rows}</div>
        </div>
      </div>`;
}

function securityFail2banHtml(f) {
  if (!f.available) return emptyState('shield', 'Fail2Ban unavailable', 'The Fail2Ban service is not reachable or not installed.');
  const jails = f.jails || [];
  if (!jails.length) return emptyState('shield', 'No jails', 'Fail2Ban is running but has no jails configured.');
  const rows = jails.map((j) => `
        <tr>
          <td class="cell-title">${esc(j.name)}</td>
          <td class="num">${j.currently_failed}</td>
          <td class="num sub">${j.total_failed}</td>
          <td class="num"><b>${j.currently_banned}</b></td>
          <td class="num sub">${j.total_banned}</td>
          <td class="mono sub">${esc((j.banned_ips || []).join(', ') || '—')}</td>
        </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Jail</th><th class="num">Failed now</th><th class="num">Total failed</th><th class="num">Banned now</th><th class="num">Total banned</th><th>Banned addresses</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

function securitySshAttemptsHtml(a) {
  const rowsF = (a.failed || []).map((r) => `
        <tr><td class="sub mono">${esc(fmtHostTime(r.ts))}</td><td class="mono">${esc(r.ip)}</td><td>${esc(r.user || '—')}</td></tr>`).join('');
  const rowsA = (a.accepted || []).map((r) => `
        <tr><td class="sub mono">${esc(fmtHostTime(r.ts))}</td><td class="mono">${esc(r.ip)}</td><td>${esc(r.user || '—')}</td><td class="sub">${esc(r.method || '')}</td></tr>`).join('');
  return `
      <div class="sec-cols">
        <div class="sec-col">
          <div class="card-head" style="border:0;padding-left:0"><h3 style="margin:0;font-size:12.5px">Recent SSH failures <span class="sub">(${a.total_failed} total in log)</span></h3></div>
          <div class="table-wrap"><table class="mini">
            <thead><tr><th>Time</th><th>Address</th><th>User</th></tr></thead>
            <tbody>${rowsF || '<tr><td colspan="3" class="sub">No failed attempts in the log tail.</td></tr>'}</tbody></table></div>
        </div>
        <div class="sec-col">
          <div class="card-head" style="border:0;padding-left:0"><h3 style="margin:0;font-size:12.5px">Recent accepted logins <span class="sub">(${a.total_accepted} total)</span></h3></div>
          <div class="table-wrap"><table class="mini">
            <thead><tr><th>Time</th><th>Address</th><th>User</th><th>Method</th></tr></thead>
            <tbody>${rowsA || '<tr><td colspan="4" class="sub">No accepted logins in the log tail.</td></tr>'}</tbody></table></div>
        </div>
      </div>`;
}

function securityFirewallEventsHtml(e) {
  const rows = (e.events || []).map((r) => `
        <tr><td class="sub mono">${esc(fmtHostTime(r.ts))}</td><td>${badge(r.kind, r.kind === 'allow' ? 'green' : 'red')}</td><td class="mono">${esc(r.src || '—')}</td><td class="mono">${esc(r.dst || '—')}</td><td class="mono">${esc(r.proto || '')}${r.dport ? ':' + esc(r.dport) : ''}</td></tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Time</th><th>Event</th><th>Source</th><th>Destination</th><th>Protocol / port</th></tr></thead>
        <tbody>${rows || '<tr><td colspan="5" class="sub">No firewall events in the log.</td></tr>'}</tbody></table></div>
        <div class="sub" style="padding:10px 16px">${e.total} event${e.total === 1 ? '' : 's'} in the scanned log tail.</div>`;
}

function securityAccessHtml(a) {
  const topIps = (a.top_ips || []).map((r) => `<tr><td class="mono">${esc(r.ip)}</td><td class="num">${r.requests}</td></tr>`).join('');
  const topPaths = (a.top_paths || []).map((r) => `<tr><td class="mono">${esc(r.path)}</td><td class="num">${r.requests}</td></tr>`).join('');
  const recent = (a.recent || []).map((r) => `
        <tr><td class="sub mono">${esc(r.log)}</td><td class="mono">${esc(r.ip)}</td><td class="mono">${esc(r.request)}</td><td class="num">${r.status ?? '—'}</td></tr>`).join('');
  return `
      <div class="sec-cols">
        <div class="sec-col">
          <div class="card-head" style="border:0;padding-left:0"><h3 style="margin:0;font-size:12.5px">Top client addresses</h3></div>
          <div class="table-wrap"><table class="mini"><thead><tr><th>Address</th><th class="num">Requests</th></tr></thead><tbody>${topIps || '<tr><td colspan="2" class="sub">No requests found.</td></tr>'}</tbody></table></div>
        </div>
        <div class="sec-col">
          <div class="card-head" style="border:0;padding-left:0"><h3 style="margin:0;font-size:12.5px">Top requested paths</h3></div>
          <div class="table-wrap"><table class="mini"><thead><tr><th>Path</th><th class="num">Requests</th></tr></thead><tbody>${topPaths || '<tr><td colspan="2" class="sub">No paths found.</td></tr>'}</tbody></table></div>
        </div>
      </div>
      <div class="card-head" style="border-left:0;border-right:0;padding-left:16px"><h3 style="margin:0;font-size:12.5px">Recent access entries <span class="sub">(${a.total_requests} requests, ${a.denied} denied)</span></h3></div>
      <div class="table-wrap"><table class="data">
        <thead><tr><th>Log</th><th>Address</th><th>Request</th><th class="num">Status</th></tr></thead>
        <tbody>${recent || '<tr><td colspan="4" class="sub">No access log entries.</td></tr>'}</tbody></table></div>`;
}

function securityAccountsHtml(a) {
  const rows = (a.accounts || []).map((u) => `
        <tr>
          <td class="cell-title">${esc(u.username)}</td>
          <td class="num">${u.uid}</td>
          <td class="mono sub">${esc(u.home)}</td>
          <td class="mono sub">${esc(u.shell)}</td>
          <td>${u.root ? badge('root', 'red') : badge('user')}</td>
        </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Account</th><th class="num">UID</th><th>Home</th><th>Shell</th><th>Privilege</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}
