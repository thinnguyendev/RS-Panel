import { useState } from 'react';
import { DEL, enc, POST, PUT, useApi } from '../api';
import { useSession } from '../app';
import { fmtShort, plural } from '../format';
import { go, useQueryState } from '../router';
import { Banner, Button, Checkbox, confirm, CopyButton, Dialog, Empty, Facts, FormDialog, FormGrid, IconButton, Load, openDialog, Panel, Search, Segmented, Select, Status, Switch, Table, Tabs, Tag, TextField, toast, Two, useForm } from '../ui';
import { randomPassword } from '../ui/shared';
import { DomainDialog } from './settings-server';

interface User { id: number; username: string; sub: boolean; private: boolean; totp_enabled: boolean | null; created_at: string; perms: string[]; limits: Record<string, number>; port: number | null; domain: string; suspended: boolean; must_change: boolean; current: boolean; url: string | null; usage?: Record<string, number> }
interface Perm { id: string; group: string; label: string }
interface Data { users: User[]; perms: Perm[]; limits: string[]; hosting: boolean }

const LIMIT: Record<string, string> = { site: 'Websites', database: 'Databases', ftp: 'FTP accounts', backup: 'Backup files' };
/** Presets for the permission list. */
const PRESETS: [string, (p: Perm) => boolean][] = [
  ['Everything', () => true],
  ['View only', (p) => p.id.endsWith('.view')],
  ['Websites and files', (p) => /^(sites|files|ftp)\./.test(p.id)],
];

