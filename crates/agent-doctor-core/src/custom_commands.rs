//! User-defined quick commands stored as Markdown files.
//!
//! Each file under ~/.agent-doctor/custom/commands/<id>.md is one command:
//! optional --- frontmatter (title, description, icon, slot, skill, order)
//! followed by a prompt template body. The desktop lists them in the /
//! picker and as quick buttons; picking one only fills the composer.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::adapters::util::home_join;
use crate::store::atomic_file::atomic_write_file;

/// Largest command file that is read (bytes).
pub const MAX_COMMAND_FILE_BYTES: u64 = 64 * 1024;
/// Most command files listed from one directory.
pub const MAX_COMMAND_FILES: usize = 100;
const DEFAULT_ORDER: u16 = 100;
const MAX_ID_CHARS: usize = 80;
const MAX_TITLE_CHARS: usize = 60;
const MAX_DESCRIPTION_CHARS: usize = 160;
const MAX_ICON_CHARS: usize = 8;
const MAX_SKILL_CHARS: usize = 120;

/// Where a command shows up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CustomCommandSlot {
    Slash,
    Composer,
    Sidebar,
}

/// One parsed custom command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomCommand {
    /// File stem of <id>.md; also the /<id> slash name.
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub slots: Vec<CustomCommandSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<String>,
    pub order: u16,
    /// Prompt template (Markdown body, trimmed).
    pub body: String,
}

/// ~/.agent-doctor/custom/commands
pub fn default_custom_commands_dir() -> PathBuf {
    home_join(".agent-doctor/custom").join("commands")
}

/// A command id is a plain file stem: no separators, no leading dot, no
/// characters Windows forbids in file names, and not a reserved device name.
pub fn is_safe_command_id(id: &str) -> bool {
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS {
        return false;
    }
    if id.starts_with('.') || id.ends_with('.') || id.ends_with(' ') {
        return false;
    }
    if id.chars().any(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return false;
    }
    let stem = id.split('.').next().unwrap_or(id).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    !reserved
}

fn clean_scalar(raw: &str) -> String {
    let s = raw.trim();
    let unquoted = if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s.split(" #").next().unwrap_or(s)
    };
    unquoted.trim().to_string()
}

fn clip(value: String, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

fn parse_slots(raw: &str) -> Vec<CustomCommandSlot> {
    let raw = raw.trim().trim_start_matches('[').trim_end_matches(']');
    let mut slots = Vec::new();
    for part in raw.split(',') {
        let slot = match clean_scalar(part).to_ascii_lowercase().as_str() {
            "slash" => CustomCommandSlot::Slash,
            "composer" => CustomCommandSlot::Composer,
            "sidebar" => CustomCommandSlot::Sidebar,
            _ => continue,
        };
        if !slots.contains(&slot) {
            slots.push(slot);
        }
    }
    slots
}

/// Split --- frontmatter from the body. Without a well-formed opening and
/// closing fence the whole text is treated as body.
fn split_frontmatter(text: &str) -> (Vec<&str>, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return (Vec::new(), text);
    };
    if first.trim_end() != "---" {
        return (Vec::new(), text);
    }
    let mut offset = first.len();
    let mut front = Vec::new();
    for line in lines {
        offset += line.len();
        let trimmed = line.trim_end();
        if trimmed == "---" || trimmed == "..." {
            return (front, &text[offset..]);
        }
        front.push(trimmed);
    }
    (Vec::new(), text)
}

