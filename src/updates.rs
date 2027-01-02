//! Read-only update evidence from existing local package indexes.
use serde::Serialize;
use std::{
    fs,
    io::{self, Read},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const OUTPUT_LIMIT: usize = 2 * 1024 * 1024;
const ENTRY_LIMIT: usize = 10_000;
const INDEX_VISITS: usize = 4096;
const TIME_LIMIT: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Update {
    pub name: String,
    pub source: String,
    pub current: String,
    pub available: String,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct UpdateReport {
    pub entries: Vec<Update>,
    pub warnings: Vec<String>,
}

fn valid_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 512
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"@._+~:-".contains(&c))
}

fn entry(source: &str, name: &str, current: &str, available: &str) -> Result<Update, String> {
    if !valid_token(name)
        || !valid_token(current)
        || !valid_token(available)
        || current == available
    {
        return Err("unrecognized update record".into());
    }
    Ok(Update {
        name: name.into(),
        source: source.into(),
        current: current.into(),
        available: available.into(),
    })
}

fn parse(source: &str, output: &str) -> Result<Vec<Update>, String> {
    let mut entries = Vec::new();
    for line in output.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if source == "apt" && matches!(line, "Listing..." | "Listing... Done") {
            continue;
        }
        let fields: Vec<_> = line.split_whitespace().collect();
        let item = match source {
            "pacman"
                if fields.len() >= 4
                    && fields[2] == "->"
                    && (fields.len() == 4 || (fields.len() == 5 && fields[4] == "[ignored]")) =>
            {
                entry(source, fields[0], fields[1], fields[3])?
            }
            "apt" if fields.len() >= 6 => {
                let (name, suite) = fields[0].split_once('/').ok_or("unrecognized APT record")?;
                if suite.is_empty()
                    || fields[3] != "[upgradable"
                    || fields[4] != "from:"
                    || fields.len() != 6
                    || !fields[5].ends_with(']')
                {
                    return Err("unrecognized APT record".into());
                }
                entry(source, name, fields[5].trim_end_matches(']'), fields[1])?
            }
            "dnf" if fields.len() == 3 && fields[0].contains('.') => {
                entry(source, fields[0], "unknown", fields[1])?
            }
            _ => return Err(format!("unrecognized {source} output")),
        };
        entries.push(item);
        if entries.len() > ENTRY_LIMIT {
            return Err("update count limit exceeded".into());
        }
    }
    let unique = entries
        .iter()
        .map(|e| &e.name)
        .collect::<std::collections::BTreeSet<_>>();
    if unique.len() != entries.len() {
        return Err("duplicate update records".into());
    }
    Ok(entries)
}

