import { POST, PUT, useApi } from '../api';
import { fmtNum, fmtShort, fmtTime, plural } from '../format';
import { useQueryState } from '../router';
import { Button, confirm, Empty, Facts, FormDialog, Load, openDialog, Panel, Search, Segmented, SettingRow, Switch, Table, Tag, TextArea, toast, useForm } from '../ui';

type Mode = 'off' | 'watch' | 'block';
type Rule = 'probe' | 'inject' | 'scanner' | 'ai' | 'ai_search' | 'seo' | 'library' | 'empty';
type Lists = { agents: string[]; paths: string[]; skip: string[] };
type Settings = Record<Rule, boolean> & Lists & { sites: Record<string, Mode>; new_sites: Mode };
interface Hit { time: string; rule: string; mode: Mode; address: string; site: string; method: string; uri: string; agent: string }
interface Waf {
  settings: Settings; sites: { name: string; mode: Mode; state: string }[]; nginx: boolean; trusted: string[]; log_cut: boolean;
  log: { blocked: number; seen: number; rules: Record<string, number>; sites: Record<string, number>; addresses: { address: string; count: number }[]; recent: Hit[] };
}

const MODES: { id: Mode; label: string }[] = [{ id: 'off', label: 'Off' }, { id: 'watch', label: 'Watch' }, { id: 'block', label: 'Block' }];
const RULES: [Rule, string, string][] = [
  ['probe', 'Secret files and known holes', 'Requests for .env, .git, keys, database dumps, copies of configuration files, web shells and pages of vulnerable software.'],
  ['inject', 'Attacks in the address', 'SQL injection, scripts, ../ paths, remote commands and Log4Shell, also when encoded. Form contents are not read.'],
  ['scanner', 'Attack tools and scanners', 'sqlmap, Nikto, Nuclei, WPScan, Censys, Shodan and others.'],
  ['ai', 'AI training crawlers', 'GPTBot, ClaudeBot, CCBot, Bytespider, Amazonbot, Meta and others.'],
  ['seo', 'SEO crawlers', 'Ahrefs, Semrush, Majestic, DotBot, DataForSEO and others. Google and Bing are never on this list.'],
  ['ai_search', 'AI search and assistants', 'ChatGPT, Claude and Perplexity opening a page for a person. Refusing them hides the website from their answers.'],
  ['library', 'Scripts and headless browsers', 'curl, wget, Python, Go, Java, Scrapy, headless Chrome. Can break APIs, webhooks and monitoring.'],
  ['empty', 'No User-Agent', 'Requests that do not say what they are. Can break simple scripts and webhooks.'],
];
const NAMES: Record<string, string> = { custom: 'Your list', probe: 'Secret file', inject: 'Attack', scanner: 'Scanner', ai: 'AI crawler', aisearch: 'AI assistant', seo: 'SEO crawler', library: 'Script', empty: 'No User-Agent' };

const lines = (s: string) => s.split('\n').map((l) => l.trim()).filter(Boolean);

function EditLists({ s, close, save }: { s: Settings; close: () => void; save: (p: Partial<Settings>) => Promise<void> }) {
  const f = useForm({ agents: s.agents.join('\n'), paths: s.paths.join('\n'), skip: s.skip.join('\n') });
  return (
    <FormDialog title="Your own rules" submit="Save" close={close} onSubmit={() => save({ agents: lines(f.v.agents), paths: lines(f.v.paths), skip: lines(f.v.skip) })}>
      <TextArea label="Refuse these crawlers" mono rows={3} placeholder="BadBot" hint="A part of the User-Agent, one per line." {...f.bind('agents')} />
      <TextArea label="Refuse these paths" mono rows={3} placeholder={'/old-admin/*\nexample.com/private/*'} hint="* stands for anything. Put a domain in front to mean one website." {...f.bind('paths')} />
      <TextArea label="Never check these paths" mono rows={3} placeholder={'/api/*\nexample.com/webhook'} hint="For something that is refused by mistake." {...f.bind('skip')} />
    </FormDialog>
  );
}

