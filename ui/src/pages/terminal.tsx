import { FitAddon } from '@xterm/addon-fit';
import { Terminal as XTerm } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { useCallback, useEffect, useRef, useState } from 'react';
import { enc, wsUrl } from '../api';
import { href, setLeaveGuard, useRoute } from '../router';
import { Button, confirm, Icon, Status } from '../ui';

const KEYS: [string, string][] = [['Esc', '\x1b'], ['Tab', '\t'], ['↑', '\x1b[A'], ['↓', '\x1b[B'], ['←', '\x1b[D'], ['→', '\x1b[C'], ['^C', '\x03'], ['|', '|'], ['/', '/'], ['-', '-'], ['~', '~']];

export default function Terminal() {
  const box = useRef<HTMLDivElement>(null);
  const ws = useRef<WebSocket | null>(null);
  const term = useRef<XTerm | null>(null);
  const ctrl = useRef(false);
  const [ctrlOn, setCtrlOn] = useState(false);
  const [state, setState] = useState<'connecting' | 'open' | 'closed'>('connecting');
  const [session, setSession] = useState(0);
  const typed = useRef(false);
  // Taken once: another link to this page must not end a running shell.
  const query = useRoute().query;
  const [dir] = useState(() => query.get('dir'));

  const send = useCallback((s: string) => { if (ws.current?.readyState === 1) ws.current.send(s); }, []);
  const setCtrl = (v: boolean) => { ctrl.current = v; setCtrlOn(v); };

  useEffect(() => {
    setState('connecting');
    typed.current = false;
    const css = getComputedStyle(document.documentElement);
    const color = (name: string) => css.getPropertyValue(`--term-${name}`).trim();
    const t = new XTerm({ cursorBlink: true, scrollback: 10_000, fontSize: matchMedia('(max-width: 599px)').matches ? 12 : 13, fontFamily: "'Roboto Mono', ui-monospace, Menlo, Consolas, monospace", theme: { background: color('bg'), foreground: color('fg'), cursor: color('cursor'), selectionBackground: color('selection') } });
    const fit = new FitAddon();
    t.loadAddon(fit);
    t.open(box.current!);
    term.current = t;
    const s = new WebSocket(wsUrl(dir === null ? 'terminal' : `terminal?dir=${enc(dir)}`));
    s.binaryType = 'arraybuffer';
    ws.current = s;
    const resize = () => { try { fit.fit(); } catch { return; } if (s.readyState === 1) s.send(JSON.stringify({ type: 'resize', cols: t.cols, rows: t.rows })); };
    s.onopen = () => { setState('open'); resize(); t.focus(); };
    s.onmessage = (e) => t.write(e.data instanceof ArrayBuffer ? new Uint8Array(e.data) : e.data);
    s.onclose = () => { setState('closed'); t.write('\r\n\x1b[90m[session ended]\x1b[0m\r\n'); };
    t.onData((d) => {
      typed.current = true;
      // The on-screen Ctrl key applies to the next letter typed.
      if (ctrl.current && /^[a-z]$/i.test(d)) { setCtrl(false); d = String.fromCharCode(d.toUpperCase().charCodeAt(0) - 64); }
      if (s.readyState === 1) s.send(d);
    });
    const ro = new ResizeObserver(resize);
    ro.observe(box.current!);
    void document.fonts.load("13px 'Roboto Mono'").then(resize);
    return () => { ro.disconnect(); s.onclose = null; s.close(); t.dispose(); };
  }, [session]);

  useEffect(() => {
    if (state !== 'open') return;
    setLeaveGuard(async () => !typed.current || confirm({ title: 'Close this shell?', body: 'Leaving the page ends the session and anything running in it.', action: 'Close shell' }));
    return () => setLeaveGuard(null);
  }, [state]);

  return (
    <section className="panel fill-panel">
      <header className="panel-head">
        <Status tone={state === 'open' ? 'ok' : state === 'closed' ? 'bad' : 'neutral'}>{state === 'open' ? 'Connected' : state === 'closed' ? 'Disconnected' : 'Connecting…'}</Status>
        {dir === null ? <span className="grow" /> : <a className="term-dir grow" href={href('/files', dir ? { path: dir } : undefined)} title="Back to this folder in Files"><Icon name="folder" /><span className="clip mono">{dir || 'Top folder'}</span></a>}
        <Button icon="restart_alt" kind={state === 'closed' ? 'filled' : 'text'} onClick={() => setSession(session + 1)}>{state === 'closed' ? 'Reconnect' : 'New session'}</Button>
      </header>
      <div className="grow" style={{ overflow: 'hidden' }}><div className="term" ref={box} /></div>
      <div className="keys" onPointerDown={(e) => e.preventDefault()}>
        <button type="button" aria-pressed={ctrlOn} onClick={() => { setCtrl(!ctrl.current); term.current?.focus(); }}>Ctrl</button>
        {KEYS.map(([l, k]) => <button key={l} type="button" onClick={() => { typed.current = true; send(k); term.current?.focus(); }}>{l}</button>)}
      </div>
    </section>
  );
}
