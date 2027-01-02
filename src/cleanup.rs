use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::{CString, OsStr};
use std::fs::{File, Metadata};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub path: PathBuf,
    pub bytes: u64,
    pub keep: PathBuf,
}
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub items: Vec<Item>,
    #[serde(skip)]
    root: PathBuf,
    #[serde(skip)]
    home: PathBuf,
    #[serde(skip)]
    trash: PathBuf,
    #[serde(skip)]
    snapshots: Vec<(Stamp, Stamp)>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub moved: Vec<PathBuf>,
    pub skipped: Vec<String>,
    pub warnings: Vec<String>,
    pub session: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Stamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: i64,
    ns: i64,
    ctime: i64,
    cns: i64,
}
impl Stamp {
    fn of(m: &Metadata) -> Result<Self> {
        if !m.is_file() || m.nlink() != 1 {
            bail!("requires an independent regular file");
        }
        Ok(Self {
            dev: m.dev(),
            ino: m.ino(),
            size: m.len(),
            mtime: m.mtime(),
            ns: m.mtime_nsec(),
            ctime: m.ctime(),
            cns: m.ctime_nsec(),
        })
    }
}
fn cstr(s: &OsStr) -> Result<CString> {
    CString::new(s.as_bytes()).context("NUL in path")
}
fn owned(fd: libc::c_int) -> std::io::Result<OwnedFd> {
    if fd < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}
