/* ============================================================
   RSPanel presenter: SSL certificates controller.
   ============================================================ */

/* ---------- SSL ---------- */
registerView('/ssl', {
  title: 'SSL Certificates',
  subtitle: "Let's Encrypt certificates for websites, issued with acme.sh",
  async render(root) {
    root.innerHTML = sslPageHtml();

    let data = { sites: [], acme: [] };
    let filter = '';

    const render = () => {
      const rows = data.sites.filter((s) => {
        const c = s.status?.cert;
        return !filter || s.name.includes(filter) || (c?.sans || []).some((x) => x.includes(filter));
      });
      $('#ssl-summary').textContent = sslSummaryText(data.sites);
      if (!rows.length) {
        $('#ssl-list').innerHTML = sslEmptyHtml();
        return;
      }
      $('#ssl-list').innerHTML = sslTableHtml(rows);
      $$('#ssl-list [data-issue]').forEach((b) => {
        b.onclick = async () => {
          const name = b.dataset.issue;
          b.disabled = true;
          const old = b.innerHTML;
          b.innerHTML = '<span class="spinner"></span>';
          try {
            await POST(`/api/sites/${encodeURIComponent(name)}/ssl/issue`, {});
            toast('Certificate issued and installed');
            await load();
          } catch (e) {
            toast(e.message, 'error', 9000);
            b.disabled = false;
            if (b.isConnected) b.innerHTML = old;
          }
        };
      });
      $$('#ssl-list [data-upload]').forEach((b) => { b.onclick = () => uploadModal(b.dataset.upload); });
    };

    const uploadModal = (name) => {
      const modal = openModal({
        title: `Upload certificate · ${name}`,
        icon: 'upload',
        wide: true,
        body: sslUploadBodyHtml(),
        foot: `<button class="btn" data-close>Cancel</button><button class="btn primary" id="cert-save">Install certificate</button>`,
      });
      $('#cert-save').onclick = async () => {
        try {
          await POST(`/api/sites/${encodeURIComponent(name)}/ssl/cert`, { fullchain: $('#cert-chain').value, key: $('#cert-key').value });
          modal.close();
          toast('Certificate installed');
          await load();
        } catch (e) {
          const err = $('#cert-error');
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        data = await GET('/api/ssl');
        render();
        $('#acme-list').innerHTML = sslAcmeHtml(data.acme || []);
      } catch (e) { $('#acme-list').innerHTML = errorBlock(e.message); }
    };

    $('#ssl-renew').onclick = async () => {
      const btn = $('#ssl-renew');
      btn.disabled = true;
      try {
        await POST('/api/ssl/renew', {});
        toast('Renewal completed');
        await load();
      } catch (e) { toast(e.message, 'error', 9000); }
      btn.disabled = false;
    };
    $('#ssl-upload').onclick = () => {
      const first = data.sites.find((s) => s.ssl) || data.sites[0];
      if (!first) { toast('Add a website first', 'error'); return; }
      uploadModal(first.name);
    };

    await load();
  },
});
