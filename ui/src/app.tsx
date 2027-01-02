import { Component, createContext, lazy, Suspense, useContext, useEffect, useLayoutEffect, useRef, useState, type ComponentType, type ReactNode } from 'react';
import { can, clearCache, GET, isMember, POST, setMember, setSub, setUnauthorizedHandler, useApi, type Member } from './api';
import { setTimezones } from './format';
import { NAV, type NavItem } from './nav';
import Auth, { FirstPassword, LinkedSignIn } from './pages/auth';
import { resolvedTheme, setPref, useMedia, usePrefs } from './prefs';
import { go, href, linkTicket, onPrepare, useRoute, type Route } from './router';
import { closeAllDialogs, Dialog, DialogHost, Empty, Icon, IconButton, MenuButton, openDialog, Skeleton, SnackHost, type IconName } from './ui';
import type { CaptchaInfo } from './ui/captcha';
import { Notifications } from './ui/notifications';
import { UpdateButton } from './ui/updates';
import { jobEvents, openJob, type Job } from './ui/shared';

type Loader = () => Promise<{ default: ComponentType }>;
const PAGES: Record<string, Loader> = {
  '': () => import('./pages/dashboard'),
  sites: () => import('./pages/sites'),
  site: () => import('./pages/site'),
  domains: () => import('./pages/domains'),
  ssl: () => import('./pages/ssl'),
  dns: () => import('./pages/dns'),
  cloudflare: () => import('./pages/cloudflare'),
  files: () => import('./pages/files'),
  databases: () => import('./pages/databases'),
  backups: () => import('./pages/backups'),
  ftp: () => import('./pages/ftp'),
  terminal: () => import('./pages/terminal'),
  docker: () => import('./pages/docker'),
  software: () => import('./pages/software'),
  services: () => import('./pages/services'),
  processes: () => import('./pages/processes'),
  cron: () => import('./pages/cron'),
  logs: () => import('./pages/logs'),
  system: () => import('./pages/system'),
  mail: () => import('./pages/mail'),
  firewall: () => import('./pages/firewall'),
  waf: () => import('./pages/waf'),
  security: () => import('./pages/security'),
  alerts: () => import('./pages/alerts'),
  accounts: () => import('./pages/accounts'),
  audit: () => import('./pages/audit'),
  panels: () => import('./pages/panels'),
  settings: () => import('./pages/settings'),
  home: () => import('./pages/member-home'),
};
/** Addresses used by earlier versions of the panel. */
const MOVED: Record<string, string> = { plugins: '/software', apps: '/docker' };
const LAZY = Object.fromEntries(Object.entries(PAGES).map(([k, load]) => [k, lazy(load)]));
const FILL = new Set(['terminal', 'logs']);
const pageKey = (key: string) => (key === '' && isMember() ? 'home' : key);
onPrepare((r: Route) => PAGES[pageKey(r.parts[0] ?? '')]?.() ?? Promise.resolve());

export interface Health { version: string; update?: string | null; hostname: string; docker: boolean; hosting: boolean; nginx: { running: boolean }; caddy: { running: boolean; installed: boolean; version?: string }; timezone: string; server_timezone: string; account?: Member; public_ip?: string | null }
const Session = createContext<{ health: Health; username: string; refresh: () => void }>(null!);
export const useSession = () => useContext(Session);

/** Keeps navigation usable when one page fails to render. */
class PageBoundary extends Component<{ children: ReactNode }, { error: Error | null }> {
  state = { error: null as Error | null };
  static getDerivedStateFromError(error: Error) { return { error }; }
  render() {
    return this.state.error
      ? <div className="panel"><Empty icon="error" title="This page could not be shown" action={<IconButton icon="refresh" label="Try again" onClick={() => this.setState({ error: null })} />}>{this.state.error.message}</Empty></div>
      : this.props.children;
  }
}

export default function App() {
  const [ticket, setTicket] = useState(linkTicket);
  const [auth, setAuth] = useState<{ has_users: boolean; authenticated: boolean; hostname?: string; captcha?: CaptchaInfo | null; passkeys?: boolean } | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const check = () => GET('auth/status').then((s) => { setFailed(null); setSub(!!s.sub); setAuth(s); }).catch((e) => setFailed((e as Error).message));
  useEffect(() => {
    setUnauthorizedHandler(() => { closeAllDialogs(); clearCache(); setAuth((a) => (a?.authenticated ? { ...a, authenticated: false } : a)); void check(); });
    void check();
  }, []);
  let body: ReactNode;
  if (failed && !auth) body = <div className="auth"><div className="panel"><Empty icon="error" title="The panel is not responding" action={<IconButton icon="refresh" label="Try again" onClick={check} />}>{failed}</Empty></div></div>;
  else if (!auth) body = null;
  else if (ticket) body = <LinkedSignIn ticket={ticket} hostname={auth.hostname} done={async () => { clearCache(); await check(); setTicket(null); }} />;
  else if (!auth.authenticated) body = <Auth setup={!auth.has_users} hostname={auth.hostname} captcha={auth.captcha} passkeys={auth.passkeys} done={check} />;
  else body = <Shell onLogout={check} />;
  return <>{body}<SnackHost /></>;
}

