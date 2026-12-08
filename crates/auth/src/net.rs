//! Validating a Minecraft access token against Minecraft services.
//!
//! A Microsoft OAuth token is not a Minecraft token, so an imported token is
//! only trusted after the profile and entitlements endpoints accept that very
//! token. Errors are plain language: nothing here surfaces a raw transport error.
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    /// 32 hexadecimal characters, without dashes.
    pub uuid: String,
    pub owned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenError {
    /// Minecraft services rejected the token (HTTP 401 or 403).
    Rejected,
    /// The token is valid but the account does not own Java Edition.
    NotOwned,
    /// The services could not be reached.
    Unreachable,
    /// The services answered with something Hearth could not use.
    Unexpected(String),
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected => write!(
                f,
                "Minecraft services rejected this access token. It may be a Microsoft token rather than a Minecraft token, or it may have expired."
            ),
            Self::NotOwned => write!(f, "This account does not own Minecraft: Java Edition."),
            Self::Unreachable => write!(
                f,
                "Minecraft services could not be reached. Check your internet connection and try again."
            ),
            Self::Unexpected(detail) => write!(f, "{detail}"),
        }
    }
}

impl std::error::Error for TokenError {}

fn get(client: &reqwest::blocking::Client, url: &str, token: &str) -> Result<Value, TokenError> {
    let response = client.get(url).bearer_auth(token).send().map_err(|e| {
        tracing::warn!(error = %e, "Minecraft services request failed");
        TokenError::Unreachable
    })?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(TokenError::Rejected);
    }
    if !status.is_success() {
        return Err(TokenError::Unexpected(format!(
            "Minecraft services answered with HTTP {}. Try again in a few minutes.",
            status.as_u16()
        )));
    }
    response.json::<Value>().map_err(|e| {
        tracing::warn!(error = %e, "Minecraft services response could not be read");
        TokenError::Unexpected(
            "Minecraft services returned a response Hearth could not read. Try again in a few minutes."
                .into(),
        )
    })
}

/// Checks the token against the profile and entitlements endpoints.
pub fn validate(token: &str) -> Result<Profile, TokenError> {
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| {
            tracing::warn!(error = %e, "HTTP client could not be created");
            TokenError::Unexpected(
                "Hearth could not create a secure connection. Restart Hearth and try again.".into(),
            )
        })?;
    let profile = get(
        &client,
        "https://api.minecraftservices.com/minecraft/profile",
        token,
    )?;
    let entitlements = get(
        &client,
        "https://api.minecraftservices.com/entitlements/mcstore",
        token,
    )?;
    let uuid: String = profile["id"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| *c != '-')
        .collect();
    let name = profile["name"].as_str().unwrap_or_default();
    if uuid.len() != 32 || !uuid.bytes().all(|b| b.is_ascii_hexdigit()) || name.is_empty() {
        return Err(TokenError::Unexpected(
            "Minecraft services returned a profile Hearth could not read. Try again in a few minutes."
                .into(),
        ));
    }
    let owned = entitlements["items"].as_array().is_some_and(|items| {
        items.iter().any(|i| {
            matches!(
                i["name"].as_str(),
                Some("game_minecraft" | "product_minecraft")
            )
        })
    });
    if !owned {
        return Err(TokenError::NotOwned);
    }
    Ok(Profile {
        name: name.to_owned(),
        uuid: uuid.to_ascii_lowercase(),
        owned,
    })
}
