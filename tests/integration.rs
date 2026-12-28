use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::TempDir;

fn infra_diff_cmd() -> Command {
    Command::cargo_bin("infra-diff").unwrap()
}

#[test]
fn strips_k8s_noise_and_detects_real_drift_in_json_and_yaml() {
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

    fs::write(
        &des,
        r#"{
  "spec": { "image": "acme/api:v1", "replicas": 2 },
  "metadata": { "name": "api" },
  "kind": "Deployment",
  "apiVersion": "apps/v1"
}"#,
    )
    .unwrap();

    infra_diff_cmd()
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
        .stdout(predicate::str::contains("\"has_drift\":false"));

    // YAML Kubernetes manifest diff
    let cur_yml = dir.path().join("cur.yaml");
    let des_yml = dir.path().join("des.yaml");
    fs::write(
        &cur_yml,
        "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n  uid: abc\nspec:\n  replicas: 2\n  containers:\n    - name: app\n      image: acme/web:v1\n",
    )
    .unwrap();
    fs::write(
        &des_yml,
        "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\nspec:\n  replicas: 5\n  containers:\n    - name: app\n      image: acme/web:v2\n",
    )
    .unwrap();

    let out_yml = infra_diff_cmd()
        .args([
            "diff",
            "--current",
            cur_yml.to_str().unwrap(),
            "--desired",
            des_yml.to_str().unwrap(),
            "--json",
        ])
        .assert()
        .code(2)
        .get_output()
        .stdout
        .clone();
    let yv: serde_json::Value = serde_json::from_slice(&out_yml).unwrap();
    assert_eq!(yv["format"], "yaml");
    assert_eq!(yv["has_drift"], true);
    assert_eq!(yv["changed"].as_array().unwrap().len(), 2);
}

#[test]
fn query_and_patch_yaml_json_toml_ini_and_env() {
    let dir = TempDir::new().unwrap();

    // 1. Query nested array/object path in YAML
    let yml = dir.path().join("deploy.yaml");
    fs::write(
        &yml,
        "spec:\n  replicas: 2\n  containers:\n    - name: api\n      image: acme/api:v1\n",
    )
    .unwrap();

    infra_diff_cmd()
        .args([
            "query",
            yml.to_str().unwrap(),
            "--path",
            "spec.containers[0].image",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("acme/api:v1"));

    // 2. Dry-run patch previews drift without modifying file
    let dry_out = infra_diff_cmd()
        .args([
            "patch",
            yml.to_str().unwrap(),
            "--set",
            "spec.replicas=6",
            "--set",
            "spec.containers[0].image=acme/api:v2",
            "--dry-run",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let dv: serde_json::Value = serde_json::from_slice(&dry_out).unwrap();
    assert_eq!(dv["committed"], false);
    assert_eq!(dv["diff"]["has_drift"], true);
    assert!(fs::read_to_string(&yml).unwrap().contains("replicas: 2"));

    // 3. Real patch commits atomically and can unset keys
    infra_diff_cmd()
        .args([
            "patch",
            yml.to_str().unwrap(),
            "--set",
            "spec.replicas=6",
            "--unset",
            "spec.containers[0].name",
            "--json",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"committed\":true"));

    infra_diff_cmd()
        .args(["query", yml.to_str().unwrap(), "--path", "spec.replicas"])
        .assert()
        .success()
        .stdout(predicate::str::contains("6"));

    // 4. TOML diff & query
    let t1 = dir.path().join("a.toml");
    let t2 = dir.path().join("b.toml");
    fs::write(&t1, "[server]\nport = 8080\nhost = \"127.0.0.1\"\n").unwrap();
    fs::write(&t2, "[server]\nport = 9090\nhost = \"127.0.0.1\"\n").unwrap();
    infra_diff_cmd()
        .args([
            "diff",
            "--current",
            t1.to_str().unwrap(),
            "--desired",
            t2.to_str().unwrap(),
            "--json",
        ])
        .assert()
        .code(2)
        .stdout(predicate::str::contains("\"path\":\"server.port\""));

    // 5. INI/systemd + .env diff & patch
    let env_f = dir.path().join(".env");
    fs::write(&env_f, "# comment\nPORT=3000\nOLD_KEY=remove_me\n").unwrap();
    infra_diff_cmd()
        .args([
            "patch",
            env_f.to_str().unwrap(),
            "--set",
            "PORT=4000",
            "--unset",
            "OLD_KEY",
            "--json",
        ])
        .assert()
        .success();
    let env_after = fs::read_to_string(&env_f).unwrap();
    assert!(env_after.contains("PORT=4000"));
    assert!(!env_after.contains("OLD_KEY"));
}

#[test]
fn live_ports_and_resources_status_on_host() {
    let ports_out = infra_diff_cmd()
        .args(["status", "--target", "ports", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let pv: serde_json::Value = serde_json::from_slice(&ports_out).unwrap();
    assert_eq!(pv["target"], "ports");

    let res_out = infra_diff_cmd()
        .args(["status", "--target", "resources", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let rv: serde_json::Value = serde_json::from_slice(&res_out).unwrap();
    assert!(rv["resources"]["mem_total_mb"].as_u64().unwrap() > 0);
}

#[test]
fn systemd_ini_query_and_patch_and_error_handling() {
    let dir = TempDir::new().unwrap();
    let unit = dir.path().join("api.service");
    fs::write(
        &unit,
        "# API systemd service\n[Unit]\nDescription=API Server\n\n[Service]\nExecStart=/usr/bin/api --port 8080\nRestart=on-failure\n",
    )
    .unwrap();

    infra_diff_cmd()
        .args(["query", unit.to_str().unwrap(), "--path", "Service.Restart"])
        .assert()
        .success()
        .stdout(predicate::str::contains("on-failure"));

    infra_diff_cmd()
        .args([
            "patch",
            unit.to_str().unwrap(),
            "--set",
            "Service.Restart=always",
            "--set",
            "Service.MemoryMax=512M",
            "--json",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"committed\":true"));

    infra_diff_cmd()
        .args(["query", unit.to_str().unwrap(), "--path", "Service.MemoryMax"])
        .assert()
        .success()
        .stdout(predicate::str::contains("512M"));

    // Querying nonexistent path exits 1 cleanly
    infra_diff_cmd()
        .args(["query", unit.to_str().unwrap(), "--path", "Service.DoesNotExist"])
        .assert()
        .code(1);
}
