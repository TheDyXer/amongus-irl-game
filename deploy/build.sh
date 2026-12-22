#!/bin/sh
# Builds and starts the game on the server, as root. deploy.py runs it; running it again is safe.
set -eu
# deploy.py reads the status file as the login, not as root.
umask 022
cd "$(dirname "$0")/.."

exec 9> .runtime-build.lock
flock -n 9 || { echo 'Another build is running.' >&2; exit 1; }

status() {
  printf '{"state":"%s","at":"%s"}\n' "$1" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > .runtime-build-status.json
}
trap 'if [ $? -eq 0 ]; then status done; else status failed; fi' EXIT
status running

# The last line wins, as in compose. tr: quotes, and the CR of a file written on Windows.
cidr=$(sed -n 's/^AUI_LAN_CIDR=//p' .env | tail -n 1 | tr -d "\"'\r")
if ! printf '%s\n' "$cidr" | grep -Eq '^[0-9]+(\.[0-9]+){3}/[0-9]+$'; then
  echo 'Refusing: .env needs AUI_LAN_CIDR, for example AUI_LAN_CIDR=192.0.2.0/24' >&2
  exit 1
fi

docker compose build
docker compose up -d --wait --wait-timeout 120 || { docker compose logs --tail 50 app; exit 1; }

# The LAN port only: the public listener is for the tunnel on this machine. ufw skips a known rule.
if LC_ALL=C ufw status | grep -q '^Status: active'; then
  ufw allow from "$cidr" to any port 8740 proto tcp comment 'amongus-irl'
fi

# The file exists until the game master has set a PIN.
if token=$(docker compose exec -T app cat /app/data/setup-token 2>/dev/null); then
  echo "GM SETUP TOKEN: $token"
fi
