use crate::{
    download::{Downloader, extract_zip},
    *,
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
pub fn manifest(d: &Downloader, root: &Path) -> Result<Manifest> {
    let file = root.join("manifest.json");
    match d.json(MANIFEST) {
        Ok(v) => {
            write_json(&file, &v)?;
            Ok(v)
        }
        Err(e) => read_json(&file).with_context(|| format!("Cannot load versions: {e}")),
    }
}
pub fn version(d: &Downloader, root: &Path, entry: &VersionEntry) -> Result<Version> {
    safe_component(&entry.id)?;
    let file = root.join("versions").join(&entry.id).join("version.json");
    d.get(&entry.url, &file, &entry.sha1)?;
    read_json(&file)
}
pub fn library_artifact(lib: &Library) -> Result<Option<Artifact>> {
    if let Some(d) = &lib.downloads {
        return Ok(d.artifact.clone());
    }
    // Old metadata uses Maven coordinates instead of download descriptors.
    let c: Vec<_> = lib.name.split(':').collect();
    anyhow::ensure!(c.len() >= 3, "Invalid library coordinate");
    let p = format!(
        "{}/{}/{}/{}-{}.jar",
        c[0].replace('.', "/"),
        c[1],
        c[2],
        c[1],
        c[2]
    );
    Ok(Some(Artifact {
        url: format!("https://libraries.minecraft.net/{p}"),
        path: Some(p),
        ..Default::default()
    }))
}
pub fn safe_join(root: &Path, relative: &str) -> Result<PathBuf> {
    anyhow::ensure!(
        !relative.contains('\\')
            && !relative.contains(':')
            && !Path::new(relative).is_absolute()
            && Path::new(relative)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        "Unsafe relative path"
    );
    Ok(root.join(relative))
}
pub fn install(
    d: &Downloader,
    root: &Path,
    v: &Version,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<()> {
    safe_component(&v.id)?;
    let mut jobs = Vec::new();
    let client = v
        .downloads
        .get("client")
        .context("Version has no Java client")?;
    jobs.push((
        client.url.clone(),
        root.join("versions").join(&v.id).join("client.jar"),
        client.sha1.clone(),
        client.size,
    ));
    let mut native_files = Vec::new();
    for lib in &v.libraries {
        if !allowed(&lib.rules) {
            continue;
        }
        if let Some(a) = library_artifact(lib)? {
            let p = a.path.context("Missing library path")?;
            jobs.push((
                a.url,
                safe_join(&root.join("libraries"), &p)?,
                a.sha1,
                a.size,
            ));
        }
        if let (Some(n), Some(dl)) = (&lib.natives, &lib.downloads)
            && let Some(key) = n.get(os())
        {
            let key = key.replace(
                "${arch}",
                if cfg!(target_pointer_width = "64") {
                    "64"
                } else {
                    "32"
                },
            );
            if let Some(a) = dl.classifiers.get(&key) {
                let path = safe_join(
                    &root.join("libraries"),
                    a.path.as_deref().context("Missing native path")?,
                )?;
                jobs.push((a.url.clone(), path.clone(), a.sha1.clone(), a.size));
                native_files.push(path);
            }
        }
    }
    if let Some(log) = v.logging.pointer("/client/file") {
        let a: Artifact = serde_json::from_value(log.clone())?;
        let id = a.id.context("Missing logging file id")?;
        jobs.push((
            a.url,
            safe_join(&root.join("logging"), &id)?,
            a.sha1,
            a.size,
        ));
    }
    d.parallel(&jobs, progress)?;
    let native_dir = root.join("versions").join(&v.id).join("natives");
    std::fs::create_dir_all(&native_dir)?;
    for path in native_files {
        extract_zip(&path, &native_dir)?;
    }
    if let Some(index) = &v.asset_index {
        let id = index.id.as_deref().context("Missing asset index id")?;
        safe_component(id)?;
        let path = root.join("assets/indexes").join(format!("{id}.json"));
        d.get_with_size(&index.url, &path, &index.sha1, index.size)?;
        let assets: Value = read_json(&path)?;
        let objects = assets["objects"]
            .as_object()
            .context("Invalid asset index")?;
        let mut assets_jobs = Vec::new();
        for object in objects.values() {
            let hash = object["hash"].as_str().context("Missing asset hash")?;
            anyhow::ensure!(
                hash.len() == 40 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
                "Invalid asset hash"
            );
            assets_jobs.push((
                format!(
                    "https://resources.download.minecraft.net/{}/{hash}",
                    &hash[..2]
                ),
                root.join("assets/objects").join(&hash[..2]).join(hash),
                hash.to_owned(),
                object["size"].as_u64().unwrap_or(0),
            ));
        }
        d.parallel(&assets_jobs, progress)?;
        if assets["virtual"].as_bool() == Some(true)
            || assets["map_to_resources"].as_bool() == Some(true)
        {
            let base = root.join("assets/virtual").join(id);
            for (name, obj) in objects {
                let hash = obj["hash"].as_str().context("Missing hash")?;
                let dest = safe_join(&base, name)?;
                if let Some(p) = dest.parent() {
                    std::fs::create_dir_all(p)?;
                }
                std::fs::copy(
                    root.join("assets/objects").join(&hash[..2]).join(hash),
                    dest,
                )?;
            }
        }
    }
    write_json(&root.join("versions").join(&v.id).join("installed.json"), v)?;
    Ok(())
}
pub fn java(
    d: &Downloader,
    root: &Path,
    v: &Version,
    override_path: &str,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<PathBuf> {
    let major = v
        .java_version
        .as_ref()
        .map(|v| v.major_version)
        .unwrap_or(8);
    if !override_path.trim().is_empty() {
        let p = PathBuf::from(override_path);
        validate_java(&p, major)?;
        return Ok(p);
    }
    let component = v
        .java_version
        .as_ref()
        .map(|v| v.component.as_str())
        .unwrap_or("jre-legacy");
    safe_component(component)?;
    let base = root.join("runtime").join(component);
    let executable = if cfg!(windows) {
        "bin/java.exe"
    } else if cfg!(target_os = "macos") {
        "jre.bundle/Contents/Home/bin/java"
    } else {
        "bin/java"
    };
    let path = base.join(executable);
    if path.is_file() {
        return Ok(path);
    }
    let all:Value=d.json("https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json")?;
    let platform = if cfg!(windows) {
        "windows-x64"
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "mac-os-arm64"
        } else {
            "mac-os"
        }
    } else if cfg!(target_arch = "aarch64") {
        "linux-arm64"
    } else {
        "linux"
    };
    let item = all[platform][component]
        .as_array()
        .and_then(|a| a.first())
        .context("No official Java runtime for this platform; set a Java executable in Settings")?;
    let descriptor: Artifact = serde_json::from_value(item["manifest"].clone())?;
    let manifest_path = base.join("runtime-manifest.json");
    d.get_with_size(
        &descriptor.url,
        &manifest_path,
        &descriptor.sha1,
        descriptor.size,
    )?;
    let manifest: Value = read_json(&manifest_path)?;
    let files = manifest["files"]
        .as_object()
        .context("Invalid runtime manifest")?;
    let mut jobs = Vec::new();
    for (name, file) in files {
        let p = safe_join(&base, name)?;
        match file["type"].as_str() {
            Some("file") => {
                let a: Artifact = serde_json::from_value(file["downloads"]["raw"].clone())?;
                jobs.push((a.url, p, a.sha1, a.size));
            }
            Some("directory") => std::fs::create_dir_all(p)?,
            Some("link") => {}
            _ => anyhow::bail!("Unknown runtime entry"),
        }
    }
    d.parallel(&jobs, progress)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (name, file) in files {
            if file["executable"].as_bool() == Some(true) {
                std::fs::set_permissions(
                    safe_join(&base, name)?,
                    std::fs::Permissions::from_mode(0o755),
                )?;
            }
        }
    }
    for (name, file) in files {
        if file["type"].as_str() == Some("link") {
            let target = file["target"]
                .as_str()
                .context("Missing runtime link target")?;
            let dest = safe_join(&base, name)?;
            let parent = dest.parent().context("Missing parent")?;
            let source = parent.join(target).canonicalize()?;
            anyhow::ensure!(
                source.starts_with(base.canonicalize()?),
                "Runtime link escapes root"
            );
            if !dest.exists() {
                std::fs::copy(source, dest)?;
            }
        }
    }
    validate_java(&path, major)?;
    Ok(path)
}
fn validate_java(path: &Path, major: u32) -> Result<()> {
    let mut command = std::process::Command::new(path);
    command.arg("-version");
    // A windowed launcher must not flash a console window for the check.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().context("Cannot run Java")?;
    anyhow::ensure!(output.status.success(), "Java failed to start");
    let text = String::from_utf8_lossy(&output.stderr);
    let number = text
        .split('"')
        .nth(1)
        .context("Cannot identify Java version")?;
    let first = number.split('.').next().unwrap_or("");
    let actual = if first == "1" {
        number.split('.').nth(1).unwrap_or("")
    } else {
        first
    };
    anyhow::ensure!(
        actual.parse::<u32>().ok() == Some(major),
        "This version needs Java {major}; configured Java reports {number}"
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_traversal() {
        for p in ["../a", "/a", "a/../../b", "C:/a", "a\\b"] {
            assert!(safe_join(Path::new("cache"), p).is_err());
        }
    }
}
