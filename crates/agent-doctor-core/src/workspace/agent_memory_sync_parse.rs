use std::fs;
use std::io::Write;
use std::path::{Component, Path};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::Serialize;

const MAX_DIFF_LINES: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedSection {
    pub key: String,
    pub heading: String,
    pub raw_text: String,
    pub normalized_body: String,
    pub start_line: usize,
    pub end_line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MergeOutcome {
    Appended,
    Updated,
    AlreadySynced,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDiffLine {
    pub kind: String,
    pub text: String,
}

pub(crate) fn strip_utf8_bom(raw: &str) -> &str {
    raw.strip_prefix('\u{feff}').unwrap_or(raw)
}

pub(crate) fn detect_crlf(raw: &str) -> bool {
    raw.contains("\r\n")
}

pub(crate) fn normalize_line_endings(raw: &str) -> String {
    strip_utf8_bom(raw).replace("\r\n", "\n")
}

pub(crate) fn normalize_body(raw: &str) -> String {
    let normalized = normalize_line_endings(raw);
    let lines: Vec<&str> = normalized.lines().map(str::trim_end).collect();
    let start = lines
        .iter()
        .position(|line| !line.is_empty())
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|line| !line.is_empty())
        .map(|idx| idx + 1)
        .unwrap_or(start);
    lines[start..end].join("\n")
}

pub(crate) fn normalize_heading_key(heading: &str) -> String {
    let trimmed = heading
        .trim()
        .trim_start_matches('#')
        .trim()
        .trim_end_matches('#')
        .trim();
    let collapsed = trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    collapsed
}

fn short_content_hash(text: &str) -> String {
    // Deterministic 64-bit FNV-1a hash for headingless sections.
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("content:{hash:016x}")
}

fn parse_heading_line(line: &str) -> Option<(usize, String)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if hashes == 0 || hashes > 3 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    if title.is_empty() {
        return None;
    }
    Some((hashes, title.to_string()))
}

fn is_fence_toggle(line: &str) -> Option<&'static str> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
        Some("```")
    } else if trimmed.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

pub(crate) fn parse_markdown_sections(raw: &str, fallback_heading: &str) -> Vec<ParsedSection> {
    let normalized = normalize_line_endings(raw);
    let lines: Vec<&str> = normalized.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    let mut heading_indices: Vec<(usize, usize, String)> = Vec::new();
    let mut active_fence: Option<&str> = None;

    for (idx, line) in lines.iter().enumerate() {
        if let Some(fence) = is_fence_toggle(line) {
            match active_fence {
                Some(open) if open == fence => active_fence = None,
                None => active_fence = Some(fence),
                _ => {}
            }
            continue;
        }
        if active_fence.is_some() {
            continue;
        }
        if let Some((level, title)) = parse_heading_line(line) {
            heading_indices.push((idx, level, title));
        }
    }

    let mut out = Vec::new();

    // Preamble before first heading (if non-empty).
    let first_heading = heading_indices
        .first()
        .map(|(idx, _, _)| *idx)
        .unwrap_or(lines.len());
    if first_heading > 0 {
        if let Some(section) = build_section(&lines, 0, first_heading, None, fallback_heading) {
            out.push(section);
        }
    }

    for i in 0..heading_indices.len() {
        let (start, level, ref title) = heading_indices[i];
        let end = heading_indices
            .get(i + 1)
            .map(|(idx, _, _)| *idx)
            .unwrap_or(lines.len());

        // Skip document-level title-only H1 header that has no body before the next heading.
        let has_body = lines[(start + 1)..end].iter().any(|l| !l.trim().is_empty());
        if level == 1 && !has_body && i + 1 < heading_indices.len() {
            continue;
        }

        if let Some(section) =
            build_section(&lines, start, end, Some(title.as_str()), fallback_heading)
        {
            out.push(section);
        }
    }

    out
}

