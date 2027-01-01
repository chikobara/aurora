use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Serialize)]
pub struct Installation {
    pub path: PathBuf,
    /// Resolved absolute target, or None for a dangling/unresolvable link.
    pub target: Option<PathBuf>,
    pub executable: bool,
    /// The first executable found in PATH order.
    pub first: bool,
    pub owner: Option<String>,
}

// access(2) accounts for the current user's permissions and mount flags.
fn can_execute(path: &Path) -> bool {
    unsafe extern "C" {
        fn access(path: *const std::ffi::c_char, mode: std::ffi::c_int) -> std::ffi::c_int;
    }
    CString::new(path.as_os_str().as_bytes())
        .map(|p| unsafe { access(p.as_ptr(), 1) == 0 })
        .unwrap_or(false)
}

fn package_owner(path: &Path) -> Option<String> {
    let output = Command::new("/usr/bin/pacman")
        .args(["-Qqo", "--"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let owner = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if owner.is_empty() { None } else { Some(owner) }
}

fn inspect_paths<I, F>(command: &str, paths: I, owner: F) -> Result<Vec<Installation>>
where
    I: IntoIterator<Item = PathBuf>,
    F: Fn(&Path) -> Option<String>,
{
    if command.is_empty()
        || command == "."
        || command == ".."
        || command.contains('/')
        || command.contains('\0')
    {
        bail!("enter a command name without a path");
    }
    let cwd = std::env::current_dir().context("resolve current directory")?;
    let mut result = Vec::new();
    let mut found = false;
    for dir in paths {
        let path = if dir.is_absolute() {
            dir.join(command)
        } else {
            cwd.join(dir).join(command)
        };
        if fs::symlink_metadata(&path).is_err() {
            continue;
        }
        let target = path.canonicalize().ok();
        let executable = fs::metadata(&path)
            .map(|m| m.is_file() && can_execute(&path))
            .unwrap_or(false);
        let first = executable && !found;
        found |= executable;
        let package = owner(&path);
        result.push(Installation {
            path,
            target,
            executable,
            first,
            owner: package,
        });
    }
    Ok(result)
}

/// Inspect all existing PATH entries without executing the inspected command.
pub fn inspect(command: &str) -> Result<Vec<Installation>> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    inspect_paths(command, std::env::split_paths(&path), package_owner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn identifies_shadowing_and_broken_links() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs: Vec<_> = (0..4).map(|n| tmp.path().join(n.to_string())).collect();
        for dir in &dirs {
            fs::create_dir(dir).unwrap();
        }
        fs::write(dirs[0].join("tool"), b"not executable").unwrap();
        fs::set_permissions(dirs[0].join("tool"), fs::Permissions::from_mode(0o644)).unwrap();
        for dir in &dirs[1..3] {
            fs::write(dir.join("tool"), b"executable").unwrap();
            fs::set_permissions(dir.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        symlink("missing", dirs[3].join("tool")).unwrap();
        let result = inspect_paths("tool", dirs, |_| Some("example".into())).unwrap();
        assert_eq!(result.len(), 4);
        assert!(!result[0].executable);
        assert!(result[1].first);
        assert!(result[2].executable && !result[2].first);
        assert!(result[3].target.is_none() && !result[3].executable);
        assert_eq!(result[1].owner.as_deref(), Some("example"));
    }

    #[test]
    fn rejects_paths() {
        assert!(inspect_paths("../tool", Vec::new(), |_| None).is_err());
        assert!(inspect_paths("", Vec::new(), |_| None).is_err());
    }
}
