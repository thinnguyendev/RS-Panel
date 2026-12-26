import { enc, GET, POST, PUT, useApi } from '../api';
import { fmtBytes } from '../format';
import { useQueryState } from '../router';
import { confirm, Dialog, Empty, Load, LogView, openDialog, Panel, Search, Status, Switch, Table, Tabs, toast, Two, type RowAction } from '../ui';
import { openEditor, openLog } from '../ui/shared';

/** systemctl prints sizes such as "276.4 MiB". */
const bytes = (m: unknown): number => {
  if (typeof m === 'number') return m;
  const x = /^([\d.]+)\s*([KMGT]?)i?B?$/i.exec(String(m ?? ''));
  return x ? Number(x[1]) * 1024 ** ' KMGT'.indexOf(x[2]!.toUpperCase() || ' ') : 0;
};
/** Stopping these cuts off the operator or every website. */
const WARN: Record<string, string> = { stop: 'Anything that depends on it goes offline.', disable: 'It will not start after the next reboot.' };

function serviceActions(path: string, name: string, s: any, reload: () => Promise<void>): (RowAction | false)[] {
  const run = (action: string, label: string) => async () => {
    if (WARN[action] && !(await confirm({ title: `${label} ${name}?`, body: WARN[action], action: label, danger: action === 'stop' }))) return;
    await POST(`${path}/action/${action}`);
    toast(`${name}: ${label.toLowerCase()} done`);
    await reload();
  };
  return [
    s.active ? { label: 'Restart', icon: 'restart_alt', main: true, onClick: run('restart', 'Restart') } : { label: 'Start', icon: 'play_arrow', main: true, onClick: run('start', 'Start') },
    s.active && s.can_reload && { label: 'Reload configuration', icon: 'refresh', onClick: run('reload', 'Reload') },
    s.active && { label: 'Stop', icon: 'stop', danger: true, onClick: run('stop', 'Stop') },
  ];
}
const bootSwitch = (path: string, name: string, s: any, reload: () => Promise<void>) => (
  <Switch hideLabel label={`Start ${name} at boot`} checked={!!s.enabled} onChange={async (on) => {
    if (!on && !(await confirm({ title: `Do not start ${name} at boot?`, body: WARN.disable, action: 'Turn off' }))) return;
    await POST(`${path}/action/${on ? 'enable' : 'disable'}`);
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
        { head: 'At boot', cell: (s) => bootSwitch(`services/${enc(s.name)}`, s.label || s.name, s, q.reload) },
      ]} actions={(s) => [...serviceActions(`services/${enc(s.name)}`, s.label || s.name, s, q.reload), { label: 'Logs', icon: 'receipt_long', main: true, onClick: () => log(s) }]} />}</Load>
    </Panel>
  );
}
function Software() {
  const q = useApi<{ components: any[] }>('plugins');
  const test = async (c: any) => { const r = await POST(`plugins/${enc(c.id)}/test`); if (r.ok) toast(`${c.name}: configuration is valid`); else openDialog((close) => <Dialog size="large" title={`${c.name}: configuration test failed`} close={close}><LogView text={r.output || ''} /></Dialog>); };
  const config = async (c: any) => {
    const r = await GET(`plugins/${enc(c.id)}/config`);
    if (!r.exists || r.content == null || r.binary) throw new Error('The configuration file was not found or is not text.');
    openEditor({ title: c.name, meta: r.path, name: /nginx/i.test(c.id) ? 'x.nginx' : r.path, text: r.content, saveLabel: 'Test and save', save: async (content) => { await PUT(`plugins/${enc(c.id)}/config?test=true`, { content }); await q.reload(); } });
  };
  return (
    <Panel title="Software">
      <Load q={q}>{(d) => <Table rows={d.components} id={(c) => c.id} empty={<Empty icon="tune" title="No supported software found" />} columns={[
        { head: 'Name', sort: (c) => c.name, cell: (c) => <Two a={c.name} b={c.unit} /> },
        { head: 'Version', grow: true, cell: (c) => <span className="mono">{c.installed ? c.version || 'unknown' : 'not installed'}</span> },
        { head: 'State', cell: (c) => (c.service?.exists ? <Status tone={c.service.active ? 'ok' : 'neutral'}>{c.service.active ? 'Running' : 'Stopped'}</Status> : '') },
        { head: 'At boot', cell: (c) => c.service?.exists && bootSwitch(`plugins/${enc(c.id)}`, c.name, c.service, q.reload) },
      ]} actions={(c) => [
        ...(c.service?.exists ? serviceActions(`plugins/${enc(c.id)}`, c.name, c.service, q.reload) : []),
        c.config && { label: 'Edit configuration', icon: 'edit', main: true, onClick: () => config(c) },
        c.has_test && { label: 'Test configuration', icon: 'task_alt', onClick: () => test(c) },
      ]} />}</Load>
    </Panel>
  );
}
export default function Page() {
  const [tab, setTab] = useQueryState<'services' | 'software'>('tab', 'services');
  return <><Tabs value={tab} onChange={setTab} items={[{ id: 'services', label: 'Services' }, { id: 'software', label: 'Software and configuration' }]} />{tab === 'services' ? <Services /> : <Software />}</>;
}
