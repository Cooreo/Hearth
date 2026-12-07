//! Reading Prism Launcher's account list.
//!
//! Prism stores every account in `<data folder>/accounts.json` (format version
//! 3). The structure mirrors `AccountData::resumeStateFromV3` and
//! `AccountList::loadV3` in Prism's `launcher/minecraft/auth` sources. Hearth
//! only reads the file; it never writes to it.
use serde_json::Value;
use std::path::{Path, PathBuf};

/// One Microsoft account as Prism saved it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrismAccount {
    pub name: String,
    /// 32 hexadecimal characters, without dashes.
    pub uuid: String,
    pub active: bool,
    /// The MSA application the refresh token was issued to (`msa-client-id`).
    pub client_id: Option<String>,
    /// Microsoft refresh token (`msa.refresh_token`).
    pub refresh_token: Option<String>,
    /// Minecraft access token (`ygg.token`).
    pub minecraft_token: Option<String>,
    /// Expiry of the Minecraft access token in epoch seconds (`ygg.exp`).
    pub minecraft_expires_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrismAccounts {
    pub format_version: u64,
    pub accounts: Vec<PrismAccount>,
    /// Entries without a usable Microsoft profile (offline or damaged entries).
    pub skipped: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrismError {
    NotJson,
    NotAnObject,
    UnsupportedVersion(u64),
    MissingAccounts,
    NoMicrosoftAccount,
}

impl std::fmt::Display for PrismError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotJson => write!(
                f,
                "This file is not valid JSON, so it is not a Prism accounts.json."
            ),
            Self::NotAnObject => write!(f, "This JSON file does not contain a Prism account list."),
            Self::UnsupportedVersion(v) => write!(
                f,
                "This Prism account list uses format version {v}; Hearth reads version 3. Update Prism and start it once so it rewrites accounts.json, then import again."
            ),
            Self::MissingAccounts => {
                write!(f, "This Prism account list has no \"accounts\" array.")
            }
            Self::NoMicrosoftAccount => write!(
                f,
                "Prism has no Microsoft account with a Minecraft profile. Add the account in Prism, start Prism once so it signs in, then import again."
            ),
        }
    }
}

impl std::error::Error for PrismError {}

fn string(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn seconds(value: &Value, key: &str) -> Option<u64> {
    let n = value.get(key)?.as_f64()?;
    if !n.is_finite() || n <= 0. {
        return None;
    }
    // Tolerate milliseconds, as some exporters write them.
    Some(if n > 100_000_000_000. {
        (n / 1000.) as u64
    } else {
        n as u64
    })
}

fn uuid32(value: Option<String>) -> Option<String> {
    let compact: String = value?.chars().filter(|c| *c != '-').collect();
    (compact.len() == 32 && compact.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| compact.to_ascii_lowercase())
}

/// Parses one Prism account entry. Returns `None` for offline accounts and for
/// entries without a usable Minecraft profile.
pub fn parse_account(value: &Value) -> Option<PrismAccount> {
    if !value.is_object() || string(value, "type")?.to_ascii_uppercase() != "MSA" {
        return None;
    }
    let profile = value.get("profile")?;
    let uuid = uuid32(string(profile, "id"))?;
    let name = string(profile, "name")?;
    let msa = value.get("msa").unwrap_or(&Value::Null);
    let ygg = value.get("ygg").unwrap_or(&Value::Null);
    Some(PrismAccount {
        name,
        uuid,
        active: value
            .get("active")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        client_id: string(value, "msa-client-id"),
        refresh_token: string(msa, "refresh_token"),
        // Prism used the literal "offline" for offline accounts in older versions.
        minecraft_token: string(ygg, "token").filter(|t| t != "offline" && t != "0"),
        minecraft_expires_at: seconds(ygg, "exp"),
    })
}

/// Parses the contents of a Prism `accounts.json`.
pub fn parse_accounts(bytes: &[u8]) -> Result<PrismAccounts, PrismError> {
    let root: Value = serde_json::from_slice(bytes).map_err(|_| PrismError::NotJson)?;
    let root = root.as_object().ok_or(PrismError::NotAnObject)?;
    let format_version = root
        .get("formatVersion")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    if format_version != 3 {
        return Err(PrismError::UnsupportedVersion(format_version));
    }
    let list = root
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or(PrismError::MissingAccounts)?;
    let mut accounts: Vec<PrismAccount> = Vec::new();
    let mut skipped = 0;
    for entry in list {
        match parse_account(entry) {
            // Prism keeps the first entry for a profile id and ignores later duplicates.
            Some(account) if !accounts.iter().any(|a| a.uuid == account.uuid) => {
                accounts.push(account)
            }
            _ => skipped += 1,
        }
    }
    if accounts.is_empty() {
        return Err(PrismError::NoMicrosoftAccount);
    }
    Ok(PrismAccounts {
        format_version,
        accounts,
        skipped,
    })
}

/// Folders Prism uses by default, most likely first. Documented at
/// <https://prismlauncher.org/wiki/getting-started/data-location/>.
pub fn default_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if cfg!(windows) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            out.push(PathBuf::from(appdata).join("PrismLauncher"));
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            out.push(PathBuf::from(home).join("scoop/persist/prismlauncher"));
        }
    } else if cfg!(target_os = "macos") {
        if let Some(home) = std::env::var_os("HOME") {
            out.push(PathBuf::from(home).join("Library/Application Support/PrismLauncher"));
        }
    } else {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            out.push(PathBuf::from(xdg).join("PrismLauncher"));
        }
        if let Some(home) = std::env::var_os("HOME") {
            out.push(PathBuf::from(&home).join(".local/share/PrismLauncher"));
            out.push(
                PathBuf::from(&home)
                    .join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher"),
            );
        }
    }
    out
}

