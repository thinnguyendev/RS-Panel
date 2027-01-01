#!/usr/bin/env bash
# RS Panel installer for Ubuntu 22.04+ and Debian 12+ (x86_64 and arm64).
#
#   curl -fsSL https://raw.githubusercontent.com/thinnguyendev/RS-Panel/main/install.sh | sudo bash
#
# It asks a few questions, then downloads the release from GitHub, checks its
# SHA-256, installs what the panel needs and the apps you choose, sets up HTTPS,
# the firewall and Fail2Ban, and creates your account. Run "install.sh --help" for unattended use, "update" and
# "uninstall".
#
# Everything is inside functions and starts on the last line, so a download that
# breaks off half way runs nothing.
set -Eeuo pipefail

REPO="${RSPANEL_REPO:-thinnguyendev/RS-Panel}"
BIN=/usr/local/bin/rspanel
WEB=/opt/rspanel/web
CONF=/etc/rspanel/rspanel.toml
DATA=/var/lib/rspanel
UNIT=/etc/systemd/system/rspanel.service
NGX=$DATA/nginx
LOG=/var/log/rspanel-install.log

# Answers; every one can be given on the command line.
ACTION=install VERSION="" ARCHIVE="" YES=0 PURGE=0
DOMAIN="" EMAIL="" PORT="" ENTRANCE="" ADMIN="" PASSWORD="${RSPANEL_PASSWORD:-}" TIMEZONE=""
APPS="" WITH_NGINX="" WITH_APACHE="" WITH_PHP="" WITH_DB="" WITH_MYSQL="" WITH_POSTGRESQL="" WITH_REDIS="" WITH_DOCKER="" WITH_FIREWALL="" WITH_FAIL2BAN="" WITH_SWAP=""
AAPANEL=0 TMP="" WARNINGS=() HALFWAY=""

if [ -t 1 ]; then B=$'\e[1m' G=$'\e[32m' Y=$'\e[33m' R=$'\e[31m' N=$'\e[0m'; else B="" G="" Y="" R="" N=""; fi
step() { printf '\n%s==> %s%s\n' "$B" "$*" "$N"; }
info() { printf '    %s\n' "$*"; }
warn() { printf '%s    ! %s%s\n' "$Y" "$*" "$N"; WARNINGS+=("$*"); }
die()  { printf '\n%sError: %s%s\n' "$R" "$*" "$N" >&2; if [ -n "$HALFWAY" ]; then back; fi; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }
random() { od -An -N64 -tx1 /dev/urandom | tr -d ' \n' | cut -c1-"$1"; }

usage() {
  cat <<'HELP'
Usage: install.sh [install|update|uninstall] [options]

  install              Install RS Panel (default). On a server that already has it, update.
  update               Replace the program with the newest release; settings stay.
                       Goes back to the previous version if the new one does not start.
  uninstall            Remove the panel. Websites, databases and settings stay.
      --purge          Also remove settings, backups and certificates of the panel.

Options for install:
  -y, --yes            Ask nothing: take the options below and the defaults
      --version X.Y.Z  Install this release instead of the newest
      --archive FILE   Use a downloaded release file instead of GitHub
      --domain NAME    Address of the panel, with a Let's Encrypt certificate.
                       Without one it uses the IP address and its own certificate.
      --email ADDRESS  Contact for Let's Encrypt
      --port N         HTTPS port of the panel (default: a free one)
      --entrance PATH  Secret path of the panel (default: random)
      --admin NAME     Name of the first administrator (default: admin)
      --password PASS  Its password, better given as RSPANEL_PASSWORD (default: random)
      --timezone ZONE  Time zone of the server, for example Asia/Ho_Chi_Minh

  Apps. None is installed unless you choose it; all of them can be added later
  in the panel under Software:
      --apps LIST      For example nginx,php,mariadb. Known: nginx apache php
                       mariadb mysql postgresql redis docker, or "none"
      --nginx --apache --php --database (MariaDB) --mysql --postgresql --redis
      --docker         The same, one by one. --domain needs and includes Nginx.

  Protection; each also exists as --no-...:
      --firewall       UFW, open for SSH, websites and the panel  (default: yes)
      --fail2ban       Bans addresses that guess passwords        (default: yes)
      --swap           A swap file on servers with little memory  (default: if needed)
HELP
}

parse() {
  while [ $# -gt 0 ]; do
    case $1 in
      install|update|uninstall) ACTION=$1 ;;
      -h|--help) usage; exit 0 ;;
      -y|--yes) YES=1 ;;
      --purge) PURGE=1 ;;
      --version|--archive|--domain|--email|--port|--entrance|--admin|--password|--timezone|--apps)
        [ $# -ge 2 ] || die "$1 needs a value"
        local k=${1#--}; printf -v "${k^^}" '%s' "$2"; shift ;;
      --nginx|--apache|--php|--mysql|--postgresql|--redis|--docker|--firewall|--fail2ban|--swap) local k=${1#--}; printf -v "WITH_${k^^}" 1 ;;
      --no-nginx|--no-apache|--no-php|--no-mysql|--no-postgresql|--no-redis|--no-docker|--no-firewall|--no-fail2ban|--no-swap) local k=${1#--no-}; printf -v "WITH_${k^^}" 0 ;;
      --database) WITH_DB=1 ;;
      --no-database) WITH_DB=0 ;;
      *) die "unknown option: $1 (see --help)" ;;
    esac
    shift
  done
  VERSION=${VERSION#v}
  [ -z "$VERSION" ] || [[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "--version looks like 0.7.0"
}

# ---------------------------------------------------------------- questions

# The script itself may arrive on standard input, so answers come from the terminal.
ask() { # VARIABLE QUESTION DEFAULT
  [ -z "${!1}" ] || return 0
  local a=""
  if [ $YES = 0 ]; then read -rp "    $2${3:+ [$3]}: " a </dev/tty || true; fi
  printf -v "$1" '%s' "${a:-$3}"
}
yesno() { # VARIABLE QUESTION DEFAULT(1|0)
  [ -z "${!1}" ] || return 0
  local a="" hint="Y/n"; [ "$3" = 1 ] || hint="y/N"
  if [ $YES = 0 ]; then read -rp "    $2 [$hint]: " a </dev/tty || true; fi
  case ${a,,} in y|yes) printf -v "$1" 1 ;; n|no) printf -v "$1" 0 ;; *) printf -v "$1" '%s' "$3" ;; esac
}

