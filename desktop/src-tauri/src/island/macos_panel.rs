use super::*;

#[cfg(target_os = "macos")]
pub(super) struct OverlayPanel {
    host: usize,
    panel: *mut objc2_app_kit::NSPanel,
}

#[cfg(target_os = "macos")]
unsafe impl Send for OverlayPanel {}

#[cfg(target_os = "macos")]
pub(super) static OVERLAYS: Mutex<Vec<OverlayPanel>> = Mutex::new(Vec::new());

#[cfg(target_os = "macos")]
pub(super) fn lock_overlays() -> MutexGuard<'static, Vec<OverlayPanel>> {
    OVERLAYS.lock().unwrap_or_else(|err| err.into_inner())
}

/// The notch is a real panel. A normal window is dropped when another app
/// takes a fullscreen space, even at a high window level.
#[cfg(target_os = "macos")]
pub(super) fn overlay_target(host: &objc2_app_kit::NSWindow) -> &objc2_app_kit::NSWindow {
    let key = host as *const objc2_app_kit::NSWindow as usize;
    let guard = lock_overlays();
    if let Some(found) = guard.iter().find(|item| item.host == key) {
        if !found.panel.is_null() {
            return unsafe { &*found.panel.cast() };
        }
    }
    host
}

// A borderless panel refuses the keyboard by default. This one takes it
// without bringing the rest of the app forward.
#[cfg(target_os = "macos")]
objc2::define_class!(
    #[unsafe(super(objc2_app_kit::NSPanel, objc2_app_kit::NSWindow, objc2_app_kit::NSResponder, objc2::runtime::NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "AgentDoctorIslandPanel"]
    struct IslandPanel;

    impl IslandPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            false
        }
    }
);

#[cfg(target_os = "macos")]
pub(super) fn ensure_overlay_panel(host: &objc2_app_kit::NSWindow) -> *mut objc2_app_kit::NSPanel {
    use objc2::rc::Retained;
    use objc2::runtime::AnyClass;
    use objc2::{msg_send, MainThreadMarker};
    use objc2_app_kit::{NSPanel, NSView, NSWindow, NSWindowStyleMask};

    let key = host as *const NSWindow as usize;
    {
        let guard = lock_overlays();
        if let Some(found) = guard.iter().find(|item| item.host == key) {
            return found.panel;
        }
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return std::ptr::null_mut();
    };
    let custom: Retained<IslandPanel> =
        unsafe { msg_send![objc2::MainThreadOnly::alloc(mtm), init] };
    let panel: Retained<NSPanel> = Retained::into_super(custom);
    let panel_win: &NSWindow = unsafe { &*(&*panel as *const NSPanel as *const NSWindow) };
    panel.setFloatingPanel(true);
    panel.setBecomesKeyOnlyIfNeeded(false);
    panel.setWorksWhenModal(true);
    panel_win.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
    panel_win.setHidesOnDeactivate(false);
    panel_win.setCanHide(false);
    panel_win.setOpaque(false);
    panel_win.setHasShadow(false);
    panel_win.setMovable(false);
    panel_win.setAcceptsMouseMovedEvents(true);
    panel_win.setIgnoresMouseEvents(false);
    unsafe {
        if let Some(color_cls) = AnyClass::get(c"NSColor") {
            let color: *mut objc2::runtime::AnyObject = msg_send![color_cls, clearColor];
            let _: () = msg_send![panel_win, setBackgroundColor: color];
        }
    }
    if let Some(view) = host.contentView() {
        panel_win.setContentView(Some(&view));
        // Tao still asks the original window for a view. Leave it an empty one
        // so a later frame update does not abort.
        host.setContentView(Some(&NSView::new(mtm)));
    }
    // A freshly made panel starts at AppKit's default origin, the bottom-left
    // of the screen. Copy the host window's already-placed top frame before
    // this panel can be ordered front.
    panel_win.setFrame_display(host.frame(), false);
    host.orderOut(None);
    let ptr = Retained::into_raw(panel);
    lock_overlays().push(OverlayPanel {
        host: key,
        panel: ptr,
    });
    ptr
}