fn nonblocking(fd: i32) -> io::Result<()> {
    // Set O_NONBLOCK on the read ends so both pipes and the deadline are serviced.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn drain(reader: &mut impl Read, buffer: &mut Vec<u8>) -> Result<bool, String> {
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => return Ok(true),
            Ok(n) => {
                if buffer.len() + n > OUTPUT_LIMIT {
                    return Err("output limit exceeded".into());
                }
                buffer.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn query(program: &str, args: &[&str]) -> Result<(i32, String, String), String> {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("PATH", "/usr/bin")
        .env("LC_ALL", "C");
    if program == "/usr/bin/dnf" {
        for key in ["HOME", "XDG_CACHE_HOME"] {
            if let Some(value) = std::env::var_os(key).filter(|v| Path::new(v).is_absolute()) {
                command.env(key, value);
            }
        }
    }
    let mut child = command
        .current_dir("/")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let mut stdout = child.stdout.take().ok_or("missing stdout")?;
        let mut stderr = child.stderr.take().ok_or("missing stderr")?;
        nonblocking(stdout.as_raw_fd()).map_err(|e| e.to_string())?;
        nonblocking(stderr.as_raw_fd()).map_err(|e| e.to_string())?;
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let deadline = Instant::now() + TIME_LIMIT;
        loop {
            let out_done = drain(&mut stdout, &mut out)?;
            let err_done = drain(&mut stderr, &mut err)?;
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())?
                && out_done
                && err_done
            {
                return Ok((
                    status.code().ok_or("query terminated by signal")?,
                    String::from_utf8(out).map_err(|_| "invalid output encoding")?,
                    String::from_utf8(err).map_err(|_| "invalid error encoding")?,
                ));
            }
            if Instant::now() >= deadline {
                return Err("query timed out".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn has_apt_index(root: &Path) -> bool {
    fs::read_dir(root)
        .ok()
        .into_iter()
        .flatten()
        .take(INDEX_VISITS)
        .filter_map(Result::ok)
        .any(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let packages = n.ends_with("_Packages")
                || [".lz4", ".xz", ".gz", ".zst", ".bz2"]
                    .iter()
                    .any(|suffix| n.ends_with(&format!("_Packages{suffix}")));
            packages
                && e.file_type().is_ok_and(|t| t.is_file())
                && e.metadata().is_ok_and(|m| m.len() > 0)
        })
}

fn has_pacman_index(root: &Path) -> bool {
    fs::read_dir(root)
        .ok()
        .into_iter()
        .flatten()
        .take(INDEX_VISITS)
        .filter_map(Result::ok)
        .any(|e| {
            e.path().extension().is_some_and(|ext| ext == "db")
                && e.metadata().is_ok_and(|m| m.is_file() && m.len() > 0)
        })
}

fn has_dnf_index(roots: &[PathBuf]) -> bool {
    let mut pending = roots
        .iter()
        .map(|p| (p.clone(), 0usize))
        .collect::<Vec<_>>();
    let mut visits = 0;
    while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for e in entries.flatten() {
            visits += 1;
            if visits > INDEX_VISITS {
                return false;
            }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() && depth < 5 {
                pending.push((e.path(), depth + 1));
            }
            if kind.is_file()
                && e.file_name() == "repomd.xml"
                && e.metadata().is_ok_and(|m| m.len() > 0)
            {
                return true;
            }
        }
    }
    false
}

fn collect_result(
    source: &str,
    result: Result<(i32, String, String), String>,
) -> Result<Vec<Update>, String> {
    let (status, out, err) = result?;
    // pacman -Qu exits 1 with empty output when the query matches no packages.
    if source == "pacman" && status == 1 && out.trim().is_empty() && err.trim().is_empty() {
        return Ok(Vec::new());
    }
    let accepted = status == 0 || (source == "dnf" && status == 100);
    let benign_apt_notice = source == "apt"
        && err.trim()
            == "WARNING: apt does not have a stable CLI interface. Use with caution in scripts.";
    if !accepted || (!err.trim().is_empty() && !benign_apt_notice) {
        return Err(format!(
            "query failed or reported warnings (status {status})"
        ));
    }
    let entries = parse(source, &out)?;
    if source == "dnf" && ((status == 100) == entries.is_empty()) {
        return Err("inconsistent DNF status".into());
    }
    Ok(entries)
}

fn rpm_current(entries: &mut [Update], output: &str) -> Result<(), String> {
    use std::collections::{BTreeMap, BTreeSet};
    let wanted = entries
        .iter()
        .map(|e| e.name.clone())
        .collect::<BTreeSet<_>>();
    let mut found = BTreeMap::new();
    for line in output.lines() {
        let (name, version) = line.split_once(' ').ok_or("unrecognized RPM inventory")?;
        if !valid_token(name) || !valid_token(version) {
            return Err("unrecognized RPM inventory".into());
        }
        if wanted.contains(name) {
            let version = version.strip_prefix("0:").unwrap_or(version);
            if found.insert(name, version).is_some() {
                return Err("multiple installed RPM versions for an update".into());
            }
        }
    }
    for update in entries {
        let current = found
            .get(update.name.as_str())
            .ok_or("installed RPM version unavailable")?;
        if *current == update.available {
            return Err("RPM version did not change".into());
        }
        update.current = (*current).into();
    }
    Ok(())
}

/// Inspect only existing indexes. No refresh, elevation or network commands are used.
pub fn review() -> UpdateReport {
    let mut report = UpdateReport::default();
    let mut dnf_roots = vec![
        PathBuf::from("/var/cache/dnf"),
        PathBuf::from("/var/cache/libdnf5"),
    ];
    if let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        dnf_roots.push(home.join(".cache/dnf"));
        dnf_roots.push(home.join(".cache/libdnf5"));
    }
    if let Some(cache) = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        dnf_roots.push(cache.join("dnf"));
        dnf_roots.push(cache.join("libdnf5"));
    }
    let managers: &[(&str, &str, &[&str])] = &[
        ("pacman", "/usr/bin/pacman", &["-Qu"]),
        (
            "apt",
            "/usr/bin/apt",
            &[
                "-o",
                "Dir::Cache::pkgcache=",
                "-o",
                "Dir::Cache::srcpkgcache=",
                "list",
                "--upgradable",
            ],
        ),
        (
            "dnf",
            "/usr/bin/dnf",
            &[
                "--cacheonly",
                "--noplugins",
                "--quiet",
                "--setopt=logfilelevel=0",
                "check-update",
            ],
        ),
    ];
    let mut supported = false;
    for &(source, program, args) in managers {
        if !Path::new(program).is_file() {
            continue;
        }
        supported = true;
        let index = match source {
            "pacman" => has_pacman_index(Path::new("/var/lib/pacman/sync")),
            "apt" => has_apt_index(Path::new("/var/lib/apt/lists")),
            _ => has_dnf_index(&dnf_roots),
        };
        if !index {
            report.warnings.push(format!(
                "{source}: local indexes unavailable or inspection limit reached"
            ));
            continue;
        }
        match collect_result(source, query(program, args)) {
            Ok(mut entries) => {
                if source == "dnf" && !entries.is_empty() {
                    let result = query(
                        "/usr/bin/rpm",
                        &[
                            "-qa",
                            "--qf",
                            "%{NAME}.%{ARCH} %{EPOCHNUM}:%{VERSION}-%{RELEASE}\n",
                        ],
                    )
                    .and_then(|(status, out, err)| {
                        if status != 0 || !err.trim().is_empty() {
                            return Err("RPM inventory unavailable".into());
                        }
                        rpm_current(&mut entries, &out)
                    });
                    if let Err(e) = result {
                        report.warnings.push(format!("dnf: {e}"));
                        continue;
                    }
                }
                report.entries.extend(entries);
            }
            Err(e) => report.warnings.push(format!("{source}: {e}")),
        }
    }
    if !supported {
        report
            .warnings
            .push("No supported local package manager found".into());
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_local_manager_records() {
        let p = parse("pacman", "linux 6.1-1 -> 6.2-1\nfoo 1 -> 2 [ignored]\n").unwrap();
        assert_eq!(p.len(), 2);
        let a = parse(
            "apt",
            "Listing... Done\nfoo/stable 2 amd64 [upgradable from: 1]\n",
        )
        .unwrap();
        assert_eq!(a[0].current, "1");
        let d = parse("dnf", "foo.x86_64 2-1 updates\n").unwrap();
        assert_eq!(d[0].current, "unknown");
    }
    #[test]
    fn rejects_partial_or_ambiguous_evidence() {
        assert!(parse("pacman", "foo 1 -> 2\nmalformed").is_err());
        assert!(parse("apt", "foo/stable 2 amd64 [installed]").is_err());
        assert!(collect_result("dnf", Ok((100, "".into(), "".into()))).is_err());
        assert!(collect_result("dnf", Ok((0, "foo.x86_64 2 updates".into(), "".into()))).is_err());
        assert!(collect_result("pacman", Ok((1, "".into(), "failed".into()))).is_err());
        assert!(
            collect_result("pacman", Ok((1, "".into(), "".into())))
                .unwrap()
                .is_empty()
        );
        assert!(collect_result("apt", Ok((0, "Listing...".into(), "warning".into()))).is_err());
        assert!(collect_result("dnf", Ok((100, "foo.x86_64 2 updates".into(), "".into()))).is_ok());
    }
    #[test]
    fn rpm_inventory_must_identify_a_single_current_version() {
        let mut entries = parse("dnf", "foo.x86_64 2-1 updates").unwrap();
        assert!(rpm_current(&mut entries, "foo.x86_64 0:1-1\n").is_ok());
        assert_eq!(entries[0].current, "1-1");
        assert!(rpm_current(&mut entries, "foo.x86_64 0:1-1\nfoo.x86_64 0:1-2\n").is_err());
        assert!(rpm_current(&mut entries, "other.x86_64 0:1-1\n").is_err());
    }
    #[test]
    fn indexes_require_local_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!has_apt_index(dir.path()));
        assert!(!has_pacman_index(dir.path()));
        assert!(!has_dnf_index(&[dir.path().to_owned()]));
        fs::write(dir.path().join("repo_Packages.lz4"), b"index").unwrap();
        fs::write(dir.path().join("core.db"), b"index").unwrap();
        fs::write(dir.path().join("repomd.xml"), b"index").unwrap();
        assert!(has_apt_index(dir.path()));
        assert!(has_pacman_index(dir.path()));
        assert!(has_dnf_index(&[dir.path().to_owned()]));
    }
}
