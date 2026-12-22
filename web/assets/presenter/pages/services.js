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

    const render = () => {
      $('#svc-summary').textContent = servicesSummaryText(services);
      if (!services.length) {
        $('#svc-list').innerHTML = servicesEmptyHtml();
        return;
      }
      $('#svc-list').innerHTML = servicesGroupsHtml(services);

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
    };

    const load = async () => {
      try {
        const r = await GET('/api/services');
        services = r.services || [];
        render();
      } catch (e) { $('#svc-list').innerHTML = errorBlock(e.message); }
    };

    $('#svc-refresh').onclick = load;
    await load();
  },
});
