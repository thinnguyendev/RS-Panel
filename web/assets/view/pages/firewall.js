/* ============================================================
   RSPanel view: firewall page templates.
   ============================================================ */

/* ---------- firewall ---------- */
function firewallPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h3>Firewall</h3><div class="sub" id="fw-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn sm" id="fw-refresh">${icon('refresh', 15)} Refresh</button>
            <button class="btn sm primary" id="fw-add">${icon('plus', 15)} Add rule</button>
          </div>
        </div>
        <div id="fw-list">${loadingBlock()}</div>
      </div>`;
}

function firewallSummaryText(data) {
  if (!data.available) return 'UFW is not available';
  return `${data.active ? 'Active' : 'Inactive'} · ${data.rules.length} rule${data.rules.length === 1 ? '' : 's'}`;
}

function firewallUnavailableHtml() {
  return emptyState('shield', 'UFW unavailable', 'The ufw command is not installed or the firewall service is not reachable.');
}

function firewallListHtml(data) {
  return `
        <div class="card-pad" style="border-bottom:1px solid var(--border);display:flex;align-items:center;gap:12px;flex-wrap:wrap">
          <label class="switch" title="Enable or disable UFW">
            <input type="checkbox" id="fw-enabled" ${data.active ? 'checked' : ''}><span class="track"></span>
          </label>
          <span class="sub">${data.active ? 'Firewall is enabled' : 'Firewall is disabled — all traffic is allowed'}</span>
        </div>
        ${data.rules.length ? `<div class="table-wrap"><table class="data">
          <thead><tr><th>#</th><th>To</th><th>Action</th><th>From</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>${data.rules.map((r) => `
            <tr>
              <td class="sub num">${r.number}</td>
              <td class="mono">${esc(r.to)}</td>
              <td>${badge(esc(r.action), /ALLOW|LIMIT/.test(r.action) ? 'green' : 'red')}</td>
              <td class="mono">${esc(r.from)}${r.comment ? `<div class="cell-sub">${esc(r.comment)}</div>` : ''}</td>
              <td><div class="row-actions"><button class="btn sm danger" data-del="${r.number}">${icon('trash', 14)}</button></div></td>
            </tr>`).join('')}</tbody>
        </table></div>` : emptyState('shield', 'No rules', 'The firewall has no rules yet.')}`;
}

function firewallAddBodyHtml() {
  return `
          <div class="form-error" id="fw-form-error" hidden></div>
          <div class="field"><label for="fw-port">Port or range</label><input class="input" id="fw-port" placeholder="8080 or 3000:3010" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="fw-proto">Protocol</label><select class="input" id="fw-proto"><option value="tcp">TCP</option><option value="udp">UDP</option><option value="any">Any</option></select></div>
          <div class="field"><label for="fw-action">Action</label><select class="input" id="fw-action"><option value="allow">Allow</option><option value="deny">Deny</option><option value="limit">Limit</option><option value="reject">Reject</option></select></div>
          <div class="field"><label for="fw-from">From <span class="muted">(optional IP or CIDR)</span></label><input class="input" id="fw-from" placeholder="any" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="fw-comment">Comment <span class="muted">(optional)</span></label><input class="input" id="fw-comment" placeholder="App port"></div>`;
}
