use std::path::Path;

use crate::TextBox;

pub fn recognize_text(_path: &Path) -> (bool, String) {
    (false, String::new())
}

pub fn recognize_boxes(_path: &Path) -> Vec<TextBox> {
    Vec::new()
}
