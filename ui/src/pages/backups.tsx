import { useRef, useState } from 'react';
import { apiUrl, DEL, enc, POST, PUT, useApi } from '../api';
import { useSession } from '../app';
import { fmtAgo, fmtBytes, fmtTime, plural } from '../format';
import { useQueryState } from '../router';
import { Banner, Button, confirm, Empty, FormDialog, FormGrid, Load, openDialog, Panel, Search, Segmented, Select, Status, Switch, Table, Tag, TextField, toast, Two, useForm } from '../ui';

interface Plan { id: string; kind: string; target: string; frequency: string; hour: number; minute: number; weekday: number; monthday: number; keep: number; enabled: boolean; remote: string; next_run: number | null; last_run: number | null; last_status: string; last_message: string }
const KINDS: Record<string, string> = { site: 'Website files', mysql: 'MySQL database', postgres: 'PostgreSQL database', panel: 'Panel settings' };
const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const pad = (n: number) => String(n).padStart(2, '0');
const when = (p: Plan) => `${p.frequency === 'daily' ? 'Daily' : p.frequency === 'weekly' ? DAYS[p.weekday] : `Day ${p.monthday} of the month`} at ${pad(p.hour)}:${pad(p.minute)}`;

function PlanForm({ p, rclone, tz, close, done }: { p?: Plan; rclone: { installed: boolean; remotes: string[] }; tz: string; close: () => void; done: () => Promise<void> }) {
  const { health } = useSession();
  const sites = useApi<{ sites: any[] }>(health.hosting ? 'sites' : null);
  const dbs = useApi('databases');
  const f = useForm({ kind: p?.kind ?? (health.hosting ? 'site' : 'mysql'), target: p?.target ?? '', frequency: p?.frequency ?? 'daily', time: p ? `${pad(p.hour)}:${pad(p.minute)}` : '03:00', weekday: String(p?.weekday ?? 0), monthday: String(p?.monthday || 1), keep: String(p?.keep ?? 7), remote: p?.remote ?? '', enabled: p?.enabled ?? true });
  const targets: string[] = f.v.kind === 'site' ? (sites.data?.sites ?? []).filter((s) => s.kind === 'static' || s.kind === 'php').map((s) => s.name) : f.v.kind === 'panel' ? [] : (dbs.data?.[f.v.kind]?.databases ?? []).map((d: any) => d.name);
  const target = targets.includes(f.v.target) ? f.v.target : targets[0] ?? '';
  return (
    <FormDialog title={p ? 'Edit schedule' : 'Schedule a backup'} submit="Save schedule" close={close} disabled={f.v.kind !== 'panel' && !target} onSubmit={async () => {
      const [hour, minute] = f.v.time.split(':').map(Number);
      await PUT('backup-plans', { id: p?.id ?? '', kind: f.v.kind, target: f.v.kind === 'panel' ? '' : target, frequency: f.v.frequency, hour, minute, weekday: Number(f.v.weekday), monthday: Number(f.v.monthday), keep: Number(f.v.keep), remote: f.v.remote.trim(), enabled: f.v.enabled });
      toast('Schedule saved');
      void done();
    }}>
      <FormGrid>
        <Select label="Back up" value={f.v.kind} onChange={(kind) => f.set({ kind, target: '' })} options={Object.entries(KINDS).filter(([k]) => k !== 'site' || health.hosting)} />
        {f.v.kind !== 'panel' && <Select label={f.v.kind === 'site' ? 'Website' : 'Database'} value={target} onChange={(v) => f.set({ target: v })} options={targets.length ? targets : [['', 'Nothing to back up']]} />}
        <Select label="Repeat" {...f.bind('frequency')} options={[['daily', 'Every day'], ['weekly', 'Every week'], ['monthly', 'Every month']]} />
        {f.v.frequency === 'weekly' && <Select label="On" {...f.bind('weekday')} options={DAYS.map((d, i): [string, string] => [String(i), d])} />}
        {f.v.frequency === 'monthly' && <TextField label="Day of month" type="number" min={1} max={28} required {...f.bind('monthday')} />}
        <TextField label="Time" type="time" required hint={`Server time (${tz})`} {...f.bind('time')} />
        <TextField label="Copies to keep" type="number" min={1} max={365} required hint="Older local copies are deleted." {...f.bind('keep')} />
        <TextField label="Off-site copy (optional)" mono wide placeholder={rclone.remotes[0] ? `${rclone.remotes[0]}backups` : 'remote:folder'} disabled={!rclone.installed} hint={rclone.installed ? 'An rclone destination, for example r2:my-bucket/server. Off-site copies are never deleted.' : 'Install and configure rclone on the server to send copies to S3, R2, Google Drive and others.'} {...f.bind('remote')} />
      </FormGrid>
      <Switch label="Active" {...f.check('enabled')} />
    </FormDialog>
  );
}

