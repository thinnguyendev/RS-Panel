import { useSyncExternalStore } from 'react';

const DEFAULTS = { theme: 'system', palette: 'ocean', density: 'compact', nav: 'auto' };
export type Prefs = typeof DEFAULTS;
export const PALETTES = ['ocean', 'indigo', 'teal', 'emerald', 'slate', 'terracotta', 'amber', 'crimson', 'monochrome'];

const read = (): Prefs => {
  const p = { ...DEFAULTS };
  for (const k of Object.keys(p) as (keyof Prefs)[]) {
    try { p[k] = localStorage.getItem(`rspanel.${k}`) || p[k]; } catch { /* storage blocked */ }
  }
  return p;
};
let prefs = read();
const subs = new Set<() => void>();
const dark = matchMedia('(prefers-color-scheme: dark)');

export const resolvedTheme = () => (prefs.theme === 'system' ? (dark.matches ? 'dark' : 'light') : prefs.theme);

function apply() {
  const root = document.documentElement, d = root.dataset;
  // Colours change together: no element may fade behind the others.
  root.classList.add('repaint');
  d.theme = resolvedTheme();
  d.palette = prefs.palette;
  d.density = prefs.density;
  const surface = getComputedStyle(document.documentElement).getPropertyValue('--md-sys-color-surface').trim();
  document.querySelector('meta[name=theme-color]')?.setAttribute('content', surface);
  requestAnimationFrame(() => requestAnimationFrame(() => root.classList.remove('repaint')));
}
export function setPref<K extends keyof Prefs>(key: K, value: Prefs[K]) {
  prefs = { ...prefs, [key]: value };
  try { localStorage.setItem(`rspanel.${key}`, value); } catch { /* storage blocked */ }
  apply();
  subs.forEach((f) => f());
}
dark.addEventListener('change', () => { apply(); prefs = { ...prefs }; subs.forEach((f) => f()); });
apply();

export const usePrefs = () => useSyncExternalStore((f) => { subs.add(f); return () => { subs.delete(f); }; }, () => prefs);

export function useMedia(query: string): boolean {
  return useSyncExternalStore((f) => {
    const m = matchMedia(query);
    m.addEventListener('change', f);
    return () => m.removeEventListener('change', f);
  }, () => matchMedia(query).matches);
}
export const useCompact = () => useMedia('(max-width: 839px)');
