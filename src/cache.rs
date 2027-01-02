//! Read-only review of known cache locations. Sizes are logical file bytes.
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::HashSet;
use std::ffi::{CString, OsStr};
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

const MAX_THUMBNAIL_ENTRIES: usize = 100_000;
const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, Serialize)]
pub struct CacheEntry {
    pub path: PathBuf,
    pub bytes: u64,
    pub reason: String,
}

#[derive(Debug, Default, Serialize)]
pub struct CacheReport {
    pub entries: Vec<CacheEntry>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy)]
enum Kind {
    Cache,
    Pacman,
    Deb,
    Rpm,
}

impl Kind {
    fn accepts(self, name: &OsStr) -> bool {
        let n = name.to_string_lossy();
        match self {
            Self::Cache => true,
            Self::Pacman => [
                ".pkg.tar",
                ".pkg.tar.zst",
                ".pkg.tar.xz",
                ".pkg.tar.gz",
                ".pkg.tar.bz2",
                ".pkg.tar.lz4",
            ]
            .iter()
            .any(|suffix| n.ends_with(suffix)),
            Self::Deb => n.ends_with(".deb"),
            Self::Rpm => n.ends_with(".rpm"),
        }
    }
}

fn fd(raw: libc::c_int) -> std::io::Result<OwnedFd> {
    if raw < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(raw) })
    }
}

fn open_at(parent: &OwnedFd, name: &OsStr, flags: libc::c_int) -> std::io::Result<OwnedFd> {
    let name = CString::new(name.as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    fd(unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    })
}

// Walk every component without following symlinks, including ancestors.
fn open_dir(path: &Path) -> Result<OwnedFd> {
    if !path.is_absolute() {
        bail!("absolute cache path required");
    }
    let slash = c"/";
    let mut dir = fd(unsafe {
        libc::open(
            slash.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    })?;
    for part in path.components() {
        match part {
            Component::RootDir => (),
            Component::Normal(name) => {
                dir = open_at(&dir, name, libc::O_RDONLY | libc::O_DIRECTORY)?
            }
            _ => bail!("non-canonical cache path"),
        }
    }
    Ok(dir)
}

#[derive(Default)]
struct Walk {
    seen: HashSet<(u64, u64)>,
    limited: bool,
    errors: usize,
}

impl Walk {
    fn directory(&mut self, dir: &OwnedFd, device: u64, depth: usize, kind: Kind) -> Result<u64> {
        if depth > MAX_DEPTH {
            self.limited = true;
            return Ok(0);
        }
        let mut bytes = 0u64;
        // The proc fd link points to the already-open directory, not an
        // attacker-controlled path. Children are opened relative to its fd.
        let entries = std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))?;
        for entry in entries {
            let name = match entry {
                Ok(e) => e.file_name(),
                Err(_) => {
                    self.errors += 1;
                    continue;
                }
            };
            let child = match open_at(dir, &name, libc::O_PATH) {
                Ok(f) => f,
                Err(_) => {
                    self.errors += 1;
                    continue;
                }
            };
            let file = File::from(child);
            let meta = match file.metadata() {
                Ok(m) => m,
                Err(_) => {
                    self.errors += 1;
                    continue;
                }
            };
            if meta.dev() != device {
                continue;
            }
            if meta.is_dir() {
                if !self.seen.insert((meta.dev(), meta.ino())) {
                    continue;
                }
                match open_at(dir, &name, libc::O_RDONLY | libc::O_DIRECTORY) {
                    Ok(subdir) => {
                        // Verify the directory still identifies the inspected inode.
                        let submeta = File::from(subdir.try_clone()?).metadata()?;
                        if submeta.dev() != meta.dev() || submeta.ino() != meta.ino() {
                            self.errors += 1;
                            continue;
                        }
                        match self.directory(&subdir, device, depth + 1, kind) {
                            Ok(n) => bytes = bytes.saturating_add(n),
                            Err(_) => self.errors += 1,
                        }
                    }
                    Err(_) => self.errors += 1,
                }
            } else if meta.is_file()
                && kind.accepts(&name)
                && (meta.nlink() == 1 || self.seen.insert((meta.dev(), meta.ino())))
            {
                bytes = bytes.saturating_add(meta.len());
            }
        }
        Ok(bytes)
    }
}

