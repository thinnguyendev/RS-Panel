# Changelog

Every release of RS Panel, newest first. Each entry starts with one sentence, then lists changes under
the same headings in the same order: New, Improved, Fixed, Security, Good to know.

## 0.12.0 (2027-01-02)

Link your servers: see and manage other RS Panels from one of them.

### New
- **Panels**: load, memory, disk, services, websites, certificates and alerts of every linked server on one page, asked once a minute. You get an alert when a server stops answering.
- **Link with a code**: make a code on the server to be managed, paste it on the other one. No password is shared.
- **Three levels of rights**, chosen on the managed server: view only; manage (services and panel updates); or full access, which also opens that panel signed in.
- **Update several panels at once** from the same page.
- **Managed by**: see which panels can reach this server, when and from where they last did, and end a link at once.

### Security
- Each link has a key of its own. The managed panel keeps only the public half, so a copy of its database opens nothing. Every request is signed, works for two minutes at most and only once.
- A code works once, for ten minutes, and can only be made with your password. It can be tied to one IP address.
- Panels are reached over HTTPS only. A certificate made by the server itself is recognised by its fingerprint.
- A linked panel reaches a handful of functions, never the rest of the API. Private accounts stay hidden.
- Ending a link also signs out everybody who came in through it. Both panels write down what was done.
- Creating an administrator, changing the password of another one and setting up an authenticator app now ask for your own password. Before, somebody with only a borrowed session could give themselves lasting access.
- Changing a password also cancels link codes and sign-ins from linked panels that are still open.
- Accounts can no longer have names the panel uses for its own entries in the activity log.

### Good to know
- With full access, whoever controls the managing panel controls the managed server too. Protect it with two-step sign-in, and choose view or manage where that is enough.
- Both panels need version 0.12.0, and the clocks of the servers must be right to within two minutes.
- Ending a link does not undo what was done with full access before. If you no longer trust the other panel, also check accounts, cron jobs and SSH keys.
- After changing the secret entrance, the address or a self-made certificate of a managed panel, link it again.

## 0.11.1 (2027-01-02)

Closes several ways in which a sub account could reach beyond its own websites and databases. Update soon if you have given accounts to other people.

### Fixed
- **WordPress page**: a website with a broken or unusual `version.php` could make the list wait forever.

### Security
- **WordPress tools**: when an administrator opened the WordPress settings of a sub account's website, its code ran with the rights of the administrators' websites and could read their files. It now runs as the sub account, with the limits of its websites.
- **Databases**: a sub account that knew the name of somebody else's PostgreSQL database could see the names and sizes of its tables. Databases and backups made at the same moment by two accounts can no longer be mixed up either.
- **Website logs**: a website named after another one with `.error` at the end showed that website's error log. Such names are refused, and the logs of a sub account's website are removed together with it, so that the next owner of the name does not see them.
- **Handing over files**: while the owner of a website's files was being changed, a sub account could swap a folder for a link and have the permissions of a folder elsewhere on the server changed.
- **Certificates**: for the website of a sub account, a check through your Cloudflare account is only used when your DNS records already send that name to this server.
- **Wildcard names**: sub accounts can no longer take a name that a `*.` name of somebody else's website already answers for.
- **Sign-in limit**: several sign-ins at the same moment can no longer be used to reset the count of wrong passwords for another account.
- **Activity and jobs** stay with an account when it is renamed or deleted; a new account with the old name does not see them.

### Good to know
- The panel's source now has a guide for security reviews with Claude Code, in `.claude/skills/rspanel-security`.

## 0.11.0 (2027-01-02)

Update the panel from its own pages, choose how each website and the panel itself get their certificate, and keep terminals running in tabs.

