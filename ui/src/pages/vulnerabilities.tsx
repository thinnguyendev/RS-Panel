/** Security > Vulnerabilities: known problems in the installed software. */
import { useEffect } from 'react';
import { POST, PUT, useApi } from '../api';
import { fmtAgo, plural } from '../format';
import { useQueryState } from '../router';
import { Banner, Button, Dialog, Empty, Facts, LinkButton, Load, openDialog, Panel, Search, SettingRow, Switch, Table, Tag, toast, Two } from '../ui';
import { alertEvents } from '../ui/shared';
import type { Tone } from '../ui';

interface Finding { id: string; product: string; package: string; installed: string; fixed: string | null; severity: string; score: number | null; summary: string; published: string; exploited: boolean; source: string; url: string }
interface Data { enabled: boolean; ignored: string[]; running: boolean; at: number | null; findings: Finding[]; checked: [string, string, string][]; errors: string[] }

const TONE: Record<string, Tone> = { critical: 'bad', high: 'bad', medium: 'warn', low: 'info' };
const RANK: Record<string, number> = { critical: 4, high: 3, medium: 2, low: 1 };
const Severity = ({ f }: { f: Finding }) => <span className="row"><Tag tone={TONE[f.severity]}>{f.severity === 'unknown' ? 'not rated' : f.severity}{f.score !== null && ` ${f.score.toFixed(1)}`}</Tag>{f.exploited && <Tag tone="bad">used in attacks</Tag>}</span>;

