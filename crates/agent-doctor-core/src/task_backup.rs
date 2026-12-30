//! A copy of the project taken right before a task edits it, and the way back.
//!
//! Only files the task itself changed are put back, so later work on other files
//! survives. Whatever a restore replaces is kept inside the backup folder.
//!
//! Not covered: `.git` history, folders that can be downloaded again
//! (`node_modules` and friends), and anything outside the project folder.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAX_FILES: usize = 100_000;
const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const KEEP_MS: u64 = 14 * 24 * 60 * 60 * 1000;
const KEEP_COUNT: usize = 20;
const PARTIAL_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1000;

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".gradle",
    "Pods",
];
/// Written by the system or by Agent Doctor itself while a task runs.
const SKIP_FILES: &[&str] = &[".git", ".DS_Store", "Thumbs.db", "proactive-log.md"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupError {
    /// No project folder, or it is gone.
    NoFolder,
    /// The home folder or a parent of it: far more than one project.
    TooBroad,
    TooLarge,
    /// A file could not be read or copied, or the disk is full.
    Failed,
    NotFound,
    /// Files moved on since the task ended; the person has to agree first.
    ChangedSince,
}

impl BackupError {
    pub fn code(self) -> &'static str {
        match self {
            Self::NoFolder => "no_folder",
            Self::TooBroad => "too_broad",
            Self::TooLarge => "too_large",
            Self::Failed => "failed",
            Self::NotFound => "not_found",
            Self::ChangedSince => "changed_since",
        }
    }
}

impl From<std::io::Error> for BackupError {
    fn from(_: std::io::Error) -> Self {
        Self::Failed
    }
}

impl From<serde_json::Error> for BackupError {
    fn from(_: serde_json::Error) -> Self {
        Self::Failed
    }
}

