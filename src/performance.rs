//! Local, on-demand system activity. Never read or retain command lines.
use anyhow::Result;
use serde::Serialize;
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Default)]
pub struct Process {
    pub name: String,
    pub pid: u32,
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize, Default)]
pub struct Snapshot {
    pub processes: Vec<Process>,
    pub startup: Vec<String>,
    pub battery_percent: Option<u8>,
    pub network_rx: u64,
    pub network_tx: u64,
}

fn safe_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}
fn processes() -> Result<Vec<Process>> {
    let uid = fs::metadata("/proc/self")?.uid();
    let mut processes = Vec::new();
    for dir in fs::read_dir("/proc")?.flatten() {
        let Some(pid) = dir.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if !dir.metadata().is_ok_and(|m| m.uid() == uid) {
            continue;
        }
        let Ok(data) = fs::read_to_string(dir.path().join("status")) else {
            continue;
        };
        let Some(kb) = data.lines().find_map(|l| {
            l.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        }) else {
            continue;
        };
        if let Some(name) = data.lines().find_map(|l| l.strip_prefix("Name:")) {
            processes.push(Process {
                name: safe_text(name.trim()),
                pid,
                bytes: kb.saturating_mul(1024),
            });
        }
    }
    processes.sort_by_key(|p| std::cmp::Reverse(p.bytes));
    processes.truncate(10);
    Ok(processes)
}

fn startup(dirs: Vec<PathBuf>) -> Vec<String> {
    let mut files = HashSet::new();
    let mut names = vec![];
    for dir in dirs {
        for e in fs::read_dir(dir.join("autostart"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "desktop")
                || !files.insert(e.file_name())
                || !path
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() < 262144)
            {
                continue;
            }
            let Ok(raw) = fs::read_to_string(path) else {
                continue;
            };
            let section: Vec<_> = raw
                .lines()
                .map(str::trim)
                .skip_while(|l| *l != "[Desktop Entry]")
                .skip(1)
                .take_while(|l| !l.starts_with('['))
                .collect();
            if section.contains(&"Hidden=true")
                || section.contains(&"X-GNOME-Autostart-enabled=false")
            {
                continue;
            }
            if let Some(name) = section.iter().find_map(|l| l.strip_prefix("Name=")) {
                names.push(safe_text(name))
            }
        }
    }
    names.sort();
    names
}
fn network(content: &str) -> (u64, u64) {
    content
        .lines()
        .filter_map(|line| {
            let (iface, stats) = line.split_once(':')?;
            if iface.trim() == "lo" {
                return None;
            }
            let mut fields = stats.split_whitespace();
            Some((
                fields.next()?.parse::<u64>().ok()?,
                fields.nth(7)?.parse::<u64>().ok()?,
            ))
        })
        .fold((0u64, 0u64), |(rx, tx), (a, b)| {
            (rx.saturating_add(a), tx.saturating_add(b))
        })
}
fn battery(root: &Path) -> Option<u8> {
    for entry in fs::read_dir(root).ok()?.flatten() {
        if fs::read_to_string(entry.path().join("type")).is_ok_and(|s| s.trim() == "Battery")
            && let Some(n) = fs::read_to_string(entry.path().join("capacity"))
                .ok()
                .and_then(|s| s.trim().parse::<u8>().ok())
                .filter(|n| *n <= 100)
        {
            return Some(n);
        }
    }
    None
}
pub fn snapshot() -> Result<Snapshot> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    {
        dirs.push(home)
    }
    dirs.extend(
        std::env::split_paths(
            &std::env::var_os("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".into()),
        )
        .filter(|p| p.is_absolute()),
    );
    let (network_rx, network_tx) = network(&fs::read_to_string("/proc/net/dev")?);
    Ok(Snapshot {
        network_rx,
        network_tx,
        battery_percent: battery(Path::new("/sys/class/power_supply")),
        startup: startup(dirs),
        processes: processes()?,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_totals_ignore_loopback() {
        assert_eq!(
            network("lo: 6 1 1 1 1 1 1 1 7\nwlan0: 10 1 2 3 4 5 6 7 11 1\neth0: 2 0 0 0 0 0 0 0 4"),
            (12, 15)
        )
    }
    #[test]
    fn user_overrides_system_autostart() {
        let t = tempfile::tempdir().unwrap();
        let dirs = vec![t.path().join("user"), t.path().join("system")];
        for d in &dirs {
            fs::create_dir_all(d.join("autostart")).unwrap();
        }
        fs::write(
            dirs[0].join("autostart/a.desktop"),
            "[Desktop Entry]\nHidden=true",
        )
        .unwrap();
        for app in ["a", "b"] {
            fs::write(
                dirs[1].join(format!("autostart/{app}.desktop")),
                format!("[Desktop Entry]\nName={app}\nExec=never-run"),
            )
            .unwrap();
        }
        assert_eq!(startup(dirs), ["b"]);
    }
}
