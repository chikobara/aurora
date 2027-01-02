use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, params};
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 86_400;

fn timestamp() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn database_path() -> Result<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/state"))
        })
        .context("No absolute XDG_STATE_HOME or HOME is available")?;
    Ok(state.join("aurora/usage.sqlite3"))
}

fn is_service(cgroup: &str) -> bool {
    cgroup.lines().any(|entry| {
        entry.rsplit('/').next().is_some_and(|s| {
            s.ends_with(".service") && !s.starts_with("user@") && !s.starts_with("app-")
        })
    })
}
fn owned_by_user(status: &str, uid: u32) -> bool {
    status
        .lines()
        .find_map(|line| {
            let fields = line.strip_prefix("Uid:")?;
            let mut ids = fields.split_whitespace();
            Some(ids.next()?.parse::<u32>().ok()? == uid && ids.next()?.parse::<u32>().ok()? == uid)
        })
        .unwrap_or(false)
}
fn current_executables() -> Result<[BTreeSet<OsString>; 2]> {
    let uid = unsafe { libc::getuid() };
    if uid != unsafe { libc::geteuid() } {
        bail!("Process observation requires matching real and effective user IDs");
    }
    let mut paths: [BTreeSet<OsString>; 2] = Default::default();
    for entry in fs::read_dir("/proc")
        .context("Cannot read process list")?
        .flatten()
    {
        let name = entry.file_name();
        if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let path = entry.path();
        if !fs::metadata(&path).is_ok_and(|m| m.uid() == uid) {
            continue;
        }
        if !fs::read_to_string(path.join("status")).is_ok_and(|s| owned_by_user(&s, uid)) {
            continue;
        }
        if let Ok(exe) = fs::read_link(path.join("exe")) {
            // Deleted executables have a suffix and cannot be reliably mapped.
            if exe.is_absolute() && !exe.as_os_str().to_string_lossy().ends_with(" (deleted)") {
                let service = fs::read_to_string(path.join("cgroup")).is_ok_and(|s| is_service(&s));
                paths[usize::from(service)].insert(exe.into_os_string());
            }
        }
    }
    Ok(paths)
}

fn valid_package_name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
}

// Keep legacy Pacman keys unchanged. Other backends have a source prefix so
// equal package names from different databases cannot share observations.
fn owner_key(source: &str, name: &str) -> String {
    if source == "pacman" {
        name.to_owned()
    } else {
        format!("{source}:{name}")
    }
}

fn owners(paths: &BTreeSet<OsString>) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    if Path::new("/var/lib/pacman/local").is_dir() {
        let paths: Vec<_> = paths.iter().collect();
        for batch in paths.chunks(128) {
            let out = Command::new("/usr/bin/pacman")
                .args(["-Qqo", "--"])
                .args(batch.iter().copied())
                .env("LC_ALL", "C")
                .output()
                .context("Cannot run Pacman ownership query")?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr);
                let unowned_only = out.status.code().is_some()
                    && !err.trim().is_empty()
                    && err
                        .lines()
                        .filter(|l| !l.trim().is_empty())
                        .all(|l| l.starts_with("error: No package owns "));
                if !unowned_only {
                    bail!("Pacman ownership query failed ({})", out.status);
                }
            }
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                if valid_package_name(line.trim()) {
                    names.insert(line.trim().to_owned());
                }
            }
        }
    }
    let paths: Vec<_> = paths.iter().map(PathBuf::from).collect();
    let dpkg = if Path::new("/var/lib/dpkg/status").is_file() {
        crate::commands::dpkg_owners(&paths)
    } else {
        Default::default()
    };
    for owner in dpkg.values() {
        names.insert(owner_key(owner.source, &owner.name));
    }
    if Path::new("/usr/lib/sysimage/rpm").exists() || Path::new("/var/lib/rpm").exists() {
        for path in paths {
            if dpkg.contains_key(&path) {
                continue;
            }
            if let Some(owner) = crate::commands::owner_for(&path)
                && owner.source != "pacman"
            {
                names.insert(owner_key(owner.source, &owner.name));
            }
        }
    }
    Ok(names)
}

