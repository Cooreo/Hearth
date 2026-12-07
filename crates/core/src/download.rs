use anyhow::{Context, Result};
use reqwest::blocking::Client;
use sha1::{Digest, Sha1};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
#[derive(Clone)]
pub struct Downloader {
    pub client: Client,
}
impl Downloader {
    pub fn new() -> Result<Self> {
        Ok(Self {
            client: Client::builder()
                .user_agent("Hearth/0.1 (personal Minecraft launcher)")
                .redirect(reqwest::redirect::Policy::custom(|attempt| {
                    if attempt.previous().len() >= 5 || official(attempt.url().as_str()).is_err() {
                        attempt.error("Untrusted download redirect")
                    } else {
                        attempt.follow()
                    }
                }))
                .connect_timeout(Duration::from_secs(12))
                .timeout(Duration::from_secs(180))
                .build()?,
        })
    }
    pub fn json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        official(url)?;
        Ok(self.client.get(url).send()?.error_for_status()?.json()?)
    }
    pub fn get(&self, url: &str, path: &Path, hash: &str) -> Result<()> {
        official(url)?;
        self.get_verified(url, path, hash)
    }
    fn get_verified(&self, url: &str, path: &Path, hash: &str) -> Result<()> {
        // Old Maven descriptors omit checksums; use the official Maven sidecar,
        // persisting only that non-secret checksum for later offline verification.
        let sidecar = path.with_extension("jar.sha1");
        let resolved;
        let hash = if hash.is_empty() {
            resolved = match std::fs::read_to_string(&sidecar) {
                Ok(s)
                    if s.trim().len() == 40 && s.trim().bytes().all(|c| c.is_ascii_hexdigit()) =>
                {
                    s.trim().to_owned()
                }
                _ => {
                    let s = self
                        .client
                        .get(format!("{url}.sha1"))
                        .send()?
                        .error_for_status()?
                        .text()?;
                    let hash = s
                        .split_whitespace()
                        .next()
                        .context("Missing Maven checksum")?;
                    anyhow::ensure!(
                        hash.len() == 40 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
                        "Invalid Maven checksum"
                    );
                    if let Some(p) = sidecar.parent() {
                        std::fs::create_dir_all(p)?;
                    }
                    std::fs::write(&sidecar, hash)?;
                    hash.to_owned()
                }
            };
            resolved.as_str()
        } else {
            hash
        };
        if path.is_file() && verify(path, hash)? {
            return Ok(());
        }
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let part = path.with_extension("part");
        let offset = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let mut request = self.client.get(url);
        if offset > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        let mut response = request.send()?.error_for_status()?;
        let append = offset > 0 && response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(&part)?;
        std::io::copy(&mut response, &mut file)?;
        file.flush()?;
        drop(file);
        if !hash.is_empty() && !verify(&part, hash)? {
            let _ = std::fs::remove_file(&part);
            anyhow::bail!("Download checksum mismatch; retry to download a fresh copy");
        }
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        std::fs::rename(part, path)?;
        Ok(())
    }
    pub fn parallel(
        &self,
        jobs: &[(String, PathBuf, String)],
        progress: &(dyn Fn(usize, usize) + Sync),
    ) -> Result<()> {
        // Several logical assets can refer to the same content hash. A single writer
        // per destination is essential when resuming into .part files.
        let mut destinations = std::collections::BTreeSet::new();
        let unique: Vec<_> = jobs
            .iter()
            .filter(|(_, p, _)| destinations.insert(p.clone()))
            .cloned()
            .collect();
        let jobs = unique.as_slice();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let done = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..6)
                .map(|_| {
                    scope.spawn(|| -> Result<()> {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((url, path, hash)) = jobs.get(i) else {
                                break;
                            };
                            self.get(url, path, hash)
                                .with_context(|| format!("Download Failed: {}", path.display()))?;
                            let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                            if n.is_multiple_of(25) || n == jobs.len() {
                                progress(n, jobs.len());
                            }
                        }
                        Ok(())
                    })
                })
                .collect();
            for h in handles {
                h.join()
                    .map_err(|_| anyhow::anyhow!("Download worker failed"))??;
            }
            Ok(())
        })
    }
}
pub fn official(url: &str) -> Result<()> {
    let u = reqwest::Url::parse(url)?;
    anyhow::ensure!(
        u.scheme() == "https"
            && matches!(
                u.host_str(),
                Some(
                    "piston-meta.mojang.com"
                        | "launchermeta.mojang.com"
                        | "piston-data.mojang.com"
                        | "launcher.mojang.com"
                        | "libraries.minecraft.net"
                        | "resources.download.minecraft.net"
                )
            ),
        "Non-official download source rejected"
    );
    Ok(())
}
pub fn verify(path: &Path, hash: &str) -> Result<bool> {
    let mut f = std::fs::File::open(path)?;
    let mut sha = Sha1::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    Ok(hex::encode(sha.finalize()).eq_ignore_ascii_case(hash))
}
pub fn extract_zip(archive: &Path, dest: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?)?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let rel = f
            .enclosed_name()
            .context("Unsafe archive entry")?
            .to_owned();
        anyhow::ensure!(
            !f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000),
            "Archive symlink rejected"
        );
        if rel.starts_with("META-INF") {
            continue;
        }
        let path = dest.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(path)?;
        } else {
            if let Some(p) = path.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::io::copy(&mut f, &mut std::fs::File::create(path)?)?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_foreign_sources() {
        assert!(official("https://evil.test/a").is_err());
        assert!(official("http://libraries.minecraft.net/a").is_err());
        assert!(official("https://libraries.minecraft.net/a").is_ok());
    }
    fn response(
        body: &'static str,
        status: &'static str,
        headers: &'static str,
    ) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/artifact", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = Vec::new();
            let mut one = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut one).unwrap();
                request.push(one[0]);
            }
            write!(socket,"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",body.len()).unwrap();
            String::from_utf8(request).unwrap()
        });
        (url, worker)
    }
    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("hearth-download-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }
    #[test]
    fn resume_and_offline_cache() {
        let root = temp("resume");
        let file = root.join("client.jar");
        std::fs::write(file.with_extension("part"), b"ab").unwrap();
        let (url, worker) = response("c", "206 Partial Content", "Content-Range: bytes 2-2/3\r\n");
        let d = Downloader::new().unwrap();
        let hash = "a9993e364706816aba3e25717850c26c9cd0d89d";
        d.get_verified(&url, &file, hash).unwrap();
        assert!(
            worker
                .join()
                .unwrap()
                .to_ascii_lowercase()
                .contains("range: bytes=2-")
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
        // The server is gone. A verified cached file must not contact it again.
        d.get_verified(&url, &file, hash).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn server_ignoring_range_restarts_safely() {
        let root = temp("restart");
        let file = root.join("client.jar");
        std::fs::write(file.with_extension("part"), b"ab").unwrap();
        let (url, worker) = response("abc", "200 OK", "");
        Downloader::new()
            .unwrap()
            .get_verified(&url, &file, "a9993e364706816aba3e25717850c26c9cd0d89d")
            .unwrap();
        worker.join().unwrap();
        assert_eq!(std::fs::read(file).unwrap(), b"abc");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn corrupt_download_is_not_committed() {
        let root = temp("corrupt");
        let file = root.join("client.jar");
        let (url, worker) = response("corrupt", "200 OK", "");
        assert!(
            Downloader::new()
                .unwrap()
                .get_verified(&url, &file, "a9993e364706816aba3e25717850c26c9cd0d89d")
                .is_err()
        );
        worker.join().unwrap();
        assert!(!file.exists());
        assert!(!file.with_extension("part").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
