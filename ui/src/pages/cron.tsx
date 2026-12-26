import { api, DEL, enc, POST, useApi } from '../api';
import { useSession } from '../app';
import { plural } from '../format';
import { useQueryState } from '../router';
import { Button, confirm, Empty, FormDialog, FormGrid, Load, openDialog, Panel, Search, Select, Switch, Table, TextField, toast, Two, useForm } from '../ui';
import { startJob } from '../ui/shared';

const DAY = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'];
/** Plain words for the common shapes; anything else keeps its cron syntax. */
export function describe(s: string): string {
  const macro: Record<string, string> = { '@reboot': 'At startup', '@hourly': 'Every hour', '@daily': 'Every day at 00:00', '@midnight': 'Every day at 00:00', '@weekly': 'Every Sunday at 00:00', '@monthly': 'Monthly on day 1 at 00:00', '@yearly': 'Every year on 1 January', '@annually': 'Every year on 1 January' };
  if (macro[s]) return macro[s];
  const [m, h, d, mo, w] = s.split(/\s+/) as [string, string, string, string, string];
  const n = (x?: string) => !!x && /^\d+$/.test(x);
  const at = `${h?.padStart(2, '0')}:${m?.padStart(2, '0')}`;
  if (mo !== '*') return s;
  if (d === '*' && w === '*') {
    if (m === '*' && h === '*') return 'Every minute';
    if (/^\*\/\d+$/.test(m) && h === '*') return `Every ${m.slice(2)} minutes`;
    if (n(m) && h === '*') return m === '0' ? 'Every hour' : `Every hour at minute ${m}`;
    if (n(m) && /^\*\/\d+$/.test(h)) return `Every ${h.slice(2)} hours`;
    if (n(m) && n(h)) return `Every day at ${at}`;
  }
  if (n(m) && n(h) && d === '*' && n(w)) return `Every ${DAY[Number(w)]} at ${at}`;
  if (n(m) && n(h) && d === '*' && w === '1-5') return `Weekdays at ${at}`;
  if (n(m) && n(h) && n(d) && w === '*') return `Monthly on day ${d} at ${at}`;
  return s;
}
function JobForm({ j, presets, close, done }: { j?: any; presets: any[]; close: () => void; done: () => Promise<void> }) {
  const { health } = useSession();
  const f = useForm({ schedule: j?.schedule ?? '0 2 * * *', command: j?.command ?? '', comment: j?.comment ?? '' });
  const words = describe(f.v.schedule.trim());
  return (
    <FormDialog title={j ? 'Edit cron job' : 'New cron job'} submit={j ? 'Save' : 'Create job'} close={close} onSubmit={async () => {
      const body = { schedule: f.v.schedule.trim(), command: f.v.command.trim(), comment: f.v.comment.trim() };
      if (j) await api('PUT', 'cron', { line: j.line, ...body }); else await POST('cron', body);
      toast(j ? 'Job saved' : 'Job created');
      void done();
    }}>
      <FormGrid>
        <Select label="Repeat" value={presets.some((p) => p.schedule === f.v.schedule) ? f.v.schedule : ''} onChange={(v) => v && f.set({ schedule: v })} options={[...presets.map((p): [string, string] => [p.schedule, p.label]), ['', 'Custom']]} />
        <TextField label="Schedule" mono required hint={words !== f.v.schedule.trim() ? `${words}, server time (${health.server_timezone})` : 'minute hour day month weekday'} {...f.bind('schedule')} />
        <TextField label="Command" mono required wide autoFocus placeholder="/usr/local/bin/task.sh" hint="Runs as root." {...f.bind('command')} />
        <TextField label="Note (optional)" wide {...f.bind('comment')} />
      </FormGrid>
    </FormDialog>
  );
}
export default function Cron() {
  const q = useApi<{ jobs: any[]; presets: any[] }>('cron');
  const [find, setFind] = useQueryState('q', '');
  const edit = (j?: any) => { openDialog((close) => <JobForm j={j} presets={q.data?.presets ?? []} close={close} done={q.reload} />); };
  return (
    <Panel title="Cron jobs" meta={q.data && plural(q.data.jobs.length, 'job')} actions={<><Search value={find} onChange={setFind} /><Button icon="add" kind="filled" onClick={() => edit()}>New job</Button></>}>
      <Load q={q}>{(d) => <Table rows={d.jobs} id={(j) => j.line} filter={[find, (j) => `${j.command} ${j.comment}`]} onOpen={edit} empty={<Empty icon="schedule" title="No cron jobs" action={<Button kind="tonal" onClick={() => edit()}>New job</Button>}>Run a command on a schedule.</Empty>} columns={[
        { head: 'When', cell: (j) => <Two a={describe(j.schedule)} b={describe(j.schedule) !== j.schedule && <span className="mono">{j.schedule}</span>} /> },
        { head: 'Command', grow: true, cell: (j) => <Two a={<span className="mono line" style={{ fontWeight: 400 }} title={j.command}>{j.command}</span>} b={j.comment} /> },
        { head: 'On', cell: (j) => <Switch hideLabel label="Enabled" checked={j.enabled} onChange={async (enabled) => { await POST('cron/toggle', { line: j.line, enabled }); await q.reload(); }} /> },
      ]} actions={(j) => [
        { label: 'Run now', icon: 'play_arrow', main: true, onClick: async () => { if (await confirm({ title: 'Run this command now?', body: <pre className="command">{j.command}</pre>, action: 'Run' })) await startJob(POST('cron/run', { line: j.line })); } },
        { label: 'Edit', icon: 'edit', onClick: () => edit(j) },
        { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: 'Delete this job?', body: <pre className="command">{j.command}</pre>, action: 'Delete', danger: true })) { await DEL(`cron?line=${enc(j.line)}`); toast('Job deleted'); await q.reload(); } } },
      ]} />}</Load>
    </Panel>
  );
}
