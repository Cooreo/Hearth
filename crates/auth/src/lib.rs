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
#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub name: String,
    pub uuid: String,
    pub access_token: String,
    pub expires_at: u64,
    pub owned: bool,
    pub source: String,
    pub raw: Value,
}
impl Session {
    pub fn valid(&self) -> bool {
        self.owned && self.expires_at > now() && !self.access_token.is_empty()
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
mod store;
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
#[derive(Debug)]
struct HelperFailure {
    status: Option<u16>,
    network: bool,
}
impl std::fmt::Display for HelperFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.status == Some(403) {
            write!(
                f,
                "Sign-in denied (403). Switch modes or configure an approved MSA Client ID."
            )
        } else if self.network {
            write!(f, "Sign-in network unavailable or timed out")
        } else {
            write!(f, "Authentication failed. Sign in again or switch modes.")
        }
    }
}
impl std::error::Error for HelperFailure {}
pub fn allows_cached_session(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<HelperFailure>()
        .is_some_and(|e| e.network && e.status.is_none())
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
        message: String,
    },
}
pub fn helper(
    java: &Path,
    jar: &Path,
    request: Value,
    timeout: Duration,
    events: impl Fn(Event),
) -> Result<Session> {
    anyhow::ensure!(
        request["client_id"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty()),
        "Sign-in via Hearth requires MSA Client ID configuration. See README.md, or import an existing token file."
    );
    let mut child = Command::new(java)
        .arg("-jar")
        .arg(jar)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context(
            "Cannot start auth-helper.jar. Install Java 17+ and build the helper; see README.",
        )?;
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
                status: None,
                network: true,
            })?;
            let event = rx.recv_timeout(remaining).map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => HelperFailure {
                    status: None,
                    network: true,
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
                    status, network, ..
                } => {
                    return Err(HelperFailure {
                        status: *status,
                        network: *network,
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
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrismToken {
    access_token: String,
    refresh_token: String,
    token_type: String,
    expires_at: u64,
}
pub fn prism_token(path: &Path) -> Result<Session> {
    let bytes = std::fs::read(path)?;
    anyhow::ensure!(bytes.len() < 1024 * 1024, "Token file too large");
    let t: PrismToken =
        serde_json::from_slice(&bytes).context("Unsupported Prism token structure")?;
    anyhow::ensure!(
        !t.access_token.trim().is_empty()
            && !t.refresh_token.trim().is_empty()
            && t.token_type.eq_ignore_ascii_case("bearer"),
        "Invalid Prism token fields"
    );
    let expiry = if t.expires_at > 10_000_000_000 {
        t.expires_at / 1000
    } else {
        t.expires_at
    };
    anyhow::ensure!(
        expiry > now(),
        "Prism token expired; refresh it in Prism or sign in via Hearth"
    );
    // A Microsoft OAuth token is NOT a Minecraft token. Only trust an import after the
    // Minecraft services profile AND ownership endpoints accept that very token.
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()?;
    let profile: Value = client
        .get("https://api.minecraftservices.com/minecraft/profile")
        .bearer_auth(&t.access_token)
        .send()?
        .error_for_status()?
        .json()?;
    let ent: Value = client
        .get("https://api.minecraftservices.com/entitlements/mcstore")
        .bearer_auth(&t.access_token)
        .send()?
        .error_for_status()?
        .json()?;
    let owned = ent["items"].as_array().is_some_and(|items| {
        items.iter().any(|i| {
            matches!(
                i["name"].as_str(),
                Some("game_minecraft" | "product_minecraft")
            )
        })
    });
    anyhow::ensure!(owned, "Account does not own Minecraft: Java Edition");
    let name = profile["name"]
        .as_str()
        .context("Missing account name")?
        .to_owned();
    let uuid = profile["id"].as_str().context("Missing UUID")?.to_owned();
    anyhow::ensure!(
        uuid.len() == 32 && uuid.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid account UUID"
    );
    tracing::info!("Prism session validated");
    Ok(Session {
        name,
        uuid,
        access_token: t.access_token,
        expires_at: expiry,
        owned,
        source: "prism".into(),
        raw: json!({"imported":true}),
    })
}
pub fn prism_root() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("prism-launcher"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|p| PathBuf::from(p).join("Library/Application Support/PrismLauncher"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
            .map(|p| p.join("PrismLauncher"))
    }
}
pub fn prism() -> Result<Session> {
    let root = prism_root()
        .context("Prism storage unavailable")?
        .join("profiles");
    for p in std::fs::read_dir(root)? {
        let p = p?.path().join("auth_token.json");
        if p.is_file() {
            match prism_token(&p) {
                Ok(s) => return Ok(s),
                Err(_) => tracing::error!("Prism token import failed; use standalone sign-in"),
            }
        }
    }
    anyhow::bail!("No compatible Prism token found. Use Sign-in via Hearth.")
}
pub fn refresh(s: &Session, java: &Path, jar: &Path, client_id: &str) -> Result<Session> {
    anyhow::ensure!(
        s.source != "mock",
        "Mock authentication is for UI development only"
    );
    if s.source == "hearth" {
        helper(
            java,
            jar,
            json!({"command":"refresh","client_id":client_id,"session":s.raw}),
            Duration::from_secs(90),
            |_| {},
        )
    } else {
        anyhow::ensure!(
            s.valid(),
            "Account Expired: refresh in Prism or sign in via Hearth"
        );
        Ok(s.clone())
    }
}
/// Prefer an explicit per-user helper override, otherwise use the portable bundle
/// next to the native executable. Called from authentication workers only.
pub fn helper_jar(data_dir: &Path) -> PathBuf {
    let configured = data_dir.join("auth-helper.jar");
    if configured.is_file() {
        return configured;
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join("auth-helper.jar")))
        .filter(|p| p.is_file())
        .unwrap_or(configured)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_never_offline() {
        let s = Session {
            name: "test".into(),
            uuid: "test".into(),
            access_token: "fake".into(),
            expires_at: 0,
            owned: true,
            source: "test".into(),
            raw: Value::Null,
        };
        assert!(!s.valid());
    }
    #[test]
    fn invalid_prism_fields() {
        for v in [
            json!({}),
            json!({"accessToken":"","refreshToken":"x","tokenType":"bearer","expiresAt":9999999999u64}),
            json!({"accessToken":"x","refreshToken":"y","tokenType":"basic","expiresAt":9999999999u64}),
        ] {
            assert!(
                !serde_json::from_value::<PrismToken>(v.clone())
                    .map(|t| !t.access_token.is_empty()
                        && !t.refresh_token.is_empty()
                        && t.token_type == "bearer")
                    .unwrap_or(false)
            );
        }
    }
}

