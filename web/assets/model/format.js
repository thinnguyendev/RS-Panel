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
   milliseconds; values below 1e12 are seconds. Every date is rendered in the
   panel time zone (Settings → Time zone), not the browser's, so two operators
   in different countries see the same clock. */
const PANEL_TZ_DEFAULT = 'Asia/Ho_Chi_Minh';
const panelTz = () => {
  try {
    return (typeof state !== 'undefined' && state.tz) || PANEL_TZ_DEFAULT;
  } catch {
    return PANEL_TZ_DEFAULT;
  }
};
const tzOpts = () => ({ timeZone: panelTz() });
const toMillis = (ts) => {
  const n = Number(ts) || 0;
  return n > 0 && n < 1e12 ? n * 1000 : n;
};
/* "YYYY-MM-DD HH:MM:SS" (UTC, as stored by the panel database and parsed from
   system logs) -> Date. */
const parseDbTime = (s) => {
  const m = String(s || '').match(/^(\d{4})-(\d{2})-(\d{2})[ T](\d{2}):(\d{2})(?::(\d{2}))?/);
  if (!m) return null;
  return new Date(Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +(m[6] || 0)));
};
const fmtTime = (ts) => {
  const d = typeof ts === 'number' || /^\d+$/.test(String(ts)) ? new Date(toMillis(ts)) : parseDbTime(ts);
  if (!d || isNaN(d)) return '—';
  return d.toLocaleString(undefined, { ...tzOpts(), year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
};
const fmtShortTime = (ts) => {
  const d = typeof ts === 'number' || /^\d+$/.test(String(ts)) ? new Date(toMillis(ts)) : parseDbTime(ts);
  if (!d || isNaN(d)) return '—';
  return d.toLocaleTimeString(undefined, { ...tzOpts(), hour: '2-digit', minute: '2-digit', hour12: false });
};
const serverTz = () => {
  try { return (typeof state !== 'undefined' && state.serverTz) || 'UTC'; } catch { return 'UTC'; }
};
/* Timestamps parsed out of system logs (auth.log, nginx, ufw) are in the
   host's local time zone, unlike database timestamps which are UTC. Parse
   them with the host zone so the shift matches where the log was written. */
const parseHostTime = (s) => {
  const m = String(s || '').match(/^(\d{4})-(\d{2})-(\d{2})[ T](\d{2}):(\d{2})(?::(\d{2}))?/);
  if (!m) return null;
  const asUtc = Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +(m[6] || 0));
  try {
    const fmt = new Intl.DateTimeFormat('en-US', { timeZone: serverTz(), hour12: false, year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' });
    const p = Object.fromEntries(fmt.formatToParts(new Date(asUtc)).map((x) => [x.type, x.value]));
    const hostAsUtc = Date.UTC(+p.year, +p.month - 1, +p.day, +p.hour, +p.minute, +p.second);
    const offset = hostAsUtc - asUtc; // host zone minus UTC for this instant
    return new Date(asUtc - offset);
  } catch { return new Date(asUtc); }
};
const fmtHostTime = (s) => {
  const d = parseHostTime(s);
  if (!d || isNaN(d)) return String(s || '—');
  return d.toLocaleString(undefined, { ...tzOpts(), year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
};
/* Compact "MM-DD HH:MM" used by dense tables such as the audit trail. */
const fmtDbShort = (s) => {
  const d = parseDbTime(s);
  if (!d || isNaN(d)) return String(s || '—');
  const parts = d.toLocaleString('en-GB', { ...tzOpts(), month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false }).split(/[\/, ]+/).filter(Boolean);
  return parts.length >= 3 ? `${parts[1]}-${parts[0]} ${parts[2]}` : `${parts.join(' ')}`;
};
const fmtDays = (d) => (d == null ? '—' : d <= 0 ? 'expired' : `${d}d`);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
