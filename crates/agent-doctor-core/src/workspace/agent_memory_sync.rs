use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::load_workspaces;
use super::{is_boilerplate_memory, resolve_workspace_entry};
use crate::repair_types::backups_root;
use anyhow::{bail, Context, Result};

#[path = "agent_memory_sync_parse.rs"]
mod parse;

pub use parse::MemoryDiffLine;

#[path = "agent_memory_sync_types.rs"]
mod types;

#[cfg(test)]
use types::HomeRoots;
use types::{build_runtime_specs, default_home_roots, read_markdown_file, RuntimeMemorySpec};
pub use types::{
    AgentMemoryCompareReport, AgentMemorySyncPreview, AgentMemorySyncRequest,
    AgentMemorySyncResult, MemoryCompareEntry, MemoryCompareSummary, MemoryEntryStatus,
    MemoryOccurrence, MemoryRuntimeTarget, MemorySyncAppliedTarget, MemorySyncItem,
    MemorySyncTargetAction, MemorySyncTargetPreview,
};

pub fn compare_agent_memory(workspace_name: Option<&str>) -> Result<AgentMemoryCompareReport> {
    let doc = load_workspaces()?;
    let resolved_name = workspace_name
        .filter(|n| !n.trim().is_empty())
        .map(str::to_string)
        .or_else(|| doc.active.clone())
        .or_else(|| doc.workspaces.keys().next().cloned());
    let entry = resolve_workspace_entry(&doc, workspace_name);
    let Some(entry) = entry else {
        return Ok(AgentMemoryCompareReport {
            workspace_name: resolved_name,
            workspace_path: None,
            runtimes: Vec::new(),
            entries: Vec::new(),
            summary: MemoryCompareSummary {
                total: 0,
                shared: 0,
                unique: 0,
                diverged: 0,
            },
        });
    };
    let specs = build_runtime_specs(&entry, &default_home_roots());
    Ok(compare_with_specs(resolved_name, Some(&entry.path), &specs))
}

pub fn preview_agent_memory_sync(
    request: &AgentMemorySyncRequest,
) -> Result<AgentMemorySyncPreview> {
    let doc = load_workspaces()?;
    let entry = resolve_workspace_entry(&doc, request.workspace_name.as_deref())
        .ok_or_else(|| anyhow::anyhow!("no workspace found for memory sync"))?;
    let specs = build_runtime_specs(&entry, &default_home_roots());
    let backup_hint = backups_root()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "~/.config/agent-doctor/backups".into());
    preview_with_specs(request, &specs, &backup_hint)
}

pub fn apply_agent_memory_sync(request: &AgentMemorySyncRequest) -> Result<AgentMemorySyncResult> {
    let doc = load_workspaces()?;
    let entry = resolve_workspace_entry(&doc, request.workspace_name.as_deref())
        .ok_or_else(|| anyhow::anyhow!("no workspace found for memory sync"))?;
    let specs = build_runtime_specs(&entry, &default_home_roots());
    let backup_base = backups_root()?;
    apply_with_specs(request, &specs, &backup_base)
}

