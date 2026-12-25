/* ============================================================
   RSPanel view: alerts page templates.
   ============================================================ */

/* ---------- alerts ---------- */
function alertsPageHtml() {
  return `
      <div class="page-head">
        <div><h2>Alerts</h2><div class="sub" id="al-summary">Loading…</div></div>
        <div class="toolbar">
          <button class="btn sm" id="al-run">${icon('refresh', 15)} Check now</button>
        </div>
      </div>
      <div id="al-active">${loadingBlock()}</div>
      <div class="card">
        <div class="card-head"><div><h2>Rules</h2><div class="sub">Thresholds and notification channels</div></div></div>
        <div class="card-pad" id="al-settings"></div>
      </div>
      <div class="card">
        <div class="card-head"><div><h2>History</h2><div class="sub">Open and resolved alerts</div></div></div>
        <div id="al-history">${loadingBlock()}</div>
      </div>`;
}

function alertsActiveHtml(alerts) {
  if (!alerts.length) {
    return `<div class="card"><div class="card-pad"><span class="attn-flag ok">${icon('check', 15)}No open alerts</span> <span class="sub">Every configured rule is within threshold.</span></div></div>`;
  }
  const rows = alerts.map((a) => `
      <div class="alert-row ${esc(a.severity)}">
        <div class="alert-main">
          <b>${esc(a.title)}</b>
          <span class="sub">${esc(a.detail || '')}</span>
        </div>
        <div class="alert-meta">
          <span class="sub mono" title="${esc(a.ts)}">${esc(fmtTime(a.ts))}</span>
          <button class="btn sm" data-al-resolve="${esc(a.key)}">Resolve</button>
        </div>
      </div>`).join('');
  return `<div class="card"><div class="alert-list">${rows}</div></div>`;
}

function alertsHistoryHtml(history) {
  if (!history.length) return emptyState('bell', 'No alerts yet', 'When a rule triggers, it appears here.');
  const rows = history.map((a) => `
      <tr>
        <td class="sub mono" title="${esc(a.ts)}">${esc(fmtTime(a.ts))}</td>
        <td>${badge(a.severity, a.severity === 'critical' ? 'red' : a.severity === 'warning' ? 'amber' : '')}</td>
        <td><div class="cell-title">${esc(a.title)}</div><div class="cell-sub">${esc(a.detail || '')}</div></td>
        <td>${a.resolved_at ? badge('resolved', 'green') : badge('open', 'red')}</td>
        <td class="sub mono">${a.resolved_at ? esc(fmtTime(a.resolved_at)) : '—'}</td>
      </tr>`).join('');
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Opened</th><th>Severity</th><th>Alert</th><th>State</th><th>Resolved</th></tr></thead>
        <tbody>${rows}</tbody></table></div>`;
}

function alertsSettingsHtml(s) {
  return `
      <div class="form-error" id="al-error" hidden></div>
      <div class="form-grid">
        <div class="field"><label for="al-enabled">Alerts</label>
          <label class="switch"><input type="checkbox" id="al-enabled" ${s.enabled ? 'checked' : ''}><span class="track"></span><span>${s.enabled ? 'Enabled' : 'Disabled'}</span></label>
        </div>
        <div class="field"><label for="al-disk">Disk threshold (%)</label>
          <input class="input" id="al-disk" type="number" min="50" max="99" step="1" value="${s.disk_percent}"></div>
        <div class="field"><label for="al-mem">Memory threshold (%)</label>
          <input class="input" id="al-mem" type="number" min="50" max="99" step="1" value="${s.memory_percent}"></div>
        <div class="field"><label for="al-load">Load per core</label>
          <input class="input" id="al-load" type="number" min="0.5" max="64" step="0.5" value="${s.load_per_core}"></div>
        <div class="field"><label for="al-cert">Certificate expiry (days)</label>
          <input class="input" id="al-cert" type="number" min="1" max="90" step="1" value="${s.cert_days}"></div>
        <div class="field"><label for="al-ssh">SSH failures in 10 min</label>
          <input class="input" id="al-ssh" type="number" min="5" max="10000" step="1" value="${s.ssh_failures_10m}"></div>
        <div class="field"><label for="al-webhook">Webhook URL <span class="muted">(optional)</span></label>
          <input class="input mono" id="al-webhook" value="${esc(s.webhook_url)}" placeholder="https://hooks.example.com/..." autocomplete="off" spellcheck="false"></div>
        <div class="field"><label for="al-email">Email <span class="muted">(optional, local MTA)</span></label>
          <input class="input mono" id="al-email" value="${esc(s.email)}" placeholder="ops@example.com" autocomplete="off" spellcheck="false"></div>
        <div class="field"><label for="al-interval">Check every (seconds)</label>
          <input class="input" id="al-interval" type="number" min="30" max="3600" step="10" value="${s.interval_secs}"></div>
        <div class="field"><label for="al-resolve">Notify when resolved</label>
          <label class="switch"><input type="checkbox" id="al-resolve" ${s.notify_on_resolve ? 'checked' : ''}><span class="track"></span><span>${s.notify_on_resolve ? 'Yes' : 'No'}</span></label>
        </div>
      </div>
      <div class="toolbar" style="margin-top:14px">
        <button class="btn primary" id="al-save">${icon('check', 15)} Save rules</button>
        <button class="btn" id="al-test">${icon('bell', 15)} Send test notification</button>
      </div>`;
}
