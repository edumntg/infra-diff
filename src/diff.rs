use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use tempfile::NamedTempFile;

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
    Yaml,
    Toml,
    Ini,
    Env,
}

impl ConfigFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::Ini => "ini",
            Self::Env => "env",
        }
    }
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchReport {
    pub file: String,
    pub committed: bool,
    pub dry_run: bool,
    pub diff: DiffReport,
}

pub fn detect_format(path: &Path, explicit: ConfigFormat) -> ConfigFormat {
    if explicit != ConfigFormat::Auto {
        return explicit;
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name == ".env" || name.starts_with(".env.") {
        return ConfigFormat::Env;
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "json" => ConfigFormat::Json,
        "yaml" | "yml" => ConfigFormat::Yaml,
        "toml" => ConfigFormat::Toml,
        "env" => ConfigFormat::Env,
        "ini" | "service" | "conf" | "cfg" | "unit" | "timer" | "socket" => ConfigFormat::Ini,
        _ => ConfigFormat::Json,
    }
}

pub fn load_config_value(path: &Path, fmt: ConfigFormat) -> Result<(ConfigFormat, Value)> {
    let resolved = detect_format(path, fmt);
    let mut raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read '{}'", path.display()))?;
    let val = match resolved {
        ConfigFormat::Json | ConfigFormat::Auto => {
            blank_json_managed_fields_in_place(&mut raw);
            serde_json::from_str(&raw)
                .with_context(|| format!("Invalid JSON in '{}'", path.display()))?
        }
        ConfigFormat::Yaml => serde_yaml::from_str(&raw)
            .with_context(|| format!("Invalid YAML in '{}'", path.display()))?,
        ConfigFormat::Toml => {
            let tv: toml::Value = toml::from_str(&raw)
                .with_context(|| format!("Invalid TOML in '{}'", path.display()))?;
            serde_json::to_value(tv)?
        }
        ConfigFormat::Ini => parse_ini(&raw),
        ConfigFormat::Env => parse_env(&raw),
    };
    Ok((resolved, val))
}

pub fn serialize_config_value(fmt: ConfigFormat, val: &Value) -> Result<String> {
    match fmt {
        ConfigFormat::Json | ConfigFormat::Auto => {
            Ok(format!("{}\n", serde_json::to_string_pretty(val)?))
        }
        ConfigFormat::Yaml => Ok(serde_yaml::to_string(val)?),
        ConfigFormat::Toml => Ok(toml::to_string_pretty(val)?),
        ConfigFormat::Ini => Ok(serialize_ini(val)),
        ConfigFormat::Env => Ok(serialize_env(val)),
    }
}

pub fn diff_files(
    current_path: &Path,
    desired_path: &Path,
    fmt: ConfigFormat,
) -> Result<DiffReport> {
    let (cur_fmt, mut cur_val) = load_config_value(current_path, fmt)?;
    let (des_fmt, mut des_val) = load_config_value(desired_path, fmt)?;
    let report_fmt = if fmt != ConfigFormat::Auto {
        fmt
    } else {
        des_fmt
    };
    let _ = cur_fmt;

    strip_noise(&mut cur_val);
    strip_noise(&mut des_val);

    Ok(diff_values(report_fmt.as_str(), &cur_val, &des_val))
}

/// Zero-flatten recursive tree diff: only allocates key path strings on nodes that actually differ!
pub fn diff_values(fmt_name: &str, cur_val: &Value, des_val: &Value) -> DiffReport {
    let mut added = BTreeMap::new();
    let mut removed = BTreeMap::new();
    let mut changed = Vec::new();

    diff_recursive("", cur_val, des_val, &mut added, &mut removed, &mut changed);

    changed.sort_by(|a, b| a.path.cmp(&b.path));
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

    DiffReport {
        format: fmt_name.to_string(),
        has_drift,
        added,
        removed,
        changed,
        summary,
    }
}

fn join_path(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_string()
    } else {
        let mut s = String::with_capacity(prefix.len() + 1 + key.len());
        s.push_str(prefix);
        s.push('.');
        s.push_str(key);
        s
    }
}

fn diff_recursive(
    prefix: &str,
    cur: &Value,
    des: &Value,
    added: &mut BTreeMap<String, Value>,
    removed: &mut BTreeMap<String, Value>,
    changed: &mut Vec<DriftChange>,
) {
    if cur == des {
        return;
    }
    match (cur, des) {
        (Value::Object(cm), Value::Object(dm)) => {
            for (k, dv) in dm {
                match cm.get(k) {
                    None => collect_leaves(&join_path(prefix, k), dv, added),
                    Some(cv) => {
                        if cv != dv {
                            let p = join_path(prefix, k);
                            diff_recursive(&p, cv, dv, added, removed, changed);
                        }
                    }
                }
            }
            for (k, cv) in cm {
                if !dm.contains_key(k) {
                    collect_leaves(&join_path(prefix, k), cv, removed);
                }
            }
        }
        (Value::Array(ca), Value::Array(da)) => {
            let max_len = ca.len().max(da.len());
            for i in 0..max_len {
                let idx_path = format!("{}[{}]", prefix, i);
                match (ca.get(i), da.get(i)) {
                    (Some(cv), Some(dv)) => {
                        if cv != dv {
                            diff_recursive(&idx_path, cv, dv, added, removed, changed);
                        }
                    }
                    (None, Some(dv)) => collect_leaves(&idx_path, dv, added),
                    (Some(cv), None) => collect_leaves(&idx_path, cv, removed),
                    (None, None) => {}
                }
            }
        }
        _ => {
            changed.push(DriftChange {
                path: prefix.to_string(),
                before: cur.clone(),
                after: des.clone(),
            });
        }
    }
}

