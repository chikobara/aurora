//! Local, on-demand system activity. Never read or retain command lines.
use anyhow::Result;
use serde::Serialize;
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[derive(Debug, Clone, Serialize, Default)]
pub struct Process {
    pub name: String,
    pub pid: u32,
    pub bytes: u64,
    /// At least 1 GiB resident memory. This is a review hint.
    pub memory_heavy: bool,
    /// Uninterruptible sleep in two observations of the same process.
    pub persistent_io_wait: bool,
}
#[derive(Debug, Clone, Serialize, Default)]
pub struct UserServices {
    pub active: usize,
    pub failed: usize,
    pub failed_names: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Default)]
pub struct Snapshot {
    pub processes: Vec<Process>,
    pub processes_available: bool,
    /// Processes observed in uninterruptible sleep twice, 150 ms apart.
    pub io_wait: Vec<Process>,
    pub startup: Vec<String>,
    pub battery_percent: Option<u8>,
    pub network_rx: u64,
    pub network_tx: u64,
    pub network_available: bool,
    pub cpu_percent: Option<f64>,
    pub load_1m: Option<f64>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub user_services: Option<UserServices>,
}

fn safe_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}
fn process_state(stat: &str) -> Option<(char, u64)> {
    // comm can contain spaces and parentheses. The final ')' closes it.
    let (_, rest) = stat.rsplit_once(") ")?;
    let fields: Vec<_> = rest.split_whitespace().collect();
    Some((
        fields.first()?.chars().next()?,
        fields.get(19)?.parse().ok()?,
    ))
}
fn persistent_wait(initial: Option<(char, u64)>, later: Option<(char, u64)>) -> bool {
    matches!((initial, later), (Some(('D', a)), Some(('D', b))) if a == b)
}

fn processes() -> Result<(Vec<Process>, Vec<Process>)> {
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
        if !data
            .lines()
            .find_map(|line| {
                let mut ids = line.strip_prefix("Uid:")?.split_whitespace();
                Some(
                    ids.next()?.parse::<u32>().ok()? == uid
                        && ids.next()?.parse::<u32>().ok()? == uid,
                )
            })
            .unwrap_or(false)
        {
            continue;
        }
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
            let initial = fs::read_to_string(dir.path().join("stat"))
                .ok()
                .and_then(|s| process_state(&s));
            processes.push((
                Process {
                    name: safe_text(name.trim()),
                    pid,
                    bytes: kb.saturating_mul(1024),
                    memory_heavy: kb >= 1024 * 1024,
                    persistent_io_wait: false,
                },
                initial,
            ));
        }
    }
    processes.sort_by_key(|(p, _)| std::cmp::Reverse(p.bytes));
    if processes
        .iter()
        .any(|(_, state)| state.is_some_and(|(s, _)| s == 'D'))
    {
        std::thread::sleep(Duration::from_millis(150));
    }
    let mut processes: Vec<_> = processes
        .into_iter()
        .map(|(mut p, initial)| {
            if initial.is_some_and(|(state, _)| state == 'D') {
                let later = fs::read_to_string(format!("/proc/{}/stat", p.pid))
                    .ok()
                    .and_then(|s| process_state(&s));
                p.persistent_io_wait = persistent_wait(initial, later);
            }
            p
        })
        .collect();
    let waiting = processes
        .iter()
        .filter(|p| p.persistent_io_wait)
        .take(10)
        .cloned()
        .collect();
    processes.truncate(10);
    Ok((processes, waiting))
}

fn cpu_ticks(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|line| line.starts_with("cpu "))?;
    // Guest counters are already included in user/nice.
    let values: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .ok()?;
    if values.len() < 4 {
        return None;
    }
    let total = values.iter().try_fold(0u64, |sum, n| sum.checked_add(*n))?;
    let idle = values[3].checked_add(*values.get(4).unwrap_or(&0))?;
    Some((total, idle))
}

fn cpu_percent(first: (u64, u64), second: (u64, u64)) -> Option<f64> {
    let total = second.0.checked_sub(first.0)?;
    let idle = second.1.checked_sub(first.1)?;
    if total == 0 || idle > total {
        return None;
    }
    Some(100. * (total - idle) as f64 / total as f64)
}

