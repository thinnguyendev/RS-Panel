/** Dialogs, confirmations and snackbars, callable from anywhere. */
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { Banner, Button, Icon, IconButton, TextField, type IconName } from './index';

function store<T>(value: T) {
  const subs = new Set<() => void>();
  return {
    get: () => value,
    set: (v: T) => { value = v; subs.forEach((f) => f()); },
    use: () => useSyncExternalStore((f) => { subs.add(f); return () => { subs.delete(f); }; }, () => value),
  };
}
let nextId = 1;

// ---------------- dialogs ----------------

interface Entry { id: number; open: boolean; render: (close: () => void) => ReactNode }
const dialogs = store<Entry[]>([]);

/** Open a dialog; `render` receives the function that closes it. */
export function openDialog(render: Entry['render']): () => void {
  const id = nextId++;
  dialogs.set([...dialogs.get(), { id, open: true, render }]);
  return () => closeDialog(id);
}
function closeDialog(id: number) {
  dialogs.set(dialogs.get().map((d) => (d.id === id ? { ...d, open: false } : d)));
  // Keep the content mounted until the exit motion has finished.
  setTimeout(() => dialogs.set(dialogs.get().filter((d) => d.id !== id)), 280);
}
export function closeAllDialogs() { dialogs.get().forEach((d) => closeDialog(d.id)); }

export function DialogHost() {
  return <>{dialogs.use().map((d) => <DialogFrame key={d.id} open={d.open}>{d.render(() => closeDialog(d.id))}</DialogFrame>)}</>;
}
function DialogFrame({ open, children }: { open: boolean; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const el = ref.current!;
    if (open && !el.open) el.showModal();
    if (!open && el.open) el.close();
  }, [open]);
  return (
    <dialog ref={ref} className="dialog"
      onCancel={(e) => { e.preventDefault(); ref.current?.querySelector<HTMLElement>('[data-dismiss]')?.click(); }}
      onKeyDown={(e) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); ref.current?.querySelector<HTMLElement>('[data-dismiss]')?.click(); } }}
      onMouseDown={(e) => { if (e.target === ref.current) ref.current.dataset.press = '1'; }}
      onClick={(e) => {
        const el = ref.current!;
        if (e.target === el && el.dataset.press) el.querySelector<HTMLElement>('[data-dismiss=soft]')?.click();
        delete el.dataset.press;
      }}>
      {children}
    </dialog>
  );
}

/** Dialog chrome. `size="full"` fills the screen (editors, logs). */
export function Dialog({ title, meta, close, children, actions, size = 'normal', head, sticky }: {
  title: ReactNode; meta?: ReactNode; close: () => void; children: ReactNode; actions?: ReactNode; size?: 'small' | 'normal' | 'large' | 'full'; head?: ReactNode;
  /** Clicking outside does not close it (forms with input). */
  sticky?: boolean;
}) {
  return (
    <div className={`sheet ${size}`}>
      <header>
        <div className="grow"><h2 className="clip">{title}</h2>{meta && <div className="muted small clip">{meta}</div>}</div>
        {head}
        <span className="row" data-dismiss={sticky ? 'hard' : 'soft'} onClick={(e) => { if (e.target === e.currentTarget) close(); }}><IconButton icon="close" label="Close" onClick={close} /></span>
      </header>
      <div className="sheet-body">{children}</div>
      {actions && <footer>{actions}</footer>}
    </div>
  );
}

/** A form in a dialog: submits once, shows errors inline, closes on success.
 *  An error without a message keeps it open for a second step. */
export function FormDialog({ title, submit, onSubmit, close, children, danger, size, disabled }: {
  title: ReactNode; submit: string; onSubmit: () => unknown; close: () => void; children: ReactNode; danger?: boolean; size?: 'small' | 'normal' | 'large'; disabled?: boolean;
}) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <form className="contents" onSubmit={async (e) => {
      e.preventDefault();
      if (busy) return;
      setError(null);
      setBusy(true);
      try { await onSubmit(); close(); } catch (err) { setError((err as Error).message || null); setBusy(false); }
    }}>
      <Dialog title={title} close={close} size={size} sticky actions={<><Button kind="text" onClick={close}>Cancel</Button><Button type="submit" kind="filled" danger={danger} busy={busy} disabled={disabled}>{submit}</Button></>}>
        {error && <Banner tone="bad">{error}</Banner>}
        {children}
      </Dialog>
    </form>
  );
}

export interface ConfirmOptions { title: string; body?: ReactNode; action: string; danger?: boolean; /** Text that must be typed to enable the action. */ type?: string }
export function confirm(o: ConfirmOptions): Promise<boolean> {
  return new Promise((resolve) => {
    openDialog((close) => <Confirm o={o} done={(v) => { resolve(v); close(); }} />);
  });
}
function Confirm({ o, done }: { o: ConfirmOptions; done: (v: boolean) => void }) {
  const [typed, setTyped] = useState('');
  return (
    <form className="contents" onSubmit={(e) => { e.preventDefault(); done(true); }}>
      <Dialog size="small" title={o.title} close={() => done(false)}
        actions={<><Button kind="text" onClick={() => done(false)}>Cancel</Button><Button type="submit" kind="filled" danger={o.danger} disabled={!!o.type && typed.trim() !== o.type}>{o.action}</Button></>}>
        {o.body && <div className="break">{o.body}</div>}
        {o.type && <TextField label={`Type ${o.type} to confirm`} mono value={typed} onChange={setTyped} autoFocus />}
      </Dialog>
    </form>
  );
}

// ---------------- snackbars ----------------

interface Toast { id: number; text: string; kind: 'ok' | 'error'; leaving?: boolean; action?: { label: string; onClick: () => void } }
const toasts = store<Toast[]>([]);
const drop = (id: number) => {
  toasts.set(toasts.get().map((t) => (t.id === id ? { ...t, leaving: true } : t)));
  setTimeout(() => toasts.set(toasts.get().filter((t) => t.id !== id)), 180);
};
export function toast(text: string, kind: Toast['kind'] = 'ok', action?: Toast['action']) {
  const id = nextId++;
  toasts.set([...toasts.get().slice(-2), { id, text, kind, action }]);
  setTimeout(() => drop(id), kind === 'error' ? 8000 : action ? 6000 : 3500);
}
const KIND_ICON: Record<Toast['kind'], IconName> = { ok: 'check_circle', error: 'error' };
export function SnackHost() {
  const list = toasts.use();
  const ref = useRef<HTMLDivElement>(null);
  const newest = list[list.length - 1]?.id;
  // Re-entering the top layer puts new messages above any open dialog.
  useEffect(() => {
    const el = ref.current!;
    if (el.matches(':popover-open')) el.hidePopover();
    if (newest) el.showPopover();
  }, [newest]);
  return (
    <div ref={ref} popover="manual" className="snacks" role="status" aria-live="polite">
      {list.map((t) => (
        <div key={t.id} className={`snack ${t.kind}${t.leaving ? ' leaving' : ''}`}>
          <Icon name={KIND_ICON[t.kind]} /><span className="grow break">{t.text}</span>
          {t.action && <button type="button" className="snack-action" onClick={() => { t.action!.onClick(); drop(t.id); }}>{t.action.label}</button>}
          <button type="button" className="snack-close" aria-label="Dismiss" onClick={() => drop(t.id)}><Icon name="close" /></button>
        </div>
      ))}
    </div>
  );
}
