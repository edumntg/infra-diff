---
name: infra-diff
description: Compact infrastructure state normalizer, single-call service diagnoser, and noise-free declarative dry-run diff tool for AI agents. Use instead of parsing ASCII tables from systemctl/docker/ss or raw Kubernetes/config JSON dumps.
---

# infra-diff

Normalize infrastructure state, diagnose failing services in one call, and compute noise-free declarative diffs.

## Commands

1. **Compact normalized status** (no ASCII table truncation):
   ```bash
   infra-diff status --target systemd [--unhealthy-only] --json
   infra-diff status --target docker [--unhealthy-only] --json
   infra-diff status --target ports --json
   ```
2. **Single-call failure diagnosis** (status/properties + recent error logs in one call):
   ```bash
   infra-diff diagnose --target systemd --name <unit> --lines 30 --json
   infra-diff diagnose --target docker  --name <container> --lines 30 --json
   ```
3. **Declarative semantic dry-run diff** (strips `managedFields`, `resourceVersion`, `uid`, timestamps, comments, and key-order noise):
   ```bash
   infra-diff diff --current current.json --desired desired.json [--format auto|json|ini|env] --json
   ```

## Exit Codes

- `0`: Success (or no drift for `diff`).
- `1`: Operational/CLI error.
- `2`: Drift detected by `diff` (`"has_drift": true`).