### New
- **Updates in the panel**: the panel looks for a new release twice a day, shows it in the top bar and under Alerts, and sends it to your notification channels. Read what changed and press Update. The checksum is verified, the previous version is kept, and it comes back by itself if the new one does not start.
- **Changelog**: Settings shows what changed in every release.
- **Certificates on their own**: a website set to Let's Encrypt gets its certificate without a click, as soon as its domain points at the server. Failed tries are repeated with growing pauses.
- **Terminal tabs**: open several shells side by side, give them names, and see the same ones in every window.
- **Terminals that keep running**: reload the page, close the browser or lose the connection, and the shell with its output is still there. With "Keep running" on it ends only when you close it; with it off, 10 minutes after you leave.
- **Choice of certificate**: Let's Encrypt, self-signed or your own, for each website, for the panel's domain and for the panel's port.

### Fixed
- **Websites with HTTPS** could not be created with the Nginx of Ubuntu and Debian (older than 1.25.1), because it refused the panel's HTTP/2 setting.
- **Own certificates** are no longer replaced when an earlier Let's Encrypt certificate of the same website is renewed.
- **Uploaded certificates** are checked first: a key that does not belong to the certificate, or a certificate that has expired, is refused.
- **Updates that break off half way**, for example because the disk is full, bring the previous version back instead of leaving the panel stopped.

### Security
- **Handing back a website**: when a sub account gives a PHP website to the administrators, or the account is deleted without its data, the website is paused until an administrator starts it, and its FTP passwords stop working. Its code ran without the account's limits before.
- **Restoring databases**: the MySQL client no longer runs as root, and a dump that came from a sub account only reaches the one database it is restored into. PostgreSQL dumps from sub accounts are refused.
- **PostgreSQL**: opening the table list of a database could run code of its owner as the database administrator. New databases of sub accounts also refuse the users of other accounts.
- **Files**: extracting, copying, moving, deleting and saving stay in the chosen folder, even if a website swaps it for a link at the same moment.
- **Signing out** and changing the password now also cut open terminals and live charts off, within a few seconds. Terminals that keep running wait for the same administrator to sign in again; nobody else can open them.
- **Sign-in limit**: signing in to one account no longer resets the count of wrong passwords for others, and programs of sub accounts can no longer pretend to come from another address.
- **Names of the panel**: sub accounts cannot create a website under the host name of the panel or the server.
- **Website backups** from sub accounts are unpacked without root, and one account's backup plan no longer removes copies of another account with the same name.
- The sign-in page no longer tells strangers which version is installed.

### Good to know
- Restarting or updating the panel ends all terminals. Start work that must survive this with `systemd-run` or `tmux`.
- An archive made in the file manager now contains the selected files directly, without the folders above them.
- Looking for updates asks GitHub for the list of releases and sends nothing about your server. It can be turned off under Settings.
- Nothing is installed until you press Update.

## 0.10.2 (2026-12-30)

Two additions to the file manager.

### New
- **Download from Google Drive**: paste the sharing link of a public file and the server downloads it, also large ones. Google Docs, Sheets and Slides arrive as Word, Excel and PowerPoint files.
- **Open terminal here**: a button in Files, and an entry in the menu of each folder, start the terminal in that folder. For administrators only.

### Good to know
- Links to Google Drive folders are not supported.
- The terminal keeps the rights set under Settings, Root access.

## 0.10.1 (2026-12-28)

Works properly on servers where aaPanel's programs were replaced by official packages.

### Fixed
- **System components** finds Nginx, PHP and Pure-FTPd from packages, with the right version, settings file and configuration test. aaPanel builds are still recognised.
- **Services** lists PHP-FPM 8.1 to 8.5 from packages, and Apache.

## 0.10.0 (2026-12-28)

Choose what is installed, send alerts to the services you use, and get certificates behind redirects and proxies.

### New
- **Install from where you need it**: pages that miss Fail2Ban, UFW, mail, rclone, Docker, PHP, a database or acme.sh have a button that opens Software and leads back afterwards. "Choose several" installs a set in one go.
- **Two-step sign-in**: an authenticator app (QR code and key) or codes by email, with 10 recovery codes.
- **Notification channels**: Telegram, Discord, Slack, Lark/Feishu, Microsoft Teams, Google Chat, Mattermost/Rocket.Chat, ntfy, Gotify, Pushover, webhook and email. Channels can also report sign-ins to the panel.
- **Traffic for any period**: today, yesterday, 7 or 30 days, month, year or your own dates. Totals are kept for 400 days.
- **Look after logs**: rotates and compresses website logs, limits the system journal and cleans package caches weekly.

