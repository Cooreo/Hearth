//! Reading a token file chosen by the user.
//!
//! There is no single standard for "a token file", so the reader accepts the
//! shapes a player is likely to have at hand and says exactly what it expected
//! when it finds none of them:
//!
//! * a Prism `accounts.json` that holds exactly one Microsoft account,
//! * a single Prism account object (`type`, `msa`, `ygg`, `profile`),
//! * a MinecraftAuth session (`minecraftToken`, `msaToken`),
//! * a flat object with a Minecraft access token (`access_token`, `accessToken`,
//!   `minecraft_access_token` or `token`).
//!
//! Whatever the shape, the access token is only trusted after Minecraft
//! services accept it; see `crate::import`.
use crate::prism;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TokenBundle {
    /// Minecraft access token.
    pub minecraft_token: Option<String>,
    /// Its expiry in epoch seconds, when the file states one.
    pub minecraft_expires_at: Option<u64>,
    /// Microsoft refresh token, when the file carries one.
    pub refresh_token: Option<String>,
    /// The MSA application the refresh token was issued to, when known.
    pub client_id: Option<String>,
    /// Profile name from the file, for messages before validation.
    pub name_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenFileError {
    NotJson,
    NotAnObject,
    NoToken,
    SeveralAccounts(usize),
    NoMicrosoftAccount,
}

impl std::fmt::Display for TokenFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotJson => write!(
                f,
                "This file is not valid JSON, so it cannot be a token file."
            ),
            Self::NotAnObject => write!(f, "This JSON file does not contain a token object."),
            Self::NoToken => write!(
                f,
                "No Minecraft access token was found in this file. Expected \"access_token\" (or \"accessToken\", \"minecraft_access_token\", \"token\", or a Prism \"ygg\" token). A Microsoft token alone is not enough; use Sign in via Hearth instead."
            ),
            Self::SeveralAccounts(n) => write!(
                f,
                "This Prism account list holds {n} Microsoft accounts. Use Import from Prism and pick the account you want."
            ),
            Self::NoMicrosoftAccount => write!(
                f,
                "This Prism account list has no Microsoft account with a Minecraft profile."
            ),
        }
    }
}

impl std::error::Error for TokenFileError {}

fn string(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn first_string(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| string(value, k))
}

fn seconds(value: &Value, key: &str) -> Option<u64> {
    let n = value.get(key)?.as_f64()?;
    if !n.is_finite() || n <= 0. {
        return None;
    }
    Some(if n > 100_000_000_000. {
        (n / 1000.) as u64
    } else {
        n as u64
    })
}

fn first_seconds(value: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|k| seconds(value, k))
}

fn from_prism(account: &prism::PrismAccount) -> TokenBundle {
    TokenBundle {
        minecraft_token: account.minecraft_token.clone(),
        minecraft_expires_at: account.minecraft_expires_at,
        refresh_token: account.refresh_token.clone(),
        client_id: account.client_id.clone(),
        name_hint: Some(account.name.clone()),
    }
}

/// Parses the contents of a token file.
pub fn parse(bytes: &[u8]) -> Result<TokenBundle, TokenFileError> {
    let root: Value = serde_json::from_slice(bytes).map_err(|_| TokenFileError::NotJson)?;
    if !root.is_object() {
        return Err(TokenFileError::NotAnObject);
    }
    // A complete Prism account list.
    if root.get("accounts").is_some() {
        return match prism::parse_accounts(bytes) {
            Ok(list) if list.accounts.len() == 1 => Ok(from_prism(&list.accounts[0])),
            Ok(list) => Err(TokenFileError::SeveralAccounts(list.accounts.len())),
            Err(prism::PrismError::NoMicrosoftAccount) => Err(TokenFileError::NoMicrosoftAccount),
            Err(_) => Err(TokenFileError::NoToken),
        };
    }
    // A single Prism account object.
    if root.get("type").is_some() || root.get("ygg").is_some() || root.get("msa").is_some() {
        return prism::parse_account(&root)
            .map(|a| from_prism(&a))
            .ok_or(TokenFileError::NoToken);
    }
    // A MinecraftAuth session.
    if let Some(minecraft) = root.get("minecraftToken").filter(|v| v.is_object()) {
        let msa = root
            .get("msaToken")
            .filter(|v| v.is_object())
            .unwrap_or(&Value::Null);
        let bundle = TokenBundle {
            minecraft_token: string(minecraft, "token"),
            minecraft_expires_at: first_seconds(minecraft, &["expireTimeMs", "expiresAt", "exp"]),
            refresh_token: string(msa, "refreshToken"),
            client_id: root
                .get("msaApplicationConfig")
                .and_then(|c| string(c, "clientId")),
            name_hint: root.get("minecraftProfile").and_then(|p| string(p, "name")),
        };
        return if bundle.minecraft_token.is_some() {
            Ok(bundle)
        } else {
            Err(TokenFileError::NoToken)
        };
    }
    // A flat token object.
    let bundle = TokenBundle {
        minecraft_token: first_string(
            &root,
            &[
                "access_token",
                "accessToken",
                "minecraft_access_token",
                "minecraftAccessToken",
                "token",
            ],
        ),
        minecraft_expires_at: first_seconds(&root, &["expires_at", "expiresAt", "exp"]),
        refresh_token: first_string(&root, &["refresh_token", "refreshToken"]),
        client_id: first_string(&root, &["client_id", "clientId"]),
        name_hint: first_string(&root, &["name", "username"]),
    };
    if bundle.minecraft_token.is_some() {
        Ok(bundle)
    } else {
        Err(TokenFileError::NoToken)
    }
}