/// Parse one command file's text. id is the file stem.
pub fn parse_custom_command(id: &str, text: &str) -> CustomCommand {
    let (front, body) = split_frontmatter(text);
    let mut title = None;
    let mut description = None;
    let mut icon = None;
    let mut slots = Vec::new();
    let mut skill = None;
    let mut order = DEFAULT_ORDER;
    let mut list_key = String::new();

    for line in front {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if list_key == "slot" || list_key == "slots" {
                for slot in parse_slots(item) {
                    if !slots.contains(&slot) {
                        slots.push(slot);
                    }
                }
            }
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = clean_scalar(value);
        match key.as_str() {
            "title" | "name" if !value.is_empty() => title = Some(clip(value, MAX_TITLE_CHARS)),
            "description" | "desc" if !value.is_empty() => {
                description = Some(clip(value, MAX_DESCRIPTION_CHARS));
            }
            "icon" if !value.is_empty() => icon = Some(clip(value, MAX_ICON_CHARS)),
            "slot" | "slots" => slots = parse_slots(&value),
            "skill" if !value.is_empty() => skill = Some(clip(value, MAX_SKILL_CHARS)),
            "order" => {
                if let Ok(parsed) = value.parse::<u32>() {
                    order = parsed.min(u32::from(u16::MAX)) as u16;
                }
            }
            _ => {}
        }
        list_key = key;
    }
    if slots.is_empty() {
        slots.push(CustomCommandSlot::Slash);
    }
    CustomCommand {
        id: id.to_string(),
        title: title.unwrap_or_else(|| id.to_string()),
        description,
        icon,
        slots,
        skill,
        order,
        body: body.trim().to_string(),
    }
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

/// List commands in dir, sorted by (order, id). A missing directory means no
/// commands. Symlinks, folders, non-.md files, unsafe names, oversized and
/// non-UTF-8 files are skipped.
pub fn list_custom_commands_in(dir: &Path) -> Vec<CustomCommand> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() || !is_markdown(&path) {
            continue;
        }
        if meta.len() > MAX_COMMAND_FILE_BYTES {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_safe_command_id(stem) {
            continue;
        }
        files.push((stem.to_string(), path));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.truncate(MAX_COMMAND_FILES);

    let mut commands: Vec<CustomCommand> = files
        .into_iter()
        .filter_map(|(id, path)| {
            let bytes = fs::read(&path).ok()?;
            if bytes.len() as u64 > MAX_COMMAND_FILE_BYTES {
                return None;
            }
            let text = String::from_utf8(bytes).ok()?;
            Some(parse_custom_command(&id, &text))
        })
        .collect();
    commands.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    commands
}

/// List commands from the default directory.
pub fn list_custom_commands() -> Vec<CustomCommand> {
    list_custom_commands_in(&default_custom_commands_dir())
}

fn command_path(dir: &Path, id: &str) -> Result<PathBuf> {
    if !is_safe_command_id(id) {
        bail!("invalid custom command id: {id:?}");
    }
    Ok(dir.join(format!("{id}.md")))
}

fn yaml_scalar(value: &str) -> String {
    let needs_quote = value.is_empty()
        || value != value.trim()
        || value.contains([':', '#', '"', '\'', '[', ']', ',', '\n'])
        || value.starts_with(['-', '?', '&', '*', '!', '|', '>', '%', '@']);
    if needs_quote {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

/// Render a command back to Markdown with frontmatter.
pub fn render_custom_command(command: &CustomCommand) -> String {
    let mut out = String::from("---\n");
    out.push_str(&format!("title: {}\n", yaml_scalar(&command.title)));
    if let Some(description) = command.description.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(&format!("description: {}\n", yaml_scalar(description)));
    }
    if let Some(icon) = command.icon.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(&format!("icon: {}\n", yaml_scalar(icon)));
    }
    let slots: Vec<&str> = command
        .slots
        .iter()
        .map(|slot| match slot {
            CustomCommandSlot::Slash => "slash",
            CustomCommandSlot::Composer => "composer",
            CustomCommandSlot::Sidebar => "sidebar",
        })
        .collect();
    out.push_str(&format!("slot: {}\n", slots.join(", ")));
    if let Some(skill) = command.skill.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(&format!("skill: {}\n", yaml_scalar(skill)));
    }
    out.push_str(&format!("order: {}\n---\n", command.order));
    out.push_str(command.body.trim());
    out.push('\n');
    out
}

/// Save (create or replace) one command file atomically.
pub fn save_custom_command_in(dir: &Path, command: &CustomCommand) -> Result<PathBuf> {
    let path = command_path(dir, &command.id)?;
    let text = render_custom_command(command);
    if text.len() as u64 > MAX_COMMAND_FILE_BYTES {
        bail!(
            "custom command {} is larger than {} bytes",
            command.id,
            MAX_COMMAND_FILE_BYTES
        );
    }
    atomic_write_file(&path, text.as_bytes())
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(path)
}

