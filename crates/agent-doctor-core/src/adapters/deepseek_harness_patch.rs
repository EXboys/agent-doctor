use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use serde_yaml::Value;

use crate::adapters::deepseek_harness::DEEPSEEK_OFFICIAL_PROVIDER_ROUTE;
use crate::adapters::util::yaml_has_tag;

/// cordis patch entries that pin the default model. `agent-default-model`
/// owns the agent-facing selection; the `acp` app layer pins its own model
/// for ACP sessions, so both are overridden or cleared together.
pub(crate) const AGENT_DEFAULT_MODEL_PATCH_ID: &str = "agent-default-model";
pub(crate) const ACP_SESSION_PATCH_ID: &str = "acp";

/// Strip a leading UTF-8 BOM (common on Windows editors) so YAML tag checks
/// and parsers behave identically across macOS, Linux, and Windows.
pub(crate) fn strip_utf8_bom(raw: &str) -> &str {
    raw.strip_prefix('\u{feff}').unwrap_or(raw)
}

/// Read the home patch file the way dsh does: a top-level YAML array.
///
/// Tagged files must be edited by hand (a rewrite would silently drop their
/// `!!js` expressions), an unknown shape is refused instead of clobbered,
/// and a missing file is treated as an empty patch list.
pub(crate) fn read_patch_list(path: &Path) -> Result<Vec<Value>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw =
        fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))?;
    let normalized = strip_utf8_bom(&raw);
    if yaml_has_tag(normalized) {
        anyhow::bail!(
            "{} uses YAML tags (like !!js) that Agent Doctor cannot rewrite without dropping them; edit that file by hand",
            path.display()
        );
    }
    let root: Value = serde_yaml::from_str(normalized).with_context(|| {
        format!(
            "{} is not valid YAML; fix or remove that file by hand so Agent Doctor does not overwrite your edits",
            path.display()
        )
    })?;
    match root {
        Value::Sequence(sequence) => Ok(sequence),
        Value::Null => Ok(Vec::new()),
        _ => anyhow::bail!(
            "{} must be a top-level YAML array of patch entries",
            path.display()
        ),
    }
}

pub(crate) fn patch_entry_id(entry: &Value) -> Option<&str> {
    entry
        .as_mapping()?
        .get(Value::String("id".into()))?
        .as_str()
}

/// The model id the patch layer pins, `agent-default-model` first.
pub(crate) fn patched_model(path: &Path) -> Result<Option<String>> {
    for id in [AGENT_DEFAULT_MODEL_PATCH_ID, ACP_SESSION_PATCH_ID] {
        for entry in read_patch_list(path)? {
            if patch_entry_id(&entry) != Some(id) {
                continue;
            }
            let model = entry
                .as_mapping()
                .and_then(|map| map.get(Value::String("config".into())))
                .and_then(|config| config.get(Value::String("model".into())))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|model| !model.is_empty());
            if let Some(model) = model {
                return Ok(Some(model.to_string()));
            }
        }
    }
    Ok(None)
}

/// Cross-platform atomic replace for the patch file.
///
/// Uses a sibling temp file + `persist` so a crash cannot truncate the file.
/// On Windows, antivirus/indexers can briefly hold a sharing lock on an
/// existing file during `MoveFileExW`, so retry briefly before falling back
/// to an in-place write.
fn write_patch_atomic(path: &Path, rendered: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return fs::write(path, rendered)
            .with_context(|| format!("failed to write {}", path.display()));
    };
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("failed to create temp file next to {}", path.display()))?;
    tmp.write_all(rendered.as_bytes())
        .with_context(|| format!("failed to write {}", tmp.path().display()))?;
    tmp.as_file()
        .sync_all()
        .with_context(|| format!("failed to flush {}", tmp.path().display()))?;

    #[cfg(windows)]
    {
        use std::io::ErrorKind;
        use std::thread;
        use std::time::Duration;

        let mut pending = tmp;
        for attempt in 0..3 {
            match pending.persist(path) {
                Ok(_) => return Ok(()),
                Err(err) => {
                    let retryable = matches!(
                        err.error.kind(),
                        ErrorKind::PermissionDenied | ErrorKind::AlreadyExists
                    ) || err.error.raw_os_error() == Some(32);
                    if retryable && attempt < 2 {
                        pending = err.file;
                        thread::sleep(Duration::from_millis(20 * (attempt + 1)));
                        continue;
                    }
                    // Drop the temp file and fall back to an in-place write if
                    // a sharing lock still blocks replace.
                    drop(err.file);
                    return fs::write(path, rendered)
                        .with_context(|| format!("failed to write {}", path.display()));
                }
            }
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        tmp.persist(path)
            .map_err(|err| err.error)
            .with_context(|| format!("failed to replace {}", path.display()))?;
        Ok(())
    }
}

