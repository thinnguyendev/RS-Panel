import type { ReactNode } from 'react';
import { DEL, enc, GET, POST, PUT, useApi } from '../api';
import { fmtClock, fmtNum, fmtShort, fmtTime, plural } from '../format';
import { go, useQueryState, useRoute } from '../router';
import { Banner, Button, confirm, Empty, Facts, FormDialog, FormGrid, Load, MenuButton, openDialog, Panel, Search, Segmented, Select, SettingRow, Stats, Status, Switch, Table, Tabs, Tag, TextArea, TextField, toast, Two, useForm } from '../ui';
import { Spark, TimeChart } from '../ui/chart';

type Mode = 'off' | 'watch' | 'block';
type RuleName = 'probe' | 'inject' | 'scanner' | 'ai' | 'ai_search' | 'seo' | 'library' | 'empty';
type Rules = Record<RuleName, boolean>;
interface Lists { agents: string[]; paths: string[]; skip: string[] }
type SpikeKind = 'ignore' | 'notify' | 'check' | 'close';
interface Flood { ban: boolean; per_minute: number; ban_minutes: number; spike: SpikeKind; factor: number; floor: number; hold_minutes: number }
type Defaults = Rules & Lists & { new_sites: Mode; flood: Flood };
type Site = Lists & { mode: Mode; rules: Rules | null; flood: Flood | null };
interface Guard { kind: SpikeKind; since: number; until: number; manual: boolean; count: number }
interface Live { now: number; usual: number | null; limit: number | null; hour: number[]; guard: Guard | null; banned: number }
interface Hit { time: string; rule: string; mode: Mode; address: string; site: string; method: string; uri: string; agent: string }
interface Log { blocked: number; seen: number; rules: Record<string, number>; sites: Record<string, number>; addresses: { address: string; count: number }[]; recent: Hit[] }
interface Ban { site: string; address: string; since: number; until: number; count: number; agent: string; path: string }
interface Event { time: number; site: string; kind: 'ban' | 'watch' | 'spike' | 'end'; text: string }
interface SiteRow { name: string; mode: Mode; state: string; own: boolean; counted: boolean; live: Live | null }
interface Overview { settings: Defaults; sites: SiteRow[]; nginx: boolean; real_ip: boolean; log: Log; log_cut: boolean; bans: Ban[]; events: Event[] }
interface Detail {
  name: string; state: string; site: Site; defaults: Defaults; counted: boolean; real_ip: boolean; log: Log; log_cut: boolean; bans: Ban[]; events: Event[];
  traffic: Live & { day: { ts: number; answered: number; refused: number }[]; top: { address: string; count: number; minute: number | null; agent: string; path: string }[] };
}

const MODES: { id: Mode; label: string }[] = [{ id: 'off', label: 'Off' }, { id: 'watch', label: 'Watch' }, { id: 'block', label: 'Block' }];
const RULES: [RuleName, string, string][] = [
  ['probe', 'Secret files and known holes', 'Requests for .env, .git, keys, database dumps, copies of configuration files, web shells and pages of vulnerable software.'],
  ['inject', 'Attacks in the address', 'SQL injection, scripts, ../ paths, remote commands and Log4Shell, also when encoded. Form contents are not read.'],
  ['scanner', 'Attack tools and scanners', 'sqlmap, Nikto, Nuclei, WPScan, Censys, Shodan and others.'],
  ['ai', 'AI training crawlers', 'GPTBot, ClaudeBot, CCBot, Bytespider, Amazonbot, Meta and others.'],
  ['seo', 'SEO crawlers', 'Ahrefs, Semrush, SE Ranking, Majestic, DotBot and others. Google and Bing are never on this list.'],
  ['ai_search', 'AI search and assistants', 'ChatGPT, Claude and Perplexity opening a page for a person. Refusing them hides the website from their answers.'],
  ['library', 'Scripts and headless browsers', 'curl, wget, Python, Go, Java, Scrapy, headless Chrome. Can break APIs, webhooks and monitoring.'],
  ['empty', 'No User-Agent', 'Requests that do not say what they are. Can break simple scripts and webhooks.'],
];
const NAMES: Record<string, string> = { custom: 'Your list', probe: 'Secret file', inject: 'Attack', scanner: 'Scanner', ai: 'AI crawler', aisearch: 'AI assistant', seo: 'SEO crawler', library: 'Script', empty: 'No User-Agent' };
const SPIKE: Record<SpikeKind, string> = { ignore: 'Nothing', notify: 'Send an alert', check: 'Check every new browser', close: 'Close the website for a while' };