export default function Backups() {
  const plans = useApi<{ plans: Plan[]; rclone: { installed: boolean; remotes: string[] }; timezone: string }>('backup-plans', 10_000);
  const files = useApi<{ backups: any[] }>('backups', 30_000);
  const [find, setFind] = useQueryState('q', '');
  const [kind, setKind] = useState<'all' | 'site' | 'database' | 'panel'>('all');
  const input = useRef<HTMLInputElement>(null);
  const edit = (p?: Plan) => plans.data && openDialog((close) => <PlanForm p={p} rclone={plans.data!.rclone} tz={plans.data!.timezone} close={close} done={plans.reload} />);
  const all = files.data?.backups ?? [];
  const label: Record<string, string> = { site: 'Website', database: 'Database', panel: 'Panel', other: 'Other' };
  return (
    <>
      <Panel title="Schedules" actions={<Button icon="add" kind="filled" onClick={() => { edit(); }}>Schedule a backup</Button>}>
        <Load q={plans} rows={3}>{(d) => <Table rows={d.plans} id={(p) => p.id} onOpen={edit} empty={<Empty icon="schedule" title="No automatic backups">Schedule websites, databases and the panel itself, and choose how many copies to keep.</Empty>} columns={[
          { head: 'What', cell: (p) => <Two a={p.target || KINDS[p.kind]} b={p.target && KINDS[p.kind]} /> },
          { head: 'When', cell: (p) => <span className="nowrap">{when(p)}</span> },
          { head: 'Keeps', cell: (p) => plural(p.keep, 'copy', 'copies') },
          { head: 'Off-site', cell: (p) => (p.remote ? <span className="mono">{p.remote}</span> : 'No') },
          { head: 'Last run', grow: true, cell: (p) => <span title={p.last_message}><Status tone={p.last_status === 'success' ? 'ok' : p.last_status === 'failed' ? 'bad' : p.last_status === 'running' ? 'info' : 'neutral'}>{p.last_status === 'running' ? 'Running now' : p.last_run ? `${p.last_status === 'failed' ? 'Failed' : 'OK'} ${fmtAgo(p.last_run)}` : 'Not run yet'}</Status>{p.last_status === 'failed' && <span className="muted small"> {p.last_message}</span>}</span> },
          { head: 'Next', cell: (p) => (p.enabled && p.next_run ? <span className="nowrap">{fmtAgo(p.next_run)}</span> : <Tag>paused</Tag>) },
        ]} actions={(p) => [
          { label: 'Run now', icon: 'play_arrow', main: true, disabled: p.last_status === 'running', onClick: async () => { await POST(`backup-plans/${p.id}/run`); toast('Backup started'); setTimeout(() => { void plans.reload(); void files.reload(); }, 1500); } },
          { label: 'Edit', icon: 'edit', onClick: () => { edit(p); } },
          { label: p.enabled ? 'Pause' : 'Resume', icon: p.enabled ? 'pause' : 'play_arrow', onClick: async () => { await PUT('backup-plans', { ...p, enabled: !p.enabled }); await plans.reload(); } },
          { label: 'Delete schedule', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: 'Delete this schedule?', body: 'Existing backup files are kept.', action: 'Delete', danger: true })) { await DEL(`backup-plans/${p.id}`); await plans.reload(); } } },
        ]} />}</Load>
      </Panel>
      <Panel title="Backup files" meta={files.data && `${plural(all.length, 'file')}, ${fmtBytes(all.reduce((a, b) => a + b.size, 0))}`} actions={<>
        <Search value={find} onChange={setFind} />
        <Button icon="upload" onClick={() => input.current?.click()}>Upload .sql</Button>
        <Button icon="cloud_upload" onClick={async () => { await POST('backups', { include_config: true }); toast('Panel backup created'); await files.reload(); }}>Back up panel</Button>
        <input ref={input} type="file" accept=".sql" hidden onChange={async (e) => { const f = e.target.files?.[0]; e.target.value = ''; if (!f) return; const form = new FormData(); form.append('file', f, f.name); toast('Uploading…'); try { await POST('backup-upload', form); toast('Dump uploaded. Restore it from Databases.'); await files.reload(); } catch (x) { toast((x as Error).message, 'error'); } }} />
      </>}>
        <div style={{ padding: '8px var(--pad)', overflowX: 'auto' }}><Segmented label="Type" value={kind} onChange={setKind} items={[{ id: 'all', label: 'All' }, { id: 'site', label: 'Websites' }, { id: 'database', label: 'Databases' }, { id: 'panel', label: 'Panel' }]} /></div>
        <Load q={files}>{() => <Table rows={all.filter((b) => kind === 'all' || b.kind === kind)} id={(b) => b.name} sort={[3, -1]} filter={[find, (b) => b.name]} empty={<Empty icon="cloud_upload" title="No backup files" />} columns={[
          { head: 'File', grow: true, sort: (b) => b.name, cell: (b) => <span className="mono break">{b.name}</span> },
          { head: 'Type', cell: (b) => label[b.kind] ?? b.kind },
          { head: 'Size', end: true, sort: (b) => b.size, cell: (b) => fmtBytes(b.size) },
          { head: 'Created', sort: (b) => b.modified, cell: (b) => <span className="nowrap">{fmtTime(b.modified)}</span> },
        ]} actions={(b) => [
          { label: 'Download', icon: 'download', main: true, download: true, href: apiUrl(`backups/${enc(b.name)}`) },
          b.kind === 'panel' && { label: 'Restore panel', icon: 'settings_backup_restore', onClick: async () => { if (await confirm({ title: 'Restore the panel database?', body: 'Accounts, settings and history return to the state in this backup.', action: 'Restore', danger: true })) { const r = await POST(`backups/${enc(b.name)}/restore`); toast(r.message || 'Panel database restored'); } } },
          { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: 'Delete this backup?', body: b.name, action: 'Delete', danger: true })) { await DEL(`backups/${enc(b.name)}`); toast('Backup deleted'); await files.reload(); } } },
        ]} />}</Load>
        <Banner tone="neutral">Files stay on this server unless a schedule sends them off-site. Panel backups contain secrets, so store downloads safely.</Banner>
      </Panel>
    </>
  );
}
