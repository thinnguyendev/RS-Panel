set -eu
fail() { echo "ERROR: $*"; exit 1; }
fetch() { curl -fsSL --retry 3 --connect-timeout 20 "$@"; }
. /etc/os-release
CODENAME=${VERSION_CODENAME:-}
SRC=/etc/apt/sources.list.d

prepare() {
  command -v curl >/dev/null && command -v gpg >/dev/null && [ -d /etc/ssl/certs ] && return 0
  apt_get update
  apt_get install -y curl gnupg ca-certificates
}

# add_repo ID KEY_URL URI SUITE COMPONENTS [FINGERPRINT]
add_repo() {
  REPO_URI=$3
  if grep -rhsF --include='*.list' --include='*.sources' --exclude="rspanel-$1.sources" -- "$3" /etc/apt/sources.list $SRC | grep -qv '^[[:space:]]*#'; then
    echo "Using the repository that is already set up: $3"
    rm -f "$SRC/rspanel-$1.sources"
    apt_get update
    return 0
  fi
  echo "Adding the official repository: $3"
  mkdir -p /etc/apt/keyrings
  tmp=$(mktemp)
  fetch "$2" -o "$tmp"
  if [ -n "${6:-}" ]; then
    gpg --show-keys --with-colons "$tmp" 2>/dev/null | grep -q "^fpr:.*:$6:" || fail "the signing key does not have the expected fingerprint"
  fi
  if head -c 5 "$tmp" | grep -q -- '-----'; then ext=asc; else ext=gpg; fi
  rm -f "/etc/apt/keyrings/rspanel-$1.asc" "/etc/apt/keyrings/rspanel-$1.gpg"
  install -m 644 "$tmp" "/etc/apt/keyrings/rspanel-$1.$ext"
  rm -f "$tmp"
  file="$SRC/rspanel-$1.sources"
  old=$(cat "$file" 2>/dev/null || true)
  printf 'Types: deb\nURIs: %s\nSuites: %s\nComponents: %s\nSigned-By: /etc/apt/keyrings/rspanel-%s.%s\n' "$3" "$4" "$5" "$1" "$ext" > "$file"
  chmod 644 "$file"
  [ -n "$(ls /var/lib/apt/lists 2>/dev/null | grep -v -e lock -e partial || true)" ] || apt_get update
  if ! apt_get update -o Dir::Etc::sourcelist="$file" -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0 -o APT::Update::Error-Mode=any; then
    if [ -n "$old" ]; then printf '%s\n' "$old" > "$file"; else rm -f "$file"; fi
    fail "the repository has no packages for $PRETTY_NAME, or it cannot be reached"
  fi
}

# Newest version of a package in the repository chosen by add_repo.
newest() { apt-cache madison "$1" | awk -F' *[|] *' -v u="$REPO_URI" 'index($3, u) == 1 { print $2; exit }'; }

# guard ALLOWED_REGEX APT_ARGS...: refuse a plan that removes anything else.
guard() {
  allow=$1; shift
  plan=$(apt_get -s "$@" 2>&1) || { echo "$plan"; fail "apt cannot do this"; }
  bad=$(printf '%s\n' "$plan" | sed -n 's/^Remv \([^ ]*\).*/\1/p' | grep -Ev "$allow" || true)
  [ -z "$bad" ] || { printf '%s\n' "$bad"; fail "stopped, because this would also remove the packages above"; }
}

# Every installed package built from the same source at the same version.
siblings() {
  src=$(dpkg-query -W -f='${source:Package}' "$1"); cur=$(dpkg-query -W -f='${Version}' "$1")
  dpkg-query -W -f='${db:Status-Abbrev}|${source:Package}|${Version}|${Package}\n' | awk -F'|' -v s="$src" -v v="$cur" '$1 ~ /^.i/ && $2 == s && $3 == v { print $4 }'
}

port_owner() { ss -Hltnp "sport = :$1" | sed -n 's/.*(("\([^"]*\)".*/\1/p' | head -1; }
check_unit() {
  systemctl enable "$1" >/dev/null 2>&1 || true
  # Package scripts may have used up the start limit already.
  systemctl reset-failed "$1" >/dev/null 2>&1 || true
  systemctl restart "$1" || { journalctl -u "$1" -n 30 --no-pager || true; fail "$1 did not start"; }
  sleep 2
  systemctl is-active --quiet "$1" || { journalctl -u "$1" -n 30 --no-pager || true; fail "$1 stopped right after starting"; }
  echo "$1 is running"
}
