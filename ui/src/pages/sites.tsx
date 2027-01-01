import { can, DEL, enc, GET, isMember, POST, PUT, useApi } from '../api';
import { fmtNum, plural } from '../format';
import { go, useQueryState } from '../router';
import { Banner, Button, confirm, Dialog, Empty, FormDialog, FormGrid, IconButton, Load, openDialog, Panel, Search, Select, Status, Switch, Table, Tag, TextField, toast, Two, useForm, type FormLike } from '../ui';
import type { CertInfo } from '../ui/certs';
import { Spark } from '../ui/chart';
import { handBack, openLog } from '../ui/shared';

export interface Site {
  name: string; root: string; kind: 'static' | 'php' | 'proxy' | 'redirect'; proxy_target: string; php_version: string; redirect_url: string;
  ssl: boolean; ssl_mode: string; aliases: string[]; extra: string; managed: boolean; state: 'active' | 'maintenance' | 'suspended'; maintenance_message: string; owner?: string | null; /** Its folder in the file manager. */ folder?: string | null; root_exists?: boolean;
  status?: { cert: CertInfo | null; cert_error?: string | null; cert_kind?: string; cert_failed?: { error: string; failed: number } | null; cert_next?: number };
}
export const KIND: Record<Site['kind'], string> = { static: 'Static', php: 'PHP', proxy: 'Reverse proxy', redirect: 'Redirect' };
export const target = (s: Site) => (s.kind === 'proxy' ? s.proxy_target : s.kind === 'redirect' ? s.redirect_url : s.root);

export function CertTag({ site }: { site: Site }) {
  const c = site.status?.cert;
  if (!site.ssl) return <Tag>HTTP only</Tag>;
  if (!c) return <Tag tone="bad">No certificate</Tag>;
  if (site.status?.cert_kind === 'waiting') return <Tag tone="warn">Waiting</Tag>;
  if (site.status?.cert_kind === 'self') return <Tag tone="info">Self-signed</Tag>;
  return <Tag tone={c.days_left <= 0 ? 'bad' : c.days_left <= 21 ? 'warn' : 'ok'}>{c.days_left <= 0 ? 'Expired' : `${c.days_left} days`}</Tag>;
}
export const SiteState = ({ s }: { s: Site }) => <Status tone={s.state === 'active' ? 'ok' : 'warn'}>{s.state === 'active' ? 'Live' : s.state === 'maintenance' ? 'Maintenance' : 'Paused'}</Status>;
export const canBrowse = (s: Site) => can('files.view') && s.folder !== undefined && s.folder !== null && (s.kind === 'static' || s.kind === 'php');
export const openFolder = (s: Site) => go('/files', s.folder ? { path: s.folder } : undefined);
export const siteUrl = (s: Site) => `${s.ssl ? 'https' : 'http'}://${s.name}`;
export const siteLog = (name: string, error = false) => openLog(`${name} · ${error ? 'error' : 'access'} log`, `sites/logs/${enc(name)}?tail=500${error ? '&error=true' : ''}`, (r) => r.lines ?? []);

interface DnsResult { name: string; result: 'created' | 'exists' | 'no_zone' | 'error'; detail: string }
/** Say what happened at Cloudflare; only trouble needs a window. */
export function showDns(list: DnsResult[] | undefined) {
  if (!list?.length) return;
  const made = list.filter((d) => d.result === 'created');
  if (made.length) toast(`${plural(made.length, 'DNS record')} created`);
  if (made.length === list.length) return;
  openDialog((close) => (
    <Dialog title="DNS records" close={close} actions={<Button kind="filled" onClick={close}>Done</Button>}>
      <p>The website was created. These are its DNS records:</p>
      <ul className="note-list">{list.map((d) => <li key={d.name}><Tag tone={d.result === 'created' ? 'ok' : d.result === 'error' ? 'bad' : 'warn'}>{d.result === 'created' ? 'Created' : d.result === 'exists' ? 'Kept' : d.result === 'no_zone' ? 'Not in Cloudflare' : 'Failed'}</Tag><span className="break"><span className="mono">{d.name}</span> {d.detail}</span></li>)}</ul>
    </Dialog>
  ));
}
/** Offer missing DNS records, once a Cloudflare account is connected. */
export function DnsOption({ f, names }: { f: FormLike; names: string[] }) {
  const q = useApi<{ zones: { name: string }[] }>(isMember() ? null : 'cloudflare/zones');
  const zones = q.data?.zones ?? [];
  if (!zones.length) return null;
  const known = names.filter(Boolean).filter((n) => zones.some((z) => n === z.name || n.endsWith(`.${z.name}`)));
  return (
    <div>
      <Switch label="Create missing DNS records in Cloudflare" {...f.check('dns')} />
      {f.v.dns && <Switch label="Proxy them through Cloudflare" {...f.check('dns_proxied')} />}
      <p className="muted small">{names.some(Boolean) && !known.length ? 'This domain is not in the connected Cloudflare account.' : 'For the domain and its aliases, subdomains too. Records that exist are not changed.'}</p>
    </div>
  );
}

