import { DEL, POST, PUT, useApi } from '../api';
import { plural } from '../format';
import { useQueryState } from '../router';
import { Banner, Button, confirm, Empty, Facts, FormDialog, FormGrid, Load, openDialog, Panel, Search, Select, SettingRow, Status, Switch, Table, Tabs, Tag, TextArea, TextField, toast, useForm } from '../ui';
import { startJob } from '../ui/shared';
import WebsiteProtection from './website-protection';

interface Rule { number: number; to: string; action: string; from: string; comment: string; log: boolean }
interface State { available: boolean; active: boolean; rules: Rule[]; incoming: string; outgoing: string; logging: string; essentials: { port: number; label: string; open: boolean }[]; docker_ports: number[]; added: string[] }
type Reload = () => Promise<void>;

const SERVICES: [string, string][] = [
  ['', 'Custom'], ['22/tcp', 'SSH (22)'], ['80,443/tcp', 'Websites (80, 443)'], ['443/udp', 'HTTP/3 (443 UDP)'], ['21,30000:50000/tcp', 'FTP (21, 30000–50000)'],
  ['25,465,587/tcp', 'Mail, sending (25, 465, 587)'], ['143,993/tcp', 'Mail, IMAP (143, 993)'], ['53/', 'DNS (53)'], ['51820/udp', 'WireGuard (51820 UDP)'], ['1194/udp', 'OpenVPN (1194 UDP)'],
  ['3306/tcp', 'MySQL (3306)'], ['5432/tcp', 'PostgreSQL (5432)'], ['6379/tcp', 'Redis (6379)'],
];
const DATABASES = ['3306', '5432', '6379', '27017', '11211', '9200'];
const ACTIONS: [string, string][] = [['allow', 'Allow'], ['deny', 'Deny (no answer)'], ['reject', 'Reject (with an answer)'], ['limit', 'Limit (6 connections in 30 s)']];