# Marks every app of a list, given as names or as numbers of the menu.
CATALOGUE=(nginx apache php mariadb mysql postgresql redis docker)
choose() {
  local a; for a in ${1//,/ }; do
    a=${a,,}
    if [[ $a =~ ^[1-8]$ ]]; then a=${CATALOGUE[$((a - 1))]}; fi
    case $a in
      none) ;;
      nginx|apache|php|mysql|postgresql|redis|docker) printf -v "WITH_${a^^}" 1 ;;
      mariadb|database) WITH_DB=1 ;;
      *) return 1 ;;
    esac
  done
}
apps() {
  [ -z "$APPS" ] || choose "$APPS" || die "unknown app in --apps $APPS (see --help)"
  # Asked only when no app was named on the command line.
  [ $YES = 0 ] && [ -z "$APPS$WITH_NGINX$WITH_APACHE$WITH_PHP$WITH_DB$WITH_MYSQL$WITH_POSTGRESQL$WITH_REDIS$WITH_DOCKER" ] || return 0
  cat <<'MENU'
    Apps to install now. The panel works without any of them, and each can be
    added later under Software.
      1  Nginx         websites and HTTPS (needed for the Websites page)
      2  Apache        another web server
      3  PHP           PHP-FPM with common extensions
      4  MariaDB       database
      5  MySQL         database (instead of MariaDB)
      6  PostgreSQL    database
      7  Redis         cache
      8  Docker        containers, from docker.com
MENU
  local a=""
  while :; do
    read -rp "    Numbers, for example 1 3 4 (Enter = none): " a </dev/tty || true
    choose "$a" && break
    warn "Please use the numbers 1 to 8"
  done
}

valid_domain() { [[ $1 =~ ^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z][a-z0-9-]{1,62}$ ]]; }
port_used() { ss -Hltn "sport = :$1" 2>/dev/null | grep -q .; }
port_owner() { ss -Hltnp "sport = :$1" 2>/dev/null | sed -n 's/.*users:(("\([^"]*\)".*/\1/p' | head -1; }
# sshd needs its folder even to print its settings, and on Ubuntu 24.04 systemd
# listens in its place.
ssh_ports() {
  mkdir -p /run/sshd
  { (sshd -T 2>/dev/null || true) | awk '$1=="port"{print $2}'
    if systemctl is-active -q ssh.socket; then systemctl show ssh.socket -p Listen | sed -n 's/^Listen=.*:\([0-9]*\) .*/\1/p'; fi
  } | sort -un
}
free_port() { local p; for _ in $(seq 50); do p=$((20000 + $(od -An -N2 -tu2 /dev/urandom) % 20000)); port_used "$p" || { echo "$p"; return; }; done; die "no free port found"; }

