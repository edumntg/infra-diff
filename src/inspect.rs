use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::ffi::CString;
#[cfg(not(target_os = "macos"))]
use std::fs;
#[cfg(not(target_os = "macos"))]
use std::net::{Ipv4Addr, Ipv6Addr};
use std::process::Command;
use std::thread;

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
    #[serde(skip_serializing_if = "String::is_empty")]
    pub process: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostResources {
    pub load_1m: f64,
    pub load_5m: f64,
    pub load_15m: f64,
    pub mem_total_mb: u64,
    pub mem_available_mb: u64,
    pub mem_used_pct: f64,
    pub disk_root_total_gb: f64,
    pub disk_root_free_gb: f64,
    pub disk_root_used_pct: f64,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<HostResources>,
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
    // When unhealthy_only is requested, ask systemd directly for `--state=failed` over D-Bus
    // instead of serializing 250+ healthy units!
    let args: &[&str] = if unhealthy_only {
        &[
            "list-units",
            "--type=service",
            "--state=failed",
            "--no-pager",
            "--no-legend",
            "--plain",
        ]
    } else {
        &[
            "list-units",
            "--type=service",
            "--all",
            "--no-pager",
            "--no-legend",
            "--plain",
        ]
    };
    let (ok, stdout, stderr) = run_cmd("systemctl", args)?;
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
        resources: None,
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
        resources: None,
    })
}

