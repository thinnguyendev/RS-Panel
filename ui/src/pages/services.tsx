import { enc, POST, useApi } from '../api';
import { fmtBytes } from '../format';
import { useQueryState } from '../router';
import { confirm, Load, Panel, Search, Status, Switch, Table, toast, Two, type RowAction } from '../ui';
import { openLog } from '../ui/shared';

/** systemctl prints sizes such as "276.4 MiB". */
const bytes = (m: unknown): number => {
  if (typeof m === 'number') return m;
  const x = /^([\d.]+)\s*([KMGT]?)i?B?$/i.exec(String(m ?? ''));
  return x ? Number(x[1]) * 1024 ** ' KMGT'.indexOf(x[2]!.toUpperCase() || ' ') : 0;
};
/** Stopping these cuts off the operator or every website. */
const WARN: Record<string, string> = { stop: 'Anything that depends on it goes offline.', disable: 'It will not start after the next reboot.' };

export function serviceActions(path: string, name: string, s: any, reload: () => Promise<void>, query = ''): (RowAction | false)[] {
  const run = (action: string, label: string) => async () => {
    if (WARN[action] && !(await confirm({ title: `${label} ${name}?`, body: WARN[action], action: label, danger: action === 'stop' }))) return;
    await POST(`${path}/${action}${query}`);
    toast(`${name}: ${label.toLowerCase()} done`);
    await reload();
  };
  return [
    s.active ? { label: 'Restart', icon: 'restart_alt', main: true, onClick: run('restart', 'Restart') } : { label: 'Start', icon: 'play_arrow', main: true, onClick: run('start', 'Start') },
    s.active && s.can_reload && { label: 'Reload configuration', icon: 'refresh', onClick: run('reload', 'Reload') },
    s.active && { label: 'Stop', icon: 'stop', danger: true, onClick: run('stop', 'Stop') },
  ];
}
export const bootSwitch = (path: string, name: string, s: any, reload: () => Promise<void>, query = '') => (
  <Switch hideLabel label={`Start ${name} at boot`} checked={!!s.enabled} onChange={async (on) => {
    if (!on && !(await confirm({ title: `Do not start ${name} at boot?`, body: WARN.disable, action: 'Turn off' }))) return;
    await POST(`${path}/${on ? 'enable' : 'disable'}${query}`);
    await reload();
  }} />
);

function Services() {
  const q = useApi<{ services: any[] }>('services', 15_000);
  const [find, setFind] = useQueryState('q', '');
  const log = (s: any) => openLog(s.label || s.name, `services/${enc(s.name)}/logs?lines=500`, (r) => r.lines ?? r.error ?? '', s.name);
  return (
    <Panel title="Services" meta={q.data && `${q.data.services.filter((s) => s.active).length} of ${q.data.services.length} running`} actions={<Search value={find} onChange={setFind} />}>
      <Load q={q}>{(d) => <Table rows={d.services} id={(s) => s.name} filter={[find, (s) => `${s.name} ${s.label} ${s.category} ${s.description}`]} onOpen={log} columns={[
        { head: 'Service', sort: (s) => s.label || s.name, cell: (s) => <Two a={s.label || s.name} b={s.name} /> },
        { head: 'State', sort: (s) => (s.active ? 1 : 0), cell: (s) => <Status tone={s.active ? 'ok' : s.enabled ? 'bad' : 'neutral'}>{s.active ? 'Running' : 'Stopped'}</Status> },
        { head: 'Description', grow: true, wideOnly: true, cell: (s) => <span className="muted">{s.description}</span> },
        { head: 'Memory', end: true, sort: (s) => bytes(s.memory), cell: (s) => bytes(s.memory) > 0 && fmtBytes(bytes(s.memory)) },
        { head: 'At boot', cell: (s) => bootSwitch(`services/${enc(s.name)}/action`, s.label || s.name, s, q.reload) },
      ]} actions={(s) => [...serviceActions(`services/${enc(s.name)}/action`, s.label || s.name, s, q.reload), { label: 'Logs', icon: 'receipt_long', main: true, onClick: () => log(s) }]} />}</Load>
    </Panel>
  );
}
export default Services;
