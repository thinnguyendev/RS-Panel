/** Every date is shown in the panel's time zone, whatever the browser uses. */
let panelTz = 'UTC';
let hostTz = 'UTC';
export function setTimezones(panel?: string, host?: string) {
  if (panel) panelTz = panel;
  if (host) hostTz = host;
}
export const panelTimezone = () => panelTz;

type When = number | string | null | undefined;

function offset(ms: number, tz: string): number {
  const p = Object.fromEntries(
    new Intl.DateTimeFormat('en-US', { timeZone: tz, hourCycle: 'h23', year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: 'numeric', second: 'numeric' })
      .formatToParts(ms).map((x) => [x.type, Number(x.value)]),
  );
  return Date.UTC(p.year!, p.month! - 1, p.day, p.hour, p.minute, p.second) - Math.floor(ms / 1000) * 1000;
}

/** Epoch ms from seconds, ms, an ISO string or the database's "Y-M-D H:M:S" (UTC). */
export function toMs(v: When): number | null {
  if (v === null || v === undefined || v === '') return null;
  if (typeof v === 'number') return v < 1e12 ? v * 1000 : v;
  const plain = /^\d{4}-\d\d-\d\d[ T]\d\d:\d\d:\d\d$/.test(v);
  const ms = Date.parse(plain ? `${v.replace(' ', 'T')}Z` : v);
  return Number.isNaN(ms) ? null : ms;
}
/** A wall-clock time written by a host log, which uses the host's zone. */
export function hostMs(v: string): number | null {
  const ms = toMs(v);
  return ms === null ? null : ms - offset(ms, hostTz);
}

const fmt = (o: Intl.DateTimeFormatOptions) => (ms: number) => new Intl.DateTimeFormat('en-GB', { timeZone: panelTz, hourCycle: 'h23', ...o }).format(ms);
export function fmtTime(v: When): string {
  const ms = toMs(v);
  if (ms === null) return typeof v === 'string' && v ? v : '—';
  return fmt({ day: '2-digit', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' })(ms).replace(',', '');
}
/** Drops the year when it is the current one. */
export function fmtShort(v: When): string {
  const ms = toMs(v);
  if (ms === null) return '—';
  const year = fmt({ year: 'numeric' });
  if (year(ms) !== year(Date.now())) return fmt({ day: '2-digit', month: 'short', year: 'numeric' })(ms);
  return fmt({ day: '2-digit', month: 'short', hour: '2-digit', minute: '2-digit' })(ms).replace(',', '');
}
export const fmtClock = (v: When) => { const ms = toMs(v); return ms === null ? '—' : fmt({ hour: '2-digit', minute: '2-digit' })(ms); };
export const fmtDay = (v: When) => { const ms = toMs(v); return ms === null ? '—' : fmt({ day: '2-digit', month: 'short' })(ms); };

export const fmtMonth = (v: When) => { const ms = toMs(v); return ms === null ? '—' : fmt({ month: 'short', year: 'numeric' })(ms); };
/** A calendar date such as 2026-12-28, without any time zone. */
export const fmtDate = (d: string) => new Date(`${d}T12:00:00Z`).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' });
export function fmtAgo(v: When): string {
  const ms = toMs(v);
  if (ms === null) return 'never';
  const s = Math.round((Date.now() - ms) / 1000);
  const a = Math.abs(s);
  if (a < 45) return 'just now';
  const [n, u] = a < 5400 ? [a / 60, 'min'] : a < 129600 ? [a / 3600, 'h'] : [a / 86400, 'd'];
  const t = `${Math.max(1, Math.round(n))} ${u}`;
  return s >= 0 ? `${t} ago` : `in ${t}`;
}
export function fmtDuration(sec: number): string {
  const d = Math.floor(sec / 86400), h = Math.floor((sec % 86400) / 3600), m = Math.floor((sec % 3600) / 60);
  return d ? `${d}d ${h}h` : h ? `${h}h ${m}m` : m ? `${m}m ${Math.floor(sec % 60)}s` : `${Math.floor(sec)}s`;
}
export function fmtBytes(n: number | null | undefined): string {
  if (n === null || n === undefined || Number.isNaN(n)) return '—';
  const u = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${i === 0 || n >= 100 ? Math.round(n) : n.toFixed(1)} ${u[i]}`;
}
export const fmtRate = (n: number) => `${fmtBytes(n)}/s`;
export const fmtNum = (n: number) => n.toLocaleString('en-US');
export const fmtPct = (n: number) => `${n < 10 ? n.toFixed(1) : Math.round(n)}%`;
export const plural = (n: number, one: string, many = `${one}s`) => `${fmtNum(n)} ${n === 1 ? one : many}`;
/** Leading path segment removed, for "folder / name" displays. */
export const baseName = (p: string) => p.split('/').filter(Boolean).pop() ?? p;
export const dirName = (p: string) => p.split('/').slice(0, -1).join('/');
