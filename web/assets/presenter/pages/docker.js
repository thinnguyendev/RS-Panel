/* ============================================================
   RSPanel presenter: docker controller.
   ============================================================ */

/* ---------- docker ---------- */
registerView('/docker', {
  title: 'Docker',
  subtitle: 'Containers, logs and live resource usage',
  async render(root) {
    root.innerHTML = dockerPageHtml();

    let containers = [];
    let filter = '';
    let timer = null;
    let busy = false;

    const render = () => {
      const q = filter.trim().toLowerCase();
      const list = q
        ? containers.filter((c) => c.name.toLowerCase().includes(q) || c.image.toLowerCase().includes(q) || c.project.toLowerCase().includes(q))
        : containers;
      $('#dk-summary').textContent = dockerSummaryText(containers);
      if (!containers.length) {
        $('#dk-list').innerHTML = dockerNoContainersHtml();
        return;
      }
      if (!list.length) {
        $('#dk-list').innerHTML = dockerNoMatchHtml(q);
        return;
      }
      $('#dk-list').innerHTML = dockerTableHtml(list);

      $$('#dk-list [data-action]').forEach((b) => {
        b.onclick = async () => {
          const action = b.dataset.action;
          const id = b.dataset.id;
          const c = containers.find((x) => x.id === id);
          if (action === 'remove') {
            const ok = await confirmDialog({
              title: 'Remove container',
              message: `Remove ${c?.name || 'this container'}? The container and its writable layer are deleted.`,
              confirmLabel: 'Remove', danger: true,
            });
            if (!ok) return;
          }
          b.disabled = true;
          try {
            await POST(`/api/docker/containers/${encodeURIComponent(id)}/action/${action}`);
            toast(`${c?.name || 'Container'} ${action === 'remove' ? 'removed' : action + 'ed'}`);
            await load();
          } catch (e) { toast(e.message, 'error'); b.disabled = false; }
        };
      });
      $$('#dk-list [data-logs]').forEach((b) => {
        b.onclick = async () => {
          const c = containers.find((x) => x.id === b.dataset.logs);
          const modal = openModal({
            title: `Logs · ${c?.name || ''}`,
            icon: 'terminal',
            wide: true,
            body: loadingBlock('Loading logs…'),
            foot: `<button class="btn" data-modal-close>Close</button>`,
          });
          try {
            const r = await GET(`/api/docker/containers/${encodeURIComponent(b.dataset.logs)}/logs?tail=300`);
            const pre = document.createElement('pre');
            pre.className = 'logs';
            pre.textContent = r.logs || 'No log output.';
            modal.body.innerHTML = '';
            modal.body.appendChild(pre);
            pre.scrollTop = pre.scrollHeight;
          } catch (e) {
            modal.body.innerHTML = errorBlock(e.message);
          }
        };
      });
    };

    const load = async () => {
      if (busy) return;
      busy = true;
      try {
        const data = await GET('/api/docker/containers');
        containers = data.containers || [];
        render();
      } catch (e) {
        $('#dk-summary').textContent = 'Docker is unavailable';
        $('#dk-list').innerHTML = errorBlock(e.message);
      } finally { busy = false; }
    };

    $('#dk-search').oninput = debounce((e) => { filter = e.target.value; render(); }, 120);
    $('#dk-refresh').onclick = () => { load(); };
    await load();
    timer = setInterval(() => { if (document.visibilityState === 'visible') load(); }, 8000);
    state.cleanups.push(() => clearInterval(timer));
  },
});