const lines = (s: string) => s.split('\n').map((l) => l.trim()).filter(Boolean);
const time = (m: number) => (m % 1440 === 0 ? plural(m / 1440, 'day') : m % 60 === 0 ? plural(m / 60, 'hour') : plural(m, 'minute'));
const fail = (e: Error) => toast(e.message, 'error');
const link = (name: string) => `#/waf/${encodeURIComponent(name)}`;

// ---------------- settings, for all websites or one ----------------

function RuleRows({ rules, log, disabled, save }: { rules: Rules; log: Log; disabled?: boolean; save: (p: Partial<Rules>) => Promise<unknown> }) {
  return <>{RULES.map(([k, title, hint]) => {
    const n = log.rules[k === 'ai_search' ? 'aisearch' : k] ?? 0;
    return <SettingRow key={k} title={title} hint={<>{hint}{n > 0 && ` ${plural(n, 'match', 'matches')} in 24 hours.`}</>}><Switch hideLabel label={title} checked={rules[k]} disabled={disabled} onChange={(v) => save({ [k]: v })} /></SettingRow>;
  })}</>;
}

function EditLists({ l, name, close, save }: { l: Lists; name?: string; close: () => void; save: (p: Lists) => Promise<unknown> }) {
  const f = useForm({ agents: l.agents.join('\n'), paths: l.paths.join('\n'), skip: l.skip.join('\n') });
  return (
    <FormDialog title={name ? `Own lists of ${name}` : 'Lists for every website'} submit="Save" close={close} onSubmit={() => save({ agents: lines(f.v.agents), paths: lines(f.v.paths), skip: lines(f.v.skip) })}>
      <TextArea label="Refuse these crawlers" mono rows={3} placeholder="BadBot" hint="A part of the User-Agent, one per line." {...f.bind('agents')} />
      <TextArea label="Refuse these paths" mono rows={4} placeholder={'/old-admin/*\n~^/[A-Z][^/]*-[0-9]{5,7}$'} hint={<>* stands for anything. A line that starts with ~ is a regular expression.{!name && ' Put a domain in front of a path to mean one website.'}</>} {...f.bind('paths')} />
      <TextArea label="Never check these paths" mono rows={3} placeholder="/api/*" hint="For webhooks and anything that is refused by mistake. Bans and the browser check do not apply there either." {...f.bind('skip')} />
    </FormDialog>
  );
}
function ListsRow({ l, name, save }: { l: Lists; name?: string; save: (p: Lists) => Promise<unknown> }) {
  const has = [l.agents.length > 0 && plural(l.agents.length, 'crawler'), l.paths.length > 0 && plural(l.paths.length, 'path'), l.skip.length > 0 && plural(l.skip.length, 'exception')].filter(Boolean).join(', ');
  return <SettingRow title={name ? 'Own lists' : 'Your own lists'} hint={has || 'More crawlers and paths to refuse, and paths that are never checked.'}><Button onClick={() => { openDialog((close) => <EditLists l={l} name={name} close={close} save={save} />); }}>Change</Button></SettingRow>;
}