pub(crate) fn compare_with_specs(
    workspace_name: Option<String>,
    workspace_path: Option<&Path>,
    specs: &[RuntimeMemorySpec],
) -> AgentMemoryCompareReport {
    let mut grouped: BTreeMap<String, Vec<MemoryOccurrence>> = BTreeMap::new();
    let mut runtime_counts: BTreeMap<String, usize> = BTreeMap::new();

    for spec in specs {
        let mut seen_keys = HashSet::new();
        for (source_label, path) in &spec.source_files {
            let Some(text) = read_markdown_file(path) else {
                continue;
            };
            if is_boilerplate_memory(&text) {
                continue;
            }
            for section in parse::parse_markdown_sections(&text, source_label) {
                if !seen_keys.insert(section.key.clone()) {
                    continue;
                }
                *runtime_counts.entry(spec.runtime.to_string()).or_insert(0) += 1;
                grouped
                    .entry(section.key)
                    .or_default()
                    .push(MemoryOccurrence {
                        runtime: spec.runtime.to_string(),
                        runtime_label: spec.label.to_string(),
                        source_label: source_label.clone(),
                        source_path: path.display().to_string(),
                        heading: section.heading,
                        raw_text: section.raw_text,
                        normalized_body: section.normalized_body,
                    });
            }
        }
    }

    let available_runtimes: Vec<String> = specs
        .iter()
        .filter(|s| s.target_path.is_some())
        .map(|s| s.runtime.to_string())
        .collect();

    let runtimes: Vec<MemoryRuntimeTarget> = specs
        .iter()
        .map(|spec| {
            let target_path = spec
                .target_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let file_exists = spec.target_path.as_ref().is_some_and(|p| p.is_file());
            MemoryRuntimeTarget {
                runtime: spec.runtime.to_string(),
                label: spec.label.to_string(),
                target_path,
                file_exists,
                entry_count: *runtime_counts.get(spec.runtime).unwrap_or(&0),
                available: spec.target_path.is_some(),
                unavailable_reason: spec.unavailable_reason.clone(),
            }
        })
        .collect();

    let mut entries = Vec::with_capacity(grouped.len());
    let mut shared = 0;
    let mut unique = 0;
    let mut diverged = 0;

    for (id, occurrences) in grouped {
        let present_in: Vec<String> = occurrences.iter().map(|o| o.runtime.clone()).collect();
        let missing_in: Vec<String> = available_runtimes
            .iter()
            .filter(|rt| !present_in.contains(rt))
            .cloned()
            .collect();
        let status = if occurrences.len() <= 1 {
            unique += 1;
            MemoryEntryStatus::Unique
        } else {
            let first = &occurrences[0].normalized_body;
            if occurrences.iter().all(|o| &o.normalized_body == first) {
                shared += 1;
                MemoryEntryStatus::Shared
            } else {
                diverged += 1;
                MemoryEntryStatus::Diverged
            }
        };
        let heading = occurrences
            .first()
            .map(|o| o.heading.clone())
            .unwrap_or_else(|| id.clone());
        entries.push(MemoryCompareEntry {
            id,
            heading,
            status,
            present_in,
            missing_in,
            occurrences,
        });
    }

    entries.sort_by(|a, b| {
        status_rank(a.status)
            .cmp(&status_rank(b.status))
            .then_with(|| a.heading.to_lowercase().cmp(&b.heading.to_lowercase()))
    });

    AgentMemoryCompareReport {
        workspace_name,
        workspace_path: workspace_path.map(|p| p.display().to_string()),
        runtimes,
        summary: MemoryCompareSummary {
            total: entries.len(),
            shared,
            unique,
            diverged,
        },
        entries,
    }
}

fn status_rank(status: MemoryEntryStatus) -> u8 {
    match status {
        MemoryEntryStatus::Diverged => 0,
        MemoryEntryStatus::Unique => 1,
        MemoryEntryStatus::Shared => 2,
    }
}

pub(crate) fn preview_with_specs(
    request: &AgentMemorySyncRequest,
    specs: &[RuntimeMemorySpec],
    backup_root_hint: &str,
) -> Result<AgentMemorySyncPreview> {
    let plans = build_sync_plans(request, specs)?;
    let has_changes = plans
        .iter()
        .any(|p| p.preview.action != MemorySyncTargetAction::AlreadySynced);
    Ok(AgentMemorySyncPreview {
        targets: plans.into_iter().map(|p| p.preview).collect(),
        has_changes,
        backup_root_hint: backup_root_hint.to_string(),
    })
}

pub(crate) fn apply_with_specs(
    request: &AgentMemorySyncRequest,
    specs: &[RuntimeMemorySpec],
    backup_base: &Path,
) -> Result<AgentMemorySyncResult> {
    let plans = build_sync_plans(request, specs)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let backup_dir = backup_base.join(format!("memory-sync-{ts}"));
    let mut applied = Vec::with_capacity(plans.len());

    for plan in plans {
        if plan.preview.action == MemorySyncTargetAction::AlreadySynced {
            applied.push(MemorySyncAppliedTarget {
                runtime: plan.preview.runtime,
                label: plan.preview.label,
                target_path: plan.preview.target_path,
                action: MemorySyncTargetAction::AlreadySynced,
                backup_path: None,
                applied_count: 0,
            });
            continue;
        }

        parse::validate_canonical_memory_path(&plan.target_path, &plan.canonical_path)?;

        let backup_path = if plan.target_path.is_file() {
            fs::create_dir_all(&backup_dir)
                .with_context(|| format!("failed to create backup dir {}", backup_dir.display()))?;
            let file_name = plan
                .target_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("MEMORY.md");
            let dest = backup_dir.join(format!("{}-{file_name}", plan.preview.runtime));
            fs::copy(&plan.target_path, &dest).with_context(|| {
                format!(
                    "failed to back up {} to {}",
                    plan.target_path.display(),
                    dest.display()
                )
            })?;
            Some(dest.display().to_string())
        } else {
            None
        };

        parse::write_text_atomic_preserving_eol(&plan.target_path, &plan.after_lf, plan.use_crlf)?;

        applied.push(MemorySyncAppliedTarget {
            runtime: plan.preview.runtime,
            label: plan.preview.label,
            target_path: plan.preview.target_path,
            action: plan.preview.action,
            backup_path,
            applied_count: plan.preview.applied_entry_ids.len(),
        });
    }

    Ok(AgentMemorySyncResult { targets: applied })
}

