/* ============================================================
   RSPanel view: theme preference storage and DOM application.
   ============================================================ */

/* ---------- theme ---------- */
const THEME_KEY = 'rspanel.theme';
const THEME_MODES = ['auto', 'light', 'dark'];
function getThemePref() {
  try { const v = localStorage.getItem(THEME_KEY); return THEME_MODES.includes(v) ? v : 'auto'; } catch { return 'auto'; }
}
function resolvedTheme(pref = getThemePref()) {
  if (pref === 'auto') {
    return window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  return pref;
}
function applyTheme(pref = getThemePref()) {
  const resolved = resolvedTheme(pref);
  document.documentElement.dataset.theme = resolved;
  document.documentElement.dataset.themePref = pref;
  updateThemeControls(pref);
  // Let charts and other canvas-based UI redraw with the new palette.
  window.dispatchEvent(new CustomEvent('rspanel:theme', { detail: { resolved, pref } }));
}
function setTheme(pref) {
  if (!THEME_MODES.includes(pref)) pref = 'auto';
  try { localStorage.setItem(THEME_KEY, pref); } catch {}
  applyTheme(pref);
}
function toggleTheme() {
  setTheme(resolvedTheme() === 'dark' ? 'light' : 'dark');
}
function updateThemeControls(pref = getThemePref()) {
  // topbar icon: show the icon of the mode you'd switch to
  $$('[data-theme-toggle]').forEach((b) => {
    b.innerHTML = icon(resolvedTheme(pref) === 'dark' ? 'sun' : 'moon', 18);
    b.setAttribute('aria-label', resolvedTheme(pref) === 'dark' ? 'Switch to light mode' : 'Switch to dark mode');
    b.title = resolvedTheme(pref) === 'dark' ? 'Light mode' : 'Dark mode';
  });
  $$('[data-theme-seg]').forEach((b) => {
    const active = b.dataset.themeSeg === pref;
    b.classList.toggle('active', active);
    b.setAttribute('aria-pressed', active ? 'true' : 'false');
  });
}
if (window.matchMedia) {
  const mq = window.matchMedia('(prefers-color-scheme: dark)');
  const onChange = () => { if (getThemePref() === 'auto') applyTheme('auto'); };
  if (mq.addEventListener) mq.addEventListener('change', onChange);
  else if (mq.addListener) mq.addListener(onChange);
}

// Delegate clicks on any theme toggle button (auth page, topbar).
document.addEventListener('click', (e) => {
  const btn = e.target.closest('[data-theme-toggle]');
  if (btn) { e.preventDefault(); toggleTheme(); }
});
