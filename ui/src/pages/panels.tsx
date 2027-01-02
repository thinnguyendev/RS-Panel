/** Other panels: the ones managed from here, and the ones that manage this one. */
import { useEffect, useRef, useState } from 'react';
import { BASE, DEL, POST, PUT, useApi, type Query } from '../api';
import { useSession } from '../app';
import { fmtAgo, fmtBytes, fmtDuration, fmtPct, fmtShort, plural } from '../format';
import { useQueryState } from '../router';
import { Banner, Button, confirm, CopyButton, Dialog, Empty, Facts, FormDialog, IconButton, Load, Meter, openDialog, Panel, Search, Segmented, Status, Table, Tabs, Tag, TextArea, TextField, toast, Two, useForm, type Tone } from '../ui';

type Level = 'view' | 'manage' | 'full';
interface Service { name: string; label: string; active: boolean; enabled: boolean }
interface State {
  version: string; update: string | null; hostname: string; os: string; uptime: number; cpu: number; cores: number; load1: number;
  mem_used: number; mem_total: number; disk_used: number; disk_total: number; services: Service[];
  sites: { name: string; kind: string; state: string; ssl: boolean; days: number | null }[]; alerts: { title: string; detail: string; severity: string }[];
}
interface Linked { id: string; name: string; host: string; level: Level; pinned: boolean; created: number; live: { at: number; error: string; fails: number; status: State | null } | null }
interface Manager { id: string; name: string; level: Level; only_ip: string; created: number; seen: number; seen_ip: string; admin: string | null }
interface Data { panels: Linked[]; managers: Manager[] }

const LEVEL: Record<Level, [string, string]> = {
  view: ['View only', 'Sees load, services, websites and alerts. Cannot change anything.'],
  manage: ['Manage', 'Also starts and stops services and installs updates of the panel.'],
  full: ['Full access', 'Also opens this panel signed in as you, without your password and two-step sign-in. Every administrator of the other panel can then do everything here.'],
};
const when = (sec: number) => sec * 1000;
const share = (used: number, total: number) => (total ? (used / total) * 100 : 0);
const stopped = (s: State) => s.services.filter((x) => x.enabled && !x.active);

function health(p: Linked): [Tone, string] {
  const s = p.live?.status;
  if (p.live?.error) return ['bad', p.live.at ? 'Not reachable' : 'No connection'];
  if (!s) return ['neutral', 'Waiting'];
  const n = s.alerts.filter((a) => a.severity !== 'info').length || stopped(s).length;
  return n ? ['warn', plural(n, 'problem')] : ['ok', 'Online'];
}

// ---------------- this panel manages ----------------

function AddPanel({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ code: '', name: '' });
  return (
    <FormDialog title="Link a panel" submit="Link panel" close={close} onSubmit={async () => {
      const r = await POST('panels', f.v);
      toast(`${r.name} is linked`);
      void done();
    }}>
      <ol className="steps">
        <li>On the other server, open <b>Panels</b>, <b>Managed by</b>, and press <b>Make a code</b>.</li>
        <li>Choose there what this panel may do, and paste the code here within 10 minutes.</li>
      </ol>
      <TextArea label="Link code" mono rows={4} required autoFocus spellCheck={false} autoComplete="off" placeholder="rspl1.…" {...f.bind('code')} />
      <TextField label="Name" hint="Leave empty to use the name of the server." maxLength={60} {...f.bind('name')} />
    </FormDialog>
  );
}
function Rename({ p, close, done }: { p: Linked; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ name: p.name });
  return <FormDialog size="small" title={`Rename ${p.name}`} submit="Save" close={close} onSubmit={async () => { await PUT(`panels/${p.id}`, f.v); void done(); }}><TextField label="Name" required autoFocus maxLength={60} {...f.bind('name')} /></FormDialog>;
}

