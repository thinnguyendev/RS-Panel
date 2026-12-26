import { useEffect, useMemo, useState } from 'react';
import { useApi, wsUrl } from '../api';
import { fmtBytes, fmtClock, fmtDuration, fmtPct, fmtRate, fmtTime, plural } from '../format';
import { useSession } from '../app';
import { go } from '../router';
import { Button, Empty, Icon, Load, Panel, Segmented, Stats, Status, Table, Tag, type IconName, type Tone } from '../ui';
import { TimeChart } from '../ui/chart';

interface Sample { ts: number; cpu: number; mem: number; load1: number; rx: number; tx: number }

/** Stored history plus live samples pushed by the server. */
function useMetrics(minutes: number) {
  const q = useApi<{ metrics: Sample[] }>(`metrics?minutes=${minutes}`, minutes > 60 ? 60_000 : 0);
  const [live, setLive] = useState<Sample[]>([]);
  useEffect(() => {
    let ws: WebSocket | null = null, timer = 0, stopped = false, wait = 1000;
    const open = () => {
      ws = new WebSocket(wsUrl('metrics'));
      ws.onmessage = (e) => {
        try {
          const m = JSON.parse(e.data);
          if (m.event !== 'metrics') return;
          wait = 1000;
          const d = m.data;
          setLive((l) => [...l.slice(-900), { ts: d.ts, cpu: d.cpu, mem: d.mem, load1: d.load1, rx: d.rx_bps ?? d.rx, tx: d.tx_bps ?? d.tx }]);
        } catch { /* ignore malformed frames */ }
      };
      ws.onclose = () => { if (!stopped) { timer = window.setTimeout(open, wait); wait = Math.min(wait * 2, 30_000); } };
    };
    open();
    return () => { stopped = true; clearTimeout(timer); ws?.close(); };
  }, []);
  const data = useMemo(() => {
    const base = q.data?.metrics ?? [];
    const last = base[base.length - 1]?.ts ?? 0;
    const from = Date.now() / 1000 - minutes * 60;
    const all = [...base, ...live.filter((s) => s.ts > last)].filter((s) => s.ts >= from);
    const step = Math.ceil(all.length / 360);
    if (step < 2) return all;
    // Average neighbours so a short spike still shows and the path stays light.
    const out: Sample[] = [];
    for (let i = 0; i < all.length; i += step) {
      const g = all.slice(i, i + step);
      const avg = (k: keyof Sample) => g.reduce((a, s) => a + s[k], 0) / g.length;
      out.push({ ts: g[g.length - 1]!.ts, cpu: avg('cpu'), mem: avg('mem'), load1: avg('load1'), rx: avg('rx'), tx: avg('tx') });
    }
    return out;
  }, [q.data, live, minutes]);
  return { data, now: live[live.length - 1] };
}

