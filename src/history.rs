use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, params};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_HISTORY: u64 = 32 * 1024 * 1024;
const MAX_RECORDS: usize = 500_000;
const MAX_DATABASE_BYTES: u64 = 512 * 1024 * 1024;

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
    Ok(state.join("aurora/history.sqlite3"))
}

// Only literal, simple command lines are considered. No shell is invoked.
fn executable(command: &str) -> Option<String> {
    if command.is_empty() || command.len() > 8192 {
        return None;
    }
    if !command
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" \t._+/-=:,@%".contains(&b))
    {
        return None;
    }
    let mut words = command.split_whitespace();
    let first = words.next()?;
    let name = if let Some(n) = first
        .strip_prefix("/usr/bin/")
        .or_else(|| first.strip_prefix("/bin/"))
    {
        n
    } else {
        first
    };
    if name.is_empty()
        || name.contains('/')
        || name.contains('=')
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
    {
        return None;
    }
    Some(name.to_owned())
}

fn parse_history(text: &str, now: u64) -> HashMap<String, u64> {
    let mut found = HashMap::new();
    let mut bash_time = None;
    let mut records = 0;
    for line in text.lines() {
        if records >= MAX_RECORDS {
            break;
        }
        let entry = if let Some(rest) = line.strip_prefix(": ") {
            bash_time = None;
            rest.split_once(';').and_then(|(header, command)| {
                let (time, duration) = header.split_once(':')?;
                if !duration.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                Some((time.parse::<u64>().ok()?, command))
            })
        } else if let Some(time) = line.strip_prefix('#') {
            bash_time = if !time.is_empty() && time.bytes().all(|b| b.is_ascii_digit()) {
                time.parse::<u64>().ok()
            } else {
                None
            };
            None
        } else {
            bash_time.take().map(|time| (time, line))
        };
        if let Some((time, command)) = entry {
            records += 1;
            if time == 0 || time > now {
                continue;
            }
            if let Some(name) = executable(command) {
                found
                    .entry(name)
                    .and_modify(|v: &mut u64| *v = (*v).max(time))
                    .or_insert(time);
            }
        }
    }
    found
}

// Resolve executable names using only installed Pacman file lists. A name with
// more than one owning package is deliberately discarded.
fn resolve_owners(
    root: &Path,
    wanted: &HashSet<String>,
    installed: &HashSet<String>,
) -> Result<HashMap<String, String>> {
    let mut owners: HashMap<String, Option<String>> = HashMap::new();
    let mut bytes = 0u64;
    for entry in fs::read_dir(root).context("Cannot read Pacman local database")? {
        let entry = entry?;
        if !entry.path().is_dir() {
            continue;
        }
        let mut desc = String::new();
        fs::File::open(entry.path().join("desc"))
            .context("Cannot read Pacman package metadata")?
            .take(65_537)
            .read_to_string(&mut desc)?;
        if desc.len() > 65_536 {
            bail!("Pacman package metadata exceeds import limit");
        }
        let mut lines = desc.lines();
        let name = lines
            .find(|line| *line == "%NAME%")
            .and_then(|_| lines.next())
            .context("Incomplete Pacman package metadata")?;
        let file = fs::File::open(entry.path().join("files"))
            .context("Cannot read Pacman package file list")?;
        let mut reader = BufReader::new(file);
        let mut line = String::new();
        let mut in_files = false;
        loop {
            line.clear();
            // Bound individual lines as well as total input.
            let n = (&mut reader).take(16_385).read_line(&mut line)?;
            if n == 0 {
                break;
            }
            bytes = bytes.saturating_add(n as u64);
            if n > 16_384 || bytes > MAX_DATABASE_BYTES {
                bail!("Pacman file list exceeds import limit");
            }
            let line = line.trim_end_matches(['\n', '\r']);
            if line == "%FILES%" {
                in_files = true;
                continue;
            }
            if line.starts_with('%') {
                in_files = false;
                continue;
            }
            if !in_files {
                continue;
            }
            let exe = line
                .strip_prefix("usr/bin/")
                .or_else(|| line.strip_prefix("bin/"));
            let Some(exe) = exe else {
                continue;
            };
            if !wanted.contains(exe) {
                continue;
            }
            owners
                .entry(exe.to_owned())
                .and_modify(|owner| {
                    if owner.as_deref() != Some(name) {
                        *owner = None;
                    }
                })
                .or_insert_with(|| Some(name.to_owned()));
        }
    }
    Ok(owners
        .into_iter()
        .filter_map(|(exe, owner)| {
            let owner = owner?;
            installed.contains(&owner).then_some((exe, owner))
        })
        .collect())
}

fn open_writer(path: &Path) -> Result<Connection> {
    let dir = path.parent().context("Missing history state directory")?;
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS command_seen (
        package TEXT PRIMARY KEY, last_command INTEGER NOT NULL
    )",
    )?;
    Ok(conn)
}