/// Delete one command file. Returns false when it did not exist.
pub fn delete_custom_command_in(dir: &Path, id: &str) -> Result<bool> {
    let path = command_path(dir, id)?;
    match fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err).with_context(|| format!("failed to delete {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ad-custom-commands-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_full_frontmatter() {
        let text = "---\ntitle: \"每日复盘\"\ndescription: 总结今天做了什么 # note\nicon: 📝\nslot: composer\nskill: review\norder: 5\n---\n\n请帮我复盘今天的工作。\n";
        let cmd = parse_custom_command("daily", text);
        assert_eq!(cmd.id, "daily");
        assert_eq!(cmd.title, "每日复盘");
        assert_eq!(cmd.description.as_deref(), Some("总结今天做了什么"));
        assert_eq!(cmd.icon.as_deref(), Some("📝"));
        assert_eq!(cmd.slots, vec![CustomCommandSlot::Composer]);
        assert_eq!(cmd.skill.as_deref(), Some("review"));
        assert_eq!(cmd.order, 5);
        assert_eq!(cmd.body, "请帮我复盘今天的工作。");
    }

    #[test]
    fn missing_frontmatter_falls_back_to_stem_and_slash() {
        let cmd = parse_custom_command("standup", "今天的站会要点\n");
        assert_eq!(cmd.title, "standup");
        assert_eq!(cmd.slots, vec![CustomCommandSlot::Slash]);
        assert_eq!(cmd.order, 100);
        assert!(cmd.description.is_none());
        assert_eq!(cmd.body, "今天的站会要点");

        // Unterminated frontmatter is body, not metadata.
        let open = parse_custom_command("x", "---\ntitle: nope\nbody");
        assert_eq!(open.title, "x");
        assert!(open.body.starts_with("---"));
    }

    #[test]
    fn parses_multiple_slots_inline_list_and_yaml_list() {
        let inline = parse_custom_command("a", "---\nslot: \"slash, composer\"\n---\nhi");
        assert_eq!(
            inline.slots,
            vec![CustomCommandSlot::Slash, CustomCommandSlot::Composer]
        );
        let bracket = parse_custom_command(
            "b",
            "---\nslots: [sidebar, composer, sidebar, bogus]\n---\nhi",
        );
        assert_eq!(
            bracket.slots,
            vec![CustomCommandSlot::Sidebar, CustomCommandSlot::Composer]
        );
        let list = parse_custom_command("c", "---\nslot:\n  - sidebar\n  - slash\n---\nhi");
        assert_eq!(
            list.slots,
            vec![CustomCommandSlot::Sidebar, CustomCommandSlot::Slash]
        );
        let unknown = parse_custom_command("d", "---\nslot: nowhere\n---\nhi");
        assert_eq!(unknown.slots, vec![CustomCommandSlot::Slash]);
    }

    #[test]
    fn lists_sorted_by_order_then_id_and_skips_bad_files() {
        let dir = temp_dir("list");
        fs::write(dir.join("b.md"), "---\norder: 10\n---\nB").unwrap();
        fs::write(dir.join("a.md"), "---\norder: 10\n---\nA").unwrap();
        fs::write(dir.join("first.md"), "---\norder: 1\n---\nF").unwrap();
        fs::write(dir.join("plain.MD"), "plain").unwrap();
        fs::write(dir.join("notes.txt"), "ignored").unwrap();
        fs::create_dir_all(dir.join("folder.md")).unwrap();
        fs::write(
            dir.join("big.md"),
            vec![b'x'; MAX_COMMAND_FILE_BYTES as usize + 1],
        )
        .unwrap();
        fs::write(dir.join("bad-utf8.md"), [0xff, 0xfe, 0xfd]).unwrap();
        fs::write(dir.join(".hidden.md"), "hidden").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("a.md"), dir.join("link.md")).unwrap();

        let ids: Vec<String> = list_custom_commands_in(&dir)
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids, vec!["first", "a", "b", "plain"]);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn caps_file_count_and_missing_dir_is_empty() {
        let dir = temp_dir("cap");
        for i in 0..(MAX_COMMAND_FILES + 5) {
            fs::write(dir.join(format!("c{i:03}.md")), "x").unwrap();
        }
        assert_eq!(list_custom_commands_in(&dir).len(), MAX_COMMAND_FILES);
        assert!(list_custom_commands_in(&dir.join("missing")).is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn windows_safe_ids() {
        for ok in ["daily-review", "每日复盘", "a.b", "com10"] {
            assert!(is_safe_command_id(ok), "{ok}");
        }
        for bad in [
            "", "..", ".hidden", "../etc", "a/b", "a\\b", "c:evil", "a?b", "a*b", "con", "NUL",
            "com1", "LPT9", "trail.", "aux.txt",
        ] {
            assert!(!is_safe_command_id(bad), "{bad}");
        }
        let dir = temp_dir("ids");
        let cmd = parse_custom_command("../escape", "x");
        assert!(save_custom_command_in(&dir, &cmd).is_err());
        assert!(delete_custom_command_in(&dir, "..\\x").is_err());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_and_delete_round_trip() {
        let dir = temp_dir("rw").join("commands");
        let cmd = CustomCommand {
            id: "每日复盘".into(),
            title: "每日复盘: 今天".into(),
            description: Some("总结 #1".into()),
            icon: Some("📝".into()),
            slots: vec![CustomCommandSlot::Composer, CustomCommandSlot::Sidebar],
            skill: Some("review".into()),
            order: 7,
            body: "请复盘今天。".into(),
        };
        let path = save_custom_command_in(&dir, &cmd).unwrap();
        assert!(path.ends_with("每日复盘.md"));
        let listed = list_custom_commands_in(&dir);
        assert_eq!(listed, vec![cmd.clone()]);

        let mut updated = cmd.clone();
        updated.body = "换一个正文".into();
        save_custom_command_in(&dir, &updated).unwrap();
        assert_eq!(list_custom_commands_in(&dir), vec![updated]);

        assert!(delete_custom_command_in(&dir, "每日复盘").unwrap());
        assert!(!delete_custom_command_in(&dir, "每日复盘").unwrap());
        assert!(list_custom_commands_in(&dir).is_empty());
        fs::remove_dir_all(dir.parent().unwrap()).ok();
    }
}