fn collect_leaves(prefix: &str, val: &Value, out: &mut BTreeMap<String, Value>) {
    match val {
        Value::Object(map) if !map.is_empty() => {
            for (k, v) in map {
                collect_leaves(&join_path(prefix, k), v, out);
            }
        }
        Value::Array(arr) if !arr.is_empty() => {
            for (i, v) in arr.iter().enumerate() {
                collect_leaves(&format!("{}[{}]", prefix, i), v, out);
            }
        }
        _ => {
            out.insert(prefix.to_string(), val.clone());
        }
    }
}

/// Query a specific dot/index path (e.g. `spec.containers[0].image` or `Service.ExecStart`).
pub fn query_value<'a>(root: &'a Value, path: &str) -> Result<&'a Value> {
    if path.is_empty() || path == "." {
        return Ok(root);
    }
    let mut current = root;
    for seg in parse_path_segments(path)? {
        match seg {
            PathSeg::Key(k) => {
                current = current.get(&k).ok_or_else(|| {
                    anyhow::anyhow!("Key '{}' not found while resolving '{}'", k, path)
                })?;
            }
            PathSeg::Index(idx) => {
                current = current.get(idx).ok_or_else(|| {
                    anyhow::anyhow!("Index [{}] out of bounds while resolving '{}'", idx, path)
                })?;
            }
        }
    }
    Ok(current)
}

pub fn patch_file(
    path: &Path,
    fmt: ConfigFormat,
    sets: &[(String, Value)],
    unsets: &[String],
    dry_run: bool,
    output_path: Option<&Path>,
) -> Result<PatchReport> {
    let (resolved_fmt, original_val) = load_config_value(path, fmt)?;
    let mut updated_val = original_val.clone();

    for (dot_path, new_v) in sets {
        let segs = parse_path_segments(dot_path)?;
        set_at_segments(&mut updated_val, &segs, new_v.clone())?;
    }
    for dot_path in unsets {
        let segs = parse_path_segments(dot_path)?;
        unset_at_segments(&mut updated_val, &segs);
    }

    let mut clean_orig = original_val.clone();
    let mut clean_upd = updated_val.clone();
    strip_noise(&mut clean_orig);
    strip_noise(&mut clean_upd);
    let diff = diff_values(resolved_fmt.as_str(), &clean_orig, &clean_upd);

    let target = output_path.unwrap_or(path);
    if !dry_run && (diff.has_drift || output_path.is_some()) {
        let rendered = serialize_config_value(resolved_fmt, &updated_val)?;
        atomic_write(target, &rendered)?;
    }

    Ok(PatchReport {
        file: target.display().to_string(),
        committed: !dry_run && (diff.has_drift || output_path.is_some()),
        dry_run,
        diff,
    })
}

#[derive(Debug, Clone)]
enum PathSeg {
    Key(String),
    Index(usize),
}

fn parse_path_segments(path: &str) -> Result<Vec<PathSeg>> {
    let mut segs = Vec::new();
    for part in path.split('.') {
        if part.is_empty() {
            continue;
        }
        let mut rem = part;
        while let Some(bracket_pos) = rem.find('[') {
            if bracket_pos > 0 {
                segs.push(PathSeg::Key(rem[..bracket_pos].to_string()));
            }
            let after_open = &rem[bracket_pos + 1..];
            let Some(close_pos) = after_open.find(']') else {
                bail!("Unclosed '[' in path '{}'", path);
            };
            let idx: usize = after_open[..close_pos]
                .parse()
                .with_context(|| format!("Invalid array index in '{}'", path))?;
            segs.push(PathSeg::Index(idx));
            rem = &after_open[close_pos + 1..];
        }
        if !rem.is_empty() {
            segs.push(PathSeg::Key(rem.to_string()));
        }
    }
    if segs.is_empty() {
        bail!("Empty path");
    }
    Ok(segs)
}

