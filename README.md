# RS Panel (RS-Panel)

**A fast, focused server control panel written in Rust** — the aaPanel replacement
that keeps the websites and databases you already run. One small binary, one
config file, one systemd unit, and a secret entrance that only you know.

[![Rust](https://img.shields.io/badge/Rust-1.80%2B-orange)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](#license)

<a href="https://www.producthunt.com/products/rs-panel?embed=true&amp;utm_source=badge-featured&amp;utm_medium=badge&amp;utm_campaign=badge-rs-panel"><picture><source media="(prefers-color-scheme: dark)" srcset="https://api.producthunt.com/widgets/embed-image/v1/featured.svg?post_id=1383554&amp;theme=dark"><img src="https://api.producthunt.com/widgets/embed-image/v1/featured.svg?post_id=1383554&amp;theme=light" alt="RS Panel on Product Hunt" width="250" height="54"></picture></a>


## What it does

| Area | What RS Panel gives you |
|---|---|
| **Websites** | Lists your existing Nginx vhosts (imported custom rules are never overwritten), creates and manages new static, PHP and reverse-proxy sites, validates every change with `nginx -t` and rolls back if Nginx rejects it. Per-site settings page (`#/site/<domain>`) with **availability** (Active / Maintenance mode with a custom 503 page and `Retry-After` / Suspended), hostname editing, read-only Nginx config viewer, logs, and deletion. Works for imported sites too: pausing swaps in a state vhost while the original is kept in `.rspanel-orig` and restored exactly on reactivation; deleting backs the vhost up under `<data_dir>/vhost-backups/`. Access/error log viewer. Traffic per site from its access log (requests, visitors, bandwidth, errors, top pages, addresses and referrers) for today, yesterday, 7 or 30 days, a month, a year or any dates you choose; totals are kept for 400 days, also after the logs are gone, and file backup and restore. The list shows requests of the last 24 hours, opens each folder in the file manager, and a new site can create its missing Cloudflare DNS records. |
| **SSL certificates** | Lists site certificates with live expiry, issuer and SANs, and lets you choose for each website, the panel's domain and the panel's port: **Let's Encrypt**, **self-signed** or **your own** certificate. A website set to Let's Encrypt gets its certificate by itself as soon as its domain points at the server; failed tries are repeated. Shows every acme.sh registration. Certificate checks are answered before any redirect, password or proxied program of a website. **Check** tells what Let's Encrypt would meet; where something in front of the server is in the way, the check uses a DNS record through your connected Cloudflare account. Overdue renewals are tried again on their own. |
| **Services** | Start, stop, restart or reload systemd units, toggle start-at-boot, filter by category, and read the journal — for Nginx, PHP-FPM, MariaDB, PostgreSQL, Pure-FTPd, Docker, Fail2Ban, Redis, SSH, cron and RSPanel. |
| **Databases** | MariaDB/MySQL and PostgreSQL database lists with sizes, create database + user, drop, and SQL backups. Credentials stay in the server config and are never returned by the API. Table sizes, restore from a dump (the current data is dumped first), dump upload, and database users: list, change password, delete. |
| **Cron** | Read the root crontab, add validated jobs (5-field schedule, single-line command), delete jobs. Jobs created here carry an `# RSPanel` marker. Edit, pause and resume jobs, or run one now and watch its output. |
| **WAF** | A web application firewall inside Nginx with its own page, managed for all websites or for each one. Refuses requests for secret files (`.env`, `.git`, keys, dumps, configuration copies), SQL injection, scripts, `../` and Log4Shell in the address, attack tools, AI training crawlers and SEO crawlers; optionally AI assistants, scripts and requests without a User-Agent. Off, Watch (only log) or Block, with own rules, crawlers, paths (also regular expressions) and exceptions for each website. Counts page requests per website and visitor: addresses that ask for too much are banned for a while, and when a whole website gets far more than usual the panel sends an alert, checks every new browser or closes the website for some minutes. Search engines that prove who they are, trusted addresses and Cloudflare are never banned. Request bodies are not inspected, and it does not replace protection against attacks that fill the network line. |
| **Firewall** | UFW rules for ports, ranges and lists, incoming or outgoing, by address, interface and protocol, with logging; block up to 100 addresses at once; default policy and log level. Turning it on first opens SSH (its real port), the panel, accounts and websites. You cannot block your own address, and ports that Docker opens past the firewall are pointed out. |
| **Attack protection** | Fail2Ban jails for SSH, the panel's sign-in, website scanners, WordPress sign-ins and repeat offenders, with trusted addresses and longer bans each time; request and connection limits per visitor in Nginx; real visitor addresses behind Cloudflare; kernel settings against connection floods. Jails you made yourself are left alone. |
| **Vulnerabilities** | Compares installed software (Nginx, PHP, databases, OpenSSL, OpenSSH, Docker, Node.js, WordPress and more) with public CVE data twice a day and warns about new ones, first of all those already used in attacks. |
| **FTP** | Pure-FTPd account list, create (chowned to the web user, chrooted to its home), password change and delete. |
| **Docker & apps** | Docker Engine API over the unix socket: containers, start/stop/restart/remove, logs, stats; Compose project management. Images, volumes and networks with who uses them: pull, delete and remove unused. |
| **Mail** | Local MTA (sendmail/postfix) status, start/stop/reload, queue view and flush, local aliases and hostnames (edited through a privileged helper because `/etc` is read-only for the panel service), mail log tail and a test-send form. |
| **DNS** | Record lookup for A/AAAA/CNAME/MX/NS/TXT/SOA/PTR/SRV/CAA against any resolver, propagation across Cloudflare/Google/Quad9/OpenDNS, per-site DNS health (A/AAAA/MX/NS/SPF/DMARC), `/etc/hosts` editing and resolver config view. |
| **Cloudflare** | Standalone page: save an API token (verified before saving, stored 0600 outside SQLite/backups, only a 4-char hint is shown), pick a zone, create/edit/delete DNS records (A/AAAA/CNAME/TXT/MX/NS/CAA/SRV/PTR, proxied toggle, priority, TTL, comments) and point managed sites at this server's public IP. |
| **Alerts** | Threshold rules (disk, memory, load, certificate expiry, SSH brute-force, stopped services, firewall off) checked every 30–3600s, deduplicated into a history with resolve, and sent to any number of **channels**: Telegram, Discord, Slack, Lark/Feishu, Microsoft Teams, Google Chat, Mattermost/Rocket.Chat, ntfy, Gotify, Pushover, webhook and email (the server's mail or your own SMTP account), each for all or only critical alerts, and for sign-ins to the panel. Open alerts surface on the dashboard. |
| **Accounts & backups** | Schedule daily, weekly or monthly backups of website files, databases and the panel, up to 24 times a day, keep a set number of copies, and send them to **Google Drive** (your own Google app, folder names from a template, separate retention, optionally without a local copy) or off-site with rclone; a failed run raises an alert. Add/rename/delete panel accounts, reset another account's password (signs it out), and snapshot the panel (SQLite DB via `VACUUM INTO`, metadata, optional config) into downloadable `.tar.gz` archives, and restore a panel backup with SQLite's online backup API (a safety copy of the live DB is kept first). |
| **Sub accounts** | Accounts for people who should manage only their own websites, files, databases, FTP logins, containers and backups. 17 permissions, limits, their own port (which serves nothing of the administrators' panel) and an optional domain with certificate. Administrators hand websites, databases, Compose apps, containers and FTP logins to an account and back. Whether administrators can see into an account is chosen when it is created and cannot be changed later. Suspending an account pauses its websites and FTP logins. |
| **Visitor pages** | Pages for 403, 404, 500, 502, 503, 504, maintenance, suspended sites, new sites and unknown domains, with an editor and preview. |
| **Files & terminal** | Sandboxed file manager with breadcrumbs, drag-and-drop upload, download from a URL or a public Google Drive link, open a terminal in the current folder, rename, copy, permissions (chmod), archive (`.tar.gz`) and extract, delete, download and a **CodeMirror code editor** (JSON, JS/TS, CSS, HTML/PHP, YAML, Markdown, shell, SQL, Nginx, Dockerfile, C/Python/Go…). Web terminal with **tabs** and sessions that keep running when the page is reloaded or closed, with privilege drop via `terminal_user`. |
| **Monitoring** | CPU, load, RAM/swap, disks, network and processes (with owner, command line, stop and force stop) with charts and live WebSocket updates; a domain checker for DNS, HTTP and TLS expiry. |
| **System** | Ubuntu/Debian package updates (all, security only or one), automatic security updates, hostname, time zone, swap file, restart and shut down (typed confirmation), a disk usage browser and clean-up of caches, old logs and unused packages. |
| **Logs** | One viewer for the journal, every service and the files under `/var/log`, with search, level filter and follow. |
| **Background jobs** | Updates, restores, clean-ups and image pulls run as separate systemd units with a live log, so they survive a closed browser or a panel restart. |
| **Software** | Install Nginx, Apache, PHP, MariaDB, MySQL, PostgreSQL, Redis and Docker from each vendor's own signed repository. Move to a newer or older version, hold it, change common settings in a form, or edit the configuration files. Changes are tested and rolled back when the service rejects them; databases are dumped before their version changes. PHP and PostgreSQL versions run side by side. |
| **WordPress** | Create a site with database, administrator and certificate in one step, move WordPress up or down a version, and edit common settings. |
| **Node.js** | Versions per login account through nvm: install, choose the default, remove. |
| **System components** | Pure-FTPd, OpenSSH, Fail2Ban, UFW and the panel itself: state, config test and an editor that rolls back on failure. |
| **Security** | Live posture overview (firewall, SSH hardening, Fail2Ban, public database listeners, TLS 1.0/1.1 vhosts), listening ports with owning processes, established connections, SSH failures/accepted logins, UFW block/allow events, site access-log top sources/paths and local login accounts. Authorized SSH keys per account (add, remove), and manual Fail2Ban ban and unban. |
| **Updates** | Looks for a new release on GitHub twice a day (can be turned off), shows it in the top bar, under Alerts and in your notification channels, with what changed. One click updates: the checksum is verified, the previous version is kept and comes back if anything goes wrong. All changes: [CHANGELOG.md](CHANGELOG.md). |
| **Panel security** | Entrance path rotation from Settings/CLI (config + Nginx vhost rewritten together and validated), secret entrance path (every other URL is 404, enforced by both Nginx and the Rust process), Argon2id hashes, two-step sign-in with an authenticator app (QR and key) or codes by email, one-time recovery codes, **passkeys**, an optional domain for the panel, a switch for **full or limited root access** (file manager, terminal, service sandbox), session cookies scoped to the entrance with HttpOnly + SameSite, Origin checks, audit log. **Sign-in protection** (Settings): how many failed sign-ins block an address and for how long, a request limit, a list of blocked addresses with unblock, and an optional captcha: a picture made by the panel, Google reCAPTCHA v2 or hCaptcha. Strict CSP (`script-src 'self'`), X-Frame-Options DENY, nosniff, no-referrer, Permissions-Policy and COOP. |

The backend is a single static binary (~8 MB release, no Python/Node runtime).
The frontend is a React app that is built ahead of time: `web/` holds the
compiled files, so a server never needs Node.

### Screenshots

Light and dark themes, switchable from the top bar or *Settings → Appearance*.

The panel displays every date in one time zone (**Settings → Time zone**, default `Asia/Ho_Chi_Minh`). The choice is stored in the panel database and applied to backups, audit activity, alerts, certificates, file times and charts, so operators in different countries see the same clock; host logs keep the host's own time zone.
Screenshots use placeholder `example.com` sites and a demo hostname:

![Dashboard — light](docs/screenshot-dashboard.png)
![Dashboard — dark](docs/screenshot-dashboard-dark.png)
![Software](docs/screenshot-software.png)
![Sites and SSL](docs/screenshot-sites.png)
![Sign in](docs/screenshot-login.png)
![Phone](docs/screenshot-mobile.png)

## The secret entrance

Like aaPanel's security entrance, RS Panel is only served under a random path:

```toml
entrance = "/my-secret-entrance"
```

With that set:

- `GET /my-secret-entrance/` serves the panel; `/my-secret-entrance/api/...`,
  `/my-secret-entrance/assets/...` and `/my-secret-entrance/ws/...` all work without any frontend changes.
- `/my-secret-entrance` redirects (308) to `/my-secret-entrance/`.
- **Every other path returns a plain 404** — no login form, no asset, no API.

The protection is applied twice: the Nginx vhost for the panel listener only
proxies `/my-secret-entrance/` and returns 404 for everything else, and the Rust router is
mounted under the entrance so it cannot serve anything outside it even if the
proxy rule were bypassed. Session cookies use `Path=/my-secret-entrance`.

Use this Nginx vhost as a template (it also works without a reverse proxy if you
let RS Panel listen on TLS directly):

```nginx
server {
    listen 13248 ssl default_server;
    server_name _;
    ssl_certificate     /path/to/panel/fullchain.pem;
    ssl_certificate_key /path/to/panel/privkey.pem;

    location = /my-secret-entrance { return 308 /my-secret-entrance/; }

    location ^~ /my-secret-entrance/ {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_read_timeout 300s;
        proxy_buffering off;
        client_max_body_size 64m;
    }

    location / { return 404; }
}
```

## Quick start (local dev)

```bash
cargo build --release

cat > /tmp/rspanel.toml <<'EOF'
bind = "127.0.0.1:8080"
data_dir = "/tmp/rspanel-data"
web_dir = "/path/to/rspanel/web"
files_root = "/srv"
apps_dir = "/srv/apps"
caddy_manage = false
EOF
RSPANEL_CONFIG=/tmp/rspanel.toml ./target/release/rspanel

# open http://127.0.0.1:8080 — create the admin account on first visit
```

The hosting features only activate when a `[hosting]` section is configured
(see `config.example.toml`), so a laptop run still starts without Nginx.

## Install on a server

On a VPS with Ubuntu 22.04+ or Debian 12+ (x86_64 or arm64):

```bash
curl -fsSL https://raw.githubusercontent.com/thinnguyendev/RS-Panel/main/install.sh | sudo bash
```

The script asks what the server should do and shows the address and account at
the end. It

1. checks the system, downloads the release from GitHub and verifies its SHA-256;
2. installs what the panel itself needs, and only the apps you pick from a list:
   Nginx, Apache, PHP, MariaDB, MySQL, PostgreSQL, Redis, Docker. None is
   selected for you, and all can be added later under **Software** (on a server
   with aaPanel its stack is used instead);
3. writes the configuration with a random secret entrance, and an HTTPS address
   for the panel: your domain with a Let's Encrypt certificate, or the IP
   address with a certificate of its own;
4. turns on UFW with SSH, websites and the panel open, and Fail2Ban;
5. creates your administrator before the panel can be reached from outside.

```bash
# without questions
curl -fsSL https://raw.githubusercontent.com/thinnguyendev/RS-Panel/main/install.sh \
  | sudo RSPANEL_PASSWORD='a long password' bash -s -- --yes --apps nginx,php,mariadb --domain panel.example.com --email you@example.com

sudo bash install.sh update              # newest release; returns to the old one if it does not start
sudo bash install.sh uninstall           # keeps settings, websites and databases
sudo bash install.sh uninstall --purge   # also removes the panel's settings and backups
sudo bash install.sh --help              # every option
```

Since 0.10.0 `--yes` installs no apps unless they are named with `--apps` or an
option such as `--php`; `--domain` includes Nginx.

The output of the commands is kept in `/var/log/rspanel-install.log`, the
version replaced by an update in `/var/backups`.

### From source

```bash
cargo build --release
sudo ./deploy/install.sh            # binary, web assets, systemd unit, example config
sudo nano /etc/rspanel/rspanel.toml # entrance, hosting paths, mysql credentials
sudo systemctl enable --now rspanel
```

Then open the panel through the entrance path and create the admin account.
The systemd unit keeps the app on loopback (`127.0.0.1:8080`); expose it through
Nginx on a TLS port with the vhost above.

### Hosting integration

Add a `[hosting]` section to enable the website/SSL/service/database/cron/firewall/FTP
features. Defaults match an aaPanel installation:

```toml
[hosting]
vhost_dir = "/www/server/panel/vhost/nginx"
cert_dir = "/www/server/panel/vhost/cert"
sites_root = "/www/wwwroot"
logs_dir = "/www/wwwlogs"
nginx_bin = "/www/server/nginx/sbin/nginx"
nginx_conf = "/www/server/nginx/conf/nginx.conf"
acme_bin = "/root/.acme.sh/acme.sh"
acme_home = "/root/.acme.sh"
ftp_bin = "/www/server/pure-ftpd/bin/pure-pw"
ftp_passwd = "/www/server/pure-ftpd/etc/pureftpd.passwd"
ftp_pdb = "/www/server/pure-ftpd/etc/pureftpd.pdb"
web_user = "www"

[mysql]
user = "root"
password = "change-me"
```

Existing vhosts are **imported**: RS Panel shows their domains, type, root
and certificate state. Their Nginx file is not regenerated, so custom
`include`/rewrite rules (WordPress, proxies, headers) are safe. Imported sites
can still be paused (Active / Maintenance / Suspended), have their `server_name`
lines edited, be inspected, and be deleted (the vhost is backed up first; the
certificate directory is left in place). Sites created in RS Panel are marked
*Managed* and are fully editable, including type, root and extra directives.

### Migrating from aaPanel

A typical aaPanel migration keeps every existing site running and moves
certificate renewal from aaPanel's `acme_v2.py` to acme.sh:

1. Back up `/www/server/panel/vhost`, `/root/.acme.sh`, the root crontab and the
   panel TLS files.
2. Make sure each site answers `/.well-known/acme-challenge/` over HTTP (a
   catch-all proxy needs an explicit location for it).
3. Issue and install one certificate through acme.sh, verify, then repeat for the
   rest with the site webroot. The acme.sh cron then owns renewal.
4. Point `acme.sh`'s reload command at `nginx -t && nginx -s reload`.
5. Deploy RS Panel, e-mail the old `panel-ssl-sync.sh` script and any cron that
   called `/etc/init.d/bt`, then disable `btpanel`, `BT-FirewallServices`,
   `monitor`, `site_total` and the unused Apache/OpenLiteSpeed services.
6. Verify all sites, then remove dead `bt-monitor`/`site_total` syslog lines from
   the vhosts.

## Command line

No arguments starts the server. Pass a command to run the aaPanel-style CLI
(`bt` equivalent) on the server; it works on the same config and SQLite
database as the running panel:

```bash
rspanel status                    # service state, entrance and login URL
rspanel info                      # same, plus config/data/binary paths
rspanel start|stop|restart        # control the rspanel systemd service
rspanel logs -n 200               # recent journal entries

rspanel password [USER]           # change a password (prompts twice, hidden)
rspanel user list                 # list accounts
rspanel user create NAME          # create an extra account
rspanel user rename OLD NEW       # rename an account
rspanel totp disable [USER]       # emergency: two-step sign-in off, app and email
rspanel setup                     # install what the panel itself needs, look after logs
rspanel captcha show|off          # captcha recovery, works on a running panel
rspanel protect on|off            # Fail2Ban for SSH, the panel and repeat offenders
rspanel waf block|watch|off       # WAF for every website, also new ones
rspanel default-page on|off       # neutral answer for domains without a website

rspanel entrance show             # print the current secret entrance + URL
rspanel entrance set PATH         # set a specific entrance
rspanel entrance rotate           # generate a new random entrance
```

Passwords are read from `--password VALUE`, `RSPANEL_NEW_PASSWORD`, or an
interactive prompt; they are never echoed or printed. Password/TOTP/entrance
changes restart the service so old sessions die — pass `--no-restart` to skip
that.

When the optional `panel_url` and `panel_vhost` keys are set, `entrance` also
rewrites the Nginx proxy vhost and reloads Nginx, validating with `nginx -t`
and rolling both files back if Nginx rejects the change. Every CLI mutation is
appended to the panel audit log.

## Configuration reference

See [`config.example.toml`](./config.example.toml). Key fields:

- `bind` — panel listen address (keep on loopback).
- `entrance` — secret URL prefix, e.g. `/my-secret-entrance`.
- `data_dir` — SQLite DB, sessions, site index and database backups.
- `files_root` / `apps_dir` — file manager sandbox root and Compose directory.
- `[hosting]` — Nginx, acme.sh, Pure-FTPd and web-root paths.
- `[mysql]` — MariaDB admin credentials (never returned by the API).
- `trust_proxy` — set when behind exactly one reverse proxy that appends to (or
  overwrites) `X-Forwarded-For`; the last entry is used as the client IP
  (also marks cookies `Secure`).
- `public_ip` — optional; flags domains whose DNS does not resolve to it.
- `terminal_user` — drops the terminal shell to this user when running as root.
- `caddyfile`, `caddy_admin`, `acme_email`, `caddy_manage` — optional Caddy
  reverse-proxy integration for hosts where Caddy, not Nginx, is the web server.

## API overview

All endpoints are under `<entrance>/api` and require the session cookie (except
`auth/status`, `auth/captcha`, `auth/login`, `auth/bootstrap`, `auth/logout`,
`auth/passkey`, `auth/passkey/start`). Sub accounts can only use the routes under
`<entrance>/api/my`, which mirror the ones below as far as their permissions go
(`member_routes` in `src/main.rs`, `access::needs`).

- Auth: `POST /api/auth/bootstrap|login|logout`, `GET /api/auth/me`, `POST /api/auth/password`, `POST /api/auth/totp/setup|enable|disable`, `GET /api/auth/second`, `POST /api/auth/second/send`, `POST /api/auth/email/setup|enable|disable`, `POST /api/auth/recovery`
- Sign-in protection: `GET /api/auth/captcha` (public), `GET|PUT /api/signin-protection`, `DELETE /api/signin-protection/block`
- Passkeys: `POST /api/auth/passkey/start`, `POST /api/auth/passkey` (public), `GET|POST /api/auth/passkeys`, `POST /api/auth/passkeys/start`, `DELETE /api/auth/passkeys/{id}`
- Sub accounts: `POST /api/users` (`sub`, `private`, `perms`, `limits`, `port`), `PUT /api/users/{name}/{access,domain}`, `POST /api/users/{name}/suspend`, `DELETE /api/users/{name}?purge=`, `GET /api/resources`, `POST /api/transfer`
- Panel: `GET|PUT /api/panel-domain`, `GET|PUT /api/root-access`, `GET|PUT /api/pages`, `GET|PUT /api/pages/{id}`
- Updates: `GET|PUT|POST /api/update`, `POST /api/update/check`
- Certificates: `POST /api/sites/{name}/ssl/{issue,test,self,cert}`, `PUT /api/panel-cert`
- Google Drive: `GET|DELETE /api/drive`, `POST /api/drive/{connect,poll,test}`
- Health: `GET /api/health` (Docker, Nginx/Caddy, hosting, entrance, version, timezone, server_timezone)
- Preferences: `GET /api/prefs`, `PUT /api/prefs` (time zone), `GET /api/timezones` (IANA list)
- Hosting: `GET|POST /api/sites`, `GET|PUT|DELETE /api/sites/{name}`, `POST /api/sites/sync`, `GET /api/sites/logs/{name}`, `GET /api/sites/{name}/vhost`, `PUT /api/sites/{name}/state`, `PUT /api/sites/{name}/aliases`
- SSL: `GET /api/ssl`, `POST /api/sites/{name}/ssl/issue`, `POST /api/sites/{name}/ssl/cert`, `POST /api/ssl/renew`
- Services: `GET /api/services`, `GET /api/services/{name}/status`, `POST /api/services/{name}/action/{start|stop|restart|enable|disable}`
- Databases: `GET /api/databases`, `POST /api/databases/mysql|postgres`, `DELETE /api/databases/mysql|postgres/{name}`, `POST /api/databases/.../{name}/backup`, `GET /api/databases/backups`
- Cron: `GET|POST /api/cron`, `DELETE /api/cron?line=...`
- Firewall: `GET /api/firewall`, `POST /api/firewall/rules`, `DELETE /api/firewall/rules/{n}` (body: the rule as shown), `POST /api/firewall/{toggle,block}`, `PUT /api/firewall/policy`
- WAF: `GET|PUT /api/waf`, `GET|PUT /api/waf/sites/{name}`, `POST /api/waf/sites/{name}/guard`, `POST|DELETE /api/waf/bans`
- Attack protection: `GET|PUT /api/shield`; vulnerabilities: `GET|PUT /api/cve`, `POST /api/cve/scan`
- Requests of every website: `GET /api/sites-traffic`; downloads to the server: `GET|POST /api/files/fetch`, `DELETE /api/files/fetch/{id}`
- FTP: `GET|POST /api/ftp`, `POST /api/ftp/{login}/password`, `DELETE /api/ftp/{login}`
- Docker / apps / files / monitoring / domains (Caddy): see `src/main.rs`
- WebSockets: `ws://host<entrance>/ws/metrics`, `ws://host<entrance>/ws/terminal?id=<terminal>`. `GET/POST /api/terminals` lists and opens terminals, `PUT/DELETE /api/terminals/{id}` changes and closes one
- Mail: `GET /api/mail`, `GET /api/mail/queue`, `GET|PUT /api/mail/aliases`, `DELETE /api/mail/aliases/{name}`, `GET|POST /api/mail/hostnames`, `DELETE /api/mail/hostnames/{name}`, `POST /api/mail/{flush,toggle,reload,test}`
- DNS: `GET /api/dns/lookup?name=&type=&server=`, `GET /api/dns/propagate`, `GET|POST /api/dns/hosts`, `GET /api/dns/sites`
- Alerts: `GET|PUT /api/alerts`, `GET /api/alerts/history`, `POST /api/alerts/run`, `POST /api/alerts/{key}/resolve`
- Accounts & backups: `GET|POST /api/users`, `PUT|DELETE /api/users/{name}`, `POST /api/users/{name}/password`, `GET|POST /api/backups`, `GET|DELETE /api/backups/{name}` (plus `POST /api/backups/{name}/restore`), `GET /api/entrance`, `POST /api/entrance/rotate`, `POST /api/files/archive`, `POST /api/files/extract`
- System: `GET|PUT /api/host`, `PUT /api/host/swap`, `POST /api/host/power`, `GET|POST /api/host/updates`, `POST /api/host/updates/refresh`, `PUT /api/host/updates/auto`, `GET /api/host/disk-usage`, `GET|POST /api/host/cleanup`, `GET /api/processes`, `POST /api/processes/{pid}/signal`
- Jobs & logs: `GET /api/jobs`, `GET /api/jobs/{id}`, `POST /api/jobs/{id}/cancel`, `GET /api/logs/sources`, `GET /api/logs`
- Scheduled backups & restore: `GET|PUT /api/backup-plans`, `DELETE /api/backup-plans/{id}`, `POST /api/backup-plans/{id}/run`, `POST /api/backup-upload`, `POST /api/sites/{name}/{backup,restore}`, `POST /api/db/{engine}/{name}/restore`
- Channels: `GET|POST /api/channels`, `DELETE /api/channels/{id}`, `POST /api/channels/{id}/test`, `PUT /api/mailer`, `POST /api/mailer/test`
- Install and upkeep: `POST /api/software/setup`, `GET|PUT /api/upkeep`, `POST /api/upkeep/{core,rotate}`; certificate check: `POST /api/sites/{name}/ssl/test`
- More: `GET /api/sites/{name}/traffic?range=&from=&to=`, `GET /api/db/{engine}/{name}/tables`, `PUT|DELETE /api/db-users/{engine}`, `PUT /api/cron`, `POST /api/cron/{toggle,run}`, `GET /api/docker/resources`, `DELETE /api/docker/resources/{kind}/{name}`, `POST /api/docker/{pull,prune/{kind}}`, `GET|POST|DELETE /api/security/ssh-keys`, `POST /api/security/fail2ban/{jail}`
- Software manager: `GET /api/software`, `POST /api/software/{id}` (`action`: `install`, `update`, `version`, `release`, `remove`), `GET /api/software/{id}/versions`, `GET|PUT /api/software/{id}/settings`, `GET|PUT /api/software/{id}/config?file=`, `POST /api/software/{id}/service/{action}`, `GET /api/php-versions`
- Node.js: `GET|POST /api/node`; WordPress: `GET|POST /api/wordpress`, `POST /api/wordpress/{site}/version`, `GET|PUT /api/wordpress/{site}/settings`
- Alert read marks (per user): `POST /api/alerts/read`
- System components: `GET /api/plugins`, `GET /api/plugins/{id}`, `POST /api/plugins/{id}/test`, `POST /api/plugins/{id}/action/{action}`, `GET|PUT /api/plugins/{id}/config`, `POST /api/plugins/{id}/config/test`
- Security: `GET /api/security/{overview,ports,connections,ssh,fail2ban,ssh-attempts,firewall-events,access,accounts}`
- Cloudflare: `GET|DELETE /api/cloudflare`, `POST /api/cloudflare/token`, `GET /api/cloudflare/zones`, `GET|POST /api/cloudflare/records`, `PUT|DELETE /api/cloudflare/records/{zone}/{record}`, `GET /api/cloudflare/sites`, `POST /api/cloudflare/site/ensure`

## Security notes

- Argon2id password hashing, TOTP (RFC 6238) with a ±1 step window, hashed/opaque
  session tokens.
- Sign-in protection (defaults): 8 failures in 5 minutes block an address for 15
  minutes; 1200 API requests a minute per signed-in address, 60 without a
  session. IPv6 is counted per /64. Counters live in memory, so a restart
  clears them. Behind a proxy, set `trust_proxy = true`, otherwise every visitor
  shares one address.
- After 40 failed sign-ins in 10 minutes from any addresses, everyone gets a
  captcha until it is quiet again. Failures are written to `<data_dir>/signin.log`
  for Fail2Ban. A code from the authenticator app works once. Codes by email
  work once, for 10 minutes and 5 tries; recovery codes are stored as hashes.
- Downloads from a URL reach public addresses only; private networks and the
  server itself are refused, also after redirects.
- The vulnerability check sends names and versions of software to OSV.dev and the
  NVD, nothing else. Turn it off under *Security → Vulnerabilities*. The kernel,
  containers and software installed by hand are not covered.
- Captcha: provider keys must pass a live test before they are saved. If the
  provider is unreachable, run `rspanel captcha off`. The provider's script loads
  only inside `captcha.html`, which has its own CSP; it runs on the panel's
  origin and can see the panel address, so choose the built-in picture if that
  matters to you.
- Sub accounts: the panel's ordinary API refuses them by type, and every route
  under `/api/my` is refused unless it is listed with a permission. Each account
  has its own Linux user (`rsp<id>`) that owns its website files and runs its
  PHP in a pool with `open_basedir`; its file manager runs in a process that
  gives up root before it reads the request. Dumps are imported with a temporary
  database user that reaches one database.
- Private accounts are closed to administrators in the panel (websites, files,
  databases, apps, containers, backups, schedules, activity, password reset).
  This is not encryption: whoever has root on the server, through SSH, a cron
  job or the panel's own terminal, can still read the data.
- A sub account cannot edit Compose files, open a terminal, add cron jobs or
  write Nginx directives, because each of these would give it root.
- Passkeys require user verification and are bound to the domain they were made
  for, so they need a domain with HTTPS. A passkey replaces password and code.
- Root access is limited by default. Changing it needs the password.
- Google Drive uses the scope `drive.file`: the panel reaches only files it
  created. The client secret and token are stored in the panel database, which
  is part of panel backups, and are never sent to the browser.
- `rspanel.service` must not contain `User=root`: together with
  `NoNewPrivileges` systemd then removes `CAP_SETUID`, and PostgreSQL commands
  and sub accounts stop working. Replace the unit when you upgrade from 0.5 or
  earlier.
- Entrance path enforced twice (Nginx + Rust router); cookies scoped to it.
- CSRF guard: non-GET `/api` requests with a mismatched `Origin` are rejected.
- File manager path resolution canonicalizes and confines to `files_root`.
- Site creation validates domains/roots/proxy targets and tests the full Nginx
  config before reloading; rejected configs are rolled back.
- Nginx/MySQL/Pure-FTPd/systemctl arguments are passed as argument arrays — no
  shell string interpolation of user input.
- The panel runs as root to manage the stack. The terminal drops privileges when
  `terminal_user` is set. Protect the entrance path like a password.
- Every `/api/plugins/*` and `/api/security/*` handler requires a session; the
  only unauthenticated route is `/api/auth/status` (login-state probe) plus the
  auth endpoints themselves.
- Config edits from the Software page write the file, run the component's
  config test, and restore the previous file when the test rejects it.
- Response headers (except `captcha.html`): `Content-Security-Policy` with `script-src 'self'` (the
  theme bootstrap is an external file, no inline scripts), `X-Frame-Options:
  DENY`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
  `Permissions-Policy` (camera/microphone/geolocation/payment off) and
  `Cross-Origin-Opener-Policy: same-origin`.

### Linked panels

One panel can see and manage others (**Panels** in the navigation). On the server to be managed, open
**Managed by**, choose the rights and make a code; paste it under **Linked panels** on the other one.

| Rights | The other panel can |
|---|---|
| View only | see load, services, websites, certificates and alerts |
| Manage | also start, stop and restart services and update this panel |
| Full access | also open this panel, signed in as the administrator who made the code |

- The code holds the address and a secret that works once within ten minutes. It needs the administrator's password.
- The managing panel makes an Ed25519 key per link; the managed one stores the public key only. Requests are
  signed over link, time, a one-time number and content.
- Connections use HTTPS without redirects. The certificate must be publicly trusted, or be exactly the one whose
  fingerprint is in the code.
- Only `POST /api/link/pair`, `/api/link/call` and `/api/auth/linked` serve this, and not at the ports of sub accounts.
- Full access skips the password and two-step sign-in of the managed panel, so the managing panel must be
  protected at least as well. Ending a link ends its sessions.

## Limitations

- The software manager needs Ubuntu or Debian. MySQL publishes amd64 packages only; Apache publishes none, so the distribution's are used.
- A database cannot return to an older series. PostgreSQL versions are installed side by side; moving data between them is manual.
- Copies built by aaPanel can be configured here, but aaPanel updates them.

- Administrators share full access. Sub accounts have no disk quota and no CPU or memory limits, cannot install WordPress themselves, and cannot restore PostgreSQL dumps.
- A website can be handed over only if its folder is inside `sites_root` and no other site uses it.
- An account's port must be opened in the firewall, and browsers warn about its certificate until the account has a domain.
- The Mail page manages an MTA that is already installed (sendmail on the default stack, or postfix); it does not install a mail server. Outbound port 25 must be open at the provider for external delivery.
- DNS lookups use the system `dig`; the panel does not run an authoritative DNS server. Cloudflare management needs a token with **Zone → Zone → Read** and **Zone → DNS → Edit**; records are limited to the allow-listed types and names inside a zone the token can read. `RSPANEL_CLOUDFLARE_API` overrides the API base URL for tests only.
- The Cloudflare token is written to `<data_dir>/cloudflare.token` mode 0600. It is not part of panel backups (the backup only packages the SQLite snapshot, `sites.json` and optionally the config).
- Existing ("Imported") Nginx vhosts are read-only by design; edit their files
  manually or recreate them as managed sites.
- Cron management targets the root crontab only.
- Metrics history is ~72h at 5s resolution (configurable via `monitor_retention`).
- Caddy integration is optional; on Nginx hosts it simply shows as not installed.

## Architecture (MVP)

The codebase is split into three explicit layers, both in the Rust backend and in
the web UI. The rule is simple: **model** knows data and the host OS,
**view** knows how to present and parse, **presenter** knows what should happen.

### Backend (`src/`)

```
src/
  main.rs            entry point: CLI dispatch, startup, routing, entrance mount
  model/             entities, persistence and OS integrations — no HTTP
    config.rs          config file, hosting/mysql sections, entrance helpers
    db.rs              SQLite schema + queries
    auth.rs            sessions, Argon2, TOTP, password policy, rate limit
    cmd.rs             async command runner (timeouts, stdin)
    hosting/mod.rs     Nginx vhost import/render/validate + managed sites
    ssl.rs             acme.sh issue/install/list, certificate parsing
    services.rs        systemd unit management (allow-list)
    databases.rs       MariaDB/PostgreSQL list/create/drop/backup
    cron.rs            root crontab parse/validate/add/delete
    waf/mod.rs         WAF settings per website, saving, log
    waf/rules.rs       WAF rules as Nginx maps, bans and guard pages
    waf/traffic.rs     request counting, bans, unusual traffic
    firewall.rs        UFW status/add/delete (IPv4+IPv6 pairs)
    ftp.rs             Pure-FTPd account management
    caddy.rs           optional Caddyfile generation + reload
    monitor.rs         domain/DNS/HTTP/TLS checker
    sysmon.rs          system sampler + live broadcast
    docker.rs          Docker Engine API client + compose wrapper
    files.rs           sandboxed filesystem API
    host.rs            updates, hostname, swap, power, disk usage, clean-up
    jobs.rs            long tasks as transient systemd units with a log
    schedule.rs        backup plans, retention, off-site copies
    certs.rs           Where certificates come from, automatic issuing
    update.rs          New releases of the panel
    gdrive.rs          Google Drive sign-in, upload, retention
    access.rs          who may do and see what (sub accounts, private accounts)
    isolate.rs         Linux user, PHP pool and file helper per sub account
    gateway.rs         ports of sub accounts, domains of the panel
    pages.rs           pages for visitors: errors, maintenance, suspended
    passkey.rs         WebAuthn registration and sign-in
    rootmode.rs        full or limited root access
    logs.rs            journal and /var/log reader
    traffic.rs         access log lines, last 24 hours of every website
    analytics.rs       totals per website, hour and day, for any period
    notify.rs          outgoing mail and notification channels
    second.rs          codes by email and recovery codes
    tools.rs           Fail2Ban, UFW, Postfix, rclone, acme.sh; several installs at once
    upkeep.rs          what the panel needs, care of logs
    sshkeys.rs         authorized_keys per account
    terminal.rs        kept shells, their WebSocket + metrics WebSocket
  presenter/         use-cases shared by every interface
    auth.rs            bootstrap, login (rate limit + TOTP), logout
    accounts.rs        create/rename/password changes, TOTP lifecycle
    members.rs         hand over, suspend and delete sub accounts
    entrance.rs        show/set/rotate the secret entrance + Nginx sync
    service.rs         start/stop/restart/status/logs of the panel unit
  view/              interfaces that expose the panel
    http.rs            cookies, `AuthUser` extractor, client IP, Origin guard
    api.rs             HTTP handlers (auth, docker, apps, files, system)
    accounts_api.rs    HTTP handlers (accounts, /api/my and its gate)
    hosting_api.rs     HTTP handlers (sites, SSL, services, databases, ...)
    system_api.rs      HTTP handlers (jobs, host, logs, backup plans, traffic, ...)
    cli.rs             `rspanel <command>` shell interface
```

The HTTP handlers and the CLI are thin views: they parse arguments, call a
presenter and render the result (JSON or terminal output). Business rules — for
example password policy, entrance validation, Nginx rollback — live once in the
presenter/model layer, so the web UI and the CLI can never drift apart.

### Frontend (`ui/` → `web/`)

React 19 and TypeScript, bundled by Vite. `ui/` is the source, `web/` the
committed build that the panel serves.

```
ui/src/
  api.ts, format.ts, router.ts, prefs.ts   data, formatting, hash routes, appearance
  app.tsx, nav.ts                          frame, navigation, command palette
  ui/                                      the component kit (see below)
  styles/                                  tokens.css, palettes.css, base.css, components.css, shell.css
  pages/*.tsx                              one file per page, loaded on demand
```

```bash
cd ui
npm ci
npm run dev      # Vite dev server; proxies the API to a panel on 127.0.0.1:18080
npm run build    # type-check and write ../web (commit the result)
npm run icons    # after adding an icon name to scripts/icons.mjs
```

Run the backend tests with `cargo test`.

## Design system

The UI follows Material Design 3, tuned for a dense operations tool. Pages never
style themselves: they compose the kit in `ui/src/ui`, so a change there reaches
every screen.

- **Data first.** One 48 px bar carries the title and search, there is no second
  page header, rows are 36 px and text is 13 px. *Settings → Appearance* offers a
  comfortable density, and touch screens always get larger targets.
- **One density scale.** `--bar-h`, `--row-h`, `--control-h`, `--field-h`, `--pad`
  and `--gap` in `styles/base.css` size every component.
- **Tokens only.** Colour, shape, elevation and motion come from
  `styles/tokens.css` and `styles/palettes.css` (nine palettes, light and dark).
- **Adaptive layout.** Drawer from 1200 px, icon rail from 600 px, bottom bar on
  phones. Tables turn into stacked rows below 840 px, dialogs into bottom sheets
  below 600 px.
- **Colour means state**, and always comes with a word or an icon.
- **Motion explains change.** View Transitions between pages, short springs for
  dialogs, menus and navigation; exits are faster than entrances and
  `prefers-reduced-motion` turns it off.

Screenshots in `docs/` use a demo host name and `example.com` sites.

## Data sources

Vulnerability data is fetched by each panel from public sources that allow it:

- [OSV.dev](https://osv.dev) by Google, with the security data of
  [Ubuntu](https://ubuntu.com/security/notices) (CC-BY-SA 4.0) and
  [Debian](https://security-tracker.debian.org).
- [National Vulnerability Database](https://nvd.nist.gov). This product uses the
  NVD API but is not endorsed or certified by the NVD.
- [Known Exploited Vulnerabilities catalog](https://www.cisa.gov/known-exploited-vulnerabilities-catalog)
  by CISA (CC0 1.0). CISA does not endorse this product.

Network ranges of Cloudflare come from [cloudflare.com/ips](https://www.cloudflare.com/ips/).

## License

MIT — see [LICENSE](./LICENSE).