/** The path as the rules see it: decoded, without the query. */
function pathOf(h: Hit): string | null {
  try {
    const p = decodeURIComponent(h.uri.split('?')[0]!);
    return p.startsWith('/') && !/["'\\${}`…*]|\/\.{1,2}(\/|$)|\/\//.test(p) ? `${h.site}${p}` : null;
  } catch { return null; }
}

export default function WebsiteProtection() {
  const q = useApi<Waf>('waf');
  const [find, setFind] = useQueryState('q', '');
  return (
    <Load q={q}>{(d) => {
      const s = d.settings;
      const save = async (p: Partial<Settings>) => { await PUT('waf', { ...s, ...p }); toast('Saved'); await q.reload(); };
      if (!d.nginx) return <Panel><Empty icon="shield" title="Nginx is not set up on this server">The rules run inside Nginx, before a request reaches a website.</Empty></Panel>;
      const on = d.sites.filter((x) => x.mode !== 'off').length;
      const all = async (mode: Mode) => {
        if (await confirm({ title: mode === 'off' ? 'Turn protection off everywhere?' : `${mode === 'block' ? 'Block' : 'Watch'} on every website?`, body: mode === 'block' ? 'Requests that match a rule below get “403 Forbidden”. To see first what would be refused, choose Watch.' : mode === 'watch' ? 'Matching requests are written down here and still answered.' : 'Every request reaches the websites again.', action: 'Apply', danger: mode === 'off' })) await save({ sites: Object.fromEntries(d.sites.map((x) => [x.name, mode])) });
      };
      const count = (r: Rule) => d.log.rules[r === 'ai_search' ? 'aisearch' : r] ?? 0;
      return (
        <>
          <Panel title="Websites" meta={`${on} of ${d.sites.length} protected`} actions={d.sites.length > 1 && <><Button onClick={() => all('watch')}>Watch all</Button><Button kind="tonal" onClick={() => all('block')}>Block on all</Button></>}>
            <Facts items={[
              ['Refused in 24 hours', fmtNum(d.log.blocked)], ['Only watched', fmtNum(d.log.seen)],
              ['Most active address', d.log.addresses[0] ? <span><span className="mono">{d.log.addresses[0].address}</span> ({fmtNum(d.log.addresses[0].count)})</span> : 'None'],
            ]} />
            <Table rows={d.sites} id={(x) => x.name} empty={<Empty icon="globe" title="No websites yet" />} columns={[
              { head: 'Website', grow: true, sort: (x) => x.name, cell: (x) => <a className="break" href={`#/site/${encodeURIComponent(x.name)}`}>{x.name}</a> },
              { head: 'Matches in 24 h', end: true, sort: (x) => d.log.sites[x.name] ?? 0, cell: (x) => fmtNum(d.log.sites[x.name] ?? 0) },
              { head: 'Protection', sort: (x) => x.mode, cell: (x) => <Segmented label={`Protection of ${x.name}`} value={x.mode} onChange={(mode) => void save({ sites: { [x.name]: mode } }).catch((e) => toast(e.message, 'error'))} items={MODES} /> },
            ]} />
            <SettingRow title="New websites" hint="What a website starts with when it is created."><Segmented label="New websites" value={s.new_sites} onChange={(new_sites) => void save({ new_sites }).catch((e) => toast(e.message, 'error'))} items={MODES} /></SettingRow>
          </Panel>
          <Panel title="What to refuse" meta="On every protected website">
            {RULES.map(([k, title, hint]) => <SettingRow key={k} title={title} hint={<>{hint}{count(k) > 0 && ` ${plural(count(k), 'match', 'matches')} in 24 hours.`}</>}><Switch hideLabel label={title} checked={s[k]} onChange={(v) => save({ [k]: v })} /></SettingRow>)}
            <SettingRow title="Your own rules" hint={[s.agents.length > 0 && plural(s.agents.length, 'crawler'), s.paths.length > 0 && plural(s.paths.length, 'path'), s.skip.length > 0 && plural(s.skip.length, 'exception')].filter(Boolean).join(', ') || 'More crawlers and paths to refuse, and paths that are never checked.'}><Button onClick={() => { openDialog((close) => <EditLists s={s} close={close} save={save} />); }}>Change</Button></SettingRow>
            <p className="panel-pad muted small"><span>A crawler that pretends to be a normal browser is not recognised by its name. <a href="#/firewall?tab=protection">Limits per visitor</a> slow it down, and there you can also ban whoever keeps attacking.</span></p>
          </Panel>
          <Panel title="Recent matches" meta={d.log_cut ? 'Part of the last 24 hours' : 'Last 24 hours'} actions={d.log.recent.length > 0 && <Search value={find} onChange={setFind} />}>
            <Table rows={d.log.recent.map((h, i) => ({ ...h, i }))} id={(h) => h.i} filter={[find, (h) => `${h.address} ${h.site} ${h.uri} ${h.agent} ${NAMES[h.rule] ?? h.rule}`]} empty={<Empty icon="verified_user" title="Nothing matched">{on ? 'No request has matched a rule in the last 24 hours.' : 'Choose Watch or Block for a website to begin.'}</Empty>} columns={[
              { head: 'Time', cell: (h) => <span className="nowrap" title={fmtTime(h.time)}>{fmtShort(h.time)}</span> },
              { head: 'Reason', cell: (h) => <span className="row"><Tag tone={['probe', 'inject', 'scanner'].includes(h.rule) ? 'bad' : 'warn'}>{NAMES[h.rule] ?? h.rule}</Tag>{h.mode === 'watch' && <Tag>watched</Tag>}</span> },
              { head: 'Request', grow: true, cell: (h) => <div><div className="mono break">{h.method} {h.site}{h.uri}</div><div className="muted small break">{h.agent || 'No User-Agent'}</div></div> },
              { head: 'Address', cell: (h) => <span className="mono">{h.address}</span> },
            ]} actions={(h) => {
              const path = pathOf(h);
              return [
                path !== null && !s.skip.includes(path) && { label: 'Never check this path', icon: 'check', onClick: async () => { if (await confirm({ title: 'Stop checking this path?', body: `${path} is answered from now on, whoever asks.`, action: 'Stop checking' })) await save({ skip: [...s.skip, path] }); } },
                { label: 'Block address', icon: 'block', danger: true, onClick: async () => { if (await confirm({ title: `Block ${h.address}?`, body: 'It can no longer reach any port of this server.', action: 'Block', danger: true })) { await POST('firewall/block', { addresses: [h.address], comment: 'Website protection' }); toast('Address blocked'); } } },
              ];
            }} />
          </Panel>
        </>
      );
    }}</Load>
  );
}
