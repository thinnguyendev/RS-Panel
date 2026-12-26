/** RS Panel component kit. Pages compose these and never style themselves. */
import {
  createContext, useContext, useEffect, useId, useMemo, useRef, useState,
  type CSSProperties, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes, type TextareaHTMLAttributes,
} from 'react';
import type { Query } from '../api';
import { plural } from '../format';
import { useCompact } from '../prefs';
import { FILLED, ICONS } from './icons.gen';
import { toast } from './overlay';

export * from './overlay';

export type IconName = keyof typeof ICONS;
export type Tone = 'neutral' | 'ok' | 'warn' | 'bad' | 'info';
const cx = (...c: (string | false | null | undefined)[]) => c.filter(Boolean).join(' ');

export function Icon({ name, size, filled }: { name: IconName; size?: number; filled?: boolean }) {
  return (
    <svg className="icon" viewBox="0 -960 960 960" aria-hidden="true" style={size ? { inlineSize: size, blockSize: size } : undefined}>
      <path d={(filled && FILLED[name]) || ICONS[name]} />
    </svg>
  );
}

// ---------------- actions ----------------

/** Run an async action once: shows progress and reports failures by itself. */
export function useAction(fn?: () => unknown): [boolean, () => void] {
  const [busy, setBusy] = useState(false);
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  const run = async () => {
    if (!fn || busy) return;
    const r = fn();
    if (!(r instanceof Promise)) return;
    setBusy(true);
    try { await r; } catch (e) { toast((e as Error).message, 'error'); } finally { if (alive.current) setBusy(false); }
  };
  return [busy, run];
}

export interface ButtonProps {
  children?: ReactNode;
  icon?: IconName;
  /** filled: the one main action; tonal: secondary; text: low emphasis. */
  kind?: 'filled' | 'tonal' | 'outlined' | 'text';
  danger?: boolean;
  disabled?: boolean;
  busy?: boolean;
  type?: 'button' | 'submit';
  title?: string;
  onClick?: () => unknown;
}
export function Button({ children, icon, kind = 'outlined', danger, disabled, busy, type = 'button', title, onClick }: ButtonProps) {
  const [running, run] = useAction(onClick);
  const wait = busy || running;
  return (
    <button type={type} className={cx('btn', kind, danger && 'danger', wait && 'busy')} disabled={disabled || wait} aria-busy={wait || undefined} title={title} onClick={onClick && run}>
      {wait ? <Spinner /> : icon && <Icon name={icon} />}
      {children && <span>{children}</span>}
    </button>
  );
}
export function IconButton({ icon, label, onClick, danger, disabled, selected, filled }: {
  icon: IconName; label: string; onClick?: () => unknown; danger?: boolean; disabled?: boolean; selected?: boolean; filled?: boolean;
}) {
  const [busy, run] = useAction(onClick);
  return (
    <button type="button" className={cx('icon-btn', danger && 'danger', selected && 'selected')} aria-label={label} title={label} aria-pressed={selected} disabled={disabled || busy} onClick={run}>
      {busy ? <Spinner /> : <Icon name={icon} filled={filled || selected} />}
    </button>
  );
}
/** A link that looks like a button. */
export function LinkButton({ href, icon, children, kind = 'outlined', external, download }: {
  href: string; icon?: IconName; children: ReactNode; kind?: ButtonProps['kind']; external?: boolean; download?: boolean;
}) {
  return (
    <a className={cx('btn', kind)} href={href} download={download || undefined} {...(external ? { target: '_blank', rel: 'noreferrer' } : {})}>
      {icon && <Icon name={icon} />}<span>{children}</span>
    </a>
  );
}
export const Spinner = () => <span className="spinner" role="progressbar" aria-label="Working" />;

export function CopyButton({ text, label = 'Copy' }: { text: string; label?: string }) {
  return (
    <IconButton icon="content_copy" label={label} onClick={async () => {
      await navigator.clipboard.writeText(text).catch(() => { throw new Error('The browser blocked clipboard access. Select the text and copy it.'); });
      toast('Copied');
    }} />
  );
}

// ---------------- status ----------------

export const Status = ({ tone = 'neutral', children }: { tone?: Tone; children: ReactNode }) => <span className={cx('status', tone)}><i />{children}</span>;
export const Tag = ({ tone = 'neutral', children }: { tone?: Tone; children: ReactNode }) => <span className={cx('tag', tone)}>{children}</span>;