/// A masked preview of a secret: enough to tell two tokens apart, never enough
/// to use one. Short secrets are hidden completely.
pub fn mask(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() < 12 {
        return "••••••••".into();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail} ({} characters)", chars.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flat_objects() {
        let b = parse(br#"{"access_token":"abc","expires_at":4000000000,"refresh_token":"r","client_id":"c"}"#).unwrap();
        assert_eq!(b.minecraft_token.as_deref(), Some("abc"));
        assert_eq!(b.minecraft_expires_at, Some(4_000_000_000));
        assert_eq!(b.refresh_token.as_deref(), Some("r"));
        assert_eq!(b.client_id.as_deref(), Some("c"));

        let b = parse(br#"{"accessToken":"abc","expiresAt":4000000000000}"#).unwrap();
        assert_eq!(b.minecraft_token.as_deref(), Some("abc"));
        assert_eq!(b.minecraft_expires_at, Some(4_000_000_000));

        let b = parse(br#"{"token":"abc"}"#).unwrap();
        assert_eq!(b.minecraft_token.as_deref(), Some("abc"));
        assert_eq!(b.minecraft_expires_at, None);
    }

    #[test]
    fn prism_shapes() {
        let single = json!({
            "type": "MSA",
            "msa-client-id": "client-a",
            "msa": {"token": "m", "refresh_token": "msa-refresh"},
            "ygg": {"token": "mc", "exp": 4_000_000_000u64},
            "profile": {"id": "0123456789abcdef0123456789abcdef", "name": "Alex"}
        });
        let b = parse(&serde_json::to_vec(&single).unwrap()).unwrap();
        assert_eq!(b.minecraft_token.as_deref(), Some("mc"));
        assert_eq!(b.refresh_token.as_deref(), Some("msa-refresh"));
        assert_eq!(b.client_id.as_deref(), Some("client-a"));
        assert_eq!(b.name_hint.as_deref(), Some("Alex"));

        let mut other = single.clone();
        other["profile"]["id"] = json!("fedcba9876543210fedcba9876543210");
        let list = json!({"formatVersion": 3, "accounts": [single.clone(), other]});
        assert_eq!(
            parse(&serde_json::to_vec(&list).unwrap()),
            Err(TokenFileError::SeveralAccounts(2))
        );
        // Prism itself keeps the first entry for a profile id and drops duplicates.
        let list = json!({"formatVersion": 3, "accounts": [single.clone(), single.clone()]});
        assert!(parse(&serde_json::to_vec(&list).unwrap()).is_ok());
        let list = json!({"formatVersion": 3, "accounts": [single]});
        assert!(parse(&serde_json::to_vec(&list).unwrap()).is_ok());
        let list = json!({"formatVersion": 3, "accounts": [{"type": "Offline"}]});
        assert_eq!(
            parse(&serde_json::to_vec(&list).unwrap()),
            Err(TokenFileError::NoMicrosoftAccount)
        );
    }

    #[test]
    fn minecraft_auth_sessions() {
        let b = parse(
            br#"{"minecraftToken":{"token":"mc","expireTimeMs":4000000000000},"msaToken":{"refreshToken":"r"},"msaApplicationConfig":{"clientId":"c"},"minecraftProfile":{"name":"Alex"}}"#,
        )
        .unwrap();
        assert_eq!(b.minecraft_token.as_deref(), Some("mc"));
        assert_eq!(b.minecraft_expires_at, Some(4_000_000_000));
        assert_eq!(b.refresh_token.as_deref(), Some("r"));
        assert_eq!(b.client_id.as_deref(), Some("c"));
        assert_eq!(b.name_hint.as_deref(), Some("Alex"));
    }

    #[test]
    fn rejects_files_without_a_minecraft_token() {
        assert_eq!(parse(b"nope"), Err(TokenFileError::NotJson));
        assert_eq!(parse(b"[1,2]"), Err(TokenFileError::NotAnObject));
        for text in [
            "{}",
            r#"{"access_token":""}"#,
            r#"{"access_token":"   "}"#,
            r#"{"refresh_token":"r"}"#,
            r#"{"access_token":42}"#,
        ] {
            assert_eq!(
                parse(text.as_bytes()),
                Err(TokenFileError::NoToken),
                "{text:?}"
            );
        }
        let message = TokenFileError::NoToken.to_string();
        assert!(message.contains("access_token"), "{message}");
        assert!(message.contains("Sign in via Hearth"), "{message}");
    }

    #[test]
    fn masking_never_reveals_a_usable_token() {
        assert_eq!(mask("short"), "••••••••");
        assert_eq!(mask("0123456789abcdef"), "0123…cdef (16 characters)");
        let token = "eyJhbGciOiJSUzI1NiJ9.payload.signature";
        let masked = mask(token);
        assert!(!masked.contains("payload"), "{masked}");
        assert!(!masked.contains("signature"), "{masked}");
    }
}