fn build_section(
    lines: &[&str],
    start: usize,
    end: usize,
    heading_title: Option<&str>,
    fallback_heading: &str,
) -> Option<ParsedSection> {
    let slice = &lines[start..end];
    let first_non_empty = slice.iter().position(|l| !l.trim().is_empty())?;
    let last_non_empty = slice.iter().rposition(|l| !l.trim().is_empty())?;
    let trimmed_slice = &slice[first_non_empty..=last_non_empty];
    let raw_text = trimmed_slice.join("\n");
    let normalized_body = normalize_body(&raw_text);
    if normalized_body.is_empty() {
        return None;
    }

    let (key, heading) = match heading_title {
        Some(title) => {
            let norm = normalize_heading_key(title);
            let key = if norm.is_empty() {
                short_content_hash(&normalized_body)
            } else {
                format!("h:{norm}")
            };
            (key, title.to_string())
        }
        None => {
            let first_line = trimmed_slice
                .first()
                .map(|l| l.trim().trim_start_matches(['-', '*', '>', ' ']).trim())
                .filter(|l| !l.is_empty())
                .unwrap_or(fallback_heading);
            let heading = truncate_chars(first_line, 64);
            (short_content_hash(&normalized_body), heading)
        }
    };

    Some(ParsedSection {
        key,
        heading,
        raw_text,
        normalized_body,
        start_line: start + first_non_empty,
        end_line: start + last_non_empty + 1,
    })
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

/// Merge one section into target markdown non-destructively and idempotently.
pub(crate) fn merge_section_into_markdown(
    target_raw: &str,
    entry_key: &str,
    entry_raw_text: &str,
    entry_normalized_body: &str,
) -> (String, MergeOutcome) {
    let target_norm = normalize_line_endings(target_raw);
    let sections = parse_markdown_sections(&target_norm, "MEMORY.md");

    if let Some(existing) = sections.iter().find(|s| s.key == entry_key) {
        if existing.normalized_body == entry_normalized_body {
            return (target_norm, MergeOutcome::AlreadySynced);
        }
        let lines: Vec<&str> = target_norm.lines().collect();
        let mut rebuilt: Vec<String> = Vec::with_capacity(lines.len() + 4);
        for line in &lines[..existing.start_line] {
            rebuilt.push((*line).to_string());
        }
        for line in normalize_line_endings(entry_raw_text).lines() {
            rebuilt.push(line.to_string());
        }
        for line in &lines[existing.end_line..] {
            rebuilt.push((*line).to_string());
        }
        let mut joined = rebuilt.join("\n");
        if !joined.ends_with('\n') {
            joined.push('\n');
        }
        return (joined, MergeOutcome::Updated);
    }

    // No matching heading/key: check if normalized text is already verbatim inside file.
    let trimmed_target = target_norm.trim_end();
    let clean_entry = normalize_line_endings(entry_raw_text).trim().to_string();
    let merged = if trimmed_target.is_empty() {
        format!("{clean_entry}\n")
    } else {
        format!("{trimmed_target}\n\n{clean_entry}\n")
    };
    (merged, MergeOutcome::Appended)
}

/// Compute a concise unified line diff between before and after (LF-normalized).
pub(crate) fn compute_diff_lines(before_raw: &str, after_raw: &str) -> Vec<MemoryDiffLine> {
    let before_norm = normalize_line_endings(before_raw);
    let after_norm = normalize_line_endings(after_raw);
    let a: Vec<&str> = if before_norm.is_empty() {
        Vec::new()
    } else {
        before_norm.lines().collect()
    };
    let b: Vec<&str> = if after_norm.is_empty() {
        Vec::new()
    } else {
        after_norm.lines().collect()
    };

    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < (a.len() - prefix)
        && suffix < (b.len() - prefix)
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mut out = Vec::new();
    let ctx_before_start = prefix.saturating_sub(2);
    for line in &a[ctx_before_start..prefix] {
        out.push(MemoryDiffLine {
            kind: "context".into(),
            text: (*line).to_string(),
        });
    }
    for line in &a[prefix..(a.len() - suffix)] {
        out.push(MemoryDiffLine {
            kind: "remove".into(),
            text: (*line).to_string(),
        });
    }
    for line in &b[prefix..(b.len() - suffix)] {
        out.push(MemoryDiffLine {
            kind: "add".into(),
            text: (*line).to_string(),
        });
    }
    let ctx_after_end = (a.len() - suffix + 2).min(a.len());
    for line in &a[(a.len() - suffix)..ctx_after_end] {
        out.push(MemoryDiffLine {
            kind: "context".into(),
            text: (*line).to_string(),
        });
    }

    if out.len() > MAX_DIFF_LINES {
        out.truncate(MAX_DIFF_LINES);
        out.push(MemoryDiffLine {
            kind: "context".into(),
            text: "… (diff truncated)".into(),
        });
    }
    out
}

pub(crate) fn validate_canonical_memory_path(candidate: &Path, expected: &Path) -> Result<()> {
    if !candidate.is_absolute() || !expected.is_absolute() {
        bail!("memory sync path must be absolute");
    }
    for comp in candidate.components() {
        if matches!(comp, Component::ParentDir) {
            bail!(
                "refusing memory sync path with parent traversal: {}",
                candidate.display()
            );
        }
    }
    if candidate != expected {
        bail!(
            "refusing memory sync to non-canonical path: {} (expected {})",
            candidate.display(),
            expected.display()
        );
    }
    Ok(())
}

/// Write UTF-8 (no BOM) atomically, preserving CRLF when requested, with brief
/// retry on Windows sharing/lock errors.
pub(crate) fn write_text_atomic_preserving_eol(
    path: &Path,
    lf_content: &str,
    use_crlf: bool,
) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("target path has no parent: {}", path.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create directory {}", parent.display()))?;

    let final_content = if use_crlf {
        lf_content.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        lf_content.replace("\r\n", "\n")
    };

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp_name = format!(".agent-doctor-mem-sync-{}-{stamp}.tmp", std::process::id());
    let tmp_path = parent.join(tmp_name);

    {
        let mut file = fs::File::create(&tmp_path)
            .with_context(|| format!("failed to create temp file {}", tmp_path.display()))?;
        file.write_all(final_content.as_bytes())
            .with_context(|| format!("failed to write temp file {}", tmp_path.display()))?;
        let _ = file.sync_all();
    }

    let mut last_err = None;
    for attempt in 0..5 {
        match fs::rename(&tmp_path, path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                // On Windows, fs::rename can fail if destination exists or is transiently locked.
                if cfg!(windows) && path.exists() {
                    let _ = fs::remove_file(path);
                    if fs::rename(&tmp_path, path).is_ok() {
                        return Ok(());
                    }
                }
                last_err = Some(err);
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(25 * (attempt + 1)));
                }
            }
        }
    }
    let _ = fs::remove_file(&tmp_path);
    Err(last_err.unwrap())
        .with_context(|| format!("failed to replace memory file {}", path.display()))
}
