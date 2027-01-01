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
fn current_executables() -> Result<[BTreeSet<OsString>; 2]> {
    let uid = fs::metadata("/proc/self")
        .context("Cannot identify current user")?
        .uid();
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

fn owners(paths: &BTreeSet<OsString>) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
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
            // Pacman returns the number of unowned files, including mixed batches.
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
            let name = line.trim();
            if valid_package_name(name) {
                names.insert(name.to_owned());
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
        if package.source != "pacman" {
            continue;
        }
        if let Some(&at) = seen.get(&package.name) {
            package.last_seen = Some(at);
            package.reason.push_str(
                "; executable observed in an opt-in process snapshot; launch source unknown",
            );
        }
    }
}

/// Read existing observations without creating a database or sampling processes.
/// A missing observation provides no evidence of inactivity.
pub fn enrich(report: &mut crate::Report) -> Result<()> {
    let path = database_path()?;
    apply_seen(report, &read_seen(&path)?);
    if path.exists() {
        let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if db.table_exists(None, "sources")? {
            let mut query =
                db.prepare("SELECT package,last_seen FROM sources WHERE kind='service'")?;
            let services = query
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?)))?
                .collect::<rusqlite::Result<HashMap<_, _>>>()?;
            for p in &mut report.packages {
                if p.source == "pacman"
                    && let Some(at) = services.get(&p.name)
                {
                    p.reason.push_str(&format!(" · Background service observed at {at}. Removing it may interrupt automation"));
                }
            }
        }
    }
    Ok(())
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
        assert!(report.packages[0].reason.contains("launch source unknown"));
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
    fn package_names_reject_paths() {
        assert!(valid_package_name("lib32-foo"));
        assert!(!valid_package_name("/usr/bin/foo"));
        assert!(!valid_package_name(""));
    }
}
