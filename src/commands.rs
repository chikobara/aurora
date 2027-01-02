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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Owner {
    pub source: &'static str,
    pub name: String,
}

fn valid_owner(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@._+-:".contains(&b))
}

// Debian's package database can retain /bin names on usrmerged systems.
// Only treat aliases as equivalent when their parent directories resolve alike.
fn path_aliases(path: &Path) -> Vec<PathBuf> {
    let mut paths = vec![path.to_owned()];
    for (from, to) in [
        ("/usr/bin", "/bin"),
        ("/bin", "/usr/bin"),
        ("/usr/sbin", "/sbin"),
        ("/sbin", "/usr/sbin"),
    ] {
        if path.parent() == Some(Path::new(from))
            && Path::new(from)
                .canonicalize()
                .ok()
                .zip(Path::new(to).canonicalize().ok())
                .is_some_and(|(a, b)| a == b)
            && let Some(name) = path.file_name()
        {
            paths.push(Path::new(to).join(name));
        }
    }
    paths
}

fn dpkg_owner(output: &str, paths: &[PathBuf]) -> Option<String> {
    let owners: std::collections::BTreeSet<_> = output
        .lines()
        .filter_map(|line| {
            let (owner, file) = line.rsplit_once(": ")?;
            (paths.iter().any(|p| p == Path::new(file)) && valid_owner(owner)).then_some(owner)
        })
        .collect();
    (owners.len() == 1).then(|| (*owners.first().unwrap()).to_owned())
}

fn output_for(program: &str, args: &[&str], paths: &[PathBuf]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .args(paths)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    // dpkg-query may return failure when one of the aliases is absent.
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn dpkg_owners(paths: &[PathBuf]) -> std::collections::HashMap<PathBuf, Owner> {
    let mut result = std::collections::HashMap::new();
    for batch in paths.chunks(64) {
        let aliases: Vec<_> = batch.iter().map(|p| path_aliases(p)).collect();
        let queries: Vec<_> = aliases.iter().flatten().cloned().collect();
        let Some(output) = output_for("/usr/bin/dpkg-query", &["-S", "--"], &queries) else {
            continue;
        };
        for (path, aliases) in batch.iter().zip(aliases) {
            if let Some(name) = dpkg_owner(&output, &aliases) {
                result.insert(
                    path.clone(),
                    Owner {
                        source: "dpkg",
                        name,
                    },
                );
            }
        }
    }
    result
}

pub(crate) fn owner_for(path: &Path) -> Option<Owner> {
    let paths = path_aliases(path);
    if Path::new("/var/lib/pacman/local").is_dir() {
        for p in &paths {
            let out = output_for("/usr/bin/pacman", &["-Qqo", "--"], std::slice::from_ref(p))?;
            let name = out.trim();
            if valid_owner(name) {
                return Some(Owner {
                    source: "pacman",
                    name: name.into(),
                });
            }
        }
    }
    if Path::new("/var/lib/dpkg/status").is_file() {
        let out = output_for("/usr/bin/dpkg-query", &["-S", "--"], &paths)?;
        if let Some(name) = dpkg_owner(&out, &paths) {
            return Some(Owner {
                source: "dpkg",
                name,
            });
        }
    }
    if Path::new("/usr/lib/sysimage/rpm").exists() || Path::new("/var/lib/rpm").exists() {
        for p in &paths {
            let out = output_for(
                "/usr/bin/rpm",
                &["-qf", "--qf", "%{NAME}.%{ARCH}\n", "--"],
                std::slice::from_ref(p),
            )?;
            let name = out.trim();
            if valid_owner(name) {
                return Some(Owner {
                    source: "dnf",
                    name: name.into(),
                });
            }
        }
    }
    None
}

fn package_owner(path: &Path) -> Option<String> {
    owner_for(path).map(|owner| owner.name)
}

/// Resolve an explicitly requested executable without invoking a shell.
pub fn resolve(command: &std::ffi::OsStr) -> Result<PathBuf> {
    let path = Path::new(command);
    let candidates: Vec<PathBuf> = if command.as_bytes().contains(&b'/') {
        vec![std::path::absolute(path)?]
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(path))
            .collect()
    };
    candidates
        .into_iter()
        .find(|p| p.is_file() && can_execute(p))
        .map(std::path::absolute)
        .transpose()?
        .context("Executable not found or unavailable")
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
    let mut visited = std::collections::HashSet::new();
    for dir in paths {
        let path = if dir.is_absolute() {
            dir.join(command)
        } else {
            cwd.join(dir).join(command)
        };
        // PATH can contain repeated directories or aliases of the same directory.
        // Preserve distinct executable links, while collapsing identical entries.
        let key = path
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .map(|p| p.join(command))
            .unwrap_or_else(|| path.clone());
        if !visited.insert(key) {
            continue;
        }
        if fs::symlink_metadata(&path).is_err() {
            continue;
        }
        let target = path.canonicalize().ok();
        let executable = fs::metadata(&path)
            .map(|m| m.is_file() && can_execute(&path))
            .unwrap_or(false);
        let first = executable && !found;
        found |= executable;
        let package = owner(&path).or_else(|| {
            target
                .as_ref()
                .filter(|target| *target != &path)
                .and_then(|target| owner(target))
        });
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
    fn deduplicates_directory_aliases_but_preserves_distinct_links() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        let alias = tmp.path().join("alias");
        let other = tmp.path().join("other");
        fs::create_dir(&real).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(real.join("tool"), b"file").unwrap();
        symlink(&real, &alias).unwrap();
        symlink(real.join("tool"), other.join("tool")).unwrap();
        let result = inspect_paths("tool", vec![real, alias, other], |_| None).unwrap();
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn rejects_paths() {
        assert!(inspect_paths("../tool", Vec::new(), |_| None).is_err());
        assert!(inspect_paths("", Vec::new(), |_| None).is_err());
    }

    #[test]
    fn dpkg_matches_exact_paths_and_rejects_ambiguous_owners() {
        let paths = vec![PathBuf::from("/bin/tool"), PathBuf::from("/usr/bin/tool")];
        assert_eq!(
            dpkg_owner("tool:amd64: /bin/tool\nother: /bin/tools", &paths).as_deref(),
            Some("tool:amd64")
        );
        assert_eq!(
            dpkg_owner("one: /bin/tool\ntwo: /usr/bin/tool", &paths),
            None
        );
        assert_eq!(dpkg_owner("one, two: /bin/tool", &paths), None);
    }
}
