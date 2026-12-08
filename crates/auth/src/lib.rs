//! Microsoft account sessions for Hearth.
//!
//! Sign-in itself runs in a small Java helper (`auth-helper.jar`) around the
//! MinecraftAuth library. This crate starts that helper, reads its JSON-lines
//! protocol, validates imported tokens against Minecraft services and stores
//! finished sessions in the operating system keychain.
#[cfg(all(feature = "mock-auth", not(debug_assertions)))]
compile_error!("mock-auth must never be enabled in release builds");
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub mod net;
pub mod paths;
pub mod prism;
mod store;
pub mod tokenfile;
pub use paths::{JavaProgram, SetupError};
pub use prism::{PrismAccount, PrismAccounts, PrismError};
pub use tokenfile::{TokenBundle, TokenFileError};

#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub name: String,
    pub uuid: String,
    pub access_token: String,
    pub expires_at: u64,
    pub owned: bool,
    pub source: String,
    /// Everything needed to renew the session later. For Hearth sign-in this is
    /// the MinecraftAuth session; for imports it is the Microsoft refresh token.
    pub raw: Value,
}
impl Session {
    pub fn valid(&self) -> bool {
        self.owned && self.expires_at > now() && !self.access_token.is_empty()
    }
    /// Whether Hearth holds what it needs to renew the session itself.
    pub fn renewable(&self) -> bool {
        let full = self
            .raw
            .pointer("/msaToken/refreshToken")
            .and_then(Value::as_str);
        let imported = self.raw.get("prism_refresh_token").and_then(Value::as_str);
        full.is_some_and(|t| !t.is_empty()) || imported.is_some_and(|t| !t.is_empty())
    }
    pub fn source_label(&self) -> &'static str {
        match self.source.as_str() {
            "hearth" => "Signed in with Hearth",
            "prism" => "Imported from Prism",
            "token" => "Imported from a token file",
            "mock" => "Development fixture",
            _ => "Imported",
        }
    }
}
/// Development-only UI fixture. The app refuses to launch a game with this source.
#[cfg(feature = "mock-auth")]
pub fn mock_session() -> Session {
    Session {
        name: "HearthDev".into(),
        uuid: "00000000000000000000000000000000".into(),
        access_token: "development-ui-fixture-not-a-token".into(),
        expires_at: now() + 3600,
        owned: true,
        source: "mock".into(),
        raw: json!({}),
    }
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
static STORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub fn load() -> Result<Vec<Session>> {
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Keychain operation failed"))?;
    store::load(&store::Native)
}
pub fn save(session: Session) -> Result<()> {
    anyhow::ensure!(session.valid(), "Account Expired or ownership not verified");
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Keychain operation failed"))?;
    let mut accounts = store::load(&store::Native)?;
    accounts.retain(|s| s.uuid != session.uuid);
    accounts.push(session);
    store::save(&store::Native, &accounts)
}
pub fn remove(uuid: &str) -> Result<()> {
    let _guard = STORE_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Keychain operation failed"))?;
    let mut accounts = store::load(&store::Native)?;
    accounts.retain(|s| s.uuid != uuid);
    store::save(&store::Native, &accounts)
}

/// A failure reported by the helper or by the connection to it.
#[derive(Debug)]
pub struct HelperFailure {
    pub stage: String,
    pub status: Option<u16>,
    pub network: bool,
    pub code: Option<String>,
}
impl std::fmt::Display for HelperFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match (self.code.as_deref(), self.status, self.network) {
            (Some("msa_invalid_client"), _, _) => {
                "Microsoft rejected the MSA Client ID (invalid_client). Open Settings > Sign-in and check that the Client ID is the Application (client) ID of your Microsoft Entra app and that the app allows public client flows."
            }
            (Some("msa_unauthorized_client"), _, _) => {
                "Microsoft does not allow this app to sign in with a code (unauthorized_client). In the Microsoft Entra portal, enable \"Allow public client flows\" for the app whose Client ID is in Settings > Sign-in."
            }
            (Some("msa_invalid_grant"), _, _) => {
                "Microsoft refused this refresh token (invalid_grant). The session was created with another client ID, or it was revoked. Use Sign in via Hearth instead."
            }
            (Some("msa_authorization_declined"), _, _) => {
                "Sign-in was declined in the browser. Start Sign in via Hearth again and approve the request."
            }
            (Some("msa_expired_token" | "msa_code_expired"), _, _) => {
                "The sign-in code expired before it was used. Start Sign in via Hearth again."
            }
            (Some("timeout"), _, _) => {
                "Sign-in timed out before the code was entered in the browser. Start again and finish within five minutes."
            }
            (Some("not_owned"), _, _) => "This account does not own Minecraft: Java Edition.",
            (Some("invalid_request"), _, _) => {
                "The sign-in helper rejected the request. Restart Hearth and try again; if it keeps happening, reinstall Hearth."
            }
            (_, Some(403), _) => {
                "Sign-in was denied by Microsoft (HTTP 403). Check the MSA Client ID in Settings > Sign-in and that the account owns Minecraft: Java Edition."
            }
            (_, Some(status), false) => {
                return write!(
                    f,
                    "Sign-in failed at the {} step (HTTP {status}). Check the MSA Client ID in Settings > Sign-in, your internet connection, and that the account owns Minecraft: Java Edition.",
                    self.stage
                );
            }
            (_, None, true) => {
                "Sign-in could not reach Microsoft. Check your internet connection and try again."
            }
            _ => {
                "Sign-in failed. Check your internet connection, the MSA Client ID in Settings > Sign-in, and that the account owns Minecraft: Java Edition."
            }
        };
        f.write_str(text)
    }
}
impl std::error::Error for HelperFailure {}

