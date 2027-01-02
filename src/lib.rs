use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub size: u64,
    pub source: String,
    pub orphan: bool,
    /// Deserves manual review under the current policy. Never an authorization.
    #[serde(default)]
    pub suggested: bool,
    pub explicit: bool,
    pub protected: bool,
    pub last_seen: Option<u64>,
    pub category: String,
    pub reason: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Report {
    pub packages: Vec<Package>,
    pub warnings: Vec<String>,
    pub scanned_at: u64,
}

pub mod client;
pub mod packages;
pub mod state;
pub mod storage;

pub fn human(bytes: u64) -> String {
    let mut n = bytes as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if n < 1024.0 {
            break;
        }
        unit = next;
        n /= 1024.0;
    }
    if unit == "B" {
        format!("{bytes} B")
    } else {
        format!("{n:.1} {unit}")
    }
}

pub fn metrics() -> (f64, f64, f64) {
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let mem = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let gib = |key: &str| {
        mem.lines()
            .find_map(|line| {
                line.strip_prefix(key)?
                    .split_whitespace()
                    .next()?
                    .parse::<f64>()
                    .ok()
            })
            .unwrap_or_default()
            / 1048576.
    };
    let total = gib("MemTotal:");
    (
        load.split_whitespace()
            .next()
            .and_then(|v| v.parse().ok())
            .unwrap_or_default(),
        total - gib("MemAvailable:"),
        total,
    )
}
pub mod cache;
pub mod cleanup;
pub mod commands;
pub mod history;
pub mod leftovers;
pub mod performance;
pub mod photos;
pub mod preferences;
pub mod transaction;
pub mod updates;
pub mod usage;
