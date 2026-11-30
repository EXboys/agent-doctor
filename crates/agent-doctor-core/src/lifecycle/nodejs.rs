//! Bootstrap a user-local Node.js when `npm` is missing (Claude/Codex/dsh install).
//!
//! Windows uses the official zip (no Administrator / winget). Unix uses the
//! official `.tar.gz` via `tar`. Installed under [`managed_nodejs_root`].

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::adapters::util::{find_binary, managed_nodejs_root, prepend_user_path};
use crate::exec::command_for_path;

use super::download_route::{use_china_mirrors, NODE_MIRROR, NPM_MIRROR};

const NODE_DIST_INDEX: &str = "https://nodejs.org/dist/index.json";
const NODE_DIST_BASE: &str = "https://nodejs.org/dist";
/// Used when nodejs.org/dist/index.json is unreachable.
const NODE_LTS_FALLBACK: &str = "v22.19.0";
/// Official installer default when `npm view openclaw engines.node` cannot be read.
/// The live range wins whenever the registry answers, so a later OpenClaw bump is picked up
/// without a new app release. This fallback still has to reject Node 25.
const OPENCLAW_NODE_ENGINE_FALLBACK: &str = ">=24.16.0 <25 || >=26.1.0";

pub fn npm_available() -> bool {
    find_binary("npm").is_some()
}

/// Ensure `npm` is on PATH, installing a local Node LTS if needed.
pub fn ensure_npm() -> Result<PathBuf> {
    ensure_npm_with_progress(|_, _| {})
}

/// Make the `node` on PATH at least `minimum` (`major.minor.patch`).
///
/// npm packages declare the Node they need in `engines.node`; running their CLI
/// on anything older can exit 0 with no output, which looks like a broken chat
/// rather than a broken install. When the machine's Node is too old this drops a
/// newer one into the managed runtime directory and puts it first on PATH, so
/// the next launch picks it up without touching a system-wide install.
///
/// Returns the version now in effect.
pub fn ensure_node_at_least(minimum: &str) -> Result<String> {
    ensure_node_at_least_with_progress(minimum, |_, _| {})
}

/// `on_progress(message, percent)` — percent is 0–100 for this Node bootstrap step.
pub fn ensure_node_at_least_with_progress<F>(minimum: &str, mut on_progress: F) -> Result<String>
where
    F: FnMut(&str, u8),
{
    if let Some(current) = node_version_on_path() {
        if !crate::version_check::version_is_older(&current, minimum) {
            on_progress(
                &format!("Node.js {current} already satisfies >= {minimum}"),
                100,
            );
            return Ok(current);
        }
        on_progress(
            &format!("Node.js {current} is older than {minimum} — installing a newer one…"),
            2,
        );
    } else {
        on_progress("Node.js not found — installing one (no admin required)…", 2);
    }

    let dest = managed_nodejs_root();
    let already_installed = node_version_in_dir(&dest)
        .filter(|version| !crate::version_check::version_is_older(version, minimum));
    if already_installed.is_none() {
        let _ = fs::remove_dir_all(&dest);
        install_managed_nodejs(&dest, Some(minimum), &mut on_progress)?;
    }
    prepend_user_path(&dest);
    prepend_user_path(&dest.join("bin"));

    let version = node_version_in_dir(&dest)
        .or_else(node_version_on_path)
        .with_context(|| {
            format!(
                "Node.js was installed to {} but no version could be read back",
                dest.display()
            )
        })?;
    if crate::version_check::version_is_older(&version, minimum) {
        bail!("installed Node.js {version} still does not satisfy >= {minimum}");
    }
    on_progress(&format!("Node.js {version} ready"), 100);
    Ok(version)
}

/// The Node now first on PATH, and the range that decided it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnsuredNode {
    pub version: String,
    pub range: String,
}

/// Put a Node that satisfies OpenClaw's `engines.node` first on PATH.
///
/// The user's own Node (nvm, Homebrew, a company image) stays where it is.
/// When it is too old, fails the SQLite check, or sits in the range OpenClaw
/// refuses, a matching official build is installed under the app's runtime
/// directory and prepended for this process only.
pub fn ensure_openclaw_node() -> Result<EnsuredNode> {
    ensure_openclaw_node_with_progress(|_, _| {})
}

