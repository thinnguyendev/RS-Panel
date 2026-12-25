/* ============================================================
   RSPanel presenter: mail (MTA) controller.
   ============================================================ */

/* ---------- mail ---------- */
registerView('/mail', {
  title: 'Mail',
  subtitle: 'Local mail transport agent, queue, aliases and test delivery',
  async render(root) {
    root.innerHTML = mailPageHtml();

    let status = null;

    const render = async () => {
      $('#mail-summary').textContent = mailSummaryText(status);
      $('#mail-overview').innerHTML = mailOverviewHtml(status);

      if (status.installed) {
        $('#mail-toggle').onclick = async () => {
          const want = !status.active;
          if (!want && !(await confirmDialog({
            title: 'Stop mail service',
            message: 'Stopping the MTA pauses delivery and local mail submission. Continue?',
            confirmLabel: 'Stop MTA', danger: true,
          }))) return;
          try {
            await POST('/api/mail/toggle', { enable: want });
            toast(`MTA ${want ? 'started' : 'stopped'}`);
            await load();
          } catch (e) { toast(e.message, 'error'); }
        };
        $('#mail-reload').onclick = async () => {
          try {
            await POST('/api/mail/reload', {});
            toast('Mail configuration reloaded');
            await load();
          } catch (e) { toast(e.message, 'error'); }
        };
      }

      try {
        const q = await GET('/api/mail/queue');
        const queue = q.queue || [];
        $('#mail-queue-summary').textContent = queue.length
          ? `${queue.length} queued message${queue.length === 1 ? '' : 's'}`
          : 'Queue is empty';
        $('#mail-queue').innerHTML = mailQueueHtml(queue);
      } catch (e) { $('#mail-queue').innerHTML = errorBlock(e.message); }

      try {
        const a = await GET('/api/mail/aliases');
        $('#mail-alias-summary').textContent = a.path || '';
        $('#mail-aliases').innerHTML = mailAliasesHtml(a);
        $$('#mail-aliases [data-alias-edit]').forEach((b) => {
          b.onclick = () => aliasModal(b.dataset.aliasEdit, b.dataset.targets);
        });
        $$('#mail-aliases [data-alias-del]').forEach((b) => {
          b.onclick = async () => {
            if (!(await confirmDialog({ title: 'Delete alias', message: `Delete the alias ${b.dataset.aliasDel}?`, confirmLabel: 'Delete', danger: true }))) return;
            try {
              await DEL(`/api/mail/aliases/${encodeURIComponent(b.dataset.aliasDel)}`);
              toast('Alias deleted');
              await load();
            } catch (e) { toast(e.message, 'error'); }
          };
        });
      } catch (e) { $('#mail-aliases').innerHTML = errorBlock(e.message); }

      try {
        const h = await GET('/api/mail/hostnames');
        $('#mail-hostnames').innerHTML = mailHostnamesHtml(h);
        $$('#mail-hostnames [data-host-del]').forEach((b) => {
          b.onclick = async () => {
            if (!(await confirmDialog({ title: 'Remove hostname', message: `Stop accepting mail for ${b.dataset.hostDel}?`, confirmLabel: 'Remove', danger: true }))) return;
            try {
              await DEL(`/api/mail/hostnames/${encodeURIComponent(b.dataset.hostDel)}`);
              toast('Hostname removed');
              await load();
            } catch (e) { toast(e.message, 'error'); }
          };
        });
      } catch (e) { $('#mail-hostnames').innerHTML = errorBlock(e.message); }

      const tail = status.log_tail || [];
      $('#mail-log').innerHTML = tail.length
        ? `<pre class="log-pre">${esc(tail.join('\n'))}</pre>`
        : `<span class="sub">No mail log lines on this host.</span>`;
    };

    const aliasModal = (name = '', targets = '') => {
      const modal = openModal({
        title: name ? `Edit alias · ${name}` : 'Add alias',
        icon: 'mail',
        body: mailAliasBodyHtml(name, targets),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="ma-save">${name ? 'Save' : 'Add alias'}</button>`,
      });
      const err = $('#mail-alias-error', modal.el);
      $('#ma-save', modal.el).onclick = async () => {
        err.hidden = true;
        try {
          await PUT('/api/mail/aliases', {
            name: $('#ma-name', modal.el).value.trim(),
            targets: $('#ma-targets', modal.el).value.trim(),
          });
          modal.close();
          toast('Alias saved');
          await load();
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const hostModal = () => {
      const modal = openModal({
        title: 'Add local hostname',
        icon: 'globe',
        body: mailHostBodyHtml(),
        foot: `<button class="btn" data-modal-close>Cancel</button><button class="btn primary" id="mh-save">Add hostname</button>`,
      });
      const err = $('#mail-host-error', modal.el);
      $('#mh-save', modal.el).onclick = async () => {
        err.hidden = true;
        try {
          await POST('/api/mail/hostnames', { hostname: $('#mh-host', modal.el).value.trim() });
          modal.close();
          toast('Hostname added');
          await load();
        } catch (e) {
          err.hidden = false;
          err.innerHTML = `${icon('alert', 16)}<span>${esc(e.message)}</span>`;
        }
      };
    };

    const load = async () => {
      try {
        status = await GET('/api/mail');
        await render();
      } catch (e) { $('#mail-overview').innerHTML = errorBlock(e.message); }
    };

    $('#mail-refresh').onclick = load;
    $('#mail-alias-add').onclick = () => aliasModal();
    $('#mail-host-add').onclick = hostModal;
    $('#mail-test-form').onsubmit = async (e) => {
      e.preventDefault();
      const err = $('#mail-test-error');
      err.hidden = true;
      try {
        await POST('/api/mail/test', {
          to: $('#mail-test-to').value.trim(),
          subject: $('#mail-test-subject').value.trim(),
        });
        toast('Test message accepted by the MTA');
        await load();
      } catch (ex) {
        err.hidden = false;
        err.innerHTML = `${icon('alert', 16)}<span>${esc(ex.message)}</span>`;
      }
    };
    $('#mail-flush').onclick = async () => {
      try {
        await POST('/api/mail/flush', {});
        toast('Queue flushed');
        await load();
      } catch (e) { toast(e.message, 'error'); }
    };
    await load();
  },
});
