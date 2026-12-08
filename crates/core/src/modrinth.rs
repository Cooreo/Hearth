//! Modrinth browsing and installs for mods and resource packs.
//!
//! No account or API key is involved; requests identify Hearth with a
//! User-Agent. Files are verified against the hashes Modrinth publishes
//! (SHA-512 preferred, SHA-1 as fallback) before they are installed.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha1::{Digest as _, Sha1};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

pub const BASE: &str = "https://api.modrinth.com/v2";
const MAX_RETRIES: usize = 3;

pub fn user_agent() -> String {
    format!(
        "Hearth/{} (https://github.com/Cooreo/Hearth)",
        env!("CARGO_PKG_VERSION")
    )
}
pub fn client() -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(user_agent())
        .build()
        .context("Cannot build HTTP client")
}
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
/// Facets for a search: project type and Minecraft version always, plus
/// the instance loader for mods.
pub fn search_facets(kind: &str, mc_version: &str, loader: Option<&str>) -> Value {
    let mut facets = vec![
        vec![format!("project_type:{kind}")],
        vec![format!("versions:{mc_version}")],
    ];
    if kind == "mod"
        && let Some(loader) = loader
    {
        facets.push(vec![format!("categories:{loader}")]);
    }
    json!(facets)
}
pub fn search_url(base: &str, query: &str, limit: u32, offset: u32, facets: &Value) -> String {
    format!(
        "{base}/search?query={}&limit={limit}&offset={offset}&facets={}",
        percent_encode(query),
        percent_encode(&facets.to_string())
    )
}
pub fn versions_url(
    base: &str,
    project: &str,
    game_versions: &[String],
    loaders: &[String],
) -> String {
    let gv = percent_encode(&json!(game_versions).to_string());
    let ld = percent_encode(&json!(loaders).to_string());
    format!(
        "{base}/project/{}/version?game_versions={gv}&loaders={ld}",
        percent_encode(project)
    )
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct SearchHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub downloads: u64,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FileHashes {
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub sha512: Option<String>,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ModFile {
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub hashes: FileHashes,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Dependency {
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub dependency_type: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ModVersion {
    pub id: String,
    #[serde(default)]
    pub version_number: String,
    #[serde(default)]
    pub date_published: String,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub files: Vec<ModFile>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
}
/// Sends a request, honoring HTTP 429 by waiting Retry-After and
/// retrying up to 3 times.
fn send_with_retries(
    client: &reqwest::blocking::Client,
    url: &str,
) -> Result<reqwest::blocking::Response> {
    let mut retries = 0;
    loop {
        let response = client.get(url).send()?;
        if response.status() != reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Ok(response.error_for_status()?);
        }
        if retries >= MAX_RETRIES {
            anyhow::bail!("Modrinth rate limit (HTTP 429) for {url}");
        }
        retries += 1;
        let wait = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(1)
            .min(30);
        std::thread::sleep(Duration::from_secs(wait));
    }
}
fn get_json(client: &reqwest::blocking::Client, url: &str) -> Result<Value> {
    let response = send_with_retries(client, url)?;
    response.json().context("Cannot read Modrinth response")
}
pub fn search(
    client: &reqwest::blocking::Client,
    base: &str,
    query: &str,
    kind: &str,
    mc_version: &str,
    loader: Option<&str>,
    offset: u32,
) -> Result<Vec<SearchHit>> {
    let facets = search_facets(kind, mc_version, loader);
    let url = search_url(base, query, 20, offset, &facets);
    let value = get_json(client, &url)?;
    let hits = value["hits"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for hit in hits {
        if let Ok(hit) = serde_json::from_value::<SearchHit>(hit) {
            out.push(hit);
        }
    }
    Ok(out)
}
pub fn project_versions(
    client: &reqwest::blocking::Client,
    base: &str,
    project: &str,
    mc_version: &str,
    loaders: &[String],
) -> Result<Vec<ModVersion>> {
    let url = versions_url(base, project, &[mc_version.to_owned()], loaders);
    let value = get_json(client, &url)?;
    let mut versions: Vec<ModVersion> =
        serde_json::from_value(value).context("Unexpected Modrinth versions response")?;
    versions.sort_by(|a, b| b.date_published.cmp(&a.date_published));
    Ok(versions)
}
fn project_title_slug(
    client: &reqwest::blocking::Client,
    base: &str,
    project: &str,
) -> Result<(String, String)> {
    let url = format!("{base}/project/{}", percent_encode(project));
    let value = get_json(client, &url)?;
    let slug = value["slug"].as_str().unwrap_or(project).to_owned();
    let title = value["title"].as_str().unwrap_or(project).to_owned();
    Ok((slug, title))
}
/// The file to install: the one marked primary, else the first file.
pub fn pick_file(version: &ModVersion) -> Option<&ModFile> {
    version
        .files
        .iter()
        .find(|f| f.primary)
        .or_else(|| version.files.first())
}
fn version_matches(version: &ModVersion, mc_version: &str, loaders: &[String]) -> bool {
    if !version.game_versions.is_empty() && !version.game_versions.iter().any(|v| v == mc_version) {
        return false;
    }
    loaders.is_empty()
        || version.loaders.is_empty()
        || loaders
            .iter()
            .any(|l| version.loaders.iter().any(|v| v == l))
}
fn newest_matching<'a>(
    versions: &'a [ModVersion],
    mc_version: &str,
    loaders: &[String],
) -> Option<&'a ModVersion> {
    versions
        .iter()
        .filter(|v| version_matches(v, mc_version, loaders) && !v.files.is_empty())
        .max_by(|a, b| a.date_published.cmp(&b.date_published))
}
#[derive(Clone, Debug)]
pub struct PlannedFile {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub version_id: String,
    pub file: ModFile,
    pub kind: String,
}
#[derive(Clone, Debug, Default)]
pub struct InstallPlan {
    pub files: Vec<PlannedFile>,
}
/// Resolves the newest matching version of a project plus its required
/// dependencies (one level deep, skipping already installed projects).
#[allow(clippy::too_many_arguments)]
pub fn plan_install(
    client: &reqwest::blocking::Client,
    base: &str,
    project_id: &str,
    slug: &str,
    title: &str,
    kind: &str,
    mc_version: &str,
    loader: Option<&str>,
    installed_project_ids: &[String],
) -> Result<InstallPlan> {
    let loaders: Vec<String> = match (kind, loader) {
        ("mod", Some(l)) => vec![l.to_owned()],
        _ => Vec::new(),
    };
    let versions = project_versions(client, base, project_id, mc_version, &loaders)?;
    let Some(version) = newest_matching(&versions, mc_version, &loaders) else {
        anyhow::bail!("No {kind} version of '{title}' matches Minecraft {mc_version}");
    };
    let Some(file) = pick_file(version).cloned() else {
        anyhow::bail!(
            "Version {} of '{title}' has no files",
            version.version_number
        );
    };
    let mut plan = InstallPlan {
        files: vec![PlannedFile {
            project_id: project_id.to_owned(),
            slug: slug.to_owned(),
            title: title.to_owned(),
            version_id: version.id.clone(),
            file,
            kind: kind.to_owned(),
        }],
    };
    let mut seen: Vec<String> = installed_project_ids.to_vec();
    seen.push(project_id.to_owned());
    for dep in &version.dependencies {
        if dep.dependency_type != "required" {
            continue;
        }
        let Some(dep_project) = dep.project_id.clone() else {
            continue;
        };
        if seen.contains(&dep_project) {
            continue;
        }
        seen.push(dep_project.clone());
        let dep_versions = project_versions(client, base, &dep_project, mc_version, &loaders)?;
        let Some(dep_version) = newest_matching(&dep_versions, mc_version, &loaders) else {
            continue;
        };
        let Some(dep_file) = pick_file(dep_version).cloned() else {
            continue;
        };
        let (dep_slug, dep_title) = project_title_slug(client, base, &dep_project)
            .unwrap_or_else(|_| (dep_project.clone(), dep_project.clone()));
        plan.files.push(PlannedFile {
            project_id: dep_project,
            slug: dep_slug,
            title: dep_title,
            version_id: dep_version.id.clone(),
            file: dep_file,
            kind: kind.to_owned(),
        });
    }
    Ok(plan)
}
fn temp_path(dir: &Path, filename: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".{filename}.part-{}-{n}", std::process::id()))
}
/// Downloads a file to a unique temp name, verifies its hash, and only
/// then renames it into place. A mismatch deletes the temp file.
pub fn install_file(
    client: &reqwest::blocking::Client,
    file: &ModFile,
    hashes: &FileHashes,
    dir: &Path,
) -> Result<PathBuf> {
    let Some(name) = Path::new(&file.filename)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
    else {
        anyhow::bail!("Invalid file name '{}'", file.filename);
    };
    std::fs::create_dir_all(dir)?;
    let temp = temp_path(dir, &name);
    let downloaded = (|| -> Result<()> {
        let mut response = send_with_retries(client, &file.url)?;
        let mut out = std::fs::File::create(&temp)?;
        std::io::copy(&mut response, &mut out)?;
        Ok(())
    })();
    if let Err(e) = downloaded {
        let _ = std::fs::remove_file(&temp);
        return Err(e).with_context(|| format!("Downloading {name} failed"));
    }
    if let Err(e) = verify_file(&temp, hashes) {
        let _ = std::fs::remove_file(&temp);
        return Err(e).with_context(|| format!("Verifying {name} failed"));
    }
    let dest = dir.join(&name);
    if dest.exists() {
        std::fs::remove_file(&dest)?;
    }
    std::fs::rename(&temp, &dest).with_context(|| format!("Installing {name} failed"))?;
    Ok(dest)
}
/// Verifies a downloaded file against the published SHA-512 hash, or
/// the SHA-1 hash when no SHA-512 is available.
pub fn verify_file(path: &Path, hashes: &FileHashes) -> Result<()> {
    if let Some(expected) = &hashes.sha512 {
        let actual = sha512_file(path)?;
        anyhow::ensure!(
            actual.eq_ignore_ascii_case(expected),
            "SHA-512 mismatch: expected {expected}, got {actual}"
        );
    } else if let Some(expected) = &hashes.sha1 {
        let actual = sha1_file(path)?;
        anyhow::ensure!(
            actual.eq_ignore_ascii_case(expected),
            "SHA-1 mismatch: expected {expected}, got {actual}"
        );
    } else {
        anyhow::bail!("No hash to verify {}", path.display());
    }
    Ok(())
}
fn sha1_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}
fn sha512_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha512::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}
pub fn sha512_hex(data: &[u8]) -> String {
    let mut hasher = Sha512::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}