/// Toggle mouse-event pass-through and screen-capture exclusion on the macOS
/// overlay panel so the live computer-control HUD never blocks clicks or
/// pollutes verification screenshots.
#[cfg(target_os = "macos")]
pub(super) fn set_overlay_click_through(window: &tauri::WebviewWindow, click_through: bool) {
    use objc2::msg_send;
    use objc2_app_kit::NSWindow;

    let Ok(ptr) = window.ns_window() else {
        return;
    };
    if ptr.is_null() {
        return;
    }
    unsafe {
        let host: &NSWindow = &*ptr.cast();
        let target = overlay_target(host);
        target.setIgnoresMouseEvents(click_through);
        target.setAcceptsMouseMovedEvents(!click_through);
        // NSWindowSharingNone (0) while acting; NSWindowSharingReadOnly (1) normally.
        let sharing: isize = if click_through { 0 } else { 1 };
        let _: () = msg_send![target, setSharingType: sharing];
    }
}

/// The visible bar is the overlay panel. Hiding the Tauri window alone leaves it on screen.
#[cfg(target_os = "macos")]
pub(super) fn order_out_overlay(window: &tauri::WebviewWindow) {
    use objc2_app_kit::NSWindow;
    let Ok(ptr) = window.ns_window() else {
        return;
    };
    if ptr.is_null() {
        return;
    }
    unsafe {
        let host: &NSWindow = &*ptr.cast();
        overlay_target(host).orderOut(None);
    }
}

#[cfg(target_os = "macos")]
pub(super) fn order_front_without_activating(window: &tauri::WebviewWindow) -> bool {
    use objc2_app_kit::{NSScreenSaverWindowLevel, NSWindow, NSWindowCollectionBehavior};
    let Ok(ptr) = window.ns_window() else {
        return false;
    };
    if ptr.is_null() {
        return false;
    }
    unsafe {
        let host: &NSWindow = &*ptr.cast();
        let panel = ensure_overlay_panel(host);
        let ns: &NSWindow = if panel.is_null() {
            host
        } else {
            &*panel.cast()
        };
        ns.setHidesOnDeactivate(false);
        ns.setCanHide(false);
        ns.setLevel(NSScreenSaverWindowLevel);
        let behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::CanJoinAllApplications;
        ns.setCollectionBehavior(behavior);
        ns.orderFrontRegardless();
    }
    true
}

#[cfg(target_os = "macos")]
pub(super) fn watch_outside_clicks(app: &AppHandle) {
    use std::sync::Once;

    static START: Once = Once::new();
    let app = app.clone();
    START.call_once(move || {
        use std::ptr::NonNull;

        use block2::RcBlock;
        use objc2_app_kit::{NSEvent, NSEventMask};

        let mask = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
        let global_app = app.clone();
        let global = RcBlock::new(move |_event: NonNull<NSEvent>| {
            fold_if_click_is_outside(&global_app);
        });
        let _monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global);
        std::mem::forget(global);
        std::mem::forget(_monitor);

        let local_app = app;
        let local = RcBlock::new(move |event: NonNull<NSEvent>| {
            fold_if_click_is_outside(&local_app);
            event.as_ptr()
        });
        let _local = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) };
        std::mem::forget(local);
        std::mem::forget(_local);
    });
}

#[cfg(target_os = "macos")]
pub(super) fn fold_if_click_is_outside(app: &AppHandle) {
    use objc2_app_kit::NSEvent;

    let point = NSEvent::mouseLocation();
    let on_island = click_lands_on_island(point);
    let refresh = {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        // Keep the click-through computer HUD expanded when the user or agent
        // clicks anywhere underneath it.
        if guard.computer_hud
            && !pending_opens_card(guard.snapshot.pending.as_ref())
            && guard.shot_paths.is_empty()
        {
            return;
        }
        if on_island {
            let reopen = !guard.last_view.expanded;
            guard.folded = false;
            guard.opened = true;
            if reopen {
                guard.hovering = true;
            }
            reopen
        } else if guard.last_view.expanded {
            guard.hovering = false;
            guard.opened = false;
            guard.reading = false;
            guard.folded = true;
            true
        } else {
            false
        }
    };
    if !on_island && refresh {
        release_island_keyboard(app);
    }
    if refresh {
        apply(app);
    }
}