/** The tab has to open during the click; the address follows when it is known. */
async function openPanel(p: Linked) {
  const tab = window.open('about:blank', '_blank');
  try {
    const { url } = await POST<{ url: string }>(`panels/${p.id}/open`);
    if (!tab) { toast('Your browser blocked the new tab. Allow pop-ups for this panel.', 'error'); return; }
    tab.opener = null;
    tab.location.replace(url);
  } catch (e) { tab?.close(); throw e; }
}
async function updatePanels(list: Linked[], done: () => Promise<void>) {
  const all = list.length > 1;
  if (!(await confirm({
    title: all ? `Update ${plural(list.length, 'panel')}?` : `Update ${list[0]!.name}?`, action: 'Update',
    body: <>{list.map((p) => <div key={p.id}>{p.name}: {p.live?.status?.version} to {p.live?.status?.update}</div>)}<p className="muted small">Each panel restarts, which ends its open terminals. Websites keep running. If the new version does not start, the previous one comes back.</p></>,
  }))) return;
  const failed: string[] = [];
  for (const p of list) try { await POST(`panels/${p.id}/update`, { version: p.live!.status!.update }); } catch (e) { failed.push(`${p.name}: ${(e as Error).message}`); }
  if (failed.length) toast(failed.join('\n'), 'error'); else toast(all ? 'The updates have started' : 'The update has started');
  setTimeout(() => void done(), 30_000);
}

function Details({ id, q, close }: { id: string; q: Query<Data>; close: () => void }) {
  const [tab, setTab] = useState<'services' | 'sites' | 'alerts'>('services');
  const [text, setText] = useState('');
  const p = q.data?.panels.find((x) => x.id === id);
  const s = p?.live?.status;
  const gone = !!q.data && !p;
  // eslint-disable-next-line
  useEffect(() => { if (gone) close(); }, [gone]);
  if (!p) return null;
  const act = async (x: Service, action: 'start' | 'stop' | 'restart') => {
    if (action !== 'start' && !(await confirm({ title: `${action === 'stop' ? 'Stop' : 'Restart'} ${x.label || x.name} on ${p.name}?`, action: action === 'stop' ? 'Stop' : 'Restart', danger: action === 'stop' }))) return;
    await POST(`panels/${p.id}/service`, { name: x.name, action });
    toast(`${x.label || x.name}: done`);
    await q.reload();
  };
  const may = p.level !== 'view' && !p.live?.error;
  return (
    <Dialog size="large" title={p.name} meta={`${p.host} · ${LEVEL[p.level][0]}`} close={close} actions={p.level === 'full' && <Button kind="filled" icon="open_in_new" onClick={() => openPanel(p)}>Open panel</Button>}>
      {p.live?.error && <Banner tone="bad">{p.live.at ? `Last seen ${fmtAgo(when(p.live.at))}. ` : ''}Now: {p.live.error}.</Banner>}
      {s && <>
        <Facts items={[
          ['Server', s.hostname], ['System', s.os], ['Panel', s.update ? `${s.version}, ${s.update} is available` : s.version], ['Running for', fmtDuration(s.uptime)],
          ['CPU', `${fmtPct(s.cpu)} of ${plural(s.cores, 'core')}, load ${s.load1.toFixed(2)}`], ['Memory', `${fmtBytes(s.mem_used)} of ${fmtBytes(s.mem_total)}`], ['Disk', `${fmtBytes(s.disk_used)} of ${fmtBytes(s.disk_total)}`],
          ['Certificate', p.pinned ? 'Made by the server, known by its fingerprint' : 'Trusted'],
        ]} />
        <Tabs value={tab} onChange={setTab} items={[{ id: 'services', label: 'Services', count: s.services.length }, { id: 'sites', label: 'Websites', count: s.sites.length }, { id: 'alerts', label: 'Alerts', count: s.alerts.length }]} actions={tab === 'sites' && s.sites.length > 8 && <Search value={text} onChange={setText} />} />
        {tab === 'services' && <Table rows={s.services} id={(x) => x.name} columns={[
          { head: 'Name', grow: true, cell: (x) => x.label || x.name },
          { head: 'State', cell: (x) => <Status tone={x.active ? 'ok' : x.enabled ? 'bad' : 'neutral'}>{x.active ? 'Running' : 'Stopped'}</Status> },
        ]} actions={may ? (x) => (x.name === 'rspanel' ? [] : [
          x.active ? { label: 'Restart', icon: 'restart_alt', main: true, onClick: () => act(x, 'restart') } : { label: 'Start', icon: 'play_arrow', main: true, onClick: () => act(x, 'start') },
          x.active && { label: 'Stop', icon: 'stop', danger: true, onClick: () => act(x, 'stop') },
        ]) : undefined} />}
        {tab === 'sites' && <Table rows={s.sites} id={(x) => x.name} filter={[text, (x) => x.name]} empty={<Empty icon="web" title="No websites" />} columns={[
          { head: 'Name', grow: true, cell: (x) => x.name },
          { head: 'Type', cell: (x) => x.kind },
          { head: 'State', cell: (x) => <Status tone={x.state === 'active' ? 'ok' : 'warn'}>{x.state}</Status> },
          { head: 'Certificate', cell: (x) => (!x.ssl ? <Tag>HTTP</Tag> : x.days === null ? <Tag tone="warn">none</Tag> : <Tag tone={x.days <= 14 ? 'warn' : 'ok'}>{plural(x.days, 'day')}</Tag>) },
        ]} />}
        {tab === 'alerts' && <Table rows={s.alerts} id={(x) => `${x.title}${x.detail}`} empty={<Empty icon="task_alt" title="Nothing to report" />} columns={[
          { head: 'Alert', grow: true, cell: (x) => <Two a={x.title} b={x.detail} /> },
          { head: '', cell: (x) => <Tag tone={x.severity === 'critical' ? 'bad' : x.severity === 'info' ? 'info' : 'warn'}>{x.severity}</Tag> },
        ]} />}
      </>}
    </Dialog>
  );
}

