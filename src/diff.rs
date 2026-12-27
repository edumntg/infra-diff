use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const NOISE_KEYS: &[&str] = &[
    "managedFields",
    "resourceVersion",
    "uid",
    "creationTimestamp",
    "generation",
    "selfLink",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFormat {
    Auto,
    Json,
    Ini,
    Env,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DriftChange {
    pub path: String,
    pub before: Value,
    pub after: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffReport {
    pub format: String,
    pub has_drift: bool,
    pub added: BTreeMap<String, Value>,
    pub removed: BTreeMap<String, Value>,
    pub changed: Vec<DriftChange>,
    pub summary: String,
}

pub fn detect_format(path: &Path, explicit: ConfigFormat) -> ConfigFormat {
    if explicit != ConfigFormat::Auto {
        return explicit;
    }
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "json" => ConfigFormat::Json,
        "env" => ConfigFormat::Env,
        "ini" | "service" | "conf" | "cfg" | "unit" => ConfigFormat::Ini,
        _ => ConfigFormat::Json,
    }
}

pub fn diff_files(current_path: &Path, desired_path: &Path, fmt: ConfigFormat) -> Result<DiffReport> {
    let resolved = detect_format(desired_path, fmt);
    let cur_raw = fs::read_to_string(current_path)
        .with_context(|| format!("Failed to read '{}'", current_path.display()))?;
    let des_raw = fs::read_to_string(desired_path)
        .with_context(|| format!("Failed to read '{}'", desired_path.display()))?;

    let (fmt_name, cur_val, des_val) = match resolved {
        ConfigFormat::Json | ConfigFormat::Auto => {
            let mut c: Value = serde_json::from_str(&cur_raw)
                .with_context(|| format!("Invalid JSON in '{}'", current_path.display()))?;
            let mut d: Value = serde_json::from_str(&des_raw)
                .with_context(|| format!("Invalid JSON in '{}'", desired_path.display()))?;
            strip_noise(&mut c);
            strip_noise(&mut d);
            ("json", c, d)
        }
        ConfigFormat::Ini => ("ini", parse_ini(&cur_raw), parse_ini(&des_raw)),
        ConfigFormat::Env => ("env", parse_env(&cur_raw), parse_env(&des_raw)),
    };

    let mut cur_flat = BTreeMap::new();
    let mut des_flat = BTreeMap::new();
    flatten("", &cur_val, &mut cur_flat);
    flatten("", &des_val, &mut des_flat);

    let mut added = BTreeMap::new();
    let mut removed = BTreeMap::new();
    let mut changed = Vec::new();

    for (k, dv) in &des_flat {
        match cur_flat.get(k) {
            None => {
                added.insert(k.clone(), dv.clone());
            }
            Some(cv) if cv != dv => {
                changed.push(DriftChange {
                    path: k.clone(),
                    before: cv.clone(),
                    after: dv.clone(),
                });
            }
            _ => {}
        }
    }

    for (k, cv) in &cur_flat {
        if !des_flat.contains_key(k) {
            removed.insert(k.clone(), cv.clone());
        }
    }

    let has_drift = !added.is_empty() || !removed.is_empty() || !changed.is_empty();
    let summary = if has_drift {
        format!(
            "+{} added, ~{} changed, -{} removed",
            added.len(),
            changed.len(),
            removed.len()
        )
    } else {
        "no drift".to_string()
    };

    Ok(DiffReport {
        format: fmt_name.to_string(),
        has_drift,
        added,
        removed,
        changed,
        summary,
    })
}

pub fn strip_noise(val: &mut Value) {
    match val {
        Value::Object(map) => {
            for k in NOISE_KEYS {
                map.remove(*k);
            }
            map.retain(|_, v| !v.is_null());
            for v in map.values_mut() {
                strip_noise(v);
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                strip_noise(item);
            }
        }
        _ => {}
    }
}

fn flatten(prefix: &str, val: &Value, out: &mut BTreeMap<String, Value>) {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{}.{}", prefix, k)
                };
                flatten(&next, v, out);
            }
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                let next = format!("{}[{}]", prefix, i);
                flatten(&next, v, out);
            }
        }
        _ => {
            out.insert(prefix.to_string(), val.clone());
        }
    }
}

fn parse_ini(input: &str) -> Value {
    let mut sections: Map<String, Value> = Map::new();
    let mut current_sec = "default".to_string();

    for line in input.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with(';') {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            current_sec = t[1..t.len() - 1].trim().to_string();
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let entry = sections
                .entry(current_sec.clone())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(sec_map) = entry {
                sec_map.insert(k.trim().to_string(), Value::String(v.trim().to_string()));
            }
        }
    }
    Value::Object(sections)
}

fn parse_env(input: &str) -> Value {
    let mut map: Map<String, Value> = Map::new();
    for line in input.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let t = t.strip_prefix("export ").unwrap_or(t);
        if let Some((k, v)) = t.split_once('=') {
            let cleaned_v = v.trim().trim_matches('"').trim_matches('\'');
            map.insert(k.trim().to_string(), Value::String(cleaned_v.to_string()));
        }
    }
    Value::Object(map)
}

pub fn parse_format_str(s: &str) -> Result<ConfigFormat> {
    match s.to_ascii_lowercase().as_str() {
        "auto" => Ok(ConfigFormat::Auto),
        "json" => Ok(ConfigFormat::Json),
        "ini" | "systemd" => Ok(ConfigFormat::Ini),
        "env" => Ok(ConfigFormat::Env),
        other => bail!("Unsupported format '{}'. Use auto, json, ini, or env", other),
    }
}
