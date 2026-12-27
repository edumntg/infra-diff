use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use infra_diff::diff::{diff_files, parse_format_str};
use infra_diff::inspect::{
    diagnose_docker, diagnose_systemd, status_docker, status_ports, status_systemd,
};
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
        /// Target subsystem: systemd, docker, or ports
        #[arg(long)]
        target: String,
        /// Only return unhealthy/failing services
        #[arg(long)]
        unhealthy_only: bool,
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
        /// Format: auto, json, ini, env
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

    match cli.command {
        Commands::Status {
            target,
            unhealthy_only,
        } => {
            let report = match target.to_ascii_lowercase().as_str() {
                "systemd" => status_systemd(unhealthy_only)?,
                "docker" => status_docker(unhealthy_only)?,
                "ports" => status_ports()?,
                other => bail!("Unknown --target '{}'. Use systemd, docker, or ports", other),
            };
            if json {
                println!("{}", serde_json::to_string(&report)?);
            } else if !report.ports.is_empty() {
                for p in &report.ports {
                    println!("{} {} {}", p.proto, p.local_addr, p.process);
                }
            } else {
                for s in &report.services {
                    let flag = if s.healthy { "OK" } else { "UNHEALTHY" };
                    println!("[{}] {} ({}/{}) {}", flag, s.name, s.state, s.sub_state, s.detail);
                }
            }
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
                println!("{}", serde_json::to_string(&report)?);
            } else {
                println!("{} [{}] healthy={}", report.name, report.target, report.healthy);
                for (k, v) in &report.properties {
                    println!("  {}={}", k, v);
                }
                if !report.recent_logs.is_empty() {
                    println!("--- recent logs ---");
                    for l in &report.recent_logs {
                        println!("{}", l);
                    }
                }
            }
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
                println!("{}", serde_json::to_string(&report)?);
            } else {
                println!("{} ({})", report.summary, report.format);
                for (k, v) in &report.added {
                    println!("  + {} = {}", k, v);
                }
                for ch in &report.changed {
                    println!("  ~ {}: {} -> {}", ch.path, ch.before, ch.after);
                }
                for (k, v) in &report.removed {
                    println!("  - {} = {}", k, v);
                }
            }
            Ok(if report.has_drift { 2 } else { 0 })
        }
    }
}
