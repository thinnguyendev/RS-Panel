/* ============================================================
   RSPanel view: terminal page templates.
   ============================================================ */

/* ---------- terminal ---------- */
function terminalPageHtml() {
  return `
      <div class="card term-card">
        <div class="term-bar">
          <span class="term-dot" id="term-dot"></span>
          <b>Shell</b>
          <span class="sub" id="term-status">connecting…</span>
          <span class="spacer"></span>
          <button class="btn sm" id="term-reconnect">${icon('restart', 14)} Reconnect</button>
          <button class="btn sm" id="term-close">${icon('x', 14)} Close</button>
        </div>
        <div class="term-wrap"><div id="term"></div></div>
      </div>`;
}