/// The client ID is not configured. Renewal can still be skipped while the
/// session itself is valid, so this counts as a reason to keep the cached session.
#[derive(Debug)]
pub struct ClientIdMissing;
impl std::fmt::Display for ClientIdMissing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(CLIENT_ID_MISSING)
    }
}
impl std::error::Error for ClientIdMissing {}
pub const CLIENT_ID_MISSING: &str = "Sign-in via Hearth needs your MSA Client ID. Open Settings > Sign-in and paste the Application (client) ID of your Microsoft Entra app.";

/// Whether a failed renewal may fall back to an unexpired session. Only
/// failures that say nothing about the session itself qualify: a network
/// outage, a helper that cannot start, or a missing client ID.
pub fn allows_cached_session(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<HelperFailure>()
        .is_some_and(|e| e.network && e.status.is_none())
        || error.downcast_ref::<SetupError>().is_some()
        || error.downcast_ref::<ClientIdMissing>().is_some()
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    DeviceCode {
        verification_url: String,
        user_code: String,
    },
    Progress {
        stage: String,
    },
    Session {
        session: Value,
        name: String,
        uuid: String,
        access_token: String,
        expires_at: u64,
        owned: bool,
    },
    Profile {
        name: String,
        uuid: String,
        owned: bool,
    },
    Error {
        stage: String,
        #[serde(default)]
        status: Option<u16>,
        #[serde(default)]
        network: bool,
        /// A stable reason such as `msa_invalid_client`; see `HelperFailure`.
        #[serde(default)]
        code: Option<String>,
        message: String,
    },
}

