/* ============================================================
   RSPanel presenter: alerts controller.
   ============================================================ */

/* ---------- alerts ---------- */
registerView('/alerts', {
  title: 'Alerts',
  subtitle: 'Threshold alerts, notifications and history',
  async render(root) {
    root.innerHTML = alertsPageHtml();

    let settings = null;
    let active = [];
    let history = [];

    const renderActive = () => {
      $('#al-summary').textContent = active.length
        ? `${active.length} open alert${active.length === 1 ? '' : 's'}`
        : 'No open alerts';
      $('#al-active').innerHTML = alertsActiveHtml(active);
      $$('#al-active [data-al-resolve]').forEach((b) => {
        b.onclick = async () => {
          try {
            await POST(`/api/alerts/${encodeURIComponent(b.dataset.alResolve)}/resolve`, {});
            toast('Alert resolved');
            await load();
          } catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const renderSettings = () => {
      $('#al-settings').innerHTML = alertsSettingsHtml(settings);
      $('#al-enabled').onchange = (e) => {
        const label = e.target.closest('.switch').querySelector('span:last-child');
        if (label) label.textContent = e.target.checked ? 'Enabled' : 'Disabled';
      };
      $('#al-resolve').onchange = (e) => {
        const label = e.target.closest('.switch').querySelector('span:last-child');
        if (label) label.textContent = e.target.checked ? 'Yes' : 'No';
      };
      $('#al-save').onclick = async () => {
        const err = $('#al-error');
        err.hidden = true;
        const body = {
          enabled: $('#al-enabled').checked,
          disk_percent: Number($('#al-disk').value),
          memory_percent: Number($('#al-mem').value),
          load_per_core: Number($('#al-load').value),
          cert_days: Number($('#al-cert').value),
          ssh_failures_10m: Number($('#al-ssh').value),
          webhook_url: $('#al-webhook').value.trim(),
          email: $('#al-email').value.trim(),
          interval_secs: Number($('#al-interval').value),
          notify_on_resolve: $('#al-resolve').checked,
        };
        try {
          const r = await PUT('/api/alerts', body);
          settings = r.settings || body;
          toast('Alert rules saved');
          renderSettings();
          await load();
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
      $('#al-test').onclick = async () => {
        try {
          const r = await POST('/api/alerts/test', {});
          const results = r.results || [];
          if (!results.length) { toast('No channel configured — add a webhook or email first', 'info'); return; }
          toast(results.map((x) => `${x.channel}: ${x.ok ? 'sent' : (x.error || 'failed')}`).join(' · '));
        } catch (e) { toast(e.message, 'error'); }
      };
    };

    const load = async () => {
      try {
        const [state, hist] = await Promise.all([
          GET('/api/alerts'),
          GET('/api/alerts/history'),
        ]);
        settings = state.settings;
        active = state.active || [];
        history = hist.alerts || [];
        renderSettings();
        renderActive();
        $('#al-history').innerHTML = alertsHistoryHtml(history);
      } catch (e) {
        $('#al-history').innerHTML = errorBlock(e.message);
      }
    };

    $('#al-run').onclick = async () => {
      const btn = $('#al-run');
      btn.disabled = true;
      try {
        const r = await POST('/api/alerts/run', {});
        toast(r.enabled ? `Checked: ${r.active} active, ${r.open} new` : 'Alerts are disabled');
        await load();
      } catch (e) { toast(e.message, 'error'); }
      btn.disabled = false;
    };

    await load();
  },
});
