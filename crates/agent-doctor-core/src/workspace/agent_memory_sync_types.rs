use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::DeepSeekHarnessAdapter;

use super::super::super::WorkspaceEntry;
use super::super::claude_auto_memory_dir;
use super::parse::MemoryDiffLine;

const MAX_FILES_PER_RUNTIME: usize = 32;
const MAX_FILE_BYTES: usize = 128_000;

pub(crate) const SUPPORTED_RUNTIMES: [(&str, &str); 5] = [
    ("claude-code", "Claude Code"),
    ("codex", "Codex"),
    ("hermes", "Hermes"),
    ("openclaw", "OpenClaw"),
    ("deepseek-harness", "DeepSeek Harness"),
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRuntimeTarget {
    pub runtime: String,
    pub label: String,
    pub target_path: String,
    pub file_exists: bool,
    pub entry_count: usize,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryOccurrence {
    pub runtime: String,
    pub runtime_label: String,
    pub source_label: String,
    pub source_path: String,
    pub heading: String,
    pub raw_text: String,
    pub normalized_body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MemoryEntryStatus {
    Shared,
    Unique,
    Diverged,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCompareEntry {
    pub id: String,
    pub heading: String,
    pub status: MemoryEntryStatus,
    pub present_in: Vec<String>,
    pub missing_in: Vec<String>,
    pub occurrences: Vec<MemoryOccurrence>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCompareSummary {
    pub total: usize,
    pub shared: usize,
    pub unique: usize,
    pub diverged: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMemoryCompareReport {
    pub workspace_name: Option<String>,
    pub workspace_path: Option<String>,
    pub runtimes: Vec<MemoryRuntimeTarget>,
    pub entries: Vec<MemoryCompareEntry>,
    pub summary: MemoryCompareSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySyncItem {
    pub entry_id: String,
    pub source_runtime: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMemorySyncRequest {
    pub workspace_name: Option<String>,
    pub items: Vec<MemorySyncItem>,
    pub target_runtimes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MemorySyncTargetAction {
    Create,
    Update,
    AlreadySynced,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySyncTargetPreview {
    pub runtime: String,
    pub label: String,
    pub target_path: String,
    pub action: MemorySyncTargetAction,
    pub applied_entry_ids: Vec<String>,
    pub skipped_entry_ids: Vec<String>,
    pub diff_lines: Vec<MemoryDiffLine>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMemorySyncPreview {
    pub targets: Vec<MemorySyncTargetPreview>,
    pub has_changes: bool,
    pub backup_root_hint: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySyncAppliedTarget {
    pub runtime: String,
    pub label: String,
    pub target_path: String,
    pub action: MemorySyncTargetAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
    pub applied_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMemorySyncResult {
    pub targets: Vec<MemorySyncAppliedTarget>,
}

#[derive(Debug, Clone)]
pub(crate) struct RuntimeMemorySpec {
    pub runtime: &'static str,
    pub label: &'static str,
    pub target_path: Option<PathBuf>,
    pub source_files: Vec<(String, PathBuf)>,
    pub unavailable_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct HomeRoots {
    pub claude_memory_dir: Option<PathBuf>,
    pub hermes_profiles_dir: PathBuf,
    pub dsh_home: PathBuf,
}

pub(crate) fn default_home_roots() -> HomeRoots {
    HomeRoots {
        claude_memory_dir: None,
        hermes_profiles_dir: crate::adapters::util::home_join(".hermes/profiles"),
        dsh_home: DeepSeekHarnessAdapter::home(),
    }
}

pub(crate) fn build_runtime_specs(
    entry: &WorkspaceEntry,
    roots: &HomeRoots,
) -> Vec<RuntimeMemorySpec> {
    let mut specs = Vec::with_capacity(SUPPORTED_RUNTIMES.len());
    for (runtime, label) in SUPPORTED_RUNTIMES {
        match runtime {
            "claude-code" => {
                let mem_dir = roots
                    .claude_memory_dir
                    .clone()
                    .unwrap_or_else(|| claude_auto_memory_dir(&entry.path));
                let target = mem_dir.join("MEMORY.md");
                let mut files = Vec::new();
                push_if_file(&mut files, "CLAUDE.md", entry.path.join("CLAUDE.md"));
                push_if_file(
                    &mut files,
                    "CLAUDE.local.md",
                    entry.path.join("CLAUDE.local.md"),
                );
                collect_md_tree(&mem_dir, "Claude memory", &mut files);
                specs.push(RuntimeMemorySpec {
                    runtime,
                    label,
                    target_path: Some(target),
                    source_files: files,
                    unavailable_reason: None,
                });
            }
            "codex" => {
                let mem_dir = entry.codex_home.join("memories");
                let target = mem_dir.join("MEMORY.md");
                let mut files = Vec::new();
                collect_md_tree(&mem_dir, "Codex memories", &mut files);
                specs.push(RuntimeMemorySpec {
                    runtime,
                    label,
                    target_path: Some(target),
                    source_files: files,
                    unavailable_reason: None,
                });
            }
            "hermes" => {
                let profile = entry.hermes_profile.trim();
                if profile.is_empty() {
                    specs.push(RuntimeMemorySpec {
                        runtime,
                        label,
                        target_path: None,
                        source_files: Vec::new(),
                        unavailable_reason: Some("未配置 Hermes profile".into()),
                    });
                } else {
                    let home = roots.hermes_profiles_dir.join(profile);
                    let target = home.join("MEMORY.md");
                    let mut files = Vec::new();
                    push_if_file(&mut files, "MEMORY.md", home.join("MEMORY.md"));
                    push_if_file(&mut files, "SOUL.md", home.join("SOUL.md"));
                    push_if_file(&mut files, "USER.md", home.join("USER.md"));
                    push_if_file(&mut files, "IDENTITY.md", home.join("IDENTITY.md"));
                    collect_md_tree(&home.join("memories"), "Hermes memories", &mut files);
                    specs.push(RuntimeMemorySpec {
                        runtime,
                        label,
                        target_path: Some(target),
                        source_files: files,
                        unavailable_reason: None,
                    });
                }
            }
            "openclaw" => {
                let target = entry.openclaw_workspace.join("MEMORY.md");
                let mut files = Vec::new();
                push_if_file(
                    &mut files,
                    "MEMORY.md",
                    entry.openclaw_workspace.join("MEMORY.md"),
                );
                push_if_file(
                    &mut files,
                    "USER.md",
                    entry.openclaw_workspace.join("USER.md"),
                );
                push_if_file(
                    &mut files,
                    "AGENTS.md",
                    entry.openclaw_workspace.join("AGENTS.md"),
                );
                collect_md_tree(
                    &entry.openclaw_workspace.join("memory"),
                    "OpenClaw memory",
                    &mut files,
                );
                specs.push(RuntimeMemorySpec {
                    runtime,
                    label,
                    target_path: Some(target),
                    source_files: files,
                    unavailable_reason: None,
                });
            }
            "deepseek-harness" => {
                let target = roots.dsh_home.join("MEMORY.md");
                let mut files = Vec::new();
                push_if_file(&mut files, "DSH MEMORY.md", target.clone());
                push_if_file(&mut files, "CLAUDE.md", entry.path.join("CLAUDE.md"));
                push_if_file(&mut files, "AGENTS.md", entry.path.join("AGENTS.md"));
                collect_md_tree(&roots.dsh_home.join("memories"), "DSH memories", &mut files);
                specs.push(RuntimeMemorySpec {
                    runtime,
                    label,
                    target_path: Some(target),
                    source_files: files,
                    unavailable_reason: None,
                });
            }
            _ => {}
        }
    }
    specs
}

fn push_if_file(out: &mut Vec<(String, PathBuf)>, label: &str, path: PathBuf) {
    if out.len() < MAX_FILES_PER_RUNTIME && path.is_file() {
        out.push((label.to_string(), path));
    }
}

fn collect_md_tree(dir: &Path, group: &str, out: &mut Vec<(String, PathBuf)>) {
    if !dir.is_dir() || out.len() >= MAX_FILES_PER_RUNTIME {
        return;
    }
    let mut stack = vec![dir.to_path_buf()];
    let mut found = Vec::new();
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    for path in found {
        if out.len() >= MAX_FILES_PER_RUNTIME {
            break;
        }
        let label = path
            .strip_prefix(dir)
            .ok()
            .and_then(|r| r.to_str())
            .map(|r| format!("{group}/{r}"))
            .unwrap_or_else(|| group.to_string());
        out.push((label, path));
    }
}

pub(crate) fn read_markdown_file(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes.len() > MAX_FILE_BYTES || bytes.contains(&0) {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    Some(text)
}