type Result<T> = std::result::Result<T, BackupError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Added,
    Edited,
    Deleted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Change {
    path: String,
    kind: ChangeKind,
    /// What the task left behind. `None` means the file was gone.
    after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Meta {
    session_id: String,
    project: PathBuf,
    created_ms: u64,
    finished_ms: Option<u64>,
    restored_ms: Option<u64>,
    changes: Vec<Change>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    size: u64,
    modified_ns: u128,
    changed_ns: i128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Entry {
    File(Stamp),
    Link(PathBuf),
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Listing {
    entries: BTreeMap<String, Entry>,
    dirs: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    pub kind: ChangeKind,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskBackupInfo {
    pub files: Vec<ChangedFile>,
    /// Files edited again after the task ended.
    pub changed_since: Vec<String>,
    /// Another task ran in the same project at the same time, or this one never
    /// reported its end, so some changes may not be its own.
    pub uncertain: bool,
    pub restored: bool,
    pub expires_at_ms: u64,
}

pub struct TaskBackups {
    root: PathBuf,
}

impl TaskBackups {
    pub fn open_default() -> Result<Self> {
        let home = dirs::home_dir().ok_or(BackupError::Failed)?;
        Ok(Self::at(home.join(".agent-doctor").join("task-backups")))
    }

    pub fn at(root: PathBuf) -> Self {
        Self { root }
    }

    /// Copy the project. Nothing half-done is ever listed as a backup.
    pub fn create(&self, project: &Path, session_id: &str) -> Result<()> {
        if !project.is_absolute() {
            return Err(BackupError::NoFolder);
        }
        let project = project.canonicalize().map_err(|_| BackupError::NoFolder)?;
        if !project.is_dir() {
            return Err(BackupError::NoFolder);
        }
        fs::create_dir_all(&self.root)?;
        if self.root.canonicalize()?.starts_with(&project) {
            return Err(BackupError::TooBroad);
        }
        let now = now_ms();
        self.prune(now);

        let listing = scan(&project)?;
        let name = format!("{now:015}-{}", uuid::Uuid::new_v4());
        let partial = self.root.join(format!("{name}.partial"));
        let made = (|| {
            let files = partial.join("files");
            fs::create_dir_all(&files)?;
            let mut listing = listing;
            let mut gone = Vec::new();
            for (rel, entry) in &listing.entries {
                if !matches!(entry, Entry::File(_)) {
                    continue;
                }
                let to = files.join(rel);
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent)?;
                }
                match fs::copy(project.join(rel), &to) {
                    Ok(_) => {}
                    // Temporary files come and go while we look.
                    Err(e) if e.kind() == ErrorKind::NotFound => gone.push(rel.clone()),
                    Err(e) => return Err(e.into()),
                }
            }
            for rel in gone {
                listing.entries.remove(&rel);
            }
            fs::write(partial.join("listing.json"), serde_json::to_vec(&listing)?)?;
            write_meta(
                &partial,
                &Meta {
                    session_id: session_id.to_string(),
                    project: project.clone(),
                    created_ms: now,
                    finished_ms: None,
                    restored_ms: None,
                    changes: Vec::new(),
                },
            )?;
            fs::rename(&partial, self.root.join(&name))?;
            Ok(())
        })();
        if made.is_err() {
            let _ = fs::remove_dir_all(&partial);
        }
        made
    }

    /// Note what the task changed. A task that changed nothing needs no backup.
    pub fn finish(&self, session_id: &str) -> Result<()> {
        let Some((dir, mut meta)) = self.latest(session_id) else {
            return Ok(());
        };
        if meta.finished_ms.is_some() {
            return Ok(());
        }
        meta.changes = find_changes(&dir, &meta.project)?;
        if meta.changes.is_empty() {
            fs::remove_dir_all(&dir)?;
            return Ok(());
        }
        meta.finished_ms = Some(now_ms());
        write_meta(&dir, &meta)
    }

    pub fn info(&self, session_id: &str) -> Result<Option<TaskBackupInfo>> {
        let Some((dir, meta)) = self.latest(session_id) else {
            return Ok(None);
        };
        self.describe(&dir, &meta).map(Some)
    }

    fn describe(&self, dir: &Path, meta: &Meta) -> Result<TaskBackupInfo> {
        let finished = meta.finished_ms.is_some();
        let changes = if finished {
            meta.changes.clone()
        } else {
            find_changes(dir, &meta.project)?
        };
        let listing = read_listing(dir)?;
        let mut changed_since = Vec::new();
        if finished && meta.restored_ms.is_none() {
            for change in &changes {
                let now = state_in(&meta.project, &change.path)?;
                if now != change.after && now != state_before(dir, &listing, &change.path)? {
                    changed_since.push(change.path.clone());
                }
            }
        }
        Ok(TaskBackupInfo {
            files: changes
                .iter()
                .map(|c| ChangedFile {
                    path: c.path.clone(),
                    kind: c.kind,
                })
                .collect(),
            changed_since,
            uncertain: !finished || self.overlaps(dir, meta),
            restored: meta.restored_ms.is_some(),
            expires_at_ms: meta.created_ms + KEEP_MS,
        })
    }

    /// Put the task's files back. `accept_changes` means the person was told that
    /// newer edits will be replaced.
    pub fn restore(&self, session_id: &str, accept_changes: bool) -> Result<()> {
        let (dir, mut meta) = self.latest(session_id).ok_or(BackupError::NotFound)?;
        if !meta.project.is_dir() {
            return Err(BackupError::NoFolder);
        }
        let info = self.describe(&dir, &meta)?;
        if !accept_changes && (info.uncertain || !info.changed_since.is_empty()) {
            return Err(BackupError::ChangedSince);
        }
        let listing = read_listing(&dir)?;
        let replaced = dir.join(format!("replaced-{}", now_ms()));

        // Added files leave first: one may sit where an old file or folder belongs,
        // or differ from it only by letter case.
        let (added, old): (Vec<_>, Vec<_>) = info
            .files
            .iter()
            .partition(|file| file.kind == ChangeKind::Added);
        for file in added {
            let target = safe_target(&meta.project, &file.path)?;
            if state_of(&target)?.is_none() {
                continue;
            }
            keep_copy(&target, &replaced.join(&file.path))?;
            fs::remove_file(&target)?;
            remove_new_empty_dirs(&meta.project, &file.path, &listing.dirs);
        }
        for file in old {
            let target = safe_target(&meta.project, &file.path)?;
            let current = state_of(&target)?;
            if current == state_before(&dir, &listing, &file.path)? {
                continue;
            }
            if current.is_some() {
                keep_copy(&target, &replaced.join(&file.path))?;
            }
            put_back(&dir, &listing, &file.path, &target)?;
        }

        if meta.finished_ms.is_none() {
            meta.finished_ms = Some(now_ms());
            meta.changes = info
                .files
                .iter()
                .map(|file| Change {
                    path: file.path.clone(),
                    kind: file.kind,
                    after: None,
                })
                .collect();
        }
        meta.restored_ms = Some(now_ms());
        write_meta(&dir, &meta)
    }

    fn all(&self) -> Vec<(PathBuf, Meta)> {
        let Ok(rows) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut out: Vec<(PathBuf, Meta)> = rows
            .flatten()
            .map(|row| row.path())
            .filter(|path| path.extension().is_none())
            .filter_map(|path| {
                let meta = serde_json::from_slice(&fs::read(path.join("meta.json")).ok()?).ok()?;
                Some((path, meta))
            })
            .collect();
        out.sort_by(|a, b| b.0.cmp(&a.0));
        out
    }

    fn latest(&self, session_id: &str) -> Option<(PathBuf, Meta)> {
        self.all()
            .into_iter()
            .find(|(_, meta)| meta.session_id == session_id)
    }

    fn overlaps(&self, dir: &Path, meta: &Meta) -> bool {
        let end = meta.finished_ms.unwrap_or(u64::MAX);
        self.all().iter().any(|(other_dir, other)| {
            other_dir != dir
                && other.project == meta.project
                && other.created_ms < end
                && other.finished_ms.unwrap_or(u64::MAX) > meta.created_ms
        })
    }

    fn prune(&self, now: u64) {
        for (index, (dir, meta)) in self.all().into_iter().enumerate() {
            let expired = now.saturating_sub(meta.created_ms) > KEEP_MS;
            // Leave room for the one about to be made; never drop a running task's.
            let crowded = index + 1 >= KEEP_COUNT && meta.finished_ms.is_some();
            if expired || crowded {
                let _ = fs::remove_dir_all(dir);
            }
        }
        let Ok(rows) = fs::read_dir(&self.root) else {
            return;
        };
        for path in rows.flatten().map(|row| row.path()) {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let made = name.split('-').next().and_then(|ms| ms.parse::<u64>().ok());
            if name.ends_with(".partial")
                && made.is_some_and(|ms| now.saturating_sub(ms) > PARTIAL_MAX_AGE_MS)
            {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn write_meta(dir: &Path, meta: &Meta) -> Result<()> {
    let temp = dir.join("meta.json.tmp");
    fs::write(&temp, serde_json::to_vec(meta)?)?;
    fs::rename(temp, dir.join("meta.json"))?;
    Ok(())
}

fn read_listing(dir: &Path) -> Result<Listing> {
    Ok(serde_json::from_slice(&fs::read(
        dir.join("listing.json"),
    )?)?)
}

fn stamp(meta: &fs::Metadata) -> Stamp {
    #[cfg(unix)]
    let changed_ns = {
        use std::os::unix::fs::MetadataExt;
        i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec())
    };
    #[cfg(not(unix))]
    let changed_ns = 0;
    Stamp {
        size: meta.len(),
        modified_ns: meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        changed_ns,
    }
}

/// `target` is a common folder name; only build output next to its manifest is skipped.
fn skip_dir(parent: &Path, name: &str) -> bool {
    SKIP_DIRS.contains(&name)
        || (name == "target"
            && (parent.join("Cargo.toml").is_file() || parent.join("pom.xml").is_file()))
}

fn scan(project: &Path) -> Result<Listing> {
    let mut listing = Listing::default();
    let mut bytes = 0u64;
    let mut stack = vec![(project.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let rows = match fs::read_dir(&dir) {
            Ok(rows) => rows,
            Err(e) if e.kind() == ErrorKind::NotFound && !prefix.is_empty() => continue,
            Err(e) => return Err(e.into()),
        };
        for row in rows {
            let row = row?;
            // A name we cannot write down is a file we could not put back.
            let name = row
                .file_name()
                .into_string()
                .map_err(|_| BackupError::Failed)?;
            let path = row.path();
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if meta.file_type().is_symlink() {
                if !SKIP_DIRS.contains(&name.as_str()) {
                    listing
                        .entries
                        .insert(rel, Entry::Link(fs::read_link(&path)?));
                }
            } else if meta.is_dir() {
                if !skip_dir(&dir, &name) {
                    listing.dirs.insert(rel.clone());
                    stack.push((path, rel));
                }
            } else if meta.is_file() && !SKIP_FILES.contains(&name.as_str()) {
                bytes += meta.len();
                listing.entries.insert(rel, Entry::File(stamp(&meta)));
            }
            if bytes > MAX_BYTES || listing.entries.len() > MAX_FILES {
                return Err(BackupError::TooLarge);
            }
        }
    }
    Ok(listing)
}

fn hash_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn link_state(target: &Path) -> String {
    format!("link:{}", target.to_string_lossy())
}

/// What is at this path now. A folder or nothing counts as "no file".
fn state_of(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Ok(Some(link_state(&fs::read_link(path)?))),
        Ok(meta) if meta.is_file() => hash_file(path).map(Some),
        Ok(_) => Ok(None),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Same, for a project path. A file seen through a linked folder lives elsewhere.
fn state_in(project: &Path, rel: &str) -> Result<Option<String>> {
    if behind_link(project, rel) {
        return Ok(None);
    }
    state_of(&project.join(rel))
}

fn behind_link(project: &Path, rel: &str) -> bool {
    Path::new(rel)
        .ancestors()
        .skip(1)
        .filter(|dir| !dir.as_os_str().is_empty())
        .any(|dir| {
            fs::symlink_metadata(project.join(dir)).is_ok_and(|m| m.file_type().is_symlink())
        })
}

fn state_before(dir: &Path, listing: &Listing, rel: &str) -> Result<Option<String>> {
    match listing.entries.get(rel) {
        None => Ok(None),
        Some(Entry::Link(target)) => Ok(Some(link_state(target))),
        Some(Entry::File(_)) => hash_file(&dir.join("files").join(rel)).map(Some),
    }
}

fn find_changes(dir: &Path, project: &Path) -> Result<Vec<Change>> {
    let before = read_listing(dir)?;
    let after = scan(project)?;
    let mut changes = Vec::new();
    for (rel, entry) in &before.entries {
        match (entry, after.entries.get(rel)) {
            (_, None) => {
                // A folder that is skipped now may still hold the file.
                if state_in(project, rel)?.is_none() {
                    changes.push(Change {
                        path: rel.clone(),
                        kind: ChangeKind::Deleted,
                        after: None,
                    });
                }
            }
            (Entry::File(old), Some(Entry::File(new))) if old == new => {}
            (_, Some(_)) => {
                let now = state_in(project, rel)?;
                if now != state_before(dir, &before, rel)? {
                    changes.push(Change {
                        path: rel.clone(),
                        kind: ChangeKind::Edited,
                        after: now,
                    });
                }
            }
        }
    }
    for rel in after.entries.keys() {
        if !before.entries.contains_key(rel) {
            changes.push(Change {
                path: rel.clone(),
                kind: ChangeKind::Added,
                after: state_in(project, rel)?,
            });
        }
    }
    Ok(changes)
}

/// Never write through a folder that turned into a link to somewhere else.
fn safe_target(project: &Path, rel: &str) -> Result<PathBuf> {
    let normal = Path::new(rel)
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if !normal || behind_link(project, rel) {
        return Err(BackupError::Failed);
    }
    Ok(project.join(rel))
}

fn keep_copy(from: &Path, to: &Path) -> Result<()> {
    if fs::symlink_metadata(from)?.file_type().is_symlink() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(from, to)?;
    Ok(())
}

fn put_back(dir: &Path, listing: &Listing, rel: &str, target: &Path) -> Result<()> {
    let parent = target.parent().ok_or(BackupError::Failed)?;
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".agent-doctor-restore-{}", uuid::Uuid::new_v4()));
    match listing.entries.get(rel).ok_or(BackupError::Failed)? {
        Entry::Link(link) => make_link(link, &temp)?,
        Entry::File(_) => {
            fs::copy(dir.join("files").join(rel), &temp)?;
        }
    }
    fs::rename(&temp, target).map_err(|e| {
        let _ = fs::remove_file(&temp);
        e.into()
    })
}

#[cfg(unix)]
fn make_link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(windows)]
fn make_link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, at)
}

fn remove_new_empty_dirs(project: &Path, rel: &str, before: &BTreeSet<String>) {
    let mut folder = Path::new(rel).parent();
    while let Some(dir) = folder.filter(|dir| !dir.as_os_str().is_empty()) {
        if before.contains(&dir.to_string_lossy().replace('\\', "/"))
            || fs::remove_dir(project.join(dir)).is_err()
        {
            return;
        }
        folder = dir.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Place {
        _temp: tempfile::TempDir,
        project: PathBuf,
        backups: TaskBackups,
    }

    fn place() -> Place {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        fs::create_dir_all(project.join("docs")).unwrap();
        fs::write(project.join("a.txt"), "one").unwrap();
        fs::write(project.join("docs/b.txt"), "two").unwrap();
        fs::write(project.join("mine.txt"), "mine").unwrap();
        let backups = TaskBackups::at(temp.path().join("backups"));
        Place {
            _temp: temp,
            project,
            backups,
        }
    }

    fn read(p: &Place, rel: &str) -> String {
        fs::read_to_string(p.project.join(rel)).unwrap()
    }

    #[test]
    fn edits_deletes_and_new_files_go_back() {
        let p = place();
        p.backups.create(&p.project, "s").unwrap();
        fs::write(p.project.join("a.txt"), "ONE").unwrap();
        fs::remove_dir_all(p.project.join("docs")).unwrap();
        fs::create_dir_all(p.project.join("new/deep")).unwrap();
        fs::write(p.project.join("new/deep/c.txt"), "three").unwrap();
        p.backups.finish("s").unwrap();

        let info = p.backups.info("s").unwrap().unwrap();
        assert_eq!(info.files.len(), 3);
        assert!(!info.uncertain && info.changed_since.is_empty() && !info.restored);

        p.backups.restore("s", false).unwrap();
        assert_eq!(read(&p, "a.txt"), "one");
        assert_eq!(read(&p, "docs/b.txt"), "two");
        assert!(!p.project.join("new").exists());
        assert!(p.backups.info("s").unwrap().unwrap().restored);
    }

    #[test]
    fn later_work_on_other_files_survives() {
        let p = place();
        p.backups.create(&p.project, "s").unwrap();
        fs::write(p.project.join("a.txt"), "ONE").unwrap();
        p.backups.finish("s").unwrap();
        fs::write(p.project.join("mine.txt"), "newer").unwrap();
        fs::write(p.project.join("later.txt"), "later").unwrap();

        p.backups.restore("s", false).unwrap();
        assert_eq!(read(&p, "a.txt"), "one");
        assert_eq!(read(&p, "mine.txt"), "newer");
        assert_eq!(read(&p, "later.txt"), "later");
    }

    #[test]
    fn newer_edits_to_the_same_file_need_a_yes_and_are_kept_aside() {
        let p = place();
        p.backups.create(&p.project, "s").unwrap();
        fs::write(p.project.join("a.txt"), "ONE").unwrap();
        p.backups.finish("s").unwrap();
        fs::write(p.project.join("a.txt"), "by hand").unwrap();

        assert_eq!(
            p.backups.info("s").unwrap().unwrap().changed_since,
            ["a.txt"]
        );
        assert_eq!(
            p.backups.restore("s", false),
            Err(BackupError::ChangedSince)
        );
        assert_eq!(read(&p, "a.txt"), "by hand");

        p.backups.restore("s", true).unwrap();
        assert_eq!(read(&p, "a.txt"), "one");
        let (dir, _) = p.backups.latest("s").unwrap();
        let aside = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .find(|row| row.file_name().to_string_lossy().starts_with("replaced-"))
            .unwrap();
        assert_eq!(
            fs::read_to_string(aside.path().join("a.txt")).unwrap(),
            "by hand"
        );
    }

    #[test]
    fn a_task_that_changed_nothing_leaves_no_backup() {
        let p = place();
        p.backups.create(&p.project, "s").unwrap();
        fs::write(p.project.join("a.txt"), "one").unwrap();
        p.backups.finish("s").unwrap();
        assert!(p.backups.info("s").unwrap().is_none());
        assert_eq!(p.backups.restore("s", true), Err(BackupError::NotFound));
    }

    #[test]
    fn a_task_cut_short_can_still_go_back_after_a_yes() {
        let p = place();
        p.backups.create(&p.project, "s").unwrap();
        fs::write(p.project.join("a.txt"), "half").unwrap();
        assert!(p.backups.info("s").unwrap().unwrap().uncertain);
        assert_eq!(
            p.backups.restore("s", false),
            Err(BackupError::ChangedSince)
        );
        p.backups.restore("s", true).unwrap();
        assert_eq!(read(&p, "a.txt"), "one");
    }

    #[test]
    fn two_tasks_at_once_are_flagged() {
        let p = place();
        p.backups.create(&p.project, "s1").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        p.backups.create(&p.project, "s2").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        fs::write(p.project.join("a.txt"), "ONE").unwrap();
        p.backups.finish("s1").unwrap();
        p.backups.finish("s2").unwrap();
        assert!(p.backups.info("s1").unwrap().unwrap().uncertain);
    }

    #[test]
    fn a_file_swapped_for_a_folder_goes_back() {
        let p = place();
        p.backups.create(&p.project, "s").unwrap();
        fs::remove_file(p.project.join("a.txt")).unwrap();
        fs::create_dir(p.project.join("a.txt")).unwrap();
        fs::write(p.project.join("a.txt/x"), "x").unwrap();
        fs::remove_dir_all(p.project.join("docs")).unwrap();
        fs::write(p.project.join("docs"), "flat").unwrap();
        p.backups.finish("s").unwrap();
        p.backups.restore("s", false).unwrap();
        assert_eq!(read(&p, "a.txt"), "one");
        assert_eq!(read(&p, "docs/b.txt"), "two");
    }

    #[test]
    fn downloads_are_left_out_and_wide_folders_are_refused() {
        let p = place();
        fs::create_dir_all(p.project.join("node_modules/x")).unwrap();
        fs::write(p.project.join("node_modules/x/i.js"), "1").unwrap();
        p.backups.create(&p.project, "s").unwrap();
        let (dir, _) = p.backups.latest("s").unwrap();
        assert!(!dir.join("files/node_modules").exists());

        let wide = p.project.parent().unwrap();
        assert_eq!(p.backups.create(wide, "w"), Err(BackupError::TooBroad));
        assert_eq!(
            p.backups.create(&p.project.join("nope"), "n"),
            Err(BackupError::NoFolder)
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_go_back_and_are_never_written_through() {
        let p = place();
        let outside = p.project.parent().unwrap().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("b.txt"), "outside").unwrap();
        std::os::unix::fs::symlink("a.txt", p.project.join("link")).unwrap();
        p.backups.create(&p.project, "s").unwrap();
        fs::remove_file(p.project.join("link")).unwrap();
        fs::remove_dir_all(p.project.join("docs")).unwrap();
        std::os::unix::fs::symlink(&outside, p.project.join("docs")).unwrap();
        p.backups.finish("s").unwrap();
        p.backups.restore("s", true).unwrap();
        assert_eq!(
            fs::read_link(p.project.join("link")).unwrap(),
            Path::new("a.txt")
        );
        assert_eq!(read(&p, "docs/b.txt"), "two");
        assert_eq!(
            fs::read_to_string(outside.join("b.txt")).unwrap(),
            "outside"
        );
    }

    #[test]
    fn old_backups_make_room() {
        let p = place();
        for n in 0..(KEEP_COUNT + 3) {
            let id = format!("s{n}");
            p.backups.create(&p.project, &id).unwrap();
            fs::write(p.project.join("a.txt"), format!("v{n}")).unwrap();
            p.backups.finish(&id).unwrap();
        }
        assert!(p.backups.all().len() <= KEEP_COUNT);
        assert!(p.backups.info("s0").unwrap().is_none());
    }
}
