import { useCallback, useEffect, useRef, useState } from 'react';

/** Folder the panel is served from, e.g. "/secret-entrance/". */
export const BASE = location.pathname.endsWith('/') ? location.pathname : `${location.pathname.replace(/\/[^/]*\.html$/, '')}/`;

/** A signed-in sub account; null for administrators. */
export interface Member { perms: string[]; limits: Record<string, number>; usage: Record<string, number>; private: boolean; must_change: boolean }
let member: Member | null = null;
let isSub = false;
export const setSub = (v: boolean) => { isSub = v; if (!v) member = null; };
export const setMember = (m: Member | null) => { member = m; };
export const isMember = () => isSub;
/** Administrators can do everything; the server checks it again. */
export const can = (perm: string) => !isSub || !!member?.perms.includes(perm);

/** Sub accounts have an API of their own; signing in is shared. */
const SHARED = /^auth\/(status|login|logout|captcha|bootstrap|passkey(\/start)?)$/;
export const apiUrl = (path: string) => `${BASE}api/${isSub && !SHARED.test(path) ? 'my/' : ''}${path}`;
export const wsUrl = (path: string) => `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${BASE}ws/${path}`;
export const enc = encodeURIComponent;

/** Build "a=1&b=x", skipping empty values. */
export const qs = (o: Record<string, string | number | boolean | undefined | null>) =>
  new URLSearchParams(Object.entries(o).filter(([, v]) => v !== undefined && v !== null && v !== '').map(([k, v]) => [k, String(v)])).toString();

export class ApiError extends Error {
  constructor(message: string, readonly status: number) {
    super(message);
  }
}

let onUnauthorized = () => {};
export const setUnauthorizedHandler = (fn: () => void) => { onUnauthorized = fn; };

export async function api<T = any>(method: string, path: string, body?: unknown): Promise<T> {
  const form = body instanceof FormData;
  let res: Response;
  try {
    res = await fetch(apiUrl(path), {
      method,
      credentials: 'same-origin',
      headers: body !== undefined && !form ? { 'content-type': 'application/json' } : undefined,
      body: body === undefined ? undefined : form ? body : JSON.stringify(body),
    });
  } catch {
    throw new ApiError('Cannot reach the panel. Check your connection and try again.', 0);
  }
  const text = await res.text();
  let data: any = null;
  try { data = text ? JSON.parse(text) : null; } catch { /* not JSON */ }
  if (!res.ok) {
    if (res.status === 401 && !path.startsWith('auth/')) onUnauthorized();
    throw new ApiError(data?.error || text.slice(0, 300) || `Request failed (${res.status})`, res.status);
  }
  return data as T;
}
export const GET = <T = any>(path: string) => api<T>('GET', path);
export const POST = <T = any>(path: string, body: unknown = {}) => api<T>('POST', path, body);
export const PUT = <T = any>(path: string, body: unknown = {}) => api<T>('PUT', path, body);
export const DEL = <T = any>(path: string, body?: unknown) => api<T>('DELETE', path, body);

/** Last response per path: a revisited page shows data at once and refreshes. */
const cache = new Map<string, unknown>();
export const clearCache = () => cache.clear();

export interface Query<T> {
  data: T | undefined;
  error: string | null;
  loading: boolean;
  reload: () => Promise<void>;
}

/** Load `path` (null = not yet), optionally polling while the tab is visible. */
export function useApi<T = any>(path: string | null, poll = 0): Query<T> {
  const [state, setState] = useState<{ path: string | null; data?: T; error: string | null; loading: boolean }>(() => ({
    path, data: path ? (cache.get(path) as T) : undefined, error: null, loading: !!path,
  }));
  const current = useRef(path);
  current.current = path;
  const seq = useRef(0);

  const reload = useCallback(async () => {
    if (!path) return;
    const id = ++seq.current;
    setState((s) => (s.path === path ? { ...s, loading: true } : { path, data: cache.get(path) as T, error: null, loading: true }));
    try {
      const data = await GET<T>(path);
      cache.set(path, data);
      if (current.current === path && seq.current === id) setState({ path, data, error: null, loading: false });
    } catch (e) {
      if (current.current === path && seq.current === id) setState((s) => ({ ...s, path, error: (e as Error).message, loading: false }));
    }
  }, [path]);

  useEffect(() => { void reload(); }, [reload]);
  useEffect(() => {
    if (!poll) return;
    const t = setInterval(() => { if (!document.hidden) void reload(); }, poll);
    return () => clearInterval(t);
  }, [poll, reload]);

  const fresh = state.path === path;
  return {
    data: fresh ? state.data : path ? (cache.get(path) as T | undefined) : undefined,
    error: fresh ? state.error : null,
    loading: fresh ? state.loading : !!path,
    reload,
  };
}
