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

- **Compact Normalized Status (`status`):** Supports `systemd`, `docker`, and `ports` (`ss`) with `--unhealthy-only` filtering and zero ASCII padding.
- **Single-Call Diagnosis (`diagnose`):** Combines service/container state properties and recent logs in one call.
- **Noise-Free Declarative Dry-Run Diff (`diff`):** Strips `managedFields`, `resourceVersion`, `uid`, `creationTimestamp`, `generation`, null defaults, and comment/key-order noise across `json`, `ini`/`systemd`, and `env` files. Exits `0` on clean state, `2` on drift.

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

## Usage

```bash
cargo build --release

# Compact normalized status
infra-diff status --target systemd --unhealthy-only --json
infra-diff status --target ports --json

# Single-call service diagnosis
infra-diff diagnose --target systemd --name ssh.service --lines 20 --json

# Noise-free declarative dry-run diff (exit 0 = clean, exit 2 = drift)
infra-diff diff --current current.json --desired desired.json --json
```

## Testing

```bash
cargo test
./bench/benchmark.sh
./bench/benchmark_real.sh
```
