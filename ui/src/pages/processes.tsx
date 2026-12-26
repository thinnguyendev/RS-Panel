import { POST, useApi } from '../api';
import { fmtBytes, fmtDuration, plural } from '../format';
import { useQueryState } from '../router';
import { confirm, CopyButton, Dialog, Facts, IconButton, Load, openDialog, Panel, Search, Table, toast } from '../ui';
import { useState } from 'react';

export default function Processes() {
  const [live, setLive] = useState(true);
  const q = useApi<{ processes: any[] }>('processes', live ? 4000 : 0);
  const [find, setFind] = useQueryState('q', '');
  const signal = async (p: any, sig: 'TERM' | 'KILL') => {
    if (!(await confirm({ title: sig === 'KILL' ? `Force ${p.name} to stop?` : `Stop ${p.name}?`, body: sig === 'KILL' ? 'The process ends at once and cannot save its work.' : `Process ${p.pid} is asked to finish and exit.`, action: sig === 'KILL' ? 'Force stop' : 'Stop', danger: true }))) return;
    await POST(`processes/${p.pid}/signal`, { name: p.name, signal: sig });
    toast('Signal sent');
    setTimeout(() => void q.reload(), 700);
  };
  return (
    <Panel title="Processes" meta={q.data && `busiest ${plural(q.data.processes.length, 'process', 'processes')}`} actions={<><Search value={find} onChange={setFind} /><IconButton icon={live ? 'pause' : 'play_arrow'} label={live ? 'Pause updates' : 'Resume updates'} onClick={() => setLive(!live)} /></>}>
      <Load q={q} rows={12}>{(d) => <Table rows={d.processes} id={(p) => p.pid} sort={[1, -1]} limit={150} filter={[find, (p) => `${p.name} ${p.command} ${p.user} ${p.pid}`]}
        onOpen={(p) => { openDialog((close) => <Dialog title={p.name} meta={`PID ${p.pid}`} close={close}><Facts items={[['User', p.user], ['CPU', `${p.cpu.toFixed(1)}%`], ['Memory', fmtBytes(p.mem)], ['Running for', fmtDuration(Math.max(0, Date.now() / 1000 - p.started))]]} /><pre className="command" tabIndex={0}>{p.command || p.name}</pre><div className="row"><CopyButton text={p.command || p.name} label="Copy command" /></div></Dialog>); }}
        columns={[
          { head: 'Name', sort: (p) => p.name, cell: (p) => <span className="cap" title={p.name}>{p.name}</span> },
          { head: 'CPU', end: true, sort: (p) => p.cpu, cell: (p) => `${p.cpu.toFixed(1)}%` },
          { head: 'Memory', end: true, sort: (p) => p.mem, cell: (p) => fmtBytes(p.mem) },
          { head: 'User', sort: (p) => p.user, cell: (p) => p.user },
          { head: 'PID', end: true, sort: (p) => p.pid, cell: (p) => p.pid },
          { head: 'Command', grow: true, wideOnly: true, cell: (p) => <span className="mono muted line">{p.command}</span> },
        ]} actions={(p) => [{ label: 'Stop', icon: 'close', onClick: () => signal(p, 'TERM') }, { label: 'Force stop', icon: 'block', danger: true, onClick: () => signal(p, 'KILL') }]} />}</Load>
    </Panel>
  );
}