/// One installed mod or resource pack, recorded in the instance's
/// `modrinth-installed.json` so files can be shown by project title.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstalledRecord {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub version_id: String,
    pub file_name: String,
    #[serde(rename = "type")]
    pub kind: String,
}
pub fn records_path(instance_dir: &Path) -> PathBuf {
    instance_dir.join("modrinth-installed.json")
}
pub fn load_records(instance_dir: &Path) -> Vec<InstalledRecord> {
    crate::read_json(&records_path(instance_dir)).unwrap_or_default()
}
pub fn save_records(instance_dir: &Path, records: &Vec<InstalledRecord>) -> Result<()> {
    crate::write_json(&records_path(instance_dir), records)
}
pub fn upsert_record(records: &mut Vec<InstalledRecord>, record: InstalledRecord) {
    if let Some(existing) = records.iter_mut().find(|r| r.file_name == record.file_name) {
        *existing = record;
    } else {
        records.push(record);
    }
}
pub fn kind_dir(instance_dir: &Path, kind: &str) -> PathBuf {
    if kind == "resourcepack" {
        instance_dir.join("resourcepacks")
    } else {
        instance_dir.join("mods")
    }
}
/// File names present in the instance's mods or resourcepacks folder.
pub fn installed_files(instance_dir: &Path, kind: &str) -> Vec<String> {
    let dir = kind_dir(instance_dir, kind);
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if entry.path().is_file() {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    names.sort();
    names
}
/// SHA-512 (FIPS 180-4). Implemented here because the workspace has no
/// sha2 dependency to build on. The initial values are the fractional
/// parts of the square roots of the first 8 primes and the round
/// constants those of the cube roots of the first 80 primes, each
/// scaled by 2^64; both were generated with exact integer arithmetic
/// and are covered by known-answer tests below.
struct Sha512 {
    h: [u64; 8],
    buf: [u8; 128],
    buf_len: usize,
    total: u64,
}
const H_INIT: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];
const K: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];
impl Sha512 {
    fn new() -> Self {
        Self {
            h: H_INIT,
            buf: [0; 128],
            buf_len: 0,
            total: 0,
        }
    }
    fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (128 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 128 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 128 {
            let mut block = [0u8; 128];
            block.copy_from_slice(&data[..128]);
            self.compress(&block);
            data = &data[128..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }
    fn compress(&mut self, block: &[u8; 128]) {
        let mut w = [0u64; 80];
        for i in 0..16 {
            w[i] = u64::from_be_bytes(block[i * 8..i * 8 + 8].try_into().unwrap());
        }
        for t in 16..80 {
            let s0 = w[t - 15].rotate_right(1) ^ w[t - 15].rotate_right(8) ^ (w[t - 15] >> 7);
            let s1 = w[t - 2].rotate_right(19) ^ w[t - 2].rotate_right(61) ^ (w[t - 2] >> 6);
            w[t] = w[t - 16]
                .wrapping_add(s0)
                .wrapping_add(w[t - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = self.h;
        for t in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[t])
                .wrapping_add(w[t]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, v) in self.h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    fn finalize(mut self) -> [u8; 64] {
        let bit_len = self.total.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buf_len != 112 {
            self.update(&[0]);
        }
        // The length field is 128 bits: high 64 bits (zero for any file
        // Hearth downloads) followed by the low 64-bit bit length.
        self.update(&[0u8; 8]);
        self.update(&bit_len.to_be_bytes());
        let mut out = [0u8; 64];
        for (i, v) in self.h.iter().enumerate() {
            out[i * 8..i * 8 + 8].copy_from_slice(&v.to_be_bytes());
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn sha512_known_answers() {
        assert_eq!(
            sha512_hex(b""),
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
             47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
        );
        assert_eq!(
            sha512_hex(b"abc"),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        // Multi-block input (1000 bytes).
        assert_eq!(
            sha512_hex(&[b'a'; 1000]),
            "67ba5535a46e3f86dbfbed8cbbaf0125c76ed549ff8b0b9e03e0c88cf90fa634\
             fa7b12b47d77b694de488ace8d9a65967dc96df599727d3292a8d9d447709c97"
        );
        // Split updates hash the same as one shot.
        let mut hasher = Sha512::new();
        hasher.update(b"ab");
        hasher.update(b"c");
        assert_eq!(hex::encode(hasher.finalize()), sha512_hex(b"abc"));
    }
    #[test]
    fn verify_prefers_sha512_and_falls_back_to_sha1() {
        let root =
            std::env::temp_dir().join(format!("hearth-modrinth-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("x.jar");
        std::fs::write(&file, b"abc").unwrap();
        let both = FileHashes {
            sha1: Some("a9993e364706816aba3e25717850c26c9cd0d89d".into()),
            sha512: Some(sha512_hex(b"abc")),
        };
        verify_file(&file, &both).unwrap();
        let sha1_only = FileHashes {
            sha1: both.sha1.clone(),
            sha512: None,
        };
        verify_file(&file, &sha1_only).unwrap();
        let wrong = FileHashes {
            sha1: None,
            sha512: Some(sha512_hex(b"other")),
        };
        assert!(verify_file(&file, &wrong).is_err());
        let none = FileHashes::default();
        assert!(verify_file(&file, &none).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn search_and_versions_urls() {
        let facets = search_facets("mod", "1.21.4", Some("fabric"));
        assert_eq!(
            facets,
            json!([
                ["project_type:mod"],
                ["versions:1.21.4"],
                ["categories:fabric"]
            ])
        );
        let packs = search_facets("resourcepack", "1.21.4", Some("fabric"));
        assert_eq!(
            packs,
            json!([["project_type:resourcepack"], ["versions:1.21.4"]])
        );
        let url = search_url(BASE, "sodium extra", 20, 40, &facets);
        assert!(
            url.starts_with("https://api.modrinth.com/v2/search?query=sodium%20extra"),
            "{url}"
        );
        assert!(url.contains("limit=20&offset=40"), "{url}");
        assert!(url.contains("project_type%3Amod"), "{url}");
        assert!(url.contains("categories%3Afabric"), "{url}");
        let vurl = versions_url(
            BASE,
            "sodium",
            &["1.21.4".to_owned()],
            &["fabric".to_owned()],
        );
        assert!(
            vurl.starts_with("https://api.modrinth.com/v2/project/sodium/version?"),
            "{vurl}"
        );
        assert!(vurl.contains("game_versions=%5B%221.21.4%22%5D"), "{vurl}");
        assert!(vurl.contains("loaders=%5B%22fabric%22%5D"), "{vurl}");
        let purl = versions_url(BASE, "a/b", &[], &[]);
        assert!(purl.contains("/project/a%2Fb/version"), "{purl}");
    }
    #[test]
    fn primary_file_wins_else_first() {
        let mut version = ModVersion {
            files: vec![
                ModFile {
                    filename: "a.jar".into(),
                    ..Default::default()
                },
                ModFile {
                    filename: "b.jar".into(),
                    primary: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(pick_file(&version).unwrap().filename, "b.jar");
        version.files[1].primary = false;
        assert_eq!(pick_file(&version).unwrap().filename, "a.jar");
    }
    type MockResponse = (u16, Vec<(String, String)>, Vec<u8>);
    type MockHandler = dyn Fn(&str, usize) -> MockResponse + Send + Sync;
    fn mock_server(
        handler: std::sync::Arc<MockHandler>,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let counts = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::<
            String,
            usize,
        >::new()));
        let seen_thread = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut socket) = conn else {
                    continue;
                };
                let handler = handler.clone();
                let counts = counts.clone();
                let seen = seen_thread.clone();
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
                    let before = {
                        let mut counts = counts.lock().unwrap();
                        let n = counts.entry(path.clone()).or_insert(0);
                        let before = *n;
                        *n += 1;
                        before
                    };
                    seen.lock().unwrap().push(path.clone());
                    let (status, headers, body) = handler(&path, before);
                    let reason = match status {
                        200 => "OK",
                        429 => "Too Many Requests",
                        _ => "Error",
                    };
                    let mut head = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    for (k, v) in &headers {
                        head.push_str(&format!("{k}: {v}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = socket.write_all(head.as_bytes());
                    let _ = socket.write_all(&body);
                    let _ = socket.flush();
                });
            }
        });
        (url, seen)
    }
    fn temp_dir(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("hearth-modrinth-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }
    #[test]
    fn full_install_flow_with_mock_server() {
        let mod_bytes = b"mod-a-bytes".to_vec();
        let dep_bytes = b"dep-bytes".to_vec();
        let (base_url, seen) = mock_server(std::sync::Arc::new({
            let mod_bytes = mod_bytes.clone();
            let dep_bytes = dep_bytes.clone();
            move |path, count| {
                let bare = path.split('?').next().unwrap_or(path);
                match bare {
                    "/v2/search" => (
                        200,
                        vec![],
                        json!({"hits": [{
                            "project_id": "mod-a", "slug": "mod-a",
                            "title": "Mod A", "description": "A mod",
                            "downloads": 123
                        }]}).to_string().into_bytes(),
                    ),
                    "/v2/project/mod-a/version" => (
                        200,
                        vec![],
                        json!([{
                            "id": "v2", "version_number": "2.0",
                            "date_published": "2024-06-01T00:00:00Z",
                            "game_versions": ["1.21.4"], "loaders": ["fabric"],
                            "files": [
                                {"url": "http://x/files/other.jar", "filename": "other.jar", "primary": false,
                                 "hashes": {"sha512": sha512_hex(&mod_bytes)}},
                                {"url": "http://x/files/mod-a.jar", "filename": "mod-a.jar", "primary": true,
                                 "hashes": {"sha512": sha512_hex(&mod_bytes)}}
                            ],
                            "dependencies": [
                                {"project_id": "dep-p", "dependency_type": "required"},
                                {"project_id": "opt-p", "dependency_type": "optional"}
                            ]
                        }, {
                            "id": "v1", "version_number": "1.0",
                            "date_published": "2023-01-01T00:00:00Z",
                            "game_versions": ["1.21.4"], "loaders": ["fabric"],
                            "files": [{"url": "http://x/files/old.jar", "filename": "old.jar",
                                        "hashes": {"sha512": sha512_hex(&mod_bytes)}}],
                            "dependencies": []
                        }]).to_string().into_bytes(),
                    ),
                    "/v2/project/dep-p/version" => (
                        200,
                        vec![],
                        json!([{
                            "id": "dep-v1", "version_number": "1.0",
                            "date_published": "2024-01-01T00:00:00Z",
                            "game_versions": ["1.21.4"], "loaders": ["fabric"],
                            "files": [{"url": "http://x/files/dep.jar", "filename": "dep.jar",
                                        "hashes": {"sha512": sha512_hex(&dep_bytes)}}],
                            "dependencies": []
                        }]).to_string().into_bytes(),
                    ),
                    "/v2/project/dep-p" => (
                        200,
                        vec![],
                        json!({"slug": "dep-p", "title": "Dep P"}).to_string().into_bytes(),
                    ),
                    "/files/mod-a.jar" => {
                        if count == 0 {
                            (429, vec![("Retry-After".into(), "0".into())], vec![])
                        } else {
                            (200, vec![], mod_bytes.clone())
                        }
                    }
                    "/files/other.jar" => (200, vec![], mod_bytes.clone()),
                    "/files/dep.jar" => (200, vec![], dep_bytes.clone()),
                    other => (500, vec![], format!("unexpected {other}").into_bytes()),
                }
            }
        }));
        let root = temp_dir("flow");
        let instance_dir = root.join("instances/home");
        let client = client().unwrap();
        let hits = search(
            &client,
            &format!("{base_url}/v2"),
            "mod a",
            "mod",
            "1.21.4",
            Some("fabric"),
            0,
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Mod A");
        // File URLs in the fixture point at http://x; rewrite through the
        // mock by planning, then fixing URLs to the mock host.
        let mut plan = plan_install(
            &client,
            &format!("{base_url}/v2"),
            "mod-a",
            "mod-a",
            "Mod A",
            "mod",
            "1.21.4",
            Some("fabric"),
            &[],
        )
        .unwrap();
        // Newest version wins; within it the primary file wins.
        assert_eq!(plan.files.len(), 2);
        assert_eq!(plan.files[0].version_id, "v2");
        assert_eq!(plan.files[0].file.filename, "mod-a.jar");
        assert_eq!(plan.files[1].title, "Dep P");
        for planned in &mut plan.files {
            planned.file.url = planned.file.url.replacen("http://x", &base_url, 1);
        }
        let mut records = Vec::new();
        for planned in &plan.files {
            let dest = install_file(
                &client,
                &planned.file,
                &planned.file.hashes,
                &kind_dir(&instance_dir, &planned.kind),
            )
            .unwrap();
            assert!(dest.is_file());
            upsert_record(
                &mut records,
                InstalledRecord {
                    project_id: planned.project_id.clone(),
                    slug: planned.slug.clone(),
                    title: planned.title.clone(),
                    version_id: planned.version_id.clone(),
                    file_name: planned.file.filename.clone(),
                    kind: planned.kind.clone(),
                },
            );
        }
        save_records(&instance_dir, &records).unwrap();
        assert_eq!(
            std::fs::read(instance_dir.join("mods/mod-a.jar")).unwrap(),
            mod_bytes
        );
        assert_eq!(
            std::fs::read(instance_dir.join("mods/dep.jar")).unwrap(),
            dep_bytes
        );
        let loaded = load_records(&instance_dir);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[1].title, "Dep P");
        assert_eq!(loaded[0].kind, "mod");
        // The optional dependency was never even queried.
        let seen = seen.lock().unwrap();
        assert!(!seen.iter().any(|p| p.contains("opt-p")), "{seen:?}");
        // The 429 on the first download attempt was retried once.
        assert_eq!(seen.iter().filter(|p| *p == "/files/mod-a.jar").count(), 2);
        drop(seen);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn hash_mismatch_deletes_temp_and_installs_nothing() {
        let good = b"good-bytes".to_vec();
        let (base_url, _) = mock_server(std::sync::Arc::new({
            let good = good.clone();
            move |path, _| {
                if path.starts_with("/files/") {
                    (200, vec![], good.clone())
                } else {
                    (500, vec![], vec![])
                }
            }
        }));
        let root = temp_dir("mismatch");
        let dir = root.join("mods");
        let file = ModFile {
            url: format!("{base_url}/files/bad.jar"),
            filename: "bad.jar".into(),
            primary: true,
            hashes: FileHashes {
                sha1: None,
                sha512: Some(sha512_hex(b"different")),
            },
        };
        let client = client().unwrap();
        let error = install_file(&client, &file, &file.hashes, &dir).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("bad.jar"), "{message}");
        assert!(message.contains("SHA-512 mismatch"), "{message}");
        assert!(!dir.join("bad.jar").exists());
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn records_roundtrip() {
        let root = temp_dir("records");
        let instance_dir = root.join("instances/home");
        assert!(load_records(&instance_dir).is_empty());
        let mut records = Vec::new();
        upsert_record(
            &mut records,
            InstalledRecord {
                project_id: "p1".into(),
                slug: "s1".into(),
                title: "T1".into(),
                version_id: "v1".into(),
                file_name: "a.jar".into(),
                kind: "mod".into(),
            },
        );
        upsert_record(
            &mut records,
            InstalledRecord {
                project_id: "p1".into(),
                slug: "s1".into(),
                title: "T1".into(),
                version_id: "v2".into(),
                file_name: "a.jar".into(),
                kind: "mod".into(),
            },
        );
        save_records(&instance_dir, &records).unwrap();
        let loaded = load_records(&instance_dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].version_id, "v2");
        let json = std::fs::read_to_string(records_path(&instance_dir)).unwrap();
        assert!(json.contains("\"type\":\"mod\""), "{json}");
        std::fs::remove_dir_all(root).unwrap();
    }
}
