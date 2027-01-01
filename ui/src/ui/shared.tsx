/** Building blocks that talk to the API: jobs, log dialogs, editor dialogs. */
import { lazy, Suspense, useEffect, useState } from 'react';
import { GET, isMember, POST, useApi } from '../api';
import { fmtAgo, fmtDuration } from '../format';
import { useCompact } from '../prefs';
import { Banner, Button, confirm, CopyButton, Dialog, IconButton, Load, LogView, openDialog, Search, Skeleton, Status, toast, type Tone } from './index';

const LazyEditor = lazy(() => import('./editor'));
export function CodeEditor(p: Parameters<typeof LazyEditor>[0] & { height?: string }) {
  return <div className="contents" style={{ '--code-h': p.height } as object}><Suspense fallback={<Skeleton rows={8} />}><LazyEditor {...p} /></Suspense></div>;
}

export interface Job { id: string; kind: string; title: string; user: string; started: number; finished: number | null; status: 'running' | 'success' | 'failed' | 'interrupted'; exit_code: number | null }
export const JOB_TONE: Record<Job['status'], Tone> = { running: 'info', success: 'ok', failed: 'bad', interrupted: 'warn' };
const JOB_LABEL: Record<Job['status'], string> = { running: 'Running', success: 'Finished', failed: 'Failed', interrupted: 'Interrupted' };
export const JobStatus = ({ job }: { job: Job }) => <Status tone={JOB_TONE[job.status]}>{JOB_LABEL[job.status]}{job.status === 'failed' && job.exit_code !== null && ` (exit ${job.exit_code})`}</Status>;

/** Tells the notification list that alerts were read, resolved or checked. */
export const alertEvents = new EventTarget();
export interface Alert { id: number; ts: string; key: string; severity: string; title: string; detail: string | null; resolved_at: string | null; read: boolean }
export const ALERT_TONE: Record<string, Tone> = { critical: 'bad', warning: 'warn', info: 'info' };
export async function markAlerts(ids: number[], read = true) {
  await POST('alerts/read', { ids, read });
  alertEvents.dispatchEvent(new Event('change'));
}

/** Tells the shell to refresh its running-jobs indicator. */
export const jobEvents = new EventTarget();

/** Follow a background job; `done` runs once when it finishes. */
export function openJob(job: Job, done?: () => void) {
  jobEvents.dispatchEvent(new Event('change'));
  openDialog((close) => <JobDialog id={job.id} title={job.title} close={close} done={done} />);
}
/** POST that starts a job, then follow it. */
export async function startJob(request: Promise<{ job: Job }>, done?: () => void) {
  openJob((await request).job, done);
}
function JobDialog({ id, title, close, done }: { id: string; title: string; close: () => void; done?: () => void }) {
  const [state, setState] = useState<{ job: Job; log: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let timer = 0, live = true, sawRunning = false;
    const tick = async () => {
      try {
        const r = await GET<{ job: Job; log: string }>(`jobs/${id}`);
        if (!live) return;
        setState(r);
        setError(null);
        if (r.job.status === 'running') { sawRunning = true; timer = window.setTimeout(tick, 1000); } else {
          jobEvents.dispatchEvent(new Event('change'));
          if (sawRunning || Date.now() / 1000 - r.job.started < 10) done?.();
        }
      } catch (e) {
        // The panel itself may be restarting during an upgrade: keep trying.
        if (live) { setError((e as Error).message); timer = window.setTimeout(tick, 3000); }
      }
    };
    void tick();
    return () => { live = false; clearTimeout(timer); };
    // eslint-disable-next-line
  }, [id]);
  const j = state?.job;
  return (
    <Dialog size="large" title={title} close={close} meta={j && <>{j.user} · {fmtAgo(j.started)}{j.finished && ` · took ${fmtDuration(Math.max(0, j.finished - j.started))}`}</>}
      head={j && <JobStatus job={j} />}
      actions={<>
        {j?.status === 'running' && !isMember() && <Button danger kind="text" onClick={async () => {
          if (await confirm({ title: 'Stop this job?', body: 'Stopping a package upgrade or restore halfway can leave the system in an incomplete state.', action: 'Stop job', danger: true })) await POST(`jobs/${id}/cancel`);
        }}>Stop job</Button>}
        <Button kind="tonal" onClick={close}>{j?.status === 'running' ? 'Continue in background' : 'Close'}</Button>
      </>}>
      {error && <Banner tone="warn">{error} Retrying…</Banner>}
      {state ? <LogView text={state.log || (j?.status === 'running' ? 'Waiting for output…' : '')} height="min(46vh, 420px)" /> : <Skeleton rows={6} />}
    </Dialog>
  );
}