function useNav(): { label: string; items: NavItem[] }[] {
  const { health } = useSession();
  return NAV.map((g) => ({ ...g, items: g.items.filter((i) => (!isMember() || (i.perm !== undefined && (!i.perm || can(i.perm)))) && (!i.caddy || !health.hosting) && (!i.hosting || health.hosting)) }));
}

function Shell({ onLogout }: { onLogout: () => void }) {
  const health = useApi<Health>('health', 60_000);
  const me = useApi<{ username: string }>('auth/me');
  if (!health.data || !me.data) return health.error || me.error ? <div className="auth"><div className="panel"><Empty icon="error" title="Could not load the panel" action={<IconButton icon="refresh" label="Try again" onClick={() => Promise.all([health.reload(), me.reload()])} />}>{health.error || me.error}</Empty></div></div> : null;
  setTimezones(health.data.timezone, health.data.server_timezone);
  setMember(health.data.account ?? null);
  if (health.data.account?.must_change) return <FirstPassword username={me.data.username} done={async () => { clearCache(); await health.reload(); onLogout(); }} />;
  return (
    <Session.Provider value={{ health: health.data, username: me.data.username, refresh: () => { void health.reload(); void me.reload(); } }}>
      <Frame onLogout={onLogout} />
      <DialogHost />
    </Session.Provider>
  );
}