/// Everything needed to start the sign-in helper. Paths are resolved without
/// consulting the working directory; see `paths`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperCommand {
    pub java: JavaProgram,
    pub jar: PathBuf,
    pub working_dir: PathBuf,
}
impl HelperCommand {
    pub fn resolve(java: &str, jar: &str, data_dir: &Path) -> Result<Self, SetupError> {
        let exe = std::env::current_exe().ok();
        Ok(Self {
            java: paths::java_program(java, data_dir)?,
            jar: paths::resolve_jar(jar, data_dir, exe.as_deref())?,
            working_dir: paths::working_dir(data_dir)?,
        })
    }
    /// Re-checks the paths right before spawning.
    pub fn check(&self) -> Result<(), SetupError> {
        if let JavaProgram::File(path) = &self.java {
            match std::fs::metadata(path) {
                Ok(meta) if meta.is_file() => {}
                Ok(_) => return Err(SetupError::JavaNotAFile { path: path.clone() }),
                Err(_) => return Err(SetupError::JavaMissing { path: path.clone() }),
            }
        }
        if !self.jar.is_file() {
            return Err(SetupError::JarNotAFile {
                path: self.jar.clone(),
            });
        }
        if !self.working_dir.is_dir() {
            return Err(SetupError::WorkingDir {
                path: self.working_dir.clone(),
            });
        }
        Ok(())
    }
    fn spawn_error(&self, error: &std::io::Error) -> SetupError {
        tracing::warn!(error = %error, "sign-in helper could not be started");
        match (&self.java, error.kind()) {
            (JavaProgram::OnPath(name), std::io::ErrorKind::NotFound) => {
                SetupError::JavaNotOnPath { name: name.clone() }
            }
            (JavaProgram::File(path), std::io::ErrorKind::NotFound) => {
                SetupError::JavaMissing { path: path.clone() }
            }
            (JavaProgram::File(path), std::io::ErrorKind::PermissionDenied) => {
                SetupError::JavaNotExecutable { path: path.clone() }
            }
            (_, std::io::ErrorKind::PermissionDenied) => SetupError::Spawn {
                program: self.java.display(),
                reason: "permission denied",
            },
            _ => SetupError::Spawn {
                program: self.java.display(),
                reason: "the system reported an unexpected failure",
            },
        }
    }
}

/// The settings and resolved helper command a sign-in, import or renewal uses.
pub struct SignInEnv {
    pub client_id: String,
    pub helper: Result<HelperCommand, SetupError>,
}
impl SignInEnv {
    pub fn new(java: &str, jar: &str, client_id: &str, data_dir: &Path) -> Self {
        Self {
            client_id: client_id.trim().to_owned(),
            helper: HelperCommand::resolve(java, jar, data_dir),
        }
    }
    fn command(&self) -> Result<&HelperCommand> {
        self.helper
            .as_ref()
            .map_err(Clone::clone)
            .map_err(Into::into)
    }
    fn client_id(&self) -> Result<&str> {
        if self.client_id.is_empty() {
            Err(ClientIdMissing.into())
        } else {
            Ok(&self.client_id)
        }
    }
}

/// Runs one request through the helper and returns the finished session.
pub fn helper(
    command: &HelperCommand,
    request: Value,
    timeout: Duration,
    events: impl Fn(Event),
) -> Result<Session> {
    if !request["client_id"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Err(ClientIdMissing.into());
    }
    command.check()?;
    let program: &std::ffi::OsStr = match &command.java {
        JavaProgram::OnPath(name) => std::ffi::OsStr::new(name),
        JavaProgram::File(path) => path.as_os_str(),
    };
    let mut process = Command::new(program);
    process
        .arg("-jar")
        .arg(&command.jar)
        // The helper must not inherit the launcher's working directory: that
        // directory may not exist, which makes process creation fail outright.
        .current_dir(&command.working_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // A windowed launcher must not flash a console window for the helper.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(0x0800_0000);
    }
    let mut child = process.spawn().map_err(|e| command.spawn_error(&e))?;
    let result = (|| -> Result<Session> {
        let mut stdin = child.stdin.take().context("Helper stdin unavailable")?;
        // The child may stall before reading stdin. Never let a pipe write bypass
        // the overall request deadline; killing the child also unblocks this writer.
        std::thread::spawn(move || {
            let _ = writeln!(stdin, "{}", request);
        });
        let stdout = child.stdout.take().context("Helper stdout unavailable")?;
        let (tx, rx) = mpsc::sync_channel(16);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match reader.by_ref().take(1024 * 1024 + 1).read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if line.len() > 1024 * 1024 {
                            let _ = tx.send(Err(anyhow::anyhow!("Helper output too large")));
                            break;
                        }
                        let parsed = serde_json::from_str::<Event>(&line)
                            .map_err(|_| anyhow::anyhow!("Malformed helper JSON event"));
                        if tx.send(parsed).is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        let _ = tx.send(Err(anyhow::anyhow!("Cannot read helper output")));
                        break;
                    }
                }
            }
        });
        let start = std::time::Instant::now();
        loop {
            let remaining = timeout.checked_sub(start.elapsed()).ok_or(HelperFailure {
                stage: "timeout".into(),
                status: None,
                network: true,
                code: Some("timeout".into()),
            })?;
            let event = rx.recv_timeout(remaining).map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => HelperFailure {
                    stage: "timeout".into(),
                    status: None,
                    network: true,
                    code: Some("timeout".into()),
                }
                .into(),
                _ => anyhow::anyhow!("Sign-in helper exited before returning a session"),
            })??;
            match &event {
                Event::Session {
                    session,
                    name,
                    uuid,
                    access_token,
                    expires_at,
                    owned,
                } => {
                    let s = Session {
                        name: name.clone(),
                        uuid: uuid.clone(),
                        access_token: access_token.clone(),
                        expires_at: *expires_at,
                        owned: *owned,
                        source: "hearth".into(),
                        raw: session.clone(),
                    };
                    anyhow::ensure!(
                        s.valid(),
                        "Account Expired or does not own Minecraft: Java Edition"
                    );
                    return Ok(s);
                }
                Event::Error {
                    stage,
                    status,
                    network,
                    code,
                    ..
                } => {
                    return Err(HelperFailure {
                        stage: stage.clone(),
                        status: *status,
                        network: *network,
                        code: code.clone(),
                    }
                    .into());
                }
                _ => events(event),
            }
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}
/// A finished import.
pub struct Imported {
    pub session: Session,
    /// A caveat to show next to the success message, for example that Hearth
    /// cannot renew a session that was issued to another client ID.
    pub notice: Option<String>,
}

