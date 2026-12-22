/* ============================================================
   RSPanel presenter: firewall controller.
   ============================================================ */

/* ---------- firewall ---------- */
registerView('/firewall', {
  title: 'Firewall',
  subtitle: 'UFW rules protecting this server',
  async render(root) {
    root.innerHTML = firewallPageHtml();

    let data = { available: false, active: false, rules: [] };

    const render = () => {
      if (!data.available) {
        $('#fw-summary').textContent = firewallSummaryText(data);
        $('#fw-list').innerHTML = firewallUnavailableHtml();
        return;
      }
      $('#fw-summary').textContent = firewallSummaryText(data);
      $('#fw-list').innerHTML = firewallListHtml(data);

      $('#fw-enabled').onchange = async (e) => {
        const want = e.target.checked;
        if (!want && !(await confirmDialog({ title: 'Disable firewall', message: 'Disabling UFW removes all port filtering. Continue?', confirmLabel: 'Disable firewall', danger: true }))) { e.target.checked = true; return; }
        try { await POST('/api/firewall/toggle', { enabled: want }); toast(`Firewall ${want ? 'enabled' : 'disabled'}`); await load(); }
        catch (err) { toast(err.message, 'error'); await load(); }
      };
      $$('#fw-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          if (!(await confirmDialog({ title: 'Delete rule', message: `Delete firewall rule #${b.dataset.del}?`, confirmLabel: 'Delete rule', danger: true }))) return;
          try { await DEL(`/api/firewall/rules/${b.dataset.del}`); toast('Rule deleted'); await load(); }
          catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const addModal = () => {
      const modal = openModal({
        title: 'Add firewall rule',
        icon: 'shield',
        body: firewallAddBodyHtml(),
        foot: `<button class="btn" data-close>Cancel</button><button class="btn primary" id="fw-save">Add rule</button>`,
      });
      $('#fw-save').onclick = async () => {
        try {
          await POST('/api/firewall/rules', {
            port: $('#fw-port').value.trim(), protocol: $('#fw-proto').value, action: $('#fw-action').value,
            from: $('#fw-from').value.trim(), comment: $('#fw-comment').value.trim(),
          });
          modal.close();
          toast('Rule added');
          await load();
        } catch (e) {
          const err = $('#fw-form-error');
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        data = await GET('/api/firewall');
        render();
      } catch (e) { $('#fw-list').innerHTML = errorBlock(e.message); $('#fw-summary').textContent = 'Failed to load firewall'; }
    };

    $('#fw-refresh').onclick = load;
    $('#fw-add').onclick = addModal;
    await load();
  },
});
