use aurora::{
    Report,
    cache::{CacheEntry, CacheReport},
    leftovers::Leftover,
};
use std::{path::PathBuf, process::Command};

pub struct Scan {
    pub packages: Report,
    pub cache: CacheReport,
    pub resources: CacheReport,
    pub updates: aurora::updates::UpdateReport,
    pub leftovers: Vec<Leftover>,
    pub warnings: Vec<String>,
}

fn demo_scan() -> Scan {
    let mut packages = aurora::packages::demo();
    // Every tab already displays the demo indicator.
    packages.warnings.clear();
    for (name, version, mib) in [
        ("liboldcodec", "2.1", 32),
        ("python-legacy-parser", "1.8", 14),
        ("libscene-import", "0.9", 21),
    ] {
        packages.packages.push(aurora::Package {
            name: name.into(),
            version: version.into(),
            size: mib * 1024 * 1024,
            source: "demo".into(),
            orphan: true,
            suggested: false,
            category: "Libraries".into(),
            reason: "Illustrative orphan. Usage is unknown.".into(),
            ..Default::default()
        });
    }
    for p in &mut packages.packages {
        if p.name == "firefox" {
            p.last_seen = Some(packages.scanned_at.saturating_sub(114 * 86400));
            p.suggested = true;
            p.reason="Last observed 114 days ago. Sampled 82 of the last 90 days. Check for activity outside the observation window.".into();
        }
    }
    let cache = CacheReport {
        entries: [
            (".cache/thumbnails", 420, "Regenerated image thumbnails"),
            (".cache/pip", 860, "Python package downloads"),
            (".cache/uv", 1240, "Python package cache"),
            (".cache/npm/_cacache", 530, "JavaScript package cache"),
            (".cache/mesa_shader_cache", 175, "Graphics shader cache"),
        ]
        .into_iter()
        .map(|(path, mib, reason)| CacheEntry {
            path: PathBuf::from("/home/demo").join(path),
            bytes: mib * 1024 * 1024,
            reason: reason.into(),
        })
        .collect(),
        warnings: vec![],
    };
    let leftovers = [
        (
            ".config/inkscape",
            18,
            "Inkscape data without a matching installed package",
        ),
        (
            ".config/obs-studio",
            64,
            "OBS Studio data without a matching installed package",
        ),
        (
            ".config/krita",
            32,
            "Krita data without a matching installed package",
        ),
    ]
    .into_iter()
    .map(|(path, mib, reason)| Leftover {
        path: PathBuf::from("/home/demo").join(path),
        bytes: mib * 1024 * 1024,
        reason: reason.into(),
    })
    .collect();
    Scan {
        packages,
        cache,
        leftovers,
        warnings: vec![],
        updates: aurora::updates::UpdateReport {
            entries: vec![aurora::updates::Update {
                name: "git".into(),
                source: "demo".into(),
                current: "2.47.1".into(),
                available: "2.48.0".into(),
            }],
            warnings: vec![],
        },
        resources: CacheReport {
            entries: vec![CacheEntry {
                path: PathBuf::from("/home/demo/Downloads"),
                bytes: 970 * 1024 * 1024,
                reason: "Downloads and installers. Review individual files in Files.".into(),
            }],
            warnings: vec![],
        },
    }
}

pub fn scan(demo: bool) -> Result<Scan, String> {
    if demo {
        return Ok(demo_scan());
    }
    let mut warnings = Vec::new();
    let update_task = std::thread::spawn(aurora::updates::review);
    let resource_task = std::thread::spawn(aurora::cache::resources);
    let packages = match aurora::client::scan().or_else(|_| aurora::state::live_scan()) {
        Ok(report) => report,
        Err(e) => Report {
            warnings: vec![format!("Package scan unavailable: {e}")],
            ..Default::default()
        },
    };
    warnings.extend(packages.warnings.iter().cloned());
    let cache = match aurora::cache::review() {
        Ok(report) => report,
        Err(e) => CacheReport {
            warnings: vec![format!("Cache review unavailable: {e}")],
            ..Default::default()
        },
    };
    warnings.extend(cache.warnings.iter().cloned());
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let leftovers = match home {
        Some(home) if !packages.packages.is_empty() && packages.warnings.is_empty() => {
            match aurora::leftovers::review(&home, &packages.packages) {
                Ok(entries) => entries,
                Err(e) => {
                    warnings.push(format!("App data review unavailable: {e}"));
                    vec![]
                }
            }
        }
        Some(_) => {
            warnings.push("App data review skipped because package inventory is incomplete".into());
            vec![]
        }
        None => {
            warnings.push("App data review unavailable: no absolute home directory".into());
            vec![]
        }
    };
    let updates = update_task.join().map_err(|_| "Update review stopped")?;
    let resources = resource_task
        .join()
        .map_err(|_| "Storage review stopped")?
        .unwrap_or_else(|e| CacheReport {
            entries: vec![],
            warnings: vec![e.to_string()],
        });
    warnings.extend(updates.warnings.iter().cloned());
    warnings.extend(resources.warnings.iter().cloned());
    Ok(Scan {
        resources,
        updates,
        packages,
        cache,
        leftovers,
        warnings,
    })
}

fn parse_df(output: &str) -> Option<(u64, u64)> {
    output.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        fields.windows(4).find_map(|w| {
            if !w[3].ends_with('%') {
                return None;
            }
            let total = w[0].parse::<u64>().ok()?.checked_mul(1024)?;
            let _used = w[1].parse::<u64>().ok()?;
            let available = w[2].parse::<u64>().ok()?.checked_mul(1024)?;
            Some((total, available))
        })
    })
}

pub fn disk(demo: bool) -> Option<(u64, u64)> {
    if demo {
        return Some((512 * 1024u64.pow(3), 186 * 1024u64.pow(3)));
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())?;
    let output = Command::new("/usr/bin/df")
        .arg("-Pk")
        .arg(&home)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_df(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_has_synthetic_findings() {
        let scan = scan(true).unwrap();
        assert!(scan.packages.packages.iter().filter(|p| p.orphan).count() >= 4);
        assert!(scan.cache.entries.len() >= 5);
        assert!(scan.leftovers.len() >= 3);
        assert!(
            scan.cache
                .entries
                .iter()
                .all(|e| e.path.starts_with("/home/demo"))
        );
        assert!(disk(true).unwrap().0 > disk(true).unwrap().1);
    }
    #[test]
    fn parses_posix_df_in_kibibytes() {
        assert_eq!(
            parse_df(
                "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda 1000 300 700 30% /home\n"
            ),
            Some((1_024_000, 716_800))
        );
        assert_eq!(
            parse_df("Filesystem 1024-blocks Used Available Capacity Mounted on\n"),
            None
        );
        assert_eq!(
            parse_df(
                "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda 18446744073709551615 0 1 0% /"
            ),
            None
        );
    }
}
