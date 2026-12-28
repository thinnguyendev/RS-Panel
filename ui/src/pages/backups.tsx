import { useRef, useState } from 'react';
import { apiUrl, can, DEL, enc, isMember, POST, PUT, useApi } from '../api';
import { useSession } from '../app';
import { fmtAgo, fmtBytes, fmtTime, plural } from '../format';
import { useQueryState } from '../router';
import { DrivePanel, folderExample, openDriveSetup, type Drive } from './drive';
import { Banner, Button, confirm, Empty, FormDialog, FormGrid, Load, openDialog, Panel, Search, Segmented, Select, Status, Switch, Table, Tag, TextField, toast, Two, useForm } from '../ui';
import { InstallButton } from '../ui/apps';

interface Plan { id: string; kind: string; target: string; frequency: string; hour: number; minute: number; weekday: number; monthday: number; keep: number; enabled: boolean; remote: string; per_day: number; drive: boolean; folder: string; keep_remote: number; remote_only: boolean; owner: number; next_run: number | null; last_run: number | null; last_status: string; last_message: string }
const KINDS: Record<string, string> = { site: 'Website files', mysql: 'MySQL database', postgres: 'PostgreSQL database', panel: 'Panel settings' };
const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const pad = (n: number) => String(n).padStart(2, '0');
const when = (p: Plan) => `${p.frequency === 'daily' ? 'Daily' : p.frequency === 'weekly' ? DAYS[p.weekday] : `Day ${p.monthday} of the month`} at ${pad(p.hour)}:${pad(p.minute)}${p.per_day > 1 ? `, then every ${24 / p.per_day} h` : ''}`;
const PER_DAY = [1, 2, 3, 4, 6, 8, 12, 24];

function PlanForm({ p, rclone, tz, drive, close, done }: { p?: Plan; drive: Drive;  rclone: { installed: boolean; remotes: string[] }; tz: string; close: () => void; done: () => Promise<void> }) {
  const { health } = useSession();
  const sites = useApi<{ sites: any[] }>(health.hosting && can('sites.view') ? 'sites' : null);
  const dbs = useApi(can('db.view') ? 'databases' : null);
  const f = useForm({ kind: p?.kind ?? (health.hosting ? 'site' : 'mysql'), target: p?.target ?? '', frequency: p?.frequency ?? 'daily', time: p ? `${pad(p.hour)}:${pad(p.minute)}` : '03:00', weekday: String(p?.weekday ?? 0), monthday: String(p?.monthday || 1), keep: String(p?.keep ?? 7), remote: p?.remote ?? '', enabled: p?.enabled ?? true, per_day: String(p?.per_day ?? 1), drive: p?.drive ?? false, folder: p?.folder || drive.default_folder, keep_remote: String(p?.keep_remote ?? 30), remote_only: p?.remote_only ?? false });
  const away = f.v.drive || !!f.v.remote.trim();
  const targets: string[] = f.v.kind === 'site' ? (sites.data?.sites ?? []).filter((s) => s.kind === 'static' || s.kind === 'php').map((s) => s.name) : f.v.kind === 'panel' ? [] : (dbs.data?.[f.v.kind]?.databases ?? []).map((d: any) => d.name);
  const target = targets.includes(f.v.target) ? f.v.target : targets[0] ?? '';
  return (
    <FormDialog title={p ? 'Edit schedule' : 'Schedule a backup'} submit="Save schedule" close={close} disabled={f.v.kind !== 'panel' && !target} onSubmit={async () => {
      const [hour, minute] = f.v.time.split(':').map(Number);
      await PUT('backup-plans', { id: p?.id ?? '', kind: f.v.kind, target: f.v.kind === 'panel' ? '' : target, frequency: f.v.frequency, hour, minute, weekday: Number(f.v.weekday), monthday: Number(f.v.monthday), keep: Number(f.v.keep), remote: f.v.remote.trim(), enabled: f.v.enabled, per_day: Number(f.v.per_day), drive: f.v.drive, folder: f.v.folder.trim(), keep_remote: Number(f.v.keep_remote), remote_only: away && f.v.remote_only });
      toast('Schedule saved');
      void done();
    }}>
      <FormGrid>
        <Select label="Back up" value={f.v.kind} onChange={(kind) => f.set({ kind, target: '' })} options={Object.entries(KINDS).filter(([k]) => (k !== 'site' || health.hosting) && !(isMember() && k === 'panel'))} />
        {f.v.kind !== 'panel' && <Select label={f.v.kind === 'site' ? 'Website' : 'Database'} value={target} onChange={(v) => f.set({ target: v })} options={targets.length ? targets : [['', 'Nothing to back up']]} />}
        <Select label="Repeat" {...f.bind('frequency')} options={[['daily', 'Every day'], ['weekly', 'Every week'], ['monthly', 'Every month']]} />
        {f.v.frequency === 'weekly' && <Select label="On" {...f.bind('weekday')} options={DAYS.map((d, i): [string, string] => [String(i), d])} />}
        {f.v.frequency === 'monthly' && <TextField label="Day of month" type="number" min={1} max={28} required {...f.bind('monthday')} />}
        <TextField label={Number(f.v.per_day) > 1 ? 'First backup at' : 'Time'} type="time" required hint={`Server time (${tz})`} {...f.bind('time')} />
        <Select label="Backups per day" {...f.bind('per_day')} options={PER_DAY.map((n): [string, string] => [String(n), n === 1 ? 'Once' : `${n} times, every ${24 / n} h`])} />
      </FormGrid>
      <Switch label="Copy to Google Drive" {...f.check('drive')} disabled={!drive.connected && !f.v.drive} />
      {!drive.connected && <Banner tone="info" action={can('backups.create') && <Button kind="text" onClick={() => { close(); openDriveSetup(drive, done); }}>Connect</Button>}>Google Drive is not connected yet.</Banner>}
      {f.v.drive && <FormGrid>
        <TextField label="Folder in Drive" mono wide required hint={folderExample(f.v.folder, f.v.kind, target, health.hostname)} {...f.bind('folder')} />
        <p className="muted small wide">You can use {'{host} {type} {name} {date} {time} {year} {month} {day}'}. A slash starts a subfolder.</p>
        <TextField label="Copies to keep in Drive" type="number" min={1} max={1000} required hint="Older ones made by this schedule are deleted for good." {...f.bind('keep_remote')} />
      </FormGrid>}
      {!isMember() && <FormGrid><TextField label="Off-site copy (optional)" mono wide placeholder={rclone.remotes[0] ? `${rclone.remotes[0]}backups` : 'remote:folder'} disabled={!rclone.installed} hint={rclone.installed ? 'An rclone destination, for example r2:my-bucket/server. Off-site copies are never deleted.' : 'Needs rclone, which copies to S3, R2, SFTP and others.'} {...f.bind('remote')} />
      </FormGrid>}
      {!isMember() && !rclone.installed && <div><InstallButton id="rclone">Install rclone</InstallButton></div>}
      {away && <Switch label="Delete the local file after it was copied" {...f.check('remote_only')} />}
      {!(away && f.v.remote_only) && <FormGrid><TextField label="Copies to keep on this server" type="number" min={1} max={isMember() ? 30 : 365} required hint="Older local copies are deleted." {...f.bind('keep')} /></FormGrid>}
      <Switch label="Active" {...f.check('enabled')} />
    </FormDialog>
  );
}

