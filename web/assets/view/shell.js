/* ============================================================
   RSPanel view: sidebar and topbar shell markup (pure).
   ============================================================ */

/* ---------- shell ---------- */
function shellNavHtml(groups, cur, hideDomains = false) {
  return groups.map((g) => {
    const items = g.items.filter((it) => !(hideDomains && it.path === '/domains'));
    if (!items.length) return '';
    return `
    <div class="nav-group">
      ${g.label ? `<div class="group">${esc(g.label)}</div>` : ''}
      ${items.map((it) => `
        <a href="#${it.path}" data-nav="${it.path}" class="${cur === it.path ? 'active' : ''}">
          ${icon(it.icon, 18)}<span>${esc(it.label)}</span>
        </a>`).join('')}
    </div>`;
  }).join('');
}

function shellLayoutHtml({ nav = '', hostname = '', version = '', username = '', initials = '?' } = {}) {
  return `
  <div class="app">
    <aside class="sidebar" id="sidebar">
      <div class="brand">${brandMark()}<span class="brand-name"><b>RS</b>Panel</span></div>
      <nav class="side-nav">${nav}</nav>
      <div class="sidebar-foot">
        <span>${esc(hostname || '')}</span>
        <span>${version ? `RSPanel v${esc(version)}` : ''}</span>
      </div>
    </aside>
    <div class="scrim" id="scrim"></div>
    <div class="content">
      <header class="topbar">
        <button class="icon-btn only-mobile" id="menu-btn" aria-label="Open navigation">${icon('menu', 18)}</button>
        <div class="topbar-title"><h1 id="page-title"></h1><p id="page-sub"></p></div>
        <div class="topbar-spacer"></div>
        <div class="status-pills" id="status-pills"></div>
        <button class="icon-btn" data-theme-toggle title="Toggle theme"></button>
        <div class="topbar-user">
          <span class="avatar" title="${esc(username || '')}">${esc(initials)}</span>
          <span class="uname">${esc(username || '')}</span>
          <button class="icon-btn" id="logout-btn" title="Sign out" aria-label="Sign out">${icon('logout', 17)}</button>
        </div>
      </header>
      <div class="page" id="view-root"></div>
    </div>
  </div>`;
}
