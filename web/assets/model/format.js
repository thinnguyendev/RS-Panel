/* ============================================================
   RSPanel model: formatting helpers (no DOM access).
   ============================================================ */

/* ---------- formatters ---------- */
const fmtBytes = (n) => {
  n = Number(n) || 0;
  const u = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${n.toFixed(n >= 100 || i === 0 ? 0 : 1)} ${u[i]}`;
};
const fmtBps = (n) => `${fmtBytes(n)}/s`;
const fmtPct = (n, d = 1) => `${(Number(n) || 0).toFixed(d)}%`;
const fmtNum = (n) => Number(n || 0).toLocaleString();
const fmtDur = (s) => {
  s = Math.floor(Number(s) || 0);
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  return d > 0 ? `${d}d ${h}h ${m}m` : h > 0 ? `${h}h ${m}m` : `${m}m ${s % 60}s`;
};
/* Timestamps arrive in seconds (cert expiry, file/backup mtime, metrics) or in
   milliseconds; values below 1e12 are seconds. */
const toMillis = (ts) => {
  const n = Number(ts) || 0;
  return n > 0 && n < 1e12 ? n * 1000 : n;
};
const fmtTime = (ts) => {
  const d = new Date(toMillis(ts));
  if (isNaN(d)) return '—';
  return d.toLocaleString(undefined, { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' });
};
const fmtShortTime = (ts) => {
  const d = new Date(toMillis(ts));
  if (isNaN(d)) return '—';
  return d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
};
const fmtDays = (d) => (d == null ? '—' : d <= 0 ? 'expired' : `${d}d`);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
