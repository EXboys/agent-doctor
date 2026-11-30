//! Node.js engine compatibility, shared by every npm-installed runtime.
//!
//! An npm package that needs a newer Node than the one on PATH does not always
//! fail loudly. `@deepseek-ai/dsh` on Node 22.12 exits 0 with no output at all,
//! because `import.meta.main` is `undefined` below 22.18, so `bin.js` skips its
//! own `runCli()` call. Nothing on the outside looks broken: the binary exists,
//! `--version` "succeeds", and chat just never answers.
//!
//! The package itself knows the answer — `engines.node` in its `package.json` —
//! so the check reads that instead of hard-coding a floor per runtime.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::exec::run_output;
use crate::repair_types::{DiagnosticFact, SensitivityLevel};
use crate::version_check::{extract_version, version_is_older};

use super::{ProbeCheck, ProbeSeverity, ProbeStatus};

const NODE_VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// The `engines.node` range an installed package declares, if it declares one.
pub fn read_engine_range(package_json: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(package_json).ok()?;
    let manifest = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
    let range = manifest.get("engines")?.get("node")?.as_str()?.trim();
    if range.is_empty() || range == "*" {
        None
    } else {
        Some(range.to_string())
    }
}

/// Lowest version a range accepts, as `major.minor.patch`.
///
/// Handles the spellings that actually ship in `engines.node`: `>=24.9.0`,
/// `^22.19.0`, `~20.11`, bare `18`, and `||` alternates. Upper bounds (`<`, `<=`)
/// are skipped — only the floor can make an install unusable.
pub fn minimum_from_range(range: &str) -> Option<String> {
    let mut lowest: Option<Vec<u64>> = None;
    for alternative in range.split("||") {
        let mut floor_in_alternative: Option<Vec<u64>> = None;
        for token in alternative.split_whitespace() {
            let token = token.trim();
            if token.is_empty() || token.starts_with('<') {
                continue;
            }
            let bare = token
                .trim_start_matches(">=")
                .trim_start_matches('>')
                .trim_start_matches('^')
                .trim_start_matches('~')
                .trim_start_matches('=')
                .trim();
            let Some(version) = parse_semver_floor(bare) else {
                continue;
            };
            if floor_in_alternative
                .as_ref()
                .map_or(true, |current| version < *current)
            {
                floor_in_alternative = Some(version);
            }
        }
        if let Some(version) = floor_in_alternative {
            if lowest.as_ref().map_or(true, |current| version < *current) {
                lowest = Some(version);
            }
        }
    }
    lowest.map(|parts| {
        parts
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(".")
    })
}

/// Whether `version` is inside an `engines.node` range.
///
/// `minimum_from_range` only keeps the floor, so `>=24.16.0 <25 || >=26.1.0`
/// looks like "24.16 or newer" and would accept Node 25, which this range
/// rejects. Installers need the hole, the upper bound, and every `||` branch.
pub fn version_satisfies_range(version: &str, range: &str) -> bool {
    let version = version.trim().trim_start_matches(['v', 'V']);
    if version.is_empty() {
        return false;
    }
    range.split("||").any(|alternative| {
        let tokens = comparator_tokens(alternative);
        !tokens.is_empty()
            && tokens
                .iter()
                .all(|token| comparator_matches(version, token))
    })
}

fn comparator_tokens(alternative: &str) -> Vec<String> {
    let parts: Vec<&str> = alternative.split_whitespace().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < parts.len() {
        let part = parts[index].trim_matches(',');
        if matches!(part, ">" | "<" | ">=" | "<=" | "=" | "==" | "^" | "~") {
            if let Some(next) = parts.get(index + 1) {
                tokens.push(format!("{part}{}", next.trim_matches(',')));
                index += 2;
                continue;
            }
        }
        if !part.is_empty() {
            tokens.push(part.to_string());
        }
        index += 1;
    }
    tokens
}

fn comparator_matches(version: &str, token: &str) -> bool {
    let token = token.trim();
    if token.is_empty() {
        return false;
    }
    if token == "*" {
        return true;
    }
    if let Some(bound) = token.strip_prefix(">=") {
        return bound_is_version(bound) && !version_is_older(version, bound);
    }
    if let Some(bound) = token.strip_prefix("<=") {
        return bound_is_version(bound) && !version_is_older(bound, version);
    }
    if let Some(bound) = token.strip_prefix('>') {
        return bound_is_version(bound) && version_is_older(bound, version);
    }
    if let Some(bound) = token.strip_prefix('<') {
        return bound_is_version(bound) && version_is_older(version, bound);
    }
    if let Some(bound) = token.strip_prefix('^') {
        return caret_matches(version, bound);
    }
    if let Some(bound) = token.strip_prefix('~') {
        return tilde_matches(version, bound);
    }
    if let Some(bound) = token.strip_prefix("==") {
        return versions_equal(version, bound);
    }
    if let Some(bound) = token.strip_prefix('=') {
        return versions_equal(version, bound);
    }
    bare_version_matches(version, token)
}

