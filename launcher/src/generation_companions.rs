//! Copy CLI / MCP / exec-host companions into an immutable release generation.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;

/// One companion file name inside `releases/<gen-id>/`.
struct CompanionSpec {
    gen_filename: &'static str,
    /// Basenames to look for under `target/release/` (first match wins).
    release_candidates: &'static [&'static str],
}

fn companion_specs() -> &'static [CompanionSpec] {
    #[cfg(windows)]
    {
        &[
            CompanionSpec {
                gen_filename: "agent-doctor-cli.exe",
                release_candidates: &["agent-doctor.exe", "agent-doctor-cli.exe"],
            },
            CompanionSpec {
                gen_filename: "agent-doctor-mcp.exe",
                release_candidates: &["agent-doctor-mcp.exe"],
            },
            CompanionSpec {
                gen_filename: "agent-doctor-exec-host.exe",
                release_candidates: &["agent-doctor-exec-host.exe"],
            },
        ]
    }
    #[cfg(not(windows))]
    {
        &[
            CompanionSpec {
                gen_filename: "agent-doctor-cli",
                release_candidates: &["agent-doctor", "agent-doctor-cli"],
            },
            CompanionSpec {
                gen_filename: "agent-doctor-mcp",
                release_candidates: &["agent-doctor-mcp"],
            },
            CompanionSpec {
                gen_filename: "agent-doctor-exec-host",
                release_candidates: &["agent-doctor-exec-host"],
            },
        ]
    }
}

/// `cargo build` arguments to produce desktop + companion binaries for publish.
pub fn companion_release_build_args() -> &'static [&'static str] {
    &[
        "build",
        "--release",
        "-p",
        "agent-doctor-desktop",
        "-p",
        "agent-doctor",
        "-p",
        "agent-doctor-exec-host",
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageCompanionsReport {
    pub copied: Vec<String>,
}

pub fn stage_companion_binaries(repo: &Path, gen_dir: &Path) -> io::Result<StageCompanionsReport> {
    stage_companion_binaries_near(repo, gen_dir, None)
}

pub fn stage_companion_binaries_near(
    repo: &Path,
    gen_dir: &Path,
    near_desktop_binary: Option<&Path>,
) -> io::Result<StageCompanionsReport> {
    let release_dir = repo.join("target").join("release");
    let resources_dir = repo.join("desktop").join("src-tauri").join("resources");
    let binary_dir = near_desktop_binary.and_then(|p| p.parent());
    let mut copied = Vec::new();
    for spec in companion_specs() {
        let Some(src) = find_companion_source(&release_dir, &resources_dir, binary_dir, spec)
        else {
            continue;
        };
        let dest = gen_dir.join(spec.gen_filename);
        fs::copy(&src, &dest)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o755));
        }
        codesign_macos_binary_if_configured(&dest)?;
        copied.push(spec.gen_filename.to_string());
    }
    Ok(StageCompanionsReport { copied })
}