export function Meter({ value, warn = 80, bad = 92, label }: { value: number; warn?: number; bad?: number; label: string }) {
  const v = Math.max(0, Math.min(100, value));
  return (
    <span className={cx('meter', v >= bad ? 'bad' : v >= warn && 'warn')} role="meter" aria-label={label} aria-valuenow={Math.round(v)} aria-valuemin={0} aria-valuemax={100}>
      <i style={{ transform: `scaleX(${v / 100})` }} />
    </span>
  );
}

const TONE_ICON: Record<Tone, IconName> = { neutral: 'info', info: 'info', ok: 'check_circle', warn: 'warning', bad: 'error' };
export function Banner({ tone = 'info', children, action }: { tone?: Tone; children: ReactNode; action?: ReactNode }) {
  return <div className={cx('banner', tone)} role={tone === 'bad' ? 'alert' : undefined}><Icon name={TONE_ICON[tone]} /><div className="grow break">{children}</div>{action}</div>;
}

// ---------------- containers ----------------

/** The one container: a hairline box with an optional single-line header. */
export function Panel({ title, meta, actions, children, pad }: { title?: ReactNode; meta?: ReactNode; actions?: ReactNode; children?: ReactNode; pad?: boolean }) {
  return (
    <section className="panel">
      {(title || actions) && (
        <header className="panel-head">
          <div className="panel-title"><h2 className="clip">{title}</h2>{meta && <span className="muted small clip">{meta}</span>}</div>
          {actions}
        </header>
      )}
      {pad ? <div className="panel-pad">{children}</div> : children}
    </section>
  );
}

/** Headline numbers in one strip instead of a row of large cards. */
export function Stats({ items }: { items: { label: string; value: ReactNode; sub?: ReactNode; meter?: number; tone?: Tone; href?: string }[] }) {
  return (
    <div className="stats">
      {items.map((s) => {
        const body = (
          <>
            <span className="muted small clip">{s.label}</span>
            <span className={cx('stat-value num', s.tone)}>{s.value}</span>
            {s.meter !== undefined && <Meter value={s.meter} label={s.label} />}
            {s.sub && <span className="muted small clip num">{s.sub}</span>}
          </>
        );
        return s.href ? <a key={s.label} className="stat" href={s.href}>{body}</a> : <div key={s.label} className="stat">{body}</div>;
      })}
    </div>
  );
}

/** Label/value pairs that flow into as many columns as fit. */
export function Facts({ items }: { items: ([string, ReactNode] | false | null | undefined)[] }) {
  return (
    <dl className="facts">
      {items.filter((x): x is [string, ReactNode] => !!x).map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{v ?? '—'}</dd></div>)}
    </dl>
  );
}

/** A setting: text on the left, its control on the right. */
export function SettingRow({ title, hint, children }: { title: ReactNode; hint?: ReactNode; children?: ReactNode }) {
  return <div className="setting"><div className="grow"><div className="strong">{title}</div>{hint && <div className="muted small">{hint}</div>}</div><div className="row wrap">{children}</div></div>;
}

export function Empty({ icon = 'info', title, children, action }: { icon?: IconName; title: string; children?: ReactNode; action?: ReactNode }) {
  return <div className="empty"><Icon name={icon} size={24} /><div className="grow"><div className="strong">{title}</div>{children && <div className="muted">{children}</div>}</div>{action}</div>;
}
export function Skeleton({ rows = 5 }: { rows?: number }) {
  return <div className="skeleton" aria-label="Loading" role="status">{Array.from({ length: rows }, (_, i) => <i key={i} style={{ inlineSize: `${92 - ((i * 17) % 40)}%` }} />)}</div>;
}
/** Loading, error and data states of a request, in one place. */
export function Load<T>({ q, rows, children }: { q: Query<T>; rows?: number; children: (data: T) => ReactNode }) {
  if (q.data !== undefined) {
    return <>{q.error && <Banner tone="warn">Showing older data: {q.error}</Banner>}{children(q.data)}</>;
  }
  if (q.error) return <Banner tone="bad" action={<Button kind="text" onClick={q.reload}>Try again</Button>}>{q.error}</Banner>;
  return <Skeleton rows={rows} />;
}

// ---------------- navigation inside a page ----------------

