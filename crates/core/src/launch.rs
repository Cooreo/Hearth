use crate::*;
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::Path,
    process::{Child, Command, Stdio},
};
pub struct Identity<'a> {
    pub name: &'a str,
    pub uuid: &'a str,
    pub token: &'a str,
}
pub fn arguments(values: &[Value], vars: &BTreeMap<String, String>) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for item in values {
        match item {
            Value::String(s) => out.push(expand(s, vars)?),
            Value::Object(o) => {
                let rules = serde_json::from_value(o.get("rules").cloned().unwrap_or(Value::Null))?;
                if allowed(&rules) {
                    match &o["value"] {
                        Value::String(s) => out.push(expand(s, vars)?),
                        Value::Array(a) => {
                            for v in a {
                                out.push(expand(v.as_str().context("Invalid argument")?, vars)?);
                            }
                        }
                        _ => anyhow::bail!("Invalid conditional argument"),
                    }
                }
            }
            _ => anyhow::bail!("Invalid argument"),
        }
    }
    Ok(out)
}
fn expand(text: &str, vars: &BTreeMap<String, String>) -> Result<String> {
    let mut s = text.to_owned();
    for (k, v) in vars {
        s = s.replace(&format!("${{{k}}}"), v);
    }
    anyhow::ensure!(!s.contains("${"), "Unsupported launch argument: {s}");
    Ok(s)
}
pub fn spawn(
    root: &Path,
    instance: &Instance,
    v: &Version,
    java: &Path,
    id: Identity<'_>,
) -> Result<Child> {
    safe_component(&instance.id)?;
    let game = root.join("instances").join(&instance.id);
    std::fs::create_dir_all(&game)?;
    let native = root.join("versions").join(&v.id).join("natives");
    let mut cp = Vec::new();
    for l in &v.libraries {
        if allowed(&l.rules) {
            if let Some(a) = crate::install::library_artifact(l)? {
                let path = a.path.context("Missing library path")?;
                cp.push(crate::install::safe_join(&root.join("libraries"), &path)?);
            }
        }
    }
    cp.push(root.join("versions").join(&v.id).join("client.jar"));
    let sep = if cfg!(windows) { ";" } else { ":" };
    let classpath = cp
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join(sep);
    let assets = root.join("assets");
    let index = v
        .asset_index
        .as_ref()
        .and_then(|a| a.id.as_deref())
        .unwrap_or(&v.assets);
    let legacy = assets.join("virtual").join(index);
    // Legacy map_to_resources indexes must be copied into each isolated game directory.
    let index_file = assets.join("indexes").join(format!("{index}.json"));
    if let Ok(value) = read_json::<Value>(&index_file) {
        if value["map_to_resources"].as_bool() == Some(true) {
            if let Some(objects) = value["objects"].as_object() {
                for name in objects.keys() {
                    let src = crate::install::safe_join(&legacy, name)?;
                    let dest = crate::install::safe_join(&game.join("resources"), name)?;
                    if let Some(p) = dest.parent() {
                        std::fs::create_dir_all(p)?;
                    }
                    std::fs::copy(src, dest)?;
                }
            }
        }
    }
    let mut vars = BTreeMap::new();
    for (k, val) in [
        ("auth_player_name", id.name.to_owned()),
        ("auth_uuid", id.uuid.replace('-', "")),
        ("auth_access_token", id.token.to_owned()),
        ("auth_session", format!("token:{}:{}", id.token, id.uuid)),
        ("version_name", v.id.clone()),
        ("game_directory", game.to_string_lossy().into_owned()),
        ("assets_root", assets.to_string_lossy().into_owned()),
        ("game_assets", legacy.to_string_lossy().into_owned()),
        ("assets_index_name", index.to_owned()),
        ("user_type", "msa".into()),
        ("version_type", "release".into()),
        ("user_properties", "{}".into()),
        ("natives_directory", native.to_string_lossy().into_owned()),
        ("launcher_name", "Hearth".into()),
        ("launcher_version", env!("CARGO_PKG_VERSION").into()),
        ("classpath", classpath.clone()),
        ("classpath_separator", sep.into()),
        (
            "library_directory",
            root.join("libraries").to_string_lossy().into_owned(),
        ),
        ("clientid", String::new()),
        ("auth_xuid", String::new()),
    ] {
        vars.insert(k.into(), val);
    }
    let mut cmd = Command::new(java);
    cmd.current_dir(&game)
        .arg(format!("-Xmx{}M", instance.ram_mb.clamp(512, 65536)))
        .args(&instance.jvm_args);
    if let Some(a) = &v.arguments {
        cmd.args(arguments(&a.jvm, &vars)?);
    } else {
        cmd.arg(format!("-Djava.library.path={}", native.display()))
            .arg("-cp")
            .arg(classpath);
        if cfg!(target_os = "macos") {
            cmd.arg("-XstartOnFirstThread");
        }
    }
    if let Some(arg) = v
        .logging
        .pointer("/client/argument")
        .and_then(Value::as_str)
    {
        let file = v
            .logging
            .pointer("/client/file/id")
            .and_then(Value::as_str)
            .context("Missing logging id")?;
        let path = crate::install::safe_join(&root.join("logging"), file)?;
        cmd.arg(arg.replace("${path}", &path.to_string_lossy()));
    }
    cmd.arg(&v.main_class);
    if let Some(a) = &v.arguments {
        cmd.args(arguments(&a.game, &vars)?);
    } else {
        let s = v
            .minecraft_arguments
            .as_deref()
            .context("Missing game arguments")?;
        cmd.args(
            s.split_whitespace()
                .map(|s| expand(s, &vars))
                .collect::<Result<Vec<_>>>()?,
        );
    }
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Cannot launch Minecraft")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_does_not_split_spaces() {
        let mut m = BTreeMap::new();
        m.insert("game_directory".into(), "C:/My Worlds".into());
        let a = arguments(&[Value::String("${game_directory}".into())], &m).unwrap();
        assert_eq!(a, vec!["C:/My Worlds"]);
    }
}
