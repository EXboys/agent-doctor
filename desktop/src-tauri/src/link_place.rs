//! Remember whether a linked project uses this computer's agent or the other one's.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentPlace {
    Local,
    Remote,
}

impl AgentPlace {
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("remote") {
            Self::Remote
        } else {
            Self::Local
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }
}

fn store_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".agent-doctor")
        .join("linked-agent-place.json")
}

fn read_all() -> HashMap<String, String> {
    let Ok(raw) = fs::read_to_string(store_path()) else {
        return HashMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn write_all(all: &HashMap<String, String>) {
    let path = store_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(raw) = serde_json::to_string_pretty(all) {
        let _ = fs::write(path, raw);
    }
}

pub fn linked_agent_place(workspace_key: &str) -> AgentPlace {
    let key = workspace_key.trim();
    if key.is_empty() {
        return AgentPlace::Local;
    }
    read_all()
        .get(key)
        .map(|value| AgentPlace::parse(value))
        .unwrap_or(AgentPlace::Local)
}

pub fn set_linked_agent_place(workspace_key: &str, place: AgentPlace) {
    let key = workspace_key.trim();
    if key.is_empty() {
        return;
    }
    let mut all = read_all();
    all.insert(key.to_string(), place.as_str().to_string());
    write_all(&all);
}

pub fn linked_agent_places() -> HashMap<String, String> {
    read_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_place_defaults_to_this_computer() {
        assert_eq!(AgentPlace::parse(""), AgentPlace::Local);
        assert_eq!(AgentPlace::parse("local"), AgentPlace::Local);
        assert_eq!(AgentPlace::parse("remote"), AgentPlace::Remote);
    }
}
