/* Apply the saved theme before first paint to avoid a flash. */
  // Apply the saved theme before first paint to avoid a flash.
  (function () {
    try {
      var pref = localStorage.getItem('rspanel.theme') || 'auto';
      var dark = pref === 'dark' || (pref === 'auto' && window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches);
      document.documentElement.dataset.theme = dark ? 'dark' : 'light';
      document.documentElement.dataset.themePref = pref;
    } catch (e) { document.documentElement.dataset.theme = 'light'; }
  })();