export function Tabs<T extends string>({ value, onChange, items, actions }: {
  value: T; onChange: (v: T) => void; items: { id: T; label: string; count?: number }[]; actions?: ReactNode;
}) {
  const list = useRef<HTMLDivElement>(null);
  const [bar, setBar] = useState({ x: 0, w: 0 });
  const signature = items.map((i) => i.label + (i.count ?? '')).join();
  useEffect(() => {
    const place = () => {
      const el = list.current?.querySelector<HTMLElement>('[aria-selected=true]');
      if (el) setBar({ x: el.offsetLeft, w: el.offsetWidth });
    };
    place();
    const el = list.current?.querySelector<HTMLElement>('[aria-selected=true]');
    if (el && list.current) list.current.scrollTo({ left: el.offsetLeft - 48, behavior: 'smooth' });
    const ro = new ResizeObserver(place);
    if (list.current) ro.observe(list.current);
    void document.fonts?.ready.then(place);
    return () => ro.disconnect();
  }, [value, signature]);
  const move = (step: number) => {
    const next = items[(items.findIndex((i) => i.id === value) + step + items.length) % items.length]!;
    onChange(next.id);
    list.current?.querySelector<HTMLElement>(`[data-id="${next.id}"]`)?.focus();
  };
  return (
    <div className="tabs-bar">
      <div className="tabs" role="tablist" ref={list} onKeyDown={(e) => {
        if (e.key === 'ArrowRight') move(1);
        if (e.key === 'ArrowLeft') move(-1);
      }}>
        {items.map((t) => (
          <button key={t.id} type="button" role="tab" data-id={t.id} aria-selected={t.id === value} tabIndex={t.id === value ? 0 : -1} onClick={() => onChange(t.id)}>
            {t.label}{t.count !== undefined && <span className="count num">{t.count}</span>}
          </button>
        ))}
        <i className="tab-ink" style={{ transform: `translateX(${bar.x}px) scaleX(${bar.w / 100})` }} />
      </div>
      {actions && <div className="row tabs-actions">{actions}</div>}
    </div>
  );
}

export function Segmented<T extends string>({ value, onChange, items, label }: { value: T; onChange: (v: T) => void; items: { id: T; label: string }[]; label: string }) {
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {items.map((i) => <button key={i.id} type="button" role="radio" aria-checked={i.id === value} onClick={() => onChange(i.id)}>{i.label}</button>)}
    </div>
  );
}

// ---------------- form controls ----------------

interface FieldShell { label: string; hint?: ReactNode; wide?: boolean }
function Field({ label, hint, wide, id, trailing, children }: FieldShell & { id: string; trailing?: ReactNode; children: ReactNode }) {
  return (
    <div className={cx('field', wide && 'wide')}>
      <div className="field-box"><label htmlFor={id}>{label}</label>{children}{trailing}</div>
      {hint && <div className="hint" id={`${id}-h`}>{hint}</div>}
    </div>
  );
}
type Change = { value: string; onChange: (v: string) => void };

