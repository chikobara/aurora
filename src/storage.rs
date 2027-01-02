use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{BufReader, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

// Duplicate candidates are bounded independently of the read-only totals.
const MAX_DUPLICATE_CANDIDATES: usize = 300_000;
const MAX_DEPTH: usize = 64;
const MAX_HASH_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_VERIFY_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_ISSUES: usize = 100;
const TOP_FILES: usize = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderSize {
    pub path: PathBuf,
    /// Logical bytes of unique regular files beneath this folder.
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSize {
    pub path: PathBuf,
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub bytes_per_file: u64,
    pub paths: Vec<PathBuf>,
    /// Logical bytes represented by copies beyond the first.
    pub redundant_bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupPreview {
    pub path: PathBuf,
    pub reason: String,
    pub estimated_bytes: u64,
    pub action: String,
    pub effect: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageReport {
    pub root: PathBuf,
    pub total_bytes: u64,
    pub files: usize,
    pub directories: usize,
    pub skipped_symlinks: usize,
    pub skipped_special: usize,
    pub skipped_mounts: usize,
    pub hard_links_skipped: usize,
    pub entries_examined: usize,
    pub hash_bytes: u64,
    pub verify_bytes: u64,
    pub limited: bool,
    pub limits: Vec<String>,
    pub issue_count: usize,
    pub issues: Vec<String>,
    pub folders: Vec<FolderSize>,
    pub large_files: Vec<FileSize>,
    #[serde(default)]
    pub old_files: Vec<FileSize>,
    pub duplicates: Vec<DuplicateGroup>,
    pub cleanup: Vec<CleanupPreview>,
}

#[derive(Clone)]
struct Candidate {
    path: PathBuf,
    bytes: u64,
    dev: u64,
    ino: u64,
    mtime: i64,
    mtime_nsec: i64,
}
impl Candidate {
    fn matches(&self, m: &Metadata) -> bool {
        m.is_file()
            && m.dev() == self.dev
            && m.ino() == self.ino
            && m.len() == self.bytes
            && m.mtime() == self.mtime
            && m.mtime_nsec() == self.mtime_nsec
    }
    fn open(&self) -> Result<File> {
        // Linux O_NOFOLLOW and O_NONBLOCK prevent following a replaced leaf
        // symlink or blocking on a FIFO substituted for a regular file.
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(0o400000 | 0o4000)
            .open(&self.path)?;
        if !self.matches(&file.metadata()?) {
            bail!("file changed during scan");
        }
        Ok(file)
    }
}
impl StorageReport {
    fn issue(&mut self, message: impl Into<String>) {
        self.issue_count += 1;
        if self.issues.len() < MAX_ISSUES {
            self.issues.push(message.into());
        }
    }
    fn limit(&mut self, message: &str) {
        self.limited = true;
        if !self.limits.iter().any(|s| s == message) {
            self.limits.push(message.into());
        }
    }
}
fn mount_points() -> HashSet<PathBuf> {
    let mut result = HashSet::new();
    if let Ok(data) = fs::read_to_string("/proc/self/mountinfo") {
        for line in data.lines() {
            if let Some(raw) = line.split_whitespace().nth(4) {
                let mut out = Vec::new();
                let b = raw.as_bytes();
                let mut i = 0;
                while i < b.len() {
                    if b[i] == b'\\'
                        && i + 3 < b.len()
                        && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
                    {
                        out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + b[i + 3] - b'0');
                        i += 4;
                    } else {
                        out.push(b[i]);
                        i += 1;
                    }
                }
                use std::os::unix::ffi::OsStringExt;
                result.insert(PathBuf::from(std::ffi::OsString::from_vec(out)));
            }
        }
    }
    result
}
fn hash_file(c: &Candidate) -> Result<blake3::Hash> {
    let mut f = c.open()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 65536];
    let mut remaining = c.bytes;
    while remaining > 0 {
        let n = f.read(&mut buf[..remaining.min(65536) as usize])?;
        if n == 0 {
            bail!("file truncated");
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
    }
    if !c.matches(&f.metadata()?) {
        bail!("file changed while hashing");
    }
    Ok(hasher.finalize())
}
fn equal_files(a: &Candidate, b: &Candidate) -> Result<bool> {
    let mut af = BufReader::new(a.open()?);
    let mut bf = BufReader::new(b.open()?);
    let mut ab = [0u8; 65536];
    let mut bb = [0u8; 65536];
    let mut remaining = a.bytes;
    while remaining > 0 {
        let n = remaining.min(65536) as usize;
        af.read_exact(&mut ab[..n])?;
        bf.read_exact(&mut bb[..n])?;
        if ab[..n] != bb[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    if !a.matches(&af.get_ref().metadata()?) || !b.matches(&bf.get_ref().metadata()?) {
        bail!("file changed during comparison");
    }
    Ok(true)
}

/// Inspect a directory without modifying it. Sizes are logical, deduplicated
/// by device and inode. Hard links are attributed to the first path visited.
pub fn scan(root: &Path) -> Result<StorageReport> {
    scan_with_candidate_limit(root, MAX_DUPLICATE_CANDIDATES)
}

fn scan_with_candidate_limit(root: &Path, candidate_limit: usize) -> Result<StorageReport> {
    let initial =
        fs::symlink_metadata(root).with_context(|| format!("inspect {}", root.display()))?;
    if !initial.is_dir() || initial.file_type().is_symlink() {
        bail!("select a real directory, not a symlink or file");
    }
    let root = root.canonicalize().context("resolve selected directory")?;
    let mounts = mount_points();
    let mut r = StorageReport {
        root: root.clone(),
        total_bytes: 0,
        files: 0,
        directories: 1,
        skipped_symlinks: 0,
        skipped_special: 0,
        skipped_mounts: 0,
        hard_links_skipped: 0,
        entries_examined: 0,
        hash_bytes: 0,
        verify_bytes: 0,
        limited: false,
        limits: vec![],
        issue_count: 0,
        issues: vec![],
        folders: vec![],
        large_files: vec![],
        old_files: vec![],
        duplicates: vec![],
        cleanup: vec![],
    };
    if mounts.is_empty() {
        r.issue("Mount table unavailable; device boundaries are still checked.");
    }
    let mut stack = vec![(root.clone(), 0usize)];
    let mut seen = HashSet::new();
    let mut folders: BTreeMap<PathBuf, u64> = BTreeMap::new();
    let mut sizes: HashMap<u64, Vec<Candidate>> = HashMap::new();
    let mut candidate_count = 0usize;
    let mut large = Vec::new();
    let cutoff = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs()
        .saturating_sub(365 * 86400) as i64;
    while let Some((dir, depth)) = stack.pop() {
        // Check for directory replacement before opening it.
        match (fs::symlink_metadata(&dir), dir.canonicalize()) {
            (Ok(m), Ok(p)) if m.is_dir() && m.dev() == initial.dev() && p == dir => (),
            _ => {
                r.limit("Storage totals may be partial because directories changed or were inaccessible.");
                r.issue(format!(
                    "Directory changed or inaccessible: {}",
                    dir.display()
                ));
                continue;
            }
        }
        let entries = match fs::read_dir(&dir) {
            Ok(it) => it,
            Err(e) => {
                r.limit("Storage totals may be partial because entries were inaccessible.");
                r.issue(format!("{}: {e}", dir.display()));
                continue;
            }
        };
        for entry in entries {
            r.entries_examined += 1;
            let path = match entry {
                Ok(e) => e.path(),
                Err(e) => {
                    r.limit("Storage totals may be partial because entries were inaccessible.");
                    r.issue(format!("{}: {e}", dir.display()));
                    continue;
                }
            };
            let m = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    r.limit("Storage totals may be partial because entries were inaccessible.");
                    r.issue(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            if m.file_type().is_symlink() {
                r.skipped_symlinks += 1;
                continue;
            }
            if m.dev() != initial.dev() || mounts.contains(&path) {
                r.skipped_mounts += 1;
                continue;
            }
            if m.is_dir() {
                r.directories += 1;
                folders.entry(path.clone()).or_default();
                if depth >= MAX_DEPTH {
                    r.limit("Directory depth limit reached.");
                } else {
                    stack.push((path, depth + 1));
                }
            } else if m.is_file() {
                // Single-link files cannot have another hard-link name.
                if m.nlink() > 1 && !seen.insert((m.dev(), m.ino())) {
                    r.hard_links_skipped += 1;
                    continue;
                }
                let bytes = m.len();
                r.files += 1;
                r.total_bytes = r.total_bytes.saturating_add(bytes);
                let mut parent = path.parent();
                while let Some(p) = parent {
                    if p == root {
                        break;
                    }
                    if !p.starts_with(&root) {
                        break;
                    }
                    let n = folders.entry(p.to_path_buf()).or_default();
                    *n = n.saturating_add(bytes);
                    parent = p.parent();
                }
                if m.mtime() > 0 && m.mtime() <= cutoff {
                    r.old_files.push(FileSize {
                        path: path.clone(),
                        bytes,
                    });
                    if r.old_files.len() >= TOP_FILES * 2 {
                        r.old_files.sort_unstable_by(|a, b| {
                            b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path))
                        });
                        r.old_files.truncate(TOP_FILES);
                    }
                }
                large.push(FileSize {
                    path: path.clone(),
                    bytes,
                });
                // Keep the list bounded while walking.
                if large.len() >= TOP_FILES * 2 {
                    large.sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
                    large.truncate(TOP_FILES);
                }
                if bytes > 0 && candidate_count >= candidate_limit {
                    r.limit("Duplicate candidate limit reached; duplicate analysis is partial. Storage totals are unaffected.");
                } else if bytes > 0 {
                    candidate_count += 1;
                    sizes.entry(bytes).or_default().push(Candidate {
                        path,
                        bytes,
                        dev: m.dev(),
                        ino: m.ino(),
                        mtime: m.mtime(),
                        mtime_nsec: m.mtime_nsec(),
                    });
                }
            } else {
                r.skipped_special += 1;
            }
        }
    }
    large.sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
    large.truncate(TOP_FILES);
    r.large_files = large;
    r.old_files
        .sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
    r.old_files.truncate(TOP_FILES);
    let mut folder_list: Vec<_> = folders
        .iter()
        .map(|(path, bytes)| FolderSize {
            path: path.clone(),
            bytes: *bytes,
        })
        .collect();
    folder_list.sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
    r.folders = folder_list;

    // Largest candidate sizes first makes the bounded hashing budget useful.
    let mut buckets: Vec<_> = sizes.into_iter().filter(|(_, v)| v.len() > 1).collect();
    buckets.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
    for (bytes, mut candidates) in buckets {
        candidates.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        let mut hashes: HashMap<blake3::Hash, Vec<Candidate>> = HashMap::new();
        for c in candidates {
            if bytes > MAX_HASH_BYTES.saturating_sub(r.hash_bytes) {
                r.limit("Duplicate hash byte budget reached; some candidates were not hashed. Storage totals are unaffected.");
                continue;
            }
            r.hash_bytes += bytes;
            match hash_file(&c) {
                Ok(hash) => hashes.entry(hash).or_default().push(c),
                Err(e) => r.issue(format!("Hash {}: {e}", c.path.display())),
            }
        }
        for group in hashes.into_values().filter(|v| v.len() > 1) {
            // Compare against a representative of each byte-equal subgroup.
            let mut verified: Vec<Vec<Candidate>> = vec![];
            'candidate: for c in group {
                for subgroup in &mut verified {
                    let cost = bytes.saturating_mul(2);
                    if cost > MAX_VERIFY_BYTES.saturating_sub(r.verify_bytes) {
                        r.limit(
                            "Duplicate verification byte budget reached; some matches were not verified. Storage totals are unaffected.",
                        );
                        continue 'candidate;
                    }
                    r.verify_bytes += cost;
                    match equal_files(&subgroup[0], &c) {
                        Ok(true) => {
                            subgroup.push(c);
                            continue 'candidate;
                        }
                        Ok(false) => (),
                        Err(e) => {
                            r.issue(format!("Compare {}: {e}", c.path.display()));
                            continue 'candidate;
                        }
                    }
                }
                verified.push(vec![c]);
            }
            for subgroup in verified.into_iter().filter(|v| v.len() > 1) {
                let paths: Vec<_> = subgroup.into_iter().map(|c| c.path).collect();
                r.duplicates.push(DuplicateGroup {
                    bytes_per_file: bytes,
                    redundant_bytes: bytes.saturating_mul((paths.len() - 1) as u64),
                    paths,
                });
            }
        }
    }
    r.duplicates.sort_unstable_by(|a, b| {
        b.redundant_bytes
            .cmp(&a.redundant_bytes)
            .then(a.paths.cmp(&b.paths))
    });
    // Only well-known user cache locations are proposed. No directories are
    // removed, and live applications may need to rebuild their caches.
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for name in ["pip", "uv", "thumbnails", "npm"] {
            let path = home.join(".cache").join(name);
            if let Some(bytes) = folders.get(&path)
                && *bytes > 0
            {
                r.cleanup.push(CleanupPreview {
                        path, reason: format!("Regenerable {name} cache"),
                        estimated_bytes: *bytes, action: "Review cache cleanup".into(),
                        effect: "Deferred until cleanup is approved; applications may rebuild or redownload data.".into(),
                    });
            }
        }
    }
    for group in &r.duplicates {
        // Keep the first path. Selection and Trash moves require a separate action.
        for path in group.paths.iter().skip(1) {
            r.cleanup.push(CleanupPreview {
                path: path.clone(),
                reason: "Byte-verified duplicate; keep the first listed copy".into(),
                estimated_bytes: group.bytes_per_file,
                action: "Move selected copy to Trash".into(),
                effect: "Deferred until selected and moved; Trash retains space until emptied."
                    .into(),
            });
        }
    }
    Ok(r)
}

pub fn summary(report: &StorageReport) -> String {
    let mut s = format!(
        "Storage review: {}\n{} logical bytes, {} files, {} directories\n",
        report.root.display(),
        report.total_bytes,
        report.files,
        report.directories
    );
    s.push_str(&format!(
        "Skipped: {} symlinks, {} special files, {} mounts, {} hard links\n",
        report.skipped_symlinks,
        report.skipped_special,
        report.skipped_mounts,
        report.hard_links_skipped
    ));
    s.push_str(&format!(
        "Examined {} entries; hashed {} bytes; verification budget used {} bytes\n",
        report.entries_examined, report.hash_bytes, report.verify_bytes
    ));
    for limit in &report.limits {
        s.push_str(&format!("Limit: {limit}\n"));
    }
    if report.issue_count > 0 {
        s.push_str(&format!(
            "Issues: {} (showing {})\n",
            report.issue_count,
            report.issues.len()
        ));
        for issue in &report.issues {
            s.push_str(&format!("  {issue}\n"));
        }
    }
    s.push_str("\nLargest folders\n");
    for folder in report.folders.iter().take(TOP_FILES) {
        s.push_str(&format!("  {}  {}\n", folder.bytes, folder.path.display()));
    }
    s.push_str("\nLargest files\n");
    for file in &report.large_files {
        s.push_str(&format!("  {}  {}\n", file.bytes, file.path.display()));
    }
    s.push_str("\nLargest files unchanged for at least 365 days (age is not proof of disuse)\n");
    for file in &report.old_files {
        s.push_str(&format!("  {}  {}\n", file.bytes, file.path.display()));
    }
    s.push_str("\nVerified duplicate groups\n");
    for group in &report.duplicates {
        s.push_str(&format!(
            "  {} bytes per file, {} redundant logical bytes\n",
            group.bytes_per_file, group.redundant_bytes
        ));
        for path in &group.paths {
            s.push_str(&format!("    {}\n", path.display()));
        }
    }
    s.push_str("\nSmart cleanup preview (no changes made)\nImmediate space freed: 0 bytes\n");
    for action in &report.cleanup {
        s.push_str(&format!(
            "  {}: {} ({} bytes). {}\n",
            action.action,
            action.path.display(),
            action.estimated_bytes,
            action.effect
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn reviews_without_changing_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("folder")).unwrap();
        fs::write(root.join("original"), b"same content").unwrap();
        fs::write(root.join("folder/copy"), b"same content").unwrap();
        fs::write(root.join("other"), b"diff content").unwrap();
        fs::hard_link(root.join("original"), root.join("hard")).unwrap();
        symlink(root.join("folder"), root.join("link")).unwrap();
        let report = scan(root).unwrap();
        assert_eq!(report.files, 3);
        assert_eq!(report.hard_links_skipped, 1);
        assert_eq!(report.skipped_symlinks, 1);
        assert_eq!(report.duplicates.len(), 1);
        assert_eq!(report.duplicates[0].paths.len(), 2);
        assert_eq!(report.duplicates[0].redundant_bytes, 12);
        assert!(summary(&report).contains("Immediate space freed: 0 bytes"));
        assert!(root.join("folder/copy").exists());
        assert!(serde_json::to_string(&report).is_ok());
    }

    #[test]
    fn duplicate_budget_does_not_limit_totals() {
        let temp = tempfile::tempdir().unwrap();
        for index in 0..8 {
            fs::write(temp.path().join(format!("file-{index}")), b"same").unwrap();
        }
        let report = scan_with_candidate_limit(temp.path(), 2).unwrap();
        assert_eq!(report.files, 8);
        assert_eq!(report.total_bytes, 32);
        assert_eq!(report.entries_examined, 8);
        assert_eq!(report.duplicates.len(), 1);
        assert_eq!(report.duplicates[0].paths.len(), 2);
        assert!(
            report
                .limits
                .iter()
                .any(|s| s.contains("Duplicate candidate"))
        );
        assert!(
            !report
                .limits
                .iter()
                .any(|s| s.contains("Storage totals may be partial"))
        );
    }

    // Exercise the former traversal cutoff on demand without slowing the normal suite.
    #[test]
    #[ignore = "creates 200,001 directory entries"]
    fn traverses_past_former_entry_limit() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("original"), b"x").unwrap();
        for index in 0..200_001 {
            symlink("original", temp.path().join(format!("link-{index}"))).unwrap();
        }
        let report = scan(temp.path()).unwrap();
        assert_eq!(report.entries_examined, 200_002);
        assert_eq!(report.total_bytes, 1);
        assert_eq!(report.skipped_symlinks, 200_001);
        assert!(!report.limited);
    }

    #[test]
    fn rejects_symlink_root_and_regular_file() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("file"), b"x").unwrap();
        symlink(temp.path(), temp.path().join("link")).unwrap();
        assert!(scan(&temp.path().join("link")).is_err());
        assert!(scan(&temp.path().join("file")).is_err());
    }
}