### Improved
- **Certificates**: Let's Encrypt checks are answered before redirects, passwords and proxied programs. "Check" shows what is in the way. With a connected Cloudflare account the check can use DNS. Overdue renewals are tried again.
- **Installer**: offers a list of apps with nothing selected, and installs what the panel itself needs.

### Good to know
- `install.sh --yes` no longer installs Nginx, PHP and MariaDB on its own. Name them: `--apps nginx,php,mariadb`.
- On servers that are updated, the care of logs stays off until you turn it on.
- Webhook and email settings for alerts are taken over as channels.

## 0.9.0 (2026-12-27)

Website protection becomes a WAF module of its own, with settings for each website and protection against unusual traffic.

### New
- **WAF page**: every website with its mode, page requests of the last hour and refused requests. Open a website for its own traffic, rules, bans and activity.
- **Own rules for each website**: rule groups, crawlers, paths and exceptions. Paths can be regular expressions.
- **Bans for too many requests**: an address that asks one website for more pages a minute than you allow is locked out of that website, longer each time. Search engines that prove who they are, trusted addresses and Cloudflare are never banned.
- **Unusual traffic**: the panel learns what is usual for a website. When it gets far more, it can send an alert, check every new browser or close the website for some minutes. "Under attack?" starts this by hand.

### Improved
- **SEO crawlers**: SE Ranking is on the list.

### Good to know
- Settings from 0.8.0 are kept. Bans are off until you turn them on; unusual traffic sends an alert.
- Counting needs an access log of its own in the Nginx configuration of a website. Images, styles and scripts are not counted.
- The browser check stops simple bots, not every bot. Add an exception for webhooks and apps.

## 0.8.0 (2026-12-26)

A web application firewall for your websites.

### New
- **Website protection**: Nginx refuses bad requests before they reach a website. Choose Off, Watch (only log) or Block for each website, including imported ones.
- **What it refuses**: requests for `.env`, `.git`, keys, database dumps, configuration copies and web shells; SQL injection, scripts, `../` paths and Log4Shell in the address; attack tools, AI training crawlers and SEO crawlers. Google and Bing are never on these lists.
- **What you can add**: AI assistants, scripts such as curl, requests without a User-Agent, and your own crawlers, paths and exceptions.
- **Bans for website attackers** with Fail2Ban, under Firewall, Attack protection.
- **Command line**: `rspanel waf block|watch|off` sets every website at once.

### Fixed
- **Long commands** no longer stretch the rows on the Processes page. Cron jobs, activity and Docker images got the same fix.
- **Proxy targets** without `http://`, as the form suggests, were refused by Nginx.
- **Blocking an address** that belongs to Cloudflare, or the server itself, is now refused with an explanation.

### Good to know
- After an upgrade, protection is off until you turn it on. New installations start with Block.
- The contents of forms are not inspected, and a crawler that imitates a normal browser is not recognised. Limits per visitor slow those down.

## 0.7.0 (2026-12-26)

A one-line installer, attack protection and warnings about known vulnerabilities. Upgrading is recommended, because several security problems are fixed.

### New
- **One-line install** for Ubuntu 22.04+ and Debian 12+: web stack, HTTPS, firewall, Fail2Ban and your account. `update` goes back to the old version if the new one does not start.
- **Attack protection**: block addresses that guess passwords for SSH, the panel or WordPress, or that scan for weaknesses. Limit requests per visitor and apply safer kernel settings.
- **Firewall**: port ranges, incoming and outgoing rules, network interfaces, logging, and blocking many addresses at once. Warns about Docker ports that bypass the firewall, and will not lock you out.
- **Vulnerability warnings** for software on your server, checked twice a day.
- **Cloudflare**: create missing DNS records, subdomains included, when you add a website.
- **Websites**: requests in the last 24 hours with a small chart, and a button that opens the site's folder.
- **Files**: download from a URL, with progress.