/// Treat a token as usable only while it has this many seconds left.
const RENEW_MARGIN: u64 = 300;
/// How long a token with no stated expiry is trusted.
const UNKNOWN_EXPIRY: u64 = 3600;

fn same_client(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn span(expires_at: u64) -> String {
    let left = expires_at.saturating_sub(now());
    if left >= 7200 {
        format!("in about {} hours", left / 3600)
    } else if left >= 120 {
        format!("in about {} minutes", left / 60)
    } else {
        "within minutes".into()
    }
}

/// Which way an import can succeed, decided before any network call.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Route {
    /// Check the stored Minecraft token against Minecraft services and use it as is.
    Token {
        renewable: bool,
        notice: Option<String>,
    },
    /// Sign in with the Microsoft refresh token through the helper.
    Refresh,
}

/// Decides how a bundle of tokens can be imported. Pure: no network, no process.
fn route(
    bundle: &TokenBundle,
    client_id: &str,
    helper: Result<(), SetupError>,
) -> Result<Route, String> {
    let client_id = client_id.trim();
    let other_client = bundle
        .client_id
        .as_deref()
        .is_some_and(|c| !client_id.is_empty() && !same_client(c, client_id));
    let can_renew = bundle.refresh_token.is_some() && !client_id.is_empty() && !other_client;
    let token_usable = bundle.minecraft_token.as_deref().is_some_and(|t| {
        !t.is_empty()
            && bundle
                .minecraft_expires_at
                .is_none_or(|e| e > now() + RENEW_MARGIN)
    });
    if token_usable {
        let renewable = can_renew && helper.is_ok();
        let notice = (!renewable).then(|| {
            let why = if other_client {
                "This session was created with another client ID, so Hearth cannot renew it".to_owned()
            } else if client_id.is_empty() {
                "Hearth has no MSA Client ID, so it cannot renew this session".to_owned()
            } else if bundle.refresh_token.is_none() {
                "This file has no Microsoft refresh token, so Hearth cannot renew this session".to_owned()
            } else {
                match &helper {
                    Err(e) => format!("The sign-in helper is not available ({e}), so Hearth cannot renew this session"),
                    Ok(()) => "Hearth cannot renew this session".to_owned(),
                }
            };
            format!(
                "{why}. It expires {}. Use Sign in via Hearth for a session Hearth can renew.",
                span(bundle.minecraft_expires_at.unwrap_or(now() + UNKNOWN_EXPIRY))
            )
        });
        return Ok(Route::Token { renewable, notice });
    }
    if bundle.refresh_token.is_none() {
        return Err("The Minecraft access token has expired, and there is no Microsoft refresh token to renew it. Export a fresh token or use Sign in via Hearth.".into());
    }
    if other_client {
        return Err("This session was created with another client ID and can no longer be renewed. Use Sign in via Hearth instead.".into());
    }
    if client_id.is_empty() {
        return Err("This session has expired and Hearth has no MSA Client ID to renew it. Open Settings > Sign-in and add your client ID, or use Sign in via Hearth.".into());
    }
    helper.map_err(|e| format!("{e} Nothing was saved."))?;
    Ok(Route::Refresh)
}