function Access({ d, v, set }: { d: Data; v: any; set: (patch: any) => void }) {
  const perms: string[] = v.perms;
  const groups = [...new Set(d.perms.map((p) => p.group))];
  const toggle = (id: string, on: boolean) => {
    const next = new Set(perms);
    if (on) next.add(id); else next.delete(id);
    // Every action needs its page, and a hidden page makes its actions useless.
    const view = d.perms.find((p) => p.id === `${id.split('.')[0]}.view`)?.id;
    if (on && view) next.add(view);
    if (!on && id === view) for (const p of d.perms) if (p.id.startsWith(`${id.split('.')[0]}.`)) next.delete(p.id);
    set({ perms: [...next] });
  };
  return (
    <>
      <h3>Permissions</h3>
      <div className="row wrap">{PRESETS.map(([l, f]) => <Button key={l} onClick={() => set({ perms: d.perms.filter(f).map((p) => p.id) })}>{l}</Button>)}</div>
      <div className="perms">{groups.map((g) => <fieldset key={g}><legend>{g}</legend>{d.perms.filter((p) => p.group === g).map((p) => <Checkbox key={p.id} label={p.label} checked={perms.includes(p.id)} onChange={(on) => toggle(p.id, on)} />)}</fieldset>)}</div>
      <h3>Limits</h3>
      <FormGrid>{d.limits.map((k) => <TextField key={k} label={LIMIT[k] ?? k} type="number" min={0} max={10000} placeholder="No limit" value={v.limits[k] ?? ''} onChange={(x) => { const l = { ...v.limits }; if (x === '') delete l[k]; else l[k] = Number(x); set({ limits: l }); }} />)}</FormGrid>
      <h3>Where it signs in</h3>
      <FormGrid>
        <Select label="Address" value={v.where} onChange={(where) => set({ where })} options={[['auto', 'A port of its own, chosen for me'], ['port', 'A port of its own'], ['main', 'The main panel address']]} />
        {v.where === 'port' && <TextField label="Port" type="number" min={1024} max={65535} required value={v.port} onChange={(port) => set({ port })} />}
      </FormGrid>
      {v.where === 'main' && <p className="muted small">The account then knows the panel's secret address. With its own port it sees only its own panel.</p>}
    </>
  );
}
const access = (v: any) => ({ perms: v.perms, limits: v.limits, port: v.where === 'auto' ? 0 : v.where === 'port' ? Number(v.port) : null });

function Created({ name, password, r, close }: { name: string; password: string; r: any; close: () => void }) {
  const text = `${r.url ?? `${location.origin}${location.pathname}`}\nUsername: ${name}\nPassword: ${password}`;
  return (
    <Dialog size="small" sticky title={`${name} is ready`} close={close} actions={<><CopyButton text={text} label="Copy sign-in details" /><Button kind="filled" onClick={close}>Done</Button></>}>
      <p>Pass these on. The password is not shown again and must be replaced at the first sign-in.</p>
      <Facts items={[['Address', <span className="mono break">{r.url ?? 'This panel’s address'}</span>], ['Username', name], ['Password', <span className="mono break">{password}</span>]]} />
      {r.warning && <Banner tone="bad">{r.warning}</Banner>}
      {r.port && <Banner tone="warn">Open port {r.port} (TCP) in the <a href="#/firewall" onClick={close}>firewall</a>, and in your provider's network rules if it has them. Browsers warn about the certificate until you give the account a domain.</Banner>}
    </Dialog>
  );
}
function NewSub({ d, close, done }: { d: Data; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ username: '', password: randomPassword(16), privacy: 'open', sure: false, perms: d.perms.map((p) => p.id), limits: {} as Record<string, number>, where: 'auto', port: '' });
  const secret = f.v.privacy === 'private';
  return (
    <FormDialog size="large" title="New sub account" submit="Create account" close={close} disabled={secret && !f.v.sure} onSubmit={async () => {
      const username = f.v.username.trim(), { password } = f.v;
      const r = await POST('users', { username, password, sub: true, private: secret, ...access(f.v) });
      openDialog((c) => <Created name={username} password={password} r={r} close={c} />);
      void done();
    }}>
      <FormGrid>
        <TextField label="Username" required autoFocus autoComplete="off" hint="3 to 32 letters, digits, dots, dashes or underscores." {...f.bind('username')} />
        <TextField label="First password" type="password" mono autoComplete="new-password" required minLength={10} hint="Generated. It must be changed at the first sign-in." {...f.bind('password')} />
      </FormGrid>
      <h3>Privacy</h3>
      <div><Segmented label="Privacy" value={f.v.privacy} onChange={(privacy) => f.set({ privacy, sure: false })} items={[{ id: 'open', label: 'Administrators can see it' }, { id: 'private', label: 'Private' }]} /></div>
      <p className="muted small">{secret
        ? 'Administrators cannot open, change or see its websites, files, databases, apps, backups and activity, reset its password or two-step sign-in, or take its data over. They can change permissions, suspend it, or delete it with everything in it.'
        : 'Administrators can see and manage everything in the account, and hand resources back and forth.'}</p>
      {secret && <Banner tone="warn">This holds inside the panel. Anyone with root access to the server, for example over SSH, can still reach the data.</Banner>}
      {secret && <Checkbox label="I understand that nobody can reset a forgotten password" checked={f.v.sure} onChange={(sure) => f.set({ sure })} />}
      <Banner tone="info">Privacy cannot be changed after the account is created.</Banner>
      <Access d={d} v={f.v} set={f.set} />
    </FormDialog>
  );
}
function EditAccess({ u, d, close, done }: { u: User; d: Data; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ perms: u.perms, limits: u.limits, where: u.port ? 'port' : 'main', port: String(u.port ?? '') });
  return <FormDialog size="large" title={`Access of ${u.username}`} submit="Save" close={close} onSubmit={async () => { await PUT(`users/${enc(u.username)}/access`, access(f.v)); toast('Access saved'); void done(); }}>
    {String(u.port ?? '') !== (f.v.where === 'port' ? f.v.port : '') && <Banner tone="warn">Changing the address signs {u.username} out. Their old address stops working.</Banner>}
    <Access d={d} v={f.v} set={f.set} />
  </FormDialog>;
}
function DeleteSub({ u, close, done }: { u: User; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ purge: u.private, typed: '' });
  return (
    <FormDialog size="small" title={`Delete ${u.username}?`} submit={f.v.purge ? 'Delete account and data' : 'Delete account'} danger close={close} disabled={f.v.typed.trim() !== u.username} onSubmit={async () => { await DEL(`users/${enc(u.username)}?purge=${f.v.purge}`); toast('Account deleted'); void done(); }}>
      {u.private ? <p>Its data is private, so it cannot be handed to you.</p> : <Switch label="Also delete its data" {...f.check('purge')} />}
      <Banner tone={f.v.purge ? 'bad' : 'info'}>{f.v.purge ? 'Its websites, files, databases, apps, containers, FTP accounts and backups are deleted permanently.' : 'Its websites, databases, apps, FTP accounts and backups go to the administrators. PHP websites are paused until you start them, because their code would no longer run separately from your other websites. FTP accounts need a new password.'}</Banner>
      <TextField label={`Type ${u.username} to confirm`} mono {...f.bind('typed')} />
    </FormDialog>
  );
}

