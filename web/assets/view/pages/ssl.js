/* ============================================================
   RSPanel view: SSL certificates page templates.
   ============================================================ */

/* ---------- SSL ---------- */
function sslPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>Certificates</h2><div class="sub" id="ssl-summary">Loading…</div></div>
          <div class="toolbar">
            <button class="btn sm" id="ssl-upload">${icon('upload', 15)} Upload certificate</button>
            <button class="btn sm" id="ssl-renew">${icon('refresh', 15)} Renew all</button>
          </div>
        </div>
        <div id="ssl-list">${loadingBlock()}</div>
      </div>
      <div class="card">
        <div class="card-head">
          <div><h2>acme.sh registrations</h2><div class="sub">Certificates already tracked by acme.sh on this server</div></div>
        </div>
        <div id="acme-list">${loadingBlock()}</div>
      </div>`;
}

function sslSummaryText(sites) {
  const certs = sites.filter((s) => s.status?.cert);
  const expiring = certs.filter((s) => s.status.cert.days_left <= 21).length;
  return certs.length
    ? `${certs.length} certificate${certs.length === 1 ? '' : 's'} · ${expiring ? `${expiring} expiring within 21 days` : 'all healthy'}`
    : 'No certificates found yet';
}

function sslEmptyHtml() {
  return emptyState('lock', 'No certificates', 'Enable HTTPS on a website and issue a certificate to see it here.');
}

function sslTableHtml(rows) {
  return `
        <div class="table-wrap">
        <table class="data">
          <thead><tr><th>Website</th><th>Certificate</th><th>Expires</th><th>Domains</th><th style="width:1%">Actions</th></tr></thead>
          <tbody>
          ${rows.map((s) => {
            const c = s.status?.cert;
            const sans = (c?.sans || []).join(', ');
            return `
            <tr>
              <td><div class="cell-title">${esc(s.name)}</div>${s.ssl_mode ? `<div class="cell-sub">${esc(s.ssl_mode)}</div>` : ''}</td>
              <td class="sub">${c ? esc(c.issuer || '') : badge('Not issued', 'red')}</td>
              <td>${c ? `${badge(`${c.days_left}d left`, certTone(c.days_left))}<div class="cell-sub" style="margin-top:4px">${esc(fmtTime(c.expires))}</div>` : '—'}</td>
              <td class="mono sub">${esc(sans || '—')}</td>
              <td>
                <div class="row-actions">
                  ${s.ssl
                    ? `<button class="btn sm primary" data-issue="${esc(s.name)}">${c ? icon('refresh', 14) : icon('lock', 14)} ${c ? 'Renew' : 'Issue'}</button>`
                    : (s.managed ? badge('HTTP only') : badge('Imported · no HTTPS', 'amber'))}
                  ${s.managed ? `<button class="btn sm" data-upload="${esc(s.name)}" title="Upload a custom certificate" aria-label="Upload a custom certificate">${icon('upload', 14)}</button>` : ''}
                </div>
              </td>
            </tr>`;
          }).join('')}
          </tbody>
        </table>
        </div>`;
}

function sslUploadBodyHtml() {
  return `
          <div class="form-error" id="cert-error" hidden></div>
          <div class="field"><label for="cert-chain">Certificate chain (PEM)</label>
            <textarea class="input mono" id="cert-chain" rows="7" placeholder="-----BEGIN CERTIFICATE-----"></textarea></div>
          <div class="field"><label for="cert-key">Private key (PEM)</label>
            <textarea class="input mono" id="cert-key" rows="5" placeholder="-----BEGIN PRIVATE KEY-----"></textarea></div>`;
}

function sslAcmeHtml(acme) {
  return acme.length
    ? `<div class="table-wrap"><table class="data">
              <thead><tr><th>Main domain</th><th>Key</th><th>CA</th><th>Created</th><th>Next renewal</th></tr></thead>
              <tbody>${acme.map((a) => `
                <tr><td class="cell-title">${esc(a.domain)}</td><td>${esc(a.key_length)}</td><td>${esc(a.ca)}</td><td class="sub">${esc(a.created)}</td><td class="sub">${esc(a.renew)}</td></tr>`).join('')}
              </tbody></table></div>`
    : emptyState('lock', 'No acme.sh entries', 'Issue a certificate from this page to register it with acme.sh.');
}
