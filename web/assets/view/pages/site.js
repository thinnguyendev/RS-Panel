/* ============================================================
   RSPanel view: per-site settings page (/site/:name) templates.
   ============================================================ */

/* ---------- per-site settings ---------- */
const SITE_STATE_COPY = {
  active: {
    label: 'Active',
    text: 'The website is served normally.',
    tone: 'green',
  },
  suspended: {
    label: 'Suspended',
    text: 'Visitors get a 503 “Site suspended” page. The Nginx configuration is kept and restored when you reactivate.',
    tone: 'amber',
  },
  maintenance: {
    label: 'Maintenance',
    text: 'Visitors get a 503 page with your message and a Retry-After header. Good for upgrades and migrations.',
    tone: 'amber',
  },
};

function siteSettingsPageHtml() {
  return `
      <div class="page-head">
        <div>
          <div class="crumb"><a href="#/sites">${icon('arrow_up', 12)} All websites</a></div>
        </div>
        <div class="toolbar">
          <button class="btn sm" id="ss-vhost">${icon('code', 14)} Nginx config</button>
          <button class="btn sm" id="ss-logs">${icon('file', 14)} Logs</button>
          <button class="btn sm" id="ss-reload">${icon('refresh', 14)} Refresh</button>
        </div>
      </div>
      <div id="ss-body">${loadingBlock()}</div>`;
}

function ssStatusHtml(d) {
  const s = d.site;
  const st = d.status || {};
  const copy = SITE_STATE_COPY[s.state] || SITE_STATE_COPY.active;
  return `
      <div class="card">
        <div class="card-pad">
          <div class="kv"><span>Availability</span><b>${badge(copy.label, copy.tone)}</b></div>
          <div class="kv"><span>Type</span><b>${esc(siteFacts(s))}</b></div>
          <div class="kv"><span>Document root</span><b class="mono">${esc(s.root)}${d.root_exists === false ? ' ' + badge('Missing', 'amber') : ''}</b></div>
          <div class="kv"><span>Aliases</span><b class="mono">${esc((s.aliases || []).join(', ') || '—')}</b></div>
          <div class="kv"><span>HTTPS</span><b>${s.ssl ? (st.cert ? `Let's Encrypt · ${st.cert.days_left} days left` : 'Enabled') : 'Off'}</b></div>
          <div class="kv"><span>Nginx vhost</span><b class="mono">${esc(d.vhost?.path || '')}${d.vhost?.exists ? '' : ' ' + badge('Missing', 'red')}</b></div>
          <div class="sub" style="margin-top:10px">${esc(copy.text)}</div>
        </div>
      </div>`;
}

function ssStateHtml(s) {
  const active = s.state === 'active';
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>Pause or serve</h2><div class="sub">Suspend the site, put it in maintenance mode, or serve it again</div></div>
        </div>
        <div class="card-pad">
          <div class="segmented" id="ss-state-seg" role="group" aria-label="Site state">
            <button data-state="active" class="${s.state === 'active' ? 'active' : ''}">Active</button>
            <button data-state="maintenance" class="${s.state === 'maintenance' ? 'active' : ''}">Maintenance</button>
            <button data-state="suspended" class="${s.state === 'suspended' ? 'active' : ''}">Suspended</button>
          </div>
          <div id="ss-maintenance-fields" ${s.state === 'maintenance' ? '' : 'hidden'} style="margin-top:14px">
            <div class="field">
              <label for="ss-message">Maintenance message <span class="muted">(shown to visitors)</span></label>
              <textarea class="input" id="ss-message" rows="3" maxlength="500" placeholder="We are upgrading the site. Please check back soon.">${esc(s.maintenance_message || '')}</textarea>
              <div class="hint">Up to 500 characters. A 503 status and a Retry-After header are sent while maintenance is on.</div>
            </div>
          </div>
          <div class="form-error" id="ss-state-error" hidden></div>
          <div class="toolbar" style="margin-top:14px">
            <button class="btn primary" id="ss-state-apply">${active ? 'Apply state' : 'Save state'}</button>
            ${active ? '' : '<span class="sub">The site currently returns 503 to all visitors.</span>'}
          </div>
        </div>
      </div>`;
}

function ssAliasesHtml(s) {
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>Hostnames</h2><div class="sub">Additional domains served by this site</div></div>
        </div>
        <div class="card-pad">
          <div class="form-error" id="ss-alias-error" hidden></div>
          <form id="ss-alias-form" class="domain-form" novalidate>
            <div class="field">
              <label for="ss-aliases">Aliases <span class="muted">(comma separated)</span></label>
              <input class="input mono" id="ss-aliases" value="${esc((s.aliases || []).join(', '))}" placeholder="www.example.com" autocomplete="off" spellcheck="false">
              <div class="hint">${s.managed ? 'RSPanel rewrites the vhost server_name lines.' : 'For imported sites only the server_name lines are rewritten; your custom configuration is kept.'}</div>
            </div>
            <button class="btn primary" type="submit">Save hostnames</button>
          </form>
        </div>
      </div>`;
}

function ssConfigHtml(s) {
  if (!s.managed) {
    return `<div class="card">
      <div class="card-head"><div><h2>Site configuration</h2><div class="sub">Imported site</div></div></div>
      <div class="card-pad">
        <p class="sub" style="margin:0">This website was imported from an existing Nginx configuration, so its vhost is not rewritten by RSPanel — editing the type, document root or extra directives here could discard custom rules. Changing availability and hostnames is safe and supported above. To convert it to a fully managed site, delete it (the vhost is backed up) and add it again.</p>
      </div>
    </div>`;
  }
  return `
      <div class="card">
        <div class="card-head">
          <div><h2>Site configuration</h2><div class="sub">Document root, type and Nginx options</div></div>
        </div>
        <div class="card-pad">
          <div class="form-error" id="ss-config-error" hidden></div>
          ${siteFormBodyHtml(s, false, true)}
          <div class="toolbar" style="margin-top:14px">
            <button class="btn primary" id="ss-config-save">Save changes</button>
          </div>
        </div>
      </div>`;
}

function ssDangerHtml(s, d) {
  const backupNote = d.vhost_backups?.length
    ? `Previous vhost copies are kept in the data directory (${esc(d.vhost_backups.length)}).`
    : '';
  return `
      <div class="card danger-zone">
        <div class="card-head">
          <div><h2>Delete website</h2><div class="sub">Remove the Nginx vhost and this site's panel entry</div></div>
        </div>
        <div class="card-pad">
          <p class="sub" style="margin:0 0 12px">
            The vhost file is backed up before removal. ${s.managed ? 'Its certificate directory is removed too.' : 'Certificate files are left in place for imported sites.'}
            ${backupNote}
          </p>
          <div class="toolbar">
            <button class="btn danger" id="ss-delete">${icon('trash', 15)} Delete website</button>
            <label class="switch">
              <input type="checkbox" id="ss-delete-files"><span class="track"></span>
              <span>Also delete the document root</span>
            </label>
          </div>
        </div>
      </div>`;
}