fn renew_import(bundle: &TokenBundle, source: &str, env: &SignInEnv) -> Result<Imported> {
    let session = helper(
        env.command()?,
        json!({
            "command": "import",
            "client_id": env.client_id.trim(),
            "refresh_token": bundle.refresh_token.as_deref().unwrap_or_default()
        }),
        Duration::from_secs(120),
        |_| {},
    )
    .map_err(|e| anyhow::anyhow!("{e} Nothing was saved."))?;
    tracing::info!(
        account = %session.name,
        token = %tokenfile::mask(&session.access_token),
        "imported session was renewed through the helper"
    );
    Ok(Imported {
        session: Session {
            source: source.to_owned(),
            ..session
        },
        notice: None,
    })
}

/// Turns tokens found in a file or in Prism's account list into a session.
///
/// The cheapest valid route is used: an unexpired Minecraft access token is
/// checked against Minecraft services and imported as is. Only when that token
/// is missing, expired or rejected does the Microsoft refresh token get used,
/// through the helper and the client ID Hearth is configured with. Nothing is
/// written anywhere; the caller saves the returned session.
pub fn import_bundle(bundle: &TokenBundle, source: &str, env: &SignInEnv) -> Result<Imported> {
    let plan = route(bundle, &env.client_id, env.helper.clone().map(|_| ()))
        .map_err(|message| anyhow::anyhow!(message))?;
    match plan {
        Route::Refresh => renew_import(bundle, source, env),
        Route::Token { renewable, notice } => {
            let token = bundle.minecraft_token.as_deref().unwrap_or_default();
            let profile = match net::validate(token) {
                Ok(profile) => profile,
                Err(net::TokenError::Rejected) if renewable => {
                    return renew_import(bundle, source, env);
                }
                Err(net::TokenError::Rejected) => anyhow::bail!(
                    "Minecraft services rejected the access token, and Hearth cannot renew it. Export a fresh token or use Sign in via Hearth. Nothing was saved."
                ),
                Err(e) => anyhow::bail!("{e} Nothing was saved."),
            };
            let expiry_note = bundle.minecraft_expires_at.is_none().then(|| {
                String::from(
                    "The file does not say when this token expires, so Hearth treats it as valid for one hour. If Minecraft reports an expired session, import the file again.",
                )
            });
            let raw = if renewable {
                json!({"prism_refresh_token": bundle.refresh_token, "msa_client_id": env.client_id.trim()})
            } else {
                json!({"imported": true})
            };
            Ok(Imported {
                session: Session {
                    name: profile.name,
                    uuid: profile.uuid,
                    access_token: token.to_owned(),
                    expires_at: bundle
                        .minecraft_expires_at
                        .unwrap_or(now() + UNKNOWN_EXPIRY),
                    owned: true,
                    source: source.to_owned(),
                    raw,
                },
                notice: expiry_note.or(notice),
            })
        }
    }
}

/// Reads the Microsoft accounts Prism has stored, with the file they came from.
pub fn prism_accounts(
    configured: &str,
    data_dir: &Path,
) -> Result<(PathBuf, PrismAccounts), String> {
    let file = prism::locate(configured, data_dir)?;
    let bytes = std::fs::read(&file).map_err(|e| {
        tracing::warn!(error = %e, path = %file.display(), "Prism account list could not be read");
        format!(
            "{} could not be read. Check that you have permission to open it.",
            file.display()
        )
    })?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(format!(
            "{} is larger than 4 MB, so it is not a Prism account list.",
            file.display()
        ));
    }
    prism::parse_accounts(&bytes)
        .map(|accounts| (file.clone(), accounts))
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Imports one account from Prism's account list.
pub fn import_prism_account(account: &PrismAccount, env: &SignInEnv) -> Result<Imported> {
    let bundle = TokenBundle {
        minecraft_token: account.minecraft_token.clone(),
        minecraft_expires_at: account.minecraft_expires_at,
        refresh_token: account.refresh_token.clone(),
        client_id: account.client_id.clone(),
        name_hint: Some(account.name.clone()),
    };
    import_bundle(&bundle, "prism", env)
}