function Frame({ onLogout }: { onLogout: () => void }) {
  const { health, username } = useSession();
  const route = useRoute();
  const prefs = usePrefs();
  const groups = useNav();
  const wide = useMedia('(min-width: 1200px)');
  const phone = useMedia('(max-width: 599px)');
  const rail = prefs.nav === 'auto' ? !wide : prefs.nav === 'rail';
  const main = useRef<HTMLElement>(null);

  const key = route.parts[0] ?? '';
  useEffect(() => { if (MOVED[key]) location.replace(href(MOVED[key]!)); }, [key]);
  const top = key === 'site' ? '/sites' : `/${key}`;
  const item = groups.flatMap((g) => g.items).find((i) => i.path === top);
  const title = item?.label ?? 'Not found';
  const detail = route.parts[1];
  const Page = !isMember() || item ? LAZY[pageKey(key)] : undefined;

  useEffect(() => { document.title = `${detail ?? title} · ${health.hostname}`; }, [title, detail, health.hostname]);
  useLayoutEffect(() => { main.current?.scrollTo(0, 0); }, [route.path]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = (e.target as HTMLElement).closest?.('input,textarea,select,.cm-editor,.xterm');
      if (((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') || (e.key === '/' && !typing)) {
        if ((e.target as HTMLElement).closest?.('.xterm') && !e.metaKey) return; // Ctrl+K belongs to the shell
        e.preventDefault();
        openPalette(groups.flatMap((g) => g.items));
      }
    };
    addEventListener('keydown', onKey);
    return () => removeEventListener('keydown', onKey);
  });
  // Load the rest of the pages while idle so later navigation is instant.
  useEffect(() => {
    const t = setTimeout(() => { for (const k of isMember() ? ['sites', 'site', 'files'] : ['', 'sites', 'site', 'files', 'docker', 'services']) void PAGES[k]!().catch(() => {}); }, 2500);
    return () => clearTimeout(t);
  }, []);

  const logout = async () => { await POST('auth/logout'); clearCache(); onLogout(); };
  const search = () => openPalette(groups.flatMap((g) => g.items));
  const tabs = (isMember() ? groups.flatMap((g) => g.items).slice(0, 4).map((i) => [i.path, i.path === '/' ? 'Home' : i.label, i.icon]) : [['/', 'Home', 'home'], health.hosting ? ['/sites', 'Websites', 'web'] : ['/docker', 'Docker', 'deployed_code'], ['/files', 'Files', 'folder'], ['/terminal', 'Terminal', 'terminal']]) as [string, string, IconName][];
  const theme = resolvedTheme();
  const themeItem = { label: theme === 'dark' ? 'Light theme' : 'Dark theme', icon: (theme === 'dark' ? 'light_mode' : 'dark_mode') as IconName, onClick: () => setPref('theme', theme === 'dark' ? 'light' : 'dark') };

  // Keep the current page visible in a navigation list taller than the screen.
  useEffect(() => { document.querySelector('.nav a[aria-current]')?.scrollIntoView({ block: 'nearest' }); }, [top]);

  return (
    <div className={rail ? 'shell rail' : 'shell'}>
      <nav className="nav" aria-label="Main">
        <a className="brand" href="#/"><img src="./icon.svg" alt="" /><span className="label clip">{health.hostname}</span></a>
        <div className="nav-list">
          {groups.map((g) => g.items.length > 0 && (
            <div key={g.label}>
              {g.label && <div className="nav-group">{g.label}</div>}
              {g.items.map((i) => <a key={i.path} href={href(i.path)} aria-current={i.path === top ? 'page' : undefined} title={rail ? i.label : undefined}><Icon name={i.icon} filled={i.path === top} /><span className="label">{i.label}</span></a>)}
            </div>
          ))}
        </div>
        <div className="nav-foot"><IconButton icon={rail ? 'left_panel_open' : 'left_panel_close'} label={rail ? 'Expand navigation' : 'Collapse navigation'} onClick={() => setPref('nav', rail ? 'drawer' : 'rail')} /></div>
      </nav>

      <header className="bar">
        {detail && <IconButton icon="arrow_back" label={`Back to ${title}`} onClick={() => go(top)} />}
        <h1 className="clip">{detail && !phone ? <><a className="crumb" href={href(top)}>{title}</a><span className="crumb"> / </span></> : null}{detail ?? title}</h1>
        <span className="grow" />
        <RunningJobs />
        {phone ? <IconButton icon="search" label="Search" onClick={search} /> : <button type="button" className="find" onClick={search}><Icon name="search" /><span className="grow">Search</span><kbd>Ctrl K</kbd></button>}
        {!isMember() && <UpdateButton />}
        {!isMember() && <Notifications />}
        {!phone && <IconButton icon={themeItem.icon} label={themeItem.label} onClick={themeItem.onClick} />}
        {!phone && <MenuButton label={`Account: ${username}`} icon="person" items={[{ label: `${username} · settings`, icon: 'settings', href: '#/settings' }, { label: 'Activity', icon: 'history', href: '#/audit' }, { label: 'Sign out', icon: 'logout', onClick: logout }]} />}
      </header>

      <main className="main" ref={main}>
        <div key={route.path} className={FILL.has(key) ? 'page fill' : 'page'}>
          <PageBoundary><Suspense fallback={<Skeleton rows={8} />}>
            {Page ? <Page /> : !MOVED[key] && <Empty icon="search" title="This page does not exist" action={<a className="btn tonal" href="#/">Go to overview</a>} />}
          </Suspense></PageBoundary>
        </div>
      </main>

      <nav className="bottom" aria-label="Main">
        {tabs.map(([p, l, i]) => (
          <a key={p} href={href(p)} aria-current={p === top ? 'page' : undefined}><span className="pill"><Icon name={i} filled={p === top} /></span>{l}</a>
        ))}
        <button type="button" aria-haspopup="dialog" className={tabs.some(([p]) => p === top) ? undefined : 'on'} onClick={() => openDialog((close) => <PhoneMenu close={close} logout={logout} />)}><span className="pill"><Icon name="menu" /></span>Menu</button>
      </nav>
    </div>
  );
}

/** All pages on a phone. A component of its own, so it follows theme and route while it is open. */
function PhoneMenu({ close, logout }: { close: () => void; logout: () => Promise<void> }) {
  const { health, username } = useSession();
  const groups = useNav();
  const key = useRoute().parts[0] ?? '';
  const top = key === 'site' ? '/sites' : `/${key}`;
  usePrefs();
  const dark = resolvedTheme() === 'dark';
  return (
    <Dialog title={health.hostname} meta={`Signed in as ${username}`} close={close} head={<>
      <IconButton icon={dark ? 'light_mode' : 'dark_mode'} label={dark ? 'Light theme' : 'Dark theme'} onClick={() => setPref('theme', dark ? 'light' : 'dark')} />
      <IconButton icon="logout" label="Sign out" onClick={async () => { close(); await logout(); }} />
    </>}>
      <div className="nav-grid" onClick={(e) => { if ((e.target as HTMLElement).closest('a')) close(); }}>
        {groups.map((g) => g.label && g.items.length > 0 && [<h3 key={g.label}>{g.label}</h3>, ...g.items.map((i) => <a key={i.path} href={href(i.path)} aria-current={i.path === top ? 'page' : undefined}><span className="pill"><Icon name={i.icon} filled={i.path === top} /></span><span className="tile">{i.label}</span></a>)])}
      </div>
    </Dialog>
  );
}