fn open_writer(path: &Path) -> Result<Connection> {
    let dir = path.parent().context("Missing usage state directory")?;
    fs::create_dir_all(dir).context("Cannot create usage state directory")?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    // Create with restrictive permissions before SQLite opens the file.
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS package_seen (
             package TEXT PRIMARY KEY, last_seen INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sources (package TEXT NOT NULL, kind TEXT NOT NULL, last_seen INTEGER NOT NULL, PRIMARY KEY(package,kind));
         CREATE TABLE IF NOT EXISTS coverage(day INTEGER PRIMARY KEY, count INTEGER NOT NULL, latest INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS daily_samples (
             package TEXT NOT NULL, day INTEGER NOT NULL, count INTEGER NOT NULL,
             PRIMARY KEY (package, day)
         );",
    )?;
    Ok(conn)
}

fn record(
    conn: &mut Connection,
    groups: &[BTreeSet<String>; 2],
    at: u64,
    retention: u64,
) -> Result<()> {
    let names = groups[0].union(&groups[1]);
    let day = at / DAY;
    let tx = conn.transaction()?;
    for (kind, group) in ["unknown", "service"].into_iter().zip(groups) {
        for name in group {
            tx.execute("INSERT INTO sources VALUES (?1,?2,?3) ON CONFLICT(package,kind) DO UPDATE SET last_seen=MAX(last_seen,excluded.last_seen)",params![name,kind,at])?;
        }
    }
    tx.execute("INSERT INTO coverage VALUES (?1,1,?2) ON CONFLICT(day) DO UPDATE SET count=count+1, latest=MAX(latest,excluded.latest)",params![day,at])?;
    for name in names {
        tx.execute(
            "INSERT INTO package_seen(package,last_seen) VALUES (?1,?2)
             ON CONFLICT(package) DO UPDATE SET last_seen=MAX(last_seen,excluded.last_seen)",
            params![name, at],
        )?;
        tx.execute(
            "INSERT INTO daily_samples(package,day,count) VALUES (?1,?2,1)
             ON CONFLICT(package,day) DO UPDATE SET count=count+1",
            params![name, day],
        )?;
    }
    tx.execute(
        "DELETE FROM coverage WHERE day < ?1",
        [day.saturating_sub(retention - 1)],
    )?;
    tx.execute(
        "DELETE FROM daily_samples WHERE day < ?1",
        [day.saturating_sub(retention - 1)],
    )?;
    tx.commit()?;
    Ok(())
}

/// Take one opt-in snapshot. Each observed package counts once per invocation.
/// Executable paths and process arguments are never saved.
pub fn sample() -> Result<usize> {
    let [unknown, services] = current_executables()?;
    let groups = [owners(&unknown)?, owners(&services)?];
    let retention = crate::preferences::settings()?.retention_days;
    let mut conn = open_writer(&database_path()?)?;
    record(&mut conn, &groups, timestamp()?, retention)?;
    Ok(groups[0].union(&groups[1]).count())
}

fn read_seen(path: &Path) -> Result<HashMap<String, u64>> {
    if !path.try_exists()? {
        return Ok(HashMap::new());
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = conn.prepare("SELECT package,last_seen FROM package_seen")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
}

fn apply_seen(report: &mut crate::Report, seen: &HashMap<String, u64>) {
    for package in &mut report.packages {
        if !matches!(package.source.as_str(), "pacman" | "dpkg" | "dnf") {
            continue;
        }
        if let Some(&at) = seen.get(&owner_key(&package.source, &package.name)) {
            package.last_seen = Some(at);
            package
                .reason
                .push_str("; executable observed locally; launch source may be unknown");
        }
    }
}

/// Record an explicit successful spawn. Only package identity and time are stored.
fn record_launch(conn: &mut Connection, key: &str, at: u64) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO package_seen VALUES (?1,?2)
        ON CONFLICT(package) DO UPDATE SET last_seen=MAX(last_seen,excluded.last_seen)",
        params![key, at],
    )?;
    tx.execute(
        "INSERT INTO sources VALUES (?1,'explicit',?2)
        ON CONFLICT(package,kind) DO UPDATE SET last_seen=MAX(last_seen,excluded.last_seen)",
        params![key, at],
    )?;
    tx.commit()?;
    Ok(())
}

