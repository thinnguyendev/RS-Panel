import { useDeferredValue, useEffect, useState } from 'react';
import { qs, useApi } from '../api';
import { fmtBytes, plural } from '../format';
import { useQueryState } from '../router';
import { CopyButton, Icon, IconButton, Load, LogView, Search, Select } from '../ui';

export default function Logs() {
  const src = useApi<{ sources: { id: string; label: string; group: string; size: number | null }[] }>('logs/sources');
  const [source, setSource] = useQueryState('source', 'journal');
  const [text, setText] = useQueryState('q', '');
  const [query, setQuery] = useState(text);
  const [lines, setLines] = useState('300');
  const [prio, setPrio] = useState('');
  const [follow, setFollow] = useState(true);
  useEffect(() => { const t = setTimeout(() => setQuery(text), 350); return () => clearTimeout(t); }, [text]);
  const file = source.startsWith('file:');
  const q = useApi<{ lines: string[] }>(`logs?${qs({ source, q: query, lines, priority: file ? '' : prio })}`, follow ? 4000 : 0);
  const out = useDeferredValue(q.data?.lines ?? []);
  const groups = [...new Set(src.data?.sources.map((s) => s.group) ?? [])];
  return (
    <section className="panel fill-panel">
      <div style={{ padding: 'var(--md-sys-measurement-space-50) var(--pad) var(--md-sys-measurement-space-100)', borderBlockEnd: 'var(--hairline)' }}>
        <div className="form-grid" style={{ gridTemplateColumns: 'repeat(auto-fit, minmax(140px, 1fr))', alignItems: 'end' }}>
          <div className="field"><div className="field-box"><label htmlFor="log-src">Source</label>
            <select id="log-src" value={source} onChange={(e) => setSource(e.target.value)}>
              {!src.data && <option value={source}>{source}</option>}
              {groups.map((g) => <optgroup key={g} label={g}>{src.data!.sources.filter((s) => s.group === g).map((s) => <option key={s.id} value={s.id}>{s.label}{s.size ? ` (${fmtBytes(s.size)})` : ''}</option>)}</optgroup>)}
            </select><Icon name="keyboard_arrow_down" /></div></div>
          {!file && <Select label="Level" value={prio} onChange={setPrio} options={[['', 'All messages'], ['3', 'Errors'], ['4', 'Warnings and errors'], ['6', 'Info and above']]} />}
          <Select label="Lines" value={lines} onChange={setLines} options={['100', '300', '1000', '5000']} />
          <div className="row" style={{ minBlockSize: 'var(--field-h)' }}>
            <div className="grow row"><Search value={text} onChange={setText} placeholder="Search text" /></div>
            <IconButton icon={follow ? 'pause' : 'play_arrow'} label={follow ? 'Stop following' : 'Follow'} onClick={() => setFollow(!follow)} />
            <CopyButton text={out.join('\n')} label="Copy" />
          </div>
        </div>
      </div>
      <div className="grow"><Load q={q} rows={14}>{() => <LogView text={out} />}</Load></div>
      <div className="muted small" style={{ padding: '4px var(--pad)', borderBlockStart: 'var(--hairline)' }}>{plural(out.length, 'line')}{query && ` matching “${query}”`}{follow && ' · following'}</div>
    </section>
  );
}