struct TargetSyncPlan {
    target_path: PathBuf,
    canonical_path: PathBuf,
    after_lf: String,
    use_crlf: bool,
    preview: MemorySyncTargetPreview,
}

fn build_sync_plans(
    request: &AgentMemorySyncRequest,
    specs: &[RuntimeMemorySpec],
) -> Result<Vec<TargetSyncPlan>> {
    if request.items.is_empty() {
        bail!("select at least one memory entry to sync");
    }
    if request.target_runtimes.is_empty() {
        bail!("select at least one target runtime");
    }

    let report = compare_with_specs(request.workspace_name.clone(), None, specs);
    let mut selected_sources: Vec<(String, MemoryOccurrence)> = Vec::new();
    for item in &request.items {
        let entry = report
            .entries
            .iter()
            .find(|e| e.id == item.entry_id)
            .ok_or_else(|| anyhow::anyhow!("memory entry not found: {}", item.entry_id))?;
        let occ = entry
            .occurrences
            .iter()
            .find(|o| o.runtime == item.source_runtime)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "entry '{}' not found in source runtime '{}'",
                    item.entry_id,
                    item.source_runtime
                )
            })?;
        selected_sources.push((item.entry_id.clone(), occ.clone()));
    }

    let mut seen_targets = HashSet::new();
    let mut plans = Vec::new();

    for target_rt in &request.target_runtimes {
        if !seen_targets.insert(target_rt.as_str()) {
            continue;
        }
        let spec = specs
            .iter()
            .find(|s| s.runtime == target_rt)
            .ok_or_else(|| anyhow::anyhow!("unsupported target runtime: {target_rt}"))?;
        let target_path = spec.target_path.clone().ok_or_else(|| {
            anyhow::anyhow!(
                "target runtime '{}' is unavailable: {}",
                spec.label,
                spec.unavailable_reason
                    .as_deref()
                    .unwrap_or("no target path")
            )
        })?;
        parse::validate_canonical_memory_path(&target_path, &target_path)?;

        let file_existed = target_path.is_file();
        let before_raw = if file_existed {
            fs::read_to_string(&target_path)
                .with_context(|| format!("failed to read {}", target_path.display()))?
        } else {
            String::new()
        };
        let use_crlf = parse::detect_crlf(&before_raw);
        let before_lf = parse::normalize_line_endings(&before_raw);

        let mut working = before_lf.clone();
        let mut applied_ids = Vec::new();
        let mut skipped_ids = Vec::new();

        for (entry_id, occ) in &selected_sources {
            if occ.runtime == spec.runtime {
                skipped_ids.push(entry_id.clone());
                continue;
            }
            let (next, outcome) = parse::merge_section_into_markdown(
                &working,
                entry_id,
                &occ.raw_text,
                &occ.normalized_body,
            );
            match outcome {
                parse::MergeOutcome::AlreadySynced => skipped_ids.push(entry_id.clone()),
                parse::MergeOutcome::Appended | parse::MergeOutcome::Updated => {
                    working = next;
                    applied_ids.push(entry_id.clone());
                }
            }
        }

        let action = if applied_ids.is_empty() {
            MemorySyncTargetAction::AlreadySynced
        } else if file_existed {
            MemorySyncTargetAction::Update
        } else {
            MemorySyncTargetAction::Create
        };
        let diff_lines = if action == MemorySyncTargetAction::AlreadySynced {
            Vec::new()
        } else {
            parse::compute_diff_lines(&before_lf, &working)
        };

        plans.push(TargetSyncPlan {
            canonical_path: target_path.clone(),
            target_path: target_path.clone(),
            after_lf: working,
            use_crlf,
            preview: MemorySyncTargetPreview {
                runtime: spec.runtime.to_string(),
                label: spec.label.to_string(),
                target_path: target_path.display().to_string(),
                action,
                applied_entry_ids: applied_ids,
                skipped_entry_ids: skipped_ids,
                diff_lines,
            },
        });
    }

    Ok(plans)
}

#[cfg(test)]
#[path = "agent_memory_sync_tests.rs"]
mod tests;
