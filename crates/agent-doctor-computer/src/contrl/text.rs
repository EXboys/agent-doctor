//! Type into the focused place, or write one control's value.
//!
//! Reference: trycua/cua `platform-macos` `tools/type_text.rs` and `set_value`.

pub fn type_text(text: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        super::mac::type_text(text)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
        Err("这台电脑暂不支持操作屏幕（目前支持 macOS 与 Windows）。".into())
    }
}

pub fn set_value_in(
    app: &str,
    window_id: Option<u32>,
    label: &str,
    text: &str,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        super::mac::set_value_in(app, window_id, label, text)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, window_id, label, text);
        Err("这台电脑暂不支持操作屏幕（目前支持 macOS 与 Windows）。".into())
    }
}