fn bound_is_version(raw: &str) -> bool {
    parse_semver_floor(raw.trim().trim_start_matches(['v', 'V'])).is_some()
}

fn versions_equal(version: &str, bound: &str) -> bool {
    bound_is_version(bound)
        && !version_is_older(version, bound)
        && !version_is_older(bound, version)
}

fn caret_matches(version: &str, bound: &str) -> bool {
    let Some(parts) = parse_semver_floor(bound.trim().trim_start_matches(['v', 'V'])) else {
        return false;
    };
    if version_is_older(version, bound) {
        return false;
    }
    let ceiling = if parts[0] > 0 {
        format!("{}.0.0", parts[0] + 1)
    } else {
        format!("0.{}.0", parts[1] + 1)
    };
    version_is_older(version, &ceiling)
}

fn tilde_matches(version: &str, bound: &str) -> bool {
    let Some(parts) = parse_semver_floor(bound.trim().trim_start_matches(['v', 'V'])) else {
        return false;
    };
    if version_is_older(version, bound) {
        return false;
    }
    let ceiling = format!("{}.{}.0", parts[0], parts[1] + 1);
    version_is_older(version, &ceiling)
}

/// A bare `18` is `18.x`, a bare `18.2` is `18.2.x`, and `18.2.1` is that exact release.
fn bare_version_matches(version: &str, bound: &str) -> bool {
    let bare = bound.trim().trim_start_matches(['v', 'V']);
    let Some(parts) = parse_semver_floor(bare) else {
        return false;
    };
    let written = bare.split(['-', '+']).next().unwrap_or(bare);
    let components = written.split('.').filter(|part| !part.is_empty()).count();
    if version_is_older(version, bound) {
        return false;
    }
    let ceiling = match components {
        1 => format!("{}.0.0", parts[0] + 1),
        2 => format!("{}.{}.0", parts[0], parts[1] + 1),
        _ => return versions_equal(version, bound),
    };
    version_is_older(version, &ceiling)
}

fn parse_semver_floor(raw: &str) -> Option<Vec<u64>> {
    let core = raw.split(['-', '+']).next()?.trim();
    if core.is_empty() || core.starts_with('*') || core.contains('x') || core.contains('X') {
        return None;
    }
    let mut parts = Vec::with_capacity(3);
    for segment in core.split('.') {
        let digits: String = segment.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            break;
        }
        parts.push(digits.parse().ok()?);
        if parts.len() == 3 {
            break;
        }
    }
    if parts.is_empty() {
        return None;
    }
    while parts.len() < 3 {
        parts.push(0);
    }
    Some(parts)
}

/// Version of the `node` this process would launch — the same one a runtime's
/// CLI gets, which is the whole point of the check.
pub fn node_version_on_path() -> Option<String> {
    let binary = crate::adapters::util::find_binary("node")?;
    let output = run_output(&binary, &["--version"], NODE_VERSION_PROBE_TIMEOUT).ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    extract_version(raw.trim())
}

