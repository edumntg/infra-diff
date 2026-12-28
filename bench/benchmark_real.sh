#!/usr/bin/env bash
set -euo pipefail

# Real-world benchmark against live Linux host systemd/journalctl/ss subsystems
BIN="${1:-${CARGO_TARGET_DIR:-./target}/release/infra-diff}"
if [ ! -x "$BIN" ]; then
  cargo build --release --quiet
fi

UNIT=$(systemctl list-units --type=service --state=running --no-pager --no-legend --plain 2>/dev/null | head -n 1 | awk '{print $1}' || true)
UNIT="${UNIT:-systemd-journald.service}"

measure() {
  python3 "$(dirname "$0")/measure.py" "$@"
}

echo "=== infra-diff Real-World Host Benchmark (Linux systemd / journalctl / ss) ==="
echo "Metric                                       | Latency   | Output Size    | Est. Tokens (~4B/tok)"
echo "---------------------------------------------|-----------|----------------|----------------------"
measure "Before: systemctl list-units --all (raw)"   systemctl list-units --type=service --all --no-pager
measure "After:  infra-diff status systemd unhealthy" "$BIN" status --target systemd --unhealthy-only --json
measure "Before: systemctl show + journalctl ($UNIT)" bash -ec 'systemctl show "$1"; journalctl -u "$1" -n 20 --no-pager' _ "$UNIT"
measure "After:  infra-diff diagnose ($UNIT)"        "$BIN" diagnose --target systemd --name "$UNIT" --lines 20 --json
measure "Before: ss -tulpn (raw)"                    ss -tulpn
measure "After:  infra-diff status ports --json"     "$BIN" status --target ports --json
