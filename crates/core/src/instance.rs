//! Isolated instance filesystem operations. Call these from a worker, never the UI.
use crate::{Instance, read_json, safe_component, write_json};
use anyhow::{Context, Result};
use std::{io::Write, path::Path};
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    if !from.exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(from)? {
        let e = entry?;
        let kind = e.file_type()?;
        anyhow::ensure!(
            !kind.is_symlink(),
            "Instance contains symlinks; refusing to follow them"
        );
        let target = to.join(e.file_name());
        if kind.is_dir() {
            copy_tree(&e.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}
pub fn clone_instance(root: &Path, source: &Instance, id: &str) -> Result<Instance> {
    safe_component(&source.id)?;
    safe_component(id)?;
    let dest = root.join("instances").join(id);
    anyhow::ensure!(!dest.exists(), "Instance already exists");
    let mut instance = source.clone();
    instance.id = id.into();
    instance.name = format!("{} (copy)", source.name);
    let result = copy_tree(&root.join("instances").join(&source.id), &dest)
        .and_then(|_| write_json(&dest.join("instance.json"), &instance));
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(e);
    }
    Ok(instance)
}
pub fn delete(root: &Path, instance: &Instance) -> Result<()> {
    safe_component(&instance.id)?;
    let p = root.join("instances").join(&instance.id);
    if p.exists() {
        std::fs::remove_dir_all(p)?;
    }
    Ok(())
}
pub fn export(root: &Path, instance: &Instance, file: &Path) -> Result<()> {
    safe_component(&instance.id)?;
    if let Some(p) = file.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut zip = zip::ZipWriter::new(std::fs::File::create(file)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("instance.json", options)?;
    zip.write_all(&serde_json::to_vec(instance)?)?;
    fn add(
        zip: &mut zip::ZipWriter<std::fs::File>,
        base: &Path,
        dir: &Path,
        options: zip::write::SimpleFileOptions,
    ) -> Result<()> {
        if !dir.exists() {
            return Ok(());
        }
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let path = e.path();
            let t = e.file_type()?;
            anyhow::ensure!(!t.is_symlink(), "Cannot export symbolic links");
            let name = path
                .strip_prefix(base)?
                .to_string_lossy()
                .replace('\\', "/");
            if name == "instance.json" {
                continue;
            }
            if t.is_dir() {
                add(zip, base, &path, options)?;
            } else if t.is_file() {
                zip.start_file(name, options)?;
                std::io::copy(&mut std::fs::File::open(path)?, zip)?;
            }
        }
        Ok(())
    }
    let base = root.join("instances").join(&instance.id);
    add(&mut zip, &base, &base, options)?;
    zip.finish()?;
    Ok(())
}
pub fn import(root: &Path, file: &Path, id: &str) -> Result<Instance> {
    safe_component(id)?;
    let dest = root.join("instances").join(id);
    anyhow::ensure!(!dest.exists(), "Instance already exists");
    let mut zip = zip::ZipArchive::new(std::fs::File::open(file)?)?;
    anyhow::ensure!(zip.len() < 100000, "Too many archive entries");
    let total = zip.file_names().count();
    let mut size = 0u64;
    for i in 0..total {
        let f = zip.by_index(i)?;
        size = size
            .checked_add(f.size())
            .context("Archive size overflow")?;
        anyhow::ensure!(
            size <= 16 * 1024 * 1024 * 1024,
            "Archive exceeds 16 GB safety limit"
        );
    }
    drop(zip);
    let result = (|| -> Result<Instance> {
        crate::download::extract_zip(file, &dest)?;
        let mut i: Instance = read_json(&dest.join("instance.json"))?;
        i.id = id.into();
        i.ram_mb = i.ram_mb.clamp(512, 65536);
        write_json(&dest.join("instance.json"), &i)?;
        Ok(i)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dest);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clone_export_roundtrip() {
        let root =
            std::env::temp_dir().join(format!("hearth-instance-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let i = Instance::default();
        let game = root.join("instances/home/saves");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("world.dat"), b"test-world").unwrap();
        let clone = clone_instance(&root, &i, "copy").unwrap();
        let archive = root.join("export.zip");
        export(&root, &clone, &archive).unwrap();
        let imported = import(&root, &archive, "imported").unwrap();
        assert_eq!(imported.id, "imported");
        assert_eq!(
            std::fs::read(root.join("instances/imported/saves/world.dat")).unwrap(),
            b"test-world"
        );
        delete(&root, &imported).unwrap();
        assert!(!root.join("instances/imported").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn zip_slip_rejected() {
        let root = std::env::temp_dir().join(format!("hearth-zip-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("evil.zip");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        z.start_file("../escaped", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"bad").unwrap();
        z.finish().unwrap();
        assert!(import(&root, &path, "safe").is_err());
        assert!(!root.join("instances/escaped").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