/// `on_progress(message, percent)` — percent is 0–100 for this Node bootstrap step.
pub fn ensure_openclaw_node_with_progress<F>(on_progress: F) -> Result<EnsuredNode>
where
    F: FnMut(&str, u8),
{
    ensure_package_node_with_progress(
        "openclaw",
        Some(OPENCLAW_NODE_ENGINE_FALLBACK),
        true,
        on_progress,
    )
}

/// Prepare Node for an npm CLI before its installer runs.
///
/// `fallback` is used when the registry cannot be asked. `None` means "any
/// Node that can run npm" — the install is not refused just because the
/// registry is quiet. `require_sqlite` is OpenClaw's extra check: a version
/// inside the range can still ship a SQLite build the installer rejects.
pub fn ensure_package_node_with_progress<F>(
    package: &str,
    fallback: Option<&str>,
    require_sqlite: bool,
    mut on_progress: F,
) -> Result<EnsuredNode>
where
    F: FnMut(&str, u8),
{
    let range = npm_engine_range(package).or_else(|| fallback.map(str::to_string));
    let Some(range) = range else {
        ensure_npm_with_progress(&mut on_progress)?;
        return Ok(EnsuredNode {
            version: node_version_on_path().unwrap_or_default(),
            range: String::new(),
        });
    };
    let version =
        ensure_node_satisfying_range_with_progress(&range, require_sqlite, &mut on_progress)?;
    Ok(EnsuredNode { version, range })
}

/// Install a Node inside `range` when the one on PATH is outside it.
pub fn ensure_node_satisfying_range(range: &str) -> Result<String> {
    ensure_node_satisfying_range_with_progress(range, false, |_, _| {})
}

fn npm_engine_range(package: &str) -> Option<String> {
    let npm = find_binary("npm")?;
    let mut args = vec![
        "view",
        package,
        "engines.node",
        "--fetch-timeout=8000",
        "--fetch-retries=0",
    ];
    let registry;
    if use_china_mirrors() {
        args.push("--registry");
        registry = NPM_MIRROR.to_string();
        args.push(registry.as_str());
    }
    let output = crate::exec::run_output(&npm, &args, Duration::from_secs(5)).ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line.trim_matches(['"', '\'']).trim();
    crate::probe::minimum_from_range(line).map(|_| line.to_string())
}

fn ensure_node_satisfying_range_with_progress<F>(
    range: &str,
    require_sqlite: bool,
    mut on_progress: F,
) -> Result<String>
where
    F: FnMut(&str, u8),
{
    if let Some(node) = find_binary("node") {
        if let Some(version) = binary_meets(&node, range, require_sqlite) {
            on_progress(&format!("运行环境 {version} 已经可以用"), 100);
            return Ok(version);
        }
        if let Some(version) = read_node_version(&node) {
            on_progress(
                &format!("这台电脑的运行环境是 {version}，这次安装用不了，正在另装一份…"),
                2,
            );
        }
    } else {
        on_progress("这台电脑还没有可用的安装环境，正在下载…", 2);
    }

    let dest = managed_nodejs_root();
    if let Some(binary) = node_binary_in_dir(&dest) {
        if let Some(version) = binary_meets(&binary, range, require_sqlite) {
            prepend_user_path(&dest);
            prepend_user_path(&dest.join("bin"));
            on_progress(&format!("运行环境 {version} 已备好"), 100);
            return Ok(version);
        }
    }

    install_managed_nodejs_for_range(&dest, range, &mut on_progress)?;
    prepend_user_path(&dest);
    prepend_user_path(&dest.join("bin"));

    let binary = node_binary_in_dir(&dest).with_context(|| {
        format!(
            "Node.js was installed to {} but no version could be read back",
            dest.display()
        )
    })?;
    let version = binary_meets(&binary, range, require_sqlite).with_context(|| {
        format!(
            "Node.js at {} still does not satisfy {range}",
            dest.display()
        )
    })?;
    on_progress(&format!("运行环境 {version} 已备好"), 100);
    Ok(version)
}

