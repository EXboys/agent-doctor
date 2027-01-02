use std::fs;
use std::io;
use std::path::Path;

use agent_doctor_release::control_request_path;

pub fn read_cutover_request(root: &Path) -> io::Result<Option<String>> {
    let path = control_request_path(root);
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)?.trim().to_string();
    if text.is_empty() {
        return Ok(None);
    }
    Ok(Some(text))
}

pub fn clear_cutover_request(root: &Path) -> io::Result<()> {
    let path = control_request_path(root);
    if path.is_file() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn write_cutover_request(root: &Path, gen_id: &str) -> io::Result<()> {
    fs::create_dir_all(root)?;
    fs::write(control_request_path(root), gen_id)
}