fn store(conn: &mut Connection, observations: &HashMap<String, u64>) -> Result<usize> {
    let tx = conn.transaction()?;
    let mut changed = 0;
    for (name, time) in observations {
        changed += tx.execute(
            "INSERT INTO command_seen(package,last_command) VALUES (?1,?2)
             ON CONFLICT(package) DO UPDATE SET last_command=excluded.last_command
             WHERE excluded.last_command > command_seen.last_command",
            params![name, time],
        )?;
    }
    tx.commit()?;
    Ok(changed)
}

/// Import a user-selected timestamped shell history once. Only package names
/// and latest timestamps are persisted. Reimporting unchanged data is harmless.
pub fn import(path: &Path, packages: &[crate::Package]) -> Result<usize> {
    let file = fs::File::open(path).context("Cannot open selected shell history")?;
    let mut data = Vec::new();
    file.take(MAX_HISTORY + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_HISTORY {
        bail!("Shell history exceeds 32 MiB import limit");
    }
    let text = String::from_utf8_lossy(&data);
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let commands = parse_history(&text, now);
    if commands.is_empty() {
        return Ok(0);
    }
    let wanted = commands.keys().cloned().collect();
    let installed = packages
        .iter()
        .filter(|p| p.source == "pacman")
        .map(|p| p.name.clone())
        .collect();
    let owners = resolve_owners(Path::new("/var/lib/pacman/local"), &wanted, &installed)?;
    let mut observations: HashMap<String, u64> = HashMap::new();
    for (exe, time) in commands {
        if let Some(owner) = owners.get(&exe) {
            observations
                .entry(owner.clone())
                .and_modify(|t| *t = (*t).max(time))
                .or_insert(time);
        }
    }
    if observations.is_empty() {
        return Ok(0);
    }
    store(&mut open_writer(&database_path()?)?, &observations)
}

fn read_commands(path: &Path) -> Result<HashMap<String, u64>> {
    if !path.try_exists()? {
        return Ok(HashMap::new());
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt = conn.prepare("SELECT package,last_command FROM command_seen")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn apply_commands(report: &mut crate::Report, commands: &HashMap<String, u64>) {
    for p in &mut report.packages {
        if p.source == "pacman"
            && let Some(time) = commands.get(&p.name)
        {
            p.reason.push_str(&format!("; unconfirmed shell history command at Unix time {time} (execution and launch source unknown)"));
        }
    }
}

/// Read imported history without opening shell history or changing last_seen.
pub fn enrich(report: &mut crate::Report) -> Result<()> {
    enrich_with_hints(report).map(|_| ())
}

pub(crate) fn enrich_with_hints(report: &mut crate::Report) -> Result<HashMap<String, u64>> {
    let hints = read_commands(&database_path()?)?;
    apply_commands(report, &hints);
    Ok(hints)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_only_timestamped_literal_commands() {
        let commands = parse_history(
            ": 100:0;firefox --private-window\n#120\ngit status\n#130\nfoo | bar\n: 150:0;/usr/bin/git status\n: 999:0;future\nuntimed\n#160\nfoo $(id)\n",
            200,
        );
        assert_eq!(commands.get("firefox"), Some(&100));
        assert_eq!(commands.get("git"), Some(&150));
        assert_eq!(commands.len(), 2);
        assert!(executable("FOO=bar git").is_none());
        assert!(executable("git 'status'").is_none());
        assert!(executable("../bin/git").is_none());
    }
    #[test]
    fn resolves_only_unique_installed_owners() {
        let tmp = tempfile::tempdir().unwrap();
        for (dir, name, files) in [
            ("a", "alpha", "%FILES%\nusr/bin/foo\nusr/bin/unique\n"),
            ("b", "beta", "%FILES%\nusr/bin/foo\n"),
        ] {
            let path = tmp.path().join(dir);
            fs::create_dir(&path).unwrap();
            fs::write(path.join("desc"), format!("%NAME%\n{name}\n\n")).unwrap();
            fs::write(path.join("files"), files).unwrap();
        }
        let wanted = HashSet::from(["foo".into(), "unique".into()]);
        let installed = HashSet::from(["alpha".into(), "beta".into()]);
        let owners = resolve_owners(tmp.path(), &wanted, &installed).unwrap();
        assert!(!owners.contains_key("foo"));
        assert_eq!(owners.get("unique").map(String::as_str), Some("alpha"));
    }
    #[test]
    fn idempotent_store_and_unconfirmed_enrichment() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("aurora/history.sqlite3");
        let mut conn = open_writer(&path).unwrap();
        let data = HashMap::from([("firefox".into(), 123)]);
        assert_eq!(store(&mut conn, &data).unwrap(), 1);
        assert_eq!(store(&mut conn, &data).unwrap(), 0);
        let mut report = crate::Report::default();
        report.packages.push(crate::Package {
            name: "firefox".into(),
            source: "pacman".into(),
            ..Default::default()
        });
        apply_commands(&mut report, &read_commands(&path).unwrap());
        assert_eq!(report.packages[0].last_seen, None);
        assert!(report.packages[0].reason.contains("unconfirmed"));
    }
}