/** PHP versions installed on this server. */
function PhpSelect({ f }: { f: FormLike }) {
  const q = useApi<{ versions: { id: string; label: string }[] }>('php-versions');
  const have = q.data?.versions ?? [];
  const cur = f.v.php_version;
  // An empty value means the newest installed version.
  const options: [string, string][] = [['', have[0] ? `Newest (PHP ${have[0].label})` : 'Newest installed'], ...have.map((v): [string, string] => [v.id, `PHP ${v.label}`])];
  if (cur && !have.some((v) => v.id === cur)) options.push([cur, `${cur} (not installed)`]);
  return <Select label="PHP version" hint={q.data && !have.length ? <>No PHP is installed. {!isMember() && <a href="#/software?install=php&back=/sites">Install it</a>}</> : undefined} {...f.bind('php_version')} options={options} />;
}

/** Fields shared by the create dialog and the settings tab. */
export function SiteFields({ f }: { f: FormLike }) {
  const kind = f.v.kind;
  return (
    <>
      <Select label="Type" {...f.bind('kind')} options={Object.entries(KIND)} />
      {(kind === 'static' || kind === 'php') && !isMember() && <TextField label="Document root" mono placeholder="Default folder for this domain" {...f.bind('root')} />}
      {kind === 'php' && <PhpSelect f={f} />}
      {kind === 'proxy' && <TextField label="Proxy target" mono placeholder="127.0.0.1:3000" required hint={isMember() ? 'A port that one of your containers publishes.' : undefined} {...f.bind('proxy_target')} />}
      {kind === 'redirect' && <TextField label="Redirect to" mono placeholder="https://example.com" required {...f.bind('redirect_url')} />}
    </>
  );
}
export const splitList = (s: string) => s.split(/[\s,]+/).filter(Boolean);

function CreateSite({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ name: '', aliases: '', kind: 'static', root: '', proxy_target: '', php_version: '', redirect_url: '', how: 'acme', dns: true, dns_proxied: false });
  return (
    <FormDialog title="New website" submit="Create website" close={close} onSubmit={async () => {
      const name = f.v.name.trim().toLowerCase();
      const how = isMember() ? 'none' : f.v.how;
      // An own certificate comes next; until then the website has one made here.
      const ssl_mode = how === 'custom' ? 'self' : how;
      const r = await POST<{ site: Site; dns: any }>('sites', { ...f.v, name, aliases: splitList(f.v.aliases), ssl: how !== 'none', ssl_mode, extra: '' });
      toast('Website created');
      showDns(r.dns);
      void done();
      go(`/site/${enc(name)}`, how !== 'none' ? { tab: 'ssl' } : undefined);
      if (how === 'custom') void import('./site').then((m) => m.chooseCert(r.site, done, 'custom'));
    }}>
      <FormGrid>
        <TextField label="Domain" mono placeholder="example.com" required autoFocus wide hint="Its DNS has to point at this server." {...f.bind('name')} />
        <TextField label="Aliases" mono placeholder="www.example.com" wide hint="Separate several names with a comma or space." {...f.bind('aliases')} />
        <SiteFields f={f} />
      </FormGrid>
      <DnsOption f={f} names={[f.v.name.trim().toLowerCase(), ...splitList(f.v.aliases.toLowerCase())]} />
      {isMember() ? <p className="muted small">Add a certificate under HTTPS after the domain points at this server.</p> : <Select label="Certificate" {...f.bind('how')} options={[['acme', "Let's Encrypt, automatic"], ['self', 'Self-signed'], ['custom', 'Your own (you paste it next)'], ['none', 'None, HTTP only']]} hint={f.v.how === 'acme' ? 'The panel gets and renews it as soon as the domain points here.' : f.v.how === 'self' ? 'Browsers show a warning. Fine behind Cloudflare or in a private network.' : undefined} />}
    </FormDialog>
  );
}

export async function deleteSite(s: Site, done: () => void) {
  openDialog((close) => <DeleteSite s={s} close={close} done={done} />);
}
function DeleteSite({ s, close, done }: { s: Site; close: () => void; done: () => void }) {
  const f = useForm({ files: isMember(), typed: '' });
  return (
    <FormDialog size="small" title={`Delete ${s.name}?`} submit={f.v.files ? 'Delete website and files' : 'Delete website'} danger close={close} disabled={f.v.typed.trim() !== s.name} onSubmit={async () => {
      await DEL(`sites/${enc(s.name)}?delete_files=${f.v.files}`);
      toast('Website deleted');
      done();
    }}>
      <p>The site stops being served at once. Its Nginx configuration is backed up first.</p>
      {!isMember() && <Switch label="Also delete the document root" {...f.check('files')} />}
      {f.v.files && <Banner tone="bad"><span className="mono">{s.root}</span> and everything in it will be removed permanently.</Banner>}
      <TextField label={`Type ${s.name} to confirm`} mono {...f.bind('typed')} />
    </FormDialog>
  );
}