function EditFlood({ v, name, close, save }: { v: Flood; name?: string; close: () => void; save: (f: Flood) => Promise<unknown> }) {
  const f = useForm({ ban: v.ban, per_minute: String(v.per_minute), ban_minutes: String(v.ban_minutes), spike: v.spike, factor: String(v.factor), floor: String(v.floor), hold_minutes: String(v.hold_minutes) });
  const num = (k: 'per_minute' | 'ban_minutes' | 'factor' | 'floor' | 'hold_minutes', min: number, max: number) => ({ type: 'number', inputMode: 'numeric' as const, min, max, required: true, ...f.bind(k) });
  return (
    <FormDialog title={name ? `High traffic on ${name}` : 'High traffic'} submit="Save" close={close} onSubmit={() => save({ ban: f.v.ban, spike: f.v.spike, per_minute: +f.v.per_minute, ban_minutes: +f.v.ban_minutes, factor: +f.v.factor, floor: +f.v.floor, hold_minutes: +f.v.hold_minutes })}>
      <Switch label="Ban addresses that ask for too much" {...f.check('ban')} />
      {f.v.ban && <FormGrid>
        <TextField label="Pages a minute" hint="Images, styles and scripts do not count. People rarely pass 30." {...num('per_minute', 20, 100000)} />
        <TextField label="Ban for minutes" hint="Twice as long each further time within a day." {...num('ban_minutes', 1, 10080)} />
      </FormGrid>}
      <Select label="When the whole website gets far more than usual" value={f.v.spike} onChange={(s) => f.set({ spike: s as SpikeKind })} options={Object.entries(SPIKE)} />
      {f.v.spike !== 'ignore' && <FormGrid>
        <TextField label="Times the usual" hint="Compared with the busiest normal minutes of the last day." {...num('factor', 2, 100)} />
        <TextField label="But never below, a minute" hint="So a quiet website does not react to a handful of visitors." {...num('floor', 60, 1000000)} />
        <TextField label="End after quiet minutes" {...num('hold_minutes', 1, 1440)} />
      </FormGrid>}
      {f.v.spike === 'check' && <Banner tone="info">Browsers pass by themselves within a second. Apps, webhooks and payment callbacks cannot: add their paths to “Never check these paths”.</Banner>}
      {f.v.spike === 'close' && <Banner tone="warn">Real visitors are turned away as well. Choose this only for websites that may be away while the server is under pressure.</Banner>}
    </FormDialog>
  );
}
function FloodRows({ v, name, disabled, save }: { v: Flood; name?: string; disabled?: boolean; save: (f: Flood) => Promise<unknown> }) {
  const edit = () => { openDialog((close) => <EditFlood v={v} name={name} close={close} save={save} />); };
  return (
    <>
      <SettingRow title="Ban addresses that ask for too much" hint={`More than ${fmtNum(v.per_minute)} pages in a minute: out for ${time(v.ban_minutes)}, longer each time. Search engines that prove who they are, trusted addresses and Cloudflare are never banned.`}><Switch hideLabel label="Ban addresses that ask for too much" checked={v.ban} disabled={disabled} onChange={(ban) => save({ ...v, ban })} /></SettingRow>
      <SettingRow title="When the whole website gets far more than usual" hint={v.spike === 'ignore' ? 'Nothing happens.' : `${SPIKE[v.spike]} at ${v.factor} times the usual traffic, from ${fmtNum(v.floor)} pages a minute.`}><Button disabled={disabled} onClick={edit}>Change limits</Button></SettingRow>
    </>
  );
}

// ---------------- lists of what happened ----------------

