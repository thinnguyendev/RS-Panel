/* ============================================================
   RSPanel model: shared application state and cleanup registry
   (no DOM access).
   ============================================================ */

/* ---------- global state ---------- */
const state = {
  user: null,
  hasUsers: true,
  route: '/',
  meta: { version: '', hostname: '' },
  health: null,
  healthTimer: null,
  cleanups: [],
  live: null, // active view's live resources: {ws, timers: [], ...}
};

function registerCleanup(fn) { state.cleanups.push(fn); }
function runCleanups() {
  while (state.cleanups.length) {
    const fn = state.cleanups.pop();
    try { fn(); } catch {}
  }
  state.live = null;
}
/* Views call this to keep a handle on live resources; runCleanups
   closes it automatically if it has a close() method. */
function liveHandle(ws) {
  state.live = ws;
  state.cleanups.push(() => { try { ws.close(); } catch {} });
}
