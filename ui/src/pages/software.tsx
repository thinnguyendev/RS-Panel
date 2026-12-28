import { useEffect, useState } from 'react';
import { enc, GET, POST, PUT, useApi } from '../api';
import { go, useQueryState } from '../router';
import { Banner, Button, Checkbox, confirm, Dialog, Empty, FormDialog, FormGrid, Load, LogView, openDialog, Panel, Search, Select, Status, Switch, Table, Tabs, Tag, TextField, toast, Two, useForm, type RowAction } from '../ui';
import { DnsOption, showDns } from './sites';
import { openEditor, openJob, randomPassword, startJob } from '../ui/shared';
import { bootSwitch, serviceActions } from './services';

interface Series { id: string; label: string }
interface Instance { series: string; package?: string; version: string; full?: string; update?: string | null; origin: string; external: boolean; held?: boolean; unit: string; active: boolean; enabled: boolean; configs: string[]; settings: boolean; port?: string | null }
interface Product { id: string; name: string; about: string; vendor: string; multi: boolean; data: boolean; instances: Instance[]; blocked: string | null; series: Series[] }
interface Tool { id: string; name: string; about: string; installed: boolean; page: string }
interface Row { p: Product; i: Instance; name: string }
type Reload = () => Promise<void>;

const query = (i: { series: string }, file?: string) => `?series=${enc(i.series)}${file ? `&file=${enc(file)}` : ''}`;
const change = (p: Product, body: object, reload: Reload) => startJob(POST(`software/${p.id}`, body), () => void reload());

// ---------------- install and versions ----------------

const EFFECT: Record<string, string> = {
  docker: 'Containers stop for a moment while Docker restarts.',
  nginx: 'Websites pause for a moment while Nginx restarts.',
  data: 'All databases are saved to the panel’s backup folder first, then the server restarts.',
};
const effect = (p: Product) => EFFECT[p.id] ?? (p.data ? EFFECT.data : 'The service restarts.');

function Install({ p, reload, close }: { p: Product; reload: Reload; close: () => void }) {
  const cur = p.multi ? undefined : p.instances.find((i) => !i.external);
  const have = p.multi ? p.instances.map((i) => i.series) : [];
  const num = (s: string) => s.split(/[.-]/).slice(0, 2).reduce((n, x) => n * 1000 + (Number(x) || 0), 0);
  const options = p.series.filter((s) => !have.includes(s.id) && !(cur && p.data && num(s.id) < num(cur.series)));
  const f = useForm({ series: options[0]?.id ?? '' });
  return (
    <FormDialog size="small" title={cur ? `Change ${p.name} series` : `Install ${p.name}`} submit={cur ? 'Change' : 'Install'} close={close} disabled={p.series.length > 0 && !f.v.series} onSubmit={() => change(p, { action: 'install', series: f.v.series }, reload)}>
      <p>{p.about}</p>
      {p.series.length > 0 && <Select label="Version" {...f.bind('series')} options={options.map((s): [string, string] => [s.id, s.label])} />}
      <p className="muted small">{p.id === 'apache' ? 'Apache does not publish packages itself, so this uses the ones maintained by your distribution. If port 80 is taken, another port is chosen.' : `Packages come from ${p.vendor} and are checked against its signing key.`}</p>
      {cur && <Banner tone="warn">Now {cur.version} from {cur.origin}. {effect(p)}{p.data && ' A database cannot go back to an older series afterwards.'}</Banner>}
    </FormDialog>
  );
}

