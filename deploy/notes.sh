#!/usr/bin/env bash
# Print the GitHub release notes of a version, made from CHANGELOG.md, so that
# every release looks the same.
# Usage: deploy/notes.sh 0.11.0
set -euo pipefail
cd "$(dirname "$0")/.."
v=${1#v}
body=$(awk -v v="$v" '/^## /{ on = ($2 == v); next } on' CHANGELOG.md | sed -e 's/^### /## /' -e '/./,$!d')
[ -n "$body" ] || { echo "CHANGELOG.md has no entry for $v" >&2; exit 1; }
raw=https://raw.githubusercontent.com/thinnguyendev/RS-Panel/main/install.sh
printf '%s\n\n' "$body"
if grep -q 'source code only' <<<"$body"; then
  printf '## Install\nThis release has no ready-made files; build it with Rust, or install the newest release instead.\n```bash\ngit clone --branch v%s https://github.com/thinnguyendev/RS-Panel\ncd RS-Panel && cargo build --release && sudo ./deploy/install.sh\n```\n' "$v"
  exit 0
fi
printf '## Install\n```bash\ncurl -fsSL %s | sudo bash\n```\n\n## Upgrade\n' "$raw"
# From 0.11.0 on, the panel updates itself.
[ "$(printf '0.11.1\n%s\n' "$v" | sort -V | head -1)" != 0.11.1 ] || printf 'In the panel: Settings, Updates. Or on the server:\n'
printf '```bash\ncurl -fsSL %s | sudo bash -s -- update\n```\n' "$raw"
