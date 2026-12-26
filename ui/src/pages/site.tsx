import { useState } from 'react';
import { can, enc, GET, isMember, POST, PUT, useApi } from '../api';
import { fmtBytes, fmtClock, fmtDay, fmtNum, fmtTime } from '../format';
import { go, useQueryState, useRoute } from '../router';
import { Banner, Button, confirm, Empty, Facts, FormDialog, FormGrid, LinkButton, Load, LogView, openDialog, Panel, Segmented, Select, SettingRow, Stats, Switch, Tabs, TextArea, TextField, toast, useForm } from '../ui';
import { Bars, TimeChart } from '../ui/chart';
import { CodeEditor, openEditor, startJob } from '../ui/shared';
import { canBrowse, CertTag, deleteSite, openFolder, KIND, SiteFields, SiteState, siteUrl, splitList, target, type Site } from './sites';

interface Detail { site: Site; folder?: string | null; status: NonNullable<Site['status']>; root_exists: boolean; vhost: { path: string; exists: boolean }; vhost_backups: string[]; log_path: string; public_ip?: string }

export default function SitePage() {
  const name = useRoute().parts[1] ?? '';
  const q = useApi<Detail>(`sites/${enc(name)}`);
  const [tab, setTab] = useQueryState<'traffic' | 'settings' | 'ssl' | 'config' | 'logs' | 'backups'>('tab', 'traffic');
  return (
    <Load q={q}>{(d) => {
      const s: Site = { ...d.site, status: d.status, folder: d.folder, root_exists: d.root_exists };
      return (
        <>
          <Panel title={<span className="row"><SiteState s={s} /><CertTag site={s} /></span>} actions={<>{canBrowse(s) && <Button icon="folder_open" onClick={() => openFolder(s)}>Files</Button>}<LinkButton href={siteUrl(s)} icon="open_in_new" external>Visit</LinkButton></>}>
            <Facts items={[
              ['Type', KIND[s.kind]],
              [s.kind === 'proxy' ? 'Proxy target' : s.kind === 'redirect' ? 'Redirects to' : 'Document root', <span className="mono">{target(s)}</span>],
              s.aliases.length > 0 && ['Aliases', s.aliases.join(', ')],
              ['Configuration', s.managed ? 'Managed by the panel' : 'Imported'],
            ]} />
            {!d.root_exists && (s.kind === 'static' || s.kind === 'php') && <Banner tone="warn">The document root does not exist.</Banner>}
          </Panel>
          <Tabs value={tab} onChange={setTab} items={[{ id: 'traffic', label: 'Traffic' }, ...(can('sites.edit') || can('sites.delete') ? [{ id: 'settings' as const, label: 'Settings' }] : []), { id: 'ssl', label: 'HTTPS' }, ...(isMember() ? [] : [{ id: 'config' as const, label: 'Nginx' }]), { id: 'logs', label: 'Logs' }, ...(can('backups.view') && (s.kind === 'static' || s.kind === 'php') ? [{ id: 'backups' as const, label: 'Backups' }] : [])]} />
          {tab === 'traffic' && <Traffic name={name} />}
          {tab === 'settings' && <Settings key={JSON.stringify(d.site)} s={s} reload={q.reload} />}
          {tab === 'ssl' && <Ssl s={s} reload={q.reload} />}
          {tab === 'config' && !isMember() && <Config s={s} d={d} />}
          {tab === 'logs' && <Logs name={name} />}
          {tab === 'backups' && <Backups s={s} />}
        </>
      );
    }}</Load>
  );
}

function Traffic({ name }: { name: string }) {
  const [range, setRange] = useState<'24' | '168' | '720'>('24');
  const q = useApi(`sites/${enc(name)}/traffic?hours=${range}`, 60_000);
  const list = (rows: any[]) => rows.map((r) => ({ key: r.key, label: <span className="mono">{r.key}</span>, value: r.count }));
  return (
    <Load q={q}>{(t: any) => {
      const pct = (k: string) => (t.requests ? `${((t.status[k] / t.requests) * 100).toFixed(1)}% of requests` : '—');
      const time = t.step < 86400 ? fmtClock : fmtDay;
      return (
        <>
          <Stats items={[
            { label: 'Requests', value: fmtNum(t.requests) },
            { label: 'Unique addresses', value: fmtNum(t.visitors) },
            { label: 'Data sent', value: fmtBytes(t.bytes) },
            { label: 'Client errors (4xx)', value: fmtNum(t.status['4xx']), sub: pct('4xx') },
            { label: 'Server errors (5xx)', value: fmtNum(t.status['5xx']), sub: pct('5xx'), tone: t.status['5xx'] ? 'bad' : undefined },
          ]} />
          {t.truncated && <Banner tone="info">The log is large, so only its most recent part is counted (from {fmtTime(t.oldest)}).</Banner>}
          <Panel title="Requests" meta={t.step < 86400 ? 'per hour' : 'per day'} actions={<Segmented label="Time range" value={range} onChange={setRange} items={[{ id: '24', label: '24h' }, { id: '168', label: '7d' }, { id: '720', label: '30d' }]} />}>
            <TimeChart data={t.buckets} bars format={(n) => fmtNum(Math.round(n))} time={time} series={[{ label: 'Requests', value: (b: any) => b.requests, color: 'var(--chart-1)' }]} />
          </Panel>
          <div className="cols" style={{ '--min': '340px' } as object}>
            <Panel title="Top pages"><Bars items={list(t.top_paths)} format={fmtNum} empty="No requests in this period." /></Panel>
            <Panel title="Top addresses"><Bars items={list(t.top_ips)} format={fmtNum} empty="No requests in this period." /></Panel>
            <Panel title="Referrers"><Bars items={list(t.top_referers)} format={fmtNum} empty="No referrers recorded." /></Panel>
            <Panel title="Not found (404)"><Bars items={list(t.top_missing)} format={fmtNum} empty="No missing pages." /></Panel>
          </div>
        </>
      );
    }}</Load>
  );
}

