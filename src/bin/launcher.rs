//! Minimal Start Menu search-alias launcher for RightType.
//!
//! Packaged under a filename containing Thai wrong-layout and transliteration
//! keywords so Windows 11 `shell:AppsFolder` indexes them in `System.Keywords`
//! while keeping the Start Menu shortcut's visible display name cleanly
//! `RightType`. Spawns the sibling `righttype` executable and exits immediately.

#![cfg_attr(all(windows, feature = "winos"), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Resolve the sibling `righttype` executable next to `launcher_exe`.
fn sibling_target(launcher_exe: &Path) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) {
        "righttype.exe"
    } else {
        "righttype"
    };
    Some(launcher_exe.parent()?.join(bin_name))
}

/// Spawn `target` asynchronously with `args`, setting its working directory to
/// `target`'s parent if available.
fn spawn_sibling(target: &Path, args: &[OsString]) -> std::io::Result<()> {
    let mut cmd = Command::new(target);
    cmd.args(args);
    if let Some(dir) = target.parent() {
        if !dir.as_os_str().is_empty() {
            cmd.current_dir(dir);
        }
    }
    cmd.spawn().map(|_| ())
}

fn main() -> ExitCode {
    let Ok(exe) = std::env::current_exe() else {
        return ExitCode::FAILURE;
    };
    let Some(target) = sibling_target(&exe) else {
        return ExitCode::FAILURE;
    };
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match spawn_sibling(&target, &args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_target_resolves_ascii_path() {
        let dir = PathBuf::from("apps").join("RightType");
        let launcher = dir.join("righttype-launcher.exe");
        let expected_name = if cfg!(windows) {
            "righttype.exe"
        } else {
            "righttype"
        };
        assert_eq!(sibling_target(&launcher), Some(dir.join(expected_name)));
    }

    #[test]
    fn sibling_target_resolves_thai_keyword_filename() {
        let dir = PathBuf::from("apps").join("RightType");
        let launcher = dir.join("righttype พรเ้ะะัยำ ฑรเ้ะธัยำ อมัีรร่แย ไรท์ไทป์.exe");
        let expected_name = if cfg!(windows) {
            "righttype.exe"
        } else {
            "righttype"
        };
        assert_eq!(sibling_target(&launcher), Some(dir.join(expected_name)));
    }

    #[test]
    fn spawn_sibling_errors_for_missing_binary() {
        let missing = std::env::temp_dir().join("righttype_nonexistent_binary_12345.exe");
        let err = spawn_sibling(&missing, &[]).expect_err("missing binary must fail");
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    }
}
