import { enc, POST, PUT, useApi } from '../api';
import { fmtAgo, fmtShort } from '../format';
import { Button, Empty, FormGrid, Load, Panel, Status, Switch, Table, Tag, TextField, toast, Two, useForm, type Tone } from '../ui';

const TONE: Record<string, Tone> = { critical: 'bad', warning: 'warn', info: 'info' };
function Rules({ s, reload }: { s: any; reload: () => Promise<void> }) {
  const f = useForm({ ...s });
  const n = (k: string, label: string, min: number, max: number, step = 1) => <TextField label={label} type="number" min={min} max={max} step={step} {...f.bind(k)} />;
  return (
    <Panel title="Rules and notifications" pad actions={<Switch label={f.v.enabled ? 'On' : 'Off'} {...f.check('enabled')} />}>
      <FormGrid>
        {n('disk_percent', 'Disk use above (%)', 50, 99)}
        {n('memory_percent', 'Memory use above (%)', 50, 99)}
        {n('load_per_core', 'Load per core above', 0.5, 64, 0.5)}
        {n('cert_days', 'Certificate expires within (days)', 1, 90)}
        {n('ssh_failures_10m', 'Failed SSH sign-ins in 10 min', 5, 10000)}
        {n('interval_secs', 'Check every (seconds)', 30, 3600, 10)}
        <TextField label="Webhook URL" mono placeholder="https://hooks.example.com/…" hint="Receives a JSON POST for each alert." {...f.bind('webhook_url')} />
        <TextField label="Email" placeholder="ops@example.com" hint="Needs a working mail server." {...f.bind('email')} />
      </FormGrid>
      <Switch label="Also notify when a problem clears" {...f.check('notify_on_resolve')} />
      <div className="row wrap">
        <Button kind="filled" onClick={async () => {
          const num = Object.fromEntries(['disk_percent', 'memory_percent', 'load_per_core', 'cert_days', 'ssh_failures_10m', 'interval_secs'].map((k) => [k, Number(f.v[k])]));
          await PUT('alerts', { ...f.v, ...num, webhook_url: f.v.webhook_url.trim(), email: f.v.email.trim() });
          toast('Alert rules saved');
          await reload();
        }}>Save rules</Button>
        <Button icon="send" onClick={async () => {
          const r = await POST('alerts/test');
          if (!r.results?.length) throw new Error('Add a webhook or email and save first.');
          const bad = r.results.filter((x: any) => !x.ok);
          if (bad.length) throw new Error(bad.map((x: any) => `${x.channel}: ${x.error || 'failed'}`).join(' · '));
          toast('Test notification sent');
        }}>Send test</Button>
      </div>
    </Panel>
  );
}
export default function Alerts() {
  const q = useApi('alerts', 30_000);
  const h = useApi('alerts/history');
  const reload = async () => { await Promise.all([q.reload(), h.reload()]); };
  return (
    <Load q={q}>{(d: any) => (
      <>
        <Panel title="Open alerts" actions={<Button icon="refresh" onClick={async () => { const r = await POST('alerts/run'); toast(r.enabled ? (r.active ? `${r.active} open` : 'All clear') : 'Alerts are off'); await reload(); }}>Check now</Button>}>
          <Table rows={d.active as any[]} id={(a) => a.key} empty={<Empty icon="check_circle" title={d.settings.enabled ? 'All clear' : 'Alerts are off'} />} columns={[
            { head: 'Alert', grow: true, cell: (a) => <Two a={a.title} b={a.detail} /> }, { head: '', cell: (a) => <Tag tone={TONE[a.severity]}>{a.severity}</Tag> }, { head: 'Since', cell: (a) => <span className="nowrap">{fmtAgo(a.ts)}</span> },
          ]} actions={(a) => [{ label: 'Mark as resolved', icon: 'check', onClick: async () => { await POST(`alerts/${enc(a.key)}/resolve`); await reload(); } }]} />
        </Panel>
        <Rules key={JSON.stringify(d.settings)} s={d.settings} reload={reload} />
        <Panel title="History"><Load q={h}>{(r: any) => <Table rows={r.alerts as any[]} id={(a) => a.id ?? a.key + a.ts} limit={30} empty={<Empty icon="history" title="No alerts yet" />} columns={[
          { head: 'Alert', grow: true, cell: (a) => <Two a={a.title} b={a.detail} /> }, { head: 'Severity', cell: (a) => <Tag tone={TONE[a.severity]}>{a.severity}</Tag> }, { head: 'Opened', sort: (a) => a.ts, cell: (a) => <span className="nowrap">{fmtShort(a.ts)}</span> }, { head: 'State', cell: (a) => (a.resolved_at ? <Status tone="ok">Resolved {fmtShort(a.resolved_at)}</Status> : <Status tone="bad">Open</Status>) },
        ]} />}</Load></Panel>
      </>
    )}</Load>
  );
}
