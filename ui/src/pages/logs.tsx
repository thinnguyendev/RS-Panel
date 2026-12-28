import { useDeferredValue, useEffect, useState } from 'react';
import { POST, PUT, qs, useApi } from '../api';
import { fmtAgo, fmtBytes, plural } from '../format';
import { useQueryState } from '../router';
import { Banner, Button, CopyButton, Dialog, FormDialog, FormGrid, Icon, IconButton, Load, LogView, openDialog, Search, Select, Switch, TextField, toast, useForm } from '../ui';

interface Care { on: boolean; keep: number; max_mb: number; journal_mb: number; weekly: boolean }
interface CareInfo { care: Care; websites: { dir: string; size: number; rotated: number; other: string | null } | null; last_clean: number | null }
function CareForm({ d, close, done }: { d: CareInfo; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ on: d.care.on, weekly: d.care.weekly, keep: String(d.care.keep), max_mb: String(d.care.max_mb), journal_mb: String(d.care.journal_mb) });
  const w = d.websites;
  return (
    <FormDialog title="Look after logs" submit="Save" close={close} onSubmit={async () => {
      await PUT('upkeep', { on: f.v.on, weekly: f.v.weekly, keep: Number(f.v.keep), max_mb: Number(f.v.max_mb), journal_mb: Number(f.v.journal_mb) });
      toast('Saved'); void done();
    }}>
      <Switch label="Keep logs from filling the disk" {...f.check('on')} />
      {w && <p className="muted small">Website logs in <span className="mono">{w.dir}</span> use {fmtBytes(w.size)}. Statistics of websites stay when their logs are deleted.</p>}
      {w?.other && <Banner tone="info">These logs are already rotated by {w.other}, so the panel leaves them to it.</Banner>}
      {f.v.on && <>
        <FormGrid>
          {w && !w.other && <><TextField label="Rotated files to keep" type="number" min={1} max={365} required hint="Usually one a day, compressed." {...f.bind('keep')} />
            <TextField label="Rotate when larger than (MB)" type="number" min={1} max={10000} required {...f.bind('max_mb')} /></>}
          <TextField label="System journal at most (MB)" type="number" min={50} max={20000} required {...f.bind('journal_mb')} />
        </FormGrid>
        <Switch label="Once a week, empty the package cache and delete rotated system logs older than 60 days" {...f.check('weekly')} />
        {d.last_clean && <span className="muted small">Last cleaned {fmtAgo(d.last_clean)}.</span>}
      </>}
      {d.care.on && w && !w.other && <div><Button icon="cleaning_services" onClick={async () => { const r = await POST('upkeep/rotate'); void done(); openDialog((c) => <Dialog title="Logs rotated" size="large" close={c}><LogView text={r.output} /></Dialog>); }}>Rotate now</Button></div>}
    </FormDialog>
  );
}

export default function Logs() {
  const src = useApi<{ sources: { id: string; label: string; group: string; size: number | null }[] }>('logs/sources');
  const [source, setSource] = useQueryState('source', 'journal');
  const care = useApi<CareInfo>('upkeep');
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
        <div className="form-grid log-tools">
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
            <IconButton icon="cleaning_services" label="Look after logs" onClick={() => { if (care.data) openDialog((close) => <CareForm d={care.data!} close={close} done={care.reload} />); }} />
            <CopyButton text={out.join('\n')} label="Copy" />
          </div>
        </div>
      </div>
      <div className="grow"><Load q={q} rows={14}>{() => <LogView text={out} />}</Load></div>
      <div className="muted small" style={{ padding: '4px var(--pad)', borderBlockStart: 'var(--hairline)' }}>{plural(out.length, 'line')}{query && ` matching “${query}”`}{follow && ' · following'}</div>
    </section>
  );
}
