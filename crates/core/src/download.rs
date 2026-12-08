use anyhow::{Context, Result};
use reqwest::blocking::Client;
use sha1::{Digest, Sha1};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
const MAX_ATTEMPTS: usize = 3;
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
        self.get_with_size(url, path, hash, 0)
    }
    pub fn get_with_size(&self, url: &str, path: &Path, hash: &str, size: u64) -> Result<()> {
        official(url)?;
        self.get_verified(url, path, hash, size)
    }
    fn get_verified(&self, url: &str, path: &Path, hash: &str, size: u64) -> Result<()> {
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
        // The temp name appends ".part" to the full file name instead of
        // replacing the extension: `with_extension("part")` maps both
        // `lib/jvm.cfg`/`lib/jvm.lib` and `bin/java.exe`/`bin/java.dll` to a
        // single shared temp file, so parallel downloads corrupted each other.
        let part = part_path(path);
        let mut checksum_error: Option<String> = None;
        let mut last_error: Option<anyhow::Error> = None;
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                // Retry from scratch: a partial file left by a failed attempt
                // may hold bytes from a different (or corrupted) download.
                let _ = std::fs::remove_file(&part);
            }
            let offset = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            let mut request = self.client.get(url);
            if offset > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
            }
            // An HTTP error status fails here, before any body bytes are
            // written, so an error page is never saved as the file.
            let mut response = match request.send().and_then(|r| r.error_for_status()) {
                Ok(r) => r,
                Err(e) => {
                    last_error = Some(e.into());
                    continue;
                }
            };
            let append = offset > 0 && response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
            let copied = (|| -> Result<()> {
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .append(append)
                    .truncate(!append)
                    .open(&part)?;
                std::io::copy(&mut response, &mut file)?;
                file.flush()?;
                Ok(())
            })();
            if let Err(e) = copied {
                last_error = Some(e);
                continue;
            }
            if !hash.is_empty() {
                match sha1_hex(&part) {
                    Ok((actual, actual_size)) if !actual.eq_ignore_ascii_case(hash) => {
                        let _ = std::fs::remove_file(&part);
                        let expected_size = if size > 0 {
                            format!("{size} bytes")
                        } else {
                            "unknown size".to_string()
                        };
                        checksum_error = Some(format!(
                            "Download checksum mismatch: expected SHA-1 {hash} \
                             ({expected_size}), got SHA-1 {actual} ({actual_size} bytes)"
                        ));
                        continue;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        last_error = Some(e);
                        continue;
                    }
                }
            }
            let committed = (|| -> Result<()> {
                if path.exists() {
                    std::fs::remove_file(path)?;
                }
                std::fs::rename(&part, path)?;
                Ok(())
            })();
            match committed {
                Ok(()) => return Ok(()),
                Err(e) => last_error = Some(e),
            }
        }
        let reason = if let Some(message) = checksum_error {
            anyhow::anyhow!("{message}; giving up after {MAX_ATTEMPTS} attempts")
        } else if let Some(e) = last_error {
            e
        } else {
            anyhow::anyhow!("Download failed after {MAX_ATTEMPTS} attempts")
        };
        // Name the file up front: the status line shows this error chain,
        // so the user sees which download failed and why.
        Err(reason).with_context(|| format!("Downloading {} failed", file_name(path)))
    }
    pub fn parallel(
        &self,
        jobs: &[(String, PathBuf, String, u64)],
        progress: &(dyn Fn(usize, usize) + Sync),
    ) -> Result<()> {
        for (url, _, _, _) in jobs {
            official(url)?;
        }
        self.parallel_jobs(jobs, progress)
    }
    fn parallel_jobs(
        &self,
        jobs: &[(String, PathBuf, String, u64)],
        progress: &(dyn Fn(usize, usize) + Sync),
    ) -> Result<()> {
        // Several logical assets can refer to the same content hash. A single writer
        // per destination is essential when resuming into .part files.
        let mut destinations = std::collections::BTreeSet::new();
        let unique: Vec<_> = jobs
            .iter()
            .filter(|(_, p, _, _)| destinations.insert(p.clone()))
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
                            let Some((url, path, hash, size)) = jobs.get(i) else {
                                break;
                            };
                            self.get_verified(url, path, hash, *size)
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
/// The temp file for a download: the target name plus ".part", so targets
/// that differ only in extension (`jvm.cfg`/`jvm.lib`, `java.exe`/`java.dll`)
/// never share a temp file during parallel downloads.
fn part_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
fn sha1_hex(path: &Path) -> Result<(String, u64)> {
    let mut f = std::fs::File::open(path)?;
    let mut sha = Sha1::new();
    let mut size = 0u64;
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        sha.update(&buf[..n]);
    }
    Ok((hex::encode(sha.finalize()), size))
}
pub fn verify(path: &Path, hash: &str) -> Result<bool> {
    Ok(sha1_hex(path)?.0.eq_ignore_ascii_case(hash))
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
    /// A mock HTTP server answering every connection with the body the handler
    /// picks for the request path and its per-path request count. Bodies are
    /// written in two chunks with a delay so parallel downloads really overlap.
    /// Returns the base URL and every raw request received, in order.
    fn mock_server(
        handler: impl Fn(&str, usize) -> Vec<u8> + Send + Sync + 'static,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let counts = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::<
            String,
            usize,
        >::new()));
        let handler = std::sync::Arc::new(handler);
        let seen = requests.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut socket) = conn else {
                    continue;
                };
                let handler = handler.clone();
                let counts = counts.clone();
                let seen = seen.clone();
                std::thread::spawn(move || {
                    socket
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut request = Vec::new();
                    let mut one = [0u8; 1];
                    while !request.ends_with(b"\r\n\r\n") {
                        match socket.read_exact(&mut one) {
                            Ok(()) => request.push(one[0]),
                            Err(_) => return,
                        }
                    }
                    let text = String::from_utf8_lossy(&request).into_owned();
                    let path = text.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    let seen_before = {
                        let mut counts = counts.lock().unwrap();
                        let n = counts.entry(path.clone()).or_insert(0);
                        let before = *n;
                        *n += 1;
                        before
                    };
                    seen.lock().unwrap().push(text);
                    let body = handler(&path, seen_before);
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let half = body.len() / 2;
                    if socket.write_all(head.as_bytes()).is_err() {
                        return;
                    }
                    let _ = socket.write_all(&body[..half]);
                    let _ = socket.flush();
                    std::thread::sleep(Duration::from_millis(40));
                    let _ = socket.write_all(&body[half..]);
                    let _ = socket.flush();
                });
            }
        });
        (url, requests)
    }
    fn sha1_of(bytes: &[u8]) -> String {
        hex::encode(Sha1::digest(bytes))
    }
    #[test]
    fn resume_and_offline_cache() {
        let root = temp("resume");
        let file = root.join("client.jar");
        std::fs::write(part_path(&file), b"ab").unwrap();
        let (url, worker) = response("c", "206 Partial Content", "Content-Range: bytes 2-2/3\r\n");
        let d = Downloader::new().unwrap();
        let hash = "a9993e364706816aba3e25717850c26c9cd0d89d";
        d.get_verified(&url, &file, hash, 3).unwrap();
        assert!(
            worker
                .join()
                .unwrap()
                .to_ascii_lowercase()
                .contains("range: bytes=2-")
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
        // The server is gone. A verified cached file must not contact it again.
        d.get_verified(&url, &file, hash, 3).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn server_ignoring_range_restarts_safely() {
        let root = temp("restart");
        let file = root.join("client.jar");
        std::fs::write(part_path(&file), b"ab").unwrap();
        let (url, worker) = response("abc", "200 OK", "");
        Downloader::new()
            .unwrap()
            .get_verified(&url, &file, "a9993e364706816aba3e25717850c26c9cd0d89d", 3)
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
                .get_verified(&url, &file, "a9993e364706816aba3e25717850c26c9cd0d89d", 3)
                .is_err()
        );
        worker.join().unwrap();
        assert!(!file.exists());
        assert!(!part_path(&file).exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn part_names_are_unique_per_target() {
        // Regression: replacing the extension made these pairs share one temp
        // file, so parallel Java runtime downloads corrupted each other.
        let root = Path::new("runtime/java-runtime-epsilon");
        assert_ne!(
            part_path(&root.join("lib/jvm.cfg")),
            part_path(&root.join("lib/jvm.lib"))
        );
        assert_ne!(
            part_path(&root.join("bin/java.exe")),
            part_path(&root.join("bin/java.dll"))
        );
        assert_eq!(
            part_path(&root.join("lib/jvm.cfg")),
            root.join("lib/jvm.cfg.part")
        );
    }
    #[test]
    fn parallel_downloads_with_same_stem_do_not_collide() {
        // Regression test for the shared-temp-file corruption above, driven
        // through the real parallel downloader against a mock server.
        let files: Vec<(&str, &str, Vec<u8>)> = vec![
            (
                "/lib/jvm.cfg",
                "lib/jvm.cfg",
                format!("cfg{}", "A".repeat(61)).into_bytes(),
            ),
            (
                "/lib/jvm.lib",
                "lib/jvm.lib",
                format!("lib{}", "B".repeat(61)).into_bytes(),
            ),
            (
                "/bin/java.exe",
                "bin/java.exe",
                format!("exe{}", "C".repeat(61)).into_bytes(),
            ),
            (
                "/bin/java.dll",
                "bin/java.dll",
                format!("dll{}", "D".repeat(61)).into_bytes(),
            ),
        ];
        let by_path: std::collections::HashMap<String, Vec<u8>> = files
            .iter()
            .map(|(p, _, b)| ((*p).to_owned(), b.clone()))
            .collect();
        let (base, _requests) =
            mock_server(move |path, _| by_path.get(path).cloned().unwrap_or_default());
        let root = temp("parallel-collision");
        let jobs: Vec<_> = files
            .iter()
            .map(|(p, f, b)| {
                (
                    format!("{base}{p}"),
                    root.join(*f),
                    sha1_of(b),
                    b.len() as u64,
                )
            })
            .collect();
        Downloader::new()
            .unwrap()
            .parallel_jobs(&jobs, &|_, _| {})
            .unwrap();
        for (_, f, b) in &files {
            assert_eq!(std::fs::read(root.join(*f)).unwrap(), *b, "{f}");
            assert!(!part_path(&root.join(*f)).exists(), "{f}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn corrupt_response_is_retried_from_scratch() {
        let good = b"good-body".to_vec();
        let (base, requests) = mock_server({
            let good = good.clone();
            move |_, seen_before| {
                if seen_before == 0 {
                    b"corrupt".to_vec()
                } else {
                    good.clone()
                }
            }
        });
        let root = temp("retry");
        let file = root.join("client.jar");
        Downloader::new()
            .unwrap()
            .get_verified(
                &format!("{base}/client.jar"),
                &file,
                &sha1_of(&good),
                good.len() as u64,
            )
            .unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), good);
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(
            !requests[1].to_ascii_lowercase().contains("range:"),
            "retry must start from scratch: {}",
            requests[1]
        );
        drop(requests);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn checksum_error_shows_expected_and_actual() {
        let good = b"expected-body".to_vec();
        let corrupt = b"bad-bad".to_vec();
        let (base, requests) = mock_server({
            let corrupt = corrupt.clone();
            move |_, _| corrupt.clone()
        });
        let root = temp("checksum-message");
        let file = root.join("jvm.cfg");
        let error = Downloader::new()
            .unwrap()
            .get_verified(
                &format!("{base}/lib/jvm.cfg"),
                &file,
                &sha1_of(&good),
                good.len() as u64,
            )
            .unwrap_err();
        // The UI shows the full error chain, which names the file and why.
        let error = format!("{error:#}");
        let expected_hash = sha1_of(&good);
        let actual_hash = sha1_of(&corrupt);
        assert!(error.contains("jvm.cfg"), "{error}");
        assert!(error.contains(expected_hash.as_str()), "{error}");
        assert!(error.contains(actual_hash.as_str()), "{error}");
        assert!(error.contains("13 bytes"), "{error}");
        assert!(error.contains("7 bytes"), "{error}");
        // Three attempts in total, and nothing was committed.
        assert_eq!(requests.lock().unwrap().len(), 3);
        assert!(!file.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
