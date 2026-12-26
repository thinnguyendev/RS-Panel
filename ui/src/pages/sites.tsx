import { can, DEL, enc, GET, isMember, POST, PUT, useApi } from '../api';
import { plural } from '../format';
import { go, useQueryState } from '../router';
import { Banner, Button, confirm, Empty, FormDialog, FormGrid, IconButton, Load, openDialog, Panel, Search, Select, Status, Switch, Table, Tag, TextField, toast, Two, useForm, type FormLike } from '../ui';
import { handBack, openLog } from '../ui/shared';

export interface Site {
  name: string; root: string; kind: 'static' | 'php' | 'proxy' | 'redirect'; proxy_target: string; php_version: string; redirect_url: string;
  ssl: boolean; ssl_mode: string; aliases: string[]; extra: string; managed: boolean; state: 'active' | 'maintenance' | 'suspended'; maintenance_message: string; owner?: string | null; root_exists?: boolean;
  status?: { cert: { days_left: number; issuer: string; expires: number | string; sans?: string[] } | null; cert_error?: string | null };
}
export const KIND: Record<Site['kind'], string> = { static: 'Static', php: 'PHP', proxy: 'Reverse proxy', redirect: 'Redirect' };
export const target = (s: Site) => (s.kind === 'proxy' ? s.proxy_target : s.kind === 'redirect' ? s.redirect_url : s.root);

export function CertTag({ site }: { site: Site }) {
  const c = site.status?.cert;
  if (!site.ssl) return <Tag>HTTP only</Tag>;
  if (!c) return <Tag tone="bad">No certificate</Tag>;
  return <Tag tone={c.days_left <= 0 ? 'bad' : c.days_left <= 21 ? 'warn' : 'ok'}>{c.days_left <= 0 ? 'Expired' : `${c.days_left} days`}</Tag>;
}
export const SiteState = ({ s }: { s: Site }) => <Status tone={s.state === 'active' ? 'ok' : 'warn'}>{s.state === 'active' ? 'Live' : s.state === 'maintenance' ? 'Maintenance' : 'Paused'}</Status>;
export const siteUrl = (s: Site) => `${s.ssl ? 'https' : 'http'}://${s.name}`;
export const siteLog = (name: string, error = false) => openLog(`${name} · ${error ? 'error' : 'access'} log`, `sites/logs/${enc(name)}?tail=500${error ? '&error=true' : ''}`, (r) => r.lines ?? []);

/** PHP versions installed on this server. */
function PhpSelect({ f }: { f: FormLike }) {
  const q = useApi<{ versions: { id: string; label: string }[] }>('php-versions');
  const have = q.data?.versions ?? [];
  const cur = f.v.php_version;
  // An empty value means the newest installed version.
  const options: [string, string][] = [['', have[0] ? `Newest (PHP ${have[0].label})` : 'Newest installed'], ...have.map((v): [string, string] => [v.id, `PHP ${v.label}`])];
  if (cur && !have.some((v) => v.id === cur)) options.push([cur, `${cur} (not installed)`]);
  return <Select label="PHP version" hint={q.data && !have.length ? 'No PHP is installed. Add it on the Software page.' : undefined} {...f.bind('php_version')} options={options} />;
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
  const f = useForm({ name: '', aliases: '', kind: 'static', root: '', proxy_target: '', php_version: '', redirect_url: '', ssl: false });
  return (
    <FormDialog title="New website" submit="Create website" close={close} onSubmit={async () => {
      const name = f.v.name.trim().toLowerCase();
      await POST('sites', { ...f.v, name, aliases: splitList(f.v.aliases), ssl_mode: f.v.ssl ? 'acme' : 'none', extra: '' });
      toast('Website created');
      void done();
      go(`/site/${enc(name)}`, f.v.ssl ? { tab: 'ssl' } : undefined);
    }}>
      <FormGrid>
        <TextField label="Domain" mono placeholder="example.com" required autoFocus wide hint="Point its DNS at this server first." {...f.bind('name')} />
        <TextField label="Aliases" mono placeholder="www.example.com" wide hint="Separate several names with a comma or space." {...f.bind('aliases')} />
        <SiteFields f={f} />
      </FormGrid>
      {isMember() ? <p className="muted small">Issue a certificate under HTTPS after the domain points at this server.</p> : <Switch label="Use HTTPS (you issue the certificate next)" {...f.check('ssl')} />}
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
            { head: 'Target', grow: true, cell: (s) => <span className="mono">{target(s)}</span> },
            ...(d.sites.some((s) => s.owner) && !isMember() ? [{ head: 'Owner', sort: (s: Site) => s.owner ?? '', cell: (s: Site) => (s.owner ? <Tag tone="info">{s.owner}</Tag> : 'Administrators') }] : []),
            { head: 'Certificate', sort: (s) => s.status?.cert?.days_left ?? -1, cell: (s) => <CertTag site={s} /> },
          ]}
          actions={(s) => [
            { label: 'Open website', icon: 'open_in_new', main: true, onClick: () => { window.open(siteUrl(s), '_blank', 'noreferrer'); } },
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
