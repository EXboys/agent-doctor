use std::fs;
use std::path::Path;

use tempfile::tempdir;

use super::parse::{
    merge_section_into_markdown, parse_markdown_sections, validate_canonical_memory_path,
    MergeOutcome,
};
use super::{
    apply_with_specs, build_runtime_specs, compare_with_specs, preview_with_specs,
    AgentMemorySyncRequest, HomeRoots, MemoryEntryStatus, MemorySyncItem, MemorySyncTargetAction,
};
use crate::workspace::WorkspaceEntry;

fn fixture_workspace(root: &Path) -> (WorkspaceEntry, HomeRoots) {
    let project = root.join("project");
    let codex_home = root.join("codex");
    let openclaw_ws = root.join("openclaw");
    let claude_mem = root.join("claude-mem");
    let hermes_profiles = root.join("hermes-profiles");
    let dsh_home = root.join("dsh");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&codex_home).unwrap();
    fs::create_dir_all(&openclaw_ws).unwrap();
    fs::create_dir_all(&claude_mem).unwrap();
    fs::create_dir_all(hermes_profiles.join("work")).unwrap();
    fs::create_dir_all(&dsh_home).unwrap();

    let entry = WorkspaceEntry {
        path: project,
        hermes_profile: "work".into(),
        codex_home,
        openclaw_agent_id: "default".into(),
        openclaw_workspace: openclaw_ws,
        title: "Demo".into(),
    };
    let roots = HomeRoots {
        claude_memory_dir: Some(claude_mem),
        hermes_profiles_dir: hermes_profiles,
        dsh_home,
    };
    (entry, roots)
}

#[test]
fn parses_markdown_sections_and_ignores_code_fence_hashes() {
    let md = "# Project Memory\n\n## Code Style\nUse 2 spaces.\n```bash\n# not a heading\necho ok\n```\n\n## Testing\nAlways run cargo test.\n";
    let sections = parse_markdown_sections(md, "MEMORY.md");
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].heading, "Code Style");
    assert!(sections[0].raw_text.contains("# not a heading"));
    assert_eq!(sections[1].heading, "Testing");
}

#[test]
fn classifies_shared_unique_and_diverged_entries() {
    let tmp = tempdir().unwrap();
    let (entry, roots) = fixture_workspace(tmp.path());

    fs::write(
        roots.claude_memory_dir.as_ref().unwrap().join("MEMORY.md"),
        "## Build\nRun cargo test.\n\n## Style\nPrefer Rust 2021.\n\n## Claude Only\nUse concise diffs.\n",
    )
    .unwrap();
    fs::create_dir_all(entry.codex_home.join("memories")).unwrap();
    fs::write(
        entry.codex_home.join("memories").join("MEMORY.md"),
        "## Build\r\nRun cargo test.\r\n\r\n## Style\r\nPrefer strict clippy.\r\n",
    )
    .unwrap();

    let specs = build_runtime_specs(&entry, &roots);
    let report = compare_with_specs(Some("demo".into()), Some(&entry.path), &specs);

    assert_eq!(report.summary.shared, 1);
    assert_eq!(report.summary.diverged, 1);
    assert_eq!(report.summary.unique, 1);

    let build = report
        .entries
        .iter()
        .find(|e| e.heading == "Build")
        .unwrap();
    assert_eq!(build.status, MemoryEntryStatus::Shared);
    assert_eq!(build.present_in, vec!["claude-code", "codex"]);

    let style = report
        .entries
        .iter()
        .find(|e| e.heading == "Style")
        .unwrap();
    assert_eq!(style.status, MemoryEntryStatus::Diverged);

    let unique = report
        .entries
        .iter()
        .find(|e| e.heading == "Claude Only")
        .unwrap();
    assert_eq!(unique.status, MemoryEntryStatus::Unique);
    assert!(unique.missing_in.contains(&"codex".to_string()));
}

