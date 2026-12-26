/** Bell in the top bar with a quick list of alerts. */
import { useEffect, useId, useRef, useState } from 'react';
import { useApi } from '../api';
import { fmtAgo } from '../format';
import { href } from '../router';
import { Button, Empty, Icon, IconButton, placePopover, Skeleton } from './index';
import { ALERT_TONE, alertEvents, markAlerts, type Alert } from './shared';

export function Notifications() {
  const id = useId();
  const btn = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLDivElement>(null);
  const [seen, setSeen] = useState(false);
  const open = useApi<{ active: Alert[] }>('alerts', 60_000);
  const past = useApi<{ alerts: Alert[] }>(seen ? 'alerts/history' : null);
  const { reload } = open;
  const reloadPast = past.reload;
  useEffect(() => {
    const f = () => { void reload(); void reloadPast(); };
    alertEvents.addEventListener('change', f);
    return () => alertEvents.removeEventListener('change', f);
  }, [reload, reloadPast]);

  const active = open.data?.active ?? [];
  const unread = active.filter((a) => !a.read);
  const list = [...active, ...(past.data?.alerts.filter((a) => a.resolved_at) ?? [])].slice(0, 20);
  const place = () => placePopover(pop.current!, (w) => {
    const b = btn.current!.getBoundingClientRect(), p = pop.current!;
    p.style.top = `${b.bottom + 4}px`;
    p.style.left = `${Math.max(8, Math.min(b.right - w, innerWidth - w - 8))}px`;
    p.style.transformOrigin = 'top right';
  }, 'flex');
  const hide = () => pop.current?.hidePopover();
  return (
    <span className="badge-wrap">
      <button ref={btn} type="button" className="icon-btn" popoverTarget={id} aria-haspopup="dialog" aria-label={unread.length ? `Notifications, ${unread.length} unread` : 'Notifications'} title="Notifications"><Icon name="notifications" /></button>
      {unread.length > 0 && <span className="badge num" aria-hidden="true">{unread.length > 99 ? '99+' : unread.length}</span>}
      <div ref={pop} id={id} popover="auto" className="menu notes" role="dialog" aria-label="Notifications" onBeforeToggle={(e) => { if (e.newState === 'open') place(); }} onToggle={(e) => { if (e.newState === 'open') { setSeen(true); void reload(); if (seen) void reloadPast(); } }}>
        <header><h2>Notifications</h2><span className="grow" />{unread.length > 0 && <Button kind="text" icon="done_all" onClick={() => markAlerts([])}>Mark all read</Button>}</header>
        <ul>
          {!open.data ? <li>{open.error ? <Empty icon="error" title="Alerts could not be loaded">{open.error}</Empty> : <Skeleton rows={3} />}</li>
            : !list.length ? <li><Empty icon="check_circle" title="No notifications" /></li>
              : list.map((a) => (
                <li key={a.id} className={a.resolved_at ? 'past' : a.read ? undefined : 'unread'}>
                  <a href={href('/alerts', { id: String(a.id) })} onClick={() => { hide(); if (!a.read) void markAlerts([a.id]).catch(() => {}); }}>
                    <span className={`note-icon ${a.resolved_at ? 'ok' : ALERT_TONE[a.severity] ?? 'info'}`}><Icon name={a.resolved_at ? 'check_circle' : a.severity === 'info' ? 'info' : 'error'} /></span>
                    <span className="two"><span className="strong">{a.title}</span>{a.detail && <span className="muted small note-text">{a.detail}</span>}<span className="muted small">{a.resolved_at ? `Resolved ${fmtAgo(a.resolved_at)}` : fmtAgo(a.ts)}</span></span>
                  </a>
                  {!a.resolved_at && <IconButton icon={a.read ? 'mail' : 'mark_email_read'} label={a.read ? 'Mark as unread' : 'Mark as read'} onClick={() => markAlerts([a.id], !a.read)} />}
                </li>
              ))}
        </ul>
        <footer><a className="btn text" href={href('/alerts')} onClick={hide}>View all alerts</a></footer>
      </div>
    </span>
  );
}