export default function Dashboard() {
  const { health } = useSession();
  const [range, setRange] = useState<'15' | '60' | '360' | '720'>('60');
  const { data, now } = useMetrics(Number(range));
  const sys = useApi('system', 15_000);
  const services = useApi('services', 30_000);
  const procs = useApi('processes', 10_000);
  const sites = useApi(health.hosting ? 'sites' : null);
  const alerts = useApi('alerts');
  const updates = useApi('host/updates');
  const plans = useApi('backup-plans');
  const i = sys.data?.info;

  const issues: { tone: Tone; icon: IconName; text: string; to: string; q?: Record<string, string> }[] = [];
  for (const a of alerts.data?.active ?? []) issues.push({ tone: a.severity === 'critical' ? 'bad' : 'warn', icon: 'notifications', text: a.detail ? `${a.title}: ${a.detail}` : a.title, to: '/alerts' });
  for (const s of services.data?.services ?? []) if (s.enabled && !s.active) issues.push({ tone: 'bad', icon: 'stop', text: `${s.label || s.name} starts at boot but is not running`, to: '/services' });
  for (const s of sites.data?.sites ?? []) if (s.ssl && !s.status?.cert) issues.push({ tone: 'warn', icon: 'lock_open', text: `${s.name} has HTTPS on but no certificate`, to: `/site/${s.name}`, q: { tab: 'ssl' } });
  if (updates.data?.reboot_required) issues.push({ tone: 'warn', icon: 'restart_alt', text: 'A restart is needed to finish installing updates', to: '/system' });
  const sec = (updates.data?.packages ?? []).filter((p: any) => p.security).length;
  if (sec) issues.push({ tone: 'warn', icon: 'system_update_alt', text: `${plural(sec, 'security update')} available`, to: '/system', q: { tab: 'updates' } });
  if (plans.data && !plans.data.plans.some((p: any) => p.enabled)) issues.push({ tone: 'info', icon: 'cloud_upload', text: 'No automatic backups are set up', to: '/backups' });

  const cpu = now?.cpu ?? i?.host_cpu_percent ?? 0;
  const mem = i ? (i.used_mem / Math.max(1, i.total_mem)) * 100 : 0;
  const root = i?.disks.find((d: any) => d.mount === '/') ?? i?.disks[0];
  const tone = (v: number, w: number, b: number): Tone | undefined => (v >= b ? 'bad' : v >= w ? 'warn' : undefined);

  return (
    <>
      <Load q={sys} rows={3}>{() => (
        <Stats items={[
          { label: `CPU · ${plural(i.cpus, 'core')}`, value: fmtPct(cpu), meter: cpu, tone: tone(cpu, 80, 95), sub: `Load ${i.load1.toFixed(2)} · ${i.load5.toFixed(2)} · ${i.load15.toFixed(2)}`, href: '#/processes' },
          { label: 'Memory', value: fmtPct(mem), meter: mem, tone: tone(mem, 85, 95), sub: `${fmtBytes(i.used_mem)} of ${fmtBytes(i.total_mem)}`, href: '#/processes' },
          ...(root ? [{ label: `Disk ${root.mount}`, value: fmtPct(root.percent), meter: root.percent, tone: tone(root.percent, 80, 92), sub: `${fmtBytes(root.available)} free`, href: '#/system?tab=storage' }] : []),
          { label: 'Swap', value: i.total_swap ? fmtPct((i.used_swap / i.total_swap) * 100) : 'Off', meter: i.total_swap ? (i.used_swap / i.total_swap) * 100 : undefined, sub: i.total_swap ? `${fmtBytes(i.used_swap)} of ${fmtBytes(i.total_swap)}` : 'Not configured', href: '#/system' },
          { label: 'Network', value: fmtRate(now?.rx ?? i.rx_bps), sub: `Out ${fmtRate(now?.tx ?? i.tx_bps)}` },
          { label: 'Uptime', value: fmtDuration(i.uptime), sub: i.os, href: '#/system' },
        ]} />
      )}</Load>

      {issues.length > 0 && (
        <Panel title="Needs attention" meta={plural(issues.length, 'item')}>
          <Table rows={issues} id={(x) => x.text} onOpen={(x) => go(x.to, x.q)} limit={6} columns={[
            { head: '', grow: true, cell: (x) => <span className="name" style={{ fontWeight: 400 }}><span className={x.tone} style={{ color: 'var(--tone)' }}><Icon name={x.icon} /></span><span className="break" style={{ whiteSpace: 'normal' }}>{x.text}</span></span> },
          ]} actions={(x) => [{ label: 'Open', icon: 'chevron_right', main: true, onClick: () => go(x.to, x.q) }]} />
        </Panel>
      )}

      <div className="cols" style={{ '--min': '420px' } as object}>
        <Panel title="CPU and memory" actions={<Segmented label="Time range" value={range} onChange={setRange} items={[{ id: '15', label: '15m' }, { id: '60', label: '1h' }, { id: '360', label: '6h' }, { id: '720', label: '12h' }]} />}>
          <TimeChart data={data} max={100} format={(n) => `${Math.round(n)}%`} time={fmtClock} series={[{ label: 'CPU', value: (p) => p.cpu, color: 'var(--chart-1)' }, { label: 'Memory', value: (p) => p.mem, color: 'var(--chart-2)' }]} />
        </Panel>
        <Panel title="Network" meta={i && `${fmtBytes(i.rx_total)} in, ${fmtBytes(i.tx_total)} out since boot`}>
          <TimeChart data={data} bytes format={fmtRate} time={fmtClock} series={[{ label: 'In', value: (p) => p.rx, color: 'var(--chart-1)' }, { label: 'Out', value: (p) => p.tx, color: 'var(--chart-2)' }]} />
        </Panel>
      </div>

      <div className="cols">
        <Panel title="Busiest processes" actions={<Button kind="text" onClick={() => go('/processes')}>All</Button>}>
          <Load q={procs}>{(d: any) => <Table rows={d.processes.slice(0, 7)} id={(p: any) => p.pid} columns={[
            { head: 'Name', grow: true, cell: (p) => p.name },
            { head: 'CPU', end: true, cell: (p) => `${p.cpu.toFixed(1)}%` },
            { head: 'Memory', end: true, cell: (p) => fmtBytes(p.mem) },
          ]} />}</Load>
        </Panel>
        <Panel title="Services" meta={services.data && `${services.data.services.filter((s: any) => s.active).length} running`} actions={<Button kind="text" onClick={() => go('/services')}>All</Button>}>
          <Load q={services}>{(d: any) => <Table rows={[...d.services].sort((a, b) => Number(a.active) - Number(b.active)).filter((s) => s.active || s.enabled)} limit={7} id={(s: any) => s.name} onOpen={(s) => go('/services', { q: s.name })} columns={[
            { head: 'Name', grow: true, cell: (s) => s.label || s.name },
            { head: '', cell: (s) => <Status tone={s.active ? 'ok' : 'bad'}>{s.active ? 'Running' : 'Stopped'}</Status> },
          ]} />}</Load>
        </Panel>
        {health.hosting && (
          <Panel title="Websites" meta={sites.data && plural(sites.data.sites.length, 'site')} actions={<Button kind="text" onClick={() => go('/sites')}>All</Button>}>
            <Load q={sites}>{(d: any) => <Table rows={d.sites} limit={7} id={(s: any) => s.name} onOpen={(s) => go(`/site/${encodeURIComponent(s.name)}`)} empty={<Empty icon="web" title="No websites yet" />} columns={[
              { head: 'Name', grow: true, cell: (s) => s.name },
              { head: '', cell: (s) => (s.state !== 'active' ? <Tag tone="warn">{s.state}</Tag> : s.status?.cert ? <Tag tone={s.status.cert.days_left <= 14 ? 'warn' : 'ok'}>{s.status.cert.days_left}d TLS</Tag> : <Tag>HTTP</Tag>) },
            ]} />}</Load>
          </Panel>
        )}
      </div>
      <div className="muted small">Times are shown in {health.timezone}. Now {fmtTime(Date.now())}.</div>
    </>
  );
}
