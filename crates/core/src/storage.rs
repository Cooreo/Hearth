use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub selected: String,
    pub instances: Vec<Instance>,
    pub client_id: String,
    pub java: String,
    pub helper_java: String,
    /// Explicit path to auth-helper.jar; empty means the installed or bundled one.
    pub helper_jar: String,
    /// Prism Launcher data folder; empty means Prism's default folders.
    pub prism_dir: String,
    pub reduce_motion: bool,
    pub accent: [u8; 3],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            selected: "home".into(),
            instances: vec![Instance::default()],
            client_id: String::new(),
            java: String::new(),
            helper_java: String::new(),
            helper_jar: String::new(),
            prism_dir: String::new(),
            reduce_motion: false,
            accent: [237, 165, 89],
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub version: String,
    pub ram_mb: u32,
    pub jvm_args: Vec<String>,
    /// Mod loader id. Older settings files have no loader; empty means vanilla.
    #[serde(default)]
    pub loader: String,
    /// Total seconds spent in the game across all launches. Older settings
    /// files have no play time; missing means never played.
    #[serde(default)]
    pub play_seconds: u64,
}
impl Default for Instance {
    fn default() -> Self {
        Self {
            id: "home".into(),
            name: "My world".into(),
            version: String::new(),
            ram_mb: 4096,
            jvm_args: Vec::new(),
            loader: "vanilla".into(),
            play_seconds: 0,
        }
    }
}
pub fn data_dir() -> Result<PathBuf> {
    Ok(directories::ProjectDirs::from("dev", "Hearth", "Hearth")
        .context("Cannot find user data directory")?
        .data_dir()
        .to_owned())
}
pub fn read_json<T: serde::de::DeserializeOwned>(p: &Path) -> Result<T> {
    let size = std::fs::metadata(p)?.len();
    let limit = if p.file_name().is_some_and(|n| n == "settings.json") {
        256 * 1024
    } else {
        32 * 1024 * 1024
    };
    anyhow::ensure!(size <= limit, "JSON file too large");
    let data = std::fs::read(p)?;
    anyhow::ensure!(data.len() <= 32 * 1024 * 1024, "JSON file too large");
    Ok(serde_json::from_slice(&data)?)
}
pub fn write_json<T: Serialize>(p: &Path, value: &T) -> Result<()> {
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp = p.with_extension("tmp");
    std::fs::write(&temp, serde_json::to_vec(value)?)?;
    if cfg!(windows) && p.exists() {
        std::fs::remove_file(p)?;
    }
    std::fs::rename(temp, p)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn play_seconds_defaults_to_never_played() {
        // Settings files written before play time existed have no such field.
        let old: Instance = serde_json::from_str(
            r#"{"id":"a","name":"A","version":"1.21.4","ram_mb":4096,"jvm_args":[]}"#,
        )
        .unwrap();
        assert_eq!(old.play_seconds, 0);
        assert_eq!(old.loader, "");
        let mut played = old;
        played.play_seconds = 11_520;
        let json = serde_json::to_string(&played).unwrap();
        let back: Instance = serde_json::from_str(&json).unwrap();
        assert_eq!(back.play_seconds, 11_520);
    }
}