function Versions({ p, i, name, reload, close }: { p: Product; i: Instance; name: string; reload: Reload; close: () => void }) {
  const q = useApi<{ versions: { full: string; version: string; origin: string; current: boolean }[]; held: boolean }>(`software/${p.id}/versions${query(i)}`);
  const [pick, setPick] = useState('');
  const list = q.data?.versions ?? [];
  const at = list.findIndex((v) => v.current);
  const to = list.findIndex((v) => v.full === pick);
  const older = to > at;
  return (
    <FormDialog title={`${name} version`} submit={!pick ? 'Change version' : older ? 'Downgrade' : 'Upgrade'} danger={!!pick && older} disabled={!pick} close={close} onSubmit={() => change(p, { action: 'version', series: i.series, version: pick }, reload)}>
      <p>Installed: <strong>{i.version}</strong> from {i.origin}. {effect(p)}</p>
      <Load q={q} rows={3}>{(d) => d.versions.length < 2 ? <Banner>The repository offers only the installed version.</Banner> : (
        <Select label="Version" value={pick} onChange={setPick} options={[['', 'Choose a version'], ...d.versions.filter((v) => !v.current).map((v): [string, string] => [v.full, `${v.version} · ${v.origin} (${v.full})`])]} />
      )}</Load>
      <p className="muted small">The chosen version is held: system updates skip it until you allow updates again.{p.data && ' Only versions that can read your current data are listed.'}</p>
      {!!pick && older && <Banner tone="warn">Older versions can miss security fixes.</Banner>}
    </FormDialog>
  );
}

// ---------------- configuration ----------------

interface Field { key: string; label: string; value: string; base: string | null; hint: string; options: string[] | null; number: boolean }
function SettingsForm({ p, i, name, d, reload, close }: { p: Product; i: Instance; name: string; d: { path: string; fields: Field[]; restart: boolean; unit: string }; reload: Reload; close: () => void }) {
  const f = useForm(Object.fromEntries(d.fields.map((x) => [x.key, x.value])) as Record<string, string>);
  const dirty = d.fields.some((x) => f.v[x.key] !== x.value);
  return (
    <FormDialog title={`${name} settings`} submit={d.restart ? 'Save and restart' : 'Save'} disabled={!dirty} close={close} onSubmit={async () => {
      await PUT(`software/${p.id}/settings${query(i)}`, f.v);
      toast(`${name}: settings are in use`);
      await reload();
    }}>
      <FormGrid>{d.fields.map((x) => x.options
        ? <Select key={x.key} label={x.label} {...f.bind(x.key)} options={[['', x.base ? `Default (${x.base})` : 'Default'], ...x.options.map((o): [string, string] => [o, o])]} />
        : <TextField key={x.key} label={x.label} mono inputMode={x.number ? 'numeric' : undefined} placeholder={x.base ? `Default: ${x.base}` : 'Default'} hint={x.hint} {...f.bind(x.key)} />)}</FormGrid>
      <p className="muted small">An empty field uses the default. Saved to <span className="mono">{d.path}</span>, tested first, and put back if {d.unit} does not accept it.</p>
      {d.restart && i.active && <Banner tone="warn">{p.id === 'docker' ? 'Docker restarts, and containers with it. New log limits apply to containers created afterwards.' : 'The server restarts, which closes open connections.'}</Banner>}
    </FormDialog>
  );
}
async function openSettings(r: Row, reload: Reload) {
  const d = await GET(`software/${r.p.id}/settings${query(r.i)}`);
  openDialog((close) => <SettingsForm p={r.p} i={r.i} name={r.name} d={d} reload={reload} close={close} />);
}
async function editFile(r: Row, file: string, reload: Reload) {
  const d = await GET(`software/${r.p.id}/config${query(r.i, file)}`);
  openEditor({
    title: r.name, meta: file, name: r.p.id === 'nginx' ? 'x.nginx' : file, text: d.content, saveLabel: 'Test and apply',
    save: async (content) => { await PUT(`software/${r.p.id}/config${query(r.i, file)}`, { content }); await reload(); },
  });
}
function openFiles(r: Row, reload: Reload) {
  if (r.i.configs.length === 1) return editFile(r, r.i.configs[0]!, reload);
  openDialog((close) => (
    <Dialog title={`${r.name} files`} close={close}>
      <Table rows={r.i.configs} id={(c) => c} onOpen={(c) => { close(); void editFile(r, c, reload).catch((e) => toast(e.message, 'error')); }} columns={[{ head: 'File', grow: true, cell: (c) => <span className="mono">{c}</span> }]} actions={(c) => [{ label: 'Edit', icon: 'edit', main: true, onClick: async () => { close(); await editFile(r, c, reload); } }]} />
    </Dialog>
  ));
}