fn binary_meets(binary: &Path, range: &str, require_sqlite: bool) -> Option<String> {
    let version = read_node_version(binary)?;
    if !crate::probe::version_satisfies_range(&version, range) {
        return None;
    }
    if require_sqlite && !node_sqlite_safe(binary) {
        return None;
    }
    Some(version)
}

/// OpenClaw's installer rejects a Node whose bundled SQLite truncates text at a NUL.
fn node_sqlite_safe(binary: &Path) -> bool {
    // Same gate as OpenClaw's installer: SQLite build plus a NUL round-trip.
    const SCRIPT: &str = r#"
try {
  const { DatabaseSync } = require("node:sqlite");
  const db = new DatabaseSync(":memory:");
  const value = db.prepare("SELECT sqlite_version() AS version").get()?.version;
  const match = typeof value === "string" ? /^(\d+)\.(\d+)\.(\d+)$/.exec(value) : null;
  const major = Number(match?.[1]);
  const minor = Number(match?.[2]);
  const patch = Number(match?.[3]);
  const safe = major > 3 || (major === 3 && (minor > 51 || (minor === 51 && patch >= 3) || (minor === 50 && patch >= 7) || (minor === 44 && patch >= 6)));
  const text = "a\u0000b\u0000";
  const bytes = Buffer.from(text, "utf8");
  const json = JSON.stringify({ value: text });
  db.exec("CREATE TABLE probe (text_value TEXT, blob_value BLOB, json_value TEXT)");
  db.prepare("INSERT INTO probe VALUES (?, ?, ?)").run(text, bytes, json);
  const row = db.prepare("SELECT text_value, blob_value, json_value FROM probe").get();
  const textSafe = typeof row?.text_value === "string" && row.text_value.length === text.length && Buffer.from(row.text_value, "utf8").equals(bytes);
  const blobSafe = row?.blob_value instanceof Uint8Array && Buffer.from(row.blob_value).equals(bytes);
  const jsonSafe = row?.json_value === json && JSON.parse(row.json_value).value === text;
  db.close();
  process.exit(safe && textSafe && blobSafe && jsonSafe ? 0 : 1);
} catch (e) {
  process.exit(1);
}
"#;
    crate::exec::run_output(binary, &["-e", SCRIPT], Duration::from_secs(8))
        .ok()
        .is_some_and(|output| output.status.success())
}

/// Keep the Node just prepared in front of nvm and Homebrew for this command.
/// An empty range pins whatever `node` is first. The user's login shell is unchanged.
pub fn command_with_prepared_node(
    command: String,
    range: Option<&str>,
    require_sqlite: bool,
) -> String {
    let Some(node) = find_binary("node") else {
        return command;
    };
    if let Some(range) = range.filter(|range| !range.is_empty()) {
        if binary_meets(&node, range, require_sqlite).is_none() {
            return command;
        }
    }
    let Some(bin) = node.parent() else {
        return command;
    };
    let raw = bin.display().to_string();
    if raw.contains(['"', '$', '\n', '\r']) {
        return command;
    }
    #[cfg(windows)]
    {
        format!("set \"PATH={raw};%PATH%\" && {command}")
    }
    #[cfg(not(windows))]
    {
        format!("export PATH=\"{raw}:$PATH\"; {command}")
    }
}

fn node_binary_in_dir(dir: &Path) -> Option<PathBuf> {
    let binary = if cfg!(windows) {
        dir.join("node.exe")
    } else {
        dir.join("bin").join("node")
    };
    binary.is_file().then_some(binary)
}

fn node_version_in_dir(dir: &Path) -> Option<String> {
    read_node_version(&node_binary_in_dir(dir)?)
}

fn node_version_on_path() -> Option<String> {
    read_node_version(&find_binary("node")?)
}

fn read_node_version(binary: &Path) -> Option<String> {
    let output = crate::exec::run_output(binary, &["--version"], Duration::from_secs(10)).ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    crate::version_check::extract_version(raw.trim())
}