/** The path as the rules see it: decoded, without the query. */
function pathOf(h: Hit): string | null {
  try {
    const p = decodeURIComponent(h.uri.split('?')[0]!);
    return p.startsWith('/') && !/["'\\${}`…*]|\/\.{1,2}(\/|$)|\/\//.test(p) ? p : null;
  } catch { return null; }
}
async function skipPath(site: string, path: string, done: () => Promise<unknown>) {
  if (!await confirm({ title: 'Stop checking this path?', body: `${site}${path} is answered from now on, whoever asks.`, action: 'Stop checking' })) return;
  const now = (await GET<Detail>(`waf/sites/${enc(site)}`)).site;
  await PUT(`waf/sites/${enc(site)}`, { ...now, skip: [...now.skip, path] });
  toast('Saved');
  await done();
}
async function blockEverywhere(address: string) {
  if (!await confirm({ title: `Block ${address} on the whole server?`, body: 'It can no longer reach any port of this server, until you delete the firewall rule.', action: 'Block', danger: true })) return;
  await POST('firewall/block', { addresses: [address], comment: 'WAF' });
  toast('Address blocked');
}
function BanDialog({ site, address = '', close, done }: { site: string; address?: string; close: () => void; done: () => Promise<unknown> }) {
  const f = useForm({ address, minutes: '60' });
  return (
    <FormDialog title={`Ban on ${site}`} submit="Ban" danger close={close} onSubmit={async () => { await POST('waf/bans', { site, address: f.v.address.trim(), minutes: Number(f.v.minutes) }); toast('Address banned'); void done(); }}>
      <TextField label="Address" mono required placeholder="203.0.113.7" {...f.bind('address')} />
      <Select label="For" {...f.bind('minutes')} options={[['15', '15 minutes'], ['60', '1 hour'], ['1440', '1 day'], ['10080', '1 week'], ['43200', '30 days']]} />
    </FormDialog>
  );
}
const ban = (site: string, address: string | undefined, done: () => Promise<unknown>) => { openDialog((close) => <BanDialog site={site} address={address} close={close} done={done} />); };

function Matches({ log, cut, one, blocking, reload }: { log: Log; cut: boolean; one?: boolean; blocking: (site: string) => boolean; reload: () => Promise<unknown> }) {
  const [find, setFind] = useQueryState('q', '');
  return (
    <Panel title="Refused and watched requests" meta={cut ? 'Part of the last 24 hours' : 'Last 24 hours'} actions={log.recent.length > 0 && <Search value={find} onChange={setFind} />}>
      <Table rows={log.recent.map((h, i) => ({ ...h, i }))} id={(h) => h.i} filter={[find, (h) => `${h.address} ${h.site} ${h.uri} ${h.agent} ${NAMES[h.rule] ?? h.rule}`]} empty={<Empty icon="verified_user" title="Nothing matched">No request has matched a rule in the last 24 hours.</Empty>} columns={[
        { head: 'Time', cell: (h) => <span className="nowrap" title={fmtTime(h.time)}>{fmtShort(h.time)}</span> },
        { head: 'Reason', cell: (h) => <span className="row"><Tag tone={['probe', 'inject', 'scanner'].includes(h.rule) ? 'bad' : 'warn'}>{NAMES[h.rule] ?? h.rule}</Tag>{h.mode === 'watch' && <Tag>watched</Tag>}</span> },
        { head: 'Request', grow: true, cell: (h) => <div><div className="mono break">{h.method} {!one && h.site}{h.uri}</div><div className="muted small break">{h.agent || 'No User-Agent'}</div></div> },
        { head: 'Address', cell: (h) => <span className="mono">{h.address}</span> },
      ]} actions={(h) => {
        const path = pathOf(h);
        return [
          path !== null && { label: 'Never check this path', icon: 'check', onClick: () => skipPath(h.site, path, reload) },
          blocking(h.site) && { label: 'Ban on this website', icon: 'block', onClick: () => ban(h.site, h.address, reload) },
          { label: 'Block on the whole server', icon: 'shield', danger: true, onClick: () => blockEverywhere(h.address) },
        ];
      }} />
    </Panel>
  );
}
function Bans({ bans, one, add, reload }: { bans: Ban[]; one?: boolean; add?: ReactNode; reload: () => Promise<unknown> }) {
  return (
    <Panel title="Banned addresses" meta={plural(bans.length, 'address', 'addresses')} actions={add}>
      <Table rows={bans} id={(b) => `${b.site} ${b.address}`} empty={<Empty icon="verified_user" title="Nobody is banned">Addresses that ask for too much appear here while they are locked out.</Empty>} columns={[
        { head: 'Address', cell: (b) => <span className="mono">{b.address}</span> },
        ...(one ? [] : [{ head: 'Website', sort: (b: Ban) => b.site, cell: (b: Ban) => <a href={link(b.site)}>{b.site}</a> }]),
        { head: 'Reason', grow: true, cell: (b) => <Two a={b.count ? `${fmtNum(b.count)} pages in a minute` : 'Banned by hand'} b={b.count > 0 && <span className="line" title={`${b.path}\n${b.agent}`}>{b.path} · {b.agent || 'No User-Agent'}</span>} /> },
        { head: 'Until', sort: (b) => b.until, cell: (b) => <span className="nowrap" title={fmtTime(b.until)}>{fmtShort(b.until)}</span> },
      ]} actions={(b) => [
        { label: 'Lift ban', icon: 'check', main: true, onClick: async () => { await DEL('waf/bans', { site: b.site, address: b.address }); toast('Ban lifted'); await reload(); } },
        { label: 'Block on the whole server', icon: 'shield', danger: true, onClick: () => blockEverywhere(b.address) },
      ]} />
    </Panel>
  );
}
const KINDS: Record<Event['kind'], [string, 'bad' | 'warn' | 'ok' | 'info']> = { ban: ['Ban', 'bad'], watch: ['Watched', 'info'], spike: ['High traffic', 'warn'], end: ['Ended', 'ok'] };
function Events({ events, one }: { events: Event[]; one?: boolean }) {
  return (
    <Panel title="High traffic and bans" meta="Newest first">
      <Table rows={events.map((e, i) => ({ ...e, i }))} id={(e) => e.i} empty={<Empty icon="history" title="Nothing happened yet" />} columns={[
        { head: 'Time', cell: (e) => <span className="nowrap" title={fmtTime(e.time)}>{fmtShort(e.time)}</span> },
        { head: 'What', cell: (e) => <Tag tone={KINDS[e.kind][1]}>{KINDS[e.kind][0]}</Tag> },
        ...(one ? [] : [{ head: 'Website', cell: (e: Event) => <a href={link(e.site)}>{e.site}</a> }]),
        { head: 'Details', grow: true, cell: (e) => <span className="break">{e.text}</span> },
      ]} />
    </Panel>
  );
}
const guardText = (g: Guard) => (g.kind === 'close' ? 'Closed' : g.kind === 'check' ? 'Checking browsers' : 'High traffic');

// ---------------- every website ----------------

function Home() {
  const q = useApi<Overview>('waf', 15_000);
  const [tab, setTab] = useQueryState<'sites' | 'rules' | 'bans' | 'log'>('tab', 'sites');
  const [find, setFind] = useQueryState('site', '');
  return (
    <Load q={q}>{(d) => {
      const s = d.settings;
      const save = async (p: Partial<Omit<Defaults, 'new_sites'>> & { new_sites?: Mode; sites?: Record<string, Mode> }) => { await PUT('waf', { ...s, sites: {}, ...p }); toast('Saved'); await q.reload(); };
      if (!d.nginx) return <Panel><Empty icon="shield" title="Nginx is not set up on this server">The rules run inside Nginx, before a request reaches a website.</Empty></Panel>;
      const on = d.sites.filter((x) => x.mode !== 'off').length;
      const all = async (mode: Mode) => {
        if (await confirm({ title: mode === 'off' ? 'Turn the WAF off everywhere?' : `${mode === 'block' ? 'Block' : 'Watch'} on every website?`, body: mode === 'block' ? 'Requests that match a rule get “403 Forbidden”. To see first what would be refused, choose Watch.' : mode === 'watch' ? 'Matching requests are written down and still answered.' : 'Every request reaches the websites again.', action: 'Apply', danger: mode === 'off' })) await save({ sites: Object.fromEntries(d.sites.map((x) => [x.name, mode])) });
      };
      const busy = d.sites.filter((x) => x.live?.guard);
      return (
        <>
          {busy.map((x) => <Banner key={x.name} tone="warn" action={<a className="btn text" href={link(x.name)}><span>Open</span></a>}>{x.name}: {guardText(x.live!.guard!).toLowerCase()} until {fmtClock(x.live!.guard!.until)}.</Banner>)}
          <Stats items={[
            { label: 'Protected websites', value: `${on} of ${d.sites.length}` },
            { label: 'Refused in 24 hours', value: fmtNum(d.log.blocked), sub: d.log.seen > 0 ? `${fmtNum(d.log.seen)} only watched` : undefined },
            { label: 'Banned now', value: fmtNum(d.bans.length) },
            { label: 'Pages in the last minute', value: fmtNum(d.sites.reduce((n, x) => n + (x.live?.now ?? 0), 0)) },
          ]} />
          <Tabs value={tab} onChange={setTab} items={[{ id: 'sites', label: 'Websites' }, { id: 'rules', label: 'Default rules' }, { id: 'bans', label: 'Banned' }, { id: 'log', label: 'Activity' }]} />
          {tab === 'sites' && <Panel title="Websites" meta={`${on} protected`} actions={<>{d.sites.length > 8 && <Search value={find} onChange={setFind} />}{d.sites.length > 1 && <MenuButton label="All websites" items={[{ label: 'Block on all', icon: 'block', onClick: () => all('block') }, { label: 'Watch all', icon: 'search', onClick: () => all('watch') }, { label: 'Turn off everywhere', icon: 'close', danger: true, onClick: () => all('off') }]} />}</>}>
            <Table rows={d.sites} id={(x) => x.name} filter={[find, (x) => x.name]} onOpen={(x) => go(`/waf/${encodeURIComponent(x.name)}`)} empty={<Empty icon="globe" title="No websites yet" />} columns={[
              { head: 'Website', grow: true, sort: (x) => x.name, cell: (x) => <Two a={x.name} b={x.live?.guard ? <Status tone="warn">{guardText(x.live.guard)}</Status> : [x.state !== 'active' && 'Paused', x.own && 'Own settings', x.live && x.live.banned > 0 && `${x.live.banned} banned`].filter(Boolean).join(' · ')} /> },
              { head: 'Pages, last hour', sort: (x) => x.live?.hour.reduce((a, b) => a + b, 0) ?? -1, cell: (x) => (x.live ? <Spark values={x.live.hour} total={fmtNum(x.live.hour.reduce((a, b) => a + b, 0))} label={`Page requests to ${x.name} in the last hour`} /> : <span className="muted small">{x.mode === 'off' ? 'Not counted' : x.counted ? 'No requests yet' : 'No log'}</span>) },
              { head: 'Refused in 24 h', end: true, sort: (x) => d.log.sites[x.name] ?? 0, cell: (x) => fmtNum(d.log.sites[x.name] ?? 0) },
              { head: 'Mode', sort: (x) => x.mode, cell: (x) => <Segmented label={`Mode of ${x.name}`} value={x.mode} onChange={(mode) => void save({ sites: { [x.name]: mode } }).catch(fail)} items={MODES} /> },
            ]} />
            <SettingRow title="New websites" hint="What a website starts with when it is created."><Segmented label="New websites" value={s.new_sites} onChange={(new_sites) => void save({ new_sites }).catch(fail)} items={MODES} /></SettingRow>
          </Panel>}
          {tab === 'rules' && <>
            <Panel title="What to refuse" meta="Websites without rules of their own">
              <RuleRows rules={s} log={d.log} save={save} />
              <ListsRow l={s} save={save} />
            </Panel>
            <Panel title="High traffic" meta="Websites without limits of their own"><FloodRows v={s.flood} save={(flood) => save({ flood })} /></Panel>
          </>}
          {tab === 'bans' && <><Bans bans={d.bans} reload={q.reload} /><Events events={d.events} /></>}
          {tab === 'log' && <Matches log={d.log} cut={d.log_cut} blocking={(n) => d.sites.some((x) => x.name === n && x.mode === 'block')} reload={q.reload} />}
        </>
      );
    }}</Load>
  );
}

// ---------------- one website ----------------

function GuardDialog({ name, close, done }: { name: string; close: () => void; done: () => Promise<unknown> }) {
  const f = useForm({ kind: 'check', minutes: '60' });
  return (
    <FormDialog title={`Guard ${name}`} submit="Start" danger={f.v.kind === 'close'} close={close} onSubmit={async () => { await POST(`waf/sites/${enc(name)}/guard`, { kind: f.v.kind, minutes: Number(f.v.minutes) }); toast('Started'); void done(); }}>
      <Select label="What to do" {...f.bind('kind')} options={[['check', SPIKE.check], ['close', 'Close the website']]} />
      <Select label="For" {...f.bind('minutes')} options={[['15', '15 minutes'], ['60', '1 hour'], ['360', '6 hours'], ['1440', '1 day']]} />
      <Banner tone={f.v.kind === 'close' ? 'warn' : 'info'}>{f.v.kind === 'close' ? 'Everybody gets a page that says to come back later. Trusted addresses and paths that are never checked still work.' : 'New visitors see a short page while their browser passes by itself. Simple bots do not get further. Apps and webhooks need an exception.'}</Banner>
    </FormDialog>
  );
}

function One({ name }: { name: string }) {
  const q = useApi<Detail>(`waf/sites/${enc(name)}`, 10_000);
  const [tab, setTab] = useQueryState<'traffic' | 'rules' | 'bans' | 'log'>('tab', 'traffic');
  return (
    <Load q={q}>{(d) => {
      const s = d.site, t = d.traffic, blocking = s.mode === 'block';
      const save = async (p: Partial<Site>) => { await PUT(`waf/sites/${enc(name)}`, { ...s, ...p }); toast('Saved'); await q.reload(); };
      const { probe, inject, scanner, ai, ai_search, seo, library, empty } = d.defaults;
      const rules = s.rules ?? { probe, inject, scanner, ai, ai_search, seo, library, empty };
      const flood = s.flood ?? d.defaults.flood;
      const guard = t.guard;
      return (
        <>
          <Panel title={<Status tone={blocking ? 'ok' : s.mode === 'watch' ? 'info' : 'neutral'}>{blocking ? 'Protected' : s.mode === 'watch' ? 'Only watching' : 'Not protected'}</Status>} actions={<Segmented label={`Mode of ${name}`} value={s.mode} onChange={(mode) => void save({ mode }).catch(fail)} items={MODES} />}>
            <Facts items={[
              ['Pages in the last minute', fmtNum(t.now)],
              ['Usual, at busy times', t.usual === null ? 'Still learning (one hour)' : `${fmtNum(t.usual)} a minute`],
              ['Refused in 24 hours', fmtNum(d.log.blocked)],
              ['Website', <a href={`#/site/${encodeURIComponent(name)}`}>Open its settings</a>],
            ]} />
            {guard && <Banner tone="warn" action={<Button kind="text" onClick={async () => { await POST(`waf/sites/${enc(name)}/guard`, { kind: 'ignore' }); await q.reload(); }}>End now</Button>}>{guardText(guard)} since {fmtClock(guard.since)}, until {fmtClock(guard.until)}{guard.manual ? '.' : ` or longer. Up to ${fmtNum(guard.count)} pages a minute.`}</Banner>}
            {s.mode !== 'off' && !d.counted && <Banner tone="info">This website has no access log of its own in its Nginx configuration, so its traffic cannot be counted. The rules still work.</Banner>}
          </Panel>
          <Tabs value={tab} onChange={setTab} items={[{ id: 'traffic', label: 'Traffic' }, { id: 'rules', label: 'Rules' }, { id: 'bans', label: 'Banned' }, { id: 'log', label: 'Activity' }]} />
          {tab === 'traffic' && <>
            <Panel title="Page requests" meta="Every 5 minutes, last 24 hours" actions={blocking && !guard && <Button icon="shield" onClick={() => { openDialog((close) => <GuardDialog name={name} close={close} done={q.reload} />); }}>Under attack?</Button>}>
              <TimeChart data={t.day} format={(n) => fmtNum(Math.round(n))} time={fmtClock} series={[{ label: 'Answered', value: (p) => p.answered, color: 'var(--chart-1)' }, { label: 'Refused', value: (p) => p.refused, color: 'var(--chart-2)' }]} />
            </Panel>
            <Panel title="High traffic" meta={s.flood ? 'Limits of its own' : 'Same as the defaults'} actions={s.flood && <Button kind="text" onClick={() => save({ flood: null })}>Use the defaults</Button>}>
              <FloodRows v={flood} name={name} save={(f) => save({ flood: f })} />
            </Panel>
            <Panel title="Busiest addresses" meta="This hour and the last">
              <Table rows={t.top} id={(x) => x.address} empty={<Empty icon="globe" title="No requests yet">{s.mode === 'off' ? 'Requests are counted once the website is set to Watch or Block.' : undefined}</Empty>} columns={[
                { head: 'Address', cell: (x) => <span className="mono">{x.address}</span> },
                { head: 'Last request', grow: true, cell: (x) => <Two a={<span className="mono line" title={x.path}>{x.path}</span>} b={<span className="line" title={x.agent}>{x.agent || 'No User-Agent'}</span>} /> },
                { head: 'Last minute', end: true, sort: (x) => x.minute ?? 0, cell: (x) => fmtNum(x.minute ?? 0) },
                { head: 'Pages', end: true, sort: (x) => x.count, cell: (x) => fmtNum(x.count) },
              ]} actions={(x) => [
                blocking && { label: 'Ban on this website', icon: 'block', onClick: () => ban(name, x.address, q.reload) },
                { label: 'Block on the whole server', icon: 'shield', danger: true, onClick: () => blockEverywhere(x.address) },
              ]} />
              {!d.real_ip && <p className="panel-pad muted small"><span>Is this website behind Cloudflare? Then turn on <a href="#/firewall?tab=protection">Real addresses behind Cloudflare</a> to see and ban visitors instead of Cloudflare.</span></p>}
            </Panel>
          </>}
          {tab === 'rules' && <Panel title="What to refuse" meta={s.rules ? 'Rules of its own' : 'Same as the defaults'}>
            <SettingRow title="Rules of its own" hint="Off: this website follows the default rules."><Switch hideLabel label="Rules of its own" checked={!!s.rules} onChange={(on) => save({ rules: on ? rules : null })} /></SettingRow>
            <RuleRows rules={rules} log={d.log} disabled={!s.rules} save={(p) => save({ rules: { ...rules, ...p } })} />
            <ListsRow l={s} name={name} save={save} />
          </Panel>}
          {tab === 'bans' && <><Bans one bans={d.bans} reload={q.reload} add={blocking && <Button icon="add" onClick={() => ban(name, undefined, q.reload)}>Ban address</Button>} /><Events one events={d.events} /></>}
          {tab === 'log' && <Matches one log={d.log} cut={d.log_cut} blocking={() => blocking} reload={q.reload} />}
        </>
      );
    }}</Load>
  );
}

export default function Waf() {
  const name = useRoute().parts[1];
  return name ? <One key={name} name={name} /> : <Home />;
}