// ---------------- several at once ----------------

/** What usually goes together, to start from. */
const SETS: [string, string[]][] = [['Websites', ['nginx', 'php', 'mariadb', 'acme']], ['WordPress', ['nginx', 'php', 'mariadb', 'redis', 'acme']], ['Containers', ['nginx', 'docker', 'acme']], ['Protection', ['ufw', 'fail2ban']]];
function Choose({ products, tools, reload, close }: { products: Product[]; tools: Tool[]; reload: Reload; close: () => void }) {
  const [pick, setPick] = useState<Record<string, string | undefined>>({});
  const open = products.filter((p) => !p.instances.length && !p.blocked);
  const more = tools.filter((t) => !t.installed);
  const ids = [...open, ...more].map((x) => x.id);
  const newest = (id: string) => open.find((p) => p.id === id)?.series[0]?.id ?? '';
  const set = (id: string, on: boolean) => setPick((o) => ({ ...o, [id]: on ? newest(id) : undefined, ...(on && id === 'mysql' ? { mariadb: undefined } : on && id === 'mariadb' ? { mysql: undefined } : {}) }));
  const chosen = ids.filter((id) => pick[id] !== undefined);
  const row = (x: { id: string; name: string; about: string }, series?: Series[]) => (
    <div className="pick" key={x.id}>
      <Checkbox label={x.name} checked={pick[x.id] !== undefined} onChange={(on) => set(x.id, on)} />
      <span className="muted small">{x.about}</span>
      {!!series?.length && pick[x.id] !== undefined && <Select label="Version" value={pick[x.id]!} onChange={(v) => setPick((o) => ({ ...o, [x.id]: v }))} options={series.map((s): [string, string] => [s.id, s.label])} />}
    </div>
  );
  return (
    <FormDialog title="Choose what to install" submit={chosen.length ? `Install ${chosen.length}` : 'Install'} disabled={!chosen.length} close={close} onSubmit={() => startJob(POST('software/setup', { items: chosen.map((id) => ({ id, series: pick[id] })) }), () => void reload())}>
      <div className="row wrap"><span className="muted small">Select a set:</span>{SETS.map(([name, list]) => { const left = list.filter((id) => ids.includes(id)); return left.length > 0 && <Button key={name} onClick={() => left.forEach((id) => set(id, true))}>{name}</Button>; })}</div>
      {open.length > 0 && <div><div className="strong">Services</div>{open.map((p) => row(p, p.series))}</div>}
      {more.length > 0 && <div><div className="strong">Tools for the panel</div>{more.map((t) => row(t))}</div>}
      {!ids.length && <p>Everything is installed already.</p>}
      <p className="muted small">Nothing else is installed. If one of them fails, the others still go through.</p>
    </FormDialog>
  );
}
function InstallTool({ t, done, close }: { t: Tool; done: () => void; close: () => void }) {
  return <FormDialog size="small" title={`Install ${t.name}`} submit="Install" close={close} onSubmit={() => startJob(POST('software/setup', { items: [{ id: t.id }] }), done)}><p>{t.about}</p><p className="muted small">{t.id === 'acme' ? 'Downloaded from its official address.' : 'Comes from your distribution and is updated with the system.'}</p></FormDialog>;
}

/** Programs the panel itself uses. Quiet when nothing is missing. */
function Core() {
  const q = useApi<{ core: { name: string; why: string; ok: boolean }[] }>('upkeep');
  const missing = q.data?.core.filter((c) => !c.ok) ?? [];
  if (!missing.length) return null;
  return <Banner tone="warn" action={<Button kind="text" onClick={() => startJob(POST('upkeep/core'), () => void q.reload())}>Install</Button>}>The panel works best with these: {missing.map((c) => `${c.name} (${c.why.charAt(0).toLowerCase()}${c.why.slice(1)})`).join(', ')}.</Banner>;
}

// ---------------- server software ----------------

