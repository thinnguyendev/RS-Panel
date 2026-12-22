/* ============================================================
   RSPanel presenter: reverse proxy (domains) controller.
   ============================================================ */

/* ---------- domains ---------- */
registerView('/domains', {
  title: 'Reverse Proxy (Caddy)',
  subtitle: 'Caddy reverse proxy — optional, for hosts where Caddy is installed',
  async render(root) {
    root.innerHTML = domainsPageHtml();

    let domains = [];
    let filter = '';

    const error = (msg) => {
      const el = $('#dom-error');
      el.hidden = !msg;
      el.innerHTML = msg ? `${icon('alert', 16)}<span>${esc(msg)}</span>` : '';
    };

    const render = () => {
      const q = filter.trim().toLowerCase();
      const list = q ? domains.filter((d) => d.host.includes(q) || d.upstream.toLowerCase().includes(q)) : domains;
      $('#dom-summary').textContent = domainsSummaryText(domains);
      if (!domains.length) {
        $('#dom-list').innerHTML = domainsEmptyHtml();
        return;
      }
      if (!list.length) {
        $('#dom-list').innerHTML = domainsNoMatchHtml(q);
        return;
      }
      $('#dom-list').innerHTML = domainsTableHtml(list);

      $$('#dom-list [data-check]').forEach((b) => {
        b.onclick = async () => {
          b.disabled = true;
          const old = b.innerHTML;
          b.innerHTML = `<span class="spinner"></span>`;
          try { await POST(`/api/domains/${b.dataset.check}/check`); await load(); }
          catch (e) { toast(e.message, 'error'); }
          if (b.isConnected) { b.disabled = false; b.innerHTML = old; }
        };
      });
      $$('#dom-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          const d = domains.find((x) => String(x.id) === b.dataset.del);
          const ok = await confirmDialog({
            title: 'Delete domain',
            message: `Remove ${d?.host || 'this domain'} from RSPanel and reload Caddy? The upstream service is not affected.`,
            confirmLabel: 'Delete domain', danger: true,
          });
          if (!ok) return;
          try { await DEL(`/api/domains/${b.dataset.del}`); toast('Domain deleted'); await load(); }
          catch (e) { toast(e.message, 'error'); }
        };
      });
      $$('#dom-list [data-hist]').forEach((b) => {
        b.onclick = async () => {
          try {
            const d = domains.find((x) => String(x.id) === b.dataset.hist);
            const h = await GET(`/api/domains/${b.dataset.hist}/history`);
            openModal({
              title: d ? `Check history · ${d.host}` : 'Check history',
              icon: 'history',
              wide: true,
              body: domainsHistoryTableHtml(h.history || []),
            });
          } catch (e) { toast(e.message, 'error'); }
        };
      });
      $$('#dom-list [data-edit]').forEach((b) => {
        b.onclick = () => {
          const d = domains.find((x) => String(x.id) === b.dataset.edit);
          if (!d) return;
          const modal = openModal({
            title: `Edit ${d.host}`,
            icon: 'edit',
            body: domainsEditBodyHtml(d),
            foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="edit-save">Save changes</button>`,
          });
          $('#edit-save', modal.el).onclick = async () => {
            const err = $('#edit-error', modal.el);
            err.hidden = true;
            try {
              await PUT(`/api/domains/${d.id}`, {
                upstream: $('#edit-upstream', modal.el).value.trim(),
                tls: $('#edit-tls', modal.el).checked,
                enabled: $('#edit-enabled', modal.el).checked,
              });
              toast('Domain updated');
              modal.close();
              await load();
            } catch (e) {
              err.hidden = false;
              err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
            }
          };
        };
      });
    };

    const load = async () => {
      const data = await GET('/api/domains');
      domains = data.domains || [];
      render();
    };

    $('#dom-form').onsubmit = async (e) => {
      e.preventDefault();
      error('');
      const f = new FormData(e.target);
      const host = String(f.get('host')).trim().toLowerCase();
      const upstream = String(f.get('upstream')).trim();
      if (!host || !upstream) { error('Enter both a domain and an upstream.'); return; }
      const btn = $('button[type=submit]', e.target);
      btn.disabled = true;
      const old = btn.innerHTML;
      btn.innerHTML = `<span class="spinner"></span> Adding…`;
      try {
        const r = await POST('/api/domains', { host, upstream, tls: !!f.get('tls') });
        if (r.caddy_synced === false) toast(`Domain added, but Caddy reload failed: ${r.caddy_error || 'unknown error'}`, 'error', 8000);
        else toast('Domain added and Caddy reloaded');
        e.target.reset();
        e.target.querySelector('[name=tls]').checked = true;
        await load();
      } catch (ex) {
        error(ex.message);
      } finally {
        btn.disabled = false;
        btn.innerHTML = old;
      }
    };
    $('#dom-search').oninput = debounce((e) => { filter = e.target.value; render(); }, 120);
    $('#sync-btn').onclick = async () => {
      const btn = $('#sync-btn');
      btn.disabled = true;
      const old = btn.innerHTML;
      btn.innerHTML = `<span class="spinner"></span> Syncing…`;
      try { await POST('/api/caddy/sync'); toast('Caddyfile regenerated and reloaded'); }
      catch (e) { toast(e.message, 'error'); }
      btn.disabled = false;
      btn.innerHTML = old;
    };

    await load();
  },
});
