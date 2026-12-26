import { useSyncExternalStore } from 'react';
import { flushSync } from 'react-dom';

export interface Route { path: string; parts: string[]; query: URLSearchParams }

function parse(): Route {
  const [path = '', query = ''] = location.hash.replace(/^#/, '').split('?');
  const parts = path.split('/').filter(Boolean).map((p) => { try { return decodeURIComponent(p); } catch { return p; } });
  return { path: `/${parts.join('/')}`, parts, query: new URLSearchParams(query) };
}
let route = parse();
const subs = new Set<() => void>();
const emit = () => subs.forEach((f) => f());

/** Set by the shell: resolves once the code of the target page is loaded. */
let prepare: (r: Route) => Promise<unknown> = async () => {};
export const onPrepare = (fn: typeof prepare) => { prepare = fn; };

/** A page with unsaved work can veto leaving. */
let guard: (() => Promise<boolean>) | null = null;
export const setLeaveGuard = (fn: (() => Promise<boolean>) | null) => { guard = fn; };

let ticket = 0;
let asking = false;
window.addEventListener('hashchange', async () => {
  // One question at a time; the answer applies to wherever the URL points by then.
  if (asking) return;
  const id = ++ticket;
  let next = parse();
  if (next.path !== route.path && guard) {
    asking = true;
    const leave = await guard().finally(() => { asking = false; });
    if (!leave) { history.replaceState(null, '', href(route.path, route.query)); return; }
    guard = null;
    next = parse();
  }
  await prepare(next).catch(() => {});
  if (id !== ticket) return;
  const samePage = next.path === route.path;
  const depth = next.parts.length - route.parts.length;
  const nested = next.parts[0] === route.parts[0];
  document.documentElement.dataset.nav = !nested || depth === 0 ? 'top' : depth > 0 ? 'forward' : 'back';
  const apply = () => { route = next; flushSync(emit); };
  if (samePage || !document.startViewTransition || document.hidden || matchMedia('(prefers-reduced-motion: reduce)').matches) apply();
  // `ready` rejects when a newer navigation replaces this one.
  else document.startViewTransition(apply).ready.catch(() => {});
});

export const useRoute = () => useSyncExternalStore((f) => { subs.add(f); return () => { subs.delete(f); }; }, () => route);

export function href(path: string, query?: URLSearchParams | Record<string, string>): string {
  const q = query ? new URLSearchParams(query).toString() : '';
  return `#${path}${q ? `?${q}` : ''}`;
}
export const go = (path: string, query?: Record<string, string>) => { location.hash = href(path, query); };

/** State that lives in the URL, so a tab survives reload and can be linked. */
export function useQueryState(key: string, fallback: string): [string, (v: string) => void];
export function useQueryState<T extends string>(key: string, fallback: T): [T, (v: T) => void];
export function useQueryState<T extends string>(key: string, fallback: T): [T, (v: T) => void] {
  const r = useRoute();
  const value = (r.query.get(key) as T) || fallback;
  const set = (v: T) => {
    const q = new URLSearchParams(r.query);
    if (v === fallback) q.delete(key); else q.set(key, v);
    history.replaceState(null, '', href(r.path, q));
    route = parse();
    emit();
  };
  return [value, set];
}