/// Launch a command explicitly and record package evidence after a successful spawn.
/// Arguments and paths are never written to the observation database.
pub fn launch(
    command: &std::ffi::OsStr,
    args: &[OsString],
) -> Result<(std::process::Child, Result<bool>)> {
    if unsafe { libc::getuid() != libc::geteuid() || libc::getgid() != libc::getegid() } {
        bail!("Launch observation requires matching real and effective credentials");
    }
    let path = crate::commands::resolve(command)?;
    use std::os::unix::fs::PermissionsExt;
    if fs::metadata(&path)?.permissions().mode() & 0o6000 != 0 {
        bail!("Launch observation does not support set-ID executables");
    }
    let child = Command::new(&path)
        .args(args)
        .spawn()
        .context("Could not launch executable")?;
    let recorded = (|| {
        let Some(owner) = crate::commands::owner_for(&path).or_else(|| {
            path.canonicalize()
                .ok()
                .and_then(|p| crate::commands::owner_for(&p))
        }) else {
            return Ok(false);
        };
        let mut conn = open_writer(&database_path()?)?;
        record_launch(
            &mut conn,
            &owner_key(owner.source, &owner.name),
            timestamp()?,
        )?;
        Ok(true)
    })();
    Ok((child, recorded))
}

/// Read existing observations without creating a database or sampling processes.
/// A missing observation provides no evidence of inactivity.
pub fn enrich(report: &mut crate::Report) -> Result<()> {
    enrich_with_days(report).map(|_| ())
}

/// Calendar days with actual process samples. Explicit launches alone do not
/// provide coverage of other applications or of the intervening days.
pub(crate) fn enrich_with_days(report: &mut crate::Report) -> Result<Vec<u64>> {
    let mut days = Vec::new();
    let path = database_path()?;
    apply_seen(report, &read_seen(&path)?);
    if path.exists() {
        let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if db.table_exists(None, "coverage")? {
            days = db
                .prepare("SELECT day FROM coverage WHERE count > 0 AND day <= ?1 ORDER BY day")?
                .query_map([report.scanned_at / DAY], |row| row.get::<_, u64>(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
        if db.table_exists(None, "sources")? {
            let mut query =
                db.prepare("SELECT package,last_seen FROM sources WHERE kind='service'")?;
            let services = query
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?)))?
                .collect::<rusqlite::Result<HashMap<_, _>>>()?;
            let mut query =
                db.prepare("SELECT package,last_seen FROM sources WHERE kind='explicit'")?;
            let launches = query
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?)))?
                .collect::<rusqlite::Result<HashMap<_, _>>>()?;
            for p in &mut report.packages {
                if matches!(p.source.as_str(), "pacman" | "dpkg" | "dnf")
                    && let Some(at) = launches.get(&owner_key(&p.source, &p.name))
                {
                    p.reason
                        .push_str(&format!(" · Explicit launch recorded at {at}"));
                }
                if matches!(p.source.as_str(), "pacman" | "dpkg" | "dnf")
                    && let Some(at) = services.get(&owner_key(&p.source, &p.name))
                {
                    p.reason.push_str(&format!(" · Background service observed at {at}. Removing it may interrupt automation"));
                }
            }
        }
    }
    Ok(days)
}

