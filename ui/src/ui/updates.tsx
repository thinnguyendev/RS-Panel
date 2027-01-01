/** New versions of the panel: what changed, and the update itself. */
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { BASE, POST, useApi } from '../api';
import { useSession } from '../app';
import { fmtAgo } from '../format';
import { Banner, Button, confirm, Dialog, IconButton, Load, LogView, openDialog, Panel, SettingRow, Skeleton, Status, Switch, Tag, toast } from './index';
import { openJob, type Job } from './shared';
import { PUT } from '../api';

interface Release { version: string; date: string; notes: string }
interface Updates { current: string; check: boolean; checked_at: number; error: string; newer: Release[]; history: Release[]; obstacle: string | null; job: Job | null }

/** **bold**, `code` and links, as React nodes: nothing from GitHub becomes HTML. */
function inline(s: string): ReactNode[] {
  return s.split(/(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\(https:\/\/[^\s)]+\))/).map((p, i) => {
    if (p.startsWith('**') && p.length > 4) return <strong key={i}>{p.slice(2, -2)}</strong>;
    if (p.startsWith('`') && p.length > 2) return <code key={i} className="mono">{p.slice(1, -1)}</code>;
    const l = /^\[([^\]]+)\]\((https:\/\/[^\s)]+)\)$/.exec(p);
    return l ? <a key={i} href={l[2]} target="_blank" rel="noreferrer">{l[1]}</a> : p;
  });
}
function Notes({ text }: { text: string }) {
  const out: ReactNode[] = [];
  let list: ReactNode[] = [];
  const flush = () => { if (list.length) { out.push(<ul key={out.length}>{list}</ul>); list = []; } };
  text.split('\n').forEach((raw, i) => {
    const l = raw.trim();
    if (l.startsWith('- ')) { list.push(<li key={i}>{inline(l.slice(2))}</li>); return; }
    flush();
    if (/^#+ /.test(l)) out.push(<h4 key={i}>{l.replace(/^#+ /, '')}</h4>);
    else if (l) out.push(<p key={i}>{inline(l)}</p>);
  });
  flush();
  return <div className="notes-md">{out}</div>;
}
function Versions({ list, current }: { list: Release[]; current: string }) {
  return <>{list.map((r) => <section key={r.version} className="version"><h3 className="row">{r.version}{r.version === current && <Tag>installed</Tag>}<span className="muted small">{r.date}</span></h3><Notes text={r.notes} /></section>)}</>;
}

/** Follows an update. The panel goes away for some seconds and signs everybody out, so it asks the public status. */
function Progress({ job, version, close }: { job: Job; version: string; close: () => void }) {
  const [log, setLog] = useState('');
  const [end, setEnd] = useState<'done' | 'failed' | 'away' | null>(null);
  const over = useRef(false);
  useEffect(() => {
    let timer = 0, live = true, gone = false;
    const from = Date.now();
    const ask = async (path: string) => { const r = await fetch(`${BASE}api/${path}`, { credentials: 'same-origin', cache: 'no-store' }); return { status: r.status, data: r.ok ? await r.json() : null }; };
    const finish = (e: 'done' | 'failed' | 'away') => { over.current = true; setEnd(e); if (e === 'done') setTimeout(() => location.reload(), 1800); };
    const tick = async () => {
      if (!live) return;
      try {
        const s = await ask('auth/status');
        if (!s.data) throw new Error('away');
        if (s.data.version === version) { if (live) finish('done'); return; }
        const j = await ask(`jobs/${job.id}`);
        if (!live) return;
        if (j.data) { setLog(j.data.log); if (j.data.job.status !== 'running') { finish('failed'); return; } }
        // The old version answers again without knowing this session: it was put back.
        else if (j.status === 401 && gone) { finish('failed'); return; }
      } catch { gone = true; }
      if (Date.now() - from > 600_000) { finish('away'); return; }
      timer = window.setTimeout(tick, 1200);
    };
    void tick();
    return () => { live = false; clearTimeout(timer); };
  }, [job.id, version]);
  return (
    <Dialog size="large" title={`Updating to ${version}`} close={close} sticky={!end} actions={end && end !== 'done' && <Button kind="tonal" onClick={() => location.reload()}>Reload</Button>}>
      {end === 'done' ? <Banner tone="ok">RS Panel {version} is running. The page reloads now; sign in again if you are asked to.</Banner>
        : end === 'failed' ? <Banner tone="bad">The update did not work, and the previous version is running. The reason is under Settings, Updates.</Banner>
          : end === 'away' ? <Banner tone="warn">The panel has not answered for a while. Look at it with <span className="mono">rspanel status</span> on the server.</Banner>
            : <Banner tone="info">The panel stops for a few seconds. Websites, databases and containers keep running. Leave this page open.</Banner>}
      {log ? <LogView text={log} height="min(40vh, 340px)" /> : <Skeleton rows={4} />}
    </Dialog>
  );
}
function Offer({ close }: { close: () => void }) {
  const q = useApi<Updates>('update');
  const [busy, setBusy] = useState(false);
  const open = useApi<{ terminals: { ended: boolean }[] }>('terminals').data?.terminals.filter((t) => !t.ended).length ?? 0;
  const next = q.data?.newer[0];
  return (
    <Dialog size="large" title={next ? `RS Panel ${next.version}` : 'Updates'} meta={q.data && `This server runs ${q.data.current}`} close={close} actions={<>
      <Button kind="text" onClick={close}>Later</Button>
      {next && !q.data!.obstacle && <Button kind="filled" icon="system_update_alt" busy={busy} onClick={async () => {
        setBusy(true);
        try {
          const { job } = await POST<{ job: Job }>('update', { version: next.version });
          close();
          openDialog((c) => <Progress job={job} version={next.version} close={c} />);
        } finally { setBusy(false); }
      }}>Update now</Button>}
    </>}>
      {next && !q.data!.obstacle && open > 0 && <Banner tone="warn">{open === 1 ? 'One terminal is open. Updating ends it and what runs in it.' : `${open} terminals are open. Updating ends them and what runs in them.`}</Banner>}
      <Load q={q}>{(d) => <>
        {d.obstacle && <Banner tone="warn">{d.obstacle}</Banner>}
        {d.newer.length ? <Versions list={d.newer} current={d.current} /> : <p>This is the newest version.</p>}
      </>}</Load>
    </Dialog>
  );
}
export const openUpdate = () => { openDialog((close) => <Offer close={close} />); };

/** In the top bar, only when there is something new. */
export function UpdateButton() {
  const { health } = useSession();
  if (!health.update) return null;
  return <span className="badge-wrap"><IconButton icon="system_update_alt" label={`Update to RS Panel ${health.update}`} onClick={openUpdate} /><span className="badge dot" aria-hidden="true" /></span>;
}

export function Updates() {
  const { refresh } = useSession();
  const q = useApi<Updates>('update');
  return (
    <Panel title="Updates" actions={<Button icon="refresh" onClick={async () => { const d = await POST<Updates>('update/check'); await q.reload(); refresh(); if (d.error) throw new Error(d.error); if (!d.newer.length) toast('This is the newest version'); }}>Check now</Button>}><Load q={q} rows={2}>{(d) => {
      const next = d.newer[0];
      return <>
        <SettingRow title={next ? <Status tone="info">RS Panel {next.version} is available</Status> : <Status tone="ok">RS Panel {d.current}</Status>}
          hint={next ? `This server runs ${d.current}.` : d.error || (d.checked_at ? `The newest version, checked ${fmtAgo(d.checked_at)}.` : 'Not checked yet.')}>
          <Button kind="text" onClick={() => { openDialog((close) => <Dialog size="large" title="Changelog" close={close}><Versions list={[...d.newer, ...d.history]} current={d.current} /></Dialog>); }}>Changelog</Button>
          {next && <Button kind="filled" onClick={openUpdate}>Update</Button>}
        </SettingRow>
        {d.job?.status === 'failed' && <Banner tone="warn" action={<Button kind="text" onClick={() => openJob(d.job!)}>Show</Button>}>The last update did not work ({fmtAgo(d.job.started)}).</Banner>}
        <SettingRow title="Look for updates" hint="Asks GitHub twice a day. A new version appears in the top bar, under Alerts and in your notification channels.">
          <Switch label="Look for updates" hideLabel checked={d.check} onChange={async (check) => {
            if (!check && !(await confirm({ title: 'Stop looking for updates?', body: 'You will not hear about new versions, also not about security fixes.', action: 'Stop' }))) return;
            await PUT('update', { check }); await q.reload(); refresh();
          }} />
        </SettingRow>
      </>;
    }}</Load></Panel>
  );
}
