# RS Panel (RS-Panel)

**A fast, focused server control panel written in Rust** — the aaPanel replacement
that keeps the websites and databases you already run. One small binary, one
config file, one systemd unit, and a secret entrance that only you know.

[![Rust](https://img.shields.io/badge/Rust-1.80%2B-orange)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](#license)


## What it does

| Area | What RS Panel gives you |
|---|---|
| **Websites** | Lists your existing Nginx vhosts (imported custom rules are never overwritten), creates and manages new static, PHP and reverse-proxy sites, validates every change with `nginx -t` and rolls back if Nginx rejects it. Per-site settings page (`#/site/<domain>`) with **availability** (Active / Maintenance mode with a custom 503 page and `Retry-After` / Suspended), hostname editing, read-only Nginx config viewer, logs, and deletion. Works for imported sites too: pausing swaps in a state vhost while the original is kept in `.rspanel-orig` and restored exactly on reactivation; deleting backs the vhost up under `<data_dir>/vhost-backups/`. Access/error log viewer. |
| **SSL certificates** | Lists site certificates with live expiry, issuer and SANs, renews existing sites with acme.sh over HTTP-01, issues new ones, uploads custom PEMs, and shows every acme.sh registration. |
| **Services** | Start, stop, restart or reload systemd units, toggle start-at-boot, filter by category, and read the journal — for Nginx, PHP-FPM, MariaDB, PostgreSQL, Pure-FTPd, Docker, Fail2Ban, Redis, SSH, cron and RSPanel. |
| **Databases** | MariaDB/MySQL and PostgreSQL database lists with sizes, create database + user, drop, and SQL backups. Credentials stay in the server config and are never returned by the API. |
| **Cron** | Read the root crontab, add validated jobs (5-field schedule, single-line command), delete jobs. Jobs created here carry an `# RSPanel` marker. |
| **Firewall** | UFW status, add/delete rules (port or range, protocol, action, source IP/CIDR, comment), enable/disable — with a guard that always allows SSH before enabling. Deleting a rule removes its IPv6 twin too. |
| **FTP** | Pure-FTPd account list, create (chowned to the web user, chrooted to its home), password change and delete. |
| **Docker & apps** | Docker Engine API over the unix socket: containers, start/stop/restart/remove, logs, stats; Compose project management. |
| **Mail** | Local MTA (sendmail/postfix) status, start/stop/reload, queue view and flush, local aliases and hostnames (edited through a privileged helper because `/etc` is read-only for the panel service), mail log tail and a test-send form. |
| **DNS** | Record lookup for A/AAAA/CNAME/MX/NS/TXT/SOA/PTR/SRV/CAA against any resolver, propagation across Cloudflare/Google/Quad9/OpenDNS, per-site DNS health (A/AAAA/MX/NS/SPF/DMARC), `/etc/hosts` editing and resolver config view. |
| **Cloudflare** | Standalone page: save an API token (verified before saving, stored 0600 outside SQLite/backups, only a 4-char hint is shown), pick a zone, create/edit/delete DNS records (A/AAAA/CNAME/TXT/MX/NS/CAA/SRV/PTR, proxied toggle, priority, TTL, comments) and point managed sites at this server's public IP. |
| **Alerts** | Threshold rules (disk, memory, load, certificate expiry, SSH brute-force, stopped services, firewall off) checked every 30–3600s, deduplicated into a history with resolve, and optional webhook/email notification with a test button. Open alerts surface on the dashboard. |
| **Accounts & backups** | Add/rename/delete panel accounts, reset another account's password (signs it out), and snapshot the panel (SQLite DB via `VACUUM INTO`, metadata, optional config) into downloadable `.tar.gz` archives, and restore a panel backup with SQLite's online backup API (a safety copy of the live DB is kept first). |
| **Files & terminal** | Sandboxed file manager with an editable path bar, breadcrumbs, upload, rename, copy, permissions (chmod), archive (`.tar.gz`) and extract, delete, download and a **CodeMirror code editor** (JSON, JS/TS, CSS, HTML/PHP, YAML, Markdown, shell, SQL, Nginx, Dockerfile, C/Python/Go…). PTY-backed web terminal with privilege drop via `terminal_user`. |
| **Monitoring** | CPU, load, RAM/swap, disks, network and top processes with charts and live WebSocket updates; a domain checker for DNS, HTTP and TLS expiry. |
| **Software (plugins)** | Installed stack components (Nginx, PHP-FPM, MariaDB, PostgreSQL, Pure-FTPd, Docker, OpenSSH, Fail2Ban, UFW, RSPanel): versions, service state, start/stop/restart/reload, boot enable/disable, config test (`nginx -t`, `php-fpm -t`, `sshd -t`, `fail2ban-client -t`) and a syntax-highlighted config editor that validates and rolls back on failure. |
| **Security** | Live posture overview (firewall, SSH hardening, Fail2Ban, public database listeners, TLS 1.0/1.1 vhosts), listening ports with owning processes, established connections, SSH failures/accepted logins, UFW block/allow events, site access-log top sources/paths and local login accounts. |
| **Panel security** | Entrance path rotation from Settings/CLI (config + Nginx vhost rewritten together and validated), secret entrance path (every other URL is 404, enforced by both Nginx and the Rust process), Argon2id hashes, TOTP 2FA, session cookies scoped to the entrance with HttpOnly + SameSite, Origin checks, rate limiting, audit log. Strict CSP (`script-src 'self'`), X-Frame-Options DENY, nosniff, no-referrer, Permissions-Policy and COOP. |

The backend is a single static binary (~6.7 MB release, no Python/Node runtime).
The frontend ships as static assets with **no build step**.

### Screenshots

Light and dark themes, switchable from the top bar or *Settings → Appearance*.

The panel displays every date in one time zone (**Settings → Time zone**, default `Asia/Ho_Chi_Minh`). The choice is stored in the panel database and applied to backups, audit activity, alerts, certificates, file times and charts, so operators in different countries see the same clock; host logs keep the host's own time zone. A running live clock in the card shows what the current setting looks like.
Screenshots use placeholder `example.com` sites and a demo hostname:

![Dashboard — light](docs/screenshot-dashboard.png)
![Dashboard — dark](docs/screenshot-dashboard-dark.png)
![Sites and SSL](docs/screenshot-sites.png)
![Sign in](docs/screenshot-login.png)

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

```bash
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
rspanel totp disable [USER]       # emergency 2FA recovery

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
`auth/status`, `auth/login`, `auth/bootstrap`, `auth/logout`).

- Auth: `POST /api/auth/bootstrap|login|logout`, `GET /api/auth/me`, `POST /api/auth/password`, `POST /api/auth/totp/setup|enable|disable`
- Health: `GET /api/health` (Docker, Nginx/Caddy, hosting, entrance, version, timezone, server_timezone)
- Preferences: `GET /api/prefs`, `PUT /api/prefs` (time zone), `GET /api/timezones` (IANA list)
- Hosting: `GET|POST /api/sites`, `GET|PUT|DELETE /api/sites/{name}`, `POST /api/sites/sync`, `GET /api/sites/logs/{name}`, `GET /api/sites/{name}/vhost`, `PUT /api/sites/{name}/state`, `PUT /api/sites/{name}/aliases`
- SSL: `GET /api/ssl`, `POST /api/sites/{name}/ssl/issue`, `POST /api/sites/{name}/ssl/cert`, `POST /api/ssl/renew`
- Services: `GET /api/services`, `GET /api/services/{name}/status`, `POST /api/services/{name}/action/{start|stop|restart|enable|disable}`
- Databases: `GET /api/databases`, `POST /api/databases/mysql|postgres`, `DELETE /api/databases/mysql|postgres/{name}`, `POST /api/databases/.../{name}/backup`, `GET /api/databases/backups`
- Cron: `GET|POST /api/cron`, `DELETE /api/cron?line=...`
- Firewall: `GET /api/firewall`, `POST /api/firewall/rules`, `DELETE /api/firewall/rules/{n}`, `POST /api/firewall/toggle`
- FTP: `GET|POST /api/ftp`, `POST /api/ftp/{login}/password`, `DELETE /api/ftp/{login}`
- Docker / apps / files / monitoring / domains (Caddy): see `src/main.rs`
- WebSockets: `ws://host<entrance>/ws/metrics`, `ws://host<entrance>/ws/terminal`
- Mail: `GET /api/mail`, `GET /api/mail/queue`, `GET|PUT /api/mail/aliases`, `DELETE /api/mail/aliases/{name}`, `GET|POST /api/mail/hostnames`, `DELETE /api/mail/hostnames/{name}`, `POST /api/mail/{flush,toggle,reload,test}`
- DNS: `GET /api/dns/lookup?name=&type=&server=`, `GET /api/dns/propagate`, `GET|POST /api/dns/hosts`, `GET /api/dns/sites`
- Alerts: `GET|PUT /api/alerts`, `GET /api/alerts/history`, `POST /api/alerts/{run,test}`, `POST /api/alerts/{key}/resolve`
- Accounts & backups: `GET|POST /api/users`, `PUT|DELETE /api/users/{name}`, `POST /api/users/{name}/password`, `GET|POST /api/backups`, `GET|DELETE /api/backups/{name}` (plus `POST /api/backups/{name}/restore`), `GET /api/entrance`, `POST /api/entrance/rotate`, `POST /api/files/archive`, `POST /api/files/extract`
- Software: `GET /api/plugins`, `GET /api/plugins/{id}`, `POST /api/plugins/{id}/test`, `POST /api/plugins/{id}/action/{action}`, `GET|PUT /api/plugins/{id}/config`, `POST /api/plugins/{id}/config/test`
- Security: `GET /api/security/{overview,ports,connections,ssh,fail2ban,ssh-attempts,firewall-events,access,accounts}`
- Cloudflare: `GET|DELETE /api/cloudflare`, `POST /api/cloudflare/token`, `GET /api/cloudflare/zones`, `GET|POST /api/cloudflare/records`, `PUT|DELETE /api/cloudflare/records/{zone}/{record}`, `GET /api/cloudflare/sites`, `POST /api/cloudflare/site/ensure`

## Security notes

- Argon2id password hashing, TOTP (RFC 6238) with a ±1 step window, hashed/opaque
  session tokens, login rate limit (8 failures / 5 min per IP).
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
- Response headers: `Content-Security-Policy` with `script-src 'self'` (the
  theme bootstrap is an external file, no inline scripts), `X-Frame-Options:
  DENY`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
  `Permissions-Policy` (camera/microphone/geolocation/payment off) and
  `Cross-Origin-Opener-Policy: same-origin`.

## Limitations

- Panel accounts share full root-level access; there are no roles or per-site permissions (no reseller / multi-tenant accounts).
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
the static web UI. The rule is simple: **model** knows data and the host OS,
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
    firewall.rs        UFW status/add/delete (IPv4+IPv6 pairs)
    ftp.rs             Pure-FTPd account management
    caddy.rs           optional Caddyfile generation + reload
    monitor.rs         domain/DNS/HTTP/TLS checker
    sysmon.rs          system sampler + live broadcast
    docker.rs          Docker Engine API client + compose wrapper
    files.rs           sandboxed filesystem API
    terminal.rs        PTY WebSocket + metrics WebSocket
  presenter/         use-cases shared by every interface
    auth.rs            bootstrap, login (rate limit + TOTP), logout
    accounts.rs        create/rename/password changes, TOTP lifecycle
    entrance.rs        show/set/rotate the secret entrance + Nginx sync
    service.rs         start/stop/restart/status/logs of the panel unit
  view/              interfaces that expose the panel
    http.rs            cookies, `AuthUser` extractor, client IP, Origin guard
    api.rs             HTTP handlers (auth, docker, apps, files, system)
    hosting_api.rs     HTTP handlers (sites, SSL, services, databases, ...)
    cli.rs             `rspanel <command>` shell interface
```

The HTTP handlers and the CLI are thin views: they parse arguments, call a
presenter and render the result (JSON or terminal output). Business rules — for
example password policy, entrance validation, Nginx rollback — live once in the
presenter/model layer, so the web UI and the CLI can never drift apart.

### Frontend (`web/assets/`)

```
web/assets/
  vendor/            xterm + fit addon, CodeMirror 5 + modes/addons (unmodified)
  css/               app.css, favicon.svg
  model/             API client, app state, formatters — no DOM writes
    api.js             base path, fetch/WebSocket URLs, GET/POST/PUT/DEL
    store.js           global state, cleanup registry, live handles
    format.js          byte/time/percent formatters, HTML escaping
  view/              pure rendering and DOM helpers — no API calls
    dom.js             $, $$, debounce, initials
    ui.js              badges, empty/loading/error blocks, toasts, modals
    chart.js           canvas chart rendering + tooltip
    theme.js           light/dark/auto theme handling
    icons.js           SVG icon set
    auth.js, shell.js  auth-screen and app-shell markup
    pages/*.js         one HTML template module per page
  presenter/         page controllers: fetch via model, render via view
    boot.js            startup, routing, health polling, shell lifecycle
    routes.js          route registry and navigation groups
    pages/*.js         one controller per page (events + local state)
```

Classic scripts share one global scope (no bundler, no build step); `web/index.html`
loads them in dependency order. Run tests with `cargo test`.

## Design system

The web UI is a quiet ops console: a neutral graphite surface, one accent blue,
and colour reserved for state. A few rules keep it from turning into badge soup:

- **One accent, colour for state.** Tokens in `web/assets/css/app.css`; light and
  dark share the same names, so tints follow the theme.
- **One state mark per row.** A healthy row shows plain text (no badge); only an
  exception earns colour. Status text lives in `view/pages/*.js`, never in CSS.
- **One question per screen.** The dashboard opens with an attention strip
  (all clear, or what needs attention and the way there), then a four-tile KPI
  strip divided by hairlines, then trends, then detail.
- **Numbers before pixels.** Every KPI is rendered from the same API payload the
  charts use; the checks live in the Playwright pass, not in the template.
- **Motion is short and opt-out.** Transitions are 120–160 ms with one easing
  curve; `prefers-reduced-motion` disables them.
- **Type floor 12 px**, 13.5 px base, tabular figures for anything that changes,
  visible focus rings and 44 px touch targets on phones.

Screenshots in `docs/` are generated from a demo dataset (host `rs-demo`,
`example.com` sites) with Playwright.

## License

MIT — see [LICENSE](./LICENSE).
