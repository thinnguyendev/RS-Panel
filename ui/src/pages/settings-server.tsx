/** Settings that concern the server: panel domain, visitor pages, root access. */
import { GET, PUT, useApi } from '../api';
import { Banner, Button, confirm, CopyButton, Dialog, FormDialog, Load, openDialog, Panel, SettingRow, Status, Switch, Tag, TextField, toast, useForm } from '../ui';
import { fmtTime } from '../format';
import { CERT_KIND, CertDialog, CertWaiting, type CertHow, type CertInfo } from '../ui/certs';
import { openEditor } from '../ui/shared';

/** Set, change or remove a domain for the panel or an account's own port. */
export function DomainDialog({ title, path, current, note, close, done }: { title: string; path: string; current: string; note: string; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ domain: current });
  const domain = f.v.domain.trim().toLowerCase();
  return (
    <FormDialog size="small" title={title} submit={domain || !current ? 'Save domain' : 'Remove domain'} close={close} disabled={domain === current && !domain} onSubmit={async () => {
      const r = await PUT(path, { domain });
      if (r.error) openDialog((c) => <Dialog size="small" title="No certificate yet" close={c}><p>{domain} is set up, but a trusted certificate could not be issued, so browsers show a warning.</p><Banner tone="warn"><span style={{ whiteSpace: 'pre-wrap' }}>{r.error}</span></Banner><p className="muted">The panel keeps trying by itself. Check that the domain points at this server and port 80 is reachable, or choose another certificate.</p></Dialog>);
      else toast(domain ? 'Domain saved' : 'Domain removed');
      await done();
    }}>
      <TextField label="Domain" mono autoFocus placeholder="panel.example.com" hint="Point its DNS at this server first. Leave empty to remove it." {...f.bind('domain')} />
      <p className="muted small">{note}</p>
    </FormDialog>
  );
}

interface PanelCertInfo { cert: CertInfo | null; kind: string; failed?: { error: string; failed: number } | null; fixed?: string | null }
interface PanelAddress { domain: string; hosting: boolean; url: string | null; cert: { of_domain: PanelCertInfo | null; port: PanelCertInfo | null } }
function PanelCert({ d, target, done }: { d: PanelAddress; target: 'domain' | 'port'; done: () => Promise<void> }) {
  const c = target === 'domain' ? d.cert.of_domain : d.cert.port;
  if (!c) return null;
  const trusted = !!d.cert.of_domain?.cert && !d.cert.of_domain.cert.self_signed;
  const options: CertHow[] = target === 'domain' ? ['acme', 'self', 'custom'] : [...(trusted ? ['domain' as const] : []), 'self', 'custom'];
  const names = c.cert?.sans?.join(', ') || c.cert?.issuer;
  return <>
    <SettingRow title={<span className="row">{target === 'domain' ? 'Certificate of the domain' : 'Certificate of the port'}<Tag tone={c.kind === 'waiting' ? 'warn' : c.kind === 'self' ? 'info' : undefined}>{CERT_KIND[c.kind] ?? c.kind}</Tag></span>}
      hint={<>{c.cert ? `${names}, until ${fmtTime(c.cert.expires)}.` : 'None.'}{c.fixed && ` ${c.fixed[0]!.toUpperCase()}${c.fixed.slice(1)}.`}</>}>
      <Button disabled={!!c.fixed} onClick={() => { openDialog((close) => <CertDialog title={target === 'domain' ? `Certificate for ${d.domain}` : 'Certificate of the panel’s port'} options={options} value={c.kind} close={close}
        note="Browsers show a warning before the panel opens. If you opened the panel at a domain with a trusted certificate before, some browsers refuse it completely, and passkeys may stop working." submit={async (how, pem) => {
          try { await PUT('panel-cert', { target, how, ...(how === 'custom' ? pem : {}) }); toast('Certificate installed'); } finally { void done(); }
        }} />); }}>Change</Button>
    </SettingRow>
    {c.kind === 'waiting' && <CertWaiting failed={c.failed} />}
  </>;
}
export function PanelDomain() {
  const q = useApi<PanelAddress>('panel-domain');
  return (
    <Panel title="Panel domain and certificate"><Load q={q} rows={2}>{(d) => <>
      <SettingRow title={d.url ? <span className="row"><a className="mono break" href={d.url}>{d.url}</a><CopyButton text={d.url} label="Copy address" /></span> : 'No domain'} hint={d.hosting ? 'Adds a domain with a certificate on port 443. The current address keeps working.' : 'Needs Nginx managed by the panel.'}>
        <Button disabled={!d.hosting} onClick={() => { openDialog((close) => <DomainDialog title="Panel domain" path="panel-domain" current={d.domain} note="The secret path stays part of the address: the domain alone only shows an error page." close={close} done={q.reload} />); }}>{d.domain ? 'Change' : 'Set up'}</Button>
      </SettingRow>
      <PanelCert d={d} target="domain" done={q.reload} /><PanelCert d={d} target="port" done={q.reload} />
    </>}</Load></Panel>
  );
}

