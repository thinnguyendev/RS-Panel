import type { IconName } from './ui';

export interface NavItem { path: string; label: string; icon: IconName; words?: string; caddy?: boolean; hosting?: boolean; /** Also for sub accounts that have this permission ("" = all). */ perm?: string }
export const NAV: { label: string; items: NavItem[] }[] = [
  { label: '', items: [{ path: '/', perm: '', label: 'Overview', icon: 'home', words: 'dashboard cpu memory metrics' }] },
  { label: 'Web', items: [
    { path: '/sites', perm: 'sites.view', label: 'Websites', icon: 'web', words: 'nginx vhost php proxy domain', hosting: true },
    { path: '/domains', label: 'Domains', icon: 'globe', words: 'caddy proxy', caddy: true },
    { path: '/ssl', label: 'Certificates', icon: 'verified_user', words: 'ssl tls https acme', hosting: true },
    { path: '/dns', label: 'DNS tools', icon: 'dns', words: 'lookup hosts resolver propagation' },
    { path: '/cloudflare', label: 'Cloudflare', icon: 'cloud', words: 'dns records zones' },
  ] },
  { label: 'Data', items: [
    { path: '/files', perm: 'files.view', label: 'Files', icon: 'folder', words: 'upload editor browse download url' },
    { path: '/databases', perm: 'db.view', label: 'Databases', icon: 'database', words: 'mysql mariadb postgres sql' },
    { path: '/backups', perm: 'backups.view', label: 'Backups', icon: 'cloud_upload', words: 'schedule restore rclone google drive' },
    { path: '/ftp', perm: 'ftp.manage', label: 'FTP', icon: 'swap_horiz', words: 'ftp accounts', hosting: true },
  ] },
  { label: 'Server', items: [
    { path: '/terminal', label: 'Terminal', icon: 'terminal', words: 'shell console ssh' },
    { path: '/docker', perm: 'docker.view', label: 'Docker', icon: 'deployed_code', words: 'containers images compose apps volumes' },
    { path: '/software', label: 'Software', icon: 'install_desktop', words: 'install upgrade version nginx apache php mysql mariadb postgresql redis docker wordpress node nvm config fail2ban ufw postfix rclone acme install apps' },
    { path: '/services', label: 'Services', icon: 'settings_backup_restore', words: 'systemd restart start stop' },
    { path: '/processes', label: 'Processes', icon: 'memory', words: 'kill top cpu' },
    { path: '/cron', label: 'Cron jobs', icon: 'schedule', words: 'scheduled tasks crontab' },
    { path: '/logs', label: 'Logs', icon: 'receipt_long', words: 'journal syslog error access rotate clean' },
    { path: '/system', label: 'System', icon: 'tune', words: 'updates packages reboot hostname swap disk clean' },
    { path: '/mail', label: 'Mail', icon: 'mail', words: 'postfix sendmail queue alias' },
  ] },
  { label: 'Protect', items: [
    { path: '/firewall', label: 'Firewall', icon: 'shield', words: 'ufw ports rules block fail2ban brute force ddos rate limit protection' },
    { path: '/waf', label: 'WAF', icon: 'policy', words: 'web application firewall website protection bot crawler scraper env flood ddos rate limit ban traffic spike', hosting: true },
    { path: '/security', label: 'Security', icon: 'key', words: 'ssh keys fail2ban ports cve vulnerabilities' },
    { path: '/alerts', label: 'Alerts', icon: 'notifications', words: 'thresholds webhook notifications channels telegram discord slack lark teams smtp email' },
  ] },
  { label: 'Panel', items: [
    { path: '/panels', label: 'Panels', icon: 'lan', words: 'link other servers remote multi fleet manage connect panel link' },
    { path: '/accounts', label: 'Accounts', icon: 'manage_accounts', words: 'users administrators sub account permissions transfer owner' },
    { path: '/audit', perm: '', label: 'Activity', icon: 'history', words: 'audit log' },
    { path: '/settings', perm: '', label: 'Settings', icon: 'settings', words: 'password 2fa passkey theme timezone entrance domain root error pages 404' },
  ] },
];