#[derive(serde::Serialize, Default)]
pub struct Coverage {
    pub sampled_days: u64,
    pub samples: u64,
    pub last_sample: Option<u64>,
}
pub fn coverage() -> Result<Coverage> {
    let path = database_path()?;
    if !path.exists() {
        return Ok(Coverage::default());
    }
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if !db.table_exists(None, "coverage")? {
        return Ok(Coverage::default());
    }
    Ok(db.query_row(
        "SELECT COUNT(*),COALESCE(SUM(count),0),MAX(latest) FROM coverage",
        [],
        |row| {
            Ok(Coverage {
                sampled_days: row.get(0)?,
                samples: row.get(1)?,
                last_sample: row.get(2)?,
            })
        },
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn records_daily_counts_and_keeps_old_last_seen() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("aurora/usage.sqlite3");
        assert!(read_seen(&path).unwrap().is_empty());
        assert!(!path.exists());
        let mut conn = open_writer(&path).unwrap();
        let names = [BTreeSet::from(["firefox".to_owned()]), BTreeSet::new()];
        record(&mut conn, &names, DAY * 10 + 3, 365).unwrap();
        record(&mut conn, &names, DAY * 10 + 7, 365).unwrap();
        let count: u64 = conn
            .query_row("SELECT count FROM daily_samples", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
        record(&mut conn, &Default::default(), DAY * 400, 365).unwrap();
        let rows: u64 = conn
            .query_row("SELECT COUNT(*) FROM daily_samples", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        assert_eq!(read_seen(&path).unwrap()["firefox"], DAY * 10 + 7);
    }
    #[test]
    fn enrichment_only_affects_pacman_matches() {
        let mut report = crate::Report::default();
        for source in ["pacman", "flatpak"] {
            report.packages.push(crate::Package {
                name: "firefox".into(),
                source: source.into(),
                ..Default::default()
            });
        }
        apply_seen(&mut report, &HashMap::from([("firefox".into(), 42)]));
        assert_eq!(report.packages[0].last_seen, Some(42));
        assert_eq!(report.packages[1].last_seen, None);
        assert!(
            report.packages[0]
                .reason
                .contains("launch source may be unknown")
        );
    }
    #[test]
    fn separates_daemon_context_from_uncertain_launches() {
        assert!(is_service("0::/user.slice/syncthing.service"));
        assert!(!is_service("0::/user.slice/app-gnome-browser.service"));
        assert!(!is_service(
            "0::/user.slice/user@1000.service/app.slice/session.scope"
        ));
    }
    #[test]
    fn excludes_other_or_privileged_user_processes() {
        assert!(owned_by_user(
            "Name: test\nUid:\t1000\t1000\t1000\t1000",
            1000
        ));
        assert!(!owned_by_user("Uid:\t1000\t0\t0\t0", 1000));
        assert!(!owned_by_user("Uid:\t1001\t1001\t1001\t1001", 1000));
        assert!(!owned_by_user("Name: missing", 1000));
    }
    #[test]
    fn package_names_reject_paths() {
        assert!(valid_package_name("lib32-foo"));
        assert!(!valid_package_name("/usr/bin/foo"));
        assert!(!valid_package_name(""));
    }

    #[test]
    fn explicit_launch_persists_only_identity_time_and_classification() {
        let tmp = tempfile::tempdir().unwrap();
        let mut db = open_writer(&tmp.path().join("aurora/usage.sqlite3")).unwrap();
        let key = owner_key("dpkg", "example:amd64");
        record_launch(&mut db, &key, 123).unwrap();
        record_launch(&mut db, &key, 100).unwrap();
        let row: (String, String, u64) = db
            .query_row("SELECT package,kind,last_seen FROM sources", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("dpkg:example:amd64".into(), "explicit".into(), 123));
        let samples: u64 = db
            .query_row("SELECT COUNT(*) FROM coverage", [], |r| r.get(0))
            .unwrap();
        assert_eq!(samples, 0);
        assert_ne!(owner_key("pacman", "example"), owner_key("dpkg", "example"));
        assert_ne!(owner_key("dnf", "example"), owner_key("dpkg", "example"));
    }

    #[test]
    fn cross_distribution_evidence_does_not_cross_sources() {
        let mut report = crate::Report::default();
        for source in ["pacman", "dpkg", "dnf", "flatpak"] {
            report.packages.push(crate::Package {
                name: "example".into(),
                source: source.into(),
                ..Default::default()
            });
        }
        apply_seen(
            &mut report,
            &HashMap::from([(owner_key("dpkg", "example"), 42)]),
        );
        assert_eq!(
            report
                .packages
                .iter()
                .map(|p| p.last_seen)
                .collect::<Vec<_>>(),
            vec![None, Some(42), None, None]
        );
    }
}