#[cfg(target_os = "macos")]
pub(super) static ISLAND_KEY_PANEL: AtomicUsize = AtomicUsize::new(0);

/// The panel takes the keyboard on its own. The app is never brought forward,
/// so the chat windows stay where they are.
#[cfg(target_os = "macos")]
pub(super) fn claim_island_keyboard(_app: &AppHandle) {
    use objc2_app_kit::NSEvent;

    let Some(panel) = panel_at(NSEvent::mouseLocation()) else {
        return;
    };
    ISLAND_KEY_PANEL.store(panel as usize, Ordering::SeqCst);
    let ns = unsafe { &*panel };
    if !ns.isKeyWindow() {
        ns.makeKeyWindow();
    }
}

#[cfg(target_os = "macos")]
pub(super) fn release_island_keyboard(_app: &AppHandle) {
    use objc2_app_kit::NSWindow;

    let ptr = ISLAND_KEY_PANEL.swap(0, Ordering::SeqCst);
    if ptr == 0 {
        return;
    }
    let ns = unsafe { &*(ptr as *mut NSWindow) };
    if ns.isKeyWindow() {
        ns.resignKeyWindow();
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn release_island_keyboard(_app: &AppHandle) {}

/// Focus the island window so the reply field can take IME input. The chip
/// stays NOACTIVATE while idle; only an explicit claim brings the keyboard.
///
/// Direct `SetForegroundWindow` instead of tao's `window.set_focus()`: tao
/// falls back to `SendInput` of Left-Alt when foreground lock refuses, which
/// drops a synthetic Alt into whatever window the person was typing in. A real
/// click on the reply field already handed us foreground permission, and when
/// Windows refuses an unattended claim we leave the active window alone.
#[cfg(windows)]
pub(super) fn claim_island_keyboard(app: &AppHandle) {
    use std::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    }

    let windows = island_windows(app);
    let target = windows
        .iter()
        .find(|window| window.is_visible().unwrap_or(false))
        .or_else(|| windows.first());
    let Some(window) = target else {
        return;
    };
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let raw = hwnd.0;
    remember_focus();
    unsafe {
        if GetForegroundWindow() != raw {
            let _ = SetForegroundWindow(raw);
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn panel_at(point: objc2_foundation::NSPoint) -> Option<*mut objc2_app_kit::NSWindow> {
    use objc2_app_kit::NSWindow;

    let guard = lock_overlays();
    for item in guard.iter() {
        if item.panel.is_null() {
            continue;
        }
        let ns = unsafe { &*item.panel.cast::<NSWindow>() };
        if !ns.isVisible() {
            continue;
        }
        let frame = ns.frame();
        let inside = point.x >= frame.origin.x
            && point.x < frame.origin.x + frame.size.width
            && point.y >= frame.origin.y
            && point.y < frame.origin.y + frame.size.height;
        if inside {
            return Some(item.panel.cast());
        }
    }
    None
}

#[cfg(target_os = "macos")]
pub(super) fn click_lands_on_island(point: objc2_foundation::NSPoint) -> bool {
    use objc2_app_kit::NSWindow;

    let guard = lock_overlays();
    for item in guard.iter() {
        if item.panel.is_null() {
            continue;
        }
        let ns = unsafe { &*item.panel.cast::<NSWindow>() };
        if !ns.isVisible() {
            continue;
        }
        let frame = ns.frame();
        let origin = frame.origin;
        let size = frame.size;
        let inside = point.x >= origin.x
            && point.x < origin.x + size.width
            && point.y >= origin.y
            && point.y < origin.y + size.height;
        if inside {
            return true;
        }
    }
    false
}