function Catalogue() {
  const q = useApi<{ os: string; arch: string; supported: boolean; products: Product[]; tools: Tool[] }>('software', 30_000);
  const [want, setWant] = useQueryState('install', '');
  const [back, setBack] = useQueryState('back', '');
  const done = async () => {
    await q.reload();
    // Only a page of the panel, never another address.
    if (/^\/[a-z]/.test(back)) { const to = back; toast('Installation finished', 'ok', { label: 'Go back', onClick: () => { location.hash = to; } }); setBack(''); }
  };
  const install = (p: Product) => openDialog((close) => <Install p={p} reload={done} close={close} />);
  const add = (t: Tool) => openDialog((close) => <InstallTool t={t} done={() => void done()} close={close} />);
  // Sent here by a page that misses a program.
  useEffect(() => {
    if (!want || !q.data) return;
    const id = want;
    setWant('');
    const t = q.data.tools.find((x) => x.id === id), p = q.data.products.find((x) => x.id === id);
    if (t && !t.installed) add(t);
    else if (p && !p.blocked && (p.multi || !p.instances.length)) install(p);
    else if (t || p) toast(p?.blocked && !p.instances.length ? p.blocked : `${(t ?? p)!.name} is already installed`);
    // eslint-disable-next-line
  }, [want, q.data]);
  const actions = (r: Row): (RowAction | false | null | undefined)[] => {
    const { p, i, name } = r;
    const path = `software/${p.id}/service`;
    return [
      !i.external && !!i.update && !i.held && { label: `Update to ${i.update}`, icon: 'system_update_alt', main: true, onClick: async () => { if (await confirm({ title: `Update ${name} to ${i.update}?`, body: effect(p), action: 'Update' })) await change(p, { action: 'update', series: i.series }, q.reload); } },
      i.settings && { label: 'Settings', icon: 'tune', main: true, onClick: () => openSettings(r, q.reload) },
      i.configs.length > 0 && { label: 'Edit configuration files', icon: 'edit', main: !i.settings, onClick: () => openFiles(r, q.reload) },
      !i.external && { label: 'Change version', icon: 'swap_horiz', onClick: () => openDialog((close) => <Versions p={p} i={i} name={name} reload={q.reload} close={close} />) },
      !i.external && !p.multi && p.id !== 'apache' && !p.blocked && { label: p.series.length ? 'Change series' : `Use the ${p.vendor} packages`, icon: 'layers', disabled: !p.series.length && i.origin === p.vendor, onClick: () => install(p) },
      i.held && { label: 'Allow updates again', icon: 'lock_open', onClick: () => change(p, { action: 'release', series: i.series }, q.reload) },
      ...serviceActions(path, name, { active: i.active, can_reload: ['nginx', 'apache', 'php'].includes(p.id) }, q.reload, query(i)).map((a) => a && { ...a, main: false }),
      !i.external && { label: 'Remove', icon: 'delete', danger: true, onClick: async () => {
        if (await confirm({ title: `Remove ${name}?`, body: `${p.data ? 'Applications that use it stop working.' : p.id === 'docker' ? 'All containers stop.' : 'Websites that use it stop working.'} Settings and data stay on disk.`, action: 'Remove', danger: true, type: p.id })) await change(p, { action: 'remove', series: i.series }, q.reload);
      } },
    ];
  };
  return (
    <Load q={q}>{(d) => {
      const rows: Row[] = d.products.flatMap((p) => p.instances.map((i) => ({ p, i, name: p.multi && i.series ? `${p.name} ${i.series}` : p.name })));
      const more = d.products.filter((p) => !p.instances.length || (p.multi && !p.blocked));
      return (
        <>
          {!d.supported && <Banner tone="warn">Installing and changing versions needs Ubuntu or Debian. This server runs {d.os || 'another system'}.</Banner>}
          <Core />
          <Panel title="Installed">
            <Table rows={rows} id={(r) => `${r.p.id}${r.i.series}${r.i.external}`} empty={<Empty icon="install_desktop" title="Nothing installed yet" action={d.supported && <Button kind="tonal" onClick={() => { openDialog((close) => <Choose products={d.products} tools={d.tools} reload={q.reload} close={close} />); }}>Choose apps</Button>}>This server starts empty. Pick only what you need.</Empty>} columns={[
              { head: 'Name', cell: (r) => <Two a={r.name} b={<>{r.i.unit}{r.i.port && ` · port ${r.i.port}`}</>} /> },
              { head: 'Version', cell: (r) => <span className="row wrap"><span className="mono">{r.i.version || 'unknown'}</span>{r.i.held ? <Tag>held</Tag> : r.i.update && <Tag tone="info">{r.i.update} available</Tag>}</span> },
              { head: 'Source', grow: true, cell: (r) => <span className="muted">{r.i.origin}</span> },
              { head: 'State', cell: (r) => <Status tone={r.i.active ? 'ok' : r.i.enabled ? 'bad' : 'neutral'}>{r.i.active ? 'Running' : 'Stopped'}</Status> },
              { head: 'At boot', cell: (r) => bootSwitch(`software/${r.p.id}/service`, r.name, r.i, q.reload, query(r.i)) },
            ]} actions={actions} />
          </Panel>
          <Panel title="Available" meta={`${d.os} · ${d.arch}`} actions={d.supported && <Button icon="library_add" onClick={() => { openDialog((close) => <Choose products={d.products} tools={d.tools} reload={q.reload} close={close} />); }}>Choose several</Button>}>
            <Table rows={more} id={(p) => p.id} columns={[
              { head: 'Name', cell: (p) => <Two a={p.instances.length ? `${p.name}, another version` : p.name} b={`from ${p.vendor}`} /> },
              { head: 'About', grow: true, cell: (p) => <span className="muted">{p.blocked ?? p.about}</span> },
              { head: 'Versions', wideOnly: true, cell: (p) => <span className="mono small">{p.id === 'nginx' ? 'stable, mainline' : p.series.slice(0, 4).map((s) => s.id).join(', ')}</span> },
              { head: '', cell: (p) => <Button icon="download" disabled={!!p.blocked} onClick={() => install(p)}>Install</Button> },
            ]} />
          </Panel>
          <Panel title="Tools for the panel">
            <Table rows={d.tools} id={(t) => t.id} columns={[
              { head: 'Name', cell: (t) => <span className="strong">{t.name}</span> },
              { head: 'About', grow: true, cell: (t) => <span className="muted">{t.about}</span> },
              { head: '', cell: (t) => (t.installed ? <a className="btn text" href={`#${t.page}`}><span>Open</span></a> : <Button icon="download" disabled={!d.supported} onClick={() => add(t)}>Install</Button>) },
            ]} />
          </Panel>
        </>
      );
    }}</Load>
  );
}

