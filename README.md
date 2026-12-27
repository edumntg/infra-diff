# infra-diff

**A declarative dry-run, diff, and compact state normalizer for infrastructure tools, built exclusively for AI agents in Rust.**

---

## Why This Exists

AI agents operating on servers, containers, and cloud infrastructure (`docker`, `kubectl`, `systemd`, `terraform`, `aws`) constantly struggle with human-oriented CLI output:

1. **Unparseable ASCII Tables:** Tools print wide, space-padded tables with truncated columns (`...`) that waste tokens and break naive parsing.
2. **Metadata Noise:** Raw YAML/JSON dumps from Kubernetes or cloud APIs are flooded with `managedFields`, timestamps, internal hashes, and default null fields.
3. **Unsafe Imperative Execution:** Agents often run mutating commands without a standardized pre-flight check, diff preview, or post-action health verification.

## The Solution

`infra-diff` acts as a unified, AI-native control plane wrapper over common infrastructure tools:

- **Schema-Normalized State:** Strips `managedFields`, empty defaults, and boilerplate, returning compact JSON/YAML focused strictly on health, endpoints, resource usage, and drift.
- **Mandatory Dry-Run & Drift Preview:** Standardizes `plan` / `diff` semantics across tools so agents always see *current state vs. desired state* before mutating anything.
- **Actionable Diagnostics:** Automatically correlates failing containers/pods/units with their last relevant error logs and exit codes in a single call—eliminating 4-5 round-trip `ps` -> `inspect` -> `logs` tool calls.

## Planned Interface

```bash
# Compact, noise-free status of containers, systemd units, or k8s pods
infra-diff status --target docker --json
infra-diff status --target k8s --namespace prod --unhealthy-only --json

# Single-call failure diagnosis (inspect + recent error logs)
infra-diff diagnose --target docker --name api-server --json

# Standardized dry-run diff before applying changes
infra-diff diff --target systemd --unit worker.service --file ./worker.service --json
```

## Why Rust

- **Single Static Ops Binary:** Ideal for SSH bastions, minimal Alpine/Debian containers, and production servers where installing Python or Node toolchains is undesirable.
- **Strict Type Safety & Fast Parsing:** `serde`, `tokio`, and native Unix socket clients (e.g., Docker socket) provide fast, predictable, low-memory operation.

## Roadmap

- [ ] **Phase 1 (MVP):** Compact `status` and single-call `diagnose` for Docker (via Unix socket/CLI) and `systemd` (`systemctl`/`journalctl`).
- [ ] **Phase 2:** Kubernetes (`kubectl` / kube-rs) state normalizer stripping boilerplate metadata and surfacing unhealthy workloads.
- [ ] **Phase 3:** Standardized `diff` / `apply` guardrails with automatic post-apply health checks and MCP server mode.
