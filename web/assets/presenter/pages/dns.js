/* ============================================================
   RSPanel presenter: DNS tools controller.
   ============================================================ */

/* ---------- dns ---------- */
registerView('/dns', {
  title: 'DNS',
  subtitle: 'Record lookups, propagation, site DNS health and hosts file',
  async render(root) {
    root.innerHTML = dnsPageHtml();

    let propagation = null;

    const runLookup = async (name, type, server) => {
      if (!name) return;
      try {
        const r = await GET(`/api/dns/lookup?name=${encodeURIComponent(name)}&type=${encodeURIComponent(type)}${server ? `&server=${encodeURIComponent(server)}` : ''}`);
        $('#dns-lookup-result').innerHTML = dnsLookupHtml(r);
        propagation = await GET(`/api/dns/propagate?name=${encodeURIComponent(name)}&type=${encodeURIComponent(type)}`);
        $('#dns-propagation').innerHTML = dnsPropagationHtml(propagation);
      } catch (e) {
        $('#dns-lookup-result').innerHTML = errorBlock(e.message);
      }
    };

    $('#dns-lookup-form').onsubmit = (e) => {
      e.preventDefault();
      runLookup($('#dns-name').value.trim(), $('#dns-type').value, $('#dns-server').value.trim());
    };

    $('#dns-check-sites').onclick = async () => {
      const btn = $('#dns-check-sites');
      btn.disabled = true;
      $('#dns-sites').innerHTML = loadingBlock('Checking DNS for every site…');
      try {
        const r = await GET('/api/dns/sites');
        $('#dns-sites').innerHTML = dnsSitesHtml(r.sites || []);
      } catch (e) { $('#dns-sites').innerHTML = errorBlock(e.message); }
      btn.disabled = false;
    };

    const loadHosts = async () => {
      try {
        const cfg = await GET('/api/dns/hosts');
        $('#dns-hosts-path').textContent = cfg.hosts_path || '/etc/hosts';
        $('#dns-hosts').innerHTML = dnsHostsHtml(cfg);
        $('#dns-resolv').innerHTML = dnsResolvHtml(cfg);
      } catch (e) { $('#dns-hosts').innerHTML = errorBlock(e.message); }
    };

    $('#dns-hosts-add').onclick = () => {
      const modal = openModal({
        title: 'Add hosts entry',
        icon: 'globe',
        body: dnsHostsAddBodyHtml(),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="dns-hosts-save">Add entry</button>`,
      });
      const err = $('#dns-hosts-error', modal.el);
      $('#dns-hosts-save', modal.el).onclick = async () => {
        err.hidden = true;
        try {
          await POST('/api/dns/hosts', {
            ip: $('#dns-hosts-ip', modal.el).value.trim(),
            names: $('#dns-hosts-names', modal.el).value.trim(),
          });
          modal.close();
          toast('Hosts entry added');
          await loadHosts();
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    // ---------- Cloudflare tab ----------
    let cfZones = [];
    let cfZone = null; // { id, name }
    let cfRecords = [];

    const renderCf = async () => {
      const box = $('#dns-cloudflare');
      const st = await GET('/api/cloudflare').catch(() => null);
      if (!st || !st.configured || !st.verified) {
        box.innerHTML = cfTokenHtml(st);
        const saveBtn = $('#cf-token-save');
        if (saveBtn) {
          saveBtn.onclick = async () => {
            const err = $('#cf-token-error');
            err.hidden = true;
            const token = $('#cf-token').value.trim();
            if (!token) { err.hidden = false; err.textContent = 'Paste the API token first.'; return; }
            saveBtn.disabled = true;
            try {
              await POST('/api/cloudflare/token', { token });
              toast('Cloudflare token verified and saved');
              await renderCf();
            } catch (e) {
              err.hidden = false;
              err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
              saveBtn.disabled = false;
            }
          };
        }
        if (st && st.configured && !st.verified) {
          const clearBtn = $('#cf-token-clear');
          if (clearBtn) clearBtn.onclick = clearToken;
        }
        return;
      }
      // Verified: zones + records + site sync
      try { cfZones = (await GET('/api/cloudflare/zones')).zones || []; } catch { cfZones = []; }
      let recordsBlock = '';
      if (cfZone) {
        try {
          cfRecords = (await GET(`/api/cloudflare/records?zone=${encodeURIComponent(cfZone.id)}`)).records || [];
        } catch (e) { cfRecords = []; }
        recordsBlock = `<div class="card">
            <div class="card-head">
              <div><h2>Records · ${esc(cfZone.name)}</h2><div class="sub">${cfRecords.length} record${cfRecords.length === 1 ? '' : 's'} in this zone</div></div>
              <div class="toolbar">
                <button class="btn sm" id="cf-zone-back">${icon('arrow_up', 14)} Zones</button>
                <button class="btn sm primary" id="cf-record-add">${icon('plus', 14)} Add record</button>
              </div>
            </div>
            <div id="cf-records">${cfRecordsHtml(cfZone.name, cfRecords)}</div>
          </div>`;
      } else {
        recordsBlock = `<div class="card">
            <div class="card-head"><div><h2>Zones</h2><div class="sub">Pick a zone to manage its DNS records</div></div></div>
            <div id="cf-zones">${cfZonesHtml(cfZones)}</div>
          </div>`;
      }
      let siteRows = [];
      try { siteRows = (await GET('/api/cloudflare/sites')).sites || []; } catch { siteRows = []; }
      box.innerHTML = cfTokenHtml(st)
        + recordsBlock
        + `<div class="card">
            <div class="card-head"><div><h2>Managed sites</h2><div class="sub">Check that each website points at this server in Cloudflare</div></div></div>
            <div id="cf-sites">${cfSitesHtml(siteRows)}</div>
          </div>`;
      $('#cf-token-clear').onclick = clearToken;
      $$('#cf-zones [data-cf-zone]').forEach((b) => {
        b.onclick = () => {
          cfZone = { id: b.dataset.cfZone, name: b.dataset.cfZoneName };
          renderCf();
        };
      });
      const back = $('#cf-zone-back');
      if (back) back.onclick = () => { cfZone = null; renderCf(); };
      const addBtn = $('#cf-record-add');
      if (addBtn) addBtn.onclick = () => cfRecordModal(null);
      $$('#cf-records [data-cf-edit]').forEach((b) => {
        b.onclick = () => cfRecordModal(cfRecords.find((r) => r.id === b.dataset.cfEdit));
      });
      $$('#cf-records [data-cf-del]').forEach((b) => {
        b.onclick = async () => {
          const rec = cfRecords.find((r) => r.id === b.dataset.cfDel);
          if (!(await confirmDialog({
            title: 'Delete DNS record',
            message: `Delete ${rec ? `${rec.type} ${rec.name} → ${rec.content}` : 'this record'} from Cloudflare?`,
            confirmLabel: 'Delete record', danger: true,
          }))) return;
          try {
            await DEL(`/api/cloudflare/records/${encodeURIComponent(cfZone.id)}/${encodeURIComponent(b.dataset.cfDel)}`);
            toast('Record deleted');
            renderCf();
          } catch (e) { toast(e.message, 'error'); }
        };
      });
      $$('#cf-sites [data-cf-fix]').forEach((b) => {
        b.onclick = async () => {
          const domain = b.dataset.cfFix;
          if (!(await confirmDialog({
            title: 'Update Cloudflare A record',
            message: `Create or update the A record for ${domain} so it points at this server's public IP?`,
            confirmLabel: 'Update record',
          }))) return;
          b.disabled = true;
          try {
            const r = await POST('/api/cloudflare/site/ensure', { domain });
            toast(r.changed ? `${r.name} → ${r.content}` : `${r.name} already points at ${r.content}`);
            await renderCf();
          } catch (e) { toast(e.message, 'error'); b.disabled = false; }
        };
      });
    };

    const clearToken = async () => {
      if (!(await confirmDialog({
        title: 'Remove Cloudflare token',
        message: 'Remove the saved Cloudflare API token from this panel? Existing DNS records are not touched.',
        confirmLabel: 'Remove token', danger: true,
      }))) return;
      try {
        await DEL('/api/cloudflare');
        cfZone = null;
        toast('Cloudflare token removed');
        renderCf();
      } catch (e) { toast(e.message, 'error'); }
    };

    const cfRecordModal = (rec) => {
      const modal = openModal({
        title: rec ? `Edit ${rec.type} record` : `Add record · ${cfZone.name}`,
        icon: 'globe',
        wide: true,
        body: cfRecordBodyHtml(rec, cfZone.name),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="cf-record-save">${rec ? 'Save' : 'Add record'}</button>`,
      });
      const err = $('#cf-record-error', modal.el);
      $('#cf-record-save', modal.el).onclick = async () => {
        err.hidden = true;
        const priority = $('#cf-r-priority', modal.el).value.trim();
        const body = {
          zone_id: cfZone.id,
          zone_name: cfZone.name,
          type: $('#cf-r-type', modal.el).value,
          name: $('#cf-r-name', modal.el).value.trim(),
          content: $('#cf-r-content', modal.el).value.trim(),
          ttl: Number($('#cf-r-ttl', modal.el).value) || 1,
          proxied: $('#cf-r-proxied', modal.el).checked,
          priority: priority === '' ? null : Number(priority),
          comment: '',
        };
        try {
          if (rec) await PUT(`/api/cloudflare/records/${encodeURIComponent(cfZone.id)}/${encodeURIComponent(rec.id)}`, body);
          else await POST('/api/cloudflare/records', body);
          modal.close();
          toast(rec ? 'Record updated' : 'Record added');
          await renderCf();
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    $$('#dns-tabs [data-dns-tab]').forEach((b) => {
      b.onclick = async () => {
        const tab = b.dataset.dnsTab;
        $$('#dns-tabs [data-dns-tab]').forEach((x) => x.classList.toggle('active', x === b));
        $('#dns-tools').hidden = tab !== 'tools';
        $('#dns-cloudflare').hidden = tab !== 'cloudflare';
        if (tab === 'cloudflare') await renderCf();
      };
    });

    await loadHosts();
    // Pre-fill with the first managed site and run an initial lookup.
    try {
      const s = await GET('/api/sites');
      const first = (s.sites || [])[0];
      if (first) {
        $('#dns-name').value = first.name;
        await runLookup(first.name, 'A', '');
      }
    } catch { /* ignore */ }
  },
});
