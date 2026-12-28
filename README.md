# infra-diff

**A declarative dry-run, semantic diff, and compact state normalizer for infrastructure tools, built exclusively for AI agents in Rust.**

> **For AI Agents:** See [`SKILL.md`](./SKILL.md) for compact, zero-fluff usage instructions.

---

## Why This Exists

AI agents operating on servers, containers, and cloud infrastructure (`systemd`, `docker`, `ss`, Kubernetes manifests) constantly struggle with human-oriented CLI output:

1. **Unparseable ASCII Tables:** Tools print wide, space-padded tables with truncated columns (`...`) that waste tokens and break naive parsing.
2. **Metadata Noise:** Live JSON/Kubernetes dumps are flooded with `managedFields`, `resourceVersion`, `uid`, and timestamps that obscure real configuration drift.
3. **Multi-Call Failure Triage:** Agents often run 3–4 sequential commands (`list-units` -> `show`/`inspect` -> `journalctl`/`logs`) just to diagnose one failing service.

## The Solution

`infra-diff` normalizes infrastructure inspection and drift detection into compact, deterministic JSON:

- **Compact Normalized Status (`status`):** Inspect `ports` and `resources` on Linux and macOS. Query `systemd` on Linux and `docker` where the Docker CLI is available.
- **Single-Call Diagnosis (`diagnose`):** Concurrent `systemctl show`/`docker inspect` + `journalctl --system -b`/`docker logs` in one call.
- **Noise-Free Multi-Format Diff (`diff`):** Supports `json`, `yaml`/`yml`, `toml`, `ini`/`systemd`, and `env` files with Kubernetes metadata normalization (`0` = clean, `2` = drift).
- **Targeted Config Query & Dry-Run Patch (`query`, `patch`):** Read nested paths (`spec.containers[0].image`) or atomically `--set` / `--unset` keys with `--dry-run` semantic diff previews.

## Current behavior

`diff` ignores server-generated keys only under Kubernetes `metadata` on resources with `apiVersion` and `kind`, including list items. Application fields and nulls remain significant. `query` and `patch` use the original data. Explicit metadata edits appear in the preview.

Repeated INI and systemd keys appear as ordered arrays and survive unrelated patches. Patches reserialize the document. Review a separate output file when comments or quoting matter. Linux uses `/proc` and `ss`. macOS uses `lsof`, `sysctl` and `vm_stat`, estimating available RAM from free, inactive and speculative pages. Service diagnosis still requires the corresponding host tools.

**Verification** · 10 tests passed on macOS and Linux. [Regression cases](tests/reliability.rs) · [CI runs](https://github.com/edumntg/infra-diff/actions/workflows/test.yml)

## Measuring output

The Kubernetes fixture produced 23,636 bytes with `diff -u` and 271 bytes in the structured drift report. The synthetic manifest includes Kubernetes metadata. Live service benchmarks require a Linux host with systemd, journalctl and ss.

These are sample output sizes from a macOS release build. The scripts use Python 3 to measure elapsed time and bytes, check exit codes and estimate tokens at four bytes each. Measure full tasks separately to evaluate cost or success rates. [Earlier measurements](https://github.com/edumntg/infra-diff/blob/6a9598968178e67fa3bc901e248ab645f143531b/README.md#benchmarks-before-vs-after)

## Installation

Requires a current stable Rust toolchain.

```bash
git clone https://github.com/edumntg/infra-diff.git
cd infra-diff

# Option A: install directly into Cargo's bin directory (~/.cargo/bin)
cargo install --path .

# Option B: build release binary and copy into PATH
cargo build --release
install -m 755 target/release/infra-diff ~/.local/bin/infra-diff

# Verify installation
infra-diff --version
```

## Usage

```bash
# Compact normalized status (systemd, docker, ports, host CPU/RAM/disk resources)
infra-diff status --target systemd --unhealthy-only --json
infra-diff status --target ports --json
infra-diff status --target resources --json

# Single-call service diagnosis
infra-diff diagnose --target systemd --name ssh.service --lines 20 --json

# Query or patch specific keys in JSON, YAML, TOML, INI/systemd, or ENV files
infra-diff query deploy.yaml --path 'spec.containers[0].image'
infra-diff patch deploy.yaml --set spec.replicas=5 --dry-run --json
infra-diff patch deploy.yaml --set spec.replicas=5 --output proposed.yaml --json

# Noise-free declarative dry-run diff (exit 0 = clean, exit 2 = drift)
infra-diff diff --current current.yaml --desired desired.yaml --json
```

## Testing & Verification

```bash
# Run integration tests (K8s noise stripping, INI/systemd diff, live host ports)
cargo test

# Quick live smoke test on this host
infra-diff status --target ports --json
infra-diff status --target systemd --unhealthy-only --json

# Run reproducible benchmarks (K8s manifest drift + live Linux systemd/journalctl/ss)
./bench/benchmark.sh
./bench/benchmark_real.sh
```

## Integrating with AI Agents & Harnesses

### 1. Skills-Compatible Agents (Antigravity, Claude Code, Codex CLI)

Install [`SKILL.md`](./SKILL.md) into your agent's skills directory once `infra-diff` is on `PATH`:

```bash
# Antigravity
mkdir -p ~/.gemini/antigravity/skills/infra-diff && cp SKILL.md ~/.gemini/antigravity/skills/infra-diff/

# Claude Code
mkdir -p ~/.claude/skills/infra-diff && cp SKILL.md ~/.claude/skills/infra-diff/

# Codex CLI
mkdir -p ~/.codex/skills/infra-diff && cp SKILL.md ~/.codex/skills/infra-diff/
```

### 2. Instruction-File Harnesses (`AGENTS.md`, `CLAUDE.md`, Cursor, Windsurf, Cline)

```markdown
- Use `infra-diff status --target <systemd|docker|ports> --unhealthy-only --json` instead of raw `systemctl`/`docker ps`/`ss`.
- Use `infra-diff diagnose --target <systemd|docker> --name <name> --json` for single-call failure triage.
- Run `infra-diff diff --current <file> --desired <file> --json` as a dry-run drift check before mutating configs.
```

### 3. Custom Ops Agent Harnesses

```python
import json, subprocess

def check_drift(current: str, desired: str) -> tuple[bool, dict]:
    res = subprocess.run(
        ["infra-diff", "diff", "--current", current, "--desired", desired, "--json"],
        capture_output=True, text=True,
    )
    # Exit code 0 = no drift, 2 = drift detected, 1 = error
    if res.returncode not in (0, 2):
        raise RuntimeError(res.stderr)
    return (res.returncode == 2, json.loads(res.stdout))
```