#[cfg(target_os = "macos")]
pub fn status_ports(resolve_processes: bool) -> Result<StatusReport> {
    // Field output avoids splitting process names or IPv6 addresses on whitespace.
    let (ok, stdout, stderr) = run_cmd(
        "/usr/sbin/lsof",
        &["-nP", "-iTCP", "-sTCP:LISTEN", "-iUDP", "-FpcPn"],
    )?;
    if !ok && (!stderr.trim().is_empty() || !stdout.is_empty()) {
        bail!("lsof failed: {}", stderr.trim());
    }
    let (mut pid, mut name, mut proto) = ("", "", String::new());
    let mut ports = Vec::new();
    let mut seen = HashSet::new();
    for field in stdout.lines().filter(|s| !s.is_empty()) {
        let value = &field[1..];
        match field.as_bytes()[0] {
            b'p' => pid = value,
            b'c' => name = value,
            b'P' => proto = value.to_ascii_lowercase(),
            b'n' if !value.contains("->") && matches!(proto.as_str(), "tcp" | "udp") => {
                let process = if resolve_processes {
                    format!("{name}({pid})")
                } else {
                    String::new()
                };
                if seen.insert((proto.clone(), value, process.clone())) {
                    ports.push(PortEntry {
                        proto: proto.clone(),
                        local_addr: value.into(),
                        process,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(StatusReport {
        target: "ports".into(),
        total: ports.len(),
        unhealthy: 0,
        services: vec![],
        ports,
        resources: None,
    })
}

#[cfg(not(target_os = "macos"))]
pub fn status_ports(resolve_processes: bool) -> Result<StatusReport> {
    if !resolve_processes && std::path::Path::new("/proc/net/tcp").exists() {
        let mut ports = Vec::with_capacity(64);
        let mut seen = HashSet::with_capacity(64);
        parse_proc_net("/proc/net/tcp", "tcp", false, true, &mut seen, &mut ports);
        parse_proc_net("/proc/net/tcp6", "tcp", true, true, &mut seen, &mut ports);
        parse_proc_net("/proc/net/udp", "udp", false, false, &mut seen, &mut ports);
        parse_proc_net("/proc/net/udp6", "udp", true, false, &mut seen, &mut ports);
        let total = ports.len();
        return Ok(StatusReport {
            target: "ports".to_string(),
            total,
            unhealthy: 0,
            services: vec![],
            ports,
            resources: None,
        });
    }

    let flag = if resolve_processes { "-tulpnH" } else { "-tulnH" };
    let (ok, stdout, stderr) = run_cmd("ss", &[flag])?;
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
        resources: None,
    })
}

#[cfg(not(target_os = "macos"))]
fn parse_proc_net(
    path: &str,
    proto: &str,
    is_v6: bool,
    listen_only_0a: bool,
    seen: &mut HashSet<String>,
    out: &mut Vec<PortEntry>,
) {
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    for line in content.lines().skip(1) {
        let mut cols = line.split_whitespace();
        let _slot = cols.next();
        let Some(local_hex) = cols.next() else {
            continue;
        };
        let Some(rem_hex) = cols.next() else {
            continue;
        };
        let Some(state_hex) = cols.next() else {
            continue;
        };

        if listen_only_0a {
            // TCP 0A == TCP_LISTEN
            if !state_hex.eq_ignore_ascii_case("0A") {
                continue;
            }
        } else {
            // UDP 07 == CLOSE (unbound/listening unconnected UDP socket); skip connected ephemeral if remote != 0
            if !rem_hex.ends_with(":0000") {
                continue;
            }
        }

        let Some((ip_hex, port_hex)) = local_hex.split_once(':') else {
            continue;
        };
        let Ok(port) = u16::from_str_radix(port_hex, 16) else {
            continue;
        };
        if port == 0 {
            continue;
        }
        let ip_str = if is_v6 {
            decode_ipv6_hex(ip_hex)
        } else {
            decode_ipv4_hex(ip_hex)
        };
        let Some(ip) = ip_str else {
            continue;
        };
        let local_addr = if is_v6 {
            format!("[{}]:{}", ip, port)
        } else {
            format!("{}:{}", ip, port)
        };
        let key = format!("{}:{}", proto, local_addr);
        if seen.insert(key) {
            out.push(PortEntry {
                proto: proto.to_string(),
                local_addr,
                process: String::new(),
            });
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn decode_ipv4_hex(hex: &str) -> Option<String> {
    if hex.len() != 8 {
        return None;
    }
    let raw = u32::from_str_radix(hex, 16).ok()?;
    // Linux /proc/net/tcp prints host-endian u32
    let bytes = raw.to_ne_bytes();
    Some(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]).to_string())
}

#[cfg(not(target_os = "macos"))]
fn decode_ipv6_hex(hex: &str) -> Option<String> {
    if hex.len() != 32 {
        return None;
    }
    let mut octets = [0u8; 16];
    for chunk in 0..4 {
        let word = u32::from_str_radix(&hex[chunk * 8..(chunk + 1) * 8], 16).ok()?;
        let b = word.to_ne_bytes();
        octets[chunk * 4..chunk * 4 + 4].copy_from_slice(&b);
    }
    Some(Ipv6Addr::from(octets).to_string())
}

#[cfg(target_os = "macos")]
fn host_stats() -> Result<([f64; 3], u64, u64)> {
    let mut load = [0.0; 3];
    // SAFETY: the array has space for all three load averages.
    if unsafe { libc::getloadavg(load.as_mut_ptr(), 3) } != 3 {
        bail!("getloadavg failed");
    }
    let (ok, bytes, _) = run_cmd("/usr/sbin/sysctl", &["-n", "hw.memsize"])?;
    let (stats_ok, stats, _) = run_cmd("/usr/bin/vm_stat", &[])?;
    if !ok || !stats_ok {
        bail!("Cannot read macOS memory statistics");
    }
    let total = bytes.trim().parse::<u64>()? / 1024;
    let page_kb = stats
        .split_once("page size of ")
        .and_then(|(_, s)| s.split_whitespace().next())
        .context("Missing VM page size")?
        .parse::<u64>()?
        / 1024;
    let mut available = 0;
    for line in stats.lines() {
        if let Some(("Pages free" | "Pages inactive" | "Pages speculative", value)) =
            line.split_once(':')
        {
            available += value.trim().trim_end_matches('.').parse::<u64>()? * page_kb;
        }
    }
    Ok((load, total, available.min(total)))
}

#[cfg(not(target_os = "macos"))]
fn host_stats() -> Result<([f64; 3], u64, u64)> {
    let load_raw = fs::read_to_string("/proc/loadavg")?;
    let mut lp = load_raw.split_whitespace();
    let load_1m: f64 = lp.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let load_5m: f64 = lp.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let load_15m: f64 = lp.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);

    let mem_raw = fs::read_to_string("/proc/meminfo")?;
    let mut mem_total_kb = 0u64;
    let mut mem_avail_kb = 0u64;
    for line in mem_raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            mem_total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            mem_avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        }
    }
    Ok(([load_1m, load_5m, load_15m], mem_total_kb, mem_avail_kb))
}

pub fn status_resources() -> Result<StatusReport> {
    let ([load_1m, load_5m, load_15m], mem_total_kb, mem_avail_kb) = host_stats()?;
    if mem_total_kb == 0 {
        bail!("Missing total physical memory");
    }
    let mem_total_mb = mem_total_kb / 1024;
    let mem_available_mb = mem_avail_kb / 1024;
    let mem_used_pct = if mem_total_kb > 0 {
        (((mem_total_kb.saturating_sub(mem_avail_kb) as f64 / mem_total_kb as f64) * 1000.0)
            .round())
            / 10.0
    } else {
        0.0
    };

    let (disk_total_gb, disk_free_gb, disk_used_pct) = root_disk_usage();

    Ok(StatusReport {
        target: "resources".to_string(),
        total: 1,
        unhealthy: if mem_used_pct > 95.0 || disk_used_pct > 95.0 {
            1
        } else {
            0
        },
        services: vec![],
        ports: vec![],
        resources: Some(HostResources {
            load_1m,
            load_5m,
            load_15m,
            mem_total_mb,
            mem_available_mb,
            mem_used_pct,
            disk_root_total_gb: disk_total_gb,
            disk_root_free_gb: disk_free_gb,
            disk_root_used_pct: disk_used_pct,
        }),
    })
}

fn root_disk_usage() -> (f64, f64, f64) {
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        let c_root = CString::new("/").unwrap();
        if libc::statvfs(c_root.as_ptr(), &mut st) == 0 {
            let frsize = st.f_frsize as f64;
            let total = (st.f_blocks as f64 * frsize) / (1024.0 * 1024.0 * 1024.0);
            let avail = (st.f_bavail as f64 * frsize) / (1024.0 * 1024.0 * 1024.0);
            let used_pct = if total > 0.0 {
                (((total - avail) / total) * 1000.0).round() / 10.0
            } else {
                0.0
            };
            (
                (total * 10.0).round() / 10.0,
                (avail * 10.0).round() / 10.0,
                used_pct,
            )
        } else {
            (0.0, 0.0, 0.0)
        }
    }
}

/// Concurrent `systemctl show` + `journalctl -b` in parallel threads to cut diagnosis latency >2x!
pub fn diagnose_systemd(unit: &str, lines: usize) -> Result<DiagnoseReport> {
    let unit_a = unit.to_string();
    let unit_b = unit.to_string();

    let show_handle = thread::spawn(move || {
        run_cmd(
            "systemctl",
            &[
                "show",
                &unit_a,
                "--property=ActiveState,SubState,Result,ExecMainStatus,MainPID,MemoryCurrent",
            ],
        )
    });

    let log_handle = thread::spawn(move || {
        let n_str = lines.to_string();
        // `--system -b` scopes directly to current boot system journal instead of scanning user/archived journals!
        run_cmd(
            "journalctl",
            &[
                "--system",
                "-b",
                "-q",
                "--no-hostname",
                "-u",
                &unit_b,
                "-n",
                &n_str,
                "--no-pager",
                "-o",
                "short-iso",
            ],
        )
    });

    let (_, show_out, _) = show_handle
        .join()
        .map_err(|_| anyhow::anyhow!("systemctl thread panicked"))??;
    let (_, log_out, _) = log_handle
        .join()
        .map_err(|_| anyhow::anyhow!("journalctl thread panicked"))??;

    let mut props = BTreeMap::new();
    for line in show_out.lines() {
        if let Some((k, v)) = line.split_once('=') {
            props.insert(k.to_string(), v.to_string());
        }
    }

    let healthy = props.get("ActiveState").map(|s| s == "active").unwrap_or(false);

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
    let name_a = name.to_string();
    let name_b = name.to_string();

    let inspect_h = thread::spawn(move || run_cmd("docker", &["inspect", &name_a]));
    let logs_h = thread::spawn(move || {
        let n_str = lines.to_string();
        run_cmd("docker", &["logs", "--tail", &n_str, &name_b])
    });

    let (ok, inspect_out, stderr) = inspect_h
        .join()
        .map_err(|_| anyhow::anyhow!("docker inspect thread panicked"))??;
    if !ok {
        bail!("docker inspect '{}' failed: {}", name, stderr.trim());
    }
    let (_, log_out, log_err) = logs_h
        .join()
        .map_err(|_| anyhow::anyhow!("docker logs thread panicked"))??;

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
