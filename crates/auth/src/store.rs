//! Versioned, chunked keychain storage. Windows generic credentials have a small
//! per-item blob limit, much smaller than a complete MinecraftAuth session.
use crate::Session;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
struct Index {
    version: u32,
    generation: String,
    chunks: usize,
}
pub(crate) trait Vault {
    fn get(&self, key: &str) -> Result<Option<String>>;
    fn put(&self, key: &str, value: &str) -> Result<()>;
    fn delete(&self, key: &str) -> Result<()>;
}
pub(crate) struct Native;
/// Platform keychains report raw OS failures. They are logged for diagnostics
/// and replaced with a message that says what to do; nothing reaches the UI
/// that looks like a system error code.
fn keychain_error(action: &str, error: keyring::Error) -> anyhow::Error {
    tracing::warn!(error = %error, "keychain {action} failed");
    anyhow::anyhow!(
        "The system keychain could not {action} your accounts. Unlock the keychain (Windows: Credential Manager, macOS: Keychain) and try again."
    )
}
fn entry(key: &str) -> Result<keyring::Entry> {
    keyring::Entry::new("dev.hearth.launcher", key).map_err(|e| keychain_error("open", e))
}
impl Vault for Native {
    fn get(&self, key: &str) -> Result<Option<String>> {
        match entry(key)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error("read", e)),
        }
    }
    fn put(&self, key: &str, value: &str) -> Result<()> {
        entry(key)?
            .set_password(value)
            .map_err(|e| keychain_error("save", e))
    }
    fn delete(&self, key: &str) -> Result<()> {
        match entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_error("update", e)),
        }
    }
}
fn index(raw: &str) -> Result<Index> {
    let i: Index = serde_json::from_str(raw)?;
    anyhow::ensure!(
        i.version == 1
            && i.chunks <= 4096
            && !i.generation.is_empty()
            && i.generation.bytes().all(|c| c.is_ascii_digit()),
        "Invalid keychain index"
    );
    Ok(i)
}
fn key(i: &Index, n: usize) -> String {
    format!("accounts-{}-{n}", i.generation)
}
fn chunks(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let mut end = rest.len().min(900);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
    out
}
pub(crate) fn load(v: &impl Vault) -> Result<Vec<Session>> {
    let Some(raw) = v.get("accounts")? else {
        return Ok(Vec::new());
    };
    // Migrate the original unchunked collection on the next save.
    if raw.trim_start().starts_with('[') {
        return Ok(serde_json::from_str(&raw)?);
    }
    let i = index(&raw)?;
    let mut s = String::new();
    for n in 0..i.chunks {
        s.push_str(
            &v.get(&key(&i, n))?
                .context("Incomplete keychain session; sign in again")?,
        );
    }
    Ok(serde_json::from_str(&s)?)
}
pub(crate) fn save(v: &impl Vault, accounts: &[Session]) -> Result<()> {
    let data = serde_json::to_string(accounts)?;
    anyhow::ensure!(data.len() <= 3_000_000, "Too many stored accounts");
    let previous = v.get("accounts")?.and_then(|s| index(&s).ok());
    let pieces = chunks(&data);
    let i = Index {
        version: 1,
        generation: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
            .to_string(),
        chunks: pieces.len(),
    };
    let result = (|| -> Result<()> {
        for (n, chunk) in pieces.iter().enumerate() {
            v.put(&key(&i, n), chunk)?;
        }
        v.put("accounts", &serde_json::to_string(&i)?)?;
        Ok(())
    })();
    if result.is_err() {
        for n in 0..i.chunks {
            let _ = v.delete(&key(&i, n));
        }
        return result;
    }
    if let Some(old) = previous {
        for n in 0..old.chunks {
            let _ = v.delete(&key(&old, n));
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct Memory {
        values: RefCell<BTreeMap<String, String>>,
        fail: RefCell<bool>,
    }
    impl Vault for Memory {
        fn get(&self, k: &str) -> Result<Option<String>> {
            Ok(self.values.borrow().get(k).cloned())
        }
        fn put(&self, k: &str, v: &str) -> Result<()> {
            anyhow::ensure!(!*self.fail.borrow(), "injected failure");
            assert!(v.len() <= 900);
            self.values.borrow_mut().insert(k.into(), v.into());
            Ok(())
        }
        fn delete(&self, k: &str) -> Result<()> {
            self.values.borrow_mut().remove(k);
            Ok(())
        }
    }
    #[test]
    fn unicode_boundaries() {
        let data = "🔥".repeat(2000);
        let c = chunks(&data);
        assert!(c.iter().all(|s| s.len() <= 900));
        assert_eq!(c.concat(), data);
    }
    #[test]
    fn full_session_roundtrip_and_cleanup() {
        let v = Memory::default();
        let s = Session {
            name: "test".into(),
            uuid: "0".repeat(32),
            access_token: "x".repeat(16000),
            expires_at: u64::MAX,
            owned: true,
            source: "hearth".into(),
            raw: serde_json::json!({"large":"y".repeat(12000)}),
        };
        save(&v, &[s]).unwrap();
        assert_eq!(load(&v).unwrap()[0].access_token.len(), 16000);
        assert!(v.values.borrow().len() > 20);
        *v.fail.borrow_mut() = true;
        assert!(save(&v, &[]).is_err());
        assert_eq!(load(&v).unwrap().len(), 1);
        *v.fail.borrow_mut() = false;
        save(&v, &[]).unwrap();
        assert!(load(&v).unwrap().is_empty());
        assert_eq!(v.values.borrow().len(), 2);
    }
}
