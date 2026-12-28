import type { ReactNode } from 'react';
import { api, enc, POST, useApi } from '../api';
import { fmtNum, fmtShort, hostMs, plural } from '../format';
import { go, useQueryState } from '../router';
import { Banner, Button, confirm, Empty, Facts, FormDialog, Icon, Load, openDialog, Panel, Select, Stats, Status, Table, Tabs, Tag, TextArea, TextField, toast, Two, useForm } from '../ui';
import { NeedsApp } from '../ui/apps';
import { Bars } from '../ui/chart';
import { Vulnerabilities } from './vulnerabilities';

const isPublic = (a: string) => !(a.startsWith('127.') || a === '::1' || a === '[::1]' || a.startsWith('::ffff:127.'));
const hostTime = (ts: string) => <span className="nowrap">{fmtShort(hostMs(ts))}</span>;

function BanForm({ jails, ip, close, done }: { jails: string[]; ip?: string; close: () => void; done?: () => Promise<void> }) {
  const f = useForm({ ip: ip ?? '', jail: jails.includes('sshd') ? 'sshd' : jails[0] ?? '' });
  return <FormDialog size="small" title="Ban an address" submit="Ban" danger close={close} onSubmit={async () => { await POST(`security/fail2ban/${enc(f.v.jail)}`, { ip: f.v.ip.trim(), ban: true }); toast(`${f.v.ip.trim()} banned`); void done?.(); }}><TextField label="IP address" mono required {...f.bind('ip')} /><Select label="Jail" {...f.bind('jail')} options={jails} hint="The ban lasts as long as this jail's ban time." /></FormDialog>;
}
function Overview() {
  const q = useApi('security/overview');
  return (
    <Load q={q}>{(o: any) => (
      <>
        <Stats items={[
          { label: 'Checks passed', value: `${o.score} of ${o.score_max}`, meter: undefined, tone: o.score < o.score_max ? 'warn' : undefined },
          { label: 'Listening ports', value: o.open_ports, sub: `${o.public_ports} public`, href: '#/security?tab=ports' },
          { label: 'Firewall', value: o.firewall_active ? 'On' : 'Off', tone: o.firewall_active ? undefined : 'bad', href: '#/firewall' },
          { label: 'Banned now', value: o.banned_now, sub: o.fail2ban_active ? 'Fail2Ban active' : 'Fail2Ban not running', href: '#/security?tab=fail2ban' },
          { label: 'Refused web requests', value: fmtNum(o.access_denied), sub: `of ${fmtNum(o.access_requests)} recent`, href: '#/security?tab=web' },
        ]} />
        {o.risky_public_ports?.length > 0 && <Banner tone="bad" action={<Button kind="text" onClick={() => go('/firewall')}>Firewall</Button>}>Databases listening on a public address: {o.risky_public_ports.map((r: any) => `${r.port} (${r.addr})`).join(', ')}.</Banner>}
        {o.weak_tls_vhosts?.length > 0 && <Banner tone="warn">Old TLS 1.0 or 1.1 is still allowed on {plural(o.weak_tls_vhosts.length, 'website')}: {o.weak_tls_vhosts.slice(0, 6).join(', ')}{o.weak_tls_vhosts.length > 6 && '…'}</Banner>}
        <Panel title="Checks"><Table rows={o.checks as any[]} id={(c) => c.label} columns={[{ head: 'Check', grow: true, cell: (c) => c.label }, { head: 'Result', cell: (c) => <Status tone={c.ok ? 'ok' : 'warn'}>{c.ok ? 'OK' : 'Review'}</Status> }]} /></Panel>
      </>
    )}</Load>
  );
}
function Ports() {
  const q = useApi('security/ports');
  return <Panel title="Listening ports"><Load q={q}>{(d: any) => <Table rows={d.ports as any[]} id={(p) => p.proto + p.local} columns={[
    { head: 'Address', sort: (p) => Number(String(p.local).split(':').pop()), cell: (p) => <span className="mono">{p.local}</span> }, { head: 'Protocol', cell: (p) => p.proto }, { head: 'Reachable from', sort: (p) => (isPublic(p.addr) ? 0 : 1), cell: (p) => <Tag tone={isPublic(p.addr) ? 'warn' : 'neutral'}>{isPublic(p.addr) ? 'network' : 'this server'}</Tag> }, { head: 'Process', grow: true, cell: (p) => (p.process ?? []).join(', ') }, { head: 'PID', end: true, cell: (p) => (p.pids ?? []).join(', ') },
  ]} />}</Load></Panel>;
}
function AddKey({ users, close, done }: { users: string[]; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ user: users[0] ?? 'root', key: '' });
  return <FormDialog title="Authorize an SSH key" submit="Add key" close={close} onSubmit={async () => { await POST('security/ssh-keys', { user: f.v.user, key: f.v.key.trim() }); toast('Key added'); void done(); }}><Select label="Account" {...f.bind('user')} options={users} /><TextArea label="Public key" mono rows={4} required placeholder="ssh-ed25519 AAAA… you@laptop" hint="The contents of a .pub file. Never paste a private key." {...f.bind('key')} /></FormDialog>;
}
function Ssh() {
  const q = useApi('security/ssh');
  const keys = useApi<{ accounts: any[] }>('security/ssh-keys');
  const rows = keys.data?.accounts.flatMap((a) => a.keys.map((k: any) => ({ ...k, user: a.user }))) ?? [];
  return (
    <>
      <Panel title="Authorized keys" meta="Keys that can sign in over SSH" actions={<Button icon="add" kind="filled" disabled={!keys.data} onClick={() => { openDialog((close) => <AddKey users={keys.data!.accounts.map((a) => a.user)} close={close} done={keys.reload} />); }}>Add key</Button>}>
        <Load q={keys}>{() => <Table rows={rows} id={(k) => k.user + k.blob} empty={<Empty icon="key" title="No authorized keys" />} columns={[
          { head: 'Key', cell: (k) => <Two a={k.comment || 'No comment'} b={k.type} /> }, { head: 'Account', sort: (k) => k.user, cell: (k) => k.user }, { head: 'Fingerprint', grow: true, cell: (k) => <span className="mono">{k.fingerprint}</span> },
        ]} actions={(k) => [{ label: 'Remove', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Remove this key from ${k.user}?`, body: `${k.comment || k.fingerprint} can no longer sign in. Make sure you have another way in.`, action: 'Remove key', danger: true })) { await api('DELETE', 'security/ssh-keys', { user: k.user, key: k.blob }); toast('Key removed'); await keys.reload(); } } }]} />}</Load>
      </Panel>
      <Load q={q}>{(s: any) => !s.available ? <Empty icon="terminal" title="The SSH configuration could not be read" /> : (
        <div className="cols">
          <Panel title="Hardening"><Table rows={s.findings as any[]} id={(f) => f.label} columns={[{ head: 'Setting', grow: true, cell: (f) => f.label }, { head: 'Value', cell: (f) => <span className="mono">{f.value}</span> }, { head: '', cell: (f) => <Status tone={f.ok ? 'ok' : 'warn'}>{f.ok ? 'OK' : 'Review'}</Status> }]} /></Panel>
          <Panel title="Effective settings"><Facts items={['port', 'maxauthtries', 'permitrootlogin', 'passwordauthentication', 'pubkeyauthentication', 'kbdinteractiveauthentication', 'x11forwarding', 'allowusers', 'allowgroups'].filter((k) => s.settings?.[k]).map((k) => [k, <span className="mono">{String(s.settings[k])}</span>] as [string, ReactNode])} /></Panel>
        </div>
      )}</Load>
    </>
  );
}
function Fail2ban() {
  const q = useApi('security/fail2ban', 20_000);
  return (
    <Load q={q}>{(d: any) => {
      if (!d.available && !d.installed) return <NeedsApp id="fail2ban" name="Fail2Ban" icon="block">Blocks addresses that keep guessing passwords for SSH, the panel and websites.</NeedsApp>;
      if (!d.available) return <Empty icon="block" title="Fail2Ban is not running">{d.error || 'Start it under Services.'}</Empty>;
      const banned = d.jails.flatMap((j: any) => (j.banned_ips ?? []).map((ip: string) => ({ ip, jail: j.name })));
      return (
        <div className="cols">
          <Panel title="Banned addresses" meta={plural(banned.length, 'address', 'addresses')} actions={<Button icon="block" onClick={() => { openDialog((close) => <BanForm jails={d.jails.map((j: any) => j.name)} close={close} done={q.reload} />); }}>Ban address</Button>}>
            <Table rows={banned as any[]} id={(b) => b.jail + b.ip} empty={<Empty icon="check_circle" title="Nobody is banned right now" />} columns={[{ head: 'Address', grow: true, cell: (b) => <span className="mono">{b.ip}</span> }, { head: 'Jail', cell: (b) => b.jail }]} actions={(b) => [{ label: 'Unban', icon: 'undo', onClick: async () => { await POST(`security/fail2ban/${enc(b.jail)}`, { ip: b.ip, ban: false }); toast(`${b.ip} unbanned`); await q.reload(); } }]} />
          </Panel>
          <Panel title="Jails"><Table rows={d.jails as any[]} id={(j) => j.name} columns={[{ head: 'Jail', grow: true, cell: (j) => j.name }, { head: 'Banned', end: true, cell: (j) => j.currently_banned }, { head: 'Bans in total', end: true, cell: (j) => fmtNum(j.total_banned) }, { head: 'Failures now', end: true, cell: (j) => j.currently_failed }, { head: 'Failures in total', end: true, cell: (j) => fmtNum(j.total_failed) }]} /></Panel>
        </div>
      );
    }}</Load>
  );
}
function Logins() {
  const q = useApi('security/ssh-attempts?limit=100');
  const f2b = useApi('security/fail2ban');
  const jails: string[] = (f2b.data?.jails ?? []).map((j: any) => j.name);
  return <Load q={q}>{(a: any) => <div className="cols">
    <Panel title="Successful sign-ins" meta={`${fmtNum(a.total_accepted)} in the log`}><Table rows={a.accepted as any[]} id={(r) => r.ts + r.ip + r.user} limit={30} empty={<Empty title="None in the recent log" />} columns={[{ head: 'Address', cell: (r) => <span className="mono">{r.ip}</span> }, { head: 'User', cell: (r) => r.user || '—' }, { head: 'Method', grow: true, cell: (r) => r.method }, { head: 'Time', cell: (r) => hostTime(r.ts) }]} /></Panel>
    <Panel title="Failed attempts" meta={`${fmtNum(a.total_failed)} in the log`}><Table rows={(a.failed as any[]).map((r, i) => ({ ...r, i }))} id={(r) => r.i} limit={30} empty={<Empty icon="check_circle" title="None in the recent log" />} columns={[{ head: 'Address', cell: (r) => <span className="mono">{r.ip}</span> }, { head: 'User', grow: true, cell: (r) => r.user || '—' }, { head: 'Time', cell: (r) => hostTime(r.ts) }]} actions={(r) => [jails.length > 0 && { label: 'Ban', icon: 'block', onClick: () => { openDialog((close) => <BanForm jails={jails} ip={r.ip} close={close} />); } }]} /></Panel>
  </div>}</Load>;
}
function Web() {
  const q = useApi('security/access?limit=100');
  const c = useApi('security/connections?limit=20', 15_000);
  return (
    <>
      <div className="cols" style={{ '--min': '340px' } as object}>
        <Panel title="Top clients"><Load q={q}>{(a: any) => <Bars format={fmtNum} items={a.top_ips.map((r: any) => ({ key: r.ip, label: <span className="mono">{r.ip}</span>, value: r.requests }))} />}</Load></Panel>
        <Panel title="Top paths"><Load q={q}>{(a: any) => <Bars format={fmtNum} items={a.top_paths.map((r: any) => ({ key: r.path, label: <span className="mono">{r.path}</span>, value: r.requests }))} />}</Load></Panel>
        <Panel title="Open connections" meta={c.data && `${c.data.total} established`}><Load q={c}>{(d: any) => <Bars empty="No open connections." items={(d.top_remote ?? []).slice(0, 10).map((r: any) => ({ key: r.addr, label: <span className="mono">{r.addr}</span>, value: r.connections }))} />}</Load></Panel>
      </div>
      <Panel title="Recent requests" meta={q.data && `${fmtNum(q.data.denied)} of ${fmtNum(q.data.total_requests)} refused or failed`}><Load q={q}>{(a: any) => <Table rows={(a.recent as any[]).map((r, i) => ({ ...r, i }))} id={(r) => r.i} columns={[{ head: 'Request', grow: true, cell: (r) => <span className="mono">{r.request}</span> }, { head: 'Status', cell: (r) => <Tag tone={r.status >= 500 ? 'bad' : r.status >= 400 ? 'warn' : 'ok'}>{r.status}</Tag> }, { head: 'Address', cell: (r) => <span className="mono">{r.ip}</span> }, { head: 'Log', cell: (r) => r.log }]} />}</Load></Panel>
    </>
  );
}
function Blocked() {
  const q = useApi('security/firewall-events?limit=100');
  return <Panel title="Firewall events" meta={q.data && `${fmtNum(q.data.total)} in the recent log`}><Load q={q}>{(e: any) => <Table rows={(e.events as any[]).map((r, i) => ({ ...r, i }))} id={(r) => r.i} empty={<Empty icon="shield" title="No events in the log" />} columns={[{ head: 'Source', cell: (r) => <span className="mono">{r.src || '—'}</span> }, { head: 'Event', cell: (r) => <Tag tone={r.kind === 'allow' ? 'ok' : 'bad'}>{r.kind}</Tag> }, { head: 'Port', cell: (r) => <span className="mono">{r.proto}{r.dport && ` ${r.dport}`}</span> }, { head: 'Destination', grow: true, cell: (r) => <span className="mono">{r.dst}</span> }, { head: 'Time', cell: (r) => hostTime(r.ts) }]} />}</Load></Panel>;
}
function Users() {
  const q = useApi('security/accounts');
  return <Panel title="Login accounts" meta="Users of this server that have a shell"><Load q={q}>{(a: any) => <Table rows={a.accounts as any[]} id={(u) => u.username} columns={[{ head: 'Account', cell: (u) => <span className="name"><Icon name={u.root ? 'admin_panel_settings' : 'person'} />{u.username}</span> }, { head: 'UID', end: true, cell: (u) => u.uid }, { head: 'Home', grow: true, cell: (u) => <span className="mono">{u.home}</span> }, { head: 'Shell', cell: (u) => <span className="mono">{u.shell}</span> }]} />}</Load></Panel>;
}
const TABS = { overview: ['Overview', Overview], cve: ['Vulnerabilities', Vulnerabilities], ssh: ['SSH', Ssh], fail2ban: ['Fail2Ban', Fail2ban], logins: ['Sign-ins', Logins], ports: ['Ports', Ports], web: ['Web requests', Web], blocked: ['Firewall log', Blocked], users: ['Server users', Users] } as const;
export default function Security() {
  const [tab, setTab] = useQueryState<keyof typeof TABS>('tab', 'overview');
  const View = (TABS[tab] ?? TABS.overview)[1];
  return <><Tabs value={tab} onChange={setTab} items={(Object.keys(TABS) as (keyof typeof TABS)[]).map((id) => ({ id, label: TABS[id][0] }))} /><View /></>;
}