fn open_child(dir: &OwnedFd, name: &OsStr, create: bool) -> Result<OwnedFd> {
    let name = cstr(name)?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let mut fd = owned(unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) });
    if create
        && fd
            .as_ref()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        let rc = unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) };
        if rc != 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::AlreadyExists {
            return Err(std::io::Error::last_os_error().into());
        }
        fd = owned(unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) });
    }
    Ok(fd?)
}
// Walk from / with O_NOFOLLOW on every component.
fn open_dir(path: &Path, create: bool) -> Result<OwnedFd> {
    if !path.is_absolute() {
        bail!("absolute directory required");
    }
    let slash = cstr(OsStr::new("/"))?;
    let mut fd = owned(unsafe {
        libc::open(
            slash.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    })?;
    for component in path.components() {
        match component {
            Component::RootDir => (),
            Component::Normal(name) => fd = open_child(&fd, name, create)?,
            _ => bail!("non-canonical directory"),
        }
    }
    Ok(fd)
}
fn file_at(dir: &OwnedFd, name: &OsStr) -> Result<File> {
    let name = cstr(name)?;
    let fd = owned(unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    })?;
    Ok(File::from(fd))
}
fn open_regular(path: &Path) -> Result<(OwnedFd, File, Stamp)> {
    let parent = open_dir(path.parent().context("missing parent")?, false)?;
    let file = file_at(&parent, path.file_name().context("missing filename")?)?;
    let stamp = Stamp::of(&file.metadata()?)?;
    Ok((parent, file, stamp))
}
fn compare(mut a: File, mut b: File, sa: Stamp, sb: Stamp) -> Result<()> {
    if sa.size != sb.size || sa.dev == sb.dev && sa.ino == sb.ino {
        bail!("files are not independent equal-size copies");
    }
    let mut x = [0u8; 65536];
    let mut y = [0u8; 65536];
    let mut left = sa.size;
    while left > 0 {
        let n = left.min(x.len() as u64) as usize;
        a.read_exact(&mut x[..n])?;
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            bail!("file contents differ");
        }
        left -= n as u64;
    }
    if Stamp::of(&a.metadata()?)? != sa || Stamp::of(&b.metadata()?)? != sb {
        bail!("file changed during comparison");
    }
    Ok(())
}
fn safe_path(path: &Path, home: &Path, trash: &Path) -> bool {
    if !path.starts_with(home) || path.starts_with(trash) || path.to_str().is_none() {
        return false;
    }
    let Ok(relative) = path.strip_prefix(home) else {
        return false;
    };
    let mut count = 0;
    for component in relative.components() {
        match component {
            Component::Normal(name) if !name.as_bytes().starts_with(b".") => {
                let lower = name.to_string_lossy().to_ascii_lowercase();
                if [
                    "credential",
                    "secret",
                    "password",
                    "keyring",
                    "wallet",
                    "token",
                    "private_key",
                    "private-key",
                    "id_rsa",
                    "id_ed25519",
                    "id_ecdsa",
                    "keystore",
                ]
                .iter()
                .any(|s| lower.contains(s))
                    || [
                        ".pem", ".key", ".p12", ".pfx", ".kdbx", ".gpg", ".sqlite", ".sqlite3",
                        ".db",
                    ]
                    .iter()
                    .any(|s| lower.ends_with(s))
                {
                    return false;
                }
                count += 1;
            }
            _ => return false,
        }
    }
    count > 0
}
fn prepare_at(root: &Path, selected: &[PathBuf], home: &Path, trash: &Path) -> Result<Plan> {
    if selected.is_empty() {
        bail!("select at least one duplicate");
    }
    if selected.len() > 1000 {
        bail!("select at most 1000 files");
    }
    let root = root.canonicalize()?;
    let home = home.canonicalize()?;
    if !trash.is_absolute() || !trash.starts_with(&home) {
        bail!("Trash must be inside home");
    }
    let report = crate::storage::scan(&root)?;
    let selection: HashSet<_> = selected.iter().cloned().collect();
    if selection.len() != selected.len() {
        bail!("duplicate selection");
    }
    let mut items = vec![];
    let mut snapshots = vec![];
    for path in selected {
        if !safe_path(path, &home, trash) || !path.starts_with(&root) {
            bail!("unsafe selection: {}", path.display());
        }
        let group = report
            .duplicates
            .iter()
            .find(|g| g.paths.contains(path))
            .with_context(|| format!("not a verified duplicate: {}", path.display()))?;
        let keep = group
            .paths
            .iter()
            .find(|p| !selection.contains(*p) && safe_path(p, &home, trash))
            .context("each group needs an independent retained copy")?;
        let (_, a, sa) = open_regular(path)?;
        let (_, b, sb) = open_regular(keep)?;
        compare(a, b, sa, sb)?;
        items.push(Item {
            path: path.clone(),
            bytes: sa.size,
            keep: keep.clone(),
        });
        snapshots.push((sa, sb));
    }
    Ok(Plan {
        items,
        root,
        home,
        trash: trash.to_owned(),
        snapshots,
    })
}
/// Build a preview. No files or directories are created.
pub fn prepare(root: &Path, selected: &[PathBuf]) -> Result<Plan> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is unset")?
        .canonicalize()?;
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"));
    prepare_at(root, selected, &home, &data.join("Trash"))
}
fn private_dir(path: &Path) -> Result<OwnedFd> {
    let fd = open_dir(path, true)?;
    let file = File::from(fd);
    let meta = file.metadata()?;
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        bail!(
            "Trash directory must be private and owned by the current user: {}",
            path.display()
        );
    }
    Ok(file.into())
}
fn create_file(dir: &OwnedFd, name: &str, data: &[u8]) -> Result<()> {
    let name = CString::new(name)?;
    let fd = owned(unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        )
    })?;
    let mut f = File::from(fd);
    f.write_all(data)?;
    f.sync_all()?;
    Ok(())
}
fn unlink_own(dir: &OwnedFd, name: &str) {
    if let Ok(name) = CString::new(name) {
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0);
        }
    }
}
fn rename_no_replace(from: &OwnedFd, source: &OsStr, to: &OwnedFd, dest: &OsStr) -> Result<()> {
    let source = cstr(source)?;
    let dest = cstr(dest)?;
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            from.as_raw_fd(),
            source.as_ptr(),
            to.as_raw_fd(),
            dest.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
fn uri_path(path: &Path) -> String {
    let mut s = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}
fn deletion_date() -> Result<String> {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        bail!("cannot determine local time");
    }
    let mut buf = [0u8; 32];
    let n = unsafe {
        libc::strftime(
            buf.as_mut_ptr().cast(),
            buf.len(),
            c"%Y-%m-%dT%H:%M:%S".as_ptr(),
            &tm,
        )
    };
    if n == 0 {
        bail!("cannot format local time");
    }
    Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
}
static NEXT: AtomicU64 = AtomicU64::new(0);
fn session_id() -> String {
    format!(
        "{}-{}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn sync_dir(fd: &OwnedFd) -> Result<()> {
    if unsafe { libc::fsync(fd.as_raw_fd()) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
fn journal(file: &mut File, event: serde_json::Value) -> Result<()> {
    serde_json::to_writer(&mut *file, &event)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}
fn create_journal(dir: &OwnedFd, name: &str) -> Result<File> {
    let name = CString::new(name)?;
    let fd = owned(unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        )
    })?;
    Ok(File::from(fd))
}
fn same_after_rename(actual: Stamp, before: Stamp) -> bool {
    actual.dev == before.dev
        && actual.ino == before.ino
        && actual.size == before.size
        && actual.mtime == before.mtime
        && actual.ns == before.ns
}

/// Recheck the preview and move selected copies to the user's Trash. Failures
/// never trigger deletion or a cross-filesystem copy.
pub fn commit(plan: &Plan) -> Result<Outcome> {
    let selected: Vec<_> = plan.items.iter().map(|i| i.path.clone()).collect();
    let fresh = prepare_at(&plan.root, &selected, &plan.home, &plan.trash)?;
    if fresh.items != plan.items || fresh.snapshots != plan.snapshots {
        bail!("Files or duplicate groups changed since preview; prepare a new plan");
    }
    let trash = private_dir(&plan.trash)?;
    drop(trash);
    let files = private_dir(&plan.trash.join("files"))?;
    let info = private_dir(&plan.trash.join("info"))?;
    let sessions = private_dir(&plan.trash.join("aurora-sessions"))?;
    let session = session_id();
    let mut log = create_journal(&sessions, &format!("{session}.jsonl"))?;
    journal(
        &mut log,
        serde_json::json!({"event":"session", "session":session}),
    )?;
    sync_dir(&sessions)?;
    let mut result = Outcome {
        moved: vec![],
        skipped: vec![],
        warnings: vec![],
        session,
    };
    for (index, item) in plan.items.iter().enumerate() {
        let (expected, kept) = plan.snapshots[index];
        let name = format!("aurora-{}-{index}", result.session);
        let info_name = format!("{name}.trashinfo");
        let attempt = (|| -> Result<bool> {
            let (parent, a, sa) = open_regular(&item.path)?;
            let (_, b, sb) = open_regular(&item.keep)?;
            if sa != expected || sb != kept {
                bail!("file changed since preview");
            }
            compare(a, b, sa, sb)?;
            // Journal the intended destination before the rename. Recovery can
            // inspect both paths if interrupted between this and the next event.
            journal(
                &mut log,
                serde_json::json!({"event":"intent", "source":item.path,
                "keep":item.keep, "trash_name":name}),
            )?;
            let data = format!(
                "[Trash Info]\nPath={}\nDeletionDate={}\n",
                uri_path(&item.path),
                deletion_date()?
            );
            create_file(&info, &info_name, data.as_bytes())?;
            if let Err(e) = sync_dir(&info) {
                unlink_own(&info, &info_name);
                return Err(e);
            }
            let source_name = item.path.file_name().context("missing filename")?;
            if let Err(e) = rename_no_replace(&parent, source_name, &files, OsStr::new(&name)) {
                unlink_own(&info, &info_name);
                return Err(e);
            }
            // Verify the actual renamed file and retained pathname again.
            let verification = (|| -> Result<(Stamp, Stamp)> {
                let staged = file_at(&files, OsStr::new(&name))?;
                let staged_stamp = Stamp::of(&staged.metadata()?)?;
                if !same_after_rename(staged_stamp, expected) {
                    bail!("staged identity changed");
                }
                let (_, retained, retained_stamp) = open_regular(&item.keep)?;
                if retained_stamp != kept {
                    bail!("retained copy changed");
                }
                compare(staged, retained, staged_stamp, retained_stamp)?;
                if !open_regular(&item.keep).is_ok_and(|(_, _, s)| s == kept) {
                    bail!("retained pathname changed");
                }
                let (_, info_stamp) = checked_file(&info, &info_name)?;
                Ok((staged_stamp, info_stamp))
            })();
            let (data_stamp, info_stamp) = match verification {
                Ok(stamps) => stamps,
                Err(e) => {
                    if rename_no_replace(&files, OsStr::new(&name), &parent, source_name).is_ok() {
                        unlink_own(&info, &info_name);
                        let _ = journal(
                            &mut log,
                            serde_json::json!({"event":"restored", "source":item.path}),
                        );
                        bail!("verification failed ({e:#}); original path restored");
                    }
                    // The file remains in Trash. Count it once as moved and
                    // report its uncertain state separately from skipped files.
                    let _ = journal(
                        &mut log,
                        serde_json::json!({"event":"rollback_failed",
                        "source":item.path, "trash_name":name}),
                    );
                    result.warnings.push(format!("{}: moved to Trash but verification and rollback failed ({e:#}); inspect session {}",
                        item.path.display(), result.session));
                    return Ok(true);
                }
            };
            if let Err(e) = sync_dir(&files).and_then(|_| sync_dir(&parent)) {
                result.warnings.push(format!(
                    "{}: directory sync failed after move: {e}",
                    item.path.display()
                ));
            }
            if let Err(e) = journal(
                &mut log,
                serde_json::json!({"event":"moved", "source":item.path,
                "trash_name":name, "data_stamp":data_stamp, "info_stamp":info_stamp}),
            ) {
                result.warnings.push(format!(
                    "{}: moved but journal update failed: {e}",
                    item.path.display()
                ));
            }
            Ok(true)
        })();
        match attempt {
            Ok(true) => result.moved.push(item.path.clone()),
            Ok(false) => (),
            Err(e) => result
                .skipped
                .push(format!("{}: {e:#}", item.path.display())),
        }
    }
    if let Err(e) = journal(
        &mut log,
        serde_json::json!({"event":"complete", "moved":result.moved, "skipped":result.skipped, "warnings":result.warnings}),
    ) {
        result
            .warnings
            .push(format!("Could not finish session journal: {e}"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let docs = home.path().join("Documents");
        fs::create_dir(&docs).unwrap();
        let a = docs.join("original.txt");
        let b = docs.join("copy #1.txt");
        fs::write(&a, b"same data").unwrap();
        fs::write(&b, b"same data").unwrap();
        let trash = home.path().join(".local/share/Trash");
        (home, a, b, trash)
    }

    #[test]
    fn preview_is_read_only_and_move_is_recoverable() {
        let (home, a, b, trash) = fixture();
        let plan = prepare_at(home.path(), std::slice::from_ref(&b), home.path(), &trash).unwrap();
        assert_eq!(plan.items[0].keep, a);
        assert!(b.exists() && !trash.exists());
        let outcome = commit(&plan).unwrap();
        assert_eq!(outcome.moved, vec![b.clone()]);
        assert!(outcome.skipped.is_empty());
        assert!(!b.exists());
        assert_eq!(fs::read(&a).unwrap(), b"same data");
        let name = format!("aurora-{}-0", outcome.session);
        assert_eq!(
            fs::read(trash.join("files").join(&name)).unwrap(),
            b"same data"
        );
        let info =
            fs::read_to_string(trash.join("info").join(format!("{name}.trashinfo"))).unwrap();
        assert!(info.contains("copy%20%231.txt"));
        let journal = fs::read_to_string(
            trash
                .join("aurora-sessions")
                .join(format!("{}.jsonl", outcome.session)),
        )
        .unwrap();
        assert!(journal.contains("\"intent\"") && journal.contains("\"moved\""));
    }

    #[test]
    fn cancelled_or_stale_plan_changes_nothing() {
        let (home, a, b, trash) = fixture();
        let plan = prepare_at(home.path(), std::slice::from_ref(&b), home.path(), &trash).unwrap();
        drop(plan);
        assert!(a.exists() && b.exists() && !trash.exists());
        let plan = prepare_at(home.path(), std::slice::from_ref(&b), home.path(), &trash).unwrap();
        fs::write(&b, b"new data!").unwrap();
        assert!(commit(&plan).is_err());
        assert_eq!(fs::read(&b).unwrap(), b"new data!");
        assert!(a.exists() && !trash.exists());
    }

    #[test]
    fn refuses_all_copies_links_and_sensitive_paths() {
        let (home, a, b, trash) = fixture();
        assert!(prepare_at(home.path(), &[a.clone(), b.clone()], home.path(), &trash).is_err());
        fs::hard_link(&a, home.path().join("hard")).unwrap();
        assert!(prepare_at(home.path(), std::slice::from_ref(&b), home.path(), &trash).is_err());
        fs::remove_file(home.path().join("hard")).unwrap();
        let link = home.path().join("link");
        symlink(&b, &link).unwrap();
        assert!(prepare_at(home.path(), &[link], home.path(), &trash).is_err());
        assert!(!safe_path(
            &home.path().join(".ssh/id_rsa"),
            home.path(),
            &trash
        ));
        assert!(!safe_path(
            &home.path().join("Documents/passwords.txt"),
            home.path(),
            &trash
        ));
        assert!(!safe_path(&trash.join("files/x"), home.path(), &trash));
    }

    #[test]
    fn altered_public_preview_is_rejected() {
        let (home, a, b, trash) = fixture();
        let mut plan =
            prepare_at(home.path(), std::slice::from_ref(&b), home.path(), &trash).unwrap();
        plan.items[0].path = a.clone();
        assert!(commit(&plan).is_err());
        assert!(a.exists() && b.exists() && !trash.exists());
    }
    #[test]
    fn collision_never_overwrites() {
        let home = tempfile::tempdir().unwrap();
        let a = home.path().join("a");
        let b = home.path().join("b");
        fs::write(&a, b"source").unwrap();
        fs::write(&b, b"destination").unwrap();
        let dir = open_dir(home.path(), false).unwrap();
        assert!(rename_no_replace(&dir, OsStr::new("a"), &dir, OsStr::new("b")).is_err());
        assert_eq!(fs::read(a).unwrap(), b"source");
        assert_eq!(fs::read(b).unwrap(), b"destination");
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Trashed {
    pub original: PathBuf,
    pub bytes: u64,
    pub id: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct SessionPlan {
    pub items: Vec<Trashed>,
    #[serde(skip)]
    session: String,
    #[serde(skip)]
    home: PathBuf,
    #[serde(skip)]
    trash: PathBuf,
    #[serde(skip)]
    journal_stamp: Stamp,
    #[serde(skip)]
    stamps: Vec<(Stamp, Stamp)>,
    #[serde(skip)]
    sealed: Vec<Trashed>,
}
fn locations() -> Result<(PathBuf, PathBuf)> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is unset")?
        .canonicalize()?;
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"));
    let trash = data.join("Trash");
    if !trash.starts_with(&home)
        || trash
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("Trash must be inside home");
    }
    Ok((home, trash))
}
fn valid_session(s: &str) -> bool {
    let parts: Vec<_> = s.split('-').collect();
    s.len() <= 80
        && parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}
fn private_existing(path: &Path) -> Result<OwnedFd> {
    let file = File::from(open_dir(path, false)?);
    let meta = file.metadata()?;
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        bail!("Trash directory must be private and owned by the current user");
    }
    Ok(file.into())
}
fn checked_file(dir: &OwnedFd, name: &str) -> Result<(File, Stamp)> {
    let f = file_at(dir, OsStr::new(name))?;
    let m = f.metadata()?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        bail!("unexpected Trash metadata ownership or permissions");
    }
    Ok((f, Stamp::of(&m)?))
}
type SessionRecords = Vec<(Trashed, Stamp, Stamp)>;
fn read_session(home: &Path, trash: &Path, session: &str) -> Result<(SessionRecords, Stamp)> {
    if !valid_session(session) {
        bail!("invalid session identifier");
    }
    let _trash = private_existing(trash)?;
    let sessions = private_existing(&trash.join("aurora-sessions"))?;
    let files = private_existing(&trash.join("files"))?;
    let info = private_existing(&trash.join("info"))?;
    let (f, stamp) = checked_file(&sessions, &format!("{session}.jsonl"))?;
    if stamp.size > 8 * 1024 * 1024 {
        bail!("session journal exceeds size limit");
    }
    let mut text = String::new();
    f.take(8 * 1024 * 1024 + 1).read_to_string(&mut text)?;
    if text.len() as u64 != stamp.size {
        bail!("session journal changed");
    }
    let mut intents = HashMap::<String, PathBuf>::new();
    let mut finished = HashSet::new();
    let mut recorded = HashMap::<String, (Stamp, Stamp)>::new();
    let mut lines = text.lines();
    let header: serde_json::Value = serde_json::from_str(lines.next().context("empty journal")?)?;
    if header["event"] != "session" || header["session"] != session {
        bail!("invalid session journal");
    }
    for line in lines {
        let v: serde_json::Value = serde_json::from_str(line)?;
        if v["event"] == "intent" {
            let name = v["trash_name"].as_str().context("missing trash name")?;
            let prefix = format!("aurora-{session}-");
            let index = name
                .strip_prefix(&prefix)
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|n| *n < 1000)
                .context("invalid trash name")?;
            if name != format!("{prefix}{index}") {
                bail!("invalid trash name");
            }
            let original = PathBuf::from(v["source"].as_str().context("missing original path")?);
            if !(safe_path(&original, home, trash)
                || crate::cache::thumbnail_path(&original, home) && !original.starts_with(trash))
            {
                bail!("unsafe original path in journal");
            }
            if intents.insert(name.to_owned(), original).is_some() {
                bail!("duplicate journal intent");
            }
        } else if v["event"] == "moved" || v["event"] == "revalidated" {
            let name = v["trash_name"].as_str().context("missing trash name")?;
            let data: Stamp = serde_json::from_value(v["data_stamp"].clone())?;
            let info: Stamp = serde_json::from_value(v["info_stamp"].clone())?;
            if v["event"] == "revalidated" {
                let (old_data, old_info) =
                    recorded.get(name).context("missing original move record")?;
                if !same_after_rename(data, *old_data) || !same_after_rename(info, *old_info) {
                    bail!("invalid revalidation");
                }
            } else if recorded.contains_key(name) {
                bail!("duplicate move record");
            }
            recorded.insert(name.to_owned(), (data, info));
        } else if (v["event"] == "restored" || v["event"] == "purged")
            && let Some(name) = v["trash_name"].as_str()
        {
            finished.insert(name.to_owned());
        }
    }
    let mut records = vec![];
    for (name, original) in intents {
        if finished.contains(&name) {
            continue;
        }
        // Only recorded moves with unchanged file and metadata identities
        // are eligible. Incomplete sessions remain available for manual recovery.
        let Some((expected_data, expected_info)) = recorded.get(&name) else {
            continue;
        };
        let Ok(data) = file_at(&files, OsStr::new(&name)) else {
            continue;
        };
        let m = data.metadata()?;
        if m.uid() != unsafe { libc::geteuid() } {
            continue;
        }
        let Ok(data_stamp) = Stamp::of(&m) else {
            continue;
        };
        let Ok((f, info_stamp)) = checked_file(&info, &format!("{name}.trashinfo")) else {
            continue;
        };
        if data_stamp != *expected_data || info_stamp != *expected_info || info_stamp.size > 16384 {
            continue;
        }
        let mut contents = String::new();
        f.take(16385).read_to_string(&mut contents)?;
        let expected = format!("Path={}", uri_path(&original));
        if !contents.lines().any(|l| l == "[Trash Info]")
            || !contents.lines().any(|l| l == expected)
        {
            continue;
        }
        records.push((
            Trashed {
                original,
                bytes: data_stamp.size,
                id: name,
            },
            data_stamp,
            info_stamp,
        ));
    }
    records.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    Ok((records, stamp))
}
fn sessions_at(trash: &Path) -> Result<Vec<String>> {
    if !trash.exists() {
        return Ok(vec![]);
    }
    let _trash = private_existing(trash)?;
    let path = trash.join("aurora-sessions");
    if !path.exists() {
        return Ok(vec![]);
    }
    let _dir = private_existing(&path)?;
    let mut out = vec![];
    for entry in std::fs::read_dir(path)?.take(10000) {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(s) = name.to_str().and_then(|n| n.strip_suffix(".jsonl"))
            && valid_session(s)
        {
            out.push(s.to_owned());
        }
    }
    out.sort_by(|a, b| b.cmp(a));
    Ok(out)
}
pub fn sessions() -> Result<Vec<String>> {
    let (_, trash) = locations()?;
    sessions_at(&trash)
}
pub fn review_session(session: &str) -> Result<Vec<Trashed>> {
    let (home, trash) = locations()?;
    Ok(read_session(&home, &trash, session)?
        .0
        .into_iter()
        .map(|r| r.0)
        .collect())
}
fn prepare_session_at(
    home: &Path,
    trash: &Path,
    session: &str,
    ids: &[String],
) -> Result<SessionPlan> {
    if ids.is_empty() || ids.len() > 1000 {
        bail!("select between 1 and 1000 entries");
    }
    let selection: HashSet<_> = ids.iter().collect();
    if selection.len() != ids.len() {
        bail!("duplicate selection");
    }
    let (records, journal_stamp) = read_session(home, trash, session)?;
    let mut items = vec![];
    let mut stamps = vec![];
    for id in ids {
        let (item, data, info) = records
            .iter()
            .find(|r| &r.0.id == id)
            .context("entry not in session")?;
        items.push(item.clone());
        stamps.push((*data, *info));
    }
    Ok(SessionPlan {
        sealed: items.clone(),
        items,
        session: session.into(),
        home: home.into(),
        trash: trash.into(),
        journal_stamp,
        stamps,
    })
}
pub fn prepare_session(session: &str, ids: &[String]) -> Result<SessionPlan> {
    let (home, trash) = locations()?;
    prepare_session_at(&home, &trash, session, ids)
}

fn append_journal(sessions: &OwnedFd, plan: &SessionPlan) -> Result<File> {
    let name = cstr(OsStr::new(&format!("{}.jsonl", plan.session)))?;
    let fd = owned(unsafe {
        libc::openat(
            sessions.as_raw_fd(),
            name.as_ptr(),
            libc::O_WRONLY | libc::O_APPEND | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
        )
    })?;
    if unsafe { libc::flock(fd.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        bail!("session is in use");
    }
    let file = File::from(fd);
    if Stamp::of(&file.metadata()?)? != plan.journal_stamp {
        bail!("session changed since preview");
    }
    Ok(file)
}
fn make_stage(sessions: &OwnedFd, name: &str) -> Result<OwnedFd> {
    let c = CString::new(name)?;
    if unsafe { libc::mkdirat(sessions.as_raw_fd(), c.as_ptr(), 0o700) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    open_child(sessions, OsStr::new(name), false)
}
fn remove_stage(sessions: &OwnedFd, name: &str) {
    if let Ok(c) = CString::new(name) {
        unsafe {
            libc::unlinkat(sessions.as_raw_fd(), c.as_ptr(), libc::AT_REMOVEDIR);
        }
    }
}
fn unlink_checked(dir: &OwnedFd, name: &str, expected: Stamp) -> Result<()> {
    let f = file_at(dir, OsStr::new(name))?;
    let metadata = f.metadata()?;
    if metadata.uid() != unsafe { libc::geteuid() } {
        bail!("staged file owner changed");
    }
    let actual = Stamp::of(&metadata)?;
    if !same_after_rename(actual, expected) {
        bail!("staged file changed");
    }
    let c = CString::new(name)?;
    if unsafe { libc::unlinkat(dir.as_raw_fd(), c.as_ptr(), 0) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    drop(f);
    Ok(())
}
fn require_absent(dir: &OwnedFd, name: &OsStr) -> Result<()> {
    let c = cstr(name)?;
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            c.as_ptr(),
            &mut stat,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc == 0 {
        bail!("original destination already exists");
    }
    let e = std::io::Error::last_os_error();
    if e.kind() != std::io::ErrorKind::NotFound {
        return Err(e.into());
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn rollback_stage(
    stage: &OwnedFd,
    files: &OwnedFd,
    info: &OwnedFd,
    sessions: &OwnedFd,
    stage_name: &str,
    item: &Trashed,
    data_stamp: Stamp,
    info_stamp: Stamp,
    log: &mut File,
) -> Result<()> {
    let info_name = format!("{}.trashinfo", item.id);
    // Either member may still be in its original location if staging failed.
    for (name, dir, dest) in [
        ("data", files, item.id.as_str()),
        ("info", info, info_name.as_str()),
    ] {
        match file_at(stage, OsStr::new(name)) {
            Ok(_) => rename_no_replace(stage, OsStr::new(name), dir, OsStr::new(dest))?,
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    let data = file_at(files, OsStr::new(&item.id))?;
    let actual_data = Stamp::of(&data.metadata()?)?;
    let (_, actual_info) = checked_file(info, &info_name)?;
    if !same_after_rename(actual_data, data_stamp) || !same_after_rename(actual_info, info_stamp) {
        bail!("rollback identities changed");
    }
    journal(
        log,
        serde_json::json!({"event":"revalidated", "trash_name":item.id,
        "data_stamp":actual_data, "info_stamp":actual_info}),
    )?;
    sync_dir(files)?;
    sync_dir(info)?;
    remove_stage(sessions, stage_name);
    Ok(())
}
fn execute_session(plan: &SessionPlan, purge: bool) -> Result<usize> {
    if plan.items != plan.sealed {
        bail!("preview was modified");
    }
    let ids: Vec<_> = plan.items.iter().map(|i| i.id.clone()).collect();
    let fresh = prepare_session_at(&plan.home, &plan.trash, &plan.session, &ids)?;
    if fresh.items != plan.items
        || fresh.stamps != plan.stamps
        || fresh.journal_stamp != plan.journal_stamp
    {
        bail!("session changed since preview");
    }
    let sessions = private_existing(&plan.trash.join("aurora-sessions"))?;
    let mut log = append_journal(&sessions, plan)?;
    let files = private_existing(&plan.trash.join("files"))?;
    let info = private_existing(&plan.trash.join("info"))?;
    let mut completed = 0;
    for (item, (data_stamp, info_stamp)) in plan.items.iter().zip(&plan.stamps) {
        let operation = (|| -> Result<()> {
            let info_name = format!("{}.trashinfo", item.id);
            let (_, actual_data) = {
                let f = file_at(&files, OsStr::new(&item.id))?;
                let m = f.metadata()?;
                if m.uid() != unsafe { libc::geteuid() } {
                    bail!("unexpected data owner");
                }
                (f, Stamp::of(&m)?)
            };
            let (_, actual_info) = checked_file(&info, &info_name)?;
            if actual_data != *data_stamp || actual_info != *info_stamp {
                bail!("entry changed");
            }
            let destination = if purge {
                None
            } else {
                let dest = open_dir(
                    item.original.parent().context("missing original parent")?,
                    false,
                )?;
                require_absent(
                    &dest,
                    item.original
                        .file_name()
                        .context("missing original filename")?,
                )?;
                Some(dest)
            };
            let stage_name = format!("stage-{}", session_id());
            let stage = make_stage(&sessions, &stage_name)?;
            if let Err(e) = journal(
                &mut log,
                serde_json::json!({"event":"stage", "operation":if purge {"purge"} else {"restore"},
                "trash_name":item.id, "stage":stage_name}),
            ) {
                remove_stage(&sessions, &stage_name);
                return Err(e);
            }
            // Until the terminal rename or unlink succeeds, any failure must
            // attempt to return both entries to their original Trash locations.
            let staged = (|| -> Result<()> {
                rename_no_replace(&files, OsStr::new(&item.id), &stage, OsStr::new("data"))?;
                let data = file_at(&stage, OsStr::new("data"))?;
                if !same_after_rename(Stamp::of(&data.metadata()?)?, *data_stamp) {
                    bail!("data changed during staging");
                }
                rename_no_replace(&info, OsStr::new(&info_name), &stage, OsStr::new("info"))?;
                let (_, actual) = checked_file(&stage, "info")?;
                if !same_after_rename(actual, *info_stamp) {
                    bail!("metadata changed during staging");
                }
                sync_dir(&stage)?;
                if let Some(dest) = destination {
                    let original_name = item
                        .original
                        .file_name()
                        .context("missing original filename")?;
                    rename_no_replace(&stage, OsStr::new("data"), &dest, original_name)?;
                    // The file is already restored, even if directory sync fails.
                    if let Err(e) = sync_dir(&dest) {
                        let _ = journal(
                            &mut log,
                            serde_json::json!({"event":"sync_failed", "error":e.to_string(), "trash_name":item.id}),
                        );
                    }
                } else {
                    journal(
                        &mut log,
                        serde_json::json!({"event":"purge_intent", "trash_name":item.id, "stage":stage_name}),
                    )?;
                    unlink_checked(&stage, "data", *data_stamp)?;
                }
                Ok(())
            })();
            if let Err(e) = staged {
                return match rollback_stage(
                    &stage,
                    &files,
                    &info,
                    &sessions,
                    &stage_name,
                    item,
                    *data_stamp,
                    *info_stamp,
                    &mut log,
                ) {
                    Ok(()) => Err(e.context("operation failed; Trash entries restored")),
                    Err(rollback) => Err(e.context(format!(
                        "rollback failed ({rollback:#}); inspect {stage_name}"
                    ))),
                };
            }
            // Keep the stage and its metadata if recording the terminal
            // operation fails. The preceding journal identifies its location.
            journal(
                &mut log,
                serde_json::json!({"event":if purge {"purged"} else {"restored"},
                "trash_name":item.id, "original":item.original}),
            )
            .with_context(|| format!("operation completed; metadata retained in {stage_name}"))?;
            // Only our validated, staged metadata is removed.
            unlink_checked(&stage, "info", *info_stamp)?;
            sync_dir(&stage)?;
            remove_stage(&sessions, &stage_name);
            let _ = sync_dir(&files);
            let _ = sync_dir(&info);
            let _ = sync_dir(&sessions);
            Ok(())
        })();
        if let Err(e) = operation {
            return Err(e.context(format!(
                "{completed} entries completed; inspect session {}",
                plan.session
            )));
        }
        completed += 1;
    }
    Ok(completed)
}
/// Restore selected entries without overwriting any existing destination.
pub fn restore(plan: &SessionPlan) -> Result<usize> {
    execute_session(plan, false)
}
/// Permanently delete only selected, freshly validated Aurora Trash entries.
pub fn purge(plan: &SessionPlan) -> Result<usize> {
    execute_session(plan, true)
}

#[cfg(test)]
mod session_tests {
    use super::*;
    use std::fs;

    fn trashed() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf, String, String) {
        let home = tempfile::tempdir().unwrap();
        let docs = home.path().join("Documents");
        fs::create_dir(&docs).unwrap();
        let keep = docs.join("original.txt");
        let copy = docs.join("copy.txt");
        fs::write(&keep, b"example contents").unwrap();
        fs::write(&copy, b"example contents").unwrap();
        let trash = home.path().join(".local/share/Trash");
        let p = prepare_at(
            home.path(),
            std::slice::from_ref(&copy),
            home.path(),
            &trash,
        )
        .unwrap();
        let out = commit(&p).unwrap();
        let (records, _) = read_session(home.path(), &trash, &out.session).unwrap();
        assert_eq!(records.len(), 1);
        let id = records[0].0.id.clone();
        (home, keep, copy, trash, out.session, id)
    }

    #[test]
    fn restores_selected_without_overwriting() {
        let (home, keep, copy, trash, session, id) = trashed();
        assert!(sessions_at(&trash).unwrap().contains(&session));
        let p =
            prepare_session_at(home.path(), &trash, &session, std::slice::from_ref(&id)).unwrap();
        fs::write(&copy, b"existing").unwrap();
        assert!(restore(&p).is_err());
        assert_eq!(fs::read(&copy).unwrap(), b"existing");
        fs::remove_file(&copy).unwrap();
        let p = prepare_session_at(home.path(), &trash, &session, &[id]).unwrap();
        assert_eq!(restore(&p).unwrap(), 1);
        assert_eq!(fs::read(&copy).unwrap(), b"example contents");
        assert!(keep.exists());
        assert!(
            read_session(home.path(), &trash, &session)
                .unwrap()
                .0
                .is_empty()
        );
    }

    #[test]
    fn purges_only_selected_and_rejects_stale_preview() {
        let (home, keep, copy, trash, session, id) = trashed();
        let unrelated = trash.join("files/unrelated");
        fs::write(&unrelated, b"unrelated").unwrap();
        let p =
            prepare_session_at(home.path(), &trash, &session, std::slice::from_ref(&id)).unwrap();
        let data = trash.join("files").join(&id);
        fs::write(&data, b"changed").unwrap();
        assert!(purge(&p).is_err());
        assert!(data.exists() && unrelated.exists() && keep.exists());
        assert!(prepare_session_at(home.path(), &trash, &session, &[id]).is_err());
        assert_eq!(fs::read(&unrelated).unwrap(), b"unrelated");
        assert!(keep.exists() && !copy.exists());

        let (home2, keep2, copy2, trash2, session2, id2) = trashed();
        let other = trash2.join("files/unrelated");
        fs::write(&other, b"unrelated").unwrap();
        let p = prepare_session_at(home2.path(), &trash2, &session2, std::slice::from_ref(&id2))
            .unwrap();
        assert_eq!(purge(&p).unwrap(), 1);
        assert!(!trash2.join("files").join(id2).exists() && !copy2.exists());
        assert_eq!(fs::read(other).unwrap(), b"unrelated");
        assert!(keep2.exists());
    }

    #[test]
    fn rejects_invalid_ids_and_modified_preview() {
        let (home, keep, _, trash, session, id) = trashed();
        assert!(
            prepare_session_at(home.path(), &trash, "../bad", std::slice::from_ref(&id)).is_err()
        );
        assert!(
            prepare_session_at(home.path(), &trash, &session, &["../unrelated".into()]).is_err()
        );
        let mut p = prepare_session_at(home.path(), &trash, &session, &[id]).unwrap();
        p.items[0].original = keep.clone();
        assert!(purge(&p).is_err());
        assert!(keep.exists());
    }
    #[test]
    fn staged_entries_are_revalidated_after_rollback() {
        let (home, keep, _, trash, session, id) = trashed();
        let p =
            prepare_session_at(home.path(), &trash, &session, std::slice::from_ref(&id)).unwrap();
        let sessions = private_existing(&trash.join("aurora-sessions")).unwrap();
        let files = private_existing(&trash.join("files")).unwrap();
        let info = private_existing(&trash.join("info")).unwrap();
        let mut log = append_journal(&sessions, &p).unwrap();
        let stage_name = format!("stage-{}", session_id());
        let stage = make_stage(&sessions, &stage_name).unwrap();
        rename_no_replace(&files, OsStr::new(&id), &stage, OsStr::new("data")).unwrap();
        rename_no_replace(
            &info,
            OsStr::new(&format!("{id}.trashinfo")),
            &stage,
            OsStr::new("info"),
        )
        .unwrap();
        let (data_stamp, info_stamp) = p.stamps[0];
        rollback_stage(
            &stage,
            &files,
            &info,
            &sessions,
            &stage_name,
            &p.items[0],
            data_stamp,
            info_stamp,
            &mut log,
        )
        .unwrap();
        drop(log);
        let fresh = prepare_session_at(home.path(), &trash, &session, &[id]).unwrap();
        assert_eq!(purge(&fresh).unwrap(), 1);
        assert!(keep.exists());
    }

    #[test]
    fn failed_rollback_retains_staged_data_on_collision() {
        let (home, _, _, trash, session, id) = trashed();
        let p =
            prepare_session_at(home.path(), &trash, &session, std::slice::from_ref(&id)).unwrap();
        let sessions = private_existing(&trash.join("aurora-sessions")).unwrap();
        let files = private_existing(&trash.join("files")).unwrap();
        let info = private_existing(&trash.join("info")).unwrap();
        let mut log = append_journal(&sessions, &p).unwrap();
        let stage_name = format!("stage-{}", session_id());
        let stage = make_stage(&sessions, &stage_name).unwrap();
        rename_no_replace(&files, OsStr::new(&id), &stage, OsStr::new("data")).unwrap();
        fs::write(trash.join("files").join(&id), b"unrelated").unwrap();
        let (data_stamp, info_stamp) = p.stamps[0];
        assert!(
            rollback_stage(
                &stage,
                &files,
                &info,
                &sessions,
                &stage_name,
                &p.items[0],
                data_stamp,
                info_stamp,
                &mut log
            )
            .is_err()
        );
        assert_eq!(
            fs::read(trash.join("files").join(id)).unwrap(),
            b"unrelated"
        );
        assert_eq!(
            fs::read(trash.join("aurora-sessions").join(stage_name).join("data")).unwrap(),
            b"example contents"
        );
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CacheItem {
    pub path: PathBuf,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionKind {
    Thumbnail,
    Personal,
}

#[derive(Debug, Clone, Serialize)]
pub struct CachePlan {
    pub items: Vec<CacheItem>,
    #[serde(skip)]
    home: PathBuf,
    #[serde(skip)]
    trash: PathBuf,
    #[serde(skip)]
    stamps: Vec<Stamp>,
    #[serde(skip)]
    sealed: Vec<CacheItem>,
    #[serde(skip)]
    kind: SelectionKind,
}

fn thumbnail_stamp(path: &Path, home: &Path, trash: &Path) -> Result<Stamp> {
    if !crate::cache::thumbnail_path(path, home) || path.starts_with(trash) {
        bail!("not a standard user thumbnail: {}", path.display());
    }
    let (_, mut file, stamp) = open_regular(path)?;
    let meta = file.metadata()?;
    if meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o022 != 0
        || stamp.size > 64 * 1024 * 1024
    {
        bail!("thumbnail ownership, permissions or size is unsafe");
    }
    let mut magic = [0; 8];
    file.read_exact(&mut magic)?;
    if magic != *b"\x89PNG\r\n\x1a\n" || Stamp::of(&file.metadata()?)? != stamp {
        bail!("thumbnail is invalid or changed");
    }
    Ok(stamp)
}
fn prepare_cache_at(home: &Path, trash: &Path, paths: &[PathBuf]) -> Result<CachePlan> {
    if paths.is_empty() || paths.len() > 1000 {
        bail!("select between 1 and 1000 thumbnails");
    }
    if !trash.starts_with(home) || paths.iter().collect::<HashSet<_>>().len() != paths.len() {
        bail!("invalid Trash location or duplicate selection");
    }
    let mut items = vec![];
    let mut stamps = vec![];
    for path in paths {
        let stamp = thumbnail_stamp(path, home, trash)?;
        items.push(CacheItem {
            path: path.clone(),
            bytes: stamp.size,
        });
        stamps.push(stamp);
    }
    Ok(CachePlan {
        sealed: items.clone(),
        items,
        home: home.into(),
        trash: trash.into(),
        stamps,
        kind: SelectionKind::Thumbnail,
    })
}

/// Prepare a read-only preview of explicitly selected standard thumbnail files.
pub fn prepare_cache(paths: &[PathBuf]) -> Result<CachePlan> {
    let (home, trash) = locations()?;
    prepare_cache_at(&home, &trash, paths)
}

// Personal moves are limited to ordinary files in familiar user folders.
// The existing safe_path check excludes hidden components and sensitive names.
fn personal_stamp(path: &Path, home: &Path, trash: &Path) -> Result<Stamp> {
    if !safe_path(path, home, trash)
        || !["Downloads", "Documents", "Backups"]
            .iter()
            .any(|name| path.starts_with(home.join(name)))
    {
        bail!("not an allowed personal file: {}", path.display());
    }
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let allowed = [
        ".deb",
        ".rpm",
        ".appimage",
        ".exe",
        ".msi",
        ".dmg",
        ".zip",
        ".tar",
        ".gz",
        ".xz",
        ".7z",
        ".bak",
        ".backup",
        ".pdf",
        ".docx",
        ".odt",
        ".txt",
        ".jpg",
        ".jpeg",
        ".png",
        ".webp",
        ".mp4",
        ".mov",
    ];
    if !allowed.iter().any(|suffix| lower.ends_with(suffix))
        || [
            "credential",
            "secret",
            "password",
            "keyring",
            "wallet",
            "token",
            "private_key",
            "private-key",
            "id_rsa",
            "id_ed25519",
            "keystore",
        ]
        .iter()
        .any(|s| lower.contains(s))
    {
        bail!("unsupported or sensitive personal file: {}", path.display());
    }
    let (_, file, stamp) = open_regular(path)?;
    let meta = file.metadata()?;
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        bail!("personal file ownership or permissions are unsafe");
    }
    Ok(stamp)
}
fn selection_stamp(path: &Path, home: &Path, trash: &Path, kind: SelectionKind) -> Result<Stamp> {
    match kind {
        SelectionKind::Thumbnail => thumbnail_stamp(path, home, trash),
        SelectionKind::Personal => personal_stamp(path, home, trash),
    }
}
fn prepare_selection_at(
    home: &Path,
    trash: &Path,
    paths: &[PathBuf],
    kind: SelectionKind,
) -> Result<CachePlan> {
    if kind == SelectionKind::Thumbnail {
        return prepare_cache_at(home, trash, paths);
    }
    if paths.is_empty()
        || paths.len() > 1000
        || !trash.starts_with(home)
        || paths.iter().collect::<HashSet<_>>().len() != paths.len()
    {
        bail!("select between 1 and 1000 distinct personal files");
    }
    let mut items = vec![];
    let mut stamps = vec![];
    for path in paths {
        let stamp = personal_stamp(path, home, trash)?;
        items.push(CacheItem {
            path: path.clone(),
            bytes: stamp.size,
        });
        stamps.push(stamp);
    }
    Ok(CachePlan {
        sealed: items.clone(),
        items,
        home: home.into(),
        trash: trash.into(),
        stamps,
        kind,
    })
}

/// Preview explicitly selected ordinary personal files for a recoverable Trash move.
pub fn prepare_personal(paths: &[PathBuf]) -> Result<CachePlan> {
    let (home, trash) = locations()?;
    prepare_selection_at(&home, &trash, paths, SelectionKind::Personal)
}

/// Move a personal-file plan to managed Trash. Permanent cleanup is unavailable.
pub fn commit_personal(plan: &CachePlan) -> Result<Outcome> {
    if plan.kind != SelectionKind::Personal {
        bail!("not a personal-file plan");
    }
    commit_selection(plan)
}

/// Move only the unchanged, explicitly selected thumbnails to a managed Trash session.
pub fn commit_cache(plan: &CachePlan) -> Result<Outcome> {
    if plan.kind != SelectionKind::Thumbnail {
        bail!("not a thumbnail plan");
    }
    commit_selection(plan)
}

fn commit_selection(plan: &CachePlan) -> Result<Outcome> {
    let paths: Vec<_> = plan.items.iter().map(|i| i.path.clone()).collect();
    let fresh = prepare_selection_at(&plan.home, &plan.trash, &paths, plan.kind)?;
    if fresh.stamps != plan.stamps || plan.items != plan.sealed {
        bail!("Files changed since preview; prepare a new plan");
    }
    let _trash = private_dir(&plan.trash)?;
    let files = private_dir(&plan.trash.join("files"))?;
    let info = private_dir(&plan.trash.join("info"))?;
    let sessions = private_dir(&plan.trash.join("aurora-sessions"))?;
    let session = session_id();
    let mut log = create_journal(&sessions, &format!("{session}.jsonl"))?;
    journal(
        &mut log,
        serde_json::json!({"event":"session", "session":session}),
    )?;
    sync_dir(&sessions)?;
    let mut result = Outcome {
        moved: vec![],
        skipped: vec![],
        warnings: vec![],
        session,
    };
    for (index, item) in plan.items.iter().enumerate() {
        let name = format!("aurora-{}-{index}", result.session);
        let info_name = format!("{name}.trashinfo");
        let attempt = (|| -> Result<bool> {
            let expected = plan.stamps[index];
            if selection_stamp(&item.path, &plan.home, &plan.trash, plan.kind)? != expected {
                bail!("file changed since preview");
            }
            let (parent, _, stamp) = open_regular(&item.path)?;
            if stamp != expected {
                bail!("file changed before move");
            }
            journal(
                &mut log,
                serde_json::json!({"event":"intent", "source":item.path, "trash_name":name}),
            )?;
            let data = format!(
                "[Trash Info]\nPath={}\nDeletionDate={}\n",
                uri_path(&item.path),
                deletion_date()?
            );
            create_file(&info, &info_name, data.as_bytes())?;
            if let Err(e) = sync_dir(&info) {
                unlink_own(&info, &info_name);
                return Err(e);
            }
            let source = item.path.file_name().context("missing filename")?;
            if let Err(e) = rename_no_replace(&parent, source, &files, OsStr::new(&name)) {
                unlink_own(&info, &info_name);
                return Err(e);
            }
            let verified = (|| -> Result<(Stamp, Stamp)> {
                let staged = file_at(&files, OsStr::new(&name))?;
                let data_stamp = Stamp::of(&staged.metadata()?)?;
                if !same_after_rename(data_stamp, expected) {
                    bail!("staged file changed");
                }
                let (_, info_stamp) = checked_file(&info, &info_name)?;
                Ok((data_stamp, info_stamp))
            })();
            let (data_stamp, info_stamp) = match verified {
                Ok(s) => s,
                Err(e) => {
                    if rename_no_replace(&files, OsStr::new(&name), &parent, source).is_ok() {
                        unlink_own(&info, &info_name);
                        bail!("verification failed ({e:#}); original path restored");
                    }
                    result.warnings.push(format!(
                        "{}: verification and rollback failed ({e:#}); inspect session {}",
                        item.path.display(),
                        result.session
                    ));
                    return Ok(true);
                }
            };
            if let Err(e) = sync_dir(&files).and_then(|_| sync_dir(&parent)) {
                result.warnings.push(format!(
                    "{}: directory sync failed: {e}",
                    item.path.display()
                ));
            }
            if let Err(e) = journal(
                &mut log,
                serde_json::json!({"event":"moved", "source":item.path,
                "trash_name":name, "data_stamp":data_stamp, "info_stamp":info_stamp}),
            ) {
                result.warnings.push(format!(
                    "{}: moved but journal update failed: {e}",
                    item.path.display()
                ));
            }
            Ok(true)
        })();
        match attempt {
            Ok(true) => result.moved.push(item.path.clone()),
            Ok(false) => (),
            Err(e) => result
                .skipped
                .push(format!("{}: {e:#}", item.path.display())),
        }
    }
    if let Err(e) = journal(
        &mut log,
        serde_json::json!({"event":"complete", "moved":result.moved, "skipped":result.skipped, "warnings":result.warnings}),
    ) {
        result
            .warnings
            .push(format!("Could not finish session journal: {e}"));
    }
    Ok(result)
}

#[cfg(test)]
mod thumbnail_tests {
    use super::*;
    use std::fs;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".cache/thumbnails/normal");
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("0123456789abcdef0123456789abcdef.png");
        let b = dir.join("abcdef0123456789abcdef0123456789.png");
        fs::write(&a, b"\x89PNG\r\n\x1a\nfirst").unwrap();
        fs::write(&b, b"\x89PNG\r\n\x1a\nsecond").unwrap();
        let trash = home.path().join(".local/share/Trash");
        (home, a, b, trash)
    }

    #[test]
    fn purging_one_session_keeps_other_trash_and_the_settings_backup() {
        let (home, a, b, trash) = fixture();
        let backup = home.path().join("settings-backup.tar");
        fs::write(&backup, b"settings").unwrap();
        let files = trash.join("files");
        let info = trash.join("info");
        for dir in [&files, &info] {
            private_dir(dir).unwrap();
        }
        for i in 0..147 {
            fs::write(files.join(format!("prior-{i}")), b"prior item").unwrap();
            fs::write(info.join(format!("prior-{i}.trashinfo")), b"prior metadata").unwrap();
        }
        let paths: Vec<_> = (0..36)
            .map(|i| {
                let file = a.with_file_name(format!("{i:032x}.png"));
                fs::copy(&a, &file).unwrap();
                file
            })
            .collect();
        let plan = prepare_cache_at(home.path(), &trash, &paths).unwrap();
        let outcome = commit_cache(&plan).unwrap();
        assert_eq!(outcome.moved.len(), 36);
        let (records, _) = read_session(home.path(), &trash, &outcome.session).unwrap();
        let ids = records
            .into_iter()
            .map(|(entry, _, _)| entry.id)
            .collect::<Vec<_>>();
        let selection = prepare_session_at(home.path(), &trash, &outcome.session, &ids).unwrap();
        assert_eq!(purge(&selection).unwrap(), 36);
        for dir in [&files, &info] {
            assert_eq!(fs::read_dir(dir).unwrap().count(), 147);
        }
        for i in 0..147 {
            assert_eq!(
                fs::read(files.join(format!("prior-{i}"))).unwrap(),
                b"prior item"
            );
            assert_eq!(
                fs::read(info.join(format!("prior-{i}.trashinfo"))).unwrap(),
                b"prior metadata"
            );
        }
        assert_eq!(fs::read(backup).unwrap(), b"settings");
        assert!(a.exists() && b.exists());
    }
    #[test]
    fn selected_thumbnail_round_trip() {
        let (home, a, b, trash) = fixture();
        let p = prepare_cache_at(home.path(), &trash, std::slice::from_ref(&a)).unwrap();
        assert!(a.exists() && b.exists() && !trash.exists());
        let outcome = commit_cache(&p).unwrap();
        assert_eq!(outcome.moved, vec![a.clone()]);
        assert!(outcome.skipped.is_empty());
        assert!(!a.exists() && b.exists());
        let (records, _) = read_session(home.path(), &trash, &outcome.session).unwrap();
        assert_eq!(records.len(), 1);
        let id = records[0].0.id.clone();
        let restore_plan =
            prepare_session_at(home.path(), &trash, &outcome.session, &[id]).unwrap();
        assert_eq!(restore(&restore_plan).unwrap(), 1);
        assert!(a.exists() && b.exists());
    }

    #[test]
    fn stale_and_unexpected_files_are_rejected() {
        let (home, a, b, trash) = fixture();
        let mut p = prepare_cache_at(home.path(), &trash, std::slice::from_ref(&a)).unwrap();
        p.items[0].path = b.clone();
        assert!(commit_cache(&p).is_err());
        let p = prepare_cache_at(home.path(), &trash, std::slice::from_ref(&a)).unwrap();
        fs::write(&a, b"changed").unwrap();
        assert!(commit_cache(&p).is_err());
        assert!(a.exists() && b.exists() && !trash.exists());
        let other = home.path().join(".cache/thumbnails/normal/unexpected.png");
        fs::write(&other, b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(prepare_cache_at(home.path(), &trash, &[other]).is_err());
    }
}

/// Permanently delete explicitly confirmed, unchanged standard user thumbnails.
/// The move is journaled first. Only the resulting entries for this selection
/// are eligible for the scoped purge. On failure, the session remains available
/// for review and recovery.
pub fn purge_cache(plan: &CachePlan) -> Result<usize> {
    let outcome = commit_cache(plan)?;
    let session = &outcome.session;
    if outcome.moved.is_empty() {
        bail!(
            "No thumbnails moved or purged. Session {session}. {}",
            outcome.skipped.join(" · ")
        );
    }
    let (records, _) = read_session(&plan.home, &plan.trash, session)
        .with_context(|| format!("Thumbnails moved to Trash; inspect session {session}"))?;
    let moved: HashSet<_> = outcome.moved.iter().collect();
    let ids: Vec<_> = records
        .iter()
        .filter(|(item, _, _)| moved.contains(&item.original))
        .map(|(item, _, _)| item.id.clone())
        .collect();
    if ids.len() != moved.len() {
        bail!(
            "No permanent deletion attempted. Only {} of {} moved thumbnails could be revalidated. Inspect Trash session {session}.",
            ids.len(),
            moved.len()
        );
    }
    let scoped = prepare_session_at(&plan.home, &plan.trash, session, &ids)
        .with_context(|| format!("Thumbnails remain in Trash; inspect session {session}"))?;
    let count = purge(&scoped).with_context(|| {
        format!("Permanent cleanup may be partial; inspect Trash session {session}")
    })?;
    if !outcome.skipped.is_empty() || !outcome.warnings.is_empty() {
        bail!(
            "{count} thumbnails permanently deleted; {} skipped, {} warnings. Inspect session {session}. {}",
            outcome.skipped.len(),
            outcome.warnings.len(),
            outcome
                .skipped
                .iter()
                .chain(outcome.warnings.iter())
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(" · ")
        );
    }
    Ok(count)
}

#[cfg(test)]
mod thumbnail_purge_tests {
    use super::*;
    use std::fs;

    #[test]
    fn purge_only_selected_thumbnail() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".cache/thumbnails/normal");
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("0123456789abcdef0123456789abcdef.png");
        let b = dir.join("abcdef0123456789abcdef0123456789.png");
        fs::write(&a, b"\x89PNG\r\n\x1a\nfirst").unwrap();
        fs::write(&b, b"\x89PNG\r\n\x1a\nsecond").unwrap();
        let trash = home.path().join(".local/share/Trash");
        let plan = prepare_cache_at(home.path(), &trash, std::slice::from_ref(&a)).unwrap();
        assert_eq!(purge_cache(&plan).unwrap(), 1);
        assert!(!a.exists());
        assert_eq!(fs::read(b).unwrap(), b"\x89PNG\r\n\x1a\nsecond");
        for session in sessions_at(&trash).unwrap() {
            assert!(
                read_session(home.path(), &trash, &session)
                    .unwrap()
                    .0
                    .is_empty()
            );
        }
    }

    #[test]
    fn stale_thumbnail_is_never_purged() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".cache/thumbnails/large");
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("0123456789abcdef0123456789abcdef.png");
        fs::write(&a, b"\x89PNG\r\n\x1a\nfirst").unwrap();
        let trash = home.path().join(".local/share/Trash");
        let plan = prepare_cache_at(home.path(), &trash, std::slice::from_ref(&a)).unwrap();
        fs::write(&a, b"updated").unwrap();
        assert!(purge_cache(&plan).is_err());
        assert_eq!(fs::read(a).unwrap(), b"updated");
        assert!(!trash.exists());
    }
}

#[cfg(test)]
mod personal_tests {
    use super::*;
    use std::fs;

    #[test]
    fn personal_plan_is_recoverable_and_cannot_purge() {
        let home = tempfile::tempdir().unwrap();
        let downloads = home.path().join("Downloads");
        fs::create_dir(&downloads).unwrap();
        let selected = downloads.join("installer.deb");
        let other = downloads.join("another.deb");
        fs::write(&selected, b"installer").unwrap();
        fs::write(&other, b"other").unwrap();
        let trash = home.path().join(".local/share/Trash");
        let plan = prepare_selection_at(
            home.path(),
            &trash,
            std::slice::from_ref(&selected),
            SelectionKind::Personal,
        )
        .unwrap();
        assert!(purge_cache(&plan).is_err());
        assert!(commit_cache(&plan).is_err());
        assert!(selected.exists() && other.exists() && !trash.exists());
        let outcome = commit_personal(&plan).unwrap();
        assert_eq!(outcome.moved, vec![selected.clone()]);
        assert!(!selected.exists() && other.exists());
        let (records, _) = read_session(home.path(), &trash, &outcome.session).unwrap();
        assert_eq!(records.len(), 1);
        let id = records[0].0.id.clone();
        let restore_plan =
            prepare_session_at(home.path(), &trash, &outcome.session, &[id]).unwrap();
        assert_eq!(restore(&restore_plan).unwrap(), 1);
        assert_eq!(fs::read(selected).unwrap(), b"installer");
    }

    #[test]
    fn rejects_injected_stale_and_sensitive_personal_files() {
        let home = tempfile::tempdir().unwrap();
        let docs = home.path().join("Documents");
        fs::create_dir(&docs).unwrap();
        let a = docs.join("report.pdf");
        let secret = docs.join("passwords.txt");
        fs::write(&a, b"report").unwrap();
        fs::write(&secret, b"private").unwrap();
        let trash = home.path().join(".local/share/Trash");
        assert!(
            prepare_selection_at(
                home.path(),
                &trash,
                std::slice::from_ref(&secret),
                SelectionKind::Personal
            )
            .is_err()
        );
        let mut plan = prepare_selection_at(
            home.path(),
            &trash,
            std::slice::from_ref(&a),
            SelectionKind::Personal,
        )
        .unwrap();
        plan.items[0].path = secret.clone();
        assert!(commit_personal(&plan).is_err());
        let plan = prepare_selection_at(
            home.path(),
            &trash,
            std::slice::from_ref(&a),
            SelectionKind::Personal,
        )
        .unwrap();
        fs::write(&a, b"changed").unwrap();
        assert!(commit_personal(&plan).is_err());
        assert!(a.exists() && secret.exists() && !trash.exists());
    }
}