export default function Sites() {
  const q = useApi<{ sites: Site[] }>('sites');
  const hits = useApi<{ sites: Record<string, { requests: number; hours: number[]; partial: boolean }> }>('sites-traffic', 60_000);
  const requests = (s: Site) => {
    const t = hits.data?.sites[s.name];
    if (!t) return hits.data ? <span className="muted">No log</span> : '';
    return <Spark values={t.hours} total={fmtNum(t.requests)} partial={t.partial} label={`${t.partial ? 'At least ' : ''}${plural(t.requests, 'request')} in 24 hours, ${fmtNum(Math.max(...t.hours))} in the busiest hour`} />;
  };
  const [find, setFind] = useQueryState('q', '');
  const create = () => openDialog((close) => <CreateSite close={close} done={q.reload} />);
  const pause = async (s: Site) => {
    const on = s.state === 'active';
    if (on && !(await confirm({ title: `Pause ${s.name}?`, body: 'Visitors get a 503 page until you resume it. Configuration and certificate are kept.', action: 'Pause' }))) return;
    await PUT(`sites/${enc(s.name)}/state`, { state: on ? 'suspended' : 'active', message: '' });
    toast(on ? 'Website paused' : 'Website is live again');
    await q.reload();
  };
  return (
    <Panel title="Websites" meta={q.data && plural(q.data.sites.length, 'site')} actions={<>
      <Search value={find} onChange={setFind} />
      {!isMember() && <IconButton icon="task_alt" label="Test Nginx configuration" onClick={async () => { const r = await GET('nginx/status'); if (!r.test_ok) throw new Error(r.test_output || 'Nginx configuration test failed'); toast('Nginx configuration is valid'); }} />}
      {can('sites.create') && <Button icon="add" kind="filled" onClick={create}>New website</Button>}
    </>}>
      <Load q={q}>{(d) => (
        <Table rows={d.sites} id={(s) => s.name} sort={[0, 1]} filter={[find, (s) => `${s.name} ${s.aliases.join(' ')} ${KIND[s.kind]} ${target(s)}`]} onOpen={(s) => go(`/site/${enc(s.name)}`)}
          empty={<Empty icon="web" title="No websites yet" action={can('sites.create') && <Button kind="tonal" onClick={create}>New website</Button>}>Serve a folder, a PHP app or proxy to a local port.</Empty>}
          columns={[
            { head: 'Domain', sort: (s) => s.name, cell: (s) => <Two a={s.name} b={s.aliases.join(', ')} /> },
            { head: 'Status', sort: (s) => s.state, cell: (s) => <SiteState s={s} /> },
            { head: 'Type', sort: (s) => s.kind, cell: (s) => KIND[s.kind] },
            { head: 'Requests, 24 h', desc: true, sort: (s) => hits.data?.sites[s.name]?.requests ?? -1, cell: requests },
            { head: 'Target', grow: true, cell: (s) => <span className="mono cap" title={target(s)}>{target(s)}</span> },
            ...(d.sites.some((s) => s.owner) && !isMember() ? [{ head: 'Owner', sort: (s: Site) => s.owner ?? '', cell: (s: Site) => (s.owner ? <Tag tone="info">{s.owner}</Tag> : 'Administrators') }] : []),
            { head: 'Certificate', sort: (s) => s.status?.cert?.days_left ?? -1, cell: (s) => <CertTag site={s} /> },
          ]}
          actions={(s) => [
            { label: 'Open website', icon: 'open_in_new', main: true, onClick: () => { window.open(siteUrl(s), '_blank', 'noreferrer'); } },
            canBrowse(s) && { label: 'Open folder', icon: 'folder_open', main: true, onClick: () => openFolder(s) },
            { label: 'Settings', icon: 'settings', onClick: () => go(`/site/${enc(s.name)}`) },
            { label: 'Access log', icon: 'receipt_long', onClick: () => siteLog(s.name) },
            { label: 'Error log', icon: 'warning', onClick: () => siteLog(s.name, true) },
            !isMember() && { label: s.state === 'active' ? 'Pause' : 'Resume', icon: s.state === 'active' ? 'pause' : 'play_arrow', onClick: () => pause(s) },
            handBack('site', s.name, q.reload),
            can('sites.delete') && { label: 'Delete', icon: 'delete', danger: true, onClick: () => deleteSite(s, q.reload) },
          ]} />
      )}</Load>
    </Panel>
  );
}
