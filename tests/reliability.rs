use infra_diff::diff::{diff_files, load_config_value, patch_file, ConfigFormat::Auto};
use serde_json::json;
use std::fs;

#[test]
fn diff_preserves_application_fields_and_nulls() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.json");
    let b = dir.path().join("b.json");
    fs::write(
        &a,
        r#"{"app":{"uid":1,"generation":1,"optional":null},"metadata":{"uid":"a"}}"#,
    )
    .unwrap();
    fs::write(
        &b,
        r#"{"app":{"uid":2,"generation":2},"metadata":{"uid":"b"}}"#,
    )
    .unwrap();
    let diff = diff_files(&a, &b, Auto).unwrap();
    assert_eq!(diff.changed.len(), 3);
    assert!(diff.removed.contains_key("app.optional"));
}

#[test]
fn list_items_ignore_only_kubernetes_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.json");
    let b = dir.path().join("b.json");
    for (p, n) in [(&a, 1), (&b, 2)] {
        let item = json!({"kind":"Pod","apiVersion":"v1","metadata":{"uid":n},"spec":{"uid":n}});
        fs::write(
            p,
            json!({"apiVersion":"v1","kind":"List","items":[item]}).to_string(),
        )
        .unwrap();
    }
    let diff = diff_files(&a, &b, Auto).unwrap();
    assert_eq!(diff.changed.len(), 1);
    assert_eq!(diff.changed[0].path, "items[0].spec.uid");
}

#[test]
fn query_and_patch_keep_raw_fields_and_report_explicit_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cfg.json");
    let mut doc = json!({"kind":"Pod","apiVersion":"v1","metadata":{"managedFields":[{"manager":"x"}],"uid":"old"},"counter":1});
    fs::write(&path, doc.to_string()).unwrap();
    assert_eq!(load_config_value(&path, Auto).unwrap().1, doc);
    let edits = [
        ("counter".into(), json!(2)),
        ("metadata.uid".into(), json!("new")),
    ];
    let preview = patch_file(&path, Auto, &edits, &[], true, None).unwrap();
    assert_eq!(preview.diff.changed.len(), 2);
    assert_eq!(load_config_value(&path, Auto).unwrap().1, doc);
    let applied = patch_file(&path, Auto, &edits, &[], false, None).unwrap();
    assert_eq!(preview.diff.changed, applied.diff.changed);
    doc["counter"] = json!(2);
    doc["metadata"]["uid"] = json!("new");
    assert_eq!(load_config_value(&path, Auto).unwrap().1, doc);
}

#[test]
fn status_includes_a_live_listener() {
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap().to_string();
    let report = infra_diff::inspect::status_ports(false).unwrap();
    assert!(report.ports.iter().any(|p| p.local_addr == addr));
}

#[test]
fn invalid_patch_cannot_replace_a_scalar_or_apply_partial_updates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cfg.json");
    let original = r#"{"app":"prod","items":[1]}"#;
    fs::write(&path, original).unwrap();
    for bad in ["app.uid", "app..uid", "items[0]key"] {
        let edits = [("ok".into(), json!(1)), (bad.into(), json!(2))];
        assert!(patch_file(&path, Auto, &edits, &[], false, None).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
}

#[test]
fn unrelated_patch_preserves_ordered_systemd_directives() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("api.service");
    fs::write(
        &path,
        "[Service]\nEnvironment=A=1\nEnvironment=\nEnvironment=B=2\nRestart=always\n",
    )
    .unwrap();
    let edits = [("Service.Restart".into(), json!("no"))];
    let result = patch_file(&path, Auto, &edits, &[], false, None).unwrap();
    assert_eq!(result.diff.changed.len(), 1);
    let saved = load_config_value(&path, Auto).unwrap().1;
    assert_eq!(saved["Service"]["Restart"], "no");
    assert_eq!(saved["Service"]["Environment"], json!(["A=1", "", "B=2"]));
}
