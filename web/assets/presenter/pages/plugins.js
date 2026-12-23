/* ============================================================
   RSPanel presenter: plugins (software components) controller.
   ============================================================ */

/* ---------- plugins ---------- */
registerView('/plugins', {
  title: 'Software',
  subtitle: 'Installed components: versions, services, config tests and config files',
  async render(root) {
    root.innerHTML = pluginsPageHtml();

    let components = [];

    const render = () => {
      $('#pl-summary').textContent = pluginsSummaryText(components);
      if (!components.length) {
        $('#pl-list').innerHTML = pluginsEmptyHtml();
        return;
      }
      $('#pl-list').innerHTML = pluginsGridHtml(components);

      $$('#pl-list [data-pl-act]').forEach((b) => {
        b.onclick = async () => {
          const { id, plAct } = b.dataset;
          const act = plAct;
          if ((act === 'stop' || act === 'disable') && !(await confirmDialog({
            title: act === 'stop' ? 'Stop service' : 'Disable at boot',
            message: act === 'stop'
              ? `Stop ${id}? Services depending on it will go offline.`
              : `${id} will no longer start when the server boots.`,
            confirmLabel: act === 'stop' ? `Stop ${id}` : 'Disable at boot',
            danger: act === 'stop',
          }))) return;
          b.disabled = true;
          try {
            await POST(`/api/plugins/${encodeURIComponent(id)}/action/${act}`, {});
            toast(`${id} ${act} succeeded`);
            await load();
          } catch (e) { toast(e.message, 'error'); b.disabled = false; }
        };
      });

      $$('#pl-list [data-pl-test]').forEach((b) => {
        b.onclick = async () => {
          const id = b.dataset.plTest;
          b.disabled = true;
          try {
            const r = await POST(`/api/plugins/${encodeURIComponent(id)}/test`, {});
            const modal = openModal({
              title: `Config test · ${id}`,
              icon: r.ok ? 'check' : 'alert',
              wide: true,
              body: pluginTestResultHtml(r),
              foot: `<button class="btn" data-modal-close>Close</button>`,
            });
            void modal;
          } catch (e) { toast(e.message, 'error'); }
          b.disabled = false;
        };
      });

      $$('#pl-list [data-pl-config]').forEach((b) => {
        b.onclick = () => openConfig(b.dataset.plConfig);
      });
    };

    const openConfig = async (id) => {
      try {
        const r = await GET(`/api/plugins/${encodeURIComponent(id)}/config`);
        if (!r.exists || r.content == null) { toast('Config file not found on this host.', 'error'); return; }
        if (r.binary) { toast('Config file is not text.', 'error'); return; }
        const modal = openModal({
          title: `Config · ${id}`,
          icon: 'edit',
          wide: true,
          body: pluginConfigBodyHtml(r.path, r.content),
          foot: `<button class="btn" data-modal-close>Close</button>
                 <button class="btn" id="pl-config-save">${icon('check', 14)} Save</button>`,
        });
        const textarea = $('#pl-config-content', modal.el);
        const save = $('#pl-config-save', modal.el);
        save.onclick = async () => {
          save.disabled = true;
          const old = save.innerHTML;
          save.innerHTML = `<span class="spinner"></span> Testing & saving…`;
          try {
            const res = await PUT(`/api/plugins/${encodeURIComponent(id)}/config?test=true`, { content: textarea.value });
            toast(res.tested ? 'Config saved and test passed' : 'Config saved');
            modal.close();
            await load();
          } catch (e) {
            toast(e.message, 'error', 9000);
            save.disabled = false;
            save.innerHTML = old;
          }
        };
        textarea.addEventListener('keydown', (e) => {
          if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); save.click(); }
        });
        textarea.focus();
      } catch (e) { toast(e.message, 'error'); }
    };

    const load = async () => {
      try {
        const r = await GET('/api/plugins');
        components = r.components || [];
        render();
      } catch (e) { $('#pl-list').innerHTML = errorBlock(e.message); }
    };

    $('#pl-refresh').onclick = load;
    await load();
  },
});
