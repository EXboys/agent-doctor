use std::fs;

use super::*;

fn tiny_dist(dir: &std::path::Path) {
    fs::create_dir_all(dir.join("assets")).unwrap();
    for page in REQUIRED_HTML_PAGES {
        fs::write(dir.join(page), "<!DOCTYPE html><html></html>\n").unwrap();
    }
}

#[test]
fn validate_accepts_minimal_dist() {
    let tmp = tempfile::tempdir().unwrap();
    tiny_dist(tmp.path());
    let v = validate_frontend_bundle(tmp.path());
    assert!(v.ok, "{:?}", v.errors);
}

#[test]
fn validate_rejects_missing_index() {
    let tmp = tempfile::tempdir().unwrap();
    tiny_dist(tmp.path());
    fs::remove_file(tmp.path().join("index.html")).unwrap();
    let v = validate_frontend_bundle(tmp.path());
    assert!(!v.ok);
}

#[test]
fn publish_and_current_round_trip() {
    let home = tempfile::tempdir().unwrap();
    let dist = tempfile::tempdir().unwrap();
    tiny_dist(dist.path());
    let published = publish_frontend_dist(home.path(), dist.path()).unwrap();
    let state = read_frontend_current(home.path()).unwrap();
    assert_eq!(
        state.active.as_deref(),
        Some(published.generation_id.as_str())
    );
    assert!(frontend_generation_dir(home.path(), &published.generation_id).is_dir());
}

#[test]
fn atomic_current_write_twice() {
    let home = tempfile::tempdir().unwrap();
    write_frontend_current_atomic(
        home.path(),
        &FrontendCurrentState {
            active: Some("a".into()),
            lkg: Some("a".into()),
        },
    )
    .unwrap();
    write_frontend_current_atomic(
        home.path(),
        &FrontendCurrentState {
            active: Some("b".into()),
            lkg: Some("a".into()),
        },
    )
    .unwrap();
    let loaded = read_frontend_current(home.path()).unwrap();
    assert_eq!(loaded.active.as_deref(), Some("b"));
    assert_eq!(loaded.lkg.as_deref(), Some("a"));
}

#[test]
fn rollback_to_lkg_falls_back_when_lkg_missing_on_disk() {
    let home = tempfile::tempdir().unwrap();
    write_frontend_current_atomic(
        home.path(),
        &FrontendCurrentState {
            active: Some("gone".into()),
            lkg: Some("gone".into()),
        },
    )
    .unwrap();
    let state = rollback_frontend_to_lkg(home.path()).unwrap();
    assert!(state.active.is_none());
}

#[test]
fn clear_staged_clears_active() {
    let home = tempfile::tempdir().unwrap();
    write_frontend_current_atomic(
        home.path(),
        &FrontendCurrentState {
            active: Some("x".into()),
            lkg: Some("x".into()),
        },
    )
    .unwrap();
    let state = clear_staged_frontend(home.path()).unwrap();
    assert!(state.active.is_none());
    assert_eq!(state.lkg.as_deref(), Some("x"));
}

#[test]
fn prune_keeps_active_and_lkg() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(frontend_releases_dir(home.path())).unwrap();
    for id in ["keep-a", "keep-b", "drop-c"] {
        fs::create_dir_all(frontend_generation_dir(home.path(), id)).unwrap();
    }
    let state = FrontendCurrentState {
        active: Some("keep-a".into()),
        lkg: Some("keep-b".into()),
    };
    let report = prune_frontend_generations(home.path(), &state, 0).unwrap();
    assert!(report.removed.contains(&"drop-c".to_string()));
    assert!(!report
        .removed
        .iter()
        .any(|id| id == "keep-a" || id == "keep-b"));
}