function Form({ mode, user, admin, close, done }: { mode: 'create' | 'rename' | 'password'; user?: string; admin?: boolean; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ username: mode === 'rename' ? user! : '', password: '', repeat: '', confirm: '' });
  const prove = mode === 'create' || (mode === 'password' && admin);
  const title = { create: 'New administrator', rename: `Rename ${user}`, password: `New password for ${user}` }[mode];
  return (
    <FormDialog size="small" title={title} submit={{ create: 'Create account', rename: 'Rename', password: 'Change password' }[mode]} close={close} onSubmit={async () => {
      if (mode !== 'rename' && f.v.password !== f.v.repeat) throw new Error('The two passwords do not match.');
      const username = f.v.username.trim();
      if (mode === 'create') await POST('users', { username, password: f.v.password, confirm: f.v.confirm });
      else if (mode === 'rename') await PUT(`users/${enc(user!)}`, { new_username: username });
      else await POST(`users/${enc(user!)}/password`, { password: f.v.password, confirm: f.v.confirm });
      toast({ create: 'Account created', rename: 'Account renamed', password: 'Password changed' }[mode]);
      void done();
    }}>
      {mode !== 'password' && <TextField label="Username" required autoFocus hint="3 to 32 letters, digits, dots, dashes or underscores." {...f.bind('username')} />}
      {mode !== 'rename' && <><TextField label="Password" type="password" autoComplete="new-password" required minLength={10} hint="At least 10 characters." {...f.bind('password')} /><TextField label="Repeat password" type="password" autoComplete="new-password" required {...f.bind('repeat')} /></>}
      {prove && <TextField label="Your own password" type="password" autoComplete="current-password" required hint="Confirms that it is you." {...f.bind('confirm')} />}
      {mode === 'create' && <Banner tone="info">Administrators have full control of the server. Create a sub account for someone who should only manage their own websites.</Banner>}
      {mode === 'password' && <Banner tone="info">This signs {user} out everywhere.</Banner>}
    </FormDialog>
  );
}

