#!/usr/bin/env bash
set -euo pipefail

BIN="${1:-./target/release/infra-diff}"
if [ ! -x "$BIN" ]; then
  cargo build --release --quiet
fi

TMP_DIR=$(mktemp -d /tmp/infra-diff-bench-XXXXXX)
trap 'rm -rf "$TMP_DIR"' EXIT

# Generate a realistic Kubernetes live manifest with verbose managedFields vs desired manifest
python3 - "$TMP_DIR" <<'PY'
import json, sys, os
d = sys.argv[1]
managed = [
    {
        "manager": f"controller-{i}",
        "operation": "Update",
        "apiVersion": "apps/v1",
        "time": "2026-12-27T10:00:00Z",
        "fieldsType": "FieldsV1",
        "fieldsV1": {f"f:spec.template.spec.containers.k:{i}": {"f:image": {}, "f:env": {}, "f:resources": {}}}
    }
    for i in range(60)
]
current = {
    "apiVersion": "apps/v1",
    "kind": "Deployment",
    "metadata": {
        "name": "payments-api",
        "namespace": "prod",
        "uid": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
        "resourceVersion": "4829103",
        "generation": 19,
        "creationTimestamp": "2026-06-01T12:00:00Z",
        "managedFields": managed,
    },
    "spec": {
        "replicas": 3,
        "image": "registry.acme.io/payments:v2.4.1",
        "port": 8080,
    },
}
desired = {
    "apiVersion": "apps/v1",
    "kind": "Deployment",
    "metadata": {"name": "payments-api", "namespace": "prod"},
    "spec": {
        "replicas": 5,
        "image": "registry.acme.io/payments:v2.5.0",
        "port": 8080,
    },
}
with open(os.path.join(d, "current.json"), "w") as f:
    json.dump(current, f, indent=2)
with open(os.path.join(d, "desired.json"), "w") as f:
    json.dump(desired, f, indent=2)
PY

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
  printf "%-38s | %6d ms | %7d bytes | ~%6d tokens\n" "$label" "$elapsed_ms" "$bytes" "$tokens"
}

echo "=== infra-diff Before/After Benchmark ==="
echo "Metric                                 | Latency   | Output Size   | Est. Tokens (~4B/tok)"
echo "---------------------------------------|-----------|---------------|----------------------"
measure "Before: diff -u (raw K8s JSON)"       diff -u "$TMP_DIR/current.json" "$TMP_DIR/desired.json"
measure "After:  infra-diff diff --json"       "$BIN" diff --current "$TMP_DIR/current.json" --desired "$TMP_DIR/desired.json" --json
measure "Before: ss -tulpn (raw table)"        ss -tulpn
measure "After:  infra-diff status ports"      "$BIN" status --target ports --json
