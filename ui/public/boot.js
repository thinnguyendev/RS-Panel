// Runs before first paint so the saved theme never flashes. The panel's CSP
// forbids inline scripts, hence the separate file.
(function () {
  var d = document.documentElement;
  var get = function (k, v) {
    try { return localStorage.getItem('rspanel.' + k) || v; } catch (e) { return v; }
  };
  var theme = get('theme', 'system');
  if (theme === 'system') theme = matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  d.dataset.theme = theme;
  d.dataset.palette = get('palette', 'ocean');
  d.dataset.density = get('density', 'compact');
})();