const Use = ({ label, used, total }: { label: string; used: number; total: number }) => <span className="use"><span className="num small">{fmtPct(share(used, total))}</span><Meter label={label} value={share(used, total)} /></span>;

function Managed({ q }: { q: Query<Data> }) {
  const [text, setText] = useState('');
  const add = () => { openDialog((close) => <AddPanel close={close} done={q.reload} />); };
  const details = (p: Linked) => { openDialog((close) => <LiveDetails id={p.id} close={close} />); };
  const remove = async (p: Linked) => {
    if (!(await confirm({ title: `Remove ${p.name}?`, body: 'This panel can no longer see or manage it, and sessions opened from here end. Nothing else changes on that server.', action: 'Remove', danger: true }))) return;
    const r = await DEL<{ told: boolean }>(`panels/${p.id}`);
    if (r.told) toast(`${p.name} is removed`); else toast(`${p.name} is removed here but could not be told. End the link there too, under Panels, Managed by.`, 'error');
    await q.reload();
  };
  const outdated = (q.data?.panels ?? []).filter((p) => p.level !== 'view' && !p.live?.error && p.live?.status?.update);
  return (
    <Panel title="Linked panels" meta={q.data && plural(q.data.panels.length, 'server')} actions={<>
      {(q.data?.panels.length ?? 0) > 8 && <Search value={text} onChange={setText} />}
      {outdated.length > 1 && <Button icon="system_update_alt" onClick={() => updatePanels(outdated, q.reload)}>Update {outdated.length}</Button>}
      {!!q.data?.panels.length && <IconButton icon="refresh" label="Ask all panels now" onClick={async () => { await POST('panels/refresh'); await q.reload(); }} />}
      <Button icon="add" kind="filled" onClick={add}>Link a panel</Button>
    </>}>
      <Load q={q}>{(d) => <Table rows={d.panels} id={(p) => p.id} onOpen={details} filter={[text, (p) => `${p.name} ${p.host}`]}
        empty={<Empty icon="lan" title="No linked panels yet" action={<Button kind="tonal" onClick={add}>Link a panel</Button>}>See and manage your other servers with RS Panel from here.</Empty>}
        columns={[
          { head: 'Server', cell: (p) => <Two a={p.name} b={p.host} />, sort: (p) => p.name },
          { head: 'State', cell: (p) => { const [t, l] = health(p); return <Status tone={t}>{l}</Status>; }, sort: (p) => health(p)[0] },
          { head: 'CPU', cell: (p) => p.live?.status && <Use label="CPU" used={p.live.status.cpu} total={100} /> },
          { head: 'Memory', cell: (p) => p.live?.status && <Use label="Memory" used={p.live.status.mem_used} total={p.live.status.mem_total} /> },
          { head: 'Disk', cell: (p) => p.live?.status && <Use label="Disk" used={p.live.status.disk_used} total={p.live.status.disk_total} /> },
          { head: 'Websites', end: true, wideOnly: true, cell: (p) => p.live?.status?.sites.length ?? '' },
          { head: 'Version', cell: (p) => p.live?.status && <span className="row nowrap">{p.live.status.version}{p.live.status.update && <Tag tone="info">{p.live.status.update}</Tag>}</span> },
          { head: 'Rights', wideOnly: true, cell: (p) => <span className="nowrap">{LEVEL[p.level][0]}</span> },
        ]} actions={(p) => [
          p.level === 'full' && { label: 'Open panel', icon: 'open_in_new', main: true, onClick: () => openPanel(p) },
          { label: 'Details', icon: 'info', onClick: () => details(p) },
          p.level !== 'view' && !!p.live?.status?.update && !p.live.error && { label: `Update to ${p.live.status.update}`, icon: 'system_update_alt', onClick: () => updatePanels([p], q.reload) },
          { label: 'Rename', icon: 'edit', onClick: () => { openDialog((close) => <Rename p={p} close={close} done={q.reload} />); } },
          { label: 'Remove', icon: 'delete', danger: true, onClick: () => remove(p) },
        ]} />}</Load>
    </Panel>
  );
}
/** The dialog keeps asking by itself, so it follows an action at once. */
function LiveDetails({ id, close }: { id: string; close: () => void }) {
  return <Details id={id} q={useApi<Data>('panels', 15_000)} close={close} />;
}

