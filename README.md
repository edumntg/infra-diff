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

- **Compact Normalized Status (`status`):** Supports `systemd` (with fast D-Bus `--state=failed`), `docker`, `ports` (pure-Rust `/proc/net` parser with zero subprocess overhead), and `resources` (pure-Rust `/proc/loadavg`, `/proc/meminfo`, `statvfs` snapshot).
- **Single-Call Diagnosis (`diagnose`):** Concurrent `systemctl show`/`docker inspect` + `journalctl --system -b`/`docker logs` in one call.
- **Noise-Free Multi-Format Diff (`diff`):** Supports `json`, `yaml`/`yml`, `toml`, `ini`/`systemd`, and `env` files—stripping `managedFields`, `resourceVersion`, `uid`, `creationTimestamp`, `generation`, nulls, comments, and key-order noise (`0` = clean, `2` = drift).
- **Targeted Config Query & Dry-Run Patch (`query`, `patch`):** Read nested paths (`spec.containers[0].image`) or atomically `--set` / `--unset` keys with `--dry-run` semantic diff previews.

## v0.2 Speed Optimizations (v0.1 → v0.2)

`v0.2` replaces external `ss` subprocesses with a native pure-Rust `/proc/net/{tcp,tcp6,udp,udp6}` socket parser, adds in-place SIMD blanking of Kubernetes `"managedFields"` arrays prior to JSON parsing, replaces full-map flattening with zero-allocation recursive tree diffing on matching subtrees, parallelizes `diagnose` threads, and enables full LTO:

| Operation | `v0.1` Latency | `v0.2` Latency | Speedup |
| --- | --- | --- | --- |
| `infra-diff status --target ports --json` | 33.37 ms | **5.45 ms** | **6.12x faster** (+64.6% smaller JSON) |
| `infra-diff diff` (800 KB K8s cluster JSON with `managedFields`) | 6.86 ms | **2.94 ms** | **2.33x faster** |

## Benchmarks (Before vs. After)

### 1. Real-World Linux Host Benchmark (`systemd` / `journalctl` / `ss`)

Measured live using [`bench/benchmark_real.sh`](./bench/benchmark_real.sh) on a live Linux server:

| Task | Before (Raw CLI) | After (`infra-diff`) | Savings |
| --- | --- | --- | --- |
| Find failed services (`systemctl list-units --all` vs `status --unhealthy-only`) | 17 ms, ~4,606 tokens | **20 ms, ~114 tokens** | **97.5% fewer tokens (40.4x)** |
| Diagnose service (`systemctl show` + `journalctl` vs `diagnose`) | 1,434 ms, ~2,473 tokens | **93 ms, ~623 tokens** | **74.8% fewer tokens, 15.4x faster** |
| Listening ports (`ss -tulpn` vs `status --target ports --json`) | 40 ms, ~1,924 tokens | **44 ms, ~1,291 tokens** | **32.9% fewer tokens**, structured JSON |

### 2. Kubernetes Manifest Drift Benchmark

Measured using [`bench/benchmark.sh`](./bench/benchmark.sh) on a live Kubernetes Deployment JSON containing 60 `managedFields` entries vs. desired spec:

| Mode | Latency | Output Size | Est. Tokens (~4B/tok) | Savings |
| --- | --- | --- | --- | --- |
| Before: `diff -u` (raw K8s JSON) | 8 ms | 23,667 bytes | ~5,917 tokens | baseline |
| After: `infra-diff diff --json` | **6 ms** | **270 bytes** | **~68 tokens** | **98.9% fewer tokens (87.0x)** |

## Installation

Requires Rust (`rustc` / `cargo` 1.75+).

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
infra-diff query deploy.yaml --path spec.containers[0].image
infra-diff patch deploy.yaml --set spec.replicas=5 --dry-run --json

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
