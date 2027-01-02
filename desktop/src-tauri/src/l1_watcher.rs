//! Debounced filesystem watcher for L1 customization assets.

use agent_doctor_core::l1_reload::{
    l1_watch_roots, validate_l1_path, L1AssetKind, L1ValidateOutcome,
};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, Debouncer};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

pub const L1_RELOAD_EVENT: &str = "l1-assets-reloaded";
pub const L1_RELOAD_ERROR_EVENT: &str = "l1-assets-reload-error";

struct WatcherState {
    _debouncer: Debouncer<RecommendedWatcher>,
}

static WATCHER: Mutex<Option<WatcherState>> = Mutex::new(None);

pub fn spawn_l1_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        if let Err(err) = run_watcher(app) {
            eprintln!("[l1-watcher] not started: {err}");
        }
    });
}

pub fn reload_l1_paths_now(app: &AppHandle, paths: &[PathBuf]) {
    for path in paths {
        dispatch_l1_path(app, path);
    }
}

fn run_watcher(app: AppHandle) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let app_for_events = app.clone();
    let mut debouncer = new_debouncer(
        Duration::from_millis(350),
        move |result: DebounceEventResult| match result {
            Ok(events) => {
                for event in events {
                    dispatch_l1_path(&app_for_events, &event.path);
                }
            }
            Err(err) => eprintln!("[l1-watcher] debounce error: {err}"),
        },
    )?;

    for root in l1_watch_roots() {
        let mode = if root.recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        if root.path.is_dir() {
            debouncer.watcher().watch(&root.path, mode)?;
        } else if let Some(parent) = root.path.parent() {
            if parent.is_dir() {
                debouncer
                    .watcher()
                    .watch(parent, RecursiveMode::NonRecursive)?;
            }
        }
    }

    let _ = WATCHER.lock().map(|mut slot| {
        *slot = Some(WatcherState {
            _debouncer: debouncer,
        });
    });
    std::thread::park();
    Ok(())
}

fn dispatch_l1_path(app: &AppHandle, path: &Path) {
    match validate_l1_path(path) {
        L1ValidateOutcome::Ignored => {}
        L1ValidateOutcome::Failed(err) => {
            let _ = app.emit(
                L1_RELOAD_ERROR_EVENT,
                serde_json::json!({
                    "path": err.path.to_string_lossy(),
                    "message": err.message,
                }),
            );
        }
        L1ValidateOutcome::Ok { kind, path } => {
            let label = kind_label(kind);
            let _ = app.emit(
                L1_RELOAD_EVENT,
                serde_json::json!({
                    "kind": label,
                    "path": path.to_string_lossy(),
                }),
            );
        }
    }
}

fn kind_label(kind: L1AssetKind) -> &'static str {
    match kind {
        L1AssetKind::UiManifest => "manifest",
        L1AssetKind::UserCss => "user_css",
        L1AssetKind::CustomCommand => "commands",
        L1AssetKind::Skill => "skills",
    }
}