// ---------------- WordPress ----------------

interface WpSite { site: string; root: string; version: string; update: string | null; database: string | null; php: string; ssl: boolean }
interface Wp { sites: WpSite[]; versions: { version: string; php: string }[]; php: { id: string; label: string }[]; languages: [string, string][]; ready: { websites: boolean; database: boolean } }

function NewWordPress({ d, reload, close }: { d: Wp; reload: Reload; close: () => void }) {
  const f = useForm({ domain: '', www: false, php: d.php[0]?.id ?? '', version: d.versions[0]?.version ?? '', locale: '', title: '', admin: '', password: randomPassword(), email: '', ssl: true, dns: true, dns_proxied: false });
  return (
    <FormDialog size="large" title="New WordPress site" submit="Install WordPress" close={close} onSubmit={async () => {
      const r = await POST('wordpress', f.v);
      if (r.warning) toast(r.warning, 'error');
      showDns(r.dns);
      openJob(r.job, () => void reload());
    }}>
      <FormGrid>
        <TextField label="Domain" mono placeholder="example.com" required autoFocus hint="Its DNS has to point at this server." {...f.bind('domain')} />
        <TextField label="Site title" required maxLength={200} {...f.bind('title')} />
        <Select label="WordPress version" {...f.bind('version')} options={d.versions.map((v, n): [string, string] => [v.version, n ? v.version : `${v.version} (latest)`])} />
        <Select label="Language" {...f.bind('locale')} options={[['', 'English (United States)'], ...d.languages]} />
        <Select label="PHP version" {...f.bind('php')} options={d.php.map((p): [string, string] => [p.id, `PHP ${p.label}`])} />
        <TextField label="Administrator email" type="email" required {...f.bind('email')} />
        <TextField label="Administrator name" required minLength={3} maxLength={60} autoComplete="off" {...f.bind('admin')} />
        <TextField label="Administrator password" mono required minLength={10} autoComplete="off" hint="Copy it now. The panel does not keep it." {...f.bind('password')} />
      </FormGrid>
      <Switch label="Get an HTTPS certificate" {...f.check('ssl')} />
      <Switch label="Also answer on www" {...f.check('www')} />
      <DnsOption f={f} names={[f.v.domain.trim().toLowerCase()]} />
      <p className="muted small">Creates the website, a database with its own user, and the administrator account.</p>
    </FormDialog>
  );
}
function WpVersion({ s, d, reload, close }: { s: WpSite; d: Wp; reload: Reload; close: () => void }) {
  const [pick, setPick] = useState(s.update ?? '');
  const list = d.versions.filter((v) => v.version !== s.version);
  const older = !!pick && pick.localeCompare(s.version, undefined, { numeric: true }) < 0;
  return (
    <FormDialog title={`WordPress on ${s.site}`} submit={older ? 'Downgrade' : 'Upgrade'} danger={older} disabled={!pick} close={close} onSubmit={() => startJob(POST(`wordpress/${enc(s.site)}/version`, { version: pick }), () => void reload())}>
      <p>Installed: <strong>{s.version}</strong>. The database is saved first; themes, plugins and uploads are not touched.</p>
      <Select label="Version" value={pick} onChange={setPick} options={[['', 'Choose a version'], ...list.map((v): [string, string] => [v.version, `${v.version} · PHP ${v.php} or newer`])]} />
      {older && <Banner tone="warn">Older versions can miss security fixes, and plugins may need a newer WordPress.</Banner>}
    </FormDialog>
  );
}
function WpSettings({ s, d, close }: { s: WpSite; d: { values: Record<string, string>; fields: { key: string; label: string; flag: boolean }[] }; close: () => void }) {
  const f = useForm({ ...d.values });
  return (
    <FormDialog title={`${s.site} settings`} submit="Save" close={close} onSubmit={async () => { await PUT(`wordpress/${enc(s.site)}/settings`, f.v); toast('WordPress settings saved'); }}>
      <FormGrid>
        <TextField label="Site address" mono wide hint="Change http to https after issuing a certificate." {...f.bind('url')} />
        <Select label="Automatic core updates" {...f.bind('WP_AUTO_UPDATE_CORE')} options={[['', 'WordPress default'], ['minor', 'Security and maintenance only'], ['true', 'All versions'], ['false', 'Off']]} />
        {d.fields.map((x) => x.flag
          ? <Select key={x.key} label={x.label} {...f.bind(x.key)} options={[['', 'Default'], ['true', 'On'], ['false', 'Off']]} />
          : <TextField key={x.key} label={x.label} mono placeholder="Default" hint="for example 256M" {...f.bind(x.key)} />)}
      </FormGrid>
    </FormDialog>
  );
}
function WordPress() {
  const q = useApi<Wp>('wordpress');
  return (
    <Load q={q}>{(d) => {
      const missing = [!d.ready.websites && 'Nginx', !d.php.length && 'PHP', !d.ready.database && 'MariaDB or MySQL'].filter(Boolean);
      const ready = !missing.length && d.versions.length > 0;
      const add = <Button kind="filled" icon="add" disabled={!ready} onClick={() => openDialog((close) => <NewWordPress d={d} reload={q.reload} close={close} />)}>New site</Button>;
      return (
        <>
          {missing.length > 0 && <Banner tone="warn" action={<Button onClick={() => go('/software')}>Show software</Button>}>WordPress also needs {missing.join(', ')}.</Banner>}
          {!d.versions.length && <Banner tone="bad">wordpress.org cannot be reached, so versions are not listed.</Banner>}
          <Panel title="WordPress sites" actions={add}>
            <Table rows={d.sites} id={(s) => s.site} empty={<Empty icon="web" title="No WordPress sites" />} columns={[
              { head: 'Site', cell: (s) => <Two a={s.site} b={s.root} /> },
              { head: 'Version', grow: true, cell: (s) => <span className="row wrap"><span className="mono">{s.version}</span>{s.update ? <Tag tone="info">{s.update} available</Tag> : <Tag tone="ok">up to date</Tag>}</span> },
              { head: 'Database', cell: (s) => <span className="mono">{s.database}</span> },
            ]} actions={(s) => [
              { label: 'Change version', icon: 'system_update_alt', main: true, onClick: () => openDialog((close) => <WpVersion s={s} d={d} reload={q.reload} close={close} />) },
              { label: 'Settings', icon: 'tune', main: true, onClick: async () => { const v = await GET(`wordpress/${enc(s.site)}/settings`); openDialog((close) => <WpSettings s={s} d={v} close={close} />); } },
              { label: 'Open dashboard', icon: 'open_in_new', onClick: () => { window.open(`${s.ssl ? 'https' : 'http'}://${s.site}/wp-admin/`, '_blank', 'noopener'); } },
              { label: 'Website details', icon: 'web', onClick: () => go(`/site/${enc(s.site)}`) },
            ]} />
          </Panel>
        </>
      );
    }}</Load>
  );
}

