/* ============================================================
   RSPanel presenter: Cloudflare DNS page controller.
   Standalone page: token setup, zone picker, record CRUD, site sync.
   ============================================================ */

/* ---------- cloudflare ---------- */
registerView('/cloudflare', {
  title: 'Cloudflare',
  subtitle: 'Manage DNS records for your Cloudflare zones',
  async render(root) {
    root.innerHTML = cloudflarePageHtml();

    let state = null;        // /api/cloudflare response
    let zones = [];          // zone list
    let zone = null;         // selected { id, name }
    let records = [];


    /* ---------- token setup ---------- */
    const renderSetup = () => {
      const body = $('#cf-body');
      body.innerHTML = cfSetupHtml();
      const saveBtn = $('#cf-token-save');
      saveBtn.onclick = async () => {
        const err = $('#cf-token-error');
        err.hidden = true;
        const token = $('#cf-token').value.trim();
        if (!token) { err.hidden = false; err.textContent = 'Paste the API token first.'; return; }
        saveBtn.disabled = true;
        try {
          await POST('/api/cloudflare/token', { token });
          toast('Cloudflare token verified and saved');
          await load();
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
          saveBtn.disabled = false;
        }
      };
    };

    /* ---------- main page (token configured) ---------- */
    const renderMain = async () => {
      const body = $('#cf-body');
      let zonesHtml = '';
      if (zone) {
        zonesHtml = `<div class="card">
            <div class="card-head">
              <div><h2>Records · ${esc(zone.name)}</h2><div class="sub" id="cf-records-summary">${records.length} record${records.length === 1 ? '' : 's'}</div></div>
              <div class="toolbar">
                <button class="btn sm" id="cf-zones-back">${icon('arrow_up', 14)} All zones</button>
                <button class="btn sm primary" id="cf-record-add">${icon('plus', 14)} Add record</button>
              </div>
            </div>
            <div id="cf-records">${cfRecordsHtml(zone, records)}</div>
          </div>`;
      } else {
        zonesHtml = `<div class="card">
            <div class="card-head"><div><h2>Zones</h2><div class="sub">Pick a zone to see and edit its records</div></div></div>
            <div class="cf-zone-list" id="cf-zones">
              ${cfZonesHtml(zones, zone?.id)}
            </div>
          </div>`;
      }
      let siteRows = [];
      try { siteRows = (await GET('/api/cloudflare/sites')).sites || []; } catch { siteRows = []; }

      body.innerHTML = cfTokenStripHtml(state) + zonesHtml + `<div class="card">
          <div class="card-head"><div><h2>Managed sites</h2><div class="sub">Whether each website points at this server in Cloudflare</div></div></div>
          <div id="cf-sites">${cfSitesHtml(siteRows)}</div>
        </div>`;

      $('#cf-token-clear').onclick = clearToken;
      $$('#cf-zones [data-cf-zone]').forEach((b) => {
        b.onclick = async () => {
          zone = { id: b.dataset.cfZone, name: b.dataset.cfZoneName };
          try {
            records = (await GET(`/api/cloudflare/records?zone=${encodeURIComponent(zone.id)}`)).records || [];
          } catch (e) {
            toast(e.message, 'error');
            records = [];
          }
          await renderMain();
        };
      });
      const back = $('#cf-zones-back');
      if (back) back.onclick = () => { zone = null; renderMain(); };
      const addBtn = $('#cf-record-add');
      if (addBtn) addBtn.onclick = () => recordModal(null);
      $$('#cf-records [data-cf-edit]').forEach((b) => {
        b.onclick = () => recordModal(records.find((r) => r.id === b.dataset.cfEdit));
      });
      $$('#cf-records [data-cf-del]').forEach((b) => {
        b.onclick = async () => {
          const rec = records.find((r) => r.id === b.dataset.cfDel);
          if (!(await confirmDialog({
            title: 'Delete DNS record',
            message: `Delete ${rec ? `${rec.type} ${rec.name} → ${rec.content}` : 'this record'} from Cloudflare?`,
            confirmLabel: 'Delete record', danger: true,
          }))) return;
          try {
            await DEL(`/api/cloudflare/records/${encodeURIComponent(zone.id)}/${encodeURIComponent(b.dataset.cfDel)}`);
            toast('Record deleted');
            records = (await GET(`/api/cloudflare/records?zone=${encodeURIComponent(zone.id)}`)).records || [];
            await renderMain();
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
            await load();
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
        zone = null; zones = []; records = []; state = null;
        toast('Cloudflare token removed');
        await load();
      } catch (e) { toast(e.message, 'error'); }
    };

    const recordModal = (rec) => {
      const modal = openModal({
        title: rec ? `Edit ${rec.type} record` : `Add record · ${zone.name}`,
        icon: 'globe',
        wide: true,
        body: cfRecordBodyHtml(rec, zone.name),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="cf-record-save">${rec ? 'Save' : 'Add record'}</button>`,
      });
      const err = $('#cf-record-error', modal.el);
      $('#cf-record-save', modal.el).onclick = async () => {
        err.hidden = true;
        const priority = $('#cf-r-priority', modal.el).value.trim();
        const body = {
          zone_id: zone.id,
          zone_name: zone.name,
          type: $('#cf-r-type', modal.el).value,
          name: $('#cf-r-name', modal.el).value.trim(),
          content: $('#cf-r-content', modal.el).value.trim(),
          ttl: Number($('#cf-r-ttl', modal.el).value) || 1,
          proxied: $('#cf-r-proxied', modal.el).checked,
          priority: priority === '' ? null : Number(priority),
          comment: '',
        };
        try {
          if (rec) await PUT(`/api/cloudflare/records/${encodeURIComponent(zone.id)}/${encodeURIComponent(rec.id)}`, body);
          else await POST('/api/cloudflare/records', body);
          modal.close();
          toast(rec ? 'Record updated' : 'Record added');
          records = (await GET(`/api/cloudflare/records?zone=${encodeURIComponent(zone.id)}`)).records || [];
          await renderMain();
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    /* ---------- page load ---------- */
    const load = async () => {
      try {
        state = await GET('/api/cloudflare');
        if (!state.configured || !state.verified) {
          $('#cf-summary').textContent = state.configured
            ? 'The saved token is not accepted by Cloudflare'
            : 'No Cloudflare token configured yet';
          renderSetup();
          return;
        }
        try { zones = (await GET('/api/cloudflare/zones')).zones || []; } catch { zones = []; }
        if (zone && !zones.some((z) => z.id === zone.id)) zone = null;
        $('#cf-summary').textContent = `${zones.length} zone${zones.length === 1 ? '' : 's'} · token ${state.token_hint || ''} · ${state.status || 'active'}`;
        if (zone) {
          try { records = (await GET(`/api/cloudflare/records?zone=${encodeURIComponent(zone.id)}`)).records || []; } catch { records = []; }
        }
        await renderMain();
      } catch (e) {
        $('#cf-body').innerHTML = errorBlock(e.message);
      }
    };

    $('#cf-refresh').onclick = load;
    await load();
  },
});