function NewRule({ close, done }: { close: () => void; done: Reload }) {
  const f = useForm({ port: '', protocol: 'tcp', action: 'allow', direction: 'in', from: '', to: '', interface: '', comment: '', log: false });
  const service = `${f.v.port}/${f.v.protocol}`;
  const out = f.v.direction === 'out';
  const exposed = f.v.action === 'allow' && !out && !f.v.from.trim() && f.v.port.split(',').some((p) => DATABASES.includes(p.trim()));
  return (
    <FormDialog title="New firewall rule" submit="Add rule" close={close} onSubmit={async () => {
      await POST('firewall/rules', { ...f.v, port: f.v.port.replace(/\s/g, ''), from: f.v.from.trim(), to: f.v.to.trim(), interface: f.v.interface.trim(), comment: f.v.comment.trim() });
      toast('Rule added');
      void done();
    }}>
      <FormGrid>
        <Select label="Service" value={SERVICES.some(([p]) => p === service) ? service : ''} onChange={(v) => { const [port, protocol] = v.split('/'); if (port) f.set({ port, protocol }); }} options={SERVICES} />
        <TextField label="Port, range or list" mono placeholder="8080, 6000:6100 or 80,443" hint="Empty means every port." {...f.bind('port')} />
        <Select label="Protocol" {...f.bind('protocol')} options={[['tcp', 'TCP'], ['udp', 'UDP'], ['', 'TCP and UDP']]} />
        <Select label="Action" {...f.bind('action')} options={ACTIONS} />
        <Select label="Direction" {...f.bind('direction')} options={[['in', 'Incoming'], ['out', 'Outgoing']]} />
        <TextField label={out ? 'To address' : 'From address'} mono placeholder="Anywhere" hint="An address or network, for example 203.0.113.0/24." {...f.bind(out ? 'to' : 'from')} />
        <TextField label="Network interface (optional)" mono placeholder="eth0" {...f.bind('interface')} />
        <TextField label="Note (optional)" maxLength={80} {...f.bind('comment')} />
      </FormGrid>
      <Switch label="Write matching connections to the firewall log" {...f.check('log')} />
      {(f.v.action === 'deny' || f.v.action === 'reject') && <p className="muted small">Goes to the top of the list, because the first matching rule decides.</p>}
      {exposed && <Banner tone="warn">This opens a database to the whole internet. Enter the address that needs it.</Banner>}
    </FormDialog>
  );
}
function Block({ close, done }: { close: () => void; done: Reload }) {
  const f = useForm({ list: '', comment: '' });
  const list = f.v.list.split(/[\s,;]+/).filter(Boolean);
  return (
    <FormDialog title="Block addresses" submit={list.length > 1 ? `Block ${list.length} addresses` : 'Block'} danger disabled={!list.length} close={close} onSubmit={async () => {
      const r = await POST('firewall/block', { addresses: list, comment: f.v.comment.trim() });
      toast(`${plural(r.blocked, 'address', 'addresses')} blocked`);
      void done();
    }}>
      <TextArea label="Addresses or networks" mono rows={5} required placeholder={'203.0.113.7\n198.51.100.0/24'} hint="Up to 100, one per line. They can no longer reach any port." {...f.bind('list')} />
      <TextField label="Note (optional)" maxLength={80} {...f.bind('comment')} />
    </FormDialog>
  );
}
function Policy({ d, close, done }: { d: State; close: () => void; done: Reload }) {
  const f = useForm({ incoming: d.incoming || 'deny', outgoing: d.outgoing || 'allow', logging: d.logging || 'low' });
  return (
    <FormDialog title="Default behaviour" submit="Save" close={close} onSubmit={async () => {
      const r = await PUT('firewall/policy', f.v);
      toast(r.opened.length ? `Saved. Opened first: ${r.opened.join(', ')}` : 'Saved');
      void done();
    }}>
      <FormGrid>
        <Select label="Incoming, without a rule" {...f.bind('incoming')} options={[['deny', 'Deny (recommended)'], ['reject', 'Reject'], ['allow', 'Allow']]} />
        <Select label="Outgoing, without a rule" {...f.bind('outgoing')} options={[['allow', 'Allow (recommended)'], ['deny', 'Deny'], ['reject', 'Reject']]} />
        <Select label="Log" {...f.bind('logging')} options={[['off', 'Off'], ['low', 'Low: blocked connections'], ['medium', 'Medium: also new connections'], ['high', 'High: every packet, limited'], ['full', 'Full']]} />
      </FormGrid>
      {f.v.incoming === 'allow' && <Banner tone="bad">Every port without a rule becomes reachable from the internet.</Banner>}
      {f.v.outgoing !== 'allow' && <Banner tone="warn">Updates, certificates, DNS and mail stop working until outgoing rules allow them.</Banner>}
    </FormDialog>
  );
}
function Rules() {
  const q = useApi<State>('firewall');
  const [find, setFind] = useQueryState('q', '');
  const missing = (d: State) => d.essentials.filter((e) => !e.open);
  const toggle = async (d: State, enabled: boolean) => {
    const add = missing(d).map((e) => `${e.label} (${e.port})`).join(', ');
    if (!(await confirm(enabled
      ? { title: 'Turn on the firewall?', body: `Only ports with an allow rule stay reachable.${add ? ` These are opened first, so you keep access: ${add}.` : ''}`, action: 'Turn on' }
      : { title: 'Turn off the firewall?', body: 'All port filtering stops.', action: 'Turn off', danger: true }))) return;
    await POST('firewall/toggle', { enabled });
    await q.reload();
  };
  return (
    <Load q={q}>{(d) => !d.available ? <Panel><Empty icon="shield" title="UFW is not installed" action={<Button kind="tonal" onClick={() => startJob(POST('shield/install/ufw'), () => void q.reload())}>Install UFW</Button>}>The firewall that this page manages. Installing does not turn it on.</Empty></Panel> : (
      <>
        {!d.active && <Banner tone="bad">The firewall is off. Every listening port is reachable from the internet.</Banner>}
        {d.active && missing(d).length > 0 && <Banner tone="warn">In use but not open to everyone: {missing(d).map((e) => `${e.label} (${e.port})`).join(', ')}.</Banner>}
        {d.docker_ports.length > 0 && <Banner tone="warn">Docker opens these ports past the firewall, so rules here do not close them: {d.docker_ports.join(', ')}. To keep one private, publish it as 127.0.0.1:{d.docker_ports[0]}:… in its Compose file.</Banner>}
        <Panel title="Firewall" actions={<><Switch label={d.active ? 'On' : 'Off'} checked={d.active} onChange={(on) => toggle(d, on)} /><Button icon="tune" onClick={() => { openDialog((close) => <Policy d={d} close={close} done={q.reload} />); }}>Defaults</Button></>}>
          <Facts items={[
            ['Incoming, without a rule', <Status tone={d.incoming === 'allow' ? 'bad' : 'ok'}>{d.incoming === 'allow' ? 'Allowed' : d.incoming === 'reject' ? 'Rejected' : 'Denied'}</Status>],
            ['Outgoing, without a rule', d.outgoing === 'allow' ? 'Allowed' : d.outgoing === 'reject' ? 'Rejected' : 'Denied'], ['Log', <a href="#/security?tab=blocked">{d.logging || 'off'}</a>],
          ]} />
        </Panel>
        <Panel title="Rules" meta={plural(d.active ? d.rules.length : d.added.length, 'rule')} actions={<>
          {d.active && <Search value={find} onChange={setFind} />}
          <Button icon="block" onClick={() => { openDialog((close) => <Block close={close} done={q.reload} />); }}>Block</Button>
          <Button icon="add" kind="filled" onClick={() => { openDialog((close) => <NewRule close={close} done={q.reload} />); }}>New rule</Button>
        </>}>
          {!d.active ? (d.added.length ? <ul className="blocked">{d.added.map((l, i) => <li key={i}><span className="mono break">{l}</span></li>)}</ul> : <Empty icon="shield" title="No rules yet">Rules can be managed one by one once the firewall is on.</Empty>) : (
            <Table rows={d.rules} id={(r) => r.number} filter={[find, (r) => `${r.to} ${r.from} ${r.comment} ${r.action}`]} empty={<Empty icon="shield" title="No rules" />} columns={[
              { head: 'Port', sort: (r) => r.to, cell: (r) => <span className="mono">{r.to}</span> },
              { head: 'Action', sort: (r) => r.action, cell: (r) => <span className="row"><Tag tone={/ALLOW/.test(r.action) ? 'ok' : /LIMIT/.test(r.action) ? 'info' : 'bad'}>{r.action.toLowerCase()}</Tag>{r.log && <Tag>log</Tag>}</span> },
              { head: 'From', sort: (r) => r.from, cell: (r) => <span className="mono">{r.from}</span> },
              { head: 'Note', grow: true, cell: (r) => r.comment },
              { head: '#', end: true, sort: (r) => r.number, wideOnly: true, cell: (r) => r.number },
            ]} actions={(r) => [{ label: 'Delete', icon: 'delete', danger: true, onClick: async () => {
              const keep = d.essentials.find((e) => /^(ALLOW|LIMIT)/.test(r.action) && r.to.split(/[/ ]/)[0]!.split(',').includes(String(e.port)));
              if (await confirm({ title: 'Delete this rule?', body: `${r.action} ${r.to} from ${r.from}.${keep ? ` ${keep.label} uses this port, so you may lose access.` : ''}`, action: 'Delete', danger: true })) { await DEL(`firewall/rules/${r.number}`, { to: r.to, action: r.action, from: r.from }); toast('Rule deleted'); await q.reload(); }
            } }]} />
          )}
        </Panel>
      </>
    )}</Load>
  );
}

