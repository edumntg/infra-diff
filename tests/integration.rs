use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

fn infra_diff_cmd() -> Command {
    Command::cargo_bin("infra-diff").unwrap()
}

#[test]
fn strips_k8s_noise_and_detects_real_drift() {
    let dir = TempDir::new().unwrap();
    let cur = dir.path().join("current.json");
    let des = dir.path().join("desired.json");

    fs::write(
        &cur,
        r#"{
  "apiVersion": "apps/v1",
  "kind": "Deployment",
  "metadata": {
    "name": "api",
    "uid": "1234-5678",
    "resourceVersion": "99812",
    "creationTimestamp": "2026-01-01T00:00:00Z",
    "generation": 4,
    "managedFields": [{"manager": "kubectl", "operation": "Update", "fieldsV1": {"a": 1}}]
  },
  "spec": {
    "replicas": 2,
    "image": "acme/api:v1"
  }
}"#,
    )
    .unwrap();

    // Same spec, different key order, no k8s runtime noise -> NO DRIFT (exit 0)
    fs::write(
        &des,
        r#"{
  "spec": {
    "image": "acme/api:v1",
    "replicas": 2
  },
  "metadata": {
    "name": "api"
  },
  "kind": "Deployment",
  "apiVersion": "apps/v1"
}"#,
    )
    .unwrap();

    let out = infra_diff_cmd()
        .args([
            "diff",
            "--current",
            cur.to_str().unwrap(),
            "--desired",
            des.to_str().unwrap(),
            "--json",
        ])
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["has_drift"], false);

    // Now change replicas 2 -> 4 -> DRIFT (exit 2)
    fs::write(
        &des,
        r#"{
  "apiVersion": "apps/v1",
  "kind": "Deployment",
  "metadata": { "name": "api" },
  "spec": { "replicas": 4, "image": "acme/api:v1" }
}"#,
    )
    .unwrap();

    let out2 = infra_diff_cmd()
        .args([
            "diff",
            "--current",
            cur.to_str().unwrap(),
            "--desired",
            des.to_str().unwrap(),
            "--json",
        ])
        .assert()
        .code(2)
        .get_output()
        .stdout
        .clone();
    let v2: serde_json::Value = serde_json::from_slice(&out2).unwrap();
    assert_eq!(v2["has_drift"], true);
    assert_eq!(v2["changed"][0]["path"], "spec.replicas");
    assert_eq!(v2["changed"][0]["before"], 2);
    assert_eq!(v2["changed"][0]["after"], 4);
}

#[test]
fn semantic_diff_for_systemd_ini_and_env() {
    let dir = TempDir::new().unwrap();
    let cur = dir.path().join("worker.service");
    let des = dir.path().join("worker_new.service");

    fs::write(
        &cur,
        "# old comment\n[Service]\nExecStart=/usr/bin/worker --threads 2\nRestart=on-failure\n",
    )
    .unwrap();
    fs::write(
        &des,
        "[Service]\nRestart=always\nExecStart=/usr/bin/worker --threads 4\n",
    )
    .unwrap();

    let out = infra_diff_cmd()
        .args([
            "diff",
            "--current",
            cur.to_str().unwrap(),
            "--desired",
            des.to_str().unwrap(),
            "--json",
        ])
        .assert()
        .code(2)
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["format"], "ini");
    assert_eq!(v["changed"].as_array().unwrap().len(), 2);
}

#[test]
fn live_ports_status_on_host() {
    infra_diff_cmd()
        .args(["status", "--target", "ports", "--json"])
        .assert()
        .success();
}