function Settings({ s, reload }: { s: Site; reload: () => Promise<void> }) {
  const f = useForm({ kind: s.kind, root: s.root, proxy_target: s.proxy_target, php_version: s.php_version, redirect_url: s.redirect_url, extra: s.extra, ssl: s.ssl });
  const a = useForm({ aliases: s.aliases.join(', '), state: s.state as string, message: s.maintenance_message });
  const edit = can('sites.edit');
  return (
    <div className="stack narrow">
      {edit && <><Panel title="Availability" pad>
        <FormGrid>
          <Select label="State" {...a.bind('state')} options={[['active', 'Live'], ['maintenance', 'Maintenance page'], ...(isMember() && s.state !== 'suspended' ? [] : [['suspended', 'Paused'] as [string, string]])]} />
          {a.v.state === 'maintenance' && <TextField label="Message for visitors" maxLength={500} {...a.bind('message')} />}
        </FormGrid>
        <div className="row"><Button kind="tonal" disabled={a.v.state === s.state && a.v.message === s.maintenance_message} onClick={async () => {
          if (a.v.state !== 'active' && !(await confirm({ title: 'Take the site offline?', body: 'Visitors get a 503 page until you set it live again.', action: 'Continue' }))) return;
          await PUT(`sites/${enc(s.name)}/state`, { state: a.v.state, message: a.v.state === 'maintenance' ? a.v.message : '' });
          toast('State updated');
          await reload();
        }}>Apply state</Button></div>
      </Panel>
      <Panel title="Domain aliases" pad>
        <TextField label="Aliases" mono placeholder="www.example.com" hint="Issue the certificate again after adding a name." {...a.bind('aliases')} />
        <div className="row"><Button kind="tonal" disabled={splitList(a.v.aliases).join() === s.aliases.join()} onClick={async () => {
          await PUT(`sites/${enc(s.name)}/aliases`, { aliases: splitList(a.v.aliases) });
          toast('Aliases saved');
          await reload();
        }}>Save aliases</Button></div>
      </Panel>
      <Panel title="Serving" pad>
        {!s.managed && <Banner tone="warn">This site was imported. Saving here replaces its Nginx file with one generated by the panel; the current file is backed up.</Banner>}
        <FormGrid><SiteFields f={f} /></FormGrid>
        {!isMember() && <><Switch label="Serve over HTTPS and redirect HTTP" {...f.check('ssl')} />
        <TextArea label="Extra Nginx directives" mono rows={5} hint="Placed inside the server block and tested before it goes live." {...f.bind('extra')} /></>}
        <div className="row"><Button kind="filled" onClick={async () => {
          if (!s.managed && !(await confirm({ title: 'Replace the Nginx configuration?', body: 'Custom directives in the imported file are not carried over unless you add them below.', action: 'Replace', danger: true }))) return;
          await PUT(`sites/${enc(s.name)}`, { name: s.name, ...f.v, ssl_mode: f.v.ssl ? (s.ssl_mode && s.ssl_mode !== 'none' ? s.ssl_mode : 'acme') : 'none', aliases: s.aliases });
          toast('Website saved');
          await reload();
        }}>Save</Button></div>
      </Panel>
      </>}
      {can('sites.delete') && <Panel><SettingRow title="Delete this website" hint={isMember() ? 'Its files are deleted too.' : 'You choose whether its files are removed too.'}><Button danger icon="delete" onClick={() => deleteSite(s, () => go('/sites'))}>Delete</Button></SettingRow></Panel>}
    </div>
  );
}

