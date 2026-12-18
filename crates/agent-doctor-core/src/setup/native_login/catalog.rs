use super::*;

pub(super) fn account_menu(
    runtime_id: &str,
    logged_in: bool,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    if !logged_in {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let list = if runtime_id == CURSOR_ID {
        cursor_picker_list()
    } else if runtime_id == CODEX_ID {
        codex_catalog_list()
    } else if runtime_id == WORKBUDDY_ID {
        workbuddy_catalog_list()
    } else if runtime_id == ZCODE_ID {
        zcode_catalog_list()
    } else {
        crate::setup::load_account_models(runtime_id)
    };
    let Some(list) = list else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let aligned = list.labels.len() == list.models.len();
    let labels = if aligned { list.labels } else { Vec::new() };
    let sections = if aligned && list.sections.len() == list.models.len() {
        list.sections
    } else {
        Vec::new()
    };
    (list.models, labels, sections)
}

pub(super) static CURSOR_PICKER_REFRESH_FAILED: AtomicBool = AtomicBool::new(false);
pub(super) static CODEX_CATALOG_REFRESH_FAILED: AtomicBool = AtomicBool::new(false);

/// The ChatGPT catalog has a display name on each model. An older app-server
/// list does not. Replace that list once with the account's own catalog.
pub(super) fn codex_catalog_named(list: &crate::setup::AccountModelList) -> bool {
    !list.models.is_empty()
        && list.labels.len() == list.models.len()
        && list.labels.iter().any(|label| !label.trim().is_empty())
}

/// Prefer the model list this WorkBuddy sign-in saved. Refresh once when the
/// saved list is still the command-line help text.
pub(super) fn workbuddy_catalog_list() -> Option<crate::setup::AccountModelList> {
    let live = crate::setup::workbuddy_account_catalog();
    let saved = crate::setup::load_account_models(WORKBUDDY_ID);
    let Some(live) = live else {
        return saved;
    };
    let same = saved.as_ref().is_some_and(|list| {
        list.models == live.models && list.labels == live.labels && list.sections == live.sections
    });
    if same {
        return saved;
    }
    match crate::setup::refresh_account_models(WORKBUDDY_ID) {
        Ok(list) if !list.models.is_empty() => Some(list),
        _ => Some(live),
    }
}

/// Keep the cached ZCode model list in sync with `~/.zcode/v2/credentials.json`
/// and `zcode-builtin.json` so external CLI sign-ins and ZCode upgrades populate
/// the picker on scan without requiring manual `settings.db` edits.
pub(super) fn zcode_catalog_list() -> Option<crate::setup::AccountModelList> {
    let live = crate::setup::zcode_account_catalog();
    let saved = crate::setup::load_account_models(ZCODE_ID);
    let Some(live) = live else {
        return saved;
    };
    let same = saved.as_ref().is_some_and(|list| {
        list.models == live.models
            && list.default_model == live.default_model
            && list.labels == live.labels
            && list.sections == live.sections
    });
    if same {
        return saved;
    }
    if using_test_home() {
        return Some(live);
    }
    match crate::setup::refresh_account_models(ZCODE_ID) {
        Ok(list) if !list.models.is_empty() => Some(list),
        _ => Some(live),
    }
}

pub(super) fn codex_catalog_list() -> Option<crate::setup::AccountModelList> {
    let saved = crate::setup::load_account_models(CODEX_ID);
    if saved.as_ref().is_some_and(codex_catalog_named) {
        return saved;
    }
    if CODEX_CATALOG_REFRESH_FAILED.load(Ordering::Relaxed) {
        return saved;
    }
    match crate::setup::refresh_account_models(CODEX_ID) {
        Ok(list) => {
            if !codex_catalog_named(&list) {
                CODEX_CATALOG_REFRESH_FAILED.store(true, Ordering::Relaxed);
            }
            Some(list)
        }
        Err(_) => {
            CODEX_CATALOG_REFRESH_FAILED.store(true, Ordering::Relaxed);
            saved
        }
    }
}

/// The saved Cursor list used to be every model. Replace it once with the
/// short list the Cursor client shows.
pub(super) fn cursor_menu_grouped(list: &crate::setup::AccountModelList) -> bool {
    list.picker
        && list.sections.len() == list.models.len()
        && list
            .sections
            .iter()
            .any(|section| section == "cursor" || section == "other")
}

pub(super) fn cursor_picker_list() -> Option<crate::setup::AccountModelList> {
    let saved = crate::setup::load_account_models(CURSOR_ID);
    if saved.as_ref().is_some_and(cursor_menu_grouped) {
        return saved;
    }
    if CURSOR_PICKER_REFRESH_FAILED.load(Ordering::Relaxed) {
        return saved;
    }
    match crate::setup::refresh_account_models(CURSOR_ID) {
        Ok(list) => {
            if !cursor_menu_grouped(&list) {
                CURSOR_PICKER_REFRESH_FAILED.store(true, Ordering::Relaxed);
            }
            Some(list)
        }
        Err(_) => {
            CURSOR_PICKER_REFRESH_FAILED.store(true, Ordering::Relaxed);
            saved
        }
    }
}
