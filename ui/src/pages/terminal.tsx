import { FitAddon } from '@xterm/addon-fit';
import { Terminal as XTerm } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { useCallback, useEffect, useRef, useState } from 'react';
import { ApiError, DEL, enc, GET, POST, PUT, wsUrl } from '../api';
import { href, useQueryState, useRoute } from '../router';
import { Banner, Button, confirm, FormDialog, Icon, IconButton, openDialog, Status, Switch, TextField, toast, useForm } from '../ui';

const KEYS: [string, string][] = [['Esc', '\x1b'], ['Tab', '\t'], ['↑', '\x1b[A'], ['↓', '\x1b[B'], ['←', '\x1b[D'], ['→', '\x1b[C'], ['^C', '\x03'], ['|', '|'], ['/', '/'], ['-', '-'], ['~', '~']];

/** A shell on the server. It goes on when this page is closed or reloaded. */
interface Term { id: string; number: number; name: string; keep: boolean; root: boolean; dir: string | null; created: number; ended: boolean }
type State = 'connecting' | 'open' | 'ended';
interface Handle { send: (s: string) => void; focus: () => void }

const ACTIVE = 'rspanel.terminal', KEEP = 'rspanel.terminal.keep';
/** "user@host: ~/folder" is mostly the same in every tab. */
const short = (title: string) => title.replace(/^\S+@\S+:\s*/, '').trim();
const key = new TextEncoder();