export function uploadCert(name: string, done: () => unknown) {
  openDialog((close) => <UploadCert name={name} close={close} done={done} />);
}
function UploadCert({ name, close, done }: { name: string; close: () => void; done: () => unknown }) {
  const f = useForm({ fullchain: '', key: '' });
  return (
    <FormDialog title={`Certificate for ${name}`} submit="Install certificate" close={close} onSubmit={async () => { await POST(`sites/${enc(name)}/ssl/cert`, f.v); toast('Certificate installed'); void done(); }}>
      <TextArea label="Certificate chain (PEM)" mono rows={7} placeholder="-----BEGIN CERTIFICATE-----" required {...f.bind('fullchain')} />
      <TextArea label="Private key (PEM)" mono rows={6} placeholder="-----BEGIN PRIVATE KEY-----" required {...f.bind('key')} />
    </FormDialog>
  );
}
export async function issueCert(name: string, reload: () => Promise<void>) {
  await POST(`sites/${enc(name)}/ssl/issue`);
  toast('Certificate issued');
  await reload();
}
function Ssl({ s, reload }: { s: Site; reload: () => Promise<void> }) {
  const c = s.status?.cert;
  return (
    <Panel title="Certificate" actions={can('sites.ssl') && <><Button icon="upload" onClick={() => uploadCert(s.name, reload)}>Upload</Button><Button kind="filled" icon="verified_user" onClick={() => issueCert(s.name, reload)}>{c ? 'Reissue' : 'Issue certificate'}</Button></>}>
      {c ? <Facts items={[['Status', <CertTag site={s} />], ['Issuer', c.issuer], ['Expires', fmtTime(c.expires)], ['Covers', (c.sans ?? []).join(', ') || s.name]]} />
        : <Empty icon="lock_open" title="No certificate">Issue a free Let's Encrypt certificate. The domain must already point at this server.</Empty>}
      {s.status?.cert_error && <Banner tone="warn">{s.status.cert_error}</Banner>}
    </Panel>
  );
}

function Config({ s, d }: { s: Site; d: Detail }) {
  const q = useApi<{ content: string }>(`sites/${enc(s.name)}/vhost`);
  return (
    <Panel title="Nginx configuration" meta={<span className="mono">{d.vhost.path}</span>} actions={<Button icon="open_in_new" onClick={async () => { const r = await GET(`sites/${enc(s.name)}/vhost`); openEditor({ title: s.name, meta: d.vhost.path, name: 'site.nginx', text: r.content }); }}>Full screen</Button>}>
      <Load q={q}>{(r) => <CodeEditor key={r.content.length} name="site.nginx" value={r.content} readOnly height="min(60vh, 560px)" />}</Load>
      <div className="panel-pad small muted">Read only. Use “Extra Nginx directives” in Settings to add your own. {d.vhost_backups.length > 0 && `${d.vhost_backups.length} earlier versions are kept.`}</div>
    </Panel>
  );
}

function Logs({ name }: { name: string }) {
  const [kind, setKind] = useState<'access' | 'error'>('access');
  const q = useApi(`sites/logs/${enc(name)}?tail=300${kind === 'error' ? '&error=true' : ''}`, 10_000);
  return (
    <Panel title={<span className="mono">{q.data?.file ?? 'Log'}</span>} actions={<Segmented label="Log" value={kind} onChange={setKind} items={[{ id: 'access', label: 'Access' }, { id: 'error', label: 'Errors' }]} />}>
      <Load q={q}>{(r: any) => <LogView text={r.lines ?? []} plain={kind === 'access'} />}</Load>
    </Panel>
  );
}

function Backups({ s }: { s: Site }) {
  const q = useApi<{ backups: any[] }>('backups');
  const mine = q.data?.backups.filter((b) => b.kind === 'site' && b.name.replace(/^site-/, '').replace(/-\d{8}-\d{6}\.tar\.gz$/, '') === s.name) ?? [];
  return (
    <Panel title="File backups" meta="Document root only" actions={can('backups.create') && <><Button kind="text" onClick={() => go('/backups')}>Schedule</Button><Button kind="filled" icon="cloud_upload" onClick={async () => { await POST(`sites/${enc(s.name)}/backup`); toast('Backup created'); await q.reload(); }}>Back up now</Button></>}>
      <Load q={q}>{() => mine.length === 0 ? <Empty icon="cloud_upload" title="No backups of this site" /> : (
        <>{mine.map((b) => (
          <SettingRow key={b.name} title={fmtTime(b.modified)} hint={fmtBytes(b.size)}>
            {can('backups.restore') && <Button onClick={async () => {
              if (await confirm({ title: 'Restore these files?', body: `Files in ${s.root} are overwritten with the versions from this backup. Files that are not in the backup stay.`, action: 'Restore', danger: true })) await startJob(POST(`sites/${enc(s.name)}/restore`, { file: b.name }));
            }}>Restore</Button>}
          </SettingRow>
        ))}</>
      )}</Load>
    </Panel>
  );
}
