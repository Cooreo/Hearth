use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Manifest {
    pub versions: Vec<VersionEntry>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct VersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub sha1: String,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub id: String,
    pub main_class: String,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default)]
    pub downloads: BTreeMap<String, Artifact>,
    pub asset_index: Option<Artifact>,
    #[serde(default)]
    pub assets: String,
    pub java_version: Option<JavaVersion>,
    pub arguments: Option<Arguments>,
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub logging: Value,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersion {
    pub major_version: u32,
    pub component: String,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Artifact {
    pub url: String,
    #[serde(default)]
    pub sha1: String,
    #[serde(default)]
    pub size: u64,
    pub path: Option<String>,
    pub id: Option<String>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Library {
    pub name: String,
    pub downloads: Option<LibraryDownloads>,
    pub rules: Option<Vec<Rule>>,
    pub natives: Option<BTreeMap<String, String>>,
    pub extract: Option<Value>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LibraryDownloads {
    pub artifact: Option<Artifact>,
    #[serde(default)]
    pub classifiers: BTreeMap<String, Artifact>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Rule {
    pub action: String,
    pub os: Option<OsRule>,
    pub features: Option<BTreeMap<String, bool>>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
    pub version: Option<String>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<Value>,
    #[serde(default)]
    pub jvm: Vec<Value>,
}
pub fn os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}
pub fn allowed(rules: &Option<Vec<Rule>>) -> bool {
    let Some(rules) = rules else {
        return true;
    };
    let mut result = false;
    for rule in rules {
        let matches_os = rule.os.as_ref().is_none_or(|o| {
            o.name.as_deref().is_none_or(|n| n == os())
                && o.arch.as_deref().is_none_or(|a| {
                    a == std::env::consts::ARCH || (a == "x86" && cfg!(target_arch = "x86"))
                })
                && o.version.as_ref().is_none_or(|v| {
                    std::env::var("HEARTH_OS_VERSION")
                        .ok()
                        .is_some_and(|s| regex::Regex::new(v).is_ok_and(|r| r.is_match(&s)))
                })
        });
        let matches_features = rule
            .features
            .as_ref()
            .is_none_or(|f| f.values().all(|v| !v));
        if matches_os && matches_features {
            result = rule.action == "allow";
        }
    }
    result
}
pub fn safe_component(s: &str) -> anyhow::Result<&str> {
    anyhow::ensure!(
        !s.is_empty()
            && s.len() < 180
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            && s != "."
            && s != "..",
        "Unsafe file name"
    );
    Ok(s)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        for n in ["../escape", "..", "/root", "a\\b", ""] {
            assert!(safe_component(n).is_err());
        }
        assert!(safe_component("26.3").is_ok());
    }
    #[test]
    fn rule_order() {
        let r = |action: &str| Rule {
            action: action.into(),
            os: None,
            features: None,
        };
        assert!(allowed(&None));
        assert!(!allowed(&Some(vec![r("allow"), r("disallow")])));
    }
    #[test]
    fn eras() {
        for (id, java) in [
            ("b1.7.3", 8),
            ("1.8.9", 8),
            ("1.12.2", 8),
            ("1.16.5", 8),
            ("1.21.11", 21),
            ("26.3", 25),
        ] {
            let value = serde_json::json!({"id":id,"mainClass":"Main","javaVersion":{"majorVersion":java,"component":"test"}});
            let v: Version = serde_json::from_value(value).unwrap();
            assert_eq!(v.java_version.unwrap().major_version, java);
        }
    }
}
