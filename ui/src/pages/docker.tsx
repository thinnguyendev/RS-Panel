import { can, DEL, enc, GET, isMember, POST, PUT, useApi } from '../api';
import { useSession } from '../app';
import { fmtAgo, fmtBytes, fmtPct, plural } from '../format';
import { useQueryState } from '../router';
import { Button, confirm, Dialog, Empty, Facts, FormDialog, Load, LogView, openDialog, Panel, Search, Status, Table, Tabs, Tag, TextField, toast, Two, useForm, type Tone } from '../ui';
import { NeedsApp } from '../ui/apps';
import { handBack, openEditor, openLog, startJob } from '../ui/shared';

const TONE: Record<string, Tone> = { running: 'ok', exited: 'neutral', created: 'neutral', paused: 'warn', restarting: 'warn', dead: 'bad' };
const SKELETON = 'services:\n  app:\n    image: nginx:alpine\n    restart: unless-stopped\n    ports:\n      - "127.0.0.1:8081:80"\n';

function StatsDialog({ c, close }: { c: any; close: () => void }) {
  const q = useApi(`docker/containers/${c.id}/stats`, 3000);
  return <Dialog title={c.name} meta={c.image} close={close}><Load q={q} rows={3}>{(s: any) => <Facts items={[
    ['CPU', fmtPct(s.cpu_percent)], ['Memory', `${fmtBytes(s.mem_usage)} of ${fmtBytes(s.mem_limit)}`], ['Network in / out', `${fmtBytes(s.net_rx)} / ${fmtBytes(s.net_tx)}`], ['Disk read / write', `${fmtBytes(s.block_read)} / ${fmtBytes(s.block_write)}`],
  ]} />}</Load><Facts items={[['Status', c.status], ['Ports', <span className="mono">{c.ports.join(', ') || '—'}</span>], c.project && ['Compose project', c.project]]} /></Dialog>;
}
function Containers() {
  const q = useApi<{ containers: any[] }>('docker/containers', 8000);
  const [find, setFind] = useQueryState('q', '');
  const act = async (c: any, action: string, text: string) => { await POST(`docker/containers/${c.id}/action/${action}`); toast(`${c.name}: ${text}`); await q.reload(); };
  return (
    <Panel title="Containers" meta={q.data && `${q.data.containers.filter((c) => c.state === 'running').length} of ${q.data.containers.length} running`} actions={<Search value={find} onChange={setFind} />}>
      <Load q={q}>{(d) => <Table rows={d.containers} id={(c) => c.id} filter={[find, (c) => `${c.name} ${c.image} ${c.project} ${c.ports.join(' ')}`]} onOpen={(c) => { openDialog((close) => <StatsDialog c={c} close={close} />); }} empty={<Empty icon="deployed_code" title="No containers" />} columns={[
        { head: 'Name', sort: (c) => c.name, cell: (c) => <Two a={c.name} b={c.project} /> },
        { head: 'State', sort: (c) => c.state, cell: (c) => <Status tone={TONE[c.state]}>{c.status}</Status> },
        { head: 'Image', grow: true, sort: (c) => c.image, cell: (c) => <span className="mono line" title={c.image}>{c.image}</span> },
        { head: 'Ports', cell: (c) => { const p: string[] = c.ports.filter((x: string) => x.includes('->')); return p.length ? <span className="mono" title={p.join('\n')}>{p[0]!.replace('0.0.0.0:', '')}{p.length > 1 && ` +${p.length - 1}`}</span> : ''; } },
      ]} actions={(c) => { const on = c.state === 'running'; return [
        { label: 'Logs', icon: 'receipt_long', main: true, onClick: () => openLog(c.name, `docker/containers/${c.id}/logs?tail=500`, (r) => r.logs ?? '', c.image) },
        can('docker.control') && (on ? { label: 'Restart', icon: 'restart_alt', main: true, onClick: () => act(c, 'restart', 'restarted') } : { label: 'Start', icon: 'play_arrow', main: true, onClick: () => act(c, 'start', 'started') }),
        { label: 'Resource use', icon: 'monitoring', onClick: () => { openDialog((close) => <StatsDialog c={c} close={close} />); } },
        on && can('docker.control') && { label: 'Stop', icon: 'stop', onClick: async () => { if (await confirm({ title: `Stop ${c.name}?`, action: 'Stop' })) await act(c, 'stop', 'stopped'); } },
        !c.project && handBack('container', c.name, q.reload),
        !isMember() && { label: 'Remove', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Remove ${c.name}?`, body: 'The container and any data outside volumes are deleted.', action: 'Remove', danger: true })) await act(c, 'remove', 'removed'); } },
      ]; }} />}</Load>
    </Panel>
  );
}
function NewApp({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ name: '' });
  return <FormDialog size="small" title="New Compose app" submit="Continue" close={close} onSubmit={() => {
    const name = f.v.name.trim();
    openEditor({ title: name, meta: 'docker-compose.yml', name: 'compose.yml', text: SKELETON, saveLabel: 'Create app', save: async (compose) => { await POST('apps', { name, compose }); await done(); } });
  }}><TextField label="App name" mono required autoFocus pattern="[A-Za-z0-9_\-][A-Za-z0-9._\-]*" hint="Letters, digits, dots, dashes and underscores." {...f.bind('name')} /></FormDialog>;
}
function Apps() {
  const q = useApi<{ apps: any[] }>('apps');
  const act = async (a: any, action: string) => {
    const r = await POST(`apps/${enc(a.name)}/action`, { action });
    if (action === 'logs') openDialog((close) => <Dialog size="full" title={a.name} close={close}><LogView text={r.output || ''} /></Dialog>);
    else toast(`${a.name}: ${{ up: 'deployed', start: 'started', restart: 'restarted' }[action] ?? 'stopped'}`);
  };
  const edit = async (a: any) => { const r = await GET(`apps/${enc(a.name)}/compose`); openEditor({ title: a.name, meta: a.dir, name: 'compose.yml', text: r.content ?? SKELETON, save: (compose) => PUT(`apps/${enc(a.name)}`, { compose }) }); };
  return (
    <Panel title="Compose apps" actions={!isMember() && <Button icon="add" kind="filled" onClick={() => { openDialog((close) => <NewApp close={close} done={q.reload} />); }}>New app</Button>}>
      <Load q={q}>{(d) => <Table rows={d.apps} id={(a) => a.name} empty={<Empty icon="layers" title="No apps yet">{isMember() ? 'Your administrator can hand one over to you.' : 'Write a docker-compose.yml here and deploy it with one click.'}</Empty>} columns={[
        { head: 'App', cell: (a) => a.name }, { head: 'Folder', grow: true, cell: (a) => <span className="mono">{a.dir}</span> }, { head: '', cell: (a) => !a.has_compose && <Tag tone="warn">no compose file</Tag> },
      ]} actions={(a) => (isMember() ? [
        can('docker.control') && { label: 'Start', icon: 'play_arrow', main: true, onClick: () => act(a, 'start') },
        can('docker.control') && { label: 'Restart', icon: 'restart_alt', main: true, onClick: () => act(a, 'restart') },
        can('docker.control') && { label: 'Stop', icon: 'stop', onClick: () => act(a, 'stop') },
        handBack('app', a.name, q.reload),
      ] : [
        { label: 'Deploy', icon: 'publish', main: true, disabled: !a.has_compose, onClick: () => act(a, 'up') },
        { label: 'Edit compose file', icon: 'edit', main: true, onClick: () => edit(a) },
        { label: 'Logs', icon: 'receipt_long', onClick: () => act(a, 'logs') },
        { label: 'Stop', icon: 'stop', onClick: async () => { if (await confirm({ title: `Stop ${a.name}?`, body: 'Its containers are removed. Volumes are kept.', action: 'Stop' })) await act(a, 'down'); } },
        { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Delete ${a.name}?`, body: `The app folder ${a.dir} is deleted.`, action: 'Delete app', danger: true, type: a.name })) { await DEL(`apps/${enc(a.name)}`); toast('App deleted'); await q.reload(); } } },
      ])} />}</Load>
    </Panel>
  );
}
function Pull({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ image: '' });
  return <FormDialog size="small" title="Pull image" submit="Pull" close={close} onSubmit={() => startJob(POST('docker/pull', { image: f.v.image.trim() }), done)}><TextField label="Image" mono required autoFocus placeholder="redis:7-alpine" {...f.bind('image')} /></FormDialog>;
}
function Resources({ kind }: { kind: 'images' | 'volumes' | 'networks' }) {
  const q = useApi('docker/resources');
  const [find, setFind] = useQueryState('q', '');
  const one = kind.slice(0, -1);
  const rows: any[] = q.data?.[kind] ?? [];
  const name = (r: any) => (kind === 'images' ? r.tags[0] ?? r.id : r.name);
  const unused = rows.filter((r) => !r.used_by.length && !r.builtin);
  return (
    <Panel title={kind[0]!.toUpperCase() + kind.slice(1)} meta={q.data && `${rows.length}, ${unused.length} unused`} actions={<>
      <Search value={find} onChange={setFind} />
      <Button icon="cleaning_services" disabled={!unused.length} onClick={async () => {
        if (!(await confirm({ title: `Remove unused ${kind}?`, body: kind === 'volumes' ? 'Only anonymous volumes that no container uses are removed. Their data is lost.' : `Every ${one} that no container uses is removed.`, action: 'Remove unused', danger: true }))) return;
        const r = await POST(`docker/prune/${kind}`);
        toast(r.reclaimed ? `Freed ${fmtBytes(r.reclaimed)}` : 'Unused items removed');
        await q.reload();
      }}>Remove unused</Button>
      {kind === 'images' && <Button icon="download" kind="filled" onClick={() => { openDialog((close) => <Pull close={close} done={q.reload} />); }}>Pull image</Button>}
    </>}>
      <Load q={q}>{() => <Table rows={rows} id={(r) => r.id ?? r.name} filter={[find, (r) => `${name(r)} ${(r.tags ?? []).join(' ')}`]} empty={<Empty icon="layers" title={`No ${kind}`} />} columns={[
        { head: 'Name', grow: true, sort: name, cell: (r) => <span className="mono">{name(r)}</span> },
        ...(kind === 'images' ? [{ head: 'Size', end: true, sort: (r: any) => r.size, cell: (r: any) => fmtBytes(r.size) }, { head: 'Created', sort: (r: any) => r.created, cell: (r: any) => <span className="nowrap">{fmtAgo(r.created)}</span> }]
          : [{ head: 'Driver', cell: (r: any) => r.driver }, ...(kind === 'networks' ? [{ head: 'Subnet', cell: (r: any) => <span className="mono">{r.subnet}</span> }] : [])]),
        { head: 'Used by', cell: (r) => (r.used_by.length ? <span title={r.used_by.join(', ')}>{r.used_by.length > 2 ? plural(r.used_by.length, 'container') : r.used_by.join(', ')}</span> : <Tag>{r.builtin ? 'built in' : 'unused'}</Tag>) },
      ]} actions={(r) => [!r.builtin && { label: 'Delete', icon: 'delete', danger: true, disabled: r.used_by.length > 0, onClick: async () => { if (await confirm({ title: `Delete this ${one}?`, body: <span className="mono">{name(r)}</span>, action: 'Delete', danger: true })) { await DEL(`docker/resources/${kind}/${enc(kind === 'images' ? r.id : r.name)}`); toast('Deleted'); await q.reload(); } } }]} />}</Load>
    </Panel>
  );
}
type Tab = 'containers' | 'apps' | 'images' | 'volumes' | 'networks';
export default function Docker() {
  const { health } = useSession();
  const [tab, setTab] = useQueryState<Tab>('tab', 'containers');
  if (!health.docker) return <NeedsApp id="docker" name="Docker" icon="deployed_code" title="Docker is not available">It is not installed, or its service is stopped.</NeedsApp>;
  return (
    <>
      <Tabs value={tab} onChange={setTab} items={[{ id: 'containers', label: 'Containers' }, { id: 'apps', label: 'Compose apps' }, ...(isMember() ? [] : [{ id: 'images' as const, label: 'Images' }, { id: 'volumes' as const, label: 'Volumes' }, { id: 'networks' as const, label: 'Networks' }])]} />
      {tab === 'containers' ? <Containers /> : tab === 'apps' ? <Apps /> : <Resources key={tab} kind={tab} />}
    </>
  );
}
