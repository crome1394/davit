#!/usr/bin/env bash
# Installs or upgrades Davit on a Debian/Ubuntu machine (e.g. a Proxmox LXC).
# Run as root from a folder containing the `davit` binary and this `deploy/`
# folder:   ./deploy/install.sh ./davit
set -euo pipefail

BIN="${1:-./davit}"
HERE="$(cd "$(dirname "$0")" && pwd)"

if [[ $EUID -ne 0 ]]; then echo "Run as root." >&2; exit 1; fi
if [[ ! -x "$BIN" ]]; then echo "Binary not found: $BIN" >&2; exit 1; fi
if ! "$BIN" --version >/dev/null; then
  echo "The binary does not run on this machine (see the message above)." >&2
  exit 1
fi

id davit &>/dev/null || useradd --system --home /var/lib/davit --shell /usr/sbin/nologin davit
install -d -o davit -g davit -m 700 /var/lib/davit

if [[ ! -f /etc/davit.env ]]; then
  # Readable by root and the service only: it can hold the backup passphrase.
  install -m 640 -o root -g davit "$HERE/davit.env.example" /etc/davit.env
fi

# The new binary is staged beside the installed one first: the service user
# can run it there (it cannot reach, say, root's home folder).
install -m 755 "$BIN" /usr/local/bin/davit.new

# Before an upgrade, back up with the NEW binary (it reads the database
# without changing it). Safe while the old version is still running.
if [[ -f /var/lib/davit/davit.db ]]; then
  echo "Backing up before the upgrade..."
  runuser -u davit -- /usr/local/bin/davit.new backup --before-upgrade || {
    rm -f /usr/local/bin/davit.new
    echo "The pre-upgrade backup failed; not upgrading." >&2
    exit 1
  }
fi

mv -f /usr/local/bin/davit.new /usr/local/bin/davit
install -m 644 "$HERE/davit.service" /etc/systemd/system/davit.service
systemctl daemon-reload
systemctl enable davit >/dev/null
systemctl restart davit

# Wait for the new process to answer. It upgrades the database before it
# starts listening, so a healthy answer means the upgrade went through.
ADDR="$(sed -n 's/^[[:space:]]*DAVIT_ADDR=//p' /etc/davit.env | tail -n 1 | tr -d '"'"'"' ')"
ADDR="${ADDR:-127.0.0.1:3040}"
PORT="${ADDR##*:}"
URL="http://127.0.0.1:$PORT/api/health"
HEALTH=""
for _ in $(seq 40); do
  if HEALTH="$(curl -sf --max-time 5 "$URL")"; then break; fi
  HEALTH=""
  systemctl is-failed --quiet davit && break
  sleep 0.5
done
if [[ -z "$HEALTH" ]]; then
  systemctl --no-pager --lines=15 status davit || true
  echo "Davit did not report healthy at $URL. See: journalctl -u davit -n 50" >&2
  exit 1
fi
echo "Davit is running: $HEALTH"
echo "Data: /var/lib/davit   Settings: /etc/davit.env"
if [[ -z "$(runuser -u davit -- /usr/local/bin/davit user list)" ]]; then
  echo
  echo "No accounts yet. Create yours with:"
  echo "  runuser -u davit -- davit user add <name>"
fi
