#![cfg(unix)]
use hearth_auth::{Event, helper};
use serde_json::json;
use std::{os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};
fn fake(body: &str) -> PathBuf {
    static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let p = std::env::temp_dir().join(format!(
        "hearth-helper-{}-{}",
        std::process::id(),
        ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&p, format!("#!/bin/sh\nread request\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    p
}
fn request() -> serde_json::Value {
    json!({"command":"login","client_id":"test-only"})
}
#[test]
fn malformed_json() {
    let p = fake("echo 'not json'");
    let r = helper(&p, &p, request(), Duration::from_secs(2), |_| {});
    std::fs::remove_file(p).unwrap();
    assert!(r.err().unwrap().to_string().contains("Malformed"));
}
#[test]
fn early_exit() {
    let p = fake("exit 0");
    assert!(
        helper(&p, &p, request(), Duration::from_secs(2), |_| {})
            .err()
            .unwrap()
            .to_string()
            .contains("exited")
    );
    std::fs::remove_file(p).unwrap();
}
#[test]
fn timeout() {
    let p = fake("exec sleep 3");
    assert!(
        helper(&p, &p, request(), Duration::from_millis(50), |_| {})
            .err()
            .unwrap()
            .to_string()
            .contains("timed out")
    );
    std::fs::remove_file(p).unwrap();
}
#[test]
fn error_403() {
    let p = fake(
        "echo '{\"event\":\"error\",\"stage\":\"msa\",\"status\":403,\"message\":\"denied\"}'",
    );
    assert!(
        helper(&p, &p, request(), Duration::from_secs(2), |_| {})
            .err()
            .unwrap()
            .to_string()
            .contains("403")
    );
    std::fs::remove_file(p).unwrap();
}
#[test]
fn all_events() {
    let expiry = hearth_auth::now() + 3600;
    let body = format!(
        r#"echo '{{"event":"device_code","verification_url":"https://example.test","user_code":"TEST"}}'
echo '{{"event":"progress","stage":"minecraft"}}'
echo '{{"event":"profile","name":"Test","uuid":"test","owned":true}}'
echo '{{"event":"session","session":{{}},"name":"Test","uuid":"test","access_token":"fake","expires_at":{expiry},"owned":true}}'"#
    );
    let p = fake(&body);
    let events = std::sync::Mutex::new(Vec::new());
    let session = helper(&p, &p, request(), Duration::from_secs(2), |e| {
        events.lock().unwrap().push(e)
    })
    .unwrap();
    assert!(session.valid());
    let e = events.into_inner().unwrap();
    assert!(matches!(&e[0], Event::DeviceCode { .. }));
    assert!(matches!(&e[1], Event::Progress { .. }));
    assert!(matches!(&e[2], Event::Profile { .. }));
    std::fs::remove_file(p).unwrap();
}
#[test]
fn requires_client_id() {
    assert!(
        helper(
            std::path::Path::new("does-not-exist"),
            std::path::Path::new("helper.jar"),
            json!({}),
            Duration::from_secs(1),
            |_| {}
        )
        .err()
        .unwrap()
        .to_string()
        .contains("Client ID")
    );
}
