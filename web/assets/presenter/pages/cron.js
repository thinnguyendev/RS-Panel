/* ============================================================
   RSPanel presenter: cron jobs controller.
   ============================================================ */

/* ---------- cron ---------- */
registerView('/cron', {
  title: 'Cron Jobs',
  subtitle: 'Scheduled commands in the root crontab',
  async render(root) {
    root.innerHTML = cronPageHtml();

    let jobs = [];
    let presets = [];

    const render = () => {
      $('#cron-summary').textContent = cronSummaryText(jobs);
      if (!jobs.length) {
        $('#cron-list').innerHTML = cronEmptyHtml();
        return;
      }
      $('#cron-list').innerHTML = cronTableHtml(jobs);
      $$('#cron-list [data-del]').forEach((b) => {
        b.onclick = async () => {
          if (!(await confirmDialog({ title: 'Delete cron job', message: `Remove this cron job?\n\n${b.dataset.del}`, confirmLabel: 'Delete', danger: true }))) return;
          try {
            await DEL(`/api/cron?line=${encodeURIComponent(b.dataset.del)}`);
            toast('Cron job deleted');
            await load();
          } catch (e) { toast(e.message, 'error'); }
        };
      });
    };

    const addModal = () => {
      const modal = openModal({
        title: 'Add cron job',
        icon: 'clock',
        wide: true,
        body: cronAddBodyHtml(presets),
        foot: `<button class="btn" data-close>Cancel</button><button class="btn primary" id="cron-save">Add job</button>`,
      });
      $('#cron-preset').onchange = (e) => { if (e.target.value) $('#cron-schedule').value = e.target.value; };
      $('#cron-save').onclick = async () => {
        try {
          await POST('/api/cron', {
            schedule: $('#cron-schedule').value.trim(),
            command: $('#cron-command').value.trim(),
            comment: $('#cron-comment').value.trim(),
          });
          modal.close();
          toast('Cron job added');
          await load();
        } catch (e) {
          const err = $('#cron-error');
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        const r = await GET('/api/cron');
        jobs = r.jobs || [];
        presets = r.presets || [];
        render();
      } catch (e) { $('#cron-list').innerHTML = errorBlock(e.message); }
    };

    $('#cron-add').onclick = addModal;
    await load();
  },
});
