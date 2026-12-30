//! Unified cross-surface step receipts for hybrid execution (file, shell, browser, computer).
//!
//! Eval and the repair agent both attach `surface`, `verified`, and optional `artifact`
//! so later steps can chain without re-parsing free-form tool output.

use serde_json::{json, Value};

/// Pick the best carry-over handle from a prior step result (path, URL, or explicit artifact).
pub fn artifact_from_value(value: &Value) -> Option<String> {
    if let Some(art) = value
        .get("artifact")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(art.to_string());
    }
    for key in ["path", "url"] {
        if let Some(v) = value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(v.to_string());
        }
    }
    None
}

/// Merge a tool's native JSON with the hybrid receipt envelope.
pub fn wrap_step_receipt(
    surface: &str,
    verified: bool,
    artifact: Option<&str>,
    inner: Value,
) -> Value {
    let mut obj = match inner {
        Value::Object(map) => map,
        other => {
            let mut map = serde_json::Map::new();
            map.insert("result".into(), other);
            map
        }
    };
    obj.insert("surface".into(), json!(surface));
    obj.insert("verified".into(), json!(verified));
    if let Some(art) = artifact.map(str::trim).filter(|s| !s.is_empty()) {
        obj.insert("artifact".into(), json!(art));
    }
    Value::Object(obj)
}

/// Replace `{{artifact}}` and `{{prev_text}}` in string placeholders after token/tmp substitution.
pub fn subst_chain_placeholders(
    value: &mut Value,
    artifact: Option<&str>,
    prev_text: Option<&str>,
) {
    match value {
        Value::String(text) => {
            if let Some(art) = artifact {
                *text = text.replace("{{artifact}}", art);
            }
            if let Some(body) = prev_text {
                *text = text.replace("{{prev_text}}", body);
            }
        }
        Value::Array(rows) => {
            for row in rows {
                subst_chain_placeholders(row, artifact, prev_text);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                subst_chain_placeholders(item, artifact, prev_text);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_from_value_prefers_explicit_artifact_field() {
        let v = json!({ "artifact": "/tmp/a.txt", "path": "/tmp/b.txt" });
        assert_eq!(artifact_from_value(&v).as_deref(), Some("/tmp/a.txt"));
    }

    #[test]
    fn wrap_step_receipt_adds_surface_and_verified() {
        let wrapped =
            wrap_step_receipt("browser", true, Some("https://x"), json!({ "title": "t" }));
        assert_eq!(wrapped["surface"], "browser");
        assert_eq!(wrapped["verified"], true);
        assert_eq!(wrapped["artifact"], "https://x");
        assert_eq!(wrapped["title"], "t");
    }
}