// ---------------- this panel is managed by ----------------

function MakeCode({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ level: 'manage' as Level, only_ip: '', url: `${location.origin}${BASE}`, password: '' });
  const [code, setCode] = useState<{ code: string; minutes: number; pinned: boolean } | null>(null);
  if (code) return <Code c={code} level={f.v.level} close={close} done={done} />;
  return (
    // Stays open and shows the code: an error without text does that.
    <FormDialog title="Let another panel manage this one" submit="Make a code" close={close} onSubmit={async () => { setCode(await POST('panels/invite', f.v)); throw new Error(''); }}>
      <div><Segmented label="What it may do" value={f.v.level} onChange={(level) => f.set({ level })} items={(Object.keys(LEVEL) as Level[]).map((id) => ({ id, label: LEVEL[id][0] }))} /></div>
      <Banner tone={f.v.level === 'full' ? 'warn' : 'info'}>{LEVEL[f.v.level][1]}</Banner>
      <TextField label="Address of this panel" mono required hint="The other server must reach it. It contains your secret entrance." {...f.bind('url')} />
      <TextField label="Only from this IP address" mono placeholder="Any address" hint="Recommended when the other server has a fixed address." {...f.bind('only_ip')} />
      <input type="text" name="username" autoComplete="username" hidden readOnly />
      <TextField label="Your password" type="password" autoComplete="current-password" required {...f.bind('password')} />
    </FormDialog>
  );
}
function Code({ c, level, close, done }: { c: { code: string; minutes: number; pinned: boolean }; level: Level; close: () => void; done: () => Promise<void> }) {
  const before = useRef<number | null>(null);
  const q = useApi<Data>('panels', 3000);
  const n = q.data?.managers.length;
  useEffect(() => {
    if (n === undefined) return;
    if (before.current === null) { before.current = n; return; }
    if (n <= before.current) return;
    before.current = Infinity; // Once: closing takes a moment.
    toast('The panel is linked');
    close();
    void done();
    // eslint-disable-next-line
  }, [n]);
  return (
    <Dialog sticky title="Link code" meta={LEVEL[level][0]} close={close} actions={<>
      <Button kind="text" danger onClick={async () => { await DEL('panels/invite'); toast('The code no longer works'); close(); }}>Cancel the code</Button>
      <CopyButton text={c.code} label="Copy code" /></>}>
      <p>On the other panel, open <b>Panels</b>, press <b>Link a panel</b> and paste this. It works once, for {c.minutes} minutes.</p>
      <div className="mono break link-code">{c.code}</div>
      <Banner tone="warn">Treat it like a password: whoever has it can link a panel. Send it only over a channel you trust.</Banner>
      <p className="muted small">{c.pinned ? 'This address uses a certificate your server made itself. The code contains its fingerprint, so the other panel accepts only this one. After you change the certificate, link the panels again.' : 'The other panel checks the certificate of this address each time it connects.'}</p>
    </Dialog>
  );
}
function Managers({ q }: { q: Query<Data> }) {
  const make = () => { openDialog((close) => <MakeCode close={close} done={q.reload} />); };
  const end = async (m: Manager) => {
    if (!(await confirm({ title: `End the link with ${m.name}?`, body: 'It can no longer see or manage this server, and everybody who came in through it is signed out at once.', action: 'End link', danger: true }))) return;
    await DEL(`panels/managers/${m.id}`);
    toast('The link is ended');
    await q.reload();
  };
  return (
    <Panel title="Panels that manage this server" meta={q.data && plural(q.data.managers.length, 'panel')} actions={<Button icon="add" kind="filled" onClick={make}>Make a code</Button>}>
      <Load q={q}>{(d) => <Table rows={d.managers} id={(m) => m.id}
        empty={<Empty icon="lock" title="No other panel can reach this one" action={<Button kind="tonal" onClick={make}>Make a code</Button>}>Make a code to let another RS Panel see or manage this server.</Empty>}
        columns={[
          { head: 'Panel', grow: true, cell: (m) => <Two a={m.name} b={m.admin ? `Allowed by ${m.admin}, ${fmtShort(when(m.created))}` : fmtShort(when(m.created))} /> },
          { head: 'Rights', cell: (m) => <Tag tone={m.level === 'full' ? 'warn' : 'info'}>{LEVEL[m.level][0]}</Tag> },
          { head: 'Last contact', cell: (m) => <span className="nowrap">{fmtAgo(when(m.seen))}</span> },
          { head: 'From', cell: (m) => <span className="row nowrap mono">{m.seen_ip}{m.only_ip && <Tag>fixed</Tag>}</span> },
        ]} actions={(m) => [{ label: 'End link', icon: 'close', danger: true, main: true, onClick: () => end(m) }]} />}</Load>
    </Panel>
  );
}

export default function Panels() {
  const { health: h } = useSession();
  const [tab, setTab] = useQueryState<'managed' | 'managers'>('tab', 'managed');
  const q = useApi<Data>('panels', 15_000);
  return (
    <>
      <Tabs value={tab} onChange={setTab} items={[{ id: 'managed', label: 'Linked panels', count: q.data?.panels.length }, { id: 'managers', label: 'Managed by', count: q.data?.managers.length }]} />
      {tab === 'managed' ? <Managed q={q} /> : <Managers q={q} />}
      <p className="muted small">{tab === 'managed' ? 'Every panel is asked once a minute. You get an alert when one stops answering.' : `Each link has a key of its own. ${h.hostname} keeps only the public half, and every request is signed.`}</p>
    </>
  );
}