export default function Backups() {
  const plans = useApi<{ plans: Plan[]; rclone: { installed: boolean; remotes: string[] }; timezone: string }>('backup-plans', 10_000);
  const drive = useApi<Drive>('drive');
  const files = useApi<{ backups: any[] }>('backups', 30_000);
  const [find, setFind] = useQueryState('q', '');
  const [kind, setKind] = useState<'all' | 'site' | 'database' | 'panel'>('all');
  const input = useRef<HTMLInputElement>(null);
  const edit = (p?: Plan) => can('backups.create') && plans.data && drive.data && openDialog((close) => <PlanForm p={p} drive={drive.data!} rclone={plans.data!.rclone ?? { installed: false, remotes: [] }} tz={plans.data!.timezone} close={close} done={async () => { await Promise.all([plans.reload(), drive.reload()]); }} />);
  const all = files.data?.backups ?? [];
  const label: Record<string, string> = { site: 'Website', database: 'Database', panel: 'Panel', other: 'Other' };
  return (
    <>
      <Panel title="Schedules" actions={can('backups.create') && <Button icon="add" kind="filled" onClick={() => { edit(); }}>Schedule a backup</Button>}>
        <Load q={plans} rows={3}>{(d) => <Table rows={d.plans} id={(p) => p.id} onOpen={(p) => { if (p.owner === 0 || isMember()) edit(p); }} empty={<Empty icon="schedule" title="No automatic backups">Schedule websites{isMember() ? ' and databases' : ', databases and the panel itself'}, and choose how many copies to keep.</Empty>} columns={[
          { head: 'What', cell: (p) => <Two a={p.target || KINDS[p.kind]} b={p.target && KINDS[p.kind]} /> },
          { head: 'When', cell: (p) => <span className="nowrap">{when(p)}</span> },
          { head: 'On this server', cell: (p) => (p.remote_only ? 'Deleted after copying' : plural(p.keep, 'copy', 'copies')) },
          { head: 'Off-site', cell: (p) => [p.drive && `Google Drive, ${plural(p.keep_remote, 'copy', 'copies')}`, p.remote].filter(Boolean).join('; ') || 'No' },
          { head: 'Last run', grow: true, cell: (p) => <span title={p.last_message}><Status tone={p.last_status === 'success' ? 'ok' : p.last_status === 'failed' ? 'bad' : p.last_status === 'running' ? 'info' : 'neutral'}>{p.last_status === 'running' ? 'Running now' : p.last_run ? `${p.last_status === 'failed' ? 'Failed' : 'OK'} ${fmtAgo(p.last_run)}` : 'Not run yet'}</Status>{p.last_status === 'failed' && <span className="muted small"> {p.last_message}</span>}</span> },
          { head: 'Next', cell: (p) => (p.enabled && p.next_run ? <span className="nowrap">{fmtAgo(p.next_run)}</span> : <Tag>paused</Tag>) },
        ]} actions={(p) => (!can('backups.create') ? [] : [
          { label: 'Run now', icon: 'play_arrow', main: true, disabled: p.last_status === 'running', onClick: async () => { await POST(`backup-plans/${p.id}/run`); toast('Backup started'); setTimeout(() => { void plans.reload(); void files.reload(); }, 1500); } },
          (p.owner === 0 || isMember()) && { label: 'Edit', icon: 'edit', onClick: () => { edit(p); } },
          { label: p.enabled ? 'Pause' : 'Resume', icon: p.enabled ? 'pause' : 'play_arrow', disabled: p.owner !== 0 && !isMember(), onClick: async () => { await PUT('backup-plans', { ...p, enabled: !p.enabled }); await plans.reload(); } },
          { label: 'Delete schedule', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: 'Delete this schedule?', body: 'Existing backup files are kept.', action: 'Delete', danger: true })) { await DEL(`backup-plans/${p.id}`); await plans.reload(); } } },
        ])} />}</Load>
      </Panel>
      <DrivePanel q={drive} edit={can('backups.create')} />
      <Panel title="Backup files" meta={files.data && `${plural(all.length, 'file')}, ${fmtBytes(all.reduce((a, b) => a + b.size, 0))}`} actions={<>
        <Search value={find} onChange={setFind} />
        {can('db.restore') && <Button icon="upload" onClick={() => input.current?.click()}>Upload .sql</Button>}
        {!isMember() && <Button icon="cloud_upload" onClick={async () => { await POST('backups', { include_config: true }); toast('Panel backup created'); await files.reload(); }}>Back up panel</Button>}
        <input ref={input} type="file" accept=".sql" hidden onChange={async (e) => { const f = e.target.files?.[0]; e.target.value = ''; if (!f) return; const form = new FormData(); form.append('file', f, f.name); toast('Uploading…'); try { await POST('backup-upload', form); toast('Dump uploaded. Restore it from Databases.'); await files.reload(); } catch (x) { toast((x as Error).message, 'error'); } }} />
      </>}>
        <div style={{ padding: '8px var(--pad)', overflowX: 'auto' }}><Segmented label="Type" value={kind} onChange={setKind} items={[{ id: 'all', label: 'All' }, { id: 'site', label: 'Websites' }, { id: 'database', label: 'Databases' }, ...(isMember() ? [] : [{ id: 'panel' as const, label: 'Panel' }])]} /></div>
        <Load q={files}>{() => <Table rows={all.filter((b) => kind === 'all' || b.kind === kind)} id={(b) => b.name} sort={[3, -1]} filter={[find, (b) => b.name]} empty={<Empty icon="cloud_upload" title="No backup files" />} columns={[
          { head: 'File', grow: true, sort: (b) => b.name, cell: (b) => <span className="mono break">{b.name}</span> },
          { head: 'Type', cell: (b) => label[b.kind] ?? b.kind },
          { head: 'Size', end: true, sort: (b) => b.size, cell: (b) => fmtBytes(b.size) },
          { head: 'Created', sort: (b) => b.modified, cell: (b) => <span className="nowrap">{fmtTime(b.modified)}</span> },
        ]} actions={(b) => [
          { label: 'Download', icon: 'download', main: true, download: true, href: apiUrl(`backups/${enc(b.name)}`) },
          b.kind === 'panel' && !isMember() && { label: 'Restore panel', icon: 'settings_backup_restore', onClick: async () => { if (await confirm({ title: 'Restore the panel database?', body: 'Accounts, settings and history return to the state in this backup.', action: 'Restore', danger: true })) { const r = await POST(`backups/${enc(b.name)}/restore`); toast(r.message || 'Panel database restored'); } } },
          can('backups.create') && { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: 'Delete this backup?', body: b.name, action: 'Delete', danger: true })) { await DEL(`backups/${enc(b.name)}`); toast('Backup deleted'); await files.reload(); } } },
        ]} />}</Load>
        <Banner tone="neutral">Files stay on this server unless a schedule copies them elsewhere.{!isMember() && ' Panel backups contain secrets, so store downloads safely.'}</Banner>
      </Panel>
    </>
  );
}
