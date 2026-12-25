/* ============================================================
   RSPanel presenter: route registry and navigation groups.
   ============================================================ */

/* ---------- route table ---------- */
const VIEWS = {};
function registerView(path, def) { VIEWS[path] = def; }

const NAV_GROUPS = [
  { label: '', items: [{ path: '/', label: 'Dashboard', icon: 'dashboard' }] },
  { label: 'Hosting', items: [
    { path: '/sites', label: 'Websites', icon: 'server' },
    { path: '/ssl', label: 'SSL Certificates', icon: 'lock' },
    { path: '/databases', label: 'Databases', icon: 'database' },
    { path: '/ftp', label: 'FTP Accounts', icon: 'folder_open' },
    { path: '/domains', label: 'Reverse Proxy', icon: 'globe' },
  ] },
  { label: 'Services', items: [
    { path: '/docker', label: 'Docker', icon: 'box' },
    { path: '/apps', label: 'Apps', icon: 'layers' },
    { path: '/services', label: 'Services', icon: 'activity' },
    { path: '/plugins', label: 'Software', icon: 'layers' },
    { path: '/mail', label: 'Mail', icon: 'mail' },
    { path: '/dns', label: 'DNS', icon: 'globe' },
    { path: '/cloudflare', label: 'Cloudflare', icon: 'cloud' },
  ] },
  { label: 'Server', items: [
    { path: '/files', label: 'Files', icon: 'folder' },
    { path: '/terminal', label: 'Terminal', icon: 'terminal' },
    { path: '/cron', label: 'Cron Jobs', icon: 'clock' },
    { path: '/firewall', label: 'Firewall', icon: 'shield' },
  ] },
  { label: 'System', items: [
    { path: '/security', label: 'Security', icon: 'shield' },
    { path: '/alerts', label: 'Alerts', icon: 'bell' },
    { path: '/accounts', label: 'Accounts', icon: 'users' },
    { path: '/audit', label: 'Activity', icon: 'activity' },
    { path: '/settings', label: 'Settings', icon: 'settings' },
  ] },
];
