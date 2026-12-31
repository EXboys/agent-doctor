//! Transparent native chrome for the side dock.

#[cfg(target_os = "macos")]
pub(in crate::dock) fn clear_native(window: &tauri::WebviewWindow) {
    use objc2::{
        msg_send,
        runtime::{AnyClass, AnyObject, Bool},
        sel,
    };

    unsafe fn clear_layer(view: *mut AnyObject, clear: *mut AnyObject) {
        if view.is_null() || clear.is_null() {
            return;
        }
        let cg: *mut std::ffi::c_void = msg_send![clear, CGColor];
        let layer: *mut AnyObject = msg_send![view, layer];
        if !layer.is_null() {
            let _: () = msg_send![layer, setBackgroundColor: cg];
        }
    }

    let _ = window.set_shadow(false);
    unsafe {
        let clear: *mut AnyObject = match AnyClass::get(c"NSColor") {
            Some(cls) => msg_send![cls, clearColor],
            None => std::ptr::null_mut(),
        };
        if let Ok(ptr) = window.ns_window() {
            if !ptr.is_null() {
                let ns: &objc2_app_kit::NSWindow = &*ptr.cast();
                ns.setOpaque(false);
                ns.setHasShadow(false);
                if !clear.is_null() {
                    let _: () = msg_send![ns, setBackgroundColor: clear];
                }
                if let Some(view) = ns.contentView() {
                    let ptr = objc2::rc::Retained::as_ptr(&view) as *mut AnyObject;
                    clear_layer(ptr, clear);
                }
                let _: () = msg_send![ns, invalidateShadow];
            }
        }
    }

    let _ = window.with_webview(|platform| unsafe {
        let web = platform.inner() as *mut AnyObject;
        if web.is_null() {
            return;
        }
        let clear: *mut AnyObject = match AnyClass::get(c"NSColor") {
            Some(cls) => msg_send![cls, clearColor],
            None => std::ptr::null_mut(),
        };
        let responds: Bool = msg_send![web, respondsToSelector: sel!(setDrawsBackground:)];
        if responds.as_bool() {
            let _: () = msg_send![web, setDrawsBackground: Bool::NO];
        }
        let under: Bool = msg_send![web, respondsToSelector: sel!(setUnderPageBackgroundColor:)];
        if under.as_bool() && !clear.is_null() {
            let _: () = msg_send![web, setUnderPageBackgroundColor: clear];
        }
        clear_layer(web, clear);
    });
}

#[cfg(not(target_os = "macos"))]
pub(in crate::dock) fn clear_native(window: &tauri::WebviewWindow) {
    let _ = window.set_shadow(false);
}