/** Row action for sub accounts: give something back to the administrators. */
export const handBack = (kind: string, name: string, done: () => unknown) => isMember() && {
  label: 'Hand back to administrators', icon: 'swap_horiz' as const, onClick: async () => {
    if (!(await confirm({ title: `Hand back ${name}?`, body: `You lose access to it, and administrators can see and change it. Only they can give it to you again.${kind === 'site' ? ' A PHP website is paused until an administrator starts it, and its FTP passwords stop working.' : kind === 'ftp' ? ' Its password stops working.' : ''}`, action: 'Hand back', danger: true }))) return;
    await POST('release', { kind, name });
    toast(`${name} was handed back`);
    await done();
  },
};

/** Show the tail of a log endpoint; `pick` extracts the text. */
export function openLog(title: string, path: string, pick: (r: any) => string | string[], meta?: string) {
  openDialog((close) => <LogDialog {...{ title, path, pick, meta, close }} />);
}
function LogDialog({ title, path, pick, meta, close }: { title: string; path: string; pick: (r: any) => string | string[]; meta?: string; close: () => void }) {
  const [follow, setFollow] = useState(false);
  const [find, setFind] = useState('');
  const compact = useCompact();
  const q = useApi(path, follow ? 3000 : 0);
  const lines = q.data ? pick(q.data) : [];
  const all = Array.isArray(lines) ? lines : lines.split('\n');
  const shown = find ? all.filter((l) => l.toLowerCase().includes(find.toLowerCase())) : all;
  return (
    <Dialog size="full" title={title} meta={meta} close={close} head={<>
      {!compact && <Search value={find} onChange={setFind} placeholder="Filter lines" />}
      <IconButton icon={follow ? 'pause' : 'play_arrow'} label={follow ? 'Stop following' : 'Follow'} selected={follow} onClick={() => setFollow(!follow)} />
      <IconButton icon="refresh" label="Refresh" onClick={q.reload} />
      <CopyButton text={shown.join('\n')} label="Copy log" />
    </>}>
      <Load q={q} rows={12}>{() => <LogView text={shown} />}</Load>
    </Dialog>
  );
}

/** Full-screen text editor that warns before dropping unsaved work. */
export function openEditor(o: { title: string; meta?: string; name: string; text: string; save?: (text: string) => Promise<unknown>; saveLabel?: string; keepOpen?: boolean }) {
  openDialog((close) => <EditorDialog {...o} close={close} />);
}
function EditorDialog({ title, meta, name, text, save, saveLabel = 'Save', keepOpen, close }: Parameters<typeof openEditor>[0] & { close: () => void }) {
  const [value, setValue] = useState(text);
  const [saved, setSaved] = useState(text);
  const [wrap, setWrap] = useState(matchMedia('(max-width: 839px)').matches);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const dirty = value !== saved;
  const leave = async () => {
    if (!dirty || (await confirm({ title: 'Discard changes?', body: `${title} has unsaved changes.`, action: 'Discard', danger: true }))) close();
  };
  const commit = async () => {
    if (!save || busy) return;
    setBusy(true);
    setError(null);
    try {
      await save(value);
      setSaved(value);
      toast('Saved');
      if (!keepOpen) close();
    } catch (e) { setError((e as Error).message); } finally { setBusy(false); }
  };
  useEffect(() => {
    if (!dirty) return;
    const stop = (e: BeforeUnloadEvent) => e.preventDefault();
    addEventListener('beforeunload', stop);
    return () => removeEventListener('beforeunload', stop);
  }, [dirty]);
  return (
    <Dialog size="full" sticky title={<>{title}{dirty && <span className="muted"> · unsaved</span>}</>} meta={meta} close={leave} head={<>
      <IconButton icon="wrap_text" label="Wrap lines" selected={wrap} onClick={() => setWrap(!wrap)} />
      {save && <Button kind="filled" busy={busy} disabled={!dirty} onClick={commit}>{saveLabel}</Button>}
    </>}>
      <div style={{ display: 'flex', flexDirection: 'column', blockSize: '100%', minBlockSize: 0 }}>
        {error && <Banner tone="bad"><span style={{ whiteSpace: 'pre-wrap' }}>{error}</span></Banner>}
        <div className="grow" style={{ minBlockSize: 0 }}><CodeEditor height="100%" name={name} value={text} onChange={setValue} onSave={() => void commit()} wrap={wrap} readOnly={!save} /></div>
      </div>
    </Dialog>
  );
}

export const randomPassword = (n = 20) => {
  const abc = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789-_';
  // Bytes past the last full multiple are dropped so every character is equally likely.
  const limit = 256 - (256 % abc.length);
  let out = '';
  while (out.length < n) for (const b of crypto.getRandomValues(new Uint8Array(n))) if (b < limit && out.length < n) out += abc[b % abc.length];
  return out;
};