interface PageRow { id: string; label: string; title: string; custom: boolean }
function Preview({ html, title, close }: { html: string; title: string; close: () => void }) {
  return <Dialog size="large" title={title} close={close}><iframe className="page-preview" sandbox="" srcDoc={html} title={title} /></Dialog>;
}
export function VisitorPages() {
  const q = useApi<{ default_on: boolean; hosting: boolean; pages: PageRow[] }>('pages');
  const edit = async (p: PageRow) => {
    const r = await GET(`pages/${p.id}`);
    openEditor({ title: p.label, meta: 'HTML. {{site}} becomes the website’s name.', name: 'page.html', text: r.html, save: async (html) => { await PUT(`pages/${p.id}`, { html }); await q.reload(); } });
  };
  return (
    <Panel title="Visitor pages" meta="Errors, maintenance and new websites"><Load q={q} rows={4}>{(d) => <>
      {d.hosting && <SettingRow title="Answer unknown domains" hint="Domains that point here without a website get the default page instead of another site."><Switch label="Answer unknown domains" hideLabel checked={d.default_on} onChange={async (on) => { try { await PUT('pages', { on }); toast(on ? 'Default page is on' : 'Default page is off'); } catch (e) { toast((e as Error).message, 'error'); } await q.reload(); }} /></SettingRow>}
      {d.pages.map((p) => <SettingRow key={p.id} title={<span className="row">{p.label}{p.custom && <Tag tone="info">edited</Tag>}</span>} hint={p.title}>
        <Button kind="text" onClick={async () => { const r = await GET(`pages/${p.id}`); openDialog((close) => <Preview html={r.preview} title={p.label} close={close} />); }}>Preview</Button>
        <Button onClick={() => edit(p)}>Edit</Button>
        {p.custom && <Button kind="text" onClick={async () => { if (await confirm({ title: 'Use the built-in page?', body: 'Your version is deleted.', action: 'Restore', danger: true })) { await PUT(`pages/${p.id}`, { html: '' }); toast('Built-in page restored'); await q.reload(); } }}>Reset</Button>}
      </SettingRow>)}
    </>}</Load></Panel>
  );
}

interface Mode { files: boolean; terminal: boolean; service: boolean }
interface RootData { mode: Mode; files_root: string; terminal_user: string | null; sandboxed: boolean; service: boolean }
function RootForm({ d, close, done }: { d: RootData; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ ...d.mode, password: '' });
  const on = f.v.files || f.v.terminal || f.v.service;
  const restart = f.v.service !== d.mode.service;
  return (
    <FormDialog title="Root access" submit={restart ? 'Save and restart' : 'Save'} danger={on} close={close} onSubmit={async () => {
      const { files, terminal, service, password } = f.v;
      const r = await PUT('root-access', { files, terminal, service, password });
      toast(r.restarting ? 'Saved. The panel restarts now; sign in again in a moment.' : r.restart_needed ? 'Saved. Restart the panel to apply it.' : 'Root access saved');
      if (!r.restarting) await done();
    }}>
      <Switch label="File manager opens the whole server" {...f.check('files')} />
      <p className="muted small">Off: only <span className="mono">{d.files_root}</span> is open.</p>
      <Switch label="Terminal has full root rights" {...f.check('terminal')} />
      <p className="muted small">Off: it runs {d.terminal_user ? <>as <span className="mono">{d.terminal_user}</span></> : 'inside the panel service, with that service’s limits'}.</p>
      <Switch label="Lift the limits of the panel service" disabled={!d.service} {...f.check('service')} />
      <p className="muted small">Off: systemd keeps system folders read-only for the panel and everything it starts. Changing this restarts the panel.</p>
      {on && <Banner tone="warn">Anyone who gets into an administrator account can then do anything on this server. Turn on two-step sign-in or a passkey first.</Banner>}
      <TextField label="Your password" type="password" autoComplete="current-password" required {...f.bind('password')} />
    </FormDialog>
  );
}
export function RootAccess() {
  const q = useApi<RootData>('root-access');
  return (
    <Panel title="Root access"><Load q={q} rows={1}>{(d) => {
      const on = [d.mode.files && 'file manager', d.mode.terminal && 'terminal', d.mode.service && 'panel service'].filter(Boolean);
      return <SettingRow title={<Status tone={on.length ? 'warn' : 'ok'}>{on.length === 3 ? 'Full' : on.length ? `Full for: ${on.join(', ')}` : 'Limited'}</Status>} hint="Choose which parts of the panel may use every right of root. Sub accounts never get it."><Button onClick={() => { openDialog((close) => <RootForm d={d} close={close} done={q.reload} />); }}>Change</Button></SettingRow>;
    }}</Load></Panel>
  );
}
