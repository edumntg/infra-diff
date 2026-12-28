use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use infra_diff::diff::{
    diff_files, load_config_value, parse_format_str, parse_patch_literal, patch_file, query_value,
};
use infra_diff::inspect::{
    diagnose_docker, diagnose_systemd, status_docker, status_ports, status_resources,
    status_systemd,
};
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "infra-diff",
    version,
    about = "Declarative dry-run, semantic diff, and compact state normalizer for infrastructure tools"
)]
struct Cli {
    /// Emit machine-readable compact JSON
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Compact normalized status without ASCII table truncation
    Status {
        /// Target subsystem: systemd, docker, ports, or resources
        #[arg(long)]
        target: String,
        /// Only return unhealthy/failing services
        #[arg(long)]
        unhealthy_only: bool,
        /// Resolve owning PIDs/processes for `ports` via `ss -p` (slower than native /proc/net)
        #[arg(long)]
        processes: bool,
    },
    /// Single-call diagnosis combining state properties and recent logs
    Diagnose {
        /// Target subsystem: systemd or docker
        #[arg(long)]
        target: String,
        /// Unit or container name
        #[arg(long)]
        name: String,
        /// Number of recent log lines to include
        #[arg(long, default_value_t = 30)]
        lines: usize,
    },
    /// Declarative semantic dry-run diff stripping boilerplate metadata/noise
    Diff {
        #[arg(long)]
        current: PathBuf,
        #[arg(long)]
        desired: PathBuf,
        /// Format: auto, json, yaml, toml, ini, env
        #[arg(long, default_value = "auto")]
        format: String,
    },
    /// Query a specific nested dot/index path from a config file (json, yaml, toml, ini, env)
    Query {
        file: PathBuf,
        /// Dot/array path (e.g. spec.containers[0].image or Service.ExecStart)
        #[arg(long)]
        path: String,
        #[arg(long, default_value = "auto")]
        format: String,
    },
    /// Safely set or unset keys in a config file with semantic dry-run diff
    Patch {
        file: PathBuf,
        /// Key=Value pairs to set (repeatable, e.g. --set spec.replicas=4)
        #[arg(long = "set")]
        sets: Vec<String>,
        /// Keys to delete (repeatable, e.g. --unset metadata.annotations)
        #[arg(long = "unset")]
        unsets: Vec<String>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long, default_value = "auto")]
        format: String,
    },
}

fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(err) => {
            eprintln!("error: {:#}", err);
            std::process::exit(1);
        }
    }
}

fn run() -> Result<i32> {
    let cli = Cli::parse();
    let json = cli.json;
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());

    match cli.command {
        Commands::Status {
            target,
            unhealthy_only,
            processes,
        } => {
            let report = match target.to_ascii_lowercase().as_str() {
                "systemd" => status_systemd(unhealthy_only)?,
                "docker" => status_docker(unhealthy_only)?,
                "ports" => status_ports(processes)?,
                "resources" | "host" => status_resources()?,
                other => bail!(
                    "Unknown --target '{}'. Use systemd, docker, ports, or resources",
                    other
                ),
            };
            if json {
                serde_json::to_writer(&mut out, &report)?;
                writeln!(out)?;
            } else if let Some(r) = &report.resources {
                writeln!(
                    out,
                    "load={}/{}/{} mem={}MB/{}MB ({}%) disk_free={}GB/{}GB ({}%)",
                    r.load_1m,
                    r.load_5m,
                    r.load_15m,
                    r.mem_available_mb,
                    r.mem_total_mb,
                    r.mem_used_pct,
                    r.disk_root_free_gb,
                    r.disk_root_total_gb,
                    r.disk_root_used_pct
                )?;
            } else if !report.ports.is_empty() {
                for p in &report.ports {
                    if p.process.is_empty() {
                        writeln!(out, "{} {}", p.proto, p.local_addr)?;
                    } else {
                        writeln!(out, "{} {} {}", p.proto, p.local_addr, p.process)?;
                    }
                }
            } else {
                for s in &report.services {
                    let flag = if s.healthy { "OK" } else { "UNHEALTHY" };
                    writeln!(
                        out,
                        "[{}] {} ({}/{}) {}",
                        flag, s.name, s.state, s.sub_state, s.detail
                    )?;
                }
            }
            out.flush()?;
            Ok(0)
        }
        Commands::Diagnose {
            target,
            name,
            lines,
        } => {
            let report = match target.to_ascii_lowercase().as_str() {
                "systemd" => diagnose_systemd(&name, lines)?,
                "docker" => diagnose_docker(&name, lines)?,
                other => bail!("Unknown --target '{}'. Use systemd or docker", other),
            };
            if json {
                serde_json::to_writer(&mut out, &report)?;
                writeln!(out)?;
            } else {
                writeln!(out, "{} [{}] healthy={}", report.name, report.target, report.healthy)?;
                for (k, v) in &report.properties {
                    writeln!(out, "  {}={}", k, v)?;
                }
                if !report.recent_logs.is_empty() {
                    writeln!(out, "--- recent logs ---")?;
                    for l in &report.recent_logs {
                        writeln!(out, "{}", l)?;
                    }
                }
            }
            out.flush()?;
            Ok(0)
        }
        Commands::Diff {
            current,
            desired,
            format,
        } => {
            let fmt = parse_format_str(&format)?;
            let report = diff_files(&current, &desired, fmt)?;
            if json {
                serde_json::to_writer(&mut out, &report)?;
                writeln!(out)?;
            } else {
                writeln!(out, "{} ({})", report.summary, report.format)?;
                for (k, v) in &report.added {
                    writeln!(out, "  + {} = {}", k, v)?;
                }
                for ch in &report.changed {
                    writeln!(out, "  ~ {}: {} -> {}", ch.path, ch.before, ch.after)?;
                }
                for (k, v) in &report.removed {
                    writeln!(out, "  - {} = {}", k, v)?;
                }
            }
            out.flush()?;
            Ok(if report.has_drift { 2 } else { 0 })
        }
        Commands::Query { file, path, format } => {
            let fmt = parse_format_str(&format)?;
            let (_, val) = load_config_value(&file, fmt)?;
            let hit = query_value(&val, &path)?;
            if json {
                serde_json::to_writer(&mut out, hit)?;
                writeln!(out)?;
            } else if let Some(s) = hit.as_str() {
                writeln!(out, "{}", s)?;
            } else {
                serde_json::to_writer(&mut out, hit)?;
                writeln!(out)?;
            }
            out.flush()?;
            Ok(0)
        }
        Commands::Patch {
            file,
            sets,
            unsets,
            dry_run,
            output,
            format,
        } => {
            if sets.is_empty() && unsets.is_empty() {
                bail!("Provide at least one --set KEY=VAL or --unset KEY");
            }
            let fmt = parse_format_str(&format)?;
            let mut parsed_sets = Vec::with_capacity(sets.len());
            for kv in &sets {
                let Some((k, v)) = kv.split_once('=') else {
                    bail!("Invalid --set '{}': expected PATH=VALUE", kv);
                };
                parsed_sets.push((k.to_string(), parse_patch_literal(v)));
            }
            let report = patch_file(
                &file,
                fmt,
                &parsed_sets,
                &unsets,
                dry_run,
                output.as_deref(),
            )?;
            if json {
                serde_json::to_writer(&mut out, &report)?;
                writeln!(out)?;
            } else {
                writeln!(
                    out,
                    "committed={} dry_run={} ({})",
                    report.committed, report.dry_run, report.diff.summary
                )?;
            }
            out.flush()?;
            Ok(0)
        }
    }
}
