use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub name: String,
    pub state: String,
    pub sub_state: String,
    pub healthy: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortEntry {
    pub proto: String,
    pub local_addr: String,
    pub process: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusReport {
    pub target: String,
    pub total: usize,
    pub unhealthy: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<ServiceStatus>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<PortEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnoseReport {
    pub target: String,
    pub name: String,
    pub healthy: bool,
    pub properties: BTreeMap<String, String>,
    pub recent_logs: Vec<String>,
}

fn run_cmd(bin: &str, args: &[&str]) -> Result<(bool, String, String)> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .with_context(|| format!("Failed to execute '{}'", bin))?;
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

pub fn status_systemd(unhealthy_only: bool) -> Result<StatusReport> {
    let (ok, stdout, stderr) = run_cmd(
        "systemctl",
        &[
            "list-units",
            "--type=service",
            "--all",
            "--no-pager",
            "--no-legend",
            "--plain",
        ],
    )?;
    if !ok && stdout.trim().is_empty() {
        bail!("systemctl failed: {}", stderr.trim());
    }

    let mut services = Vec::new();
    let mut unhealthy = 0usize;

    for line in stdout.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let name = parts[0].to_string();
        let active = parts[2].to_string();
        let sub = parts[3].to_string();
        let desc = parts[4..].join(" ");
        let healthy = active != "failed" && sub != "failed";
        if !healthy {
            unhealthy += 1;
        }
        if unhealthy_only && healthy {
            continue;
        }
        services.push(ServiceStatus {
            name,
            state: active,
            sub_state: sub,
            healthy,
            detail: desc,
        });
    }

    let total = services.len();
    Ok(StatusReport {
        target: "systemd".to_string(),
        total,
        unhealthy,
        services,
        ports: vec![],
    })
}

pub fn status_docker(unhealthy_only: bool) -> Result<StatusReport> {
    let (ok, stdout, stderr) = run_cmd("docker", &["ps", "-a", "--format", "{{json .}}"])?;
    if !ok {
        bail!("docker ps failed: {}", stderr.trim());
    }

    let mut services = Vec::new();
    let mut unhealthy = 0usize;

    for line in stdout.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let name = v["Names"].as_str().unwrap_or("").to_string();
        let state = v["State"].as_str().unwrap_or("").to_string();
        let status = v["Status"].as_str().unwrap_or("").to_string();
        let image = v["Image"].as_str().unwrap_or("").to_string();
        let healthy = state == "running" && !status.to_ascii_lowercase().contains("unhealthy");
        if !healthy {
            unhealthy += 1;
        }
        if unhealthy_only && healthy {
            continue;
        }
        services.push(ServiceStatus {
            name,
            state,
            sub_state: status,
            healthy,
            detail: image,
        });
    }

    let total = services.len();
    Ok(StatusReport {
        target: "docker".to_string(),
        total,
        unhealthy,
        services,
        ports: vec![],
    })
}

pub fn status_ports() -> Result<StatusReport> {
    let (ok, stdout, stderr) = run_cmd("ss", &["-tulpnH"])?;
    if !ok {
        bail!("ss failed: {}", stderr.trim());
    }

    let mut ports = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 5 {
            continue;
        }
        let proto = parts[0].to_string();
        let local_addr = parts[4].to_string();
        let process = if parts.len() >= 7 {
            parts[6..].join(" ")
        } else {
            String::new()
        };
        ports.push(PortEntry {
            proto,
            local_addr,
            process,
        });
    }

    let total = ports.len();
    Ok(StatusReport {
        target: "ports".to_string(),
        total,
        unhealthy: 0,
        services: vec![],
        ports,
    })
}

pub fn diagnose_systemd(unit: &str, lines: usize) -> Result<DiagnoseReport> {
    let (_, show_out, _) = run_cmd(
        "systemctl",
        &[
            "show",
            unit,
            "--property=ActiveState,SubState,Result,ExecMainStatus,MainPID,MemoryCurrent",
        ],
    )?;

    let mut props = BTreeMap::new();
    for line in show_out.lines() {
        if let Some((k, v)) = line.split_once('=') {
            props.insert(k.to_string(), v.to_string());
        }
    }

    let healthy = props.get("ActiveState").map(|s| s == "active").unwrap_or(false);

    let n_str = lines.to_string();
    let (_, log_out, _) = run_cmd(
        "journalctl",
        &["-u", unit, "-n", &n_str, "--no-pager", "-o", "short-iso"],
    )?;

    let recent_logs: Vec<String> = log_out
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.to_string())
        .collect();

    Ok(DiagnoseReport {
        target: "systemd".to_string(),
        name: unit.to_string(),
        healthy,
        properties: props,
        recent_logs,
    })
}

pub fn diagnose_docker(name: &str, lines: usize) -> Result<DiagnoseReport> {
    let (ok, inspect_out, stderr) = run_cmd("docker", &["inspect", name])?;
    if !ok {
        bail!("docker inspect '{}' failed: {}", name, stderr.trim());
    }

    let mut props = BTreeMap::new();
    let mut healthy = false;
    if let Ok(arr) = serde_json::from_str::<serde_json::Value>(&inspect_out) {
        if let Some(obj) = arr.get(0) {
            let status = obj["State"]["Status"].as_str().unwrap_or("").to_string();
            let exit_code = obj["State"]["ExitCode"].to_string();
            let oom = obj["State"]["OOMKilled"].to_string();
            let image = obj["Config"]["Image"].as_str().unwrap_or("").to_string();
            healthy = status == "running" && oom != "true";
            props.insert("Status".into(), status);
            props.insert("ExitCode".into(), exit_code);
            props.insert("OOMKilled".into(), oom);
            props.insert("Image".into(), image);
        }
    }

    let n_str = lines.to_string();
    let (_, log_out, log_err) = run_cmd("docker", &["logs", "--tail", &n_str, name])?;
    let recent_logs: Vec<String> = format!("{}\n{}", log_out, log_err)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.to_string())
        .collect();

    Ok(DiagnoseReport {
        target: "docker".to_string(),
        name: name.to_string(),
        healthy,
        properties: props,
        recent_logs,
    })
}
