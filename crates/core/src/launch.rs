use crate::*;
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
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
    extra_game_args: &[String],
) -> Result<Child> {
    safe_component(&instance.id)?;
    let game = root.join("instances").join(&instance.id);
    std::fs::create_dir_all(&game)?;
    let native = root.join("versions").join(&v.id).join("natives");
    let mut cp = Vec::new();
    for l in &v.libraries {
        if allowed(&l.rules)
            && let Some(a) = crate::install::library_artifact(l)?
        {
            let path = a.path.context("Missing library path")?;
            cp.push(crate::install::safe_join(&root.join("libraries"), &path)?);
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
    if let Ok(value) = read_json::<Value>(&index_file)
        && value["map_to_resources"].as_bool() == Some(true)
        && let Some(objects) = value["objects"].as_object()
    {
        for name in objects.keys() {
            let src = crate::install::safe_join(&legacy, name)?;
            let dest = crate::install::safe_join(&game.join("resources"), name)?;
            if let Some(p) = dest.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::copy(src, dest)?;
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
    cmd.args(extra_game_args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    // Hearth is a windowed app with no console of its own; without this,
    // Windows opens a separate console window for the Java game process.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.spawn().context("Cannot launch Minecraft")
}
/// Creates the instance's logs folder if needed, prunes old game logs
/// (keeping the 10 newest `game-*.log` files), and returns the path of a
/// fresh timestamped log file for this launch.
pub fn create_game_log(root: &Path, instance: &Instance, now: u64) -> Result<PathBuf> {
    safe_component(&instance.id)?;
    let dir = root.join("instances").join(&instance.id).join("logs");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("game-{}.log", log_stamp(now)));
    std::fs::File::create(&path)?;
    let mut logs: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("game-") && n.ends_with(".log"))
        })
        .collect();
    logs.sort();
    while logs.len() > 10 {
        let _ = std::fs::remove_file(logs.remove(0));
    }
    Ok(path)
}
fn log_stamp(secs: u64) -> String {
    // Compact YYYYMMDD-HHMMSS: colons are illegal in Windows filenames.
    let (date, time) = date_time(secs);
    format!("{}-{}", date.replace('-', ""), time.replace(':', ""))
}
/// Formats seconds since the Unix epoch as `YYYY-MM-DD HH:MM:SS` (UTC).
pub fn format_date_time(secs: u64) -> String {
    let (date, time) = date_time(secs);
    format!("{date} {time}")
}
fn date_time(secs: u64) -> (String, String) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil-from-days algorithm (Howard Hinnant), proleptic Gregorian.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let y = if m <= 2 { y + 1 } else { y };
    (
        format!("{y:04}-{m:02}-{d:02}"),
        format!("{:02}:{:02}:{:02}", rem / 3600, (rem % 3600) / 60, rem % 60),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn date_time_known_epochs() {
        assert_eq!(date_time(0), ("1970-01-01".into(), "00:00:00".into()));
        assert_eq!(
            date_time(1_000_000_000),
            ("2001-09-09".into(), "01:46:40".into())
        );
        assert_eq!(
            date_time(1_700_000_000),
            ("2023-11-14".into(), "22:13:20".into())
        );
        // 2000 was a leap year.
        assert_eq!(
            date_time(951_782_400),
            ("2000-02-29".into(), "00:00:00".into())
        );
        assert_eq!(format_date_time(0), "1970-01-01 00:00:00");
    }
    #[test]
    fn game_log_keeps_ten_newest() {
        let root = std::env::temp_dir().join(format!("hearth-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let instance = Instance::default();
        let dir = root.join("instances/home/logs");
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..12 {
            std::fs::write(dir.join(format!("game-2020{i:02}-01.log")), b"old").unwrap();
        }
        std::fs::write(dir.join("keep-me.txt"), b"x").unwrap();
        let path = create_game_log(&root, &instance, 1_700_000_000).unwrap();
        assert_eq!(path.file_name().unwrap(), "game-20231114-221320.log");
        assert!(path.is_file());
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        // 12 old logs + the new one = 13 candidates; the 3 oldest are pruned,
        // unrelated files are left alone.
        assert_eq!(names.len(), 11);
        assert!(names.contains(&"keep-me.txt".to_owned()));
        assert!(!names.contains(&"game-202000-01.log".to_owned()));
        assert!(names.contains(&"game-20231114-221320.log".to_owned()));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn replacement_does_not_split_spaces() {
        let mut m = BTreeMap::new();
        m.insert("game_directory".into(), "C:/My Worlds".into());
        let a = arguments(&[Value::String("${game_directory}".into())], &m).unwrap();
        assert_eq!(a, vec!["C:/My Worlds"]);
    }
}