/// Path to an installed npm package's `package.json`, by walking up from the
/// binary's directory until `node_modules/<package>` shows up.
pub fn package_json_for_binary(binary_name: &str, package_name: &str) -> Option<PathBuf> {
    let binary = crate::adapters::util::find_binary(binary_name)?;
    let mut dir = binary.parent()?;
    for _ in 0..4 {
        for candidate in [
            dir.join("node_modules")
                .join(package_name)
                .join("package.json"),
            dir.join("lib")
                .join("node_modules")
                .join(package_name)
                .join("package.json"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        dir = dir.parent()?;
    }
    None
}

/// Emit `node.engine` checks/facts for one runtime.
///
/// The floor comes from the installed package's `engines.node` when it declares
/// one; `fallback_minimum` covers packages that ship without an `engines` field
/// (`@deepseek-ai/dsh@0.1.5` is one) but still use APIs with a known Node floor.
/// Pass `None` for runtimes that also ship a native binary — a missing manifest
/// there means no Node is involved, so there is nothing to check.
///
/// Silent when no Node can be found at all: the runtime's own `binary.exists`
/// check already reports that.
pub fn probe_node_engine(
    runtime_id: &str,
    manifest: Option<&Path>,
    fallback_minimum: Option<&str>,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    let declared = manifest.and_then(read_engine_range);
    let floor = declared
        .as_deref()
        .and_then(minimum_from_range)
        .or_else(|| fallback_minimum.map(str::to_string));
    let Some(minimum) = floor else {
        return;
    };
    let Some(actual) = node_version_on_path() else {
        return;
    };
    let range = declared.unwrap_or_else(|| format!(">={minimum}"));

    facts.push(DiagnosticFact::new(
        format!("{runtime_id}.node.required"),
        minimum.clone(),
        SensitivityLevel::Public,
    ));
    facts.push(DiagnosticFact::new(
        format!("{runtime_id}.node.actual"),
        actual.clone(),
        SensitivityLevel::Public,
    ));
    facts.push(DiagnosticFact::new(
        format!("{runtime_id}.node.range"),
        range.clone(),
        SensitivityLevel::Public,
    ));

    let id = format!("{runtime_id}.node.engine");
    let (ok, message) = engine_verdict(&actual, &minimum, &range);
    checks.push(ProbeCheck::new(
        id,
        "Node.js version",
        if ok {
            ProbeStatus::Pass
        } else {
            ProbeStatus::Fail
        },
        if ok {
            ProbeSeverity::Info
        } else {
            ProbeSeverity::Error
        },
        message,
        SensitivityLevel::Public,
    ));
}

/// A floor-only check treats a hole (Node 25 for `>=24.16 <25 || >=26`) as fine.
fn engine_verdict(actual: &str, minimum: &str, range: &str) -> (bool, String) {
    if version_satisfies_range(actual, range) {
        return (true, format!("Node.js {actual} satisfies {range}"));
    }
    if version_is_older(actual, minimum) {
        return (
            false,
            format!(
                "Node.js {actual} is older than {minimum}, which this package requires \
                 ({range}); its CLI can exit without starting"
            ),
        );
    }
    (
        false,
        format!("Node.js {actual} is outside the range this package accepts ({range})"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_greater_or_equal_floor() {
        assert_eq!(minimum_from_range(">=24.9.0").as_deref(), Some("24.9.0"));
    }

    #[test]
    fn reads_caret_and_tilde_floors() {
        assert_eq!(minimum_from_range("^22.19.0").as_deref(), Some("22.19.0"));
        assert_eq!(minimum_from_range("~20.11").as_deref(), Some("20.11.0"));
    }

    #[test]
    fn bare_major_is_a_floor() {
        assert_eq!(minimum_from_range("18").as_deref(), Some("18.0.0"));
    }

    #[test]
    fn a_hole_in_the_range_is_not_a_pass() {
        let (ok, message) = engine_verdict("25.2.1", "24.16.0", ">=24.16.0 <25 || >=26.1.0");
        assert!(!ok);
        assert!(message.contains("outside the range"));
    }

    #[test]
    fn upper_bounds_do_not_set_the_floor() {
        assert_eq!(
            minimum_from_range(">=22.19.0 <25").as_deref(),
            Some("22.19.0")
        );
    }

    #[test]
    fn alternates_take_the_lowest_branch() {
        assert_eq!(
            minimum_from_range("^20.11.0 || >=22.19.0").as_deref(),
            Some("20.11.0")
        );
    }

    #[test]
    fn wildcards_declare_no_floor() {
        assert!(minimum_from_range("*").is_none());
        assert!(minimum_from_range("latest").is_none());
        assert!(minimum_from_range(">=x").is_none());
    }

    #[test]
    fn prerelease_is_compared_by_its_release_core() {
        assert_eq!(
            minimum_from_range(">=24.9.0-rc.1").as_deref(),
            Some("24.9.0")
        );
    }

    #[test]
    fn openclaw_range_rejects_node_22_and_the_25_hole() {
        let range = ">=24.16.0 <25 || >=26.1.0";
        assert!(!version_satisfies_range("22.19.0", range));
        assert!(!version_satisfies_range("v24.15.9", range));
        assert!(version_satisfies_range("24.16.0", range));
        assert!(version_satisfies_range("v24.22.1", range));
        assert!(!version_satisfies_range("25.0.0", range));
        assert!(!version_satisfies_range("25.2.1", range));
        assert!(!version_satisfies_range("26.0.0", range));
        assert!(version_satisfies_range("26.1.0", range));
        assert!(version_satisfies_range("26.12.1", range));
        assert!(version_satisfies_range(
            "24.22.1",
            ">= 24.16.0 < 25 || >= 26.1.0"
        ));
    }
}