export default function Terminal() {
  const [tabs, setTabs] = useState<Term[] | null>(null);
  const [active, setActive] = useState(() => sessionStorage.getItem(ACTIVE) ?? '');
  const [states, setStates] = useState<Record<string, State>>({});
  const [titles, setTitles] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  const [ctrlOn, setCtrlOn] = useState(false);
  const ctrl = useRef(false);
  const shown = useRef(new Set<string>());
  const typed = useRef(new Set<string>());
  const handles = useRef(new Map<string, Handle>());
  const strip = useRef<HTMLDivElement>(null);
  const starting = useRef<Promise<void> | null>(null);
  const query = useRoute().query;
  const [, setDir] = useQueryState<string>('dir', '');
  const wanted = query.get('dir');

  const setCtrl = (v: boolean) => { ctrl.current = v; setCtrlOn(v); };
  const open = useCallback((dir: string | null, instead?: string) => {
    starting.current ??= (async () => {
      try {
        const t = await POST<Term>('terminals', { dir, keep: localStorage.getItem(KEEP) !== '0' });
        setTabs((l) => (l ?? []).some((x) => x.id === instead) ? l!.map((x) => (x.id === instead ? t : x)) : [...(l ?? []), t]);
        setActive(t.id);
        setError(null);
      } catch (e) { setError((e as Error).message); setTabs((l) => l ?? []); } finally { starting.current = null; }
    })();
    return starting.current;
  }, []);

  /** Shells of this account, also those opened in another window. */
  const refresh = useCallback(async () => {
    const { terminals } = await GET<{ terminals: Term[] }>('terminals');
    setTabs((l) => {
      const known = new Set(l?.map((x) => x.id));
      // A tab that is gone on the server stays until it is closed here.
      return [...(l ?? []).map((x) => terminals.find((t) => t.id === x.id) ?? { ...x, ended: true }), ...terminals.filter((t) => !known.has(t.id))];
    });
    return terminals;
  }, []);

  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        const all = await refresh();
        if (!live) return;
        setError(null);
        if (!all.length && !location.hash.includes('dir=')) await open(null);
      } catch (e) { if (live) setError((e as Error).message); }
    })();
    const back = () => { if (!document.hidden) void refresh().catch(() => {}); };
    document.addEventListener('visibilitychange', back);
    return () => { live = false; document.removeEventListener('visibilitychange', back); };
  }, [refresh, open]);

  // "Open terminal here" adds a tab once; reloading must not add another.
  useEffect(() => {
    if (wanted === null || !tabs) return;
    setDir('');
    void open(wanted);
  }, [wanted, tabs, open]);

  const current = tabs?.find((t) => t.id === active) ?? tabs?.at(-1);
  const id = current?.id;
  if (id) shown.current.add(id);
  useEffect(() => {
    if (!id) return;
    sessionStorage.setItem(ACTIVE, id);
    strip.current?.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    handles.current.get(id)?.focus();
  }, [id]);

  const label = (t: Term) => t.name || (titles[t.id] && titles[t.id] !== '~' ? `${t.number}: ${titles[t.id]}` : `Terminal ${t.number}`);
  const stateOf = (t: Term): State => (t.ended && !shown.current.has(t.id) ? 'ended' : states[t.id] ?? 'connecting');
  const change = async (t: Term, c: Partial<Pick<Term, 'name' | 'keep'>>) => {
    const n = await PUT<Term>(`terminals/${t.id}`, c);
    setTabs((l) => l!.map((x) => (x.id === n.id ? n : x)));
  };
  const close = async (t: Term) => {
    const ended = stateOf(t) === 'ended';
    if (!ended && (t.keep || typed.current.has(t.id)) && !(await confirm({ title: `Close ${label(t)}?`, body: 'This ends the shell and anything running in it.', action: 'Close terminal', danger: true }))) return;
    try { await DEL(`terminals/${t.id}`); } catch (e) { if (!(e instanceof ApiError && e.status === 404)) { toast((e as Error).message, 'error'); return; } }
    shown.current.delete(t.id);
    const at = tabs!.findIndex((x) => x.id === t.id);
    const rest = tabs!.filter((x) => x.id !== t.id);
    if (t.id === id) setActive((rest[at] ?? rest[at - 1])?.id ?? '');
    setTabs((l) => l!.filter((x) => x.id !== t.id));
  };
  const rename = (t: Term) => openDialog((done) => <Rename name={t.name} close={done} save={(name) => change(t, { name })} />);
  const move = (step: number) => {
    const next = tabs![(tabs!.findIndex((t) => t.id === id) + step + tabs!.length) % tabs!.length]!;
    setActive(next.id);
    requestAnimationFrame(() => strip.current?.querySelector<HTMLElement>('[aria-selected=true]')?.focus());
  };
  const state = current && stateOf(current);

  return (
    <section className="panel fill-panel">
      <div className="term-tabs">
        <div className="term-strip" role="tablist" aria-label="Terminals" ref={strip} onKeyDown={(e) => { if (e.key === 'ArrowRight') move(1); if (e.key === 'ArrowLeft') move(-1); }}>
          {tabs?.map((t) => (
            <span key={t.id} className="term-tab" data-on={t.id === id || undefined} data-ended={stateOf(t) === 'ended' || undefined}>
              <button type="button" role="tab" aria-selected={t.id === id} tabIndex={t.id === id ? 0 : -1} title={label(t)} onClick={() => { setActive(t.id); handles.current.get(t.id)?.focus(); }} onDoubleClick={() => rename(t)} onAuxClick={(e) => { if (e.button === 1) void close(t); }}>
                <Icon name="terminal" /><span className="clip">{label(t)}</span>
              </button>
              <IconButton icon="close" label={`Close ${label(t)}`} onClick={() => close(t)} />
            </span>
          ))}
        </div>
        <IconButton icon="add" label="New terminal" disabled={!tabs} onClick={() => open(null)} />
      </div>
      {error && <Banner tone="bad" action={<Button kind="text" onClick={() => open(null)}>Try again</Button>}>{error}</Banner>}
      {current && (
        <header className="panel-head term-head">
          <Status tone={state === 'open' ? 'ok' : state === 'ended' ? 'bad' : 'neutral'}>{state === 'open' ? 'Connected' : state === 'ended' ? 'Ended' : 'Connecting…'}</Status>
          {startedIn(current)}
          {state === 'ended'
            ? <Button icon="restart_alt" kind="filled" onClick={() => open(null, current.id)}>Start again</Button>
            : <span className="term-keep" title={current.keep ? 'Runs until you close it' : 'Ends 10 minutes after you leave this page'}><Switch label="Keep running" checked={current.keep} onChange={(keep) => { localStorage.setItem(KEEP, keep ? '1' : '0'); return change(current, { keep }); }} /></span>}
          {state !== 'ended' && <IconButton icon="edit" label="Rename" onClick={() => rename(current)} />}
        </header>
      )}
      <div className="grow terms">
        {tabs?.filter((t) => shown.current.has(t.id)).map((t) => (
          <Screen key={t.id} id={t.id} on={t.id === id} ctrl={ctrl} setCtrl={setCtrl}
            handle={(h) => { if (h) handles.current.set(t.id, h); else handles.current.delete(t.id); }}
            onState={(s) => setStates((m) => ({ ...m, [t.id]: s }))} onTitle={(s) => setTitles((m) => ({ ...m, [t.id]: short(s) }))} onType={() => typed.current.add(t.id)} />
        ))}
        {tabs && !tabs.length && !error && <div className="term-none"><Button icon="add" kind="filled" onClick={() => open(null)}>New terminal</Button></div>}
      </div>
      <div className="keys" onPointerDown={(e) => e.preventDefault()}>
        <button type="button" aria-pressed={ctrlOn} onClick={() => { setCtrl(!ctrl.current); if (id) handles.current.get(id)?.focus(); }}>Ctrl</button>
        {KEYS.map(([l, k]) => <button key={l} type="button" onClick={() => { const h = id && handles.current.get(id); if (h) { h.send(k); h.focus(); } }}>{l}</button>)}
      </div>
    </section>
  );
}

/** The folder it was started in, as a way back. */
function startedIn(t: Term) {
  return t.dir === null ? <span className="grow" /> : <a className="term-dir grow" href={href('/files', t.dir ? { path: t.dir } : undefined)} title="Back to this folder in Files"><Icon name="folder" /><span className="clip mono">{t.dir || 'Top folder'}</span></a>;
}

function Rename({ name, save, close }: { name: string; save: (name: string) => Promise<void>; close: () => void }) {
  const f = useForm({ name });
  return (
    <FormDialog size="small" title="Rename terminal" submit="Rename" close={close} onSubmit={() => save(f.v.name)}>
      <TextField label="Name" hint="Empty: the name that the shell gives itself" maxLength={40} {...f.bind('name')} />
    </FormDialog>
  );
}