function Users() {
  const { refresh } = useSession();
  const q = useApi<Data>('users');
  const done = async () => { await q.reload(); refresh(); };
  const open = (mode: 'create' | 'rename' | 'password', user?: string, admin?: boolean) => () => { openDialog((close) => <Form mode={mode} user={user} admin={admin} close={close} done={done} />); };
  const suspend = async (u: User) => {
    if (!u.suspended && !(await confirm({ title: `Suspend ${u.username}?`, body: 'It is signed out, its FTP accounts stop, and its websites show the suspended page until you resume it. Containers keep running.', action: 'Suspend', danger: true }))) return;
    await PUT_suspend(u);
    toast(u.suspended ? `${u.username} is active again` : `${u.username} is suspended`);
    await done();
  };
  const PUT_suspend = (u: User) => POST(`users/${enc(u.username)}/suspend`, { suspended: !u.suspended });
  return (
    <Panel title="Panel accounts" meta={q.data && plural(q.data.users.length, 'account')} actions={<><IconButton icon="admin_panel_settings" label="New administrator" onClick={open('create')} /><Button icon="add" kind="filled" disabled={!q.data} onClick={() => { openDialog((close) => <NewSub d={q.data!} close={close} done={done} />); }}>New sub account</Button></>}>
      <Load q={q}>{(d) => <Table rows={d.users} id={(u) => u.username} columns={[
        { head: 'Username', cell: (u) => <span className="name">{u.username}{u.current && <Tag tone="info">you</Tag>}</span> },
        { head: 'Type', cell: (u) => <span className="row nowrap">{u.sub ? 'Sub account' : 'Administrator'}{u.private && <Tag tone="info">private</Tag>}{u.suspended && <Tag tone="bad">suspended</Tag>}</span> },
        { head: 'Signs in at', grow: true, cell: (u) => (u.url ? <a className="mono" href={u.url} target="_blank" rel="noreferrer">{u.url}</a> : 'This address') },
        { head: 'Has', cell: (u) => (u.usage ? <span className="nowrap">{plural(u.usage.site ?? 0, 'site')}, {plural(u.usage.database ?? 0, 'database')}</span> : u.private ? <span className="muted">Hidden</span> : u.sub ? '' : 'Everything') },
        { head: 'Two-step sign-in', cell: (u) => (u.totp_enabled === null ? <span className="muted">Hidden</span> : <Status tone={u.totp_enabled ? 'ok' : 'warn'}>{u.totp_enabled ? 'On' : 'Off'}</Status>) },
        { head: 'Created', wideOnly: true, cell: (u) => u.created_at && <span className="nowrap">{fmtShort(u.created_at)}</span> },
      ]} actions={(u) => [
        u.sub && { label: 'Permissions and limits', icon: 'tune', main: true, onClick: () => { openDialog((close) => <EditAccess u={u} d={d} close={close} done={done} />); } },
        u.sub && !!u.port && d.hosting && { label: 'Domain', icon: 'globe', onClick: () => { openDialog((close) => <DomainDialog title={`Domain of ${u.username}`} path={`users/${enc(u.username)}/domain`} current={u.domain} note="The account's panel opens at this domain on port 443. Its port keeps working." close={close} done={done} />); } },
        u.sub && { label: u.suspended ? 'Resume' : 'Suspend', icon: u.suspended ? 'play_arrow' : 'pause', onClick: () => suspend(u) },
        !u.private && { label: 'Rename', icon: 'edit', onClick: open('rename', u.username) },
        u.current ? { label: 'Password, two-step sign-in and passkeys', icon: 'security', onClick: () => go('/settings') } : !u.private && { label: 'Change password', icon: 'key', onClick: open('password', u.username, !u.sub) },
        !u.current && { label: 'Delete', icon: 'delete', danger: true, onClick: async () => {
          if (u.sub) { openDialog((close) => <DeleteSub u={u} close={close} done={done} />); return; }
          if (await confirm({ title: `Delete ${u.username}?`, body: 'The account is signed out and can no longer use the panel.', action: 'Delete', danger: true })) { await DEL(`users/${enc(u.username)}`); toast('Account deleted'); await done(); }
        } },
      ]} />}</Load>
    </Panel>
  );
}

// ---------------- ownership ----------------

interface Res { kind: string; name: string; note: string; owner: string | null }
const RES: Record<string, string> = { site: 'Website', mysql: 'MySQL database', postgres: 'PostgreSQL database', app: 'Compose app', container: 'Container', ftp: 'FTP account' };