questions() {
  step "What should this server do? Press Enter to accept a suggestion."
  if [ $AAPANEL = 1 ]; then
    info "aaPanel is installed: its Nginx, PHP and databases are used as they are."
    WITH_NGINX=1 WITH_APACHE=0 WITH_PHP=0 WITH_DB=0 WITH_MYSQL=0
    [ -z "$APPS" ] || choose "$APPS" || die "unknown app in --apps $APPS (see --help)"
    WITH_APACHE=0 WITH_PHP=0 WITH_DB=0 WITH_MYSQL=0
  else
    apps
    # The panel's own domain is served by Nginx.
    if [ -n "$DOMAIN" ] && [ -z "$WITH_NGINX" ]; then WITH_NGINX=1; info "Nginx is included, because the domain of the panel needs it."; fi
    local o; o=$(port_owner 80); [ -n "$o" ] || o=$(port_owner 443)
    if [ -n "$o" ] && [ "$o" != nginx ]; then
      warn "Ports 80 or 443 are used by $o, so Nginx is not installed. The panel answers on its own port."
      WITH_NGINX=0
    fi
    if have mariadbd || have mysqld; then
      [ "$WITH_DB$WITH_MYSQL" = "" ] || info "A database server is already installed."
      WITH_DB=0 WITH_MYSQL=0
    fi
    [ "$WITH_DB$WITH_MYSQL" != 11 ] || die "MariaDB and MySQL cannot run together; choose one"
    if [ "$WITH_MYSQL" = 1 ] && [ "$OS_ID" != ubuntu ]; then
      warn "Debian has no MySQL of its own. Install it in the panel under Software, or use MariaDB."
      WITH_MYSQL=0
    fi
  fi
  if have docker; then [ "$WITH_DOCKER" != 1 ] || info "Docker is already installed."; WITH_DOCKER=0; fi
  local w; for w in NGINX APACHE PHP DB MYSQL POSTGRESQL REDIS DOCKER; do w="WITH_$w"; [ -n "${!w}" ] || printf -v "$w" 0; done
  yesno WITH_FIREWALL "Turn on the firewall (SSH, websites and the panel stay open)?" 1
  yesno WITH_FAIL2BAN "Ban addresses that keep guessing passwords (Fail2Ban)?" 1

  if [ "$WITH_NGINX" = 1 ] && [ $AAPANEL = 0 ]; then
    [ -n "$DOMAIN" ] || info "With a domain that points here, browsers trust the panel. Leave it empty to use the IP address."
    ask DOMAIN "Domain for the panel" ""
    DOMAIN=${DOMAIN,,}
    [ -z "$DOMAIN" ] || valid_domain "$DOMAIN" || die "$DOMAIN is not a full domain name"
    [ -z "$DOMAIN" ] || ask EMAIL "Email for Let's Encrypt (optional)" ""
  elif [ -n "$DOMAIN" ]; then
    warn "A domain needs the Nginx of this installer; set it later under Settings."
    DOMAIN=""
  fi
  ask PORT "HTTPS port of the panel" "$(free_port)"
  [[ $PORT =~ ^[0-9]{2,5}$ ]] && [ "$PORT" -le 65535 ] && [ "$PORT" != 80 ] && [ "$PORT" != 443 ] || die "choose a port up to 65535, other than 80 and 443"
  ! port_used "$PORT" || die "port $PORT is already in use"
  ask ADMIN "Name of the administrator" admin
  [[ $ADMIN =~ ^[A-Za-z0-9._-]{2,32}$ ]] || die "the name may have 2 to 32 letters, digits, dots and dashes"
  if [ -z "$PASSWORD" ] && [ $YES = 0 ]; then
    read -rsp "    Password, at least 10 characters (empty = make one): " PASSWORD </dev/tty || true; echo
  fi
  if [ -z "$PASSWORD" ]; then PASSWORD=$(random 20); SHOW_PASSWORD=1; fi
  [ ${#PASSWORD} -ge 10 ] || die "the password needs at least 10 characters"
  [ -n "$ENTRANCE" ] || ENTRANCE=$(random 16)
  ENTRANCE=${ENTRANCE#/}
  [[ $ENTRANCE =~ ^[A-Za-z0-9_-]{6,64}$ ]] || die "the secret path may have 6 to 64 letters, digits, - and _"
  [ -z "$EMAIL" ] || [[ $EMAIL =~ ^[^[:space:]\"\'\\]+@[^[:space:]\"\'\\]+$ ]] || die "invalid email address"
  [ -z "$TIMEZONE" ] || [ -f "/usr/share/zoneinfo/$TIMEZONE" ] || die "unknown time zone: $TIMEZONE"
}

# ---------------------------------------------------------------- checks

checks() {
  [ "$(id -u)" = 0 ] || die "run this as root, for example with sudo"
  [ -d /run/systemd/system ] || die "systemd is needed"
  [ -r /etc/os-release ] || die "unknown system"
  # In a subshell: the file sets VERSION, which is an option here.
  local ID VERSION_ID VERSION_CODENAME PRETTY_NAME
  eval "$(. /etc/os-release; for v in ID VERSION_ID VERSION_CODENAME PRETTY_NAME; do printf "%s=%q\n" $v "${!v:-}"; done)"
  case $ID in
    ubuntu) dpkg --compare-versions "$VERSION_ID" ge 22.04 || die "Ubuntu 22.04 or newer is needed" ;;
    debian) [ -n "${VERSION_ID:-}" ] && [ "$VERSION_ID" -ge 12 ] || die "Debian 12 or newer is needed" ;;
    *) die "Ubuntu or Debian is needed, this is ${PRETTY_NAME:-$ID}" ;;
  esac
  OS_ID=$ID OS_CODENAME=${VERSION_CODENAME:-}
  case $(uname -m) in x86_64) ARCH=x86_64 ;; aarch64|arm64) ARCH=aarch64 ;; *) die "no release for $(uname -m)" ;; esac
  [ "$(df -Pk /usr | awk 'NR==2{print $4}')" -gt 1500000 ] || die "at least 1.5 GB of free disk space is needed"
  if [ -x /www/server/nginx/sbin/nginx ] && [ -d /www/server/panel ]; then AAPANEL=1; fi
}

export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a
apt_get() { apt-get -o DPkg::Lock::Timeout=300 -o Dpkg::Options::=--force-confold "$@" >>"$LOG" 2>&1 || { tail -n 15 "$LOG" >&2; die "apt-get $1 failed; the whole output is in $LOG"; }; }
fetch() { curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --connect-timeout 20 "$@"; }

# ---------------------------------------------------------------- release