function Detail({ f, ignored, close, toggle }: { f: Finding; ignored: boolean; close: () => void; toggle: () => Promise<void> }) {
  return (
    <Dialog title={f.id} close={close} actions={<><Button kind="text" onClick={async () => { await toggle(); close(); }}>{ignored ? 'Warn me again' : 'Ignore'}</Button><LinkButton href={f.url} icon="open_in_new" external>Read more</LinkButton></>}>
      <p className="break">{f.summary || 'No description.'}</p>
      <Facts items={[['Software', f.product], ['Package', <span className="mono">{f.package}</span>], ['Installed', <span className="mono">{f.installed}</span>], ['Fixed in', f.fixed ? <span className="mono">{f.fixed}</span> : 'Not known yet'], ['Severity', <Severity f={f} />], ['Published', f.published.slice(0, 10)], ['Source', f.source]]} />
      {f.fixed && <p className="muted small">Install the update under <a href={f.source.includes('OSV') ? '#/system' : '#/software'} onClick={close}>{f.source.includes('OSV') ? 'System' : 'Software'}</a>. A repository may need a little time to offer it.</p>}
    </Dialog>
  );
}
export function Vulnerabilities() {
  const q = useApi<Data>('cve');
  const [find, setFind] = useQueryState('q', '');
  const [all, setAll] = useQueryState('all', '');
  const { reload } = q;
  const running = !!q.data?.running;
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => void reload(), 3000);
    return () => { clearInterval(t); alertEvents.dispatchEvent(new Event('change')); };
  }, [running, reload]);
  return (
    <Load q={q}>{(d) => {
      const put = async (p: { enabled?: boolean; ignored?: string[] }) => { await PUT('cve', { enabled: d.enabled, ignored: d.ignored, ...p }); await reload(); };
      const toggle = (f: Finding) => put({ ignored: d.ignored.includes(f.id) ? d.ignored.filter((i) => i !== f.id) : [...d.ignored, f.id] });
      const rows = d.findings.filter((f) => all || !d.ignored.includes(f.id));
      const show = (f: Finding) => { openDialog((close) => <Detail f={f} ignored={d.ignored.includes(f.id)} close={close} toggle={() => toggle(f)} />); };
      const urgent = rows.filter((f) => f.exploited && !d.ignored.includes(f.id));
      return (
        <>
          {urgent.length > 0 && <Banner tone="bad">Attackers already use {urgent.length === 1 ? 'this one' : 'these'}: {urgent.slice(0, 5).map((f) => `${f.id} (${f.product})`).join(', ')}{urgent.length > 5 && '…'}</Banner>}
          {d.errors.length > 0 && <Banner tone="warn">Not everything could be checked. {d.errors.join('; ')}. Earlier results are kept.</Banner>}
          <Panel title="Known vulnerabilities" meta={d.running ? 'Checking…' : d.at ? `Checked ${fmtAgo(d.at * 1000)}` : 'Not checked yet'} actions={<><Search value={find} onChange={setFind} /><Button icon="refresh" busy={d.running} onClick={async () => { await POST('cve/scan'); toast('Checking. Software from other sources takes a minute.'); await reload(); }}>Check now</Button></>}>
            {!d.at ? <Empty icon="policy" title={d.running ? 'The first check is running' : 'Nothing has been checked yet'} /> : (
              <Table rows={rows} id={(f) => f.id + f.product + f.package} onOpen={show} filter={[find, (f) => `${f.id} ${f.product} ${f.package} ${f.severity} ${f.summary}`]} empty={<Empty icon="check_circle" title="No known vulnerabilities">in {plural(d.checked.length, 'program')} that were checked.</Empty>} columns={[
                { head: 'Vulnerability', sort: (f) => f.id, cell: (f) => <Two a={f.id} b={f.product} /> },
                { head: 'Severity', desc: true, sort: (f) => (f.exploited ? 100 : 0) + (RANK[f.severity] ?? 0) * 11 + (f.score ?? 0), cell: (f) => <Severity f={f} /> },
                { head: 'About', grow: true, wideOnly: true, cell: (f) => <span className="clamp">{f.summary}</span> },
                { head: 'Installed', cell: (f) => <span className="mono">{f.installed}</span> },
                { head: 'Fixed in', sort: (f) => (f.fixed ? 0 : 1), cell: (f) => (f.fixed ? <span className="mono">{f.fixed}</span> : <span className="muted">Not yet</span>) },
              ]} actions={(f) => [{ label: 'Details', icon: 'info', onClick: () => show(f) }, { label: d.ignored.includes(f.id) ? 'Warn me again' : 'Ignore', icon: d.ignored.includes(f.id) ? 'visibility' : 'visibility_off', onClick: () => toggle(f) }]} />
            )}
          </Panel>
          <Panel title="About this check">
            <SettingRow title="Check twice a day and warn about new ones" hint="Serious ones open an alert. Only names and versions of software are sent out, nothing about this server."><Switch hideLabel label="Check twice a day" checked={d.enabled} onChange={(enabled) => put({ enabled })} /></SettingRow>
            {d.ignored.length > 0 && <SettingRow title={`${plural(d.ignored.length, 'vulnerability', 'vulnerabilities')} ignored`}><Switch label="Show" checked={!!all} onChange={(on) => setAll(on ? '1' : '')} /></SettingRow>}
            {d.checked.length > 0 && <SettingRow title="Checked" hint={d.checked.map(([p, v]) => `${p} ${v}`).join(', ')} />}
            <div className="panel-pad muted small">
              <p>The Linux kernel, containers and software you installed by hand are not covered. A finding can concern a feature you do not use.</p>
              <p>Data: <a href="https://osv.dev" target="_blank" rel="noreferrer">OSV.dev</a> with the security data of <a href="https://ubuntu.com/security" target="_blank" rel="noreferrer">Ubuntu</a> (CC-BY-SA 4.0) and <a href="https://security-tracker.debian.org" target="_blank" rel="noreferrer">Debian</a>, the <a href="https://nvd.nist.gov" target="_blank" rel="noreferrer">NVD</a>, and the <a href="https://www.cisa.gov/known-exploited-vulnerabilities-catalog" target="_blank" rel="noreferrer">KEV catalog</a> of CISA. This product uses the NVD API but is not endorsed or certified by the NVD.</p>
            </div>
          </Panel>
        </>
      );
    }}</Load>
  );
}