fn review_roots(roots: Vec<(PathBuf, Kind, &'static str)>) -> CacheReport {
    let mut report = CacheReport::default();
    let mut walk = Walk::default();
    for (path, kind, reason) in roots {
        // Keep directory and multiply-linked file identities across roots.
        walk.limited = false;
        walk.errors = 0;
        let dir = match open_dir(&path) {
            Ok(dir) => dir,
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                continue;
            }
            Err(_) => {
                report.warnings.push(format!(
                    "Skipped inaccessible or linked location: {}",
                    path.display()
                ));
                continue;
            }
        };
        let meta = match dir.try_clone().and_then(|fd| File::from(fd).metadata()) {
            Ok(m) => m,
            Err(_) => {
                report
                    .warnings
                    .push(format!("Cannot inspect cache: {}", path.display()));
                continue;
            }
        };
        if !walk.seen.insert((meta.dev(), meta.ino())) {
            continue;
        }
        let result = walk.directory(&dir, meta.dev(), 0, kind);
        if walk.limited {
            report.warnings.push(format!(
                "Partial size for {}. Directory depth limit reached.",
                path.display()
            ));
        }
        if walk.errors > 0 {
            report.warnings.push(format!(
                "Partial size for {}. Skipped {} unreadable or changed entries.",
                path.display(),
                walk.errors
            ));
        }
        match result {
            Ok(bytes) if bytes > 0 => report.entries.push(CacheEntry {
                path,
                bytes,
                reason: reason.into(),
            }),
            Ok(_) => (),
            Err(_) => report
                .warnings
                .push(format!("Cannot read cache: {}", path.display())),
        }
    }
    report
}

/// Review known caches and package archives without deleting or executing files.
/// Package archives may be useful for offline reinstalls and rollbacks.
pub fn review() -> Result<CacheReport> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".cache"))
        })
        .context("No absolute XDG_CACHE_HOME or HOME is available")?;
    let mut roots = vec![];
    for (name, reason) in [
        (
            "thumbnails",
            "Thumbnail cache, regenerated when images are viewed",
        ),
        (
            "pip",
            "Pip download and wheel cache, may require downloads to rebuild",
        ),
        ("uv", "uv package cache, may require downloads to rebuild"),
        (
            "npm/_cacache",
            "npm content cache, may require downloads to rebuild",
        ),
        (
            "yarn",
            "Yarn package cache, may require downloads to rebuild",
        ),
        (
            "mesa_shader_cache",
            "Mesa shader cache, regenerated by graphics applications",
        ),
        ("fontconfig", "Font discovery cache, can be regenerated"),
    ] {
        roots.push((cache.join(name), Kind::Cache, reason));
    }
    roots.extend([
        (
            PathBuf::from("/var/cache/pacman/pkg"),
            Kind::Pacman,
            "Pacman package archives, useful for offline reinstalls and rollbacks",
        ),
        (
            PathBuf::from("/var/cache/apt/archives"),
            Kind::Deb,
            "APT package archives, may be needed for offline reinstalls",
        ),
        (
            PathBuf::from("/var/cache/dnf"),
            Kind::Rpm,
            "DNF RPM archives, may be needed for offline reinstalls",
        ),
        (
            PathBuf::from("/var/cache/libdnf5"),
            Kind::Rpm,
            "DNF RPM archives, may be needed for offline reinstalls",
        ),
    ]);
    Ok(review_roots(roots))
}

/// Review-only data. These locations can contain irreplaceable files and
/// are deliberately excluded from both the cache total and cleanup plans.
pub fn resources() -> Result<CacheReport> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .context("No absolute home directory")?;
    let xdg = |var: &str, default: &str| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(default))
    };
    let cache = xdg("XDG_CACHE_HOME", ".cache");
    let data = xdg("XDG_DATA_HOME", ".local/share");
    let state = xdg("XDG_STATE_HOME", ".local/state");
    let roots = [
        (
            home.join("Downloads"),
            "Downloads and installers. Review individual files in Files.",
        ),
        (
            home.join("Backups"),
            "Backups. Verify a separate recovery copy before any change.",
        ),
        (
            home.join(".ollama/models"),
            "Local models. Manage these through Ollama.",
        ),
        (
            cache.join("huggingface/hub"),
            "Downloaded model versions and datasets. They may be in active use.",
        ),
        (
            cache.join("torch"),
            "Torch models and compiled extensions. Review with the owning project.",
        ),
        (
            home.join(".cargo/registry"),
            "Cargo registry sources, indexes and downloads.",
        ),
        (
            home.join(".rustup/toolchains"),
            "Rust toolchain versions. Managed by rustup.",
        ),
        (
            home.join(".npm/_cacache"),
            "npm content. Manage with the package manager.",
        ),
        (
            state.join("logs"),
            "Local application logs. These may contain troubleshooting evidence.",
        ),
        (
            data.join("Trash/files"),
            "All user Trash files. Only Aurora-managed entries can be changed here.",
        ),
        (
            PathBuf::from("/var/log"),
            "System logs. Unreadable records are excluded.",
        ),
    ];
    Ok(review_roots(
        roots
            .into_iter()
            .map(|(p, r)| (p, Kind::Cache, r))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn counts_regular_files_once_and_never_follows_links() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join("one"), b"12345").unwrap();
        fs::hard_link(cache.join("one"), cache.join("two")).unwrap();
        fs::write(tmp.path().join("outside"), b"outside data").unwrap();
        symlink(tmp.path().join("outside"), cache.join("link")).unwrap();
        symlink(tmp.path(), cache.join("loop")).unwrap();
        let report = review_roots(vec![(cache, Kind::Cache, "test")]);
        assert_eq!(report.entries.len(), 1);
        assert_eq!(report.entries[0].bytes, 5);
        assert!(tmp.path().join("outside").exists());
    }

    #[test]
    fn a_limited_cache_does_not_hide_system_archives() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let archive = tmp.path().join("archives");
        fs::create_dir_all(cache.join("a/".repeat(MAX_DEPTH + 1))).unwrap();
        fs::create_dir(&archive).unwrap();
        fs::write(archive.join("test.pkg.tar.zst"), b"abc").unwrap();
        let result = review_roots(vec![
            (cache, Kind::Cache, "cache"),
            (archive.clone(), Kind::Pacman, "archive"),
        ]);
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].path, archive);
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("/cache."));
    }

    #[test]
    #[ignore = "creates 100,002 directory entries"]
    fn traverses_past_former_entry_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("cache");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("original"), b"x").unwrap();
        for index in 0..100_001 {
            symlink("original", root.join(format!("link-{index}"))).unwrap();
        }
        let report = review_roots(vec![(root, Kind::Cache, "cache")]);
        assert_eq!(report.entries[0].bytes, 1);
        assert!(report.warnings.is_empty());
    }

    #[test]
    fn archives_are_filtered_and_linked_roots_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let archives = tmp.path().join("archives");
        fs::create_dir(&archives).unwrap();
        fs::write(archives.join("a.deb"), b"123").unwrap();
        fs::write(archives.join("lock"), b"123456").unwrap();
        symlink(&archives, tmp.path().join("alias")).unwrap();
        let report = review_roots(vec![
            (archives, Kind::Deb, "archives"),
            (tmp.path().join("alias"), Kind::Deb, "alias"),
        ]);
        assert_eq!(report.entries.len(), 1);
        assert_eq!(report.entries[0].bytes, 3);
        assert_eq!(report.warnings.len(), 1);
    }
}

