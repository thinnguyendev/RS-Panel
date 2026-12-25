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