export function TextField({ label, hint, wide, value, onChange, mono, type = 'text', ...rest }: FieldShell & Change & { mono?: boolean } & Omit<InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange'>) {
  const id = useId();
  const [show, setShow] = useState(false);
  const secret = type === 'password';
  return (
    <Field {...{ label, hint, wide, id }} trailing={secret && <IconButton icon={show ? 'visibility_off' : 'visibility'} label={show ? 'Hide' : 'Show'} onClick={() => setShow(!show)} />}>
      <input id={id} type={secret && show ? 'text' : type} className={mono ? 'mono' : undefined} value={value} onChange={(e) => onChange(e.target.value)}
        aria-describedby={hint ? `${id}-h` : undefined} autoComplete="off" autoCapitalize="none" spellCheck={false} {...rest} />
    </Field>
  );
}
export function TextArea({ label, hint, value, onChange, mono, rows = 5, ...rest }: FieldShell & Change & { mono?: boolean } & Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, 'value' | 'onChange'>) {
  const id = useId();
  return <Field {...{ label, hint, id }} wide><textarea id={id} rows={rows} className={mono ? 'mono' : undefined} value={value} onChange={(e) => onChange(e.target.value)} spellCheck={false} {...rest} /></Field>;
}
export function Select({ label, hint, wide, value, onChange, options, ...rest }: FieldShell & Change & { options: (string | [string, string])[] } & Omit<SelectHTMLAttributes<HTMLSelectElement>, 'value' | 'onChange'>) {
  const id = useId();
  return (
    <Field {...{ label, hint, wide, id }} trailing={<Icon name="keyboard_arrow_down" />}>
      <select id={id} value={value} onChange={(e) => onChange(e.target.value)} {...rest}>
        {options.map((o) => { const [v, l] = Array.isArray(o) ? o : [o, o]; return <option key={v} value={v}>{l}</option>; })}
      </select>
    </Field>
  );
}
export function Switch({ checked, onChange, label, hideLabel, disabled }: { checked: boolean; onChange: (v: boolean) => unknown; label: string; hideLabel?: boolean; disabled?: boolean }) {
  const [busy, setBusy] = useState(false);
  return (
    <label className="switch">
      <input type="checkbox" role="switch" checked={checked} disabled={disabled || busy} aria-label={hideLabel ? label : undefined} onChange={async (e) => {
        const r = onChange(e.target.checked);
        if (!(r instanceof Promise)) return;
        setBusy(true);
        try { await r; } catch (err) { toast((err as Error).message, 'error'); } finally { setBusy(false); }
      }} />
      <span className="track"><i /></span>{!hideLabel && <span>{label}</span>}
    </label>
  );
}
export function Checkbox({ checked, onChange, label, hideLabel }: { checked: boolean; onChange: (v: boolean) => void; label: string; hideLabel?: boolean }) {
  return (
    <label className="check">
      <input type="checkbox" checked={checked} aria-label={hideLabel ? label : undefined} onChange={(e) => onChange(e.target.checked)} />
      {!hideLabel && <span>{label}</span>}
    </label>
  );
}
export function Search({ value, onChange, placeholder = 'Filter' }: Change & { placeholder?: string }) {
  return (
    <div className="search">
      <Icon name="search" />
      <input type="search" value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} aria-label={placeholder} spellCheck={false} />
    </div>
  );
}
/** Any form state, for field groups shared between forms. */
export interface FormLike {
  v: any;
  set(patch: any): void;
  bind(k: string): Change;
  check(k: string): { checked: boolean; onChange: (x: boolean) => void };
}
/** Object state with typed field bindings: `<TextField {...f.bind('name')} />`. */
export function useForm<T extends Record<string, any>>(initial: T) {
  const [v, set] = useState(initial);
  return {
    v,
    set(patch: Partial<T>) { set((o) => ({ ...o, ...patch })); },
    bind: (k: keyof T & string) => ({ value: String(v[k] ?? ''), onChange: (x: string) => set((o) => ({ ...o, [k]: x })) }),
    check: (k: keyof T & string) => ({ checked: !!v[k], onChange: (x: boolean) => set((o) => ({ ...o, [k]: x })) }),
  };
}
export const FormGrid = ({ children }: { children: ReactNode }) => <div className="form-grid">{children}</div>;

// ---------------- table ----------------

export interface MenuItem { label: string; icon?: IconName; danger?: boolean; disabled?: boolean; href?: string; download?: boolean; onClick?: () => unknown }
export interface RowAction extends MenuItem { icon: IconName; /** Keep visible beside the menu on wide screens. */ main?: boolean }

const InCard = createContext(false);

