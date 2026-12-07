#![cfg(unix)]
use hearth_auth::{Event, HelperCommand, JavaProgram, Session, SetupError, SignInEnv, helper};
use serde_json::json;
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
// Linux reports ETXTBSY when a script is executed while another thread still holds it
// open for writing (the forked child inherits that descriptor). Creating the fake
// helper and spawning it are therefore serialized; without this the suite is flaky.
static SPAWN: Mutex<()> = Mutex::new(());

/// A fresh directory per call; tests run in parallel and must not share one.
fn temp(name: &str) -> PathBuf {
    static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let p = std::env::temp_dir().join(format!(
        "hearth-helper-{}-{name}-{}",
        std::process::id(),
        ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&p).unwrap();
    std::fs::canonicalize(p).unwrap()
}

fn fake(body: &str) -> PathBuf {
    static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let _guard = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    let p = std::env::temp_dir().join(format!(
        "hearth-helper-{}-{}",
        std::process::id(),
        ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&p, format!("#!/bin/sh\nread request\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    p
}

fn command(java: &Path, working_dir: &Path) -> HelperCommand {
    HelperCommand {
        java: JavaProgram::File(java.to_path_buf()),
        jar: java.to_path_buf(),
        working_dir: working_dir.to_path_buf(),
    }
}

fn run(
    java: &Path,
    request: serde_json::Value,
    timeout: Duration,
    events: impl Fn(Event),
) -> anyhow::Result<Session> {
    let work = temp("run");
    let _guard = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    let result = helper(&command(java, &work), request, timeout, events);
    std::fs::remove_dir_all(work).unwrap();
    result
}

fn request() -> serde_json::Value {
    json!({"command":"login","client_id":"test-only"})
}

fn session_event() -> String {
    let expiry = hearth_auth::now() + 3600;
    format!(
        r#"echo '{{"event":"session","session":{{}},"name":"Test","uuid":"test","access_token":"fake","expires_at":{expiry},"owned":true}}'"#
    )
}

#[test]
fn malformed_json() {
    let p = fake("echo 'not json'");
    let r = run(&p, request(), Duration::from_secs(2), |_| {});
    std::fs::remove_file(p).unwrap();
    assert!(r.err().unwrap().to_string().contains("Malformed"));
}

#[test]
fn early_exit() {
    let p = fake("exit 0");
    let error = run(&p, request(), Duration::from_secs(2), |_| {})
        .err()
        .unwrap()
        .to_string();
    std::fs::remove_file(p).unwrap();
    assert!(error.contains("exited"), "{error}");
}

#[test]
fn timeout() {
    let p = fake("exec sleep 3");
    let error = run(&p, request(), Duration::from_millis(50), |_| {})
        .err()
        .unwrap()
        .to_string();
    std::fs::remove_file(p).unwrap();
    assert!(error.contains("timed out"), "{error}");
    assert!(error.contains("five minutes"), "{error}");
}

#[test]
fn error_403() {
    let p = fake(
        "echo '{\"event\":\"error\",\"stage\":\"msa\",\"status\":403,\"code\":\"http\",\"message\":\"denied\"}'",
    );
    let error = run(&p, request(), Duration::from_secs(2), |_| {})
        .err()
        .unwrap()
        .to_string();
    std::fs::remove_file(p).unwrap();
    assert!(error.contains("403"), "{error}");
}

#[test]
fn error_codes_name_the_setting_to_change() {
    for (code, network, expected) in [
        ("msa_invalid_client", false, "Client ID"),
        ("msa_unauthorized_client", false, "public client flows"),
        ("msa_invalid_grant", false, "another client ID"),
        ("msa_authorization_declined", false, "declined"),
        ("msa_expired_token", false, "expired"),
        ("not_owned", false, "does not own"),
        ("invalid_request", false, "rejected the request"),
        ("network", true, "could not reach"),
        ("timeout", false, "timed out"),
    ] {
        let p = fake(&format!(
            "echo '{{\"event\":\"error\",\"stage\":\"login\",\"code\":\"{code}\",\"network\":{network},\"message\":\"test\"}}'"
        ));
        let error = run(&p, request(), Duration::from_secs(2), |_| {})
            .err()
            .unwrap()
            .to_string();
        std::fs::remove_file(p).unwrap();
        assert!(error.contains(expected), "{code}: {error}");
        assert!(!error.contains("test"), "{code}: {error}");
    }
}

#[test]
fn all_events() {
    let body = format!(
        r#"echo '{{"event":"device_code","verification_url":"https://example.test","user_code":"TEST"}}'
echo '{{"event":"progress","stage":"minecraft"}}'
echo '{{"event":"profile","name":"Test","uuid":"test","owned":true}}'
{}"#,
        session_event()
    );
    let p = fake(&body);
    let events = Mutex::new(Vec::new());
    let session = run(&p, request(), Duration::from_secs(2), |e| {
        events.lock().unwrap().push(e)
    })
    .unwrap();
    std::fs::remove_file(p).unwrap();
    assert!(session.valid());
    let e = events.into_inner().unwrap();
    assert!(matches!(&e[0], Event::DeviceCode { .. }));
    assert!(matches!(&e[1], Event::Progress { .. }));
    assert!(matches!(&e[2], Event::Profile { .. }));
}

// Regression: the helper used to inherit the launcher's working directory. A
// missing or unrelated directory must never decide whether sign-in can start.
#[test]
fn helper_runs_in_the_given_working_directory() {
    let work = temp("elsewhere");
    assert_ne!(
        std::env::current_dir().unwrap(),
        work,
        "the test must not run in the helper's working directory"
    );
    let p = fake(&format!(
        "echo \"{{\\\"event\\\":\\\"progress\\\",\\\"stage\\\":\\\"$(pwd)\\\"}}\"\n{}",
        session_event()
    ));
    let seen = Mutex::new(String::new());
    let _guard = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    let session = helper(
        &command(&p, &work),
        request(),
        Duration::from_secs(5),
        |e| {
            if let Event::Progress { stage } = e {
                *seen.lock().unwrap() = stage;
            }
        },
    )
    .unwrap();
    std::fs::remove_file(p).unwrap();
    assert!(session.valid());
    let reported = seen.into_inner().unwrap();
    let reported = std::fs::canonicalize(&reported)
        .unwrap_or_else(|e| panic!("the helper reported {reported:?} as its directory: {e}"));
    std::fs::remove_dir_all(&work).unwrap();
    assert_eq!(
        reported, work,
        "the helper must start in the directory Hearth chose"
    );
}

#[test]
fn missing_working_directory_is_reported_without_an_os_error() {
    let work = temp("gone");
    let missing = work.join("does-not-exist");
    let p = fake("exit 0");
    let _guard = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    let error = helper(
        &command(&p, &missing),
        request(),
        Duration::from_secs(2),
        |_| {},
    )
    .err()
    .unwrap();
    std::fs::remove_file(p).unwrap();
    std::fs::remove_dir_all(work).unwrap();
    assert_eq!(
        error.downcast_ref::<SetupError>(),
        Some(&SetupError::WorkingDir { path: missing })
    );
    let text = format!("{error:#}");
    assert!(text.contains("working directory"), "{text}");
    assert!(!text.contains("os error"), "{text}");
}

#[test]
fn java_and_jar_paths_are_checked_before_starting() {
    let work = temp("paths");
    let p = fake("exit 0");
    let _guard = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    let java_missing = HelperCommand {
        java: JavaProgram::File(work.join("no-such-directory").join("java")),
        jar: p.clone(),
        working_dir: work.clone(),
    };
    let jar_missing = HelperCommand {
        java: JavaProgram::File(p.clone()),
        jar: work.join("auth-helper.jar"),
        working_dir: work.clone(),
    };
    let java_error = helper(&java_missing, request(), Duration::from_secs(2), |_| {})
        .err()
        .unwrap();
    let jar_error = helper(&jar_missing, request(), Duration::from_secs(2), |_| {})
        .err()
        .unwrap();
    let path_error = helper(
        &HelperCommand {
            java: JavaProgram::OnPath("hearth-no-such-program-on-path".into()),
            jar: p.clone(),
            working_dir: work.clone(),
        },
        request(),
        Duration::from_secs(2),
        |_| {},
    )
    .err()
    .unwrap();
    std::fs::remove_file(p).unwrap();
    std::fs::remove_dir_all(work.clone()).unwrap();
    assert_eq!(
        java_error.downcast_ref::<SetupError>(),
        Some(&SetupError::JavaMissing {
            path: work.join("no-such-directory").join("java")
        })
    );
    assert_eq!(
        jar_error.downcast_ref::<SetupError>(),
        Some(&SetupError::JarNotAFile {
            path: work.join("auth-helper.jar")
        })
    );
    assert_eq!(
        path_error.downcast_ref::<SetupError>(),
        Some(&SetupError::JavaNotOnPath {
            name: "hearth-no-such-program-on-path".into()
        })
    );
    for text in [
        java_error.to_string(),
        jar_error.to_string(),
        path_error.to_string(),
    ] {
        assert!(text.contains("Settings > Sign-in"), "{text}");
        assert!(!text.contains("os error"), "{text}");
    }
}

#[test]
fn requires_client_id() {
    let work = temp("client-id");
    // The Java path does not exist: a client-ID failure must not reach the spawn.
    let error = helper(
        &command(&work.join("java"), &work),
        json!({}),
        Duration::from_secs(1),
        |_| {},
    )
    .err()
    .unwrap();
    std::fs::remove_dir_all(work).unwrap();
    assert!(
        error
            .downcast_ref::<hearth_auth::ClientIdMissing>()
            .is_some()
    );
    let text = error.to_string();
    assert!(text.contains("Client ID"), "{text}");
    assert!(text.contains("Settings > Sign-in"), "{text}");
}

#[test]
fn offline_fallback_is_only_for_network_errors() {
    for (network, status, code, expected) in [
        (true, "null", "network", true),
        (false, "null", "timeout", false),
        (true, "403", "http", false),
        (false, "401", "http", false),
        (false, "null", "msa_invalid_grant", false),
    ] {
        let p = fake(&format!(
            "echo '{{\"event\":\"error\",\"stage\":\"refresh\",\"status\":{status},\"code\":\"{code}\",\"network\":{network},\"message\":\"test\"}}'"
        ));
        let error = run(&p, request(), Duration::from_secs(2), |_| {})
            .err()
            .unwrap();
        std::fs::remove_file(p).unwrap();
        assert_eq!(
            hearth_auth::allows_cached_session(&error),
            expected,
            "{code}"
        );
    }
}

#[test]
fn imported_sessions_are_renewed_with_the_refresh_token() {
    let work = temp("renew");
    let p = fake(&format!(
        "printf '%s' \"$request\" > \"$PWD/request.json\"\n{}",
        session_event()
    ));
    let env = SignInEnv {
        client_id: "test-only".into(),
        helper: Ok(command(&p, &work)),
    };
    let imported = Session {
        name: "Test".into(),
        uuid: "test".into(),
        access_token: "old".into(),
        expires_at: 0,
        owned: true,
        source: "prism".into(),
        raw: json!({"prism_refresh_token": "test-refresh", "msa_client_id": "test-only"}),
    };
    let full = Session {
        raw: json!({"msaToken": {"refreshToken": "r"}}),
        ..imported.clone()
    };
    let _guard = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    let renewed = hearth_auth::refresh(&imported, &env).unwrap();
    let import_request = std::fs::read_to_string(work.join("request.json")).unwrap();
    let _ = hearth_auth::refresh(&full, &env).unwrap();
    let refresh_request = std::fs::read_to_string(work.join("request.json")).unwrap();
    std::fs::remove_file(p).unwrap();
    std::fs::remove_dir_all(work).unwrap();
    assert_eq!(renewed.source, "prism");
    assert!(renewed.valid());
    for needle in [
        "\"command\":\"import\"",
        "\"refresh_token\":\"test-refresh\"",
        "\"client_id\":\"test-only\"",
    ] {
        assert!(import_request.contains(needle), "{import_request}");
    }
    assert!(
        refresh_request.contains("\"command\":\"refresh\""),
        "{refresh_request}"
    );
    assert!(refresh_request.contains("msaToken"), "{refresh_request}");
}

#[test]
fn large_request_to_nonreading_helper_times_out() {
    let p = fake("exec sleep 4");
    // This shell reads one line before the fake body, so replace it with a
    // genuinely non-reading child to fill the stdin pipe.
    {
        let _guard = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::write(&p, "#!/bin/sh\nexec sleep 4\n").unwrap();
    }
    let mut r = request();
    r["session"] = json!({"padding":"x".repeat(200_000)});
    let start = std::time::Instant::now();
    let error = run(&p, r, Duration::from_millis(100), |_| {})
        .err()
        .unwrap();
    std::fs::remove_file(p).unwrap();
    assert!(hearth_auth::allows_cached_session(&error));
    assert!(start.elapsed() < Duration::from_secs(2));
}
