#!/usr/bin/env bash
# Browser tests: starts a throwaway Davit on 127.0.0.1:3941 with an empty
# temporary data folder (never real contacts), loads the made-up people in
# demo.vcf, runs the scripts, stops the server.
#
#   tests/e2e/run.sh               # flows.ts, calendar.ts, contacts.ts (it changes the demo contacts, so last)
#   tests/e2e/run.sh screenshots   # rewrite docs/screenshots/ instead
#
# Needs deno and Chrome (CHROME=/path/to/chrome if it isn't
# /usr/bin/google-chrome-stable). Screenshots and the server log land in the
# temporary folder printed at the end.
set -euo pipefail
cd "$(dirname "$0")/../.."

PORT=3941
if ss -ltn | grep -q ":$PORT "; then
  echo "Port $PORT is already in use; stop that server first." >&2
  exit 1
fi
cargo build -q
DIR="$(mktemp -d -t davit-e2e-XXXXXX)"
export DAVIT_DATA="$DIR/data" DAVIT_ADDR="127.0.0.1:$PORT" DAVIT_BACKUP_EVERY_HOURS=0 DAVIT_ENV_FILE=/nonexistent
BIN="$PWD/target/debug/davit"
URL="http://127.0.0.1:$PORT"

stop() {
  local pid
  pid="$(ss -ltnp 2>/dev/null | grep ":$PORT " | grep -o 'pid=[0-9]*' | cut -d= -f2 || true)"
  if [[ -n "$pid" ]]; then kill "$pid" || true; fi
}
trap stop EXIT

echo 'demo-password-123' | "$BIN" user add demo >/dev/null
(nohup "$BIN" >"$DIR/server.log" 2>&1 &)
for _ in $(seq 40); do
  curl -sf "$URL/api/health" >/dev/null && break
  sleep 0.25
done

curl -sf -c "$DIR/jar" -H 'X-Davit: 1' -H 'Content-Type: application/json' \
  -d '{"username":"demo","password":"demo-password-123"}' "$URL/api/login" >/dev/null
BOOK="$(curl -sf -b "$DIR/jar" "$URL/api/session" | grep -o '"id":[0-9]*' | head -n 1 | cut -d: -f2)"
curl -sf -b "$DIR/jar" -H 'X-Davit: 1' --data-binary @tests/e2e/demo.vcf "$URL/api/books/$BOOK/import" >/dev/null

STATUS=0
if [[ $# -eq 0 ]]; then set -- flows calendar contacts; fi
for script in "$@"; do
  echo "== $script"
  deno run -A "tests/e2e/$script.ts" "$DIR" || STATUS=1
done
echo "Output in $DIR"
exit $STATUS
