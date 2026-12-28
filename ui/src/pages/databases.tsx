import { can, DEL, enc, isMember, POST, PUT, useApi } from '../api';
import { fmtAgo, fmtBytes, fmtNum, plural } from '../format';
import { useQueryState } from '../router';
import { Banner, Button, confirm, CopyButton, Dialog, Empty, FormDialog, FormGrid, IconButton, Load, openDialog, Panel, Search, Select, Table, Tabs, Tag, TextField, toast, useForm, type FormLike } from '../ui';
import { InstallButton } from '../ui/apps';
import { handBack, randomPassword, startJob } from '../ui/shared';

const dumpsPath = () => (isMember() ? (can('backups.view') ? 'backups' : null) : 'databases/backups');

type Engine = 'mysql' | 'postgres';
const NAME: Record<Engine, string> = { mysql: 'MySQL / MariaDB', postgres: 'PostgreSQL' };

function PasswordField({ f }: { f: FormLike }) {
  return <div className="row wide"><div className="grow"><TextField label="Password" type="password" mono required minLength={8} {...f.bind('password')} /></div><IconButton icon="refresh" label="Generate a password" onClick={() => f.set({ password: randomPassword() })} /><CopyButton text={f.v.password} label="Copy password" /></div>;
}
function Create({ engine, close, done }: { engine: Engine; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ name: '', user: '', password: randomPassword() });
  return (
    <FormDialog title={`New ${NAME[engine]} database`} submit="Create database" close={close} onSubmit={async () => { await POST(`databases/${engine}`, { name: f.v.name.trim(), user: f.v.user.trim(), password: f.v.user.trim() ? f.v.password : '' }); toast('Database created'); void done(); }}>
      <FormGrid>
        <TextField label="Database name" mono required autoFocus {...f.bind('name')} />
        <TextField label={isMember() ? 'User' : 'User (optional)'} required={isMember()} mono placeholder="Gets full access" {...f.bind('user')} />
        {f.v.user && <PasswordField f={f} />}
      </FormGrid>
      {f.v.user && <Banner tone="info">Copy the password now. It is not shown again.</Banner>}
    </FormDialog>
  );
}
function UserPassword({ engine, u, close }: { engine: Engine; u: any; close: () => void }) {
  const f = useForm({ password: randomPassword() });
  return <FormDialog size="small" title={`New password for ${u.user}`} submit="Change password" close={close} onSubmit={async () => { await PUT(`db-users/${engine}`, { user: u.user, host: u.host ?? '', password: f.v.password }); toast('Password changed'); }}><PasswordField f={f} /><Banner tone="info">Apps that use this account need the new password.</Banner></FormDialog>;
}
function Restore({ engine, name, close }: { engine: Engine; name: string; close: () => void }) {
  const q = useApi<{ backups: any[] }>(dumpsPath());
  const f = useForm({ file: '' });
  const dumps = q.data?.backups.filter((b) => b.name.endsWith('.sql')) ?? [];
  return (
    <FormDialog title={`Restore ${name}`} submit="Restore" danger close={close} disabled={!f.v.file} onSubmit={async () => { await startJob(POST(`db/${engine}/${enc(name)}/restore`, { file: f.v.file })); }}>
      <Load q={q} rows={2}>{() => <Select label="SQL dump" {...f.bind('file')} options={[['', dumps.length ? 'Choose a dump' : 'No dumps yet: upload one from Backups'], ...dumps.map((b): [string, string] => [b.name, `${b.name} (${fmtBytes(b.size)})`])]} />}</Load>
      <Banner tone="warn">Tables in the dump replace those in {name}. The current data is dumped first, so you can go back.</Banner>
    </FormDialog>
  );
}
function Tables({ engine, name, close }: { engine: Engine; name: string; close: () => void }) {
  const q = useApi(`db/${engine}/${enc(name)}/tables`);
  return <Dialog size="large" title={name} meta={q.data && plural(q.data.tables.length, 'table')} close={close}><Load q={q}>{(d: any) => <Table rows={d.tables} id={(t: any) => t.name} sort={[2, -1]} empty={<Empty icon="database" title="No tables" />} columns={[
    { head: 'Table', grow: true, sort: (t) => t.name, cell: (t) => <span className="mono">{t.name}</span> },
    { head: 'Rows (estimate)', end: true, sort: (t) => t.rows, cell: (t) => fmtNum(t.rows) },
    { head: 'Size', end: true, sort: (t) => t.size, cell: (t) => fmtBytes(t.size) },
  ]} />}</Load></Dialog>;
}

