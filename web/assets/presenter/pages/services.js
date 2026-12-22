/* ============================================================
   RSPanel presenter: services controller.
   ============================================================ */

/* ---------- services ---------- */
registerView('/services', {
  title: 'Services',
  subtitle: 'Web server, PHP, databases, Docker and other system services',
  async render(root) {
    root.innerHTML = servicesPageHtml();

    let services = [];
    let filter = '';
    let category = 'all';
    let logSeq = 0;

    const render = () => {
      $('#svc-summary').textContent = servicesSummaryText(services);
      $('#svc-filters').innerHTML = servicesFiltersHtml(services, category);

      $$('#svc-filters [data-cat]').forEach((b) => {
        b.onclick = () => { category = b.dataset.cat; render(); };
      });

      const q = filter.trim().toLowerCase();
      const list = services.filter((s) => {
        if (category !== 'all' && s.category !== category) return false;
        if (!q) return true;
        return [s.name, s.label, s.category, s.description]
          .some((v) => String(v || '').toLowerCase().includes(q));
      });

      if (!services.length) {
        $('#svc-list').innerHTML = servicesEmptyHtml();
        return;
      }
      if (!list.length) {
        $('#svc-list').innerHTML = servicesNoMatchHtml(q || (SERVICE_CATEGORY_LABELS[category] || category));
        return;
      }
      $('#svc-list').innerHTML = servicesTableHtml(list);

      $$('#svc-list [data-act]').forEach((b) => {
        b.onclick = async () => {
          const { name, act } = b.dataset;
          if (act === 'stop' && !(await confirmDialog({ title: 'Stop service', message: `Stop ${name}? Websites or apps that depend on it will go offline.`, confirmLabel: `Stop ${name}`, danger: true }))) return;
          if (act === 'stop' && name === 'nginx') {
            if (!(await confirmDialog({ title: 'Are you sure?', message: 'Stopping Nginx takes every hosted website offline, including this panel if it is proxied by Nginx.', confirmLabel: 'Yes, stop Nginx', danger: true }))) return;
          }
          b.disabled = true;
          try {
            await POST(`/api/services/${encodeURIComponent(name)}/action/${act}`, {});
            toast(`${name} ${act} succeeded`);
            await load();
          } catch (e) { toast(e.message, 'error'); b.disabled = false; }
        };
      });

      $$('#svc-list [data-logs]').forEach((b) => {
        b.onclick = () => showLogs(b.dataset.logs);
      });

      $$('#svc-list [data-boot]').forEach((cb) => {
        cb.onchange = async () => {
          const name = cb.dataset.boot;
          const want = cb.checked;
          if (!want) {
            const ok = await confirmDialog({
              title: 'Disable at boot',
              message: `${name} will no longer start when the server boots. It keeps running until then; you can still start it by hand.`,
              confirmLabel: 'Disable at boot',
            });
            if (!ok) { cb.checked = true; return; }
          }
          cb.disabled = true;
          try {
            await POST(`/api/services/${encodeURIComponent(name)}/action/${want ? 'enable' : 'disable'}`, {});
            toast(`${name} ${want ? 'enabled' : 'disabled'} at boot`);
            await load();
          } catch (e) {
            cb.checked = !want;
            cb.disabled = false;
            toast(e.message, 'error');
          }
        };
      });
    };

    const showLogs = async (name) => {
      const seq = ++logSeq;
      let modal;
      modal = openModal({
        title: `Logs · ${name}`,
        icon: 'file',
        wide: true,
        body: serviceLogsBodyHtml(name),
        foot: `<button class="btn" data-modal-close>Close</button>`,
      });
      try {
        const r = await GET(`/api/services/${encodeURIComponent(name)}/logs?lines=200`);
        const el = $('#svc-log', modal.el);
        if (seq === logSeq && el) el.innerHTML = serviceLogsHtml(r);
      } catch (e) {
        const el = $('#svc-log', modal.el);
        if (seq === logSeq && el) el.innerHTML = errorBlock(e.message);
      }
    };

    const load = async () => {
      try {
        const r = await GET('/api/services');
        services = r.services || [];
        render();
      } catch (e) { $('#svc-list').innerHTML = errorBlock(e.message); }
    };

    $('#svc-search').oninput = debounce((e) => { filter = e.target.value; render(); }, 120);
    $('#svc-refresh').onclick = load;
    await load();
  },
});
