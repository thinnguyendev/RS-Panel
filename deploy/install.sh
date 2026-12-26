#!/usr/bin/env bash
# Install RSPanel on Ubuntu/Debian.
# Usage: sudo ./deploy/install.sh [/path/to/rspanel-binary]
set -euo pipefail

if [[ $EUID -ne 0 ]]; then echo "run as root" >&2; exit 1; fi
HERE="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${1:-$HERE/target/release/rspanel}"
[[ -x "$BIN" ]] || { echo "binary not found: $BIN (build with: cargo build --release)" >&2; exit 1; }

echo "==> installing binary"
install -Dm755 "$BIN" /usr/local/bin/rspanel
mkdir -p /opt/rspanel/web /var/lib/rspanel /etc/rspanel /srv/apps
# Asset names carry a content hash, so files of earlier versions would pile up.
rm -rf /opt/rspanel/web/assets
cp -r "$HERE/web/." /opt/rspanel/web/
chmod -R a+rX /opt/rspanel/web

echo "==> installing systemd unit"
install -Dm644 "$HERE/deploy/rspanel.service" /etc/systemd/system/rspanel.service

if [[ ! -f /etc/rspanel/rspanel.toml ]]; then
  install -Dm640 "$HERE/config.example.toml" /etc/rspanel/rspanel.toml
  echo "==> wrote /etc/rspanel/rspanel.toml — EDIT acme_email and bind before starting"
fi

echo "==> checking the hosting stack and Docker"
if [[ -x /www/server/nginx/sbin/nginx ]]; then
  echo "    Nginx detected: /www/server/nginx/sbin/nginx"
elif command -v nginx >/dev/null; then
  echo "    Nginx detected: $(command -v nginx)"
else
  echo "!! Nginx not found — the Websites and SSL pages need it (set nginx_bin in [hosting])"
fi
if [[ -x /root/.acme.sh/acme.sh ]]; then
  echo "    acme.sh detected: /root/.acme.sh/acme.sh"
else
  echo "!! acme.sh not found — certificate issuance needs it (set acme_bin in [hosting])"
fi
if ! command -v docker >/dev/null; then
  echo "!! docker is not installed (only Docker API features need it)"
fi

systemctl daemon-reload
echo
echo "Next:"
echo "  1. edit /etc/rspanel/rspanel.toml — set entrance, [hosting] paths and [mysql] credentials"
echo "  2. systemctl enable --now rspanel"
echo "  3. put a TLS reverse proxy in front of 127.0.0.1:8080 that only proxies"
echo "     the entrance path (see the README section 'The secret entrance')"
echo "  4. open https://<host>:<port><entrance>/ and create the admin account"