/// `on_progress(message, percent)` — percent is 0–100 for this Node bootstrap step.
pub fn ensure_npm_with_progress<F>(mut on_progress: F) -> Result<PathBuf>
where
    F: FnMut(&str, u8),
{
    if let Some(npm) = find_binary("npm") {
        on_progress(&format!("Using existing npm at {}", npm.display()), 100);
        return Ok(npm);
    }

    on_progress(
        "npm not found — installing a local Node.js LTS (no admin required)…",
        2,
    );
    let dest = managed_nodejs_root();
    if npm_in_dir(&dest).is_none() {
        install_managed_nodejs(&dest, None, &mut on_progress)?;
    }
    prepend_user_path(&dest);
    prepend_user_path(&dest.join("bin"));

    find_binary("npm")
        .or_else(|| npm_in_dir(&dest))
        .with_context(|| {
            format!(
                "Node.js was installed to {} but npm was still not found",
                dest.display()
            )
        })
}

fn npm_in_dir(root: &Path) -> Option<PathBuf> {
    find_binary_in(&[root.to_path_buf(), root.join("bin")], "npm")
}

fn find_binary_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    for dir in dirs {
        #[cfg(windows)]
        {
            for ext in [".cmd", ".exe", ".bat"] {
                let candidate = dir.join(format!("{name}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn install_managed_nodejs<F>(dest: &Path, minimum: Option<&str>, on_progress: &mut F) -> Result<()>
where
    F: FnMut(&str, u8),
{
    let client = node_download_client()?;

    on_progress("Looking up Node.js LTS…", 4);
    let version = match minimum {
        Some(minimum) => {
            resolve_version_at_least(&client, minimum).unwrap_or_else(|| format!("v{minimum}"))
        }
        None => resolve_lts_version(&client).unwrap_or_else(|_| NODE_LTS_FALLBACK.to_string()),
    };
    install_resolved_nodejs(&client, dest, &version, on_progress)
}

fn install_managed_nodejs_for_range<F>(dest: &Path, range: &str, on_progress: &mut F) -> Result<()>
where
    F: FnMut(&str, u8),
{
    let client = node_download_client()?;
    on_progress("正在查找可用的安装环境…", 4);
    let mut versions = resolve_versions_for_range(&client, range);
    if versions.is_empty() {
        if let Some(floor) = crate::probe::minimum_from_range(range) {
            versions.push(format!("v{floor}"));
        }
    }
    if versions.is_empty() {
        bail!("no Node.js release satisfies {range}");
    }
    // One private copy is shared. Prefer a build OpenClaw can also use, and
    // keep the others behind it for when the mirror has not caught up.
    versions = order_for_shared_runtime(versions);
    install_first_available(&client, dest, &versions, on_progress)
}

/// Try the China mirror for several matching releases before the official host.
/// A missing newest build must not sit on nodejs.org while an older mirror copy exists.
fn install_first_available<F>(
    client: &reqwest::blocking::Client,
    dest: &Path,
    versions: &[String],
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(&str, u8),
{
    let mut last_error = None;
    if use_china_mirrors() {
        for version in versions.iter().take(3) {
            let archive = node_archive_name(version);
            let url = format!("{NODE_MIRROR}/{version}/{archive}");
            match download_bytes(client, &url, on_progress) {
                Ok(bytes) => return commit_node_bytes(dest, version, &bytes, on_progress),
                Err(error) => last_error = Some(error),
            }
        }
    }
    if let Some(version) = versions.first() {
        let archive = node_archive_name(version);
        let url = format!("{NODE_DIST_BASE}/{version}/{archive}");
        match download_bytes(client, &url, on_progress) {
            Ok(bytes) => return commit_node_bytes(dest, version, &bytes, on_progress),
            Err(error) => last_error = Some(error),
        }
    }
    match last_error {
        Some(error) => Err(error),
        None => bail!("no Node.js download URL"),
    }
}

fn commit_node_bytes<F>(dest: &Path, version: &str, bytes: &[u8], on_progress: &mut F) -> Result<()>
where
    F: FnMut(&str, u8),
{
    on_progress(
        &format!(
            "Downloaded {} — extracting to {}",
            format_bytes(bytes.len() as u64),
            dest.display()
        ),
        82,
    );
    let archive = node_archive_name(version);
    let staging = dest
        .parent()
        .unwrap_or(dest)
        .join(format!(".nodejs-staging-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).with_context(|| format!("create {}", staging.display()))?;
    let extract_result = if archive.ends_with(".zip") {
        extract_zip(bytes, &staging, on_progress)
    } else {
        extract_tar_gz(bytes, &staging, on_progress)
    };
    if let Err(error) = extract_result {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    let unpacked = find_unpacked_root(&staging).context("Node.js archive had no node binary")?;
    if dest.exists() {
        fs::remove_dir_all(dest).with_context(|| format!("remove previous {}", dest.display()))?;
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(&unpacked, dest).is_err() {
        copy_dir_all(&unpacked, dest)?;
    }
    let _ = fs::remove_dir_all(&staging);
    on_progress(
        &format!("Node.js {version} ready at {}", dest.display()),
        100,
    );
    Ok(())
}

fn node_download_client() -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("agent-doctor/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(180))
        .connect_timeout(Duration::from_secs(20))
        .build()
        .context("failed to build HTTP client for Node.js download")
}

fn install_resolved_nodejs<F>(
    client: &reqwest::blocking::Client,
    dest: &Path,
    version: &str,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(&str, u8),
{
    let archive = node_archive_name(version);
    let urls = node_archive_urls(version, &archive);
    on_progress(&format!("Downloading Node.js {version}…"), 6);

    let bytes = download_first(client, &urls, on_progress)?;
    on_progress(
        &format!(
            "Downloaded {} — extracting to {}",
            format_bytes(bytes.len() as u64),
            dest.display()
        ),
        82,
    );

    let staging = dest
        .parent()
        .unwrap_or(dest)
        .join(format!(".nodejs-staging-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).with_context(|| format!("create {}", staging.display()))?;

    let extract_result = if archive.ends_with(".zip") {
        extract_zip(&bytes, &staging, on_progress)
    } else {
        extract_tar_gz(&bytes, &staging, on_progress)
    };
    if let Err(error) = extract_result {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }

    let unpacked = find_unpacked_root(&staging).context("Node.js archive had no node binary")?;
    if dest.exists() {
        fs::remove_dir_all(dest).with_context(|| format!("remove previous {}", dest.display()))?;
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(&unpacked, dest).is_err() {
        copy_dir_all(&unpacked, dest)?;
    }
    let _ = fs::remove_dir_all(&staging);
    on_progress(
        &format!("Node.js {version} ready at {}", dest.display()),
        100,
    );
    Ok(())
}

#[derive(Debug, Deserialize)]
struct DistIndexEntry {
    version: String,
    lts: serde_json::Value,
}

fn resolve_lts_version(client: &reqwest::blocking::Client) -> Result<String> {
    let mut last_error = None;
    for url in node_index_urls() {
        match fetch_lts_version(client, &url) {
            Ok(version) => return Ok(version),
            Err(error) => last_error = Some(error),
        }
    }
    match last_error {
        Some(error) => Err(error),
        None => bail!("no Node.js index URL"),
    }
}

fn node_index_urls() -> Vec<String> {
    node_index_urls_routed(use_china_mirrors())
}

fn node_index_urls_routed(china: bool) -> Vec<String> {
    let mut urls = Vec::new();
    if china {
        urls.push(format!("{NODE_MIRROR}/index.json"));
    }
    urls.push(NODE_DIST_INDEX.to_string());
    urls
}

fn node_archive_urls(version: &str, archive: &str) -> Vec<String> {
    node_archive_urls_routed(use_china_mirrors(), version, archive)
}

fn node_archive_urls_routed(china: bool, version: &str, archive: &str) -> Vec<String> {
    let mut urls = Vec::new();
    if china {
        urls.push(format!("{NODE_MIRROR}/{version}/{archive}"));
    }
    urls.push(format!("{NODE_DIST_BASE}/{version}/{archive}"));
    urls
}

fn fetch_lts_version(client: &reqwest::blocking::Client, url: &str) -> Result<String> {
    fetch_index(client, url)?
        .into_iter()
        .find(|entry| entry.lts.is_string())
        .map(|entry| entry.version)
        .context("no LTS release in node index")
}

/// Highest release in the index at or above `minimum`, preferring LTS.
///
/// Falls back to `None` when the index is unreachable; the caller then tries the
/// minimum itself as an archive tag.
fn resolve_version_at_least(client: &reqwest::blocking::Client, minimum: &str) -> Option<String> {
    for url in node_index_urls() {
        let Ok(entries) = fetch_index(client, &url) else {
            continue;
        };
        if let Some(version) = pick_index_version(&entries, minimum) {
            return Some(version);
        }
    }
    None
}

fn pick_index_version(entries: &[DistIndexEntry], minimum: &str) -> Option<String> {
    let usable = |entry: &&DistIndexEntry| {
        !crate::version_check::version_is_older(entry.version.trim_start_matches('v'), minimum)
    };
    entries
        .iter()
        .find(|entry| entry.lts.is_string() && usable(entry))
        .or_else(|| entries.iter().find(usable))
        .map(|entry| entry.version.clone())
}

fn resolve_versions_for_range(client: &reqwest::blocking::Client, range: &str) -> Vec<String> {
    for url in node_index_urls() {
        let Ok(entries) = fetch_index(client, &url) else {
            continue;
        };
        let versions = matching_versions(&entries, range);
        if !versions.is_empty() {
            return versions;
        }
    }
    Vec::new()
}

fn matching_versions(entries: &[DistIndexEntry], range: &str) -> Vec<String> {
    let matches = |entry: &DistIndexEntry| {
        let version = entry.version.trim_start_matches(['v', 'V']);
        !version.contains('-') && crate::probe::version_satisfies_range(version, range)
    };
    let mut versions = Vec::new();
    versions.extend(
        entries
            .iter()
            .filter(|entry| entry.lts.is_string() && matches(entry))
            .map(|entry| entry.version.clone()),
    );
    versions.extend(
        entries
            .iter()
            .filter(|entry| !entry.lts.is_string() && matches(entry))
            .map(|entry| entry.version.clone()),
    );
    versions
}

/// Newest LTS that OpenClaw accepts comes first. Releases outside that range
/// stay available when the requested range cannot be met by those builds.
fn order_for_shared_runtime(versions: Vec<String>) -> Vec<String> {
    let shared: Vec<String> = versions
        .iter()
        .filter(|version| {
            crate::probe::version_satisfies_range(
                version.trim_start_matches(['v', 'V']),
                OPENCLAW_NODE_ENGINE_FALLBACK,
            )
        })
        .cloned()
        .collect();
    if shared.is_empty() {
        return versions;
    }
    let mut ordered = shared;
    for version in versions {
        if !ordered.contains(&version) {
            ordered.push(version);
        }
    }
    ordered
}

#[cfg(test)]
fn pick_index_version_for_range(entries: &[DistIndexEntry], range: &str) -> Option<String> {
    matching_versions(entries, range).into_iter().next()
}

fn fetch_index(client: &reqwest::blocking::Client, url: &str) -> Result<Vec<DistIndexEntry>> {
    client
        .get(url)
        .send()
        .with_context(|| format!("node index {url}"))?
        .error_for_status()
        .with_context(|| format!("node index {url} HTTP"))?
        .json()
        .with_context(|| format!("node index {url} JSON"))
}

fn node_archive_name(version: &str) -> String {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "x64",
    };
    match std::env::consts::OS {
        "windows" => format!("node-{version}-win-{arch}.zip"),
        "macos" => format!("node-{version}-darwin-{arch}.tar.gz"),
        _ => format!("node-{version}-linux-{arch}.tar.gz"),
    }
}

fn download_first<F>(
    client: &reqwest::blocking::Client,
    urls: &[String],
    on_progress: &mut F,
) -> Result<Vec<u8>>
where
    F: FnMut(&str, u8),
{
    let mut last_error = None;
    for url in urls {
        match download_bytes(client, url, on_progress) {
            Ok(bytes) => return Ok(bytes),
            Err(error) => last_error = Some(error),
        }
    }
    match last_error {
        Some(error) => Err(error),
        None => bail!("no Node.js download URL"),
    }
}

fn download_bytes<F>(
    client: &reqwest::blocking::Client,
    url: &str,
    on_progress: &mut F,
) -> Result<Vec<u8>>
where
    F: FnMut(&str, u8),
{
    use std::io::Read;
    use std::time::Instant;

    let mut response = client
        .get(url)
        .send()
        .with_context(|| format!("download {url}"))?
        .error_for_status()
        .with_context(|| format!("download {url} HTTP"))?;
    let total = response.content_length();
    let mut buf = vec![0u8; 64 * 1024];
    let mut out = Vec::new();
    if let Some(len) = total {
        out.reserve(len as usize);
    }
    let mut last_emit = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    let mut last_pct = 255u8;
    loop {
        let n = response.read(&mut buf).context("read Node.js download")?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        let pct = download_percent(out.len() as u64, total);
        if last_pct == 255 || last_emit.elapsed() >= Duration::from_millis(250) || pct >= 80 {
            on_progress(&format_download_status(out.len() as u64, total), pct);
            last_emit = Instant::now();
            last_pct = pct;
        }
    }
    on_progress(&format_download_status(out.len() as u64, total), 80);
    Ok(out)
}

fn download_percent(read: u64, total: Option<u64>) -> u8 {
    match total {
        Some(total) if total > 0 => (6 + read.saturating_mul(74) / total).min(80) as u8,
        _ => 20,
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    }
}

fn format_download_status(read: u64, total: Option<u64>) -> String {
    match total {
        Some(total) if total > 0 => format!(
            "Downloading Node.js {} / {}",
            format_bytes(read),
            format_bytes(total)
        ),
        _ => format!("Downloading Node.js {}…", format_bytes(read)),
    }
}

fn extract_zip<F>(bytes: &[u8], dest: &Path, on_progress: &mut F) -> Result<()>
where
    F: FnMut(&str, u8),
{
    let reader = Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(reader).context("invalid Node.js zip")?;
    let total = archive.len().max(1);
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).context("read Node.js zip entry")?;
        let Some(rel) = file.enclosed_name() else {
            continue;
        };
        let outpath = dest.join(rel);
        if file.is_dir() {
            fs::create_dir_all(&outpath)?;
            continue;
        }
        if let Some(parent) = outpath.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut outfile = fs::File::create(&outpath)?;
        std::io::copy(&mut file, &mut outfile)?;
        if index == 0 || index == total - 1 || index % 25 == 0 {
            let pct = (82 + (index as u64 * 14 / total as u64) as u8).min(96);
            on_progress(
                &format!("Extracting Node.js ({}/{})", index + 1, total),
                pct,
            );
        }
    }
    Ok(())
}

fn extract_tar_gz<F>(bytes: &[u8], dest: &Path, on_progress: &mut F) -> Result<()>
where
    F: FnMut(&str, u8),
{
    let archive_path = dest.join("node.tar.gz");
    fs::write(&archive_path, bytes).context("write node tarball")?;
    on_progress("Extracting Node.js archive…", 86);
    let status = {
        let mut cmd = command_for_path(Path::new("tar"));
        cmd.args([
            "-xzf",
            &archive_path.to_string_lossy(),
            "-C",
            &dest.to_string_lossy(),
        ]);
        cmd.status().context("run tar")?
    };
    let _ = fs::remove_file(&archive_path);
    if !status.success() {
        bail!("tar exited with {status}");
    }
    Ok(())
}

fn find_unpacked_root(staging: &Path) -> Option<PathBuf> {
    if node_present(staging) {
        return Some(staging.to_path_buf());
    }
    let entries = fs::read_dir(staging).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && node_present(&path) {
            return Some(path);
        }
    }
    None
}

fn node_present(root: &Path) -> bool {
    root.join("node.exe").is_file()
        || root.join("node").is_file()
        || root.join("bin").join("node").is_file()
        || npm_in_dir(root).is_some()
}

fn copy_dir_all(src: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        if from.is_dir() {
            copy_dir_all(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn china_node_urls_try_mirror_before_official() {
        let index = node_index_urls_routed(true);
        assert_eq!(
            index[0],
            "https://cdn.npmmirror.com/binaries/node/index.json"
        );
        assert_eq!(index[1], NODE_DIST_INDEX);
        let archives =
            node_archive_urls_routed(false, "v22.19.0", "node-v22.19.0-darwin-arm64.tar.gz");
        assert_eq!(archives.len(), 1);
        assert!(archives[0].starts_with("https://nodejs.org/dist/"));
        let china = node_archive_urls_routed(true, "v22.19.0", "node-v22.19.0-darwin-arm64.tar.gz");
        assert!(china[0].contains("cdn.npmmirror.com"));
        assert!(china[1].starts_with("https://nodejs.org/dist/"));
    }

    #[test]
    fn archive_name_matches_this_os() {
        let name = node_archive_name("v22.19.0");
        assert!(name.starts_with("node-v22.19.0-"));
        if cfg!(windows) {
            assert!(name.ends_with(".zip"));
            assert!(name.contains("-win-"));
        } else if cfg!(target_os = "macos") {
            assert!(name.ends_with(".tar.gz"));
            assert!(name.contains("-darwin-"));
        } else {
            assert!(name.ends_with(".tar.gz"));
            assert!(name.contains("-linux-"));
        }
    }

    #[test]
    fn managed_root_is_user_local() {
        let root = managed_nodejs_root();
        let display = root.to_string_lossy();
        assert!(
            display.contains("AgentDoctor") || display.contains("agent-doctor"),
            "{display}"
        );
        assert!(display.contains("nodejs"));
    }

    #[test]
    fn ensure_npm_reuses_existing_binary() {
        if find_binary("npm").is_none() {
            return;
        }
        let path = ensure_npm().expect("existing npm");
        assert!(path.exists());
    }

    #[test]
    fn download_percent_scales_into_node_step() {
        assert_eq!(download_percent(0, Some(100)), 6);
        assert_eq!(download_percent(50, Some(100)), 43);
        assert_eq!(download_percent(100, Some(100)), 80);
        assert_eq!(download_percent(10, None), 20);
    }

    #[test]
    fn format_download_status_includes_totals() {
        let text = format_download_status(5 * 1024 * 1024, Some(30 * 1024 * 1024));
        assert!(text.contains("5.0 MB"), "{text}");
        assert!(text.contains("30.0 MB"), "{text}");
    }

    fn index_entry(version: &str, lts: bool) -> DistIndexEntry {
        DistIndexEntry {
            version: version.to_string(),
            lts: if lts {
                serde_json::json!("LTS")
            } else {
                serde_json::Value::Bool(false)
            },
        }
    }

    #[test]
    fn openclaw_index_pick_skips_node_25_and_old_lts() {
        let entries = vec![
            index_entry("v26.12.1", true),
            index_entry("v25.2.1", false),
            index_entry("v24.22.1", true),
            index_entry("v22.21.0", true),
        ];
        let range = ">=24.16.0 <25 || >=26.1.0";
        assert_eq!(
            pick_index_version_for_range(&entries, range).as_deref(),
            Some("v26.12.1")
        );
        assert_eq!(
            pick_index_version_for_range(&entries, ">=24.16.0 <25").as_deref(),
            Some("v24.22.1")
        );
        assert!(pick_index_version_for_range(&entries, ">=99").is_none());
    }

    #[test]
    fn shared_runtime_prefers_a_build_openclaw_can_use() {
        let ordered = order_for_shared_runtime(vec![
            "v26.12.1".into(),
            "v25.2.1".into(),
            "v24.22.1".into(),
            "v22.21.0".into(),
        ]);
        assert_eq!(ordered[0], "v26.12.1");
        assert_eq!(ordered[1], "v24.22.1");
        assert!(ordered.iter().position(|v| v == "v25.2.1") > Some(1));
    }
}
