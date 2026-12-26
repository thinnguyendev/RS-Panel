import { useEffect, useRef, useState, type ReactNode } from 'react';

export interface Series<T> { label: string; value: (p: T) => number; color: string }
const L = 44, B = 18, T = 8;

/** Round axis maximum: 1, 2 or 5 times a power of `base`. */
function niceMax(v: number, base: number): number {
  if (v <= 0) return 1;
  const unit = base ** Math.floor(Math.log(v) / Math.log(base));
  const steps = base === 1024 ? [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024] : [1, 2, 5, 10];
  return unit * steps.find((s) => s * unit >= v)!;
}

/**
 * Time series with a crosshair. All series share one axis; the legend always
 * shows the current (or hovered) values, so colour is never the only cue.
 */
export function TimeChart<P extends { ts: number }>({ data, series, format, max, time, height = 132, bars, bytes }: {
  data: P[]; series: Series<P>[]; format: (n: number) => string; max?: number; time: (ts: number) => string; height?: number; bars?: boolean; bytes?: boolean;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(600);
  const [hover, setHover] = useState<number | null>(null);
  useEffect(() => {
    const ro = new ResizeObserver(([e]) => setW(Math.max(200, e!.contentRect.width)));
    ro.observe(box.current!);
    return () => ro.disconnect();
  }, []);
  const top = max ?? niceMax(Math.max(0, ...data.flatMap((p) => series.map((s) => s.value(p)))), bytes ? 1024 : 10);
  const t0 = data[0]?.ts ?? 0, t1 = data[data.length - 1]?.ts ?? 1;
  const slot = (w - L) / Math.max(1, data.length);
  const x = (i: number) => (bars ? L + slot * (i + 0.5) : L + ((data[i]!.ts - t0) / Math.max(1, t1 - t0)) * (w - L - 4));
  const y = (v: number) => T + (1 - Math.min(v, top) / top) * (height - T - B);
  const at = hover !== null && hover < data.length ? hover : null;
  const shown = data[at ?? data.length - 1];

  const locate = (clientX: number) => {
    const px = clientX - box.current!.getBoundingClientRect().left;
    let best = 0;
    for (let i = 1; i < data.length; i++) if (Math.abs(x(i) - px) < Math.abs(x(best) - px)) best = i;
    setHover(best);
  };
  // Short spans repeat the same minute; label it once.
  const ticks = (data.length > 1 ? [0, Math.floor((data.length - 1) / 2), data.length - 1] : []).map((i, n) => ({ i, n, text: time(data[i]!.ts) })).filter(({ i, n }) => n !== 1 || (x(i) - x(0) > 72 && x(data.length - 1) - x(i) > 72)).filter((t, n, all) => n === 0 || t.text !== all[n - 1]!.text);
  const line = (s: Series<P>) => data.map((p, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(s.value(p)).toFixed(1)}`).join('');

  return (
    <div className="chart">
      <div className="chart-legend">
        {series.map((s) => <span key={s.label} style={{ '--c': s.color } as object}><i />{s.label}{(!bars || at !== null) && shown && <b>{format(s.value(shown))}</b>}</span>)}
        {at !== null && <span>{time(shown!.ts)}</span>}
      </div>
      <div ref={box} className="chart-plot" style={{ '--h': `${height}px` } as object} tabIndex={0} role="img"
        aria-label={`${series.map((s) => s.label).join(' and ')} over time${shown ? `, latest ${series.map((s) => format(s.value(shown))).join(' and ')}` : ''}`}
        onPointerMove={(e) => data.length && locate(e.clientX)} onPointerDown={(e) => data.length && locate(e.clientX)} onPointerLeave={() => setHover(null)} onBlur={() => setHover(null)}
        onKeyDown={(e) => {
          const step = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0;
          if (step && data.length) { e.preventDefault(); setHover(Math.max(0, Math.min(data.length - 1, (at ?? data.length - 1) + step))); }
        }}>
        <svg viewBox={`0 0 ${w} ${height}`} aria-hidden="true">
          {[0, 0.5, 1].filter((f) => f !== 0.5 || format(top / 2) !== format(top)).map((f) => <g key={f}><line className="grid" x1={L} x2={w} y1={y(top * f)} y2={y(top * f)} /><text x={L - 6} y={y(top * f) + 4} textAnchor="end">{format(top * f)}</text></g>)}
          {ticks.map(({ i, n, text }) => <text key={n} x={x(i)} y={height - 3} textAnchor={n === 0 ? 'start' : n === 2 ? 'end' : 'middle'}>{text}</text>)}
          {data.length < 2 && !bars && <text x={w / 2} y={height / 2} textAnchor="middle">Collecting samples…</text>}
          {bars
            ? data.map((p, i) => {
              const v = series[0]!.value(p), h = Math.max(v > 0 ? 2 : 0, y(0) - y(v)), bw = Math.max(1, Math.min(28, slot - 2)), r = Math.min(4, h, bw / 2);
              return <path key={i} fill={series[0]!.color} opacity={at === null || at === i ? 1 : 0.5} d={`M${x(i) - bw / 2},${y(0)}v${-(h - r)}q0,${-r} ${r},${-r}h${bw - 2 * r}q${r},0 ${r},${r}v${h - r}z`} />;
            })
            : data.length > 1 && series.map((s) => (
              <g key={s.label}>
                {series.length === 1 && <path d={`${line(s)}L${x(data.length - 1)},${y(0)}L${x(0)},${y(0)}Z`} fill={s.color} opacity="0.12" />}
                <path d={line(s)} fill="none" stroke={s.color} strokeWidth="2" strokeLinejoin="round" strokeLinecap="round" />
              </g>
            ))}
          {at !== null && !bars && (
            <g>
              <line className="cross" x1={x(at)} x2={x(at)} y1={T} y2={y(0)} />
              {series.map((s) => <circle key={s.label} cx={x(at)} cy={y(s.value(data[at]!))} r="4" fill={s.color} stroke="var(--panel-bg)" strokeWidth="2" />)}
            </g>
          )}
        </svg>
      </div>
    </div>
  );
}

/** A number with its last 24 hours beside it, small enough for a table row. */
export function Spark({ values, total, label, partial }: { values: number[]; total: string; label: string; partial?: boolean }) {
  const w = 96, h = 24, top = Math.max(1, ...values);
  const x = (i: number) => 1 + (i / Math.max(1, values.length - 1)) * (w - 2);
  const y = (v: number) => h - 2 - (v / top) * (h - 5);
  const line = values.map((v, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(v).toFixed(1)}`).join('');
  return (
    <span className="spark" title={label}>
      <svg viewBox={`0 0 ${w} ${h}`} width={w} height={h} aria-hidden="true">
        <path d={`${line}V${h - 1}H1Z`} fill="var(--chart-1)" opacity="0.12" />
        <path d={line} fill="none" stroke="var(--chart-1)" strokeWidth="1.75" strokeLinejoin="round" strokeLinecap="round" />
      </svg>
      <span className="num">{total}{partial && '+'}</span><span className="sr">{label}</span>
    </span>
  );
}

/** Ranked list with proportional bars. */
export function Bars({ items, format = String, empty = 'No data' }: { items: { label: ReactNode; key: string; value: number; onClick?: () => void }[]; format?: (n: number) => string; empty?: string }) {
  const top = Math.max(1, ...items.map((i) => i.value));
  if (!items.length) return <div className="empty muted">{empty}</div>;
  return (
    <div className="bars">
      {items.map((i) => {
        const body = <><i style={{ transform: `scaleX(${i.value / top})` }} /><span className="clip">{i.label}</span><span className="num nowrap">{format(i.value)}</span></>;
        return i.onClick ? <button key={i.key} type="button" onClick={i.onClick}>{body}</button> : <div key={i.key}>{body}</div>;
      })}
    </div>
  );
}