/** Row buttons: the main ones inline, everything else behind one menu. */
export function RowActions({ items }: { items: (RowAction | false | null | undefined)[] }) {
  const compact = useContext(InCard);
  const all = items.filter((x): x is RowAction => !!x);
  const inline = compact ? all.filter((i) => i.main).slice(0, 1) : all.filter((i) => i.main);
  const rest = all.filter((i) => !inline.includes(i));
  // A lone action needs no menu; beside others it stays in one so columns line up.
  const only = rest.length === 1 && !inline.length ? rest : [];
  return (
    <span className="row-actions">
      {[...inline, ...only].map((i) => (i.href
        ? <a key={i.label} className="icon-btn" href={i.href} download={i.download || undefined} aria-label={i.label} title={i.label}><Icon name={i.icon} /></a>
        : <IconButton key={i.label} icon={i.icon} label={i.label} danger={i.danger} disabled={i.disabled} onClick={i.onClick} />))}
      {rest.length > only.length && <MenuButton label="More actions" items={rest} />}
    </span>
  );
}
/** Position a popover from `beforetoggle`, so its first frame is already in place. */
export function placePopover(p: HTMLElement, place: (width: number, height: number) => void, display = 'block') {
  p.style.visibility = 'hidden';
  p.style.display = display;
  place(p.offsetWidth, p.offsetHeight);
  p.style.removeProperty('display');
  p.style.removeProperty('visibility');
}
export function MenuButton({ items, label, icon = 'more_vert', children }: { items: MenuItem[]; label: string; icon?: IconName; children?: ReactNode }) {
  const id = useId();
  const btn = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLDivElement>(null);
  const [busy, setBusy] = useState(false);
  const place = () => placePopover(pop.current!, (w, h) => {
    const b = btn.current!.getBoundingClientRect();
    const p = pop.current!;
    const up = b.bottom + h + 12 > innerHeight && b.top > h;
    p.style.top = `${up ? b.top - h - 4 : Math.min(b.bottom + 4, innerHeight - h - 8)}px`;
    p.style.left = `${Math.max(8, Math.min(b.right - w, innerWidth - w - 8))}px`;
    p.style.transformOrigin = up ? 'bottom right' : 'top right';
  });
  const pick = async (i: MenuItem) => {
    pop.current?.hidePopover();
    const r = i.onClick?.();
    if (!(r instanceof Promise)) return;
    setBusy(true);
    try { await r; } catch (e) { toast((e as Error).message, 'error'); } finally { setBusy(false); }
  };
  return (
    <>
      <button ref={btn} type="button" className={children ? 'btn text' : 'icon-btn'} aria-label={label} title={label} aria-haspopup="menu" disabled={busy} popoverTarget={id}>
        {busy ? <Spinner /> : children ?? <Icon name={icon} />}
      </button>
      <div ref={pop} id={id} popover="auto" className="menu" role="menu"
        onBeforeToggle={(e) => { if (e.newState === 'open') place(); }}
        onToggle={(e) => { if (e.newState === 'open') pop.current?.querySelector<HTMLElement>('[role=menuitem]')?.focus({ preventScroll: true }); }}
        onKeyDown={(e) => {
          const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0;
          if (!step) return;
          e.preventDefault();
          const all = [...pop.current!.querySelectorAll<HTMLElement>('[role=menuitem]:not(:disabled)')];
          all[(all.indexOf(document.activeElement as HTMLElement) + step + all.length) % all.length]?.focus();
        }}>
        {items.map((i) => {
          const body = <>{i.icon && <Icon name={i.icon} />}<span>{i.label}</span></>;
          return i.href
            ? <a key={i.label} role="menuitem" href={i.href} download={i.download || undefined} onClick={() => pop.current?.hidePopover()}>{body}</a>
            : <button key={i.label} type="button" role="menuitem" className={i.danger ? 'danger' : undefined} disabled={i.disabled} onClick={() => void pick(i)}>{body}</button>;
        })}
      </div>
    </>
  );
}

export interface Column<T> {
  head: string;
  cell: (row: T) => ReactNode;
  /** Makes the column sortable. */
  sort?: (row: T) => string | number;
  end?: boolean;
  /** Sort from high to low first, as right-aligned numbers do. */
  desc?: boolean;
  /** Takes the free width and truncates. */
  grow?: boolean;
  /** Leave out of the stacked card on small screens. */
  wideOnly?: boolean;
}

/**
 * Dense table that becomes a list of two- or three-line cards below 840px.
 * The first column is the card title; the rest become labelled values.
 */
