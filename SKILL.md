---
name: infra-diff
description: Compact infrastructure status (systemd, docker, ports, host resources), single-call service diagnosis, config querying/patching, and noise-free declarative dry-run diffs (JSON, YAML, TOML, INI/systemd, ENV).
---

# infra-diff

Inspect live infrastructure, diagnose failures in one call, and query/diff/patch configs without metadata noise.

Use `patch --dry-run` before writing. Use `--output` for a separate review copy because serialization can change formatting.

## Commands

1. **Compact normalized status** (`systemd`, `docker`, `ports`, `resources`):
   ```bash
   infra-diff status --target systemd --unhealthy-only --json
   infra-diff status --target docker  --unhealthy-only --json
   infra-diff status --target ports   [--processes] --json
   infra-diff status --target resources --json
   ```
2. **Single-call failure diagnosis** (concurrent properties + recent logs):
   ```bash
   infra-diff diagnose --target systemd --name <unit> --lines 30 --json
   infra-diff diagnose --target docker  --name <container> --lines 30 --json
   ```
3. **Query a specific key/component in JSON, YAML, TOML, INI/systemd, or ENV**:
   ```bash
   infra-diff query <file> --path 'spec.containers[0].image' --json
   ```
4. **Noise-free declarative dry-run diff** (filters generated Kubernetes metadata only during comparison):
   ```bash
   infra-diff diff --current cur.yaml --desired des.yaml --json
   ```
5. **Atomic config patch with dry-run diff preview**:
   ```bash
   infra-diff patch <file> --set spec.replicas=4 --unset metadata.uid [--dry-run] --json
   ```

## Exit Codes

- `0`: Success (or no drift for `diff`).
- `1`: CLI/IO error.
- `2`: Drift detected by `diff` (`"has_drift": true`).
