/* ============================================================
   RSPanel presenter: activity (audit) controller.
   ============================================================ */

/* ---------- audit ---------- */
registerView('/audit', {
  title: 'Activity',
  subtitle: 'Audit trail of logins and changes',
  async render(root) {
    root.innerHTML = auditPageHtml();

    let entries = [];
    let filter = '';

    const render = () => {
      const q = filter.trim().toLowerCase();
      const list = q
        ? entries.filter((e) => [e.action, e.user, e.detail, AUDIT_ACTION_LABELS[e.action] || ''].some((v) => String(v || '').toLowerCase().includes(q)))
        : entries;
      $('#audit-summary').textContent = auditSummaryText(entries);
      if (!entries.length) {
        $('#audit-list').innerHTML = auditNoEntriesHtml();
        return;
      }
      if (!list.length) {
        $('#audit-list').innerHTML = auditNoMatchHtml(q);
        return;
      }
      $('#audit-list').innerHTML = auditTableHtml(list);
    };

    const load = async () => {
      const data = await GET('/api/audit');
      entries = data.entries || [];
      render();
    };
    $('#audit-search').oninput = debounce((e) => { filter = e.target.value; render(); }, 120);
    $('#audit-refresh').onclick = () => load();
    await load();
  },
});