export default function Databases() {
  const q = useApi('databases');
  const backups = useApi<{ backups: any[] }>(dumpsPath());
  const [engine, setEngine] = useQueryState<Engine>('engine', 'mysql');
  const [find, setFind] = useQueryState('q', '');
  const newDb = () => openDialog((close) => <Create engine={engine} close={close} done={q.reload} />);
  const d = q.data?.[engine];
  const last = (name: string) => backups.data?.backups.find((b) => b.name.startsWith(`${name.replace(/\$/g, '_')}-`) && /-\d{8}-\d{6}\.sql$/.test(b.name) && b.name.length === name.length + 20);
  return (
    <>
      <Tabs value={engine} onChange={setEngine} items={(['mysql', 'postgres'] as Engine[]).map((e) => ({ id: e, label: NAME[e], count: q.data?.[e]?.databases?.length }))} />
      <Load q={q}>{() => !d?.available ? <Empty icon="database" title={`${NAME[engine]} is not available`} action={!isMember() && <InstallButton id={engine === 'mysql' ? 'mariadb' : 'postgresql'}>Open in Software</InstallButton>}>{d?.error || 'It is not installed, not running or its credentials are missing from the panel configuration.'}</Empty> : (
        <div className="cols" style={{ '--min': '440px' } as object}>
          <Panel title="Databases" actions={<><Search value={find} onChange={setFind} />{can('db.create') && <Button icon="add" kind="filled" onClick={newDb}>New database</Button>}</>}>
            <Table rows={d.databases as any[]} id={(x) => x.name} sort={[0, 1]} filter={[find, (x) => x.name]} onOpen={(x) => { openDialog((close) => <Tables engine={engine} name={x.name} close={close} />); }} empty={<Empty icon="database" title="No databases yet" action={can('db.create') && <Button kind="tonal" onClick={newDb}>New database</Button>} />} columns={[
              { head: 'Name', grow: true, sort: (x) => x.name, cell: (x) => x.name },
              { head: 'Size', end: true, sort: (x) => x.size ?? 0, cell: (x) => fmtBytes(x.size) },
              { head: 'Last backup', cell: (x) => { const b = last(x.name); return b ? <span className="nowrap">{fmtAgo(b.modified)}</span> : <Tag tone="warn">none</Tag>; } },
            ]} actions={(x) => [
              can('backups.create') && { label: 'Back up now', icon: 'cloud_upload', main: true, onClick: async () => { await POST(`databases/${engine}/${enc(x.name)}/backup`); toast('Backup created'); await backups.reload(); } },
              { label: 'Tables', icon: 'layers', onClick: () => { openDialog((close) => <Tables engine={engine} name={x.name} close={close} />); } },
              can('db.restore') && !(isMember() && engine === 'postgres') && { label: 'Restore from dump', icon: 'settings_backup_restore', onClick: () => { openDialog((close) => <Restore engine={engine} name={x.name} close={close} />); } },
              handBack(engine, x.name, q.reload),
              can('db.delete') && { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Delete database ${x.name}?`, body: 'All its tables and data are removed permanently. Back it up first if you may need it.', action: 'Delete database', danger: true, type: x.name })) { await DEL(`databases/${engine}/${enc(x.name)}`); toast('Database deleted'); await q.reload(); } } },
            ]} />
          </Panel>
          <Panel title="Users">
            <Table rows={(d.users ?? []) as any[]} id={(u) => `${u.user}@${u.host}`} empty={<Empty icon="person" title="No application users" />} columns={[
              { head: 'User', grow: true, cell: (u) => u.user },
              ...(engine === 'mysql' ? [{ head: 'Host', cell: (u: any) => <span className="mono">{u.host}</span> }] : []),
            ]} actions={(u) => [
              can('db.create') && { label: 'Change password', icon: 'key', main: true, onClick: () => { openDialog((close) => <UserPassword engine={engine} u={u} close={close} />); } },
              !isMember() && { label: 'Delete user', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Delete user ${u.user}?`, body: 'Apps that sign in with this account stop working. Databases are kept.', action: 'Delete user', danger: true })) { await DEL(`db-users/${engine}`, { user: u.user, host: u.host ?? '' }); toast('User deleted'); await q.reload(); } } },
            ]} />
          </Panel>
        </div>
      )}</Load>
    </>
  );
}
