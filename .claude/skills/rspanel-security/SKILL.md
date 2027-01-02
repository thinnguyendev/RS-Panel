---
name: rspanel-security
description: Security review of RS Panel, the whole code base or the pending change. Use when asked to look for security holes in the panel, before a release, or after changing accounts, files, websites, databases, certificates, WordPress, backups, jobs, sign-in, the installer or the updater.
---

# Security review of RS Panel

The panel runs as root and lets strangers (sub accounts) use a part of the server. Most real holes
so far were not missing checks but **one thing with two names** or **root doing something in a
folder that somebody else controls**. Look for those first.

## Who may attack

| Who | Has | Must not get |
|---|---|---|
| Visitor | the sign-in page, hosted websites | a session, the entrance path, the version |
| Sub account | `/api/my`, files of its websites, PHP as `rsp<id>`, FTP, its databases and containers | anything of other accounts or administrators, `www-data`, root |
| Hosted website | runs code as `www-data` or `rsp<id>` | the panel's API, its data folder, other websites |
| Administrator | everything except private accounts | the data of private accounts. Otherwise root by design: not a finding |

An administrator opening a page is a normal event. Code or files of a sub account that act at that
moment are a real attack.

## How requests are checked

1. `src/main.rs`: routes for administrators under `/api`, for sub accounts under `/api/my`.
2. `accounts_api::gate`: session, suspended, `access::needs` (permission for a route, closed when not
   listed), limits, then `access::check_path`.
3. `access::resource`: which resource a path names; `access::require` compares the owner.
4. The model function checks again, because jobs and schedules do not pass the gate.

## Rules that must hold

**Owners**
- A new `/api/my` route has an entry in `access::needs`, and every name or number in its path is
  checked by `access::resource` or in the handler. An unknown kind is refused.
- The same word decides the owner check and the action. No `else` that treats every other value as
  the second choice (`/db/pg/x` was handled as PostgreSQL, but looked up as nothing).
- Names, numbers and files in the **body** of a request are checked too, not only the path.
- Lists go through `access::scope`, rows of users through `user_scope`.
- Look and take is one step, under a lock. Two accounts asking at once get one owner.
- After deletion nothing readable stays under the name: logs, backups, jobs, caches, Linux user.

**Names that become something else**
- For every file built from a name (`{name}.log`, `{name}.error.log`, `{name}.conf`, `{name}-{time}`):
  can another valid name give the same file?
- Domains: exact names, aliases, `*.` names, the panel's own names, domains of accounts.

**Folders of accounts**
- Root does not run `chown -R`, `chmod -R`, `find -exec`, `tar`, `cp` or `rm -r` by path in a folder that
  an account can write to. Use `files::Held` and `files::give`, or drop to the account
  (`isolate`, `setpriv`).
- Releases are built with musl, where `OpenOptions` drops `O_PATH`. Open such handles with `Held`, and test
  file code with `cargo test --target "$(uname -m)-unknown-linux-musl"`.
- Reading there: `files::read_text` or `files::open_read`. A pipe waits forever, a link leads elsewhere.

**Code of accounts**
- PHP, WP-CLI, database dumps, Compose files and archives of an account run as that account or as
  nobody, never as root or the web user, also when an administrator starts it.
- `psql` and `mysql` clients run commands written in a dump. As a superuser set `search_path = pg_catalog`.

**Secrets and rights of the administrators**
- The Cloudflare token, notification channels, Google Drive and MySQL's root password are never used
  for a sub account unless something outside its control says so (`cloudflare::leads_here`).
- Secrets go through the environment or standard input, not through arguments; files are 0600.

**Shell, SQL, configuration**
- Shell values go through `jobs::sq`; names that may start with `-` come after `--`.
- SQL names go through `valid_db_name` or `quote_ident`, text through `sql_str`.
- Values in Nginx, PHP-FPM, Caddy and cron files pass a check for line ends, `;`, `{`, `}`, quotes.

**Sign-in**
- Every guess (password, code, passkey, confirmation) is counted before it is checked.
- What outlives a session (an administrator, a password, a passkey, a second step, a link code) asks for the
  password with `confirm`. A new way to get such a thing must not become a way around the others.
- A session ends everywhere: sockets and terminals check it again.

**Linked panels** (`model/link.rs`)
- A linked panel may be hostile, in both directions. What it sends is text with a limit, its address is never
  taken from an answer, and it reaches only the calls in `link::serve`, each with a level in `link::allows`.
- Check order: link, signature, time, one-time number, address, administrator, level.
- Keys and full addresses (secret entrance) do not appear in answers of the API, alerts or the activity log.

**Coming in from outside**
- Downloads from addresses refuse private addresses, also after a redirect.
- Installer and updater check the checksum, and never take a version string into a command unchecked.

## Steps

1. Decide the scope: `git diff main...HEAD` for a change, otherwise every file below `src/`,
   `install.sh`, `deploy/` and raw HTML in `ui/`.
2. List the entry points that changed. For each: who can call it, which values it takes, where they end.
3. Go through the rules above. Useful searches:
   ```
   grep -rnE 'chown|chmod|"-R"|remove_dir_all|read_to_string|canonicalize' src
   grep -rnE 'sh", |"-c"|jobs::start|cmd::outside|run_input' src
   grep -rnE 'if engine ==|else \{ *// *(pg|postgres)' src
   grep -rnE 'zone_for|load_token|web_user' src
   grep -rn 'dangerouslySetInnerHTML' ui/src
   ```
4. Prove each suspicion in a **throw-away container**, never on a live server. Two sub accounts and one
   administrator are enough. Write down request and answer.
5. Fix the cause in the model, not only in the gate. Add a unit test that fails without the fix.
6. Repeat every proof, then check that normal use still works: a website of an administrator and of a
   sub account, handing over and back, backup and restore, WordPress settings and update.
7. `cargo test`; add a "Security" part to `CHANGELOG.md` that says what was possible and for whom,
   without instructions.

## Reporting

For each finding: file and line, severity, who can do it, what they get, how it was proven, the fix.

- **High**: another account's data, code as another user or root, sign-in without a password.
- **Medium**: the same, but it needs luck, timing or an administrator's click with small effect.
- **Low**: names or sizes leak, or a second lock is missing.

Leave out: what administrators can do anyway, denial of service by load, outdated packages (the
panel's CVE page covers them), and guesses without a path. Say plainly what was not tested.

Never print real entrance paths, passwords, tokens or customer data.