/** One shell on the screen. Reconnects on its own; what was printed meanwhile comes from the server. */
function Screen({ id, on, ctrl, setCtrl, handle, onState, onTitle, onType }: {
  id: string; on: boolean; ctrl: { current: boolean }; setCtrl: (v: boolean) => void;
  handle: (h: Handle | null) => void; onState: (s: State) => void; onTitle: (s: string) => void; onType: () => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const visible = useRef(on);
  visible.current = on;
  const cb = useRef({ setCtrl, handle, onState, onTitle, onType });
  cb.current = { setCtrl, handle, onState, onTitle, onType };

  useEffect(() => {
    const css = getComputedStyle(document.documentElement);
    const color = (name: string) => css.getPropertyValue(`--term-${name}`).trim();
    const t = new XTerm({ cursorBlink: true, scrollback: 10_000, fontSize: matchMedia('(max-width: 599px)').matches ? 12 : 13, fontFamily: "'Roboto Mono', ui-monospace, Menlo, Consolas, monospace", theme: { background: color('bg'), foreground: color('fg'), cursor: color('cursor'), selectionBackground: color('selection') } });
    const fit = new FitAddon();
    t.loadAddon(fit);
    t.open(box.current!);
    let s: WebSocket | null = null;
    let over = false, wait = 500, timer = 0;
    // Old output may hold questions to the terminal. Answering them again
    // would type the answers into the shell.
    let replay = false, muted = false;

    const tell = (m: object) => { if (s?.readyState === 1) s.send(JSON.stringify(m)); };
    const resize = () => { try { fit.fit(); } catch { return; } tell({ type: 'resize', cols: t.cols, rows: t.rows }); };
    const send = (d: string) => { if (s?.readyState === 1) s.send(key.encode(d)); };
    const end = () => { over = true; cb.current.onState('ended'); t.write('\r\n\x1b[90m[session ended]\x1b[0m\r\n'); };
    const again = () => { clearTimeout(timer); timer = window.setTimeout(connect, wait); wait = Math.min(wait * 2, 10_000); };
    const lost = async () => {
      if (over) return;
      cb.current.onState('connecting');
      try {
        const { terminals } = await GET<{ terminals: Term[] }>('terminals');
        if (!over && !terminals.some((x) => x.id === id)) { end(); return; }
      } catch { /* the panel restarts, or there is no network */ }
      if (!over) again();
    };
    function connect() {
      if (over) return;
      const w = new WebSocket(wsUrl(`terminal?id=${enc(id)}`));
      w.binaryType = 'arraybuffer';
      s = w;
      w.onopen = () => { wait = 500; cb.current.onState('open'); };
      w.onmessage = (e) => {
        if (e.data instanceof ArrayBuffer) {
          const first = replay;
          replay = false;
          if (first) { muted = true; t.write(new Uint8Array(e.data), () => { muted = false; }); } else t.write(new Uint8Array(e.data));
          return;
        }
        const m = JSON.parse(e.data);
        if (m.type === 'hello') { t.reset(); replay = m.replay; resize(); }
        if (m.type === 'exit') end();
      };
      w.onclose = () => { if (s === w) { s = null; void lost(); } };
    }
    const sub = [
      t.onTitleChange((x) => cb.current.onTitle(x)),
      t.onData((d) => {
        if (muted) return;
        cb.current.onType();
        // The on-screen Ctrl key applies to the next letter typed.
        if (ctrl.current && /^[a-z]$/i.test(d)) { cb.current.setCtrl(false); d = String.fromCharCode(d.toUpperCase().charCodeAt(0) - 64); }
        send(d);
      }),
      t.onBinary((d) => { if (!muted && s?.readyState === 1) s.send(Uint8Array.from(d, (c) => c.charCodeAt(0))); }),
    ];
    const wake = () => { if (!document.hidden && !s && !over) { wait = 500; clearTimeout(timer); connect(); } };
    const ping = window.setInterval(() => tell({ type: 'ping' }), 25_000);
    document.addEventListener('visibilitychange', wake);
    window.addEventListener('online', wake);
    const ro = new ResizeObserver(resize);
    ro.observe(box.current!);
    void document.fonts.load("13px 'Roboto Mono'").then(() => { if (!over) resize(); });
    cb.current.handle({ send: (d) => { cb.current.onType(); send(d); }, focus: () => t.focus() });
    cb.current.onState('connecting');
    connect();
    if (visible.current) t.focus();
    return () => {
      over = true;
      clearTimeout(timer);
      clearInterval(ping);
      ro.disconnect();
      sub.forEach((x) => x.dispose());
      document.removeEventListener('visibilitychange', wake);
      window.removeEventListener('online', wake);
      cb.current.handle(null);
      if (s) { s.onclose = null; s.close(); }
      t.dispose();
    };
  }, [id]);

  return <div className="term" data-off={!on || undefined} aria-hidden={!on} inert={!on} ref={box} />;
}
