import { isMember, useApi } from '../api';
import { fmtTime } from '../format';
import { useQueryState } from '../router';
import { Empty, IconButton, Load, Panel, Search, Table, Tag, type Tone } from '../ui';
import { LABELS } from './audit-labels';

const tone = (a: string): Tone => (/failed/.test(a) ? 'bad' : /delete|remove|disabled|power|ban$/.test(a) ? 'warn' : 'neutral');
export default function Audit() {
  const q = useApi<{ entries: any[] }>('audit');
  const [find, setFind] = useQueryState('q', '');
  return (
    <Panel title="Activity" meta={isMember() ? 'What you did in the panel' : 'Everything done through the panel'} actions={<><Search value={find} onChange={setFind} /><IconButton icon="refresh" label="Refresh" onClick={q.reload} /></>}>
      <Load q={q} rows={12}>{(d) => <Table rows={d.entries.map((e, i) => ({ ...e, i }))} id={(e) => e.i} filter={[find, (e) => `${LABELS[e.action] ?? e.action} ${e.user} ${e.detail}`]} empty={<Empty icon="history" title="No activity yet" />} columns={[
        { head: 'Action', cell: (e) => <Tag tone={tone(e.action)}>{LABELS[e.action] ?? e.action}</Tag> },
        { head: 'Detail', grow: true, cell: (e) => e.detail && <span className="line" title={e.detail}>{e.detail}</span> },
        { head: 'By', cell: (e) => e.user },
        { head: 'Time', cell: (e) => <span className="nowrap">{fmtTime(e.ts)}</span> },
      ]} />}</Load>
    </Panel>
  );
}