function RunningJobs() {
  const q = useApi<{ jobs: Job[] }>('jobs');
  const running = q.data?.jobs.filter((j) => j.status === 'running') ?? [];
  const { reload } = q;
  useEffect(() => {
    const f = () => void reload();
    jobEvents.addEventListener('change', f);
    const t = running.length ? setInterval(f, 4000) : 0;
    return () => { jobEvents.removeEventListener('change', f); clearInterval(t); };
  }, [reload, running.length]);
  if (!running.length) return null;
  return <span className="badge-wrap"><IconButton icon="sync" label={`${running.length} running jobs`} onClick={() => (running.length === 1 || isMember() ? openJob(running[0]!) : go('/system', { tab: 'jobs' }))} /><span className="badge num" style={{ background: 'var(--md-sys-color-primary)', color: 'var(--md-sys-color-on-primary)' }}>{running.length}</span></span>;
}

// ---------------- command palette ----------------

interface Hit { icon: IconName; label: string; detail?: string; words?: string; run: () => void }
const openPalette = (nav: NavItem[]) => { if (!document.querySelector('.palette')) openDialog((close) => <Palette nav={nav} close={close} />); };

function Palette({ nav, close }: { nav: NavItem[]; close: () => void }) {
  const [text, setText] = useState('');
  const [at, setAt] = useState(0);
  const { health } = useSession();
  const sites = useApi<{ sites: any[] }>(health.hosting && can('sites.view') ? 'sites' : null);
  const services = useApi<{ services: any[] }>(isMember() ? null : 'services');
  const containers = useApi<{ containers: any[] }>(health.docker ? 'docker/containers' : null);
  const hits: Hit[] = [
    ...nav.map((n): Hit => ({ icon: n.icon, label: n.label, words: n.words, run: () => go(n.path) })),
    ...(sites.data?.sites ?? []).map((s): Hit => ({ icon: 'web', label: s.name, detail: 'Website', words: s.aliases?.join(' '), run: () => go(`/site/${encodeURIComponent(s.name)}`) })),
    ...(services.data?.services ?? []).map((s): Hit => ({ icon: 'settings_backup_restore', label: s.label || s.name, detail: s.active ? 'Service · running' : 'Service · stopped', words: s.name, run: () => go('/services', { q: s.name }) })),
    ...(containers.data?.containers ?? []).map((c): Hit => ({ icon: 'deployed_code', label: c.name, detail: `Container · ${c.state}`, words: c.image, run: () => go('/docker', { q: c.name }) })),
  ];
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const score = (h: Hit) => { const l = h.label.toLowerCase(); return words.length && l.startsWith(words[0]!) ? 0 : words.length && l.includes(words[0]!) ? 1 : 2; };
  const found = hits.filter((h) => words.every((w) => `${h.label} ${h.words ?? ''} ${h.detail ?? ''}`.toLowerCase().includes(w))).sort((a, b) => score(a) - score(b)).slice(0, 40);
  const pick = (h?: Hit) => { if (h) { close(); h.run(); } };
  useEffect(() => { document.querySelector('.palette [aria-selected=true]')?.scrollIntoView({ block: 'nearest' }); }, [at]);
  return (
    <div className="sheet find-sheet" role="search">
      <span hidden data-dismiss="soft" onClick={close} />
      <div className="palette-input">
        <Icon name="search" />
        <input autoFocus value={text} placeholder="Go to a page, website, service or container" aria-label="Search the panel" role="combobox" aria-expanded aria-controls="hits" spellCheck={false}
          onChange={(e) => { setText(e.target.value); setAt(0); }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') { e.preventDefault(); setAt(Math.min(at + 1, found.length - 1)); }
            if (e.key === 'ArrowUp') { e.preventDefault(); setAt(Math.max(at - 1, 0)); }
            if (e.key === 'Enter') { e.preventDefault(); pick(found[at]); }
          }} />
        <kbd>Esc</kbd><IconButton icon="close" label="Close" onClick={close} />
      </div>
      <div className="palette" role="listbox" id="hits">
        {found.map((h, i) => <button key={`${h.label}${h.detail}${i}`} type="button" role="option" aria-selected={i === at} tabIndex={-1} onPointerMove={() => i !== at && setAt(i)} onClick={() => pick(h)}><Icon name={h.icon} /><span className="grow clip">{h.label}</span>{h.detail && <span className="muted small">{h.detail}</span>}</button>)}
        {!found.length && <Empty icon="search" title="No matches" />}
      </div>
    </div>
  );
}