// ---------------- attack protection ----------------

interface Shield { ssh: boolean; panel: boolean; web: boolean; wordpress: boolean; waf: boolean; repeat: boolean; max_failures: number; window_minutes: number; ban_minutes: number; longer: boolean; allow: string[]; requests_per_second: number; burst: number; connections: number; real_ip: boolean; kernel: boolean }
interface Guard { settings: Shield; fail2ban: { installed: boolean; running: boolean; error?: string }; ssh_elsewhere: boolean; jails: { name: string; currently_banned: number; total_banned: number }[] | null; websites: boolean; nginx: boolean }

const time = (m: number) => (m % 1440 === 0 ? `${m / 1440} d` : m % 60 === 0 ? `${m / 60} h` : `${m} min`);

function Bans({ s, close, save }: { s: Shield; close: () => void; save: (p: Partial<Shield>) => Promise<void> }) {
  const f = useForm({ max_failures: s.max_failures, window_minutes: s.window_minutes, ban_minutes: s.ban_minutes, longer: s.longer });
  const num = (k: 'max_failures' | 'window_minutes' | 'ban_minutes', min: number, max: number) => ({ type: 'number', inputMode: 'numeric' as const, required: true, min, max, ...f.bind(k) });
  return (
    <FormDialog title="When to ban" submit="Save" close={close} onSubmit={() => save({ max_failures: Number(f.v.max_failures), window_minutes: Number(f.v.window_minutes), ban_minutes: Number(f.v.ban_minutes), longer: f.v.longer })}>
      <FormGrid>
        <TextField label="Failures allowed" {...num('max_failures', 1, 100)} />
        <TextField label="Counted over (minutes)" {...num('window_minutes', 1, 10080)} />
        <TextField label="Ban for (minutes)" {...num('ban_minutes', 1, 525600)} />
      </FormGrid>
      <Switch label="Ban repeat offenders longer each time" {...f.check('longer')} />
    </FormDialog>
  );
}
function Allow({ s, close, save }: { s: Shield; close: () => void; save: (p: Partial<Shield>) => Promise<void> }) {
  const f = useForm({ list: s.allow.join('\n') });
  return (
    <FormDialog title="Trusted addresses" submit="Save" close={close} onSubmit={() => save({ allow: f.v.list.split(/[\s,;]+/).filter(Boolean) })}>
      <TextArea label="Never banned or limited" mono rows={5} placeholder={'203.0.113.7\n198.51.100.0/24'} hint="Your office or home address, monitoring, an API partner. Private networks are always trusted." {...f.bind('list')} />
    </FormDialog>
  );
}
function Limits({ s, close, save }: { s: Shield; close: () => void; save: (p: Partial<Shield>) => Promise<void> }) {
  const f = useForm({ on: s.requests_per_second > 0 || s.connections > 0, rate: s.requests_per_second || 20, burst: s.burst, connections: s.connections || 100 });
  return (
    <FormDialog title="Limits per visitor" submit="Save" close={close} onSubmit={() => save(f.v.on ? { requests_per_second: Number(f.v.rate), burst: Number(f.v.burst), connections: Number(f.v.connections) } : { requests_per_second: 0, connections: 0 })}>
      <Switch label="Limit how much one address may ask for" {...f.check('on')} />
      {f.v.on && <><FormGrid>
        <TextField label="Requests per second" type="number" min={0} max={10000} hint="0 turns this one off." {...f.bind('rate')} />
        <TextField label="Extra requests at once" type="number" min={1} max={100000} hint="A page loads many files together." {...f.bind('burst')} />
        <TextField label="Open connections" type="number" min={0} max={10000} hint="0 turns this one off." {...f.bind('connections')} />
      </FormGrid><p className="muted small">Applies to every website. Whoever is over the limit gets “429 Too Many Requests”. Offices often share one address, so do not go too low.</p></>}
    </FormDialog>
  );
}
function Protection() {
  const q = useApi<Guard>('shield');
  return (
    <Load q={q}>{(d) => {
      const s = d.settings;
      const save = async (p: Partial<Shield>) => { await PUT('shield', { ...s, ...p }); toast('Saved'); await q.reload(); };
      const jail = (name: string) => d.jails?.find((j) => j.name === name);
      const bans = (name: string) => { const j = jail(name); return j ? ` ${j.currently_banned} banned now, ${j.total_banned} in total.` : ''; };
      const row = (k: 'ssh' | 'panel' | 'web' | 'wordpress' | 'waf' | 'repeat', name: string, title: string, hint: string, off?: string) => (
        <SettingRow title={title} hint={off ?? hint + (s[k] ? bans(name) : '')}><Switch hideLabel label={title} checked={s[k] || (k === 'ssh' && d.ssh_elsewhere)} disabled={!!off && !s[k]} onChange={(on) => save({ [k]: on })} /></SettingRow>
      );
      const web = d.websites ? undefined : 'Needs a website with an access log.';
      return (
        <>
          <Panel title="Ban attackers" meta={d.fail2ban.installed ? <Status tone={d.fail2ban.running ? 'ok' : 'warn'}>{d.fail2ban.running ? 'Fail2Ban is running' : 'Fail2Ban is not running'}</Status> : undefined} actions={d.fail2ban.installed && <a className="btn text" href="#/security?tab=fail2ban"><span>Banned addresses</span></a>}>
            {!d.fail2ban.installed ? <Empty icon="shield" title="Fail2Ban is not installed" action={<Button kind="tonal" onClick={() => startJob(POST('shield/install/fail2ban'), () => void q.reload())}>Install Fail2Ban</Button>}>It reads the logs and closes the server to addresses that keep failing.</Empty> : <>
              {row('ssh', 'sshd', 'SSH', 'Repeated wrong passwords and keys.', d.ssh_elsewhere ? `Already guarded by a jail of this server.${bans('sshd')}` : undefined)}
              {row('panel', 'rspanel-panel', 'This panel', 'Repeated failed sign-ins, also to sub account panels. Closes every port, not only the panel.')}
              {row('web', 'rspanel-web', 'Website scanners', 'Asking for .env, .git, backups of wp-config.php and similar files.', web)}
              {row('wordpress', 'rspanel-wordpress', 'WordPress sign-ins', 'Password guessing on wp-login.php and refused xmlrpc.php calls. Allows twice as many failures.', web)}
              {row('waf', 'rspanel-waf', 'Website attacks', 'Whoever keeps being refused by the website protection for attacks, scans or your own rules. Crawlers are only turned away.', d.nginx ? undefined : 'Needs Nginx.')}
              {row('repeat', 'rspanel-repeat', 'Repeat offenders', 'Banned three times in a day by any jail: out for a week.')}
              <SettingRow title="When to ban" hint={`After ${plural(s.max_failures, 'failure')} in ${time(s.window_minutes)}, for ${time(s.ban_minutes)}${s.longer ? ', longer each time' : ''}.`}><Button onClick={() => { openDialog((close) => <Bans s={s} close={close} save={save} />); }}>Change</Button></SettingRow>
              <SettingRow title="Trusted addresses" hint={s.allow.length ? <span className="mono break">{s.allow.join(', ')}</span> : 'None. Private networks and Cloudflare are never banned.'}><Button onClick={() => { openDialog((close) => <Allow s={s} close={close} save={save} />); }}>Change</Button></SettingRow>
            </>}
          </Panel>
          <Panel title="Withstand floods">
            <SettingRow title="Limits per visitor" hint={!d.nginx ? 'Needs Nginx.' : s.requests_per_second || s.connections ? [s.requests_per_second > 0 && `${s.requests_per_second} requests a second, ${s.burst} extra at once`, s.connections > 0 && `${plural(s.connections, 'connection')}`].filter(Boolean).join('. ') : 'Off. One address may open as many connections as it likes.'}><Button disabled={!d.nginx} onClick={() => { openDialog((close) => <Limits s={s} close={close} save={save} />); }}>Change</Button></SettingRow>
            <SettingRow title="Real addresses behind Cloudflare" hint="Logs, limits and bans see the visitor instead of Cloudflare. Only believed when the request comes from Cloudflare."><Switch hideLabel label="Real addresses behind Cloudflare" checked={s.real_ip} disabled={!d.nginx} onChange={(real_ip) => save({ real_ip })} /></SettingRow>
            <SettingRow title="Network settings of the kernel" hint="SYN cookies and a longer queue against connection floods; no redirects or source routes from other machines. Turning it off restores the previous values."><Switch hideLabel label="Network settings of the kernel" checked={s.kernel} onChange={(kernel) => save({ kernel })} /></SettingRow>
            <p className="panel-pad muted small">A flood that fills the whole connection has to be stopped before it reaches the server, by your provider or a service such as Cloudflare.</p>
          </Panel>
        </>
      );
    }}</Load>
  );
}
export default function Firewall() {
  const [tab, setTab] = useQueryState<'rules' | 'websites' | 'protection'>('tab', 'rules');
  return <><Tabs value={tab} onChange={setTab} items={[{ id: 'rules', label: 'Rules' }, { id: 'websites', label: 'Website protection' }, { id: 'protection', label: 'Attack protection' }]} />{tab === 'websites' ? <WebsiteProtection /> : tab === 'protection' ? <Protection /> : <Rules />}</>;
}