export function Table<T>({ rows, columns, id, actions, empty, onOpen, filter, sort: initial, limit = 100, selected }: {
  rows: T[];
  columns: Column<T>[];
  id: (row: T) => string | number;
  actions?: (row: T) => (RowAction | false | null | undefined)[];
  empty?: ReactNode;
  onOpen?: (row: T) => void;
  /** Case-insensitive search text and the string it is matched against. */
  filter?: [string, (row: T) => string];
  sort?: [number, 1 | -1];
  limit?: number;
  selected?: { has: (row: T) => boolean; toggle: (row: T, on: boolean) => void; all: (on: boolean) => void };
}) {
  const compact = useCompact();
  const [sort, setSort] = useState(initial);
  const [max, setMax] = useState(limit);
  const q = filter?.[0].trim().toLowerCase() ?? '';
  const view = useMemo(() => {
    let v = q ? rows.filter((r) => filter![1](r).toLowerCase().includes(q)) : rows;
    const key = sort && columns[sort[0]]?.sort;
    if (key) {
      v = [...v].sort((a, b) => {
        const x = key(a), y = key(b);
        return (typeof x === 'number' && typeof y === 'number' ? x - y : String(x).localeCompare(String(y), undefined, { numeric: true })) * sort[1];
      });
    }
    return v;
    // Column definitions are rebuilt on every render; the sort key is enough.
    // eslint-disable-next-line
  }, [rows, q, sort]);
  if (!view.length) return q ? <Empty icon="search" title="No matches">Nothing matches “{filter![0]}”.</Empty> : <>{empty ?? <Empty title="Nothing here yet" />}</>;
  return (
    <InCard.Provider value={compact}>
      <table className="table">
        {columns.some((c) => c.head) && <thead>
          <tr>
            {selected && <th className="cell-check"><Checkbox label="Select all" hideLabel checked={view.every(selected.has)} onChange={selected.all} /></th>}
            {columns.map((c, i) => (
              <th key={c.head || i} className={cx(c.end && 'end', c.grow && 'wide')} aria-sort={sort?.[0] === i ? (sort[1] > 0 ? 'ascending' : 'descending') : undefined}>
                {c.sort ? (
                  <button type="button" onClick={() => setSort(sort?.[0] === i ? [i, sort[1] === 1 ? -1 : 1] : [i, c.end || c.desc ? -1 : 1])}>
                    {c.head}<Icon name={sort?.[0] === i && sort[1] < 0 ? 'arrow_downward' : 'arrow_upward'} size={14} />
                  </button>
                ) : c.head}
              </th>
            ))}
            {actions && <th className="cell-actions"><span className="sr">Actions</span></th>}
          </tr>
        </thead>}
        <tbody>
          {view.slice(0, max).map((r) => (
            <tr key={id(r)} className={cx(onOpen && 'link', selected?.has(r) && 'on')} onClick={onOpen && ((e) => {
              if (!(e.target as HTMLElement).closest('a,button,input,label,[popover]') && !getSelection()?.toString()) onOpen(r);
            })}>
              {selected && <td className="cell-check"><Checkbox label="Select" hideLabel checked={selected.has(r)} onChange={(on) => selected.toggle(r, on)} /></td>}
              {columns.map((c, i) => { const cell = c.cell(r); return <td key={c.head || i} data-label={c.head} className={cx((cell === '' || cell === null || cell === undefined || cell === false) && 'blank', c.end && 'end num', c.grow && 'wide', i === 0 && 'first', c.wideOnly && 'wide-only')}>{cell}</td>; })}
              {actions && <td className="cell-actions"><RowActions items={actions(r)} /></td>}
            </tr>
          ))}
        </tbody>
      </table>
      {view.length > max && <div className="more"><Button kind="text" onClick={() => setMax(max + 200)}>Show more</Button><span className="muted small">{max} of {plural(view.length, 'row')}</span></div>}
    </InCard.Provider>
  );
}

/** Two-line cell: a name with a quiet detail under it. */
export const Two = ({ a, b }: { a: ReactNode; b?: ReactNode }) => <div className="two"><div className="clip strong">{a}</div>{b && <div className="clip muted small">{b}</div>}</div>;

// ---------------- logs ----------------

/** An explicit level beats words that merely appear in the message. */
const LEVEL = /\blevel="?(\w+)/i;
const BAD = /\b(error|fatal|panic|critical|failed|denied|emerg)\b/i;
const WARN = /\b(warn(ing)?|timeout|refused)\b/i;
/** Read-only text that stays pinned to the end unless the reader scrolls up. */
const tint = (line: string) => { const s = LEVEL.exec(line)?.[1] ?? line; return BAD.test(s) ? 'bad' : WARN.test(s) ? 'warn' : undefined; };
export function LogView({ text, plain, height, wrap = true }: { text: string | string[]; plain?: boolean; height?: CSSProperties['blockSize']; wrap?: boolean }) {
  const box = useRef<HTMLPreElement>(null);
  const pinned = useRef(true);
  const lines = useMemo(() => (Array.isArray(text) ? text : text.replace(/\n$/, '').split('\n')).slice(-5000), [text]);
  useEffect(() => { const b = box.current; if (b && pinned.current) b.scrollTop = b.scrollHeight; }, [lines]);
  return (
    <pre ref={box} tabIndex={0} className={cx('log', wrap && 'wrap')} style={height ? { blockSize: height } : undefined}
      onScroll={(e) => { const b = e.currentTarget; pinned.current = b.scrollHeight - b.scrollTop - b.clientHeight < 40; }}>
      {lines.length === 0 || (lines.length === 1 && !lines[0]) ? <span className="muted">No output</span>
        : lines.map((l, i) => <div key={i} className={plain ? undefined : tint(l)}>{l || ' '}</div>)}
    </pre>
  );
}