### Fixed
- **New certificates** could not be issued with acme.sh 3.1.9 or newer. This affects 0.6.0.
- **Menus and dialogs** on phones no longer jump while opening, and follow the light or dark theme.

### Security
- Deleting a symbolic link could delete the folder it pointed to.
- Crafted file and archive names could pass options to `tar`; crafted database names could do the same to database tools.
- A two-step sign-in code could be used more than once.
- Changing a password did not sign out other sessions.
- SQLite was updated for CVE-2026-119375.

### Good to know
- Attack protection is off after an upgrade until you turn it on. Back up `/var/lib/rspanel` before upgrading.
- Vulnerability checks do not cover the kernel, containers or software you installed by hand.
- Vulnerability data comes from [OSV.dev](https://osv.dev), [NVD](https://nvd.nist.gov) and the [CISA KEV catalog](https://www.cisa.gov/known-exploited-vulnerabilities-catalog). This product uses the NVD API but is not endorsed or certified by the NVD.
- Cloudflare records were tested against a stand-in, not a real account. The installer was not tested on servers with aaPanel, on Ubuntu 22.04, or with its Docker option.

## 0.6.0 (2026-12-26)

Sub accounts, Google Drive backups, passkeys and sign-in protection. Contains everything planned for 0.5.0, which was not released.

### New
- **Sub accounts**: let someone manage only their own websites, files, databases, FTP logins, containers and backups. Choose from 17 permissions, set limits, and give the account its own port and domain.
- **Ownership**: hand websites, databases, Compose apps, containers and FTP logins to an account, and take them back.
- **Private accounts**: choose when you create an account whether administrators can see into it. This cannot be changed later.
- **Google Drive backups**: connect your own Google app, back up as often as 24 times a day, name folders from a template, and keep or delete the local copy.
- **Passkeys**: sign in with a fingerprint, face or device PIN. Needs a domain with HTTPS.
- **Sign-in protection**: configurable limits, a list of blocked addresses, and an optional captcha (built in, Google reCAPTCHA or hCaptcha).
- **Panel domain**, **visitor pages** (errors, maintenance, suspended, new site, unknown domain), and a choice between **limited and full root access**.

### Fixed
- **Bottom menu** no longer jumps on phones, and menus open smoothly.
- **PostgreSQL commands** failed, because `rspanel.service` set `User=root` together with `NoNewPrivileges`.
- **New PHP sites** serve `index.php` before `index.html`.

### Security
- New MySQL users no longer get rights on databases whose names differ only where yours has an underscore.

### Good to know
- This release has source code only.
- Privacy applies inside the panel. Anyone with root on the server can still read an account's data.
- Sub accounts have no disk quota, and cannot edit Compose files, open a terminal, add cron jobs or install WordPress.
- Google Drive was tested against a stand-in, not a real Google account. Passkeys were tested with a virtual authenticator, and account domains without a real certificate.

## 0.4.0 (2026-12-26)

A software manager, one-step WordPress sites, Node.js versions and a quick notification list.

### New
- **Software**: install Nginx, Apache, PHP, MariaDB, MySQL, PostgreSQL, Redis and Docker, mostly from each vendor's own signed repository. Move to a newer or older version, hold a version, or change common settings in a form.
- **Safer changes**: configuration changes are tested and rolled back when the service rejects them. Databases are dumped before their version changes.
- **WordPress**: create a site with its database, administrator and certificate in one step, and move WordPress up or down a version.
- **Node.js**: install and choose versions per login account through nvm.
- **Notifications**: the bell opens a quick list. Mark alerts as read there, or open the details on the Alerts page.

### Security
- The panel restricts its database files to their owner (mode 600) and the backups folder to mode 700 at startup.

### Good to know
- This release has source code only.
- Installing MySQL was not tested end to end, and MySQL has no arm64 packages in its repository.
- Full software installs were tested on Ubuntu. On Debian, only the repositories and keys were checked.