// Cleanup is deliberately limited to standard freedesktop thumbnail files.
// Package and shader caches can contain locks, indexes and live application data.
pub(crate) fn thumbnail_path(path: &Path, home: &Path) -> bool {
    if !path.is_absolute() || !path.starts_with(home) {
        return false;
    }
    let mut bases = vec![home.join(".cache")];
    if let Some(base) = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from)
        && base.is_absolute()
        && base.starts_with(home)
        && !base
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        bases.push(base);
    }
    bases.iter().any(|base| {
        let Ok(relative) = path.strip_prefix(base.join("thumbnails")) else {
            return false;
        };
        let mut parts = relative.components();
        let (Some(Component::Normal(size)), Some(Component::Normal(name)), None) =
            (parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        if !["normal", "large", "x-large", "xx-large"]
            .iter()
            .any(|s| size == *s)
        {
            return false;
        }
        let Some(name) = name.to_str() else {
            return false;
        };
        let Some(hash) = name.strip_suffix(".png") else {
            return false;
        };
        hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Thumbnail {
    pub path: PathBuf,
    pub bytes: u64,
}

/// Enumerate only conventional thumbnail names in the selected user cache.
/// The cleanup planner separately validates ownership, identity and PNG headers.
pub fn cleanup_thumbnails(root: &Path) -> Result<Vec<Thumbnail>> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is unset")?
        .canonicalize()?;
    let base = root.parent().context("missing cache parent")?;
    if root.file_name() != Some(OsStr::new("thumbnails"))
        || !root.starts_with(&home)
        || (base != home.join(".cache")
            && std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .as_deref()
                != Some(base))
        || root
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        bail!("only the user's standard thumbnail cache can be cleaned");
    }
    let mut out = vec![];
    let mut visited = 0usize;
    for size in ["normal", "large", "x-large", "xx-large"] {
        let dir_path = root.join(size);
        let dir = match open_dir(&dir_path) {
            Ok(d) => d,
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                continue;
            }
            Err(e) => return Err(e.context("open thumbnail directory without following links")),
        };
        let dir_meta = File::from(dir.try_clone()?).metadata()?;
        if dir_meta.uid() != unsafe { libc::geteuid() } {
            bail!("thumbnail directory is not owned by the user");
        }
        for entry in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            visited += 1;
            if visited > MAX_THUMBNAIL_ENTRIES {
                bail!("thumbnail review exceeded the 100,000 entry limit");
            }
            let entry = entry?;
            let name = entry.file_name();
            let path = dir_path.join(&name);
            if !thumbnail_path(&path, &home) {
                continue;
            }
            let Ok(fd) = open_at(&dir, &name, libc::O_RDONLY | libc::O_NONBLOCK) else {
                continue;
            };
            let mut f = File::from(fd);
            let meta = f.metadata()?;
            if !meta.is_file()
                || meta.uid() != unsafe { libc::geteuid() }
                || meta.nlink() != 1
                || meta.mode() & 0o022 != 0
                || meta.len() > 64 * 1024 * 1024
            {
                continue;
            }
            use std::io::Read;
            let mut magic = [0; 8];
            if f.read_exact(&mut magic).is_err() || magic != *b"\x89PNG\r\n\x1a\n" {
                continue;
            }
            out.push(Thumbnail {
                path,
                bytes: meta.len(),
            });
            if out.len() >= 1000 {
                break;
            }
        }
        if out.len() >= 1000 {
            break;
        }
    }
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
    Ok(out)
}