#[test]
fn sync_preserves_crlf_creates_backup_and_is_idempotent() {
    let tmp = tempdir().unwrap();
    let (entry, roots) = fixture_workspace(tmp.path());
    let backup_root = tmp.path().join("backups");

    fs::write(
        roots.claude_memory_dir.as_ref().unwrap().join("MEMORY.md"),
        "## Conventions\nKeep files under 500 lines.\n\n## Deployment\nNever push without approval.\n",
    )
    .unwrap();
    fs::create_dir_all(entry.codex_home.join("memories")).unwrap();
    let codex_target = entry.codex_home.join("memories").join("MEMORY.md");
    fs::write(
        &codex_target,
        "## Conventions\r\nOld rule.\r\n\r\n## Local Note\r\nKeep untouched.\r\n",
    )
    .unwrap();

    let specs = build_runtime_specs(&entry, &roots);
    let report = compare_with_specs(Some("demo".into()), Some(&entry.path), &specs);
    let conv = report
        .entries
        .iter()
        .find(|e| e.heading == "Conventions")
        .unwrap();
    let deploy = report
        .entries
        .iter()
        .find(|e| e.heading == "Deployment")
        .unwrap();

    let req = AgentMemorySyncRequest {
        workspace_name: Some("demo".into()),
        items: vec![
            MemorySyncItem {
                entry_id: conv.id.clone(),
                source_runtime: "claude-code".into(),
            },
            MemorySyncItem {
                entry_id: deploy.id.clone(),
                source_runtime: "claude-code".into(),
            },
        ],
        target_runtimes: vec!["codex".into(), "deepseek-harness".into()],
    };

    let preview = preview_with_specs(&req, &specs, &backup_root.display().to_string()).unwrap();
    assert!(preview.has_changes);
    assert_eq!(preview.targets[0].action, MemorySyncTargetAction::Update);
    assert_eq!(preview.targets[1].action, MemorySyncTargetAction::Create);
    assert!(!preview.targets[0].diff_lines.is_empty());

    let applied = apply_with_specs(&req, &specs, &backup_root).unwrap();
    assert_eq!(applied.targets[0].applied_count, 2);
    let backup = applied.targets[0]
        .backup_path
        .as_ref()
        .expect("existing file must be backed up before overwrite");
    assert!(Path::new(backup).is_file());
    assert!(fs::read_to_string(backup).unwrap().contains("Old rule."));
    assert!(applied.targets[1].backup_path.is_none());

    // Target preserved CRLF, updated Conventions, preserved Local Note, and appended Deployment.
    let updated_codex = fs::read_to_string(&codex_target).unwrap();
    assert!(updated_codex.contains("\r\n"));
    assert!(!updated_codex.starts_with('\u{feff}'));
    assert!(updated_codex.contains("Keep files under 500 lines."));
    assert!(updated_codex.contains("Keep untouched."));
    assert!(updated_codex.contains("Never push without approval."));

    // Re-running the same sync is a no-op (idempotent).
    let specs_after = build_runtime_specs(&entry, &roots);
    let second_preview =
        preview_with_specs(&req, &specs_after, &backup_root.display().to_string()).unwrap();
    assert!(!second_preview.has_changes);
    assert_eq!(
        second_preview.targets[0].action,
        MemorySyncTargetAction::AlreadySynced
    );
    assert_eq!(
        second_preview.targets[1].action,
        MemorySyncTargetAction::AlreadySynced
    );
}

#[test]
fn merge_replaces_only_matching_section() {
    let target = "## A\nfirst\n\n## B\nsecond\n";
    let (merged, outcome) =
        merge_section_into_markdown(target, "h:a", "## A\nupdated", "## A\nupdated");
    assert_eq!(outcome, MergeOutcome::Updated);
    assert!(merged.contains("## A\nupdated"));
    assert!(merged.contains("## B\nsecond"));
}

#[test]
fn rejects_path_traversal_and_non_canonical_paths() {
    // `/tmp/...` is absolute on Unix and relative on Windows, where an
    // absolute path needs a drive prefix. Build both sides from one root.
    let root = std::env::temp_dir().join("agent-doctor-memory-path");
    let expected = root.join("codex").join("memories").join("MEMORY.md");
    let traversal = root
        .join("codex")
        .join("memories")
        .join("..")
        .join("..")
        .join("etc")
        .join("passwd");
    let wrong = root.join("other").join("MEMORY.md");
    let relative = Path::new("memories/MEMORY.md");

    assert!(expected.is_absolute());
    assert!(validate_canonical_memory_path(&traversal, &expected).is_err());
    assert!(validate_canonical_memory_path(&wrong, &expected).is_err());
    assert!(validate_canonical_memory_path(relative, &expected).is_err());
    assert!(validate_canonical_memory_path(&expected, &expected).is_ok());
}
