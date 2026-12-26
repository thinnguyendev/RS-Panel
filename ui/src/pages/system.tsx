import { useState } from 'react';
import { POST, PUT, qs, useApi } from '../api';
import { useSession } from '../app';
import { dirName, fmtAgo, fmtBytes, fmtDuration, fmtPct, plural } from '../format';
import { useQueryState } from '../router';
import { Banner, Button, Checkbox, confirm, Empty, Facts, FormDialog, IconButton, Load, Meter, openDialog, Panel, Select, SettingRow, Switch, Table, Tabs, Tag, TextField, toast, useForm } from '../ui';
import { Bars } from '../ui/chart';
import { JobStatus, openJob, startJob, type Job } from '../ui/shared';

function Rename({ value, close, done }: { value: string; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ v: value });
  return <FormDialog size="small" title="Change hostname" submit="Change" close={close} onSubmit={async () => { await PUT('host', { hostname: f.v.v.trim() }); toast('Hostname changed'); void done(); }}><TextField label="Hostname" mono required autoFocus {...f.bind('v')} /></FormDialog>;
}
function Zone({ value, close, done }: { value: string; close: () => void; done: () => Promise<void> }) {
  const q = useApi<{ zones: string[] }>('timezones');
  const f = useForm({ v: value });
  return <FormDialog size="small" title="Server time zone" submit="Change" close={close} onSubmit={async () => { await PUT('host', { timezone: f.v.v }); toast('Time zone changed'); void done(); }}><Load q={q} rows={1}>{(d) => <Select label="Time zone" {...f.bind('v')} options={d.zones.includes(f.v.v) ? d.zones : [f.v.v, ...d.zones]} />}</Load><p className="muted">Affects cron, logs and backup schedules. The zone used to display dates is in Settings.</p></FormDialog>;
}
function Swap({ current, close, done }: { current: number; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ size: String(current || 2048) });
  return <FormDialog size="small" title="Panel swap file" submit="Apply" close={close} onSubmit={() => startJob(PUT('host/swap', { size_mb: Number(f.v.size) }), done)}><Select label="Size" {...f.bind('size')} options={[['0', 'Remove'], ['1024', '1 GB'], ['2048', '2 GB'], ['4096', '4 GB'], ['8192', '8 GB'], ['16384', '16 GB'], ...(['0', '1024', '2048', '4096', '8192', '16384'].includes(f.v.size) ? [] : [[f.v.size, `${f.v.size} MB`] as [string, string]])]} /><p className="muted">Creates /swapfile.rspanel and mounts it at boot. Other swap on the server is left alone.</p></FormDialog>;
}
function General() {
  const { refresh, health } = useSession();
  const host = useApi('host');
  const sys = useApi('system');
  const reload = async () => { await host.reload(); refresh(); };
  const power = async (action: 'reboot' | 'shutdown') => {
    const name = host.data.hostname;
    if (!(await confirm({ title: action === 'reboot' ? 'Restart the server?' : 'Shut down the server?', body: action === 'reboot' ? 'Every website and service goes offline until the server is back, usually within a few minutes.' : 'The server stays off until you start it from your hosting provider. This panel cannot turn it back on.', action: action === 'reboot' ? 'Restart' : 'Shut down', danger: true, type: name }))) return;
    await POST('host/power', { action, confirm: name });
    toast(action === 'reboot' ? 'Restarting. Reload this page in a minute or two.' : 'Shutting down');
  };
  return (
    <Load q={host}>{(h: any) => {
      const own = h.swaps.find((s: any) => s.managed);
      const i = sys.data?.info;
      return (
        <div className="stack narrow">
          {h.reboot_required && <Banner tone="warn" action={<Button kind="text" onClick={() => power('reboot')}>Restart</Button>}>A restart is needed to finish installing updates.</Banner>}
          <Panel title="Server">
            {i && <Facts items={[['Operating system', i.os], ['Kernel', `${i.kernel} (${i.arch})`], ['Processor', plural(i.cpus, 'core')], ['Memory', fmtBytes(i.total_mem)], ['Uptime', fmtDuration(i.uptime)], ['Panel version', health.version]]} />}
          </Panel>
          <Panel>
            <SettingRow title="Hostname" hint={<span className="mono">{h.hostname}</span>}><Button onClick={() => { openDialog((close) => <Rename value={h.hostname} close={close} done={reload} />); }}>Change</Button></SettingRow>
            <SettingRow title="Time zone" hint={`${h.timezone} · ${h.now} · ${h.ntp_synced ? 'clock synchronised' : 'clock not synchronised'}`}><Button onClick={() => { openDialog((close) => <Zone value={h.timezone} close={close} done={reload} />); }}>Change</Button></SettingRow>
            <SettingRow title="Swap" hint={h.swaps.length ? h.swaps.map((s: any) => `${s.path}: ${fmtBytes(s.used)} of ${fmtBytes(s.size)} used`).join(' · ') : 'None'}><Button onClick={() => { openDialog((close) => <Swap current={own ? Math.round(own.size / 1048576) : 0} close={close} done={host.reload} />); }}>{own ? 'Change' : 'Add swap file'}</Button></SettingRow>
            <SettingRow title="Power" hint="Restart or turn off the whole server"><Button icon="restart_alt" danger onClick={() => power('reboot')}>Restart</Button><Button icon="power_settings_new" danger kind="text" onClick={() => power('shutdown')}>Shut down</Button></SettingRow>
          </Panel>
        </div>
      );
    }}</Load>
  );
}
function Updates() {
  const q = useApi('host/updates');
  const install = (packages: string[], n: number) => async () => {
    if (await confirm({ title: `Install ${plural(n, 'update')}?`, body: 'Services may restart briefly while their packages are replaced. Your configuration files are kept.', action: 'Install' })) await startJob(POST('host/updates', { packages }), q.reload);
  };
  return (
    <Load q={q}>{(d: any) => {
      if (!d.supported) return <Empty icon="system_update_alt" title="Updates are managed only on Debian and Ubuntu" />;
      const sec = d.packages.filter((p: any) => p.security);
      return (
        <Panel title="Package updates" meta={d.checked && `checked ${fmtAgo(d.checked)}`} actions={<>
          <Button icon="refresh" onClick={() => startJob(POST('host/updates/refresh'), q.reload)}>Check</Button>
          {sec.length > 0 && sec.length < d.packages.length && <Button icon="security" onClick={install(sec.map((p: any) => p.name), sec.length)}>Security only ({sec.length})</Button>}
          {d.packages.length > 0 && <Button icon="system_update_alt" kind="filled" onClick={install([], d.packages.length)}>Install all ({d.packages.length})</Button>}
        </>}>
          {d.reboot_required && <Banner tone="warn">A restart is needed to finish earlier updates.</Banner>}
          <SettingRow title="Install security updates automatically" hint={d.auto_available ? 'Uses unattended-upgrades, once a day.' : 'Install the unattended-upgrades package to use this.'}><Switch hideLabel label="Automatic security updates" checked={d.auto_security} disabled={!d.auto_available} onChange={async (enabled) => { await PUT('host/updates/auto', { enabled }); await q.reload(); }} /></SettingRow>
          <div style={{ borderBlockStart: 'var(--hairline)' }}><Table rows={d.packages} id={(p: any) => p.name} empty={<Empty icon="check_circle" title="Everything is up to date" />} columns={[
            { head: 'Package', sort: (p: any) => p.name, cell: (p: any) => p.name },
            { head: 'Installed', cell: (p: any) => <span className="mono break">{p.current}</span> },
            { head: 'New version', grow: true, cell: (p: any) => <span className="mono break">{p.version}</span> },
            { head: '', sort: (p: any) => (p.security ? 0 : 1), cell: (p: any) => p.security && <Tag tone="warn">security</Tag> },
          ]} actions={(p: any) => [{ label: 'Install', icon: 'download', onClick: install([p.name], 1) }]} /></div>
        </Panel>
      );
    }}</Load>
  );
}
function Storage() {
  const sys = useApi('system');
  const clean = useApi('host/cleanup');
  const [path, setPath] = useState('/');
  const du = useApi(`host/disk-usage?${qs({ path })}`);
  const [pick, setPick] = useState<string[]>([]);
  return (
    <>
      <Panel title="Disks"><Load q={sys} rows={2}>{(d: any) => <Table rows={d.info.disks} id={(x: any) => x.mount} columns={[
        { head: 'Mounted at', cell: (x: any) => <span className="mono">{x.mount}</span> },
        { head: 'Used', grow: true, cell: (x: any) => <Meter value={x.percent} label={`Used on ${x.mount}`} /> },
        { head: '', end: true, cell: (x: any) => `${fmtPct(x.percent)} · ${fmtBytes(x.used)} of ${fmtBytes(x.total)}` },
        { head: 'Free', end: true, cell: (x: any) => fmtBytes(x.available) },
        { head: 'Type', wideOnly: true, cell: (x: any) => x.fs },
      ]} />}</Load></Panel>
      <div className="cols">
        <Panel title={<span className="mono">{du.data?.path ?? path}</span>} meta={du.data && fmtBytes(du.data.total)} actions={path !== '/' && <IconButton icon="arrow_upward" label="Parent folder" onClick={() => setPath(dirName(path) || '/')} />}>
          {du.loading && !du.data && <Banner tone="neutral">Measuring folders. A large disk can take a minute.</Banner>}
          <Load q={du} rows={8}>{(d: any) => <Bars format={fmtBytes} empty="This folder is empty." items={d.entries.map((e: any) => ({ key: e.path, label: <>{e.name}{e.is_dir && '/'}</>, value: e.size, onClick: e.is_dir ? () => setPath(e.path) : undefined }))} />}</Load>
        </Panel>
        <Panel title="Free up space" actions={<Button kind="filled" icon="cleaning_services" disabled={!pick.length} onClick={async () => { if (await confirm({ title: 'Clean up the selected items?', body: 'The files are deleted permanently.', action: 'Clean up', danger: true })) { await startJob(POST('host/cleanup', { items: pick }), async () => { await Promise.all([clean.reload(), sys.reload()]); }); setPick([]); } }}>Clean up</Button>}>
          <Load q={clean} rows={4}>{(d: any) => <>{d.items.map((i: any) => <SettingRow key={i.id} title={<Checkbox label={i.label} checked={pick.includes(i.id)} onChange={(on) => setPick(on ? [...pick, i.id] : pick.filter((x) => x !== i.id))} />} hint={i.detail}><span className="num">{fmtBytes(i.size)}</span></SettingRow>)}</>}</Load>
        </Panel>
      </div>
    </>
  );
}
function Jobs() {
  const q = useApi<{ jobs: Job[] }>('jobs', 5000);
  return <Panel title="Background jobs" meta="Updates, restores, clean-ups and manual cron runs"><Load q={q}>{(d) => <Table rows={d.jobs} id={(j) => j.id} onOpen={(j) => openJob(j)} empty={<Empty icon="work" title="No jobs yet" />} columns={[
    { head: 'Job', grow: true, cell: (j) => j.title }, { head: 'Result', cell: (j) => <JobStatus job={j} /> }, { head: 'Started', cell: (j) => fmtAgo(j.started) }, { head: 'Took', end: true, cell: (j) => j.finished && fmtDuration(Math.max(0, j.finished - j.started)) }, { head: 'By', cell: (j) => j.user },
  ]} />}</Load></Panel>;
}
type Tab = 'general' | 'updates' | 'storage' | 'jobs';
export default function System() {
  const [tab, setTab] = useQueryState<Tab>('tab', 'general');
  const u = useApi('host/updates');
  return <><Tabs value={tab} onChange={setTab} items={[{ id: 'general', label: 'General' }, { id: 'updates', label: 'Updates', count: u.data?.packages.length || undefined }, { id: 'storage', label: 'Storage' }, { id: 'jobs', label: 'Jobs' }]} />{tab === 'general' ? <General /> : tab === 'updates' ? <Updates /> : tab === 'storage' ? <Storage /> : <Jobs />}</>;
}