/// Imports a token file the user picked. The file is only read.
pub fn import_token_file(path: &Path, env: &SignInEnv) -> Result<Imported> {
    let bytes = std::fs::read(path).map_err(|e| {
        tracing::warn!(error = %e, path = %path.display(), "token file could not be read");
        anyhow::anyhow!(
            "{} could not be read. Check that the file exists and that you have permission to open it.",
            path.display()
        )
    })?;
    anyhow::ensure!(
        bytes.len() < 1024 * 1024,
        "{} is larger than 1 MB, so it is not a token file.",
        path.display()
    );
    let bundle =
        tokenfile::parse(&bytes).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    import_bundle(&bundle, "token", env)
}

/// Renews a session if Hearth can, and otherwise checks that it is still usable.
pub fn refresh(session: &Session, env: &SignInEnv) -> Result<Session> {
    anyhow::ensure!(
        session.source != "mock",
        "Mock authentication is for UI development only"
    );
    let full_session = session
        .raw
        .pointer("/msaToken/refreshToken")
        .and_then(Value::as_str)
        .is_some_and(|t| !t.is_empty());
    if full_session {
        return helper(
            env.command()?,
            json!({"command":"refresh","client_id":env.client_id()?, "session":session.raw}),
            Duration::from_secs(90),
            |_| {},
        );
    }
    if let Some(token) = session
        .raw
        .get("prism_refresh_token")
        .and_then(Value::as_str)
    {
        let renewed = helper(
            env.command()?,
            json!({"command":"import","client_id":env.client_id()?, "refresh_token":token}),
            Duration::from_secs(120),
            |_| {},
        )?;
        return Ok(Session {
            source: session.source.clone(),
            ..renewed
        });
    }
    anyhow::ensure!(
        session.valid(),
        "This imported session has expired and Hearth cannot renew it. Import it again, or use Sign in via Hearth."
    );
    Ok(session.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn session(raw: Value) -> Session {
        Session {
            name: "test".into(),
            uuid: "0".repeat(32),
            access_token: "fake".into(),
            expires_at: 0,
            owned: true,
            source: "test".into(),
            raw,
        }
    }
    #[test]
    fn expired_never_offline() {
        assert!(!session(Value::Null).valid());
    }
    #[test]
    fn renewability_is_derived_from_stored_material() {
        assert!(!session(Value::Null).renewable());
        assert!(!session(json!({"imported": true})).renewable());
        assert!(session(json!({"prism_refresh_token": "r"})).renewable());
        assert!(session(json!({"msaToken": {"refreshToken": "r"}})).renewable());
        assert!(!session(json!({"msaToken": {"refreshToken": ""}})).renewable());
    }
    fn bundle(
        token: Option<&str>,
        expires: Option<u64>,
        refresh: Option<&str>,
        client: Option<&str>,
    ) -> TokenBundle {
        TokenBundle {
            minecraft_token: token.map(str::to_owned),
            minecraft_expires_at: expires,
            refresh_token: refresh.map(str::to_owned),
            client_id: client.map(str::to_owned),
            name_hint: None,
        }
    }
    #[test]
    fn import_route_prefers_an_unexpired_token_and_says_when_it_cannot_renew_it() {
        let fresh = Some(now() + 86_400);
        // Matching client ID and a refresh token: renewable, no caveat.
        assert_eq!(
            route(
                &bundle(Some("t"), fresh, Some("r"), Some("mine")),
                "mine",
                Ok(())
            ),
            Ok(Route::Token {
                renewable: true,
                notice: None
            })
        );
        // Another client ID: still usable, but Hearth must say it cannot renew it.
        let Route::Token { renewable, notice } = route(
            &bundle(Some("t"), fresh, Some("r"), Some("theirs")),
            "mine",
            Ok(()),
        )
        .unwrap() else {
            panic!("expected the token route");
        };
        assert!(!renewable);
        let notice = notice.unwrap();
        assert!(notice.contains("another client ID"), "{notice}");
        assert!(notice.contains("Sign in via Hearth"), "{notice}");
        // No client ID configured.
        let Route::Token { renewable, notice } =
            route(&bundle(Some("t"), fresh, Some("r"), None), "", Ok(())).unwrap()
        else {
            panic!("expected the token route");
        };
        assert!(!renewable);
        assert!(notice.unwrap().contains("no MSA Client ID"));
        // Helper unavailable.
        let Route::Token { renewable, notice } = route(
            &bundle(Some("t"), fresh, Some("r"), Some("mine")),
            "mine",
            Err(SetupError::JavaNotOnPath {
                name: "java".into(),
            }),
        )
        .unwrap() else {
            panic!("expected the token route");
        };
        assert!(!renewable);
        assert!(notice.unwrap().contains("not found on PATH"));
        // No expiry stated is still usable.
        assert!(matches!(
            route(&bundle(Some("t"), None, None, None), "", Ok(())),
            Ok(Route::Token {
                renewable: false,
                ..
            })
        ));
    }
    #[test]
    fn import_route_needs_the_helper_only_when_the_token_is_gone() {
        let expired = Some(now() + 60);
        assert_eq!(
            route(
                &bundle(Some("t"), expired, Some("r"), Some("mine")),
                "mine",
                Ok(())
            ),
            Ok(Route::Refresh)
        );
        assert_eq!(
            route(&bundle(None, None, Some("r"), None), "mine", Ok(())),
            Ok(Route::Refresh)
        );
        let other = route(
            &bundle(None, None, Some("r"), Some("theirs")),
            "mine",
            Ok(()),
        )
        .unwrap_err();
        assert!(
            other.contains("another client ID") && other.contains("Sign in via Hearth"),
            "{other}"
        );
        let none = route(&bundle(None, None, Some("r"), None), "", Ok(())).unwrap_err();
        assert!(none.contains("Settings > Sign-in"), "{none}");
        let no_refresh = route(&bundle(None, None, None, None), "mine", Ok(())).unwrap_err();
        assert!(
            no_refresh.contains("no Microsoft refresh token"),
            "{no_refresh}"
        );
        let no_java = route(
            &bundle(None, None, Some("r"), None),
            "mine",
            Err(SetupError::JavaNotOnPath {
                name: "java".into(),
            }),
        )
        .unwrap_err();
        assert!(
            no_java.contains("PATH") && no_java.contains("Nothing was saved"),
            "{no_java}"
        );
        assert!(!no_java.contains("os error"), "{no_java}");
    }
    #[test]
    fn client_ids_compare_case_insensitively() {
        assert!(same_client("ABC-DEF", " abc-def "));
        assert!(!same_client("abc", "abd"));
    }
    #[test]
    fn cached_sessions_are_kept_only_for_failures_that_do_not_condemn_them() {
        let network: anyhow::Error = HelperFailure {
            stage: "msa".into(),
            status: None,
            network: true,
            code: None,
        }
        .into();
        let denied: anyhow::Error = HelperFailure {
            stage: "msa".into(),
            status: Some(403),
            network: false,
            code: None,
        }
        .into();
        let missing_java: anyhow::Error = SetupError::JavaNotOnPath {
            name: "java".into(),
        }
        .into();
        assert!(allows_cached_session(&network));
        assert!(allows_cached_session(&missing_java));
        assert!(allows_cached_session(&ClientIdMissing.into()));
        assert!(!allows_cached_session(&denied));
        assert!(!allows_cached_session(&anyhow::anyhow!("other")));
    }
    #[test]
    fn failures_name_the_setting_to_change() {
        let text = SetupError::JavaNotOnPath {
            name: "java".into(),
        }
        .to_string();
        assert!(
            text.contains("PATH") && text.contains("Settings > Sign-in"),
            "{text}"
        );
        assert!(!text.contains("os error"), "{text}");
        let text = HelperFailure {
            stage: "login".into(),
            status: None,
            network: false,
            code: Some("msa_invalid_client".into()),
        }
        .to_string();
        assert!(
            text.contains("Client ID") && text.contains("Settings > Sign-in"),
            "{text}"
        );
    }
}