fn cpu_sample() -> Option<f64> {
    let first = cpu_ticks(&fs::read_to_string("/proc/stat").ok()?)?;
    std::thread::sleep(Duration::from_millis(150));
    let second = cpu_ticks(&fs::read_to_string("/proc/stat").ok()?)?;
    cpu_percent(first, second)
}
fn memory_info(content: &str) -> Option<(u64, u64)> {
    let value = |key: &str| {
        content.lines().find_map(|line| {
            line.strip_prefix(key)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        })
    };
    let total = value("MemTotal:")?;
    let available = value("MemAvailable:")?;
    Some((total.checked_sub(available)?, total))
}
fn load_average(content: &str) -> Option<f64> {
    content
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0.)
}

fn parse_services(output: &str) -> UserServices {
    let mut result = UserServices::default();
    for line in output.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.len() < 4 || !fields[0].ends_with(".service") {
            continue;
        }
        match fields[2] {
            "active" => result.active += 1,
            "failed" => {
                result.failed += 1;
                if result.failed_names.len() < 20 {
                    result.failed_names.push(safe_text(fields[0]));
                }
            }
            _ => {}
        }
    }
    result
}

fn user_services() -> Option<UserServices> {
    let out = Command::new("/usr/bin/systemctl")
        .args([
            "--user",
            "list-units",
            "--type=service",
            "--state=active,failed",
            "--no-legend",
            "--plain",
            "--no-pager",
            "--no-ask-password",
        ])
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(parse_services(&String::from_utf8_lossy(&out.stdout)))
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
    let net = fs::read_to_string("/proc/net/dev").ok();
    let (network_rx, network_tx) = net.as_deref().map(network).unwrap_or_default();
    let process_read = processes();
    let processes_available = process_read.is_ok();
    let (processes, io_wait) = process_read.unwrap_or_default();
    let memory = fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| memory_info(&s));
    Ok(Snapshot {
        network_rx,
        network_tx,
        battery_percent: battery(Path::new("/sys/class/power_supply")),
        startup: startup(dirs),
        processes,
        processes_available,
        io_wait,
        network_available: net.is_some(),
        cpu_percent: cpu_sample(),
        load_1m: fs::read_to_string("/proc/loadavg")
            .ok()
            .and_then(|s| load_average(&s)),
        memory_used_bytes: memory.map(|m| m.0),
        memory_total_bytes: memory.map(|m| m.1),
        user_services: user_services(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_uses_deltas_and_excludes_guest_double_counting() {
        assert_eq!(
            cpu_ticks("cpu  10 2 3 40 5 1 1 0 7 1\ncpu0 1"),
            Some((62, 45))
        );
        assert_eq!(cpu_percent((100, 50), (200, 125)), Some(25.));
        assert_eq!(cpu_percent((100, 50), (100, 50)), None);
        assert_eq!(cpu_percent((100, 50), (90, 51)), None);
        assert_eq!(cpu_ticks("cpu0 1 2 3 4"), None);
    }
    #[test]
    fn stat_identity_handles_parentheses_and_requires_start_time() {
        let stat = format!(
            "42 (name ) with spaces) D {} 12345",
            vec!["0"; 18].join(" ")
        );
        assert_eq!(process_state(&stat), Some(('D', 12345)));
        assert_eq!(process_state("42 (short) D 1"), None);
        assert!(persistent_wait(Some(('D', 12)), Some(('D', 12))));
        assert!(!persistent_wait(Some(('D', 12)), Some(('R', 12))));
        assert!(!persistent_wait(Some(('D', 12)), Some(('D', 13))));
        assert!(!persistent_wait(Some(('D', 12)), None));
    }
    #[test]
    fn service_status_counts_only_service_units() {
        let s = parse_services(
            "one.service loaded active running One\nfail.service loaded failed failed Fail\na.socket loaded active listening A\n",
        );
        assert_eq!(s.active, 1);
        assert_eq!(s.failed, 1);
        assert_eq!(s.failed_names, ["fail.service"]);
    }
    #[test]
    fn memory_and_load_report_unavailable_for_invalid_sources() {
        assert_eq!(
            memory_info("MemTotal: 100 kB\nMemAvailable: 25 kB"),
            Some((75 * 1024, 100 * 1024))
        );
        assert_eq!(memory_info("MemTotal: 100 kB"), None);
        assert_eq!(memory_info("MemTotal: 10 kB\nMemAvailable: 20 kB"), None);
        assert_eq!(load_average("0.42 0.30 0.10 1/100 10"), Some(0.42));
        assert_eq!(load_average("NaN"), None);
    }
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
