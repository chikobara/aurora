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
const RETENTION_DAYS: u64 = 365;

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

fn current_executables() -> Result<BTreeSet<OsString>> {
    let uid = fs::metadata("/proc/self")
        .context("Cannot identify current user")?
        .uid();
    let mut paths = BTreeSet::new();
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
                paths.insert(exe.into_os_string());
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
         CREATE TABLE IF NOT EXISTS daily_samples (
             package TEXT NOT NULL, day INTEGER NOT NULL, count INTEGER NOT NULL,
             PRIMARY KEY (package, day)
         );",
    )?;
    Ok(conn)
}

fn record(conn: &mut Connection, names: &BTreeSet<String>, at: u64) -> Result<()> {
    let day = at / DAY;
    let tx = conn.transaction()?;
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
    // Keep the current day plus the preceding 364 days. Retain last_seen indefinitely.
    tx.execute(
        "DELETE FROM daily_samples WHERE day < ?1",
        [day.saturating_sub(RETENTION_DAYS - 1)],
    )?;
    tx.commit()?;
    Ok(())
}

/// Take one opt-in snapshot. Each observed package counts once per invocation.
/// Executable paths and process arguments are never saved.
pub fn sample() -> Result<usize> {
    let names = owners(&current_executables()?)?;
    let mut conn = open_writer(&database_path()?)?;
    record(&mut conn, &names, timestamp()?)?;
    Ok(names.len())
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
    apply_seen(report, &read_seen(&database_path()?)?);
    Ok(())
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
        let names = BTreeSet::from(["firefox".to_owned()]);
        record(&mut conn, &names, DAY * 10 + 3).unwrap();
        record(&mut conn, &names, DAY * 10 + 7).unwrap();
        let count: u64 = conn
            .query_row("SELECT count FROM daily_samples", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
        record(&mut conn, &BTreeSet::new(), DAY * 400).unwrap();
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
    fn package_names_reject_paths() {
        assert!(valid_package_name("lib32-foo"));
        assert!(!valid_package_name("/usr/bin/foo"));
        assert!(!valid_package_name(""));
    }
}
