use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Emitter, Manager};

use crate::state::PromptSessionState;
use crate::windows::present_ask_window;

static QUIT_CONFIRMED: AtomicBool = AtomicBool::new(false);
static QUIT_PROMPT: AtomicBool = AtomicBool::new(false);

fn any_task_running(app: &AppHandle) -> bool {
    app.try_state::<PromptSessionState>()
        .map(|state| state.any_running())
        .unwrap_or(false)
}

pub(crate) fn quit_confirmed() -> bool {
    QUIT_CONFIRMED.load(Ordering::SeqCst)
}

/// Ask only when a turn is still running. Closing the chat window just hides it.
pub(crate) fn request_app_quit(app: &AppHandle) {
    if quit_confirmed() || !any_task_running(app) {
        QUIT_CONFIRMED.store(true, Ordering::SeqCst);
        app.exit(0);
        return;
    }
    QUIT_PROMPT.store(true, Ordering::SeqCst);
    present_ask_window(app);
    let _ = app.emit("ad-quit-while-running", ());
}

#[tauri::command]
pub fn quit_prompt_pending_command() -> bool {
    QUIT_PROMPT.load(Ordering::SeqCst)
}

#[tauri::command]
pub fn dismiss_quit_prompt_command() {
    QUIT_PROMPT.store(false, Ordering::SeqCst);
}

#[tauri::command]
pub fn confirm_app_quit_command(app: AppHandle) {
    QUIT_PROMPT.store(false, Ordering::SeqCst);
    QUIT_CONFIRMED.store(true, Ordering::SeqCst);
    app.exit(0);
}
