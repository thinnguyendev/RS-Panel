/* ============================================================
   RSPanel view: cron jobs page templates.
   ============================================================ */

/* ---------- cron ---------- */
function cronPageHtml() {
  return `
      <div class="card">
        <div class="card-head">
          <div><h3>Scheduled tasks</h3><div class="sub" id="cron-summary">Loading…</div></div>
          <div class="toolbar"><button class="btn sm primary" id="cron-add">${icon('plus', 15)} Add cron job</button></div>
        </div>
        <div id="cron-list">${loadingBlock()}</div>
      </div>`;
}

function cronSummaryText(jobs) {
  return jobs.length ? `${jobs.length} scheduled task${jobs.length === 1 ? '' : 's'}` : 'No cron jobs configured';
}

function cronEmptyHtml() {
  return emptyState('clock', 'No cron jobs', 'Add a scheduled command above. RSPanel keeps track of jobs it creates in the crontab.');
}

function cronTableHtml(jobs) {
  return `<div class="table-wrap"><table class="data">
        <thead><tr><th>Schedule</th><th>Command</th><th>Note</th><th style="width:1%">Actions</th></tr></thead>
        <tbody>${jobs.map((j) => `
          <tr>
            <td class="mono">${esc(j.schedule)}${j.managed ? ' ' + badge('RSPanel', 'green') : ''}</td>
            <td class="mono">${esc(j.command)}</td>
            <td class="sub">${esc(j.comment || '—')}</td>
            <td><div class="row-actions"><button class="btn sm danger" data-del="${esc(j.line)}">${icon('trash', 14)} Delete</button></div></td>
          </tr>`).join('')}</tbody>
      </table></div>`;
}

function cronAddBodyHtml(presets) {
  const options = presets.map((p) => `<option value="${esc(p.schedule)}">${esc(p.label)} — ${esc(p.schedule)}</option>`).join('');
  return `
          <div class="form-error" id="cron-error" hidden></div>
          <div class="field"><label for="cron-preset">Preset</label>
            <select class="input" id="cron-preset">${options}<option value="">Custom…</option></select></div>
          <div class="field"><label for="cron-schedule">Schedule (minute hour day month weekday)</label>
            <input class="input mono" id="cron-schedule" placeholder="0 2 * * *" value="${esc(presets[3]?.schedule || '0 2 * * *')}" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="cron-command">Command</label>
            <input class="input mono" id="cron-command" placeholder="/root/backup.sh" autocomplete="off" spellcheck="false"></div>
          <div class="field"><label for="cron-comment">Note <span class="muted">(optional)</span></label>
            <input class="input" id="cron-comment" placeholder="Nightly backup"></div>`;
}