function Transfer({ items, users, close, done }: { items: Res[]; users: User[]; close: () => void; done: () => Promise<void> }) {
  const subs = users.filter((u) => u.sub && !u.suspended);
  const f = useForm({ to: subs[0]?.username ?? '' });
  const to = subs.find((u) => u.username === f.v.to);
  const sites = items.some((i) => i.kind === 'site');
  return (
    <FormDialog title={`Change owner of ${items.length === 1 ? items[0]!.name : plural(items.length, 'item')}`} submit="Change owner" danger={!!to?.private} close={close} onSubmit={async () => {
      const r = await POST('transfer', { to: f.v.to, items: items.map(({ kind, name }) => ({ kind, name })) });
      await done();
      if (r.failed.length) throw new Error(`${r.moved ? `${r.moved} moved. ` : ''}Not moved: ${r.failed.map((x: any) => `${x.name} (${x.error})`).join('; ')}`);
      toast(`${plural(r.moved, 'item')} moved`);
    }}>
      <Select label="New owner" {...f.bind('to')} options={[...subs.map((u): [string, string] => [u.username, `${u.username}${u.private ? ' (private)' : ''}`]), ['', 'Administrators']]} />
      {to?.private && <Banner tone="bad">{to.username} is private. You lose access at once, and only {to.username} can hand it back.</Banner>}
      {sites && <p className="muted">Website files change to {to ? 'the account’s own Linux user, and PHP runs separately from other sites' : 'the web server’s user'}. {!to && 'PHP then runs together with your other websites and can read their files, so only do this if you trust the code. '}FTP accounts inside the folder go along. Databases are separate: move them too if the site uses one.</p>}
      {items.some((i) => i.kind === 'app' || i.kind === 'container') && <p className="muted">A sub account can start, stop and read logs. It cannot edit Compose files or open a shell, because that would give it root on the server.</p>}
    </FormDialog>
  );
}
function Ownership() {
  const users = useApi<Data>('users');
  const q = useApi<{ resources: Res[] }>('resources');
  const [find, setFind] = useQueryState('q', '');
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const id = (r: Res) => `${r.kind} ${r.name}`;
  const rows = q.data?.resources ?? [];
  const chosen = rows.filter((r) => picked.has(id(r)));
  const move = (items: Res[]) => users.data && openDialog((close) => <Transfer items={items} users={users.data!.users} close={close} done={async () => { setPicked(new Set()); await q.reload(); }} />);
  return (
    <Panel title="Who owns what" meta={q.data && plural(rows.length, 'item')} actions={<Search value={find} onChange={setFind} placeholder="Name, type or owner" />}>
      {chosen.length > 0 && <Banner tone="info" action={<Button kind="text" icon="swap_horiz" onClick={() => { move(chosen); }}>Change owner</Button>}>{plural(chosen.length, 'item')} selected</Banner>}
      <Load q={q}>{() => <Table rows={rows} id={id} filter={[find, (r) => `${r.name} ${RES[r.kind]} ${r.owner ?? 'administrators'} ${r.note}`]} empty={<Empty icon="swap_horiz" title="Nothing to hand over">Websites, databases, Docker apps and FTP accounts appear here.</Empty>}
        selected={{ has: (r) => picked.has(id(r)), toggle: (r, on) => setPicked((s) => { const n = new Set(s); if (on) n.add(id(r)); else n.delete(id(r)); return n; }), all: (on) => setPicked(new Set(on ? rows.map(id) : [])) }}
        columns={[
          { head: 'Name', grow: true, sort: (r) => r.name, cell: (r) => <Two a={r.name} b={r.note} /> },
          { head: 'Type', sort: (r) => r.kind, cell: (r) => RES[r.kind] ?? r.kind },
          { head: 'Owner', sort: (r) => r.owner ?? '', cell: (r) => (r.owner ? <Tag tone="info">{r.owner}</Tag> : 'Administrators') },
        ]} actions={(r) => [{ label: 'Change owner', icon: 'swap_horiz', main: true, onClick: () => { move([r]); } }]} />}</Load>
      <div className="panel-pad small muted">What private accounts own is not listed.</div>
    </Panel>
  );
}

export default function Accounts() {
  const [tab, setTab] = useQueryState<'accounts' | 'ownership'>('tab', 'accounts');
  return <><Tabs value={tab} onChange={setTab} items={[{ id: 'accounts', label: 'Accounts' }, { id: 'ownership', label: 'Ownership' }]} />{tab === 'accounts' ? <Users /> : <Ownership />}</>;
}
