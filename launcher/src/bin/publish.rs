//! Stage a new desktop release generation and request launcher cutover.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_doctor_launcher::child::run_smoke_test;
use agent_doctor_launcher::cutover::write_cutover_request;
use agent_doctor_launcher::desktop_exe::{
    desktop_exe_in_generation, desktop_exe_name, launcher_exe_name,
};
use agent_doctor_launcher::generation_companions::{
    companion_release_build_args, stage_companion_binaries_near,
};
use agent_doctor_launcher::pid::launcher_is_running;
use agent_doctor_launcher::state_flow::set_pending;
use agent_doctor_release::{
    effective_release_root, generation_dir, prune_generations, read_current, write_current_atomic,
    write_desktop_quit_request, GenerationRef, DEFAULT_RETAIN_EXTRA,
};

fn main() {
    if let Err(err) = run() {
        eprintln!("agent-doctor-publish: {err}");
        std::process::exit(1);
    }
}

struct PublishOptions {
    binary: Option<PathBuf>,
    skip_build: bool,
}

fn run() -> io::Result<()> {
    let opts = parse_publish_args(std::env::args().skip(1))?;
    let root = effective_release_root()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "could not resolve release root"))?;
    let repo = std::env::current_dir()?;
    let gen_id = new_generation_id();
    let gen_dir = generation_dir(&root, &gen_id);
    fs::create_dir_all(&gen_dir)?;

    if !opts.skip_build {
        build_desktop_and_companions(&repo)?;
    }
    let desktop_src = resolve_desktop_source(&repo, &opts)?;
    if !desktop_src.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("desktop binary not found: {}", desktop_src.display()),
        ));
    }
    fs::copy(&desktop_src, desktop_exe_in_generation(&gen_dir))?;
    let companions = stage_companion_binaries_near(&repo, &gen_dir, Some(&desktop_src))?;
    if !companions.copied.is_empty() {
        println!(
            "staged companion binaries: {}",
            companions.copied.join(", ")
        );
    }
    write_metadata(&gen_dir, &gen_id)?;

    let smoke = run_smoke_test(&root, &gen_id)?;
    if smoke != 0 {
        fs::remove_dir_all(&gen_dir)?;
        return Err(io::Error::other(format!(
            "--smoke-test failed with exit code {smoke}"
        )));
    }

    set_pending(&root, &gen_id)?;
    let mut state = read_current(&root)?;
    if state.active.is_none() {
        state.active = Some(gen_id.clone());
        state.lkg = Some(gen_id.clone());
        state.pending = None;
        write_current_atomic(&root, &state)?;
        println!("staged generation {gen_id} (initial active release)");
    } else if launcher_is_running(&root) {
        write_cutover_request(&root, &gen_id)?;
        let _ = write_desktop_quit_request(&root);
        println!("staged generation {gen_id}; live cutover requested from running launcher");
    } else {
        println!(
            "staged generation {gen_id} as pending; start Agent Doctor (launcher) to activate"
        );
        if let Some(launcher) = resolve_launcher_binary() {
            if spawn_detached_launcher(&launcher).is_ok() {
                println!("started launcher in background for cutover (requested running desktop to exit)");
            }
        }
    }

    let _ = prune_generations(&root, &read_current(&root)?, DEFAULT_RETAIN_EXTRA)?;
    Ok(())
}

fn parse_publish_args<I>(args: I) -> io::Result<PublishOptions>
where
    I: IntoIterator<Item = String>,
{
    let mut binary = None;
    let mut skip_build = false;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--binary" => {
                let path = iter.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "--binary requires a path")
                })?;
                binary = Some(PathBuf::from(path));
            }
            "--skip-build" => skip_build = true,
            other if other.starts_with("-") => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown option: {other}"),
                ));
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unexpected argument: {arg}"),
                ));
            }
        }
    }
    Ok(PublishOptions { binary, skip_build })
}

fn resolve_desktop_source(repo: &Path, opts: &PublishOptions) -> io::Result<PathBuf> {
    if let Some(path) = &opts.binary {
        return Ok(path.clone());
    }
    Ok(built_desktop_path(repo))
}

fn resolve_launcher_binary() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("AGENT_DOCTOR_LAUNCHER_BIN") {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(launcher_exe_name());
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    None
}

fn spawn_detached_launcher(launcher: &Path) -> io::Result<()> {
    Command::new(launcher)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

fn build_desktop_and_companions(repo: &Path) -> io::Result<()> {
    let frontend = Command::new("npm")
        .args(["run", "build"])
        .current_dir(repo.join("desktop"))
        .status()?;
    if !frontend.success() {
        return Err(io::Error::other("desktop frontend build failed"));
    }
    let mut rust = Command::new("cargo");
    rust.args(companion_release_build_args()).current_dir(repo);
    if !rust.status()?.success() {
        return Err(io::Error::other("cargo build failed"));
    }
    Ok(())
}

fn built_desktop_path(repo: &Path) -> PathBuf {
    repo.join("target").join("release").join(desktop_exe_name())
}

fn new_generation_id() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("gen-{secs}-{}", std::process::id())
}

fn write_metadata(gen_dir: &Path, gen_id: &str) -> io::Result<()> {
    let commit = git_short_head().unwrap_or_default();
    let meta = GenerationRef {
        id: gen_id.to_string(),
        commit: if commit.is_empty() {
            None
        } else {
            Some(commit)
        },
        built_at: Some(format_timestamp()),
    };
    let json = serde_json::to_string_pretty(&meta)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(gen_dir.join("generation.json"), json)
}

fn git_short_head() -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    Some(text.trim().to_string())
}

fn format_timestamp() -> String {
    format!(
        "{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_binary_and_skip_build() {
        let opts = parse_publish_args([
            "--binary".to_string(),
            "/tmp/desk".to_string(),
            "--skip-build".to_string(),
        ])
        .unwrap();
        assert_eq!(opts.binary, Some(PathBuf::from("/tmp/desk")));
        assert!(opts.skip_build);
    }

    #[test]
    fn empty_args_default_options() {
        let opts = parse_publish_args(std::iter::empty::<String>()).unwrap();
        assert!(opts.binary.is_none());
        assert!(!opts.skip_build);
    }
}