/// The two entries that pin `model` on dsh's only provider route.
pub(crate) fn model_patch_entries(model: &str) -> Vec<Value> {
    [AGENT_DEFAULT_MODEL_PATCH_ID, ACP_SESSION_PATCH_ID]
        .into_iter()
        .map(|id| {
            let mut config = serde_yaml::Mapping::new();
            config.insert(
                Value::String("provider".into()),
                Value::String(DEEPSEEK_OFFICIAL_PROVIDER_ROUTE.into()),
            );
            config.insert(Value::String("model".into()), Value::String(model.into()));
            let mut entry = serde_yaml::Mapping::new();
            entry.insert(Value::String("id".into()), Value::String(id.into()));
            entry.insert(Value::String("config".into()), Value::Mapping(config));
            Value::Mapping(entry)
        })
        .collect()
}

/// Pin (or, with an empty id, unpin) the default model in the home patch file.
/// Entries the rest of Agent Doctor or the user wrote (MCP inserts, etc.) are
/// preserved untouched.
pub(crate) fn apply_model_patch(path: &Path, model: &str) -> Result<()> {
    let model = model.trim();
    let mut patches = read_patch_list(path)?;
    let mut changed = false;
    if model.is_empty() {
        let before = patches.len();
        patches.retain(|entry| {
            !matches!(
                patch_entry_id(entry),
                Some(AGENT_DEFAULT_MODEL_PATCH_ID) | Some(ACP_SESSION_PATCH_ID)
            )
        });
        changed = patches.len() != before;
    } else {
        for entry in model_patch_entries(model) {
            let id = patch_entry_id(&entry).map(str::to_string);
            if let Some(slot) = patches
                .iter_mut()
                .find(|slot| patch_entry_id(slot) == id.as_deref())
            {
                if *slot != entry {
                    *slot = entry;
                    changed = true;
                }
            } else {
                patches.push(entry);
                changed = true;
            }
        }
    }
    if !changed {
        return Ok(());
    }
    let rendered = serde_yaml::to_string(&Value::Sequence(patches))
        .with_context(|| format!("failed to serialize {}", path.display()))?;
    write_patch_atomic(path, &rendered)
}

/// Remove any pinned model entries while keeping all other patch entries intact.
pub(crate) fn clear_model_patch(path: &Path) -> Result<()> {
    apply_model_patch(path, "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn patch_file(dir: &Path) -> std::path::PathBuf {
        dir.join(".dsh").join("cordis.patch.yml")
    }

    #[test]
    fn clear_on_missing_file_is_noop_and_creates_nothing() {
        let dir = TempDir::new().unwrap();
        let path = patch_file(dir.path());
        clear_model_patch(&path).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn clear_handles_windows_crlf_and_utf8_bom_while_preserving_other_entries() {
        let dir = TempDir::new().unwrap();
        let path = patch_file(dir.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let crlf_with_bom = concat!(
            "\u{feff}- insert:\r\n",
            "  - id: mcp-browser\r\n",
            "    name: '@deepseek-ai/dsh-mcp-client'\r\n",
            "- id: agent-default-model\r\n",
            "  config:\r\n",
            "    provider: deepseek-official\r\n",
            "    model: hy4std\r\n",
            "- id: acp\r\n",
            "  config:\r\n",
            "    provider: deepseek-official\r\n",
            "    model: hy4std\r\n",
        );
        fs::write(&path, crlf_with_bom).unwrap();
        assert_eq!(patched_model(&path).unwrap().as_deref(), Some("hy4std"));

        clear_model_patch(&path).unwrap();
        assert_eq!(patched_model(&path).unwrap(), None);

        let entries = read_patch_list(&path).unwrap();
        assert_eq!(entries.len(), 1, "MCP insert entry must survive cleanup");
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.contains("mcp-browser"));
        assert!(!after.contains("hy4std"));
    }

    #[test]
    fn bom_prefixed_tagged_yaml_is_still_refused() {
        let dir = TempDir::new().unwrap();
        let path = patch_file(dir.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "\u{feff}!!js/function '() => {}'\r\n").unwrap();
        assert!(clear_model_patch(&path).is_err());
    }
}