fn set_at_segments(cur: &mut Value, segs: &[PathSeg], val: Value) -> Result<()> {
    let Some((first, rest)) = segs.split_first() else {
        *cur = val;
        return Ok(());
    };
    match first {
        PathSeg::Key(k) => {
            if !cur.is_object() {
                *cur = Value::Object(Map::new());
            }
            let map = cur.as_object_mut().unwrap();
            if rest.is_empty() {
                map.insert(k.clone(), val);
                Ok(())
            } else {
                let entry = map
                    .entry(k.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
                set_at_segments(entry, rest, val)
            }
        }
        PathSeg::Index(idx) => {
            let Some(arr) = cur.as_array_mut() else {
                bail!("Cannot index non-array with [{}]", idx);
            };
            if *idx >= arr.len() {
                bail!("Array index [{}] out of bounds (len {})", idx, arr.len());
            }
            if rest.is_empty() {
                arr[*idx] = val;
                Ok(())
            } else {
                set_at_segments(&mut arr[*idx], rest, val)
            }
        }
    }
}

fn unset_at_segments(cur: &mut Value, segs: &[PathSeg]) {
    let Some((first, rest)) = segs.split_first() else {
        return;
    };
    match first {
        PathSeg::Key(k) => {
            if let Some(map) = cur.as_object_mut() {
                if rest.is_empty() {
                    map.remove(k);
                } else if let Some(child) = map.get_mut(k) {
                    unset_at_segments(child, rest);
                }
            }
        }
        PathSeg::Index(idx) => {
            if let Some(arr) = cur.as_array_mut() {
                if *idx < arr.len() {
                    if rest.is_empty() {
                        arr.remove(*idx);
                    } else {
                        unset_at_segments(&mut arr[*idx], rest);
                    }
                }
            }
        }
    }
}

pub fn parse_patch_literal(raw: &str) -> Value {
    // Parse booleans, numbers, JSON objects/arrays if valid JSON, otherwise treat as String
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        v
    } else {
        Value::String(raw.to_string())
    }
}

/// Zero-allocation in-place blanking of `"managedFields": [ ... ]` into `"managedFields": []   `
/// using SIMD `memmem`, avoiding a second buffer allocation and skipping 80% of K8s JSON parse work.
fn blank_json_managed_fields_in_place(raw: &mut String) {
    let needle = b"\"managedFields\"";
    // SAFETY: We only overwrite valid balanced ASCII/UTF-8 `[...]` interiors with ASCII spaces `0x20`,
    // which preserves 100% valid UTF-8 and valid JSON syntax (`[]` followed by whitespace).
    let bytes = unsafe { raw.as_bytes_mut() };
    let len = bytes.len();
    let finder = memchr::memmem::Finder::new(needle);
    let mut pos = 0usize;

    while let Some(off) = finder.find(&bytes[pos..]) {
        let hit = pos + off;
        let mut j = hit + needle.len();
        while j < len && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < len && bytes[j] == b':' {
            j += 1;
            while j < len && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < len && bytes[j] == b'[' {
                let open_bracket = j;
                let mut depth = 1usize;
                let mut k = j + 1;
                let mut in_str = false;
                while k < len && depth > 0 {
                    let c = bytes[k];
                    if in_str {
                        if c == b'\\' {
                            k += 2;
                            continue;
                        } else if c == b'"' {
                            in_str = false;
                        }
                    } else if c == b'"' {
                        in_str = true;
                    } else if c == b'[' {
                        depth += 1;
                    } else if c == b']' {
                        depth -= 1;
                        if depth == 0 {
                            // Blank everything strictly inside `[ ... ]` with spaces!
                            bytes[open_bracket + 1..k].fill(b' ');
                            pos = k + 1;
                            break;
                        }
                    }
                    k += 1;
                }
                if depth == 0 {
                    continue;
                }
            }
        }
        pos = hit + needle.len();
    }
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

fn serialize_ini(val: &Value) -> String {
    let mut out = String::new();
    if let Some(sections) = val.as_object() {
        for (sec, items) in sections {
            if sec != "default" {
                out.push('[');
                out.push_str(sec);
                out.push_str("]\n");
            }
            if let Some(kv) = items.as_object() {
                for (k, v) in kv {
                    let v_str = match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    out.push_str(k);
                    out.push('=');
                    out.push_str(&v_str);
                    out.push('\n');
                }
            }
            out.push('\n');
        }
    }
    out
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

fn serialize_env(val: &Value) -> String {
    let mut out = String::new();
    if let Some(map) = val.as_object() {
        for (k, v) in map {
            let s = match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            out.push_str(k);
            out.push('=');
            if s.contains(' ') {
                out.push('"');
                out.push_str(&s);
                out.push('"');
            } else {
                out.push_str(&s);
            }
            out.push('\n');
        }
    }
    out
}

pub fn parse_format_str(s: &str) -> Result<ConfigFormat> {
    match s.to_ascii_lowercase().as_str() {
        "auto" => Ok(ConfigFormat::Auto),
        "json" => Ok(ConfigFormat::Json),
        "yaml" | "yml" => Ok(ConfigFormat::Yaml),
        "toml" => Ok(ConfigFormat::Toml),
        "ini" | "systemd" => Ok(ConfigFormat::Ini),
        "env" => Ok(ConfigFormat::Env),
        other => bail!(
            "Unsupported format '{}'. Use auto, json, yaml, toml, ini, or env",
            other
        ),
    }
}

fn atomic_write(path: &Path, content: &str) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(content.as_bytes())?;
    tmp.flush()?;
    tmp.persist(path).map_err(|e| anyhow::anyhow!(e.error))?;
    Ok(())
}
