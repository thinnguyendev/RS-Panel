import { useEffect } from 'react';
import { enc, POST, PUT, useApi } from '../api';
import { fmtAgo, fmtShort, fmtTime } from '../format';
import { go, useQueryState } from '../router';
import { Button, Dialog, Empty, Facts, FormGrid, Load, openDialog, Panel, Status, Switch, Table, Tag, TextField, toast, Two, useForm } from '../ui';
import { ALERT_TONE, alertEvents, markAlerts, type Alert } from '../ui/shared';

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
/** Page where the cause of an alert can be looked at. */
const LOOK: [RegExp, string, string][] = [
  [/^cve/, '/security?tab=cve', 'Open vulnerabilities'], [/^waf/, '/waf', 'Open WAF'], [/^firewall/, '/firewall', 'Open firewall'], [/^panel-brute/, '/firewall?tab=protection', 'Open attack protection'],
  [/disk/i, '/system', 'Open disk usage'], [/mem|load|cpu/i, '/processes', 'Open processes'], [/cert/i, '/ssl', 'Open certificates'],
  [/ssh/i, '/security', 'Open security'], [/docker|container/i, '/docker', 'Open Docker'], [/service|unit|nginx/i, '/services', 'Open services'],
];
const state = (a: Alert) => (a.resolved_at ? <Status tone="ok">Resolved {fmtShort(a.resolved_at)}</Status> : <Status tone="bad">Open</Status>);
const title = (a: Alert) => <Two a={!a.read && !a.resolved_at ? <>{a.title} <Tag tone="info">New</Tag></> : a.title} b={a.detail} />;

function Detail({ a, close, resolve }: { a: Alert; close: () => void; resolve: () => Promise<void> }) {
  const look = LOOK.find(([re]) => re.test(a.key));
  return (
    <Dialog title={a.title} close={close} actions={<>
      {!a.resolved_at && <Button kind="text" onClick={async () => { await resolve(); close(); }}>Mark as resolved</Button>}
      {look && <Button kind="filled" onClick={() => { close(); go(look[1]); }}>{look[2]}</Button>}
    </>}>
      {a.detail && <p style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{a.detail}</p>}
      <Facts items={[['State', state(a)], ['Severity', <Tag tone={ALERT_TONE[a.severity]}>{a.severity}</Tag>], ['Opened', fmtTime(a.ts)], a.resolved_at ? ['Resolved', fmtTime(a.resolved_at)] : null, ['Rule', <span className="mono">{a.key}</span>]]} />
    </Dialog>
  );
}
export default function Alerts() {
  const q = useApi<{ active: Alert[]; settings: any }>('alerts', 30_000);
  const h = useApi<{ alerts: Alert[] }>('alerts/history');
  const [id, setId] = useQueryState('id', '');
  const { reload: r1 } = q, { reload: r2 } = h;
  useEffect(() => {
    const f = () => { void r1(); void r2(); };
    alertEvents.addEventListener('change', f);
    return () => alertEvents.removeEventListener('change', f);
  }, [r1, r2]);
  const reload = async () => { await Promise.all([r1(), r2()]); alertEvents.dispatchEvent(new Event('change')); };
  const resolve = async (a: Alert) => { await POST(`alerts/${enc(a.key)}/resolve`); await reload(); };
  const show = (a: Alert) => {
    if (!a.read) void markAlerts([a.id]).catch(() => {});
    openDialog((close) => <Detail a={a} close={close} resolve={() => resolve(a)} />);
  };
  // Opened from a notification: show that alert once its data is here.
  useEffect(() => {
    const all = h.data?.alerts;
    if (!id || !all) return;
    const a = all.find((x) => String(x.id) === id);
    if (!a && h.loading) return;
    setId('');
    if (a) show(a);
    // eslint-disable-next-line
  }, [id, h.data, h.loading]);
  return (
    <Load q={q}>{(d) => {
      const unread = d.active.filter((a) => !a.read);
      return (
        <>
          <Panel title="Open alerts" meta={unread.length > 0 && `${unread.length} unread`} actions={<>
            {unread.length > 0 && <Button kind="text" icon="done_all" onClick={() => markAlerts([])}>Read all</Button>}
            <Button icon="refresh" onClick={async () => { const r = await POST('alerts/run'); toast(r.enabled ? (r.active ? `${r.active} open` : 'All clear') : 'Alerts are off'); await reload(); }}>Check now</Button>
          </>}>
            <Table rows={d.active} id={(a) => a.id} onOpen={show} empty={<Empty icon="check_circle" title={d.settings.enabled ? 'All clear' : 'Alerts are off'} />} columns={[
              { head: 'Alert', grow: true, cell: title }, { head: 'Severity', cell: (a) => <Tag tone={ALERT_TONE[a.severity]}>{a.severity}</Tag> }, { head: 'Since', cell: (a) => <span className="nowrap">{fmtAgo(a.ts)}</span> },
            ]} actions={(a) => [
              { label: 'Details', icon: 'info', onClick: () => show(a) },
              { label: a.read ? 'Mark as unread' : 'Mark as read', icon: a.read ? 'mail' : 'mark_email_read', main: true, onClick: () => markAlerts([a.id], !a.read) },
              { label: 'Mark as resolved', icon: 'check', onClick: () => resolve(a) },
            ]} />
          </Panel>
          <Rules key={JSON.stringify(d.settings)} s={d.settings} reload={reload} />
          <Panel title="History"><Load q={h}>{(r) => <Table rows={r.alerts} id={(a) => a.id} limit={30} onOpen={show} empty={<Empty icon="history" title="No alerts yet" />} columns={[
            { head: 'Alert', grow: true, cell: title }, { head: 'Severity', cell: (a) => <Tag tone={ALERT_TONE[a.severity]}>{a.severity}</Tag> }, { head: 'Opened', sort: (a) => a.ts, cell: (a) => <span className="nowrap">{fmtShort(a.ts)}</span> }, { head: 'State', cell: state },
          ]} />}</Load></Panel>
        </>
      );
    }}</Load>
  );
}