fn find_companion_source(
    release_dir: &Path,
    resources_dir: &Path,
    binary_dir: Option<&Path>,
    spec: &CompanionSpec,
) -> Option<PathBuf> {
    if let Some(dir) = binary_dir {
        for name in spec.release_candidates {
            let path = dir.join(name);
            if path.is_file() {
                return Some(path);
            }
        }
        let beside = dir.join(spec.gen_filename);
        if beside.is_file() {
            return Some(beside);
        }
    }
    for name in spec.release_candidates {
        let path = release_dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    let bundled = resources_dir.join(spec.gen_filename);
    if bundled.is_file() {
        return Some(bundled);
    }
    None
}

/// Match `desktop/scripts/prebuild-cli.sh`: sign staged resource binaries for notarization.
pub(crate) fn codesign_macos_binary_if_configured(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let Some(identity) = std::env::var_os("APPLE_SIGNING_IDENTITY") else {
            return Ok(());
        };
        if identity.is_empty() {
            return Ok(());
        }
        let status = Command::new("codesign")
            .arg("--force")
            .arg("--sign")
            .arg(identity)
            .arg("--options")
            .arg("runtime")
            .arg("--timestamp")
            .arg(path)
            .status()?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "codesign failed for {}",
                path.display()
            )));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_fake_binary(dir: &Path, name: &str, body: &[u8]) {
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn stages_from_target_release_and_skips_absent_optional() {
        let repo = tempfile::tempdir().unwrap();
        let release = repo.path().join("target").join("release");
        #[cfg(windows)]
        write_fake_binary(&release, "agent-doctor.exe", b"cli");
        #[cfg(not(windows))]
        write_fake_binary(&release, "agent-doctor", b"cli");

        let gen = tempfile::tempdir().unwrap();
        let report = stage_companion_binaries(repo.path(), gen.path()).unwrap();
        assert_eq!(
            report.copied,
            vec![companion_specs()[0].gen_filename.to_string()]
        );
        assert!(gen.path().join(companion_specs()[0].gen_filename).is_file());
        for spec in companion_specs().iter().skip(1) {
            assert!(!gen.path().join(spec.gen_filename).exists());
        }
    }

    #[test]
    fn prefers_target_release_over_resources() {
        let repo = tempfile::tempdir().unwrap();
        let release = repo.path().join("target").join("release");
        let resources = repo
            .path()
            .join("desktop")
            .join("src-tauri")
            .join("resources");
        #[cfg(windows)]
        {
            write_fake_binary(&release, "agent-doctor.exe", b"from-release");
            write_fake_binary(&resources, "agent-doctor-cli.exe", b"from-resources");
        }
        #[cfg(not(windows))]
        {
            write_fake_binary(&release, "agent-doctor", b"from-release");
            write_fake_binary(&resources, "agent-doctor-cli", b"from-resources");
        }

        let gen = tempfile::tempdir().unwrap();
        stage_companion_binaries(repo.path(), gen.path()).unwrap();
        let dest = gen.path().join(companion_specs()[0].gen_filename);
        let bytes = fs::read(dest).unwrap();
        assert_eq!(bytes, b"from-release");
    }

    #[test]
    fn falls_back_to_resources_when_release_missing() {
        let repo = tempfile::tempdir().unwrap();
        let resources = repo
            .path()
            .join("desktop")
            .join("src-tauri")
            .join("resources");
        #[cfg(windows)]
        write_fake_binary(&resources, "agent-doctor-cli.exe", b"from-resources");
        #[cfg(not(windows))]
        write_fake_binary(&resources, "agent-doctor-cli", b"from-resources");

        let gen = tempfile::tempdir().unwrap();
        let report = stage_companion_binaries(repo.path(), gen.path()).unwrap();
        assert_eq!(report.copied.len(), 1);
        assert_eq!(
            fs::read(gen.path().join(companion_specs()[0].gen_filename)).unwrap(),
            b"from-resources"
        );
    }

    #[test]
    fn companion_release_build_includes_desktop_and_cli_packages() {
        let args = companion_release_build_args();
        assert!(args.contains(&"-p"));
        assert!(args.windows(2).any(|w| w == ["-p", "agent-doctor-desktop"]));
        assert!(args.windows(2).any(|w| w == ["-p", "agent-doctor"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["-p", "agent-doctor-exec-host"]));
    }

    #[test]
    fn prefers_companions_beside_supplied_desktop_binary() {
        let repo = tempfile::tempdir().unwrap();
        let bundle_dir = repo.path().join("bundle-dir");
        fs::create_dir_all(&bundle_dir).unwrap();
        write_fake_binary(&bundle_dir, "agent-doctor-desktop", b"desk");
        #[cfg(not(windows))]
        write_fake_binary(&bundle_dir, "agent-doctor-exec-host", b"host-beside");
        #[cfg(windows)]
        write_fake_binary(&bundle_dir, "agent-doctor-exec-host.exe", b"host-beside");

        let gen = tempfile::tempdir().unwrap();
        let desktop = bundle_dir.join("agent-doctor-desktop");
        stage_companion_binaries_near(repo.path(), gen.path(), Some(&desktop)).unwrap();
        #[cfg(not(windows))]
        {
            assert_eq!(
                fs::read(gen.path().join("agent-doctor-exec-host")).unwrap(),
                b"host-beside"
            );
        }
    }

    #[test]
    fn copies_multiple_companions_when_built() {
        let repo = tempfile::tempdir().unwrap();
        let release = repo.path().join("target").join("release");
        #[cfg(windows)]
        {
            write_fake_binary(&release, "agent-doctor.exe", b"cli");
            write_fake_binary(&release, "agent-doctor-mcp.exe", b"mcp");
            write_fake_binary(&release, "agent-doctor-exec-host.exe", b"host");
        }
        #[cfg(not(windows))]
        {
            write_fake_binary(&release, "agent-doctor", b"cli");
            write_fake_binary(&release, "agent-doctor-exec-host", b"host");
        }

        let gen = tempfile::tempdir().unwrap();
        let report = stage_companion_binaries(repo.path(), gen.path()).unwrap();
        #[cfg(windows)]
        assert_eq!(report.copied.len(), 3);
        #[cfg(not(windows))]
        assert_eq!(report.copied.len(), 2);
    }
}
