use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::WorkspaceEntry;
use crate::adapters::util::home_join;

const SKILLS_SNAPSHOT: &str = "snapshots/skills";

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SnapshotReport {
    pub mcp_saved: bool,
    pub mcp_applied: bool,
    pub skills_saved: bool,
    pub skills_applied: bool,
    /// Directory junctions and symlinks skipped while copying skills.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_links: Vec<String>,
}

pub fn snapshot_dir(data_root: &Path) -> PathBuf {
    data_root.join("snapshots")
}

pub fn save_workspace_snapshot(entry: &WorkspaceEntry, data_root: &Path) -> Result<SnapshotReport> {
    let mut report = SnapshotReport::default();
    let dir = snapshot_dir(data_root);
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;

    report.mcp_saved = save_mcp_snapshot(&entry.path, &dir.join("mcp.json"))?;
    report.skills_saved = save_skills_snapshot(
        &entry.path,
        &dir.join(SKILLS_SNAPSHOT),
        &mut report.skipped_links,
    )?;
    if save_hermes_skills_snapshot(entry, &dir.join("hermes-skills"), &mut report.skipped_links)? {
        report.skills_saved = true;
    }

    Ok(report)
}

pub fn apply_workspace_snapshot(
    entry: &WorkspaceEntry,
    data_root: &Path,
) -> Result<SnapshotReport> {
    let mut report = SnapshotReport::default();
    let dir = snapshot_dir(data_root);

    let mcp_snapshot = dir.join("mcp.json");
    if mcp_snapshot.exists() {
        report.mcp_applied = apply_mcp_snapshot(&entry.path, &mcp_snapshot)?;
    }

    let skills_snapshot = dir.join(SKILLS_SNAPSHOT);
    if skills_snapshot.is_dir() {
        report.skills_applied =
            apply_skills_snapshot(&entry.path, &skills_snapshot, &mut report.skipped_links)?;
    }

    Ok(report)
}

fn save_mcp_snapshot(project_path: &Path, target: &Path) -> Result<bool> {
    let project_mcp = project_path.join(".mcp.json");
    if project_mcp.exists() {
        fs::copy(&project_mcp, target)
            .with_context(|| format!("copy {} to {}", project_mcp.display(), target.display()))?;
        return Ok(true);
    }

    if !target.exists() {
        fs::write(target, "{\n  \"mcpServers\": {}\n}\n")
            .with_context(|| format!("write {}", target.display()))?;
    }
    Ok(false)
}

fn apply_mcp_snapshot(project_path: &Path, snapshot: &Path) -> Result<bool> {
    let project_mcp = project_path.join(".mcp.json");
    if project_mcp.exists() {
        return Ok(false);
    }
    fs::copy(snapshot, &project_mcp).with_context(|| {
        format!(
            "restore {} from {}",
            project_mcp.display(),
            snapshot.display()
        )
    })?;
    Ok(true)
}

fn save_skills_snapshot(
    project_path: &Path,
    target_dir: &Path,
    skipped: &mut Vec<String>,
) -> Result<bool> {
    let project_skills = project_path.join(".claude/skills");
    if skip_if_link(&project_skills, skipped)? {
        return Ok(false);
    }
    if !project_skills.is_dir() {
        return Ok(false);
    }

    if target_dir.exists() {
        fs::remove_dir_all(target_dir).ok();
    }
    copy_dir_recursive(&project_skills, target_dir, skipped)?;
    Ok(true)
}

fn apply_skills_snapshot(
    project_path: &Path,
    snapshot_dir: &Path,
    skipped: &mut Vec<String>,
) -> Result<bool> {
    let project_skills = project_path.join(".claude/skills");
    if project_skills.exists() || skip_if_link(&project_skills, skipped)? {
        return Ok(false);
    }
    if skip_if_link(snapshot_dir, skipped)? {
        return Ok(false);
    }
    fs::create_dir_all(project_skills.parent().unwrap())?;
    copy_dir_recursive(snapshot_dir, &project_skills, skipped)?;
    Ok(true)
}

fn save_hermes_skills_snapshot(
    entry: &WorkspaceEntry,
    target_dir: &Path,
    skipped: &mut Vec<String>,
) -> Result<bool> {
    let profile_skills = home_join(".hermes/profiles")
        .join(&entry.hermes_profile)
        .join("skills");
    if skip_if_link(&profile_skills, skipped)? {
        return Ok(false);
    }
    if !profile_skills.is_dir() {
        return Ok(false);
    }
    if target_dir.exists() {
        fs::remove_dir_all(target_dir).ok();
    }
    copy_dir_recursive(&profile_skills, target_dir, skipped)?;
    Ok(true)
}