/// Finds the account list. An explicit setting may point at the Prism data
/// folder or directly at `accounts.json`; relative settings resolve against the
/// Hearth data folder. Without a setting the default Prism folders are tried.
pub fn locate(configured: &str, data_dir: &Path) -> Result<PathBuf, String> {
    let configured = crate::paths::clean(configured);
    if !configured.is_empty() {
        let path =
            crate::paths::configured_path(configured, data_dir).map_err(|e| e.to_string())?;
        let file = if path.is_dir() {
            path.join("accounts.json")
        } else {
            path
        };
        return if file.is_file() {
            Ok(file)
        } else {
            Err(format!(
                "No Prism account list at {}. Open Settings > Prism import and choose the folder that contains accounts.json.",
                file.display()
            ))
        };
    }
    let tried = default_dirs();
    tried
        .iter()
        .map(|d| d.join("accounts.json"))
        .find(|f| f.is_file())
        .ok_or_else(|| {
            format!(
                "Prism's accounts.json was not found in its default folders ({}). Open Settings > Prism import and choose your Prism data folder, or use Sign in via Hearth.",
                tried
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn account(id: &str, name: &str, client: &str) -> Value {
        json!({
            "active": true,
            "type": "MSA",
            "msa-client-id": client,
            "msa": {"iat": 1, "exp": 2, "token": "msa-access", "refresh_token": "msa-refresh"},
            "utoken": {"iat": 1, "exp": 2, "token": "user"},
            "xrp-mc": {"iat": 1, "exp": 2, "token": "mojang"},
            "ygg": {"iat": 1, "exp": 4_000_000_000u64, "token": "minecraft-access"},
            "profile": {
                "id": id,
                "name": name,
                "skin": {"id": "s", "url": "https://example.test/skin", "variant": "CLASSIC"},
                "capes": []
            },
            "entitlement": {"ownsMinecraft": true, "canPlayMinecraft": true}
        })
    }

    #[test]
    fn reads_the_current_prism_format() {
        let bytes = serde_json::to_vec(&json!({
            "formatVersion": 3,
            "accounts": [
                account("0123456789abcdef0123456789abcdef", "Alex", "client-a"),
                {"type": "Offline", "ygg": {"token": "0"}, "profile": {"id": "0", "name": "Steve"}},
                {"type": "MSA", "profile": {"id": "no-name"}},
                account("0123456789abcdef0123456789abcdef", "Duplicate", "client-b")
            ]
        }))
        .unwrap();
        let parsed = parse_accounts(&bytes).unwrap();
        assert_eq!(parsed.format_version, 3);
        assert_eq!(parsed.skipped, 3);
        let a = &parsed.accounts[0];
        assert_eq!(a.name, "Alex");
        assert_eq!(a.uuid, "0123456789abcdef0123456789abcdef");
        assert!(a.active);
        assert_eq!(a.client_id.as_deref(), Some("client-a"));
        assert_eq!(a.refresh_token.as_deref(), Some("msa-refresh"));
        assert_eq!(a.minecraft_token.as_deref(), Some("minecraft-access"));
        assert_eq!(a.minecraft_expires_at, Some(4_000_000_000));
    }

    #[test]
    fn dashed_uuids_and_millisecond_expiry_are_normalised() {
        let mut entry = account("01234567-89ab-cdef-0123-456789abcdef", "Alex", "client-a");
        entry["ygg"]["exp"] = json!(4_000_000_000_000u64);
        entry["ygg"]["token"] = json!("offline");
        let parsed = parse_account(&entry).unwrap();
        assert_eq!(parsed.uuid, "0123456789abcdef0123456789abcdef");
        assert_eq!(parsed.minecraft_expires_at, Some(4_000_000_000));
        assert_eq!(parsed.minecraft_token, None);
    }

    #[test]
    fn rejects_other_shapes_with_specific_reasons() {
        assert_eq!(parse_accounts(b"not json"), Err(PrismError::NotJson));
        assert_eq!(parse_accounts(b"[]"), Err(PrismError::NotAnObject));
        assert_eq!(
            parse_accounts(br#"{"formatVersion":2,"accounts":[]}"#),
            Err(PrismError::UnsupportedVersion(2))
        );
        assert_eq!(
            parse_accounts(br#"{"accounts":[]}"#),
            Err(PrismError::UnsupportedVersion(0))
        );
        assert_eq!(
            parse_accounts(br#"{"formatVersion":3}"#),
            Err(PrismError::MissingAccounts)
        );
        assert_eq!(
            parse_accounts(br#"{"formatVersion":3,"accounts":[{"type":"Offline"}]}"#),
            Err(PrismError::NoMicrosoftAccount)
        );
        assert!(
            PrismError::UnsupportedVersion(2)
                .to_string()
                .contains("version 3")
        );
    }

    #[test]
    fn explicit_location_accepts_folder_or_file() {
        let data = std::env::temp_dir().join(format!("hearth-prism-{}", std::process::id()));
        let prism = data.join("PrismLauncher");
        std::fs::create_dir_all(&prism).unwrap();
        std::fs::write(prism.join("accounts.json"), b"{}").unwrap();
        assert_eq!(
            locate("PrismLauncher", &data),
            Ok(prism.join("accounts.json"))
        );
        assert_eq!(
            locate("PrismLauncher/accounts.json", &data),
            Ok(prism.join("accounts.json"))
        );
        let missing = locate("nowhere", &data).unwrap_err();
        assert!(missing.contains("nowhere"), "{missing}");
        assert!(missing.contains("Settings > Prism import"), "{missing}");
        std::fs::remove_dir_all(data).unwrap();
    }
}