// ---------------- Node.js ----------------

interface Account { user: string; home: string; nvm: string | null; default: string | null; versions: string[] }
interface Release { version: string; major: number; lts: string | false }
interface NodeData { users: Account[]; releases: Release[]; all: string[]; nvm_latest: string | null }

function InstallNode({ d, user, reload, close }: { d: NodeData; user: Account; reload: Reload; close: () => void }) {
  const f = useForm({ pick: d.releases.find((r) => r.lts)?.version ?? '', exact: '', copy: !!user.default });
  const other = f.v.pick === 'other';
  return (
    <FormDialog title={`Install Node.js for ${user.user}`} submit="Install" close={close} onSubmit={() => startJob(POST('node', { user: user.user, action: 'install', version: other ? `v${f.v.exact.trim().replace(/^v/, '')}` : f.v.pick, copy_packages: f.v.copy }), () => void reload())}>
      <FormGrid>
        <Select label="Version" {...f.bind('pick')} options={[...d.releases.map((r): [string, string] => [r.version, `${r.version}${r.lts ? ` · LTS ${r.lts}` : ''}`]), ['other', 'Another version']]} />
        {other && <TextField label="Exact version" mono required placeholder="22.11.0" list="node-all" {...f.bind('exact')} />}
      </FormGrid>
      {other && <datalist id="node-all">{d.all.map((v) => <option key={v} value={v.slice(1)} />)}</datalist>}
      {user.default && <Checkbox label={`Copy global npm packages from ${user.default}`} {...f.check('copy')} />}
      <p className="muted small">{user.nvm ? 'It becomes the default version.' : 'nvm is installed first from its official release, and this version becomes the default.'} Other versions stay installed. Running programs keep their version until they restart.</p>
    </FormDialog>
  );
}
function Node() {
  const q = useApi<NodeData>('node');
  const run = (user: string, action: string, version = '') => startJob(POST('node', { user, action, version }), () => void q.reload());
  return (
    <Load q={q}>{(d) => (
      <>
        {!d.releases.length && <Banner tone="bad">nodejs.org cannot be reached, so versions are not listed.</Banner>}
        {d.users.map((u) => (
          <Panel key={u.user} title={u.user} meta={u.nvm ? `nvm ${u.nvm}` : 'nvm is not installed'} actions={<>
            {u.nvm && d.nvm_latest && d.nvm_latest !== `v${u.nvm}` && <Button kind="text" onClick={() => run(u.user, 'nvm')}>Update nvm to {d.nvm_latest.slice(1)}</Button>}
            <Button icon="add" onClick={() => openDialog((close) => <InstallNode d={d} user={u} reload={q.reload} close={close} />)}>Install Node.js</Button>
          </>}>
            <Table rows={u.versions} id={(v) => v} empty={<Empty icon="code" title="No Node.js versions" />} columns={[
              { head: 'Version', cell: (v) => <span className="mono strong">{v}</span> },
              { head: 'State', grow: true, cell: (v) => {
                const newest = d.releases.find((r) => String(r.major) === v.slice(1).split('.')[0]);
                return <span className="row wrap">{v === u.default && <Tag tone="ok">default</Tag>}{newest && newest.version !== v && !u.versions.includes(newest.version) && <Tag tone="info">{newest.version} available</Tag>}</span>;
              } },
            ]} actions={(v) => [
              v !== u.default && { label: 'Use as default', icon: 'check', main: true, onClick: () => run(u.user, 'default', v) },
              (v !== u.default || u.versions.length === 1) && { label: 'Remove', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Remove Node.js ${v}?`, body: 'Its global npm packages are removed too. Programs that use this version stop working.', action: 'Remove', danger: true })) await run(u.user, 'remove', v); } },
            ]} />
          </Panel>
        ))}
      </>
    )}</Load>
  );
}

// ---------------- other components ----------------

/** System parts that are configured here but not installed by the panel. */
function Components() {
  const q = useApi<{ components: any[] }>('plugins');
  const [find, setFind] = useState('');
  const managed = /^(nginx|php|mariadb|postgresql|docker)/;
  const test = async (c: any) => { const r = await POST(`plugins/${enc(c.id)}/test`); if (r.ok) toast(`${c.name}: configuration is valid`); else openDialog((close) => <Dialog size="large" title={`${c.name}: configuration test failed`} close={close}><LogView text={r.output || ''} /></Dialog>); };
  const config = async (c: any) => {
    const r = await GET(`plugins/${enc(c.id)}/config`);
    if (!r.exists || r.content == null || r.binary) throw new Error('The configuration file was not found or is not text.');
    openEditor({ title: c.name, meta: r.path, name: r.path, text: r.content, saveLabel: 'Test and save', save: async (content) => { await PUT(`plugins/${enc(c.id)}/config?test=true`, { content }); await q.reload(); } });
  };
  return (
    <Panel title="System components" actions={<Search value={find} onChange={setFind} />}>
      <Load q={q}>{(d) => <Table rows={d.components.filter((c) => !managed.test(c.id))} id={(c) => c.id} filter={[find, (c) => c.name]} columns={[
        { head: 'Name', sort: (c) => c.name, cell: (c) => <Two a={c.name} b={c.unit} /> },
        { head: 'Version', grow: true, cell: (c) => <span className="mono">{c.installed ? c.version || 'unknown' : 'not installed'}</span> },
        { head: 'State', cell: (c) => (c.service?.exists ? <Status tone={c.service.active ? 'ok' : 'neutral'}>{c.service.active ? 'Running' : 'Stopped'}</Status> : '') },
        { head: 'At boot', cell: (c) => c.service?.exists && bootSwitch(`plugins/${enc(c.id)}/action`, c.name, c.service, q.reload) },
      ]} actions={(c) => [
        ...(c.service?.exists ? serviceActions(`plugins/${enc(c.id)}/action`, c.name, c.service, q.reload) : []),
        c.config && { label: 'Edit configuration', icon: 'edit', main: true, onClick: () => config(c) },
        c.has_test && { label: 'Test configuration', icon: 'task_alt', onClick: () => test(c) },
      ]} />}</Load>
    </Panel>
  );
}

const TABS = { server: Catalogue, wordpress: WordPress, node: Node, system: Components };
export default function Page() {
  const [tab, setTab] = useQueryState<keyof typeof TABS>('tab', 'server');
  const known = tab in TABS;
  useEffect(() => { if (!known) setTab('server'); }, [known, setTab]);
  const Body = TABS[known ? tab : 'server'];
  return <><Tabs value={tab} onChange={setTab} items={[{ id: 'server', label: 'Server software' }, { id: 'wordpress', label: 'WordPress' }, { id: 'node', label: 'Node.js' }, { id: 'system', label: 'System components' }]} /><Body /></>;
}