# Leaves the unpacked, verified release in $TMP/rspanel.
get_release() {
  step "Getting RS Panel"
  local name
  if [ -n "$ARCHIVE" ]; then
    [ -f "$ARCHIVE" ] || die "no such file: $ARCHIVE"
    info "Using $ARCHIVE"
    cp "$ARCHIVE" "$TMP/release.tar.gz"
  else
    if [ -z "$VERSION" ]; then
      # "latest" forwards to the page of the newest release.
      VERSION=$(fetch -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest" | sed -n 's|.*/tag/v\([0-9.]*\)$|\1|p')
      [ -n "$VERSION" ] || die "GitHub did not say which release is the newest; try --version"
    fi
    name="rspanel-$VERSION-linux-$ARCH.tar.gz"
    info "Version $VERSION for $ARCH"
    fetch -o "$TMP/release.tar.gz" "https://github.com/$REPO/releases/download/v$VERSION/$name" || die "release $VERSION has no file $name"
    fetch -o "$TMP/SHA256SUMS" "https://github.com/$REPO/releases/download/v$VERSION/SHA256SUMS" || die "the checksums of release $VERSION could not be downloaded"
    local want got
    want=$(awk -v n="$name" '$2 == n || $2 == "*" n { print $1 }' "$TMP/SHA256SUMS")
    got=$(sha256sum "$TMP/release.tar.gz" | cut -d' ' -f1)
    [ -n "$want" ] && [ "$want" = "$got" ] || die "the checksum of the download is wrong; nothing was installed"
    info "Checksum is correct"
  fi
  mkdir "$TMP/rspanel"
  tar --no-same-owner -xzf "$TMP/release.tar.gz" -C "$TMP/rspanel" --strip-components=1 || die "the release file is damaged"
  [ -x "$TMP/rspanel/rspanel" ] && [ -f "$TMP/rspanel/web/index.html" ] && [ -f "$TMP/rspanel/rspanel.service" ] || die "this is not a release of RS Panel"
  NEW=$("$TMP/rspanel/rspanel" version) || die "this release does not run on this server"
  info "$NEW"
}
put_release() {
  install -Dm755 "$TMP/rspanel/rspanel" "$BIN.new" && mv -f "$BIN.new" "$BIN"
  # Web files carry a hash in their name, so those of older versions would pile up.
  mkdir -p "$WEB"; rm -rf "$WEB/assets"
  cp -R "$TMP/rspanel/web/." "$WEB/"; chmod -R a+rX /opt/rspanel
  install -Dm644 "$TMP/rspanel/rspanel.service" "$UNIT"
  systemctl daemon-reload
}

setting() { sed -n "s/^$1 *= *\"\(.*\)\".*/\1/p" "$CONF" | head -1; }
answers() { # wait for the panel itself, without Nginx
  local bind path scheme=http code
  bind=$(setting bind); path=$(setting entrance); path=${path#/}
  grep -q '^tls *=' "$CONF" && scheme=https
  bind=${bind/0.0.0.0/127.0.0.1}
  for _ in $(seq 40); do
    code=$(curl -ks --noproxy '*' -o /dev/null -w '%{http_code}' --max-time 3 "$scheme://$bind/${path:+$path/}api/auth/status" || true)
    [ "$code" = 200 ] && return 0
    sleep 0.5
  done
  return 1
}

# ---------------------------------------------------------------- install

swap() {
  local mem have_swap; mem=$(awk '/MemTotal/{print int($2/1024)}' /proc/meminfo); have_swap=$(awk 'NR>1' /proc/swaps | wc -l)
  [ "$have_swap" = 0 ] && [ ! -e /swapfile ] || return 0
  [ -n "$WITH_SWAP" ] || { if [ "$mem" -lt 2000 ]; then WITH_SWAP=1; else WITH_SWAP=0; fi; }
  [ "$WITH_SWAP" = 1 ] || return 0
  [ "$(df -Pk / | awk 'NR==2{print $4}')" -gt 5000000 ] || { warn "Not enough disk space for a swap file"; return 0; }
  step "Adding 2 GB of swap (this server has $mem MB of memory)"
  if fallocate -l 2G /swapfile 2>>"$LOG" && chmod 600 /swapfile && mkswap /swapfile >>"$LOG" 2>&1 && swapon /swapfile 2>>"$LOG"; then
    grep -q '^/swapfile ' /etc/fstab || echo '/swapfile none swap sw 0 0' >> /etc/fstab
  else
    rm -f /swapfile; warn "This server does not allow a swap file"
  fi
}

packages() {
  step "Installing packages (this can take a few minutes)"
  apt_get update
  local p=(curl ca-certificates openssl tar gzip unzip zip cron logrotate gnupg git iproute2 dnsutils)
  [ "$WITH_NGINX" = 1 ] && [ $AAPANEL = 0 ] && p+=(nginx)
  if [ "$WITH_PHP" = 1 ]; then
    p+=(php-fpm php-cli)
    local e; for e in mysql curl gd mbstring xml zip intl bcmath soap sqlite3; do p+=("php-$e"); done
  fi
  [ "$WITH_DB" = 1 ] && p+=(mariadb-server mariadb-client)
  [ "$WITH_MYSQL" = 1 ] && p+=(mysql-server)
  [ "$WITH_POSTGRESQL" = 1 ] && p+=(postgresql)
  [ "$WITH_REDIS" = 1 ] && p+=(redis-server)
  [ "$WITH_FIREWALL" = 1 ] && p+=(ufw)
  [ "$WITH_FAIL2BAN" = 1 ] && p+=(fail2ban python3-systemd)
  info "${p[*]}"
  apt_get install -y --no-install-recommends "${p[@]}"
  apache_server
  # Without a classic log file the distribution's own SSH jail stops Fail2Ban.
  if [ "$WITH_FAIL2BAN" = 1 ] && [ ! -e /var/log/auth.log ]; then
    printf '[sshd]\nbackend = systemd\n' > /etc/fail2ban/jail.d/rspanel-systemd.local
  fi
  # Minimal images do not start what they install.
  systemctl enable --now cron >>"$LOG" 2>&1 || true
  if [ "$WITH_DB" = 1 ] || [ -f /lib/systemd/system/mariadb.service ]; then systemctl enable --now mariadb >>"$LOG" 2>&1 || warn "MariaDB does not start; see journalctl -u mariadb"; fi
  [ -z "$TIMEZONE" ] || timedatectl set-timezone "$TIMEZONE"
}

# Apache takes port 80 only when Nginx does not.
apache_server() {
  [ "$WITH_APACHE" = 1 ] || return 0
  local n=80 o
  if ! have apache2; then
    if [ "$WITH_NGINX" = 1 ]; then for n in 8081 8082 8083 8090 8091; do port_used $n || break; done; fi
    apt_get install -y --no-install-recommends apache2
  fi
  o=$(port_owner 80)
  if [ "$n" != 80 ]; then
    sed -i "s/^Listen 80\$/Listen $n/" /etc/apache2/ports.conf
    sed -i "s/<VirtualHost \*:80>/<VirtualHost *:$n>/" /etc/apache2/sites-available/000-default.conf
    info "Apache listens on port $n, because Nginx has port 80"
  elif [ -n "$o" ] && [ "$o" != apache2 ]; then
    warn "Port 80 is used by $o, so Apache does not answer yet; change its port under Software"
  fi
  systemctl enable apache2 >>"$LOG" 2>&1 || true
  systemctl restart apache2 >>"$LOG" 2>&1 || warn "Apache does not start; see journalctl -u apache2"
}

docker_engine() {
  [ "$WITH_DOCKER" = 1 ] || return 0
  step "Installing Docker from docker.com"
  install -d -m 755 /etc/apt/keyrings
  fetch -o /etc/apt/keyrings/docker.asc "https://download.docker.com/linux/$OS_ID/gpg"
  chmod 644 /etc/apt/keyrings/docker.asc
  printf 'Types: deb\nURIs: https://download.docker.com/linux/%s\nSuites: %s\nComponents: stable\nSigned-By: /etc/apt/keyrings/docker.asc\n' "$OS_ID" "$OS_CODENAME" > /etc/apt/sources.list.d/docker.sources
  apt_get update
  apt_get install -y docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
}

php_pool() {
  [ "$WITH_PHP" = 1 ] || return 0
  local v code; v=$(php -r 'echo PHP_MAJOR_VERSION.".".PHP_MINOR_VERSION;'); code=${v/./}
  [ -d "/etc/php/$v/fpm/pool.d" ] || { warn "PHP-FPM $v was not found"; return 0; }
  printf '; Pool for websites managed by RS Panel.\n[rspanel]\nuser = www-data\ngroup = www-data\nlisten = /run/php/rspanel-%s.sock\nlisten.owner = www-data\nlisten.group = www-data\nlisten.mode = 0660\npm = ondemand\npm.max_children = 20\npm.process_idle_timeout = 60s\npm.max_requests = 500\n' "$code" > "/etc/php/$v/fpm/pool.d/rspanel.conf"
  systemctl enable "php$v-fpm" >>"$LOG" 2>&1; systemctl restart "php$v-fpm"
  info "PHP $v is ready for websites"
}

panel_vhost() { # writes the address of the panel for $NAME
  cat > "$NGX/panel.conf" <<VHOST
# Written by the RS Panel installer: HTTPS address of the panel.
server {
    listen $PORT ssl default_server;
    listen [::]:$PORT ssl default_server;
    server_name ${DOMAIN:-_};
    ssl_certificate $NGX/panel-cert/fullchain.pem;
    ssl_certificate_key $NGX/panel-cert/privkey.pem;
    ssl_protocols TLSv1.2 TLSv1.3;
    server_tokens off;
    access_log off;
    location = /$ENTRANCE { return 308 /$ENTRANCE/; }
    location ^~ /$ENTRANCE/ {
        proxy_pass http://127.0.0.1:$INNER;
        proxy_http_version 1.1;
        proxy_set_header Host \$http_host;
        proxy_set_header X-Forwarded-For \$remote_addr;
        proxy_set_header X-Forwarded-Proto https;
        proxy_set_header Upgrade \$http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 3600s;
        proxy_send_timeout 3600s;
        proxy_request_buffering off;
        proxy_buffering off;
        client_max_body_size 0;
    }
    location / { return 404; }
}
VHOST
  if [ -n "$DOMAIN" ]; then cat >> "$NGX/panel.conf" <<VHOST
server {
    listen 80;
    listen [::]:80;
    server_name $DOMAIN;
    access_log off;
    # Certificate checks
    location ^~ /.well-known/acme-challenge/ { root $DATA/acme; default_type text/plain; }
    location / { return 404; }
}
VHOST
  fi
  [ -e /proc/net/if_inet6 ] || sed -i '/listen \[::\]/d' "$NGX/panel.conf"
}

configure() {
  step "Writing the configuration"
  INNER=8080; while port_used $INNER; do INNER=$((INNER + 1)); done
  mkdir -p /etc/rspanel /srv/apps "$DATA"
  local bind="127.0.0.1:$INNER" host="${DOMAIN:-$IP}"
  [[ $host == *:* ]] && host="[$host]"
  if [ "$WITH_NGINX" = 1 ]; then
    mkdir -p "$NGX/sites" "$NGX/certs" "$NGX/panel-cert"
    self_signed "$NGX/panel-cert"
  else
    bind="0.0.0.0:$PORT"
    mkdir -p "$DATA/panel-cert"; self_signed "$DATA/panel-cert"
  fi
  umask 077
  {
    echo "# Written by the RS Panel installer. Every option: config.example.toml in the repository."
    echo "bind = \"$bind\""
    [ "$WITH_NGINX" = 1 ] || echo "tls = { cert = \"$DATA/panel-cert/fullchain.pem\", key = \"$DATA/panel-cert/privkey.pem\" }"
    echo "data_dir = \"$DATA\""
    echo "web_dir = \"$WEB\""
    if [ $AAPANEL = 1 ]; then echo 'files_root = "/www/wwwroot"'; else echo 'files_root = "/srv"'; fi
    echo 'apps_dir = "/srv/apps"'
    echo 'caddy_manage = false'
    echo "# Nginx on this server passes the visitor's address on."
    echo "trust_proxy = $([ "$WITH_NGINX" = 1 ] && echo true || echo false)"
    echo "entrance = \"/$ENTRANCE\""
    echo "panel_url = \"https://$host:$PORT\""
    [ "$WITH_NGINX" = 1 ] && echo "panel_vhost = \"$NGX/panel.conf\""
    [ -z "$EMAIL" ] || echo "acme_email = \"$EMAIL\""
    if [ $AAPANEL = 1 ]; then
      printf '\n# Paths of aaPanel are the defaults.\n[hosting]\nweb_user = "www"\n'
    elif [ "$WITH_NGINX" = 1 ]; then
      printf '\n[hosting]\nvhost_dir = "%s/sites"\ncert_dir = "%s/certs"\nsites_root = "/srv/www"\nlogs_dir = "/var/log/nginx"\nnginx_bin = "/usr/sbin/nginx"\nnginx_conf = "/etc/nginx/nginx.conf"\nweb_user = "www-data"\n' "$NGX" "$NGX"
    fi
  } > "$CONF"
  umask 022
  if [ $AAPANEL = 1 ]; then
    warn "aaPanel protects its database with a password. Enter it as [mysql] in $CONF to manage databases."
  fi
}
self_signed() {
  local san="DNS:rspanel"; [ -z "$IP" ] || san="$san,IP:$IP"; [ -z "$DOMAIN" ] || san="$san,DNS:$DOMAIN"
  [ -s "$1/fullchain.pem" ] || openssl req -x509 -nodes -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -days 3650 -subj "/CN=${DOMAIN:-RS Panel}" -addext "subjectAltName=$san" -keyout "$1/privkey.pem" -out "$1/fullchain.pem" >>"$LOG" 2>&1
  chmod 600 "$1/privkey.pem"
}

nginx_ready() {
  [ "$WITH_NGINX" = 1 ] || return 0
  if [ $AAPANEL = 1 ]; then
    printf 'include %s/panel.conf;\n' "$NGX" > /www/server/panel/vhost/nginx/0.rspanel-panel.conf
    panel_vhost
    /www/server/nginx/sbin/nginx -t >>"$LOG" 2>&1 || { rm -f /www/server/panel/vhost/nginx/0.rspanel-panel.conf; die "Nginx does not accept the panel's address; see $LOG"; }
    /www/server/nginx/sbin/nginx -s reload
    return 0
  fi
  mkdir -p /srv/www
  [ -e /etc/nginx/pathinfo.conf ] || printf 'fastcgi_split_path_info ^(.+?\\.php)(/.*)$;\nset $path_info $fastcgi_path_info;\nfastcgi_param PATH_INFO $path_info;\n' > /etc/nginx/pathinfo.conf
  printf '# Added by RS Panel: the panel and the websites it manages.\nmap $http_upgrade $connection_upgrade {\n    default upgrade;\n    %s close;\n}\ninclude %s/panel*.conf;\ninclude %s/sites/*.conf;\n' "''" "$NGX" "$NGX" > /etc/nginx/conf.d/rspanel-sites.conf
  # The welcome page would take the place of the panel's own answer.
  [ ! -L /etc/nginx/sites-enabled/default ] || rm -f /etc/nginx/sites-enabled/default
  panel_vhost
  nginx -t >>"$LOG" 2>&1 || { tail -n 5 "$LOG" >&2; die "Nginx does not accept the configuration; see $LOG"; }
  systemctl enable nginx >>"$LOG" 2>&1; systemctl restart nginx
  "$BIN" default-page on >>"$LOG" 2>&1 || warn "The page for unknown domains could not be turned on"
  "$BIN" waf block >>"$LOG" 2>&1 || warn "Website protection could not be turned on"
}

# What the panel itself cannot do without, checked by the panel.
core() {
  step "Checking what the panel needs"
  if "$BIN" setup $([ $AAPANEL = 0 ] || echo --keep-logs) >>"$LOG" 2>&1; then info "Everything is there"; else warn "Something the panel needs is missing; see Software in the panel ($LOG)"; fi
}

certificate() {
  [ "$WITH_NGINX" = 1 ] && [ $AAPANEL = 0 ] || return 0
  if [ ! -x /root/.acme.sh/acme.sh ]; then
    step "Installing acme.sh for certificates"
    if fetch -o "$TMP/acme.sh" https://get.acme.sh; then
      (cd /root && HOME=/root sh "$TMP/acme.sh" ${EMAIL:+email=$EMAIL}) >>"$LOG" 2>&1 || true
    fi
    [ -x /root/.acme.sh/acme.sh ] || { warn "acme.sh could not be installed, so certificates cannot be issued yet"; return 0; }
  fi
  [ -n "$DOMAIN" ] || return 0
  step "Getting a certificate for $DOMAIN"
  local acme=(/root/.acme.sh/acme.sh --home /root/.acme.sh)
  # The panel's answer to unknown domains serves this folder on port 80.
  mkdir -p "$DATA/acme"
  if "${acme[@]}" --issue -d "$DOMAIN" -w "$DATA/acme" --keylength ec-384 --server letsencrypt >>"$LOG" 2>&1 &&
     "${acme[@]}" --install-cert --ecc -d "$DOMAIN" --fullchain-file "$NGX/panel-cert/fullchain.pem" --key-file "$NGX/panel-cert/privkey.pem" --reloadcmd "nginx -t && systemctl reload nginx" >>"$LOG" 2>&1; then
    info "Certificate installed; it renews itself"
    TRUSTED=1
  else
    warn "No certificate for $DOMAIN: does its DNS point to ${IP:-this server}, and is port 80 open? The panel uses its own certificate until then."
  fi
}

firewall() {
  [ "$WITH_FIREWALL" = 1 ] || return 0
  step "Setting up the firewall"
  local p ssh; ssh=$(ssh_ports)
  for p in $ssh; do ufw allow "$p/tcp" comment SSH >>"$LOG" 2>&1; info "SSH ($p) stays open"; SSH_OPEN=1; done
  # The port of the connection this runs over, in case sshd is not the one that answers.
  if [ -n "${SSH_CONNECTION:-}" ]; then ufw allow "$(echo "$SSH_CONNECTION" | awk '{print $4}')/tcp" comment SSH >>"$LOG" 2>&1; SSH_OPEN=1; fi
  [ -n "${SSH_OPEN:-}" ] || ufw allow 22/tcp comment SSH >>"$LOG" 2>&1
  if [ "$WITH_NGINX$WITH_APACHE" != 00 ]; then ufw allow 80/tcp comment HTTP >>"$LOG" 2>&1; ufw allow 443/tcp comment HTTPS >>"$LOG" 2>&1; info "Websites (80, 443) are open"; fi
  ufw allow "$PORT/tcp" comment 'RS Panel' >>"$LOG" 2>&1; info "The panel ($PORT) is open"
  if ufw status | grep -q 'Status: active'; then return 0; fi
  # Whatever else already answers visitors keeps doing so only if it is known.
  local other; other=$(ss -Hltn | awk '{print $4}' | grep -Ev '^(127\.|\[::1\])' | sed 's/.*://' | sort -un | grep -vxE "80|443|$PORT$(for p in $ssh; do printf '|%s' "$p"; done)" | tr '\n' ' ' || true)
  [ -z "$other" ] || warn "These ports are in use and closed from now on: $other- open what you need under Firewall"
  ufw default deny incoming >>"$LOG" 2>&1; ufw default allow outgoing >>"$LOG" 2>&1
  ufw --force enable >>"$LOG" 2>&1 || warn "UFW could not be turned on; see $LOG"
}

start_panel() {
  step "Starting RS Panel"
  systemctl enable rspanel >>"$LOG" 2>&1; systemctl restart rspanel
  answers || { journalctl -u rspanel -n 20 --no-pager >&2 || true; die "the panel does not start"; }
  # Nobody but this script can reach it yet, so nobody else can claim it.
  RSPANEL_NEW_PASSWORD="$PASSWORD" "$BIN" user create "$ADMIN" >>"$LOG" 2>&1 || { tail -n 3 "$LOG" >&2; die "the account could not be created"; }
}

do_install() {
  if [ -x "$BIN" ] && [ -f "$CONF" ]; then
    info "RS Panel is already installed, so it is updated instead."
    do_update; return
  fi
  if [ -f "$CONF" ] && [ -f "$(setting data_dir)/rspanel.sqlite" ]; then do_restore; return; fi
  if [ $YES = 0 ] && ! { : </dev/tty; } 2>/dev/null; then die "there is no terminal to ask questions on; use --yes and options (see --help)"; fi
  { have ss && have curl && have openssl; } || { apt_get update; apt_get install -y iproute2 curl ca-certificates openssl; }
  questions
  get_release
  IP=$(ip -4 route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p' || true)
  swap
  packages
  # Behind NAT the network card has a private address.
  case $IP in ""|10.*|192.168.*|172.1[6-9].*|172.2[0-9].*|172.3[01].*|100.*|127.*) local seen; seen=$(fetch -4 --max-time 10 https://www.cloudflare.com/cdn-cgi/trace 2>/dev/null | sed -n 's/^ip=//p' || true); IP=${seen:-$IP} ;; esac
  docker_engine
  php_pool
  configure
  put_release
  if [ "$WITH_NGINX" = 0 ]; then
    # Without Nginx the panel is public at once: create the account on loopback first.
    sed -i "s/^bind = .*/bind = \"127.0.0.1:$PORT\"/" "$CONF"
    start_panel
    sed -i "s/^bind = .*/bind = \"0.0.0.0:$PORT\"/" "$CONF"
    systemctl restart rspanel; answers || die "the panel does not start; see journalctl -u rspanel"
  else
    start_panel
    nginx_ready
  fi
  firewall
  certificate
  core
  if [ "$WITH_FAIL2BAN" = 1 ]; then
    step "Turning on protection against password guessing"
    "$BIN" protect on >>"$LOG" 2>&1 && info "Fail2Ban watches SSH and the panel" || warn "Fail2Ban could not be set up; see Firewall, Attack protection ($LOG)"
  fi
  summary
}

summary() {
  local url; url="$(setting panel_url)$(setting entrance)/"
  printf '\n%s%s is ready.%s\n\n' "$G$B" "$NEW" "$N"
  printf '    Address    %s%s%s\n' "$B" "$url" "$N"
  printf '    Name       %s\n' "$ADMIN"
  if [ -n "${SHOW_PASSWORD:-}" ]; then printf '    Password   %s   (shown only now)\n' "$PASSWORD"; else printf '    Password   the one you chose\n'; fi
  echo
  [ -n "${TRUSTED:-}" ] || info "Your browser warns about the certificate, because the panel made it itself."
  info "The address contains a secret path. Keep it, or show it again with: rspanel status"
  info "Next: turn on two-step sign-in or a passkey under Settings."
  if [ "$WITH_FIREWALL" = 1 ] || [ -n "$IP" ]; then info "Does your provider have a firewall of its own? Open port $PORT there too$([ "$WITH_NGINX" = 1 ] && echo ', and 80 and 443 for websites')."; fi
  if [ ${#WARNINGS[@]} -gt 0 ]; then printf '\n%s    To look at:%s\n' "$Y" "$N"; printf '    - %s\n' "${WARNINGS[@]}"; fi
}

# After "uninstall" without --purge: the settings, accounts and address are still there.
do_restore() {
  step "Settings of an earlier installation were found, so they are used again"
  info "To start from nothing, run: install.sh uninstall --purge"
  have curl || { apt_get update; apt_get install -y curl ca-certificates; }
  get_release
  put_release
  systemctl enable rspanel >>"$LOG" 2>&1; systemctl restart rspanel
  answers || { journalctl -u rspanel -n 20 --no-pager >&2 || true; die "the panel does not start"; }
  if [ -f "$NGX/panel.conf.off" ]; then
    mv -f "$NGX/panel.conf.off" "$NGX/panel.conf"
    if [ $AAPANEL = 1 ]; then
      printf 'include %s/panel.conf;\n' "$NGX" > /www/server/panel/vhost/nginx/0.rspanel-panel.conf
      /www/server/nginx/sbin/nginx -t >>"$LOG" 2>&1 && /www/server/nginx/sbin/nginx -s reload || die "Nginx does not accept the panel's address; see $LOG"
    else
      nginx -t >>"$LOG" 2>&1 && systemctl reload nginx || die "Nginx does not accept the panel's address; see $LOG"
    fi
  fi
  local j=/etc/fail2ban/jail.d/rspanel
  if [ -f $j.off ]; then mv -f $j.off $j.local; fail2ban-client reload >>"$LOG" 2>&1 || warn "Fail2Ban did not reload; see Firewall, Attack protection"; fi
  printf '\n%s%s is running again.%s Your accounts and passwords are the same.\n\n    Address    %s%s/\n' "$G$B" "$NEW" "$N" "$(setting panel_url)" "$(setting entrance)"
}

# ---------------------------------------------------------------- update

do_update() {
  [ -x "$BIN" ] && [ -f "$CONF" ] || die "RS Panel is not installed on this server"
  get_release
  local old save db; old=$("$BIN" version)
  if [ "$old" = "$NEW" ] && [ -z "$ARCHIVE$VERSION_GIVEN" ]; then step "$old is already the newest version"; return 0; fi
  save="/var/backups/rspanel-$(echo "$old" | awk '{print $2}')-$(date +%Y%m%d-%H%M%S)"
  step "Updating from $old"
  db=$(setting data_dir); db=${db:-$DATA}
  SAVE=$save DBDIR=$db OLD=$old
  # From here on, whatever goes wrong must not leave the server without a panel.
  trap 'die "interrupted"' INT TERM HUP
  HALFWAY=stopped
  systemctl stop rspanel
  install -d -m 700 "$save"
  cp -a "$BIN" "$save/rspanel"; cp -a "$WEB" "$save/web"; cp -a "$CONF" "$save/"; cp -a "$UNIT" "$save/"
  local f; for f in "$db"/rspanel.sqlite*; do [ ! -e "$f" ] || cp -a "$f" "$save/"; done
  info "The previous version is kept in $save"
  HALFWAY=replaced
  put_release
  systemctl start rspanel || true
  if answers; then
    HALFWAY=""
    printf '\n%s%s is running.%s\n' "$G$B" "$NEW" "$N"
    return 0
  fi
  journalctl -u rspanel -n 15 --no-pager >&2 || true
  die "the new version does not start"
}
# Called by die: bring back what ran before the update.
back() {
  local how=$HALFWAY f; HALFWAY=""
  trap - ERR; trap '' INT TERM HUP; set +e
  printf '    Going back to %s\n' "$OLD" >&2
  systemctl stop rspanel
  if [ "$how" = replaced ]; then
    rm -rf "$BIN.new"; install -m755 "$SAVE/rspanel" "$BIN.old" && mv -f "$BIN.old" "$BIN"
    rm -rf "$WEB"; cp -a "$SAVE/web" "$WEB"; cp -a "$SAVE/rspanel.service" "$UNIT"
    rm -f "$DBDIR"/rspanel.sqlite-wal "$DBDIR"/rspanel.sqlite-shm
    for f in "$SAVE"/rspanel.sqlite*; do [ ! -e "$f" ] || cp -a "$f" "$DBDIR/"; done
    systemctl daemon-reload
  fi
  systemctl start rspanel
  if answers; then printf '    %s is running again\n' "$OLD" >&2; else printf '    %s does not start either; look at journalctl -u rspanel\n' "$OLD" >&2; fi
}

# ---------------------------------------------------------------- uninstall

do_uninstall() {
  [ -f "$UNIT" ] || [ -x "$BIN" ] || die "RS Panel is not installed on this server"
  step "This removes RS Panel"
  info "Websites in /srv/www, databases, Nginx, PHP and Docker stay and keep running."
  if [ $PURGE = 1 ]; then
    info "Also removed: $DATA (settings, backups, certificates and the Nginx files of your websites) and /etc/rspanel."
    info "Websites made in the panel go offline, because Nginx no longer knows them."
  else
    info "Settings and backups stay in $DATA and /etc/rspanel."
  fi
  if [ $YES = 0 ]; then
    local a=""; read -rp "    Type REMOVE to continue: " a </dev/tty || true
    [ "$a" = REMOVE ] || die "nothing was removed"
  fi
  systemctl disable --now rspanel >/dev/null 2>&1 || true
  # Websites must not point to rules that are about to be deleted.
  if [ $PURGE = 1 ] && [ -x "$BIN" ] && ! "$BIN" waf off >>"$LOG" 2>&1 && grep -rqs "# rspanel-waf" "$NGX" /www/server/panel/vhost/nginx; then
    die "Website protection could not be turned off, so nothing was deleted; see $LOG"
  fi
  # Nor to the folder with answers for certificate checks.
  if [ $PURGE = 1 ]; then
    local d; for d in /www/server/panel/vhost/nginx "$(setting vhost_dir)"; do
      [ ! -d "$d" ] || { grep -lsr ' # rspanel-acme$' "$d" || true; } | while read -r f; do sed -i '/ # rspanel-acme$/d' "$f"; done
    done
  fi
  rm -f "$UNIT" "$BIN"
  local j=/etc/fail2ban/jail.d/rspanel; [ ! -f $j.local ] || mv -f $j.local $j.off
  # Both are kept under names that Nginx and Fail2Ban do not read, for a later installation.
  [ ! -f "$NGX/panel.conf" ] || mv -f "$NGX/panel.conf" "$NGX/panel.conf.off"
  rm -rf /opt/rspanel
  systemctl daemon-reload
  rm -f /www/server/panel/vhost/nginx/0.rspanel-panel.conf
  if [ $PURGE = 1 ]; then
    rm -f /etc/logrotate.d/rspanel /etc/systemd/journald.conf.d/rspanel.conf /etc/nginx/conf.d/rspanel-sites.conf /etc/fail2ban/jail.d/rspanel.off /etc/fail2ban/filter.d/rspanel-*.conf /etc/sysctl.d/90-rspanel.conf
    rm -rf "$DATA" /etc/rspanel
  fi
  if have nginx && nginx -t >/dev/null 2>&1; then systemctl reload nginx || true; fi
  if have fail2ban-client; then fail2ban-client reload >/dev/null 2>&1 || true; fi
  printf '\n%sRS Panel was removed.%s\n' "$G" "$N"
}

main() {
  parse "$@"
  VERSION_GIVEN=$VERSION
  checks
  : >>"$LOG"; chmod 600 "$LOG"
  # Not in /tmp: many servers do not allow programs to run from there.
  mkdir -p /opt; TMP=$(mktemp -d /opt/.rspanel-install.XXXXXX); trap 'rm -rf "$TMP"' EXIT
  trap 'die "stopped at line $LINENO; the output of the commands is in $LOG"' ERR
  case $ACTION in install) do_install ;; update) do_update ;; uninstall) do_uninstall ;; esac
}
main "$@"