/// Junctions and symlinks stay out of the snapshot. Following them can copy
/// another tree, fail `fs::copy`, or walk a loop.
fn copy_dir_recursive(from: &Path, to: &Path, skipped: &mut Vec<String>) -> Result<()> {
    if skip_if_link(from, skipped)? {
        return Ok(());
    }
    fs::create_dir_all(to).with_context(|| format!("create {}", to.display()))?;
    for entry in fs::read_dir(from).with_context(|| format!("read {}", from.display()))? {
        let entry = entry?;
        let path = entry.path();
        let dest = to.join(entry.file_name());
        if skip_if_link(&path, skipped)? {
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_dir_recursive(&path, &dest, skipped)?;
        } else if file_type.is_file() {
            fs::copy(&path, &dest)
                .with_context(|| format!("copy {} to {}", path.display(), dest.display()))?;
        }
    }
    Ok(())
}

fn skip_if_link(path: &Path, skipped: &mut Vec<String>) -> Result<bool> {
    if !is_link_or_reparse(path)? {
        return Ok(false);
    }
    skipped.push(path.display().to_string());
    Ok(true)
}

fn is_link_or_reparse(path: &Path) -> Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(error).with_context(|| format!("stat {}", path.display()));
        }
    };
    if meta.file_type().is_symlink() {
        return Ok(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn mcp_snapshot_roundtrip() {
        let temp = env::temp_dir().join(format!("ad-snapshot-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();

        let project = temp.join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(
            project.join(".mcp.json"),
            r#"{"mcpServers":{"demo":{"command":"echo"}}}"#,
        )
        .unwrap();

        let data_root = temp.join("data");
        let entry = WorkspaceEntry {
            title: String::new(),
            path: project.clone(),
            hermes_profile: "demo".into(),
            codex_home: data_root.join("codex"),
            openclaw_agent_id: "demo".into(),
            openclaw_workspace: data_root.join("openclaw"),
        };

        let save = save_workspace_snapshot(&entry, &data_root).unwrap();
        assert!(save.mcp_saved);

        let other = temp.join("other-project");
        fs::create_dir_all(&other).unwrap();
        let mut entry2 = entry.clone();
        entry2.path = other.clone();

        let apply = apply_workspace_snapshot(&entry2, &data_root).unwrap();
        assert!(apply.mcp_applied);
        assert!(other.join(".mcp.json").exists());

        let _ = fs::remove_dir_all(&temp);
    }

    fn workspace_entry(project: PathBuf, data_root: &Path) -> WorkspaceEntry {
        WorkspaceEntry {
            title: String::new(),
            path: project,
            hermes_profile: "demo".into(),
            codex_home: data_root.join("codex"),
            openclaw_agent_id: "demo".into(),
            openclaw_workspace: data_root.join("openclaw"),
        }
    }

    fn make_dir_link(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            let junction = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .status()
                .map(|status| status.success())
                .unwrap_or(false);
            if !junction {
                std::os::windows::fs::symlink_dir(target, link).unwrap();
            }
        }
    }

    #[test]
    fn skills_snapshot_skips_directory_links() {
        let temp = env::temp_dir().join(format!("ad-snapshot-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).unwrap();

        let project = temp.join("project");
        let skills = project.join(".claude/skills");
        let real = skills.join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("SKILL.md"), "real skill").unwrap();

        let outside = temp.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "do not copy").unwrap();
        make_dir_link(&outside, &skills.join("linked"));
        make_dir_link(&skills, &skills.join("loop"));
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.join("secret.txt"), skills.join("file-link")).unwrap();

        let data_root = temp.join("data");
        let entry = workspace_entry(project.clone(), &data_root);
        let save = save_workspace_snapshot(&entry, &data_root).unwrap();
        assert!(save.skills_saved);
        assert!(
            save.skipped_links
                .iter()
                .any(|path| path.ends_with("linked")),
            "skipped {:?}",
            save.skipped_links
        );
        assert!(
            save.skipped_links.iter().any(|path| path.ends_with("loop")),
            "skipped {:?}",
            save.skipped_links
        );

        let snapshot_skills = snapshot_dir(&data_root).join(SKILLS_SNAPSHOT);
        assert_eq!(
            fs::read_to_string(snapshot_skills.join("real/SKILL.md")).unwrap(),
            "real skill"
        );
        assert!(!snapshot_skills.join("linked").exists());
        assert!(!snapshot_skills.join("loop").exists());
        assert!(!snapshot_skills.join("secret.txt").exists());
        #[cfg(unix)]
        {
            assert!(
                save.skipped_links
                    .iter()
                    .any(|path| path.ends_with("file-link")),
                "skipped {:?}",
                save.skipped_links
            );
            assert!(!snapshot_skills.join("file-link").exists());
        }

        fs::remove_dir_all(&skills).unwrap();
        let apply = apply_workspace_snapshot(&entry, &data_root).unwrap();
        assert!(apply.skills_applied);
        assert_eq!(
            fs::read_to_string(skills.join("real/SKILL.md")).unwrap(),
            "real skill"
        );
        assert!(!skills.join("linked").exists());

        let _ = fs::remove_dir_all(&temp);
    }
}
