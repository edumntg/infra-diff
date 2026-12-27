#!/usr/bin/env bash
set -euo pipefail

# Real-world benchmark against live Linux host systemd/journalctl/ss subsystems
BIN="${1:-./target/release/infra-diff}"
if [ ! -x "$BIN" ]; then
  cargo build --release --quiet
fi

UNIT=$(systemctl list-units --type=service --state=running --no-pager --no-legend --plain 2>/dev/null | head -n 1 | awk '{print $1}' || true)
UNIT="${UNIT:-systemd-journald.service}"

measure() {
  local label="$1"
  shift
  local start end elapsed_ms bytes tokens
  start=$(date +%s%3N)
  local out
  out=$("$@" 2>&1 || true)
  end=$(date +%s%3N)
  elapsed_ms=$((end - start))
  bytes=${#out}
  tokens=$(( (bytes + 3) / 4 ))
  printf "%-44s | %6d ms | %8d bytes | ~%7d tokens\n" "$label" "$elapsed_ms" "$bytes" "$tokens"
}

echo "=== infra-diff Real-World Host Benchmark (Linux systemd / journalctl / ss) ==="
echo "Metric                                       | Latency   | Output Size    | Est. Tokens (~4B/tok)"
echo "---------------------------------------------|-----------|----------------|----------------------"
measure "Before: systemctl list-units --all (raw)"   systemctl list-units --type=service --all --no-pager
measure "After:  infra-diff status systemd unhealthy" "$BIN" status --target systemd --unhealthy-only --json
measure "Before: systemctl show + journalctl ($UNIT)" bash -c "systemctl show '$UNIT'; journalctl -u '$UNIT' -n 20 --no-pager"
measure "After:  infra-diff diagnose ($UNIT)"        "$BIN" diagnose --target systemd --name "$UNIT" --lines 20 --json
measure "Before: ss -tulpn (raw)"                    ss -tulpn
measure "After:  infra-diff status ports --json"     "$BIN" status --target ports --json
